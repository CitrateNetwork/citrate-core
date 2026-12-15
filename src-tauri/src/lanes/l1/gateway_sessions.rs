//! L1-WP16a part 2 (planset v060, lanes/L1_AGENT_RUNTIME.md WP16a, AR E1.10, F-4 and F-19): the
//! Core MCP gateway in every ACP session.
//!
//! - One gateway for the app's lifetime ([`install`], from `hooks::setup`), so a mint's nonce never
//!   repeats within a run; its listener starts with the first session's [`lease`] and stops for
//!   good at quit ([`shutdown`], from `hooks::on_exit`; safe to run twice).
//! - A [`Lease`] is one session's bearer. `agent_runtime_ipc::start_session` takes one before the
//!   agent starts and puts its entry, the one MCP server `citrate`, into `session/new`:
//!   `{"type": "http", "name": "citrate", "url": "http://127.0.0.1:<port>/mcp", "headers":
//!   [{"name": "Authorization", "value": "Bearer cgw_..."}]}`. The URL is the IPv4 loopback
//!   address the listener binds, never `localhost` (review P3-7). Dropping a lease revokes its
//!   bearer, so a start that fails or is aborted leaves none behind; a published session's lease
//!   is kept under its session key and released by `end_session`, or with every session of its
//!   agent by `close_agent` (sign-out, removal). Quit revokes them all.
//! - The node tools follow the member's node MCP switch ([`node_toggle_of`]).
//!
//! Data sources (Rule 7): the live node backend `node_mcp_live::LiveBackend` (the node, the chain
//! RPC, memory, the cluster daemon) under a node MCP core of the gateway's own. Its call log and
//! approval inbox are not the member's node MCP ones, so an agent cannot push external clients'
//! calls out of the member's recent-calls view (review P3-4); the inbox stays empty, since the
//! gateway's caller is read-only. And the member's node MCP switch, `<app data>/node-mcp/config.json`
//! `enabled`, read through [`NodeMcpState::enabled`] (the switch Settings' `node_mcp_set_enabled`
//! writes and the 47204 listener follows). Bearers and leases are memory only.
//!
//! The entry's bearer sits unwiped in the `session/new` frame and the agent's own process; the
//! acp-host redacts any `cgw_` bearer in what it shows or keeps.
#![cfg_attr(not(test), allow(dead_code))]

use super::mcp_gateway::{
    self, LaneCall, LaneHandler, LaneTool, McpGateway, NodeToggle, RunningGateway, SERVER_NAME,
};
use crate::node_mcp::NodeMcpState;
use crate::node_mcp_approvals::ApprovalInbox;
use crate::node_mcp_http::MCP_PATH;
use crate::node_mcp_live::LiveBackend;
use crate::node_mcp_protocol::McpCore;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tauri::{AppHandle, Manager, Runtime};

enum Listener {
    Idle,
    Running(RunningGateway),
    /// The app is quitting: no session gets a gateway any more.
    Stopped,
}

/// The gateway, its listener and the leases of published sessions.
pub(crate) struct GatewaySessions {
    gw: Arc<McpGateway>,
    listener: Mutex<Listener>,
    leases: Mutex<HashMap<String, Lease>>,
    next: AtomicU64,
}

/// One session's bearer; dropping it revokes the bearer.
pub(crate) struct Lease {
    gw: Arc<McpGateway>,
    key: String,
}

impl Lease {
    /// The gateway's own key of this session (`<agent>:<n>`).
    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    /// Revokes this lease's bearer when called, for the session's exit hook (an agent that exits
    /// on its own). The lease's own drop later revokes it again, which is a no-op.
    pub(crate) fn revoker(&self) -> Box<dyn FnOnce() + Send> {
        let (gw, key) = (self.gw.clone(), self.key.clone());
        Box::new(move || {
            gw.close_session(&key);
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.gw.close_session(&self.key);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl GatewaySessions {
    pub(crate) fn new(core: Arc<McpCore>, node_on: NodeToggle) -> Self {
        Self::from_gateway(McpGateway::new(core, node_on))
    }

    /// L1-WP16c: sessions over a gateway built by the caller (with its lane tools mounted).
    pub(crate) fn from_gateway(gw: McpGateway) -> Self {
        GatewaySessions {
            gw: Arc::new(gw),
            listener: Mutex::new(Listener::Idle),
            leases: Mutex::new(HashMap::new()),
            next: AtomicU64::new(0),
        }
    }

    pub(crate) fn gateway(&self) -> &Arc<McpGateway> {
        &self.gw
    }

    /// The listener's port while it runs.
    pub(crate) fn port(&self) -> Option<u16> {
        match &*lock(&self.listener) {
            Listener::Running(r) => Some(r.addr.port()),
            _ => None,
        }
    }

    /// A bearer for a new session of `agent` and its `session/new` entry; starts the listener
    /// with the first session.
    pub(crate) fn lease(&self, agent: &str) -> Result<(Lease, Value), String> {
        let port = {
            let mut l = lock(&self.listener);
            if matches!(*l, Listener::Idle) {
                *l = Listener::Running(mcp_gateway::start(self.gw.clone())?);
            }
            match &*l {
                Listener::Running(r) => r.addr.port(),
                _ => return Err("the Core MCP gateway is stopped: the app is quitting".into()),
            }
        };
        let key = format!("{agent}:{}", self.next.fetch_add(1, Ordering::SeqCst));
        let bearer = self.gw.open_session(&key)?;
        let lease = Lease {
            gw: self.gw.clone(),
            key,
        };
        let entry = json!({
            "type": "http",
            "name": SERVER_NAME,
            "url": format!("http://127.0.0.1:{port}{MCP_PATH}"),
            "headers": [{"name": "Authorization", "value": format!("Bearer {}", bearer.expose())}],
        });
        Ok((lease, entry))
    }

    /// Keeps the lease of the published session `session` (`<agent id>:<ACP session id>`) until
    /// [`Self::release`]. After quit it is dropped (revoked) at once.
    pub(crate) fn keep(&self, session: &str, lease: Lease) {
        // Under the listener's lock, so a quit either comes first (the lease is dropped here) or
        // finds the lease to revoke.
        let l = lock(&self.listener);
        if matches!(*l, Listener::Stopped) {
            return;
        }
        // L1-WP16b: lane tools of this lease now see the published key (and only this one).
        self.gw.bind_session(&lease.key, session);
        let old = lock(&self.leases).insert(session.to_string(), lease);
        drop(l);
        // A lease it replaces is revoked after the locks are released.
        drop(old);
    }

    /// Revokes the bearer of session `session`; true when it held one.
    pub(crate) fn release(&self, session: &str) -> bool {
        let gone = lock(&self.leases).remove(session);
        gone.is_some()
    }

    /// Revokes the bearers of every session of `agent`; answers how many.
    pub(crate) fn release_agent(&self, agent: &str) -> usize {
        let prefix = format!("{agent}:");
        let gone: Vec<Lease> = {
            let mut m = lock(&self.leases);
            let keys: Vec<String> = m
                .keys()
                .filter(|k| k.starts_with(&prefix))
                .cloned()
                .collect();
            keys.iter().filter_map(|k| m.remove(k)).collect()
        };
        gone.len()
    }

    /// Quit: stops the listener for good and revokes every kept bearer. Safe to run twice.
    pub(crate) fn shutdown(&self) {
        let was = std::mem::replace(&mut *lock(&self.listener), Listener::Stopped);
        let gone: Vec<Lease> = lock(&self.leases).drain().map(|(_, l)| l).collect();
        drop(gone);
        if let Listener::Running(r) = was {
            r.stop();
        }
    }
}

/// The app's one gateway.
static GATEWAY: OnceLock<GatewaySessions> = OnceLock::new();

/// Sets up the app's gateway over `core`; false when it is set up already.
pub(crate) fn install(core: Arc<McpCore>, node_on: NodeToggle) -> bool {
    let mut fresh = false;
    GATEWAY.get_or_init(|| {
        fresh = true;
        GatewaySessions::new(core, node_on)
    });
    fresh
}

/// [`install`] with a gateway built by the caller (its lane tools mounted).
fn install_gateway(gw: McpGateway) -> bool {
    let mut fresh = false;
    GATEWAY.get_or_init(|| {
        fresh = true;
        GatewaySessions::from_gateway(gw)
    });
    fresh
}

/// The gateway server of the L3 agent tools (`member__notify_member`).
pub(crate) const MEMBER_SERVER: &str = "member";

/// L1-WP16c: L3's agent tools as gateway lane tools (L1/L3 agreement 2026-11-30 05:09Z: L3 holds
/// the specs and the handler, L1 registers them). Each needs no approval card: L3's router is
/// the limit (the member's choices, quiet hours, the agent's hourly limit).
pub(crate) fn l3_lane_tools() -> Vec<LaneTool> {
    crate::lanes::l3::agent_tools::L3_AGENT_TOOLS
        .iter()
        .map(|t| LaneTool {
            server: MEMBER_SERVER,
            name: t.name,
            title: t.title,
            description: t.description,
            input_schema: t.input_schema,
        })
        .collect()
}

/// The member's node MCP switch: `config.json` `enabled`. An unreadable or malformed file, or
/// no app data folder, reads as the default, off (fail closed).
pub(crate) fn node_toggle_of(state: &NodeMcpState) -> bool {
    state.enabled()
}

/// `hooks::setup`: the gateway over the live node backend, its node tools following the member's
/// switch. The live backend needs the app's own runtime; under any other runtime no session gets a
/// gateway (its start is refused).
pub(crate) fn install_from_app<R: Runtime>(app: &AppHandle<R>) {
    let Some(wry) = (app as &dyn std::any::Any).downcast_ref::<tauri::AppHandle>() else {
        return;
    };
    let core = Arc::new(McpCore::new(
        Arc::new(LiveBackend::new(wry.clone())),
        Arc::new(ApprovalInbox::new()),
    ));
    let h = app.clone();
    let node_on: NodeToggle = Arc::new(move || {
        h.try_state::<NodeMcpState>()
            .is_some_and(|s| node_toggle_of(s.inner()))
    });
    // L1-WP16c: L3's notify_member, run by L3's handler with the calling agent's id.
    let app3 = wry.clone();
    let handler: LaneHandler = Arc::new(move |call: &LaneCall<'_>, tool: &str, args: &Value| {
        crate::lanes::l3::agent_tools::call_l3_tool(&app3, call.agent, tool, args)
    });
    let gw = McpGateway::new(core.clone(), node_on.clone());
    // L1-WP26a: the member's connector tools, served to every published session.
    let gw = match super::connector_app::install(wry) {
        Some(connectors) => gw.with_connectors(connectors),
        None => gw,
    };
    // ACP-061 (A61-3b): a chat tool call reaches the webview as a `core_tool_call` event in the
    // published session's own ACP event log (read with the agent's events).
    gw.chat_tools()
        .set_notify(Arc::new(|published: &str, body: Value| {
            crate::hermes::agent_runtime::session(published)
                .ok_or_else(|| "the agent session has ended".to_string())?
                .push_core_event(super::chat_tools::CALL_EVENT, body)
                .map(|_| ())
        }));
    match gw.with_lane_tools(l3_lane_tools(), handler) {
        Ok(gw) => {
            install_gateway(gw);
        }
        // A malformed lane spec must not cost the agents their node tools.
        Err(_) => {
            install(core, node_on);
        }
    }
}

/// [`GatewaySessions::lease`] on the app's gateway.
pub(crate) fn lease(agent: &str) -> Result<(Lease, Value), String> {
    GATEWAY
        .get()
        .ok_or("the Core MCP gateway is not set up; the session was not started")?
        .lease(agent)
}

/// ACP-061 (A61-3b): `lease`'s session offers the chat tools `tools` (before its agent starts).
pub(crate) fn register_chat_tools(
    lease: &Lease,
    tools: Vec<super::chat_tools::ChatTool>,
) -> Result<(), String> {
    super::acp_chat::chat_tools_gate(super::acp_chat::HERMES_ACP_PARITY)?;
    let g = GATEWAY
        .get()
        .ok_or("the Core MCP gateway is not set up; the session was not started")?;
    g.gw.chat_tools().register(lease.key(), tools);
    Ok(())
}

/// ACP-061 (A61-3b): the webview's answer to chat tool call `call_id` of the published session
/// `session`. Only a session whose lease is kept (published) can be answered.
pub(crate) fn answer_chat_tool(
    session: &str,
    call_id: &str,
    status: &str,
    content: &str,
) -> Result<(), String> {
    let g = GATEWAY.get().ok_or("the Core MCP gateway is not set up")?;
    let key = lock(&g.leases)
        .get(session)
        .map(|l| l.key.clone())
        .ok_or("this agent session has no gateway (it was closed)")?;
    g.gw.chat_tools().answer(&key, call_id, status, content)
}

/// [`GatewaySessions::keep`] on the app's gateway.
pub(crate) fn keep(session: &str, lease: Lease) {
    if let Some(g) = GATEWAY.get() {
        g.keep(session, lease);
    }
}

/// [`GatewaySessions::release`] on the app's gateway.
pub(crate) fn release(session: &str) -> bool {
    GATEWAY.get().is_some_and(|g| g.release(session))
}

/// [`GatewaySessions::release_agent`] on the app's gateway.
pub(crate) fn release_agent(agent: &str) -> usize {
    GATEWAY.get().map_or(0, |g| g.release_agent(agent))
}

/// `hooks::on_exit`: quit stops the app's gateway, under the app's own runtime only, as
/// [`install_from_app`] installs it only there (a mock runtime's quit leaves it alone).
pub(crate) fn shutdown_from_app<R: Runtime>(app: &AppHandle<R>) {
    if (app as &dyn std::any::Any).is::<tauri::AppHandle>() {
        shutdown();
    }
}

/// [`GatewaySessions::shutdown`] on the app's gateway.
pub(crate) fn shutdown() {
    if let Some(g) = GATEWAY.get() {
        g.shutdown();
    }
}

#[cfg(test)]
#[path = "gateway_sessions_tests.rs"]
mod tests;
