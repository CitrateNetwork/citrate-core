//! L1-WP09 (planset v060, lanes/L1_AGENT_RUNTIME.md WP09): chat over ACP. The `agent_session_*`
//! commands a conversation runs through when its provider kind is `"acp"` (src/agent/acpProvider.ts),
//! and `agent_runtimes_list` for the harness picker (L1-WP20 part b).
//!
//! What runs in this build: the bundled Hermes (`hermes --acp`, the externalBin next to Core's
//! executable, lock row `hermes` with `delivery: "bundled"` and `acp: "supported"`). Every other
//! lock row is listed honestly with the reason it does not run here (its signed component waits on
//! the signing ceremony, L1-WP13), and `agent_session_new` refuses it with that reason.
//!
//! One session:
//! - a model route minted for it alone (label `ag:hermes:<16 hex>`): the member's chosen cloud
//!   model through the proxy when the chat asks for the cloud (only while remote sends are allowed,
//!   checked again before every turn), else Core's own llama-server with no key; revoked when the
//!   session closes and when the agent exits for any reason;
//! - the system prompt the chat gives, written into the agent's own home;
//! - with a granted default workspace (L1-WP21) and `worktree`, its own git worktree there
//!   (L1-WP04, `agent_runtime::open_session`); otherwise it runs in the agent's home;
//! - the Core MCP gateway as its one MCP server (L1-WP16a, in `agent_runtime::start_session`);
//! - every `session/request_permission` decided by the HIC engine, with an approval card the member
//!   answers in the chat (L1-WP06, `lanes::l1::acp_permission`).
//!
//! Only sessions this module opened are reachable from the webview (by their key).
//!
//! Data sources (Rule 7): `release/agents.lock.json`; Core's bundled `hermes` binary; the model
//! proxy (route tokens) with the member's stored cloud choice (`provider_preferred`) or the local
//! llama-server (`serve`); the grant store and `~/Citrate Workspace`; the agent process's ACP stdio
//! (`citrate_acp_host`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use crate::hermes::agent_auth::{self, AgentHomes, AgentId};
use crate::hermes::agent_runtime::{self as rt, Route, WorktreeClose, WorktreeOutcome};
use crate::model_proxy::{LocalSource, ModelProxy, ProxyGrant, ProxyRoute};
use citrate_acp_host::worktree::WorkDir;

/// The one agent that runs over ACP in this build.
pub const HERMES: &str = "hermes";
/// The largest member message sent as one ACP prompt.
pub const MAX_PROMPT_TEXT_BYTES: usize = 256 * 1024;
/// The longest an events read waits for a new event.
pub const MAX_EVENTS_WAIT_MS: u64 = 25_000;

/// L0 flag table (release/flags.json): chat over ACP. Off, every command in this module refuses,
/// so the webview cannot start (or reach) a Hermes ACP session; on only with the lead's OK after
/// the packaged first-turn and HIC-card check and the Hermes vetting record.
// @flag ACP_CHAT
pub(crate) const ACP_CHAT: bool = false;

/// Refuses unless chat over ACP is on (`on` is [`ACP_CHAT`] outside tests).
pub fn chat_gate(on: bool) -> Result<(), String> {
    if on {
        Ok(())
    } else {
        Err("chat over ACP is off in this build (flag ACP_CHAT)".into())
    }
}

/// The first statement of every command here.
fn acp_chat_on() -> Result<(), String> {
    chat_gate(ACP_CHAT)
}

/// One row of the harness picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub id: String,
    pub label: String,
    pub version: String,
    pub license: String,
    pub wire: String,
    pub vetted: String,
    pub delivery: String,
    pub acp: String,
    /// Whether a session can start with this agent in this build.
    pub runnable: bool,
    /// Why not, when it cannot.
    pub reason: Option<String>,
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

/// Whether `row` runs in this build: only the bundled agent with plain ACP support whose binary
/// Core found (`bundled` is that lookup).
fn runnable(row: &Value, bundled: &Result<(), String>) -> Result<(), String> {
    let id = s(row, "id");
    if s(row, "delivery") != "bundled" {
        let why = row["installable_reason"]
            .as_str()
            .filter(|r| !r.is_empty())
            .unwrap_or("its signed download is not available in this build");
        return Err(format!(
            "{}: not installable in this build ({why})",
            s(row, "label")
        ));
    }
    if s(row, "acp") != "supported" {
        return Err(format!(
            "{}: this build's {id} does not speak ACP",
            s(row, "label")
        ));
    }
    if id != HERMES {
        return Err(format!(
            "{}: no bundled launch for {id} in this build",
            s(row, "label")
        ));
    }
    bundled
        .clone()
        .map_err(|e| format!("{}: the bundled binary is missing ({e})", s(row, "label")))
}

/// The harness picker's rows, from the lock (never from constants in the webview).
pub fn runtimes_from_lock(
    lock_json: &str,
    bundled: Result<(), String>,
) -> Result<Vec<RuntimeInfo>, String> {
    let lock: Value =
        serde_json::from_str(lock_json).map_err(|e| format!("agents.lock.json: {e}"))?;
    let rows = lock["agents"]
        .as_array()
        .ok_or("agents.lock.json: no agents list")?;
    Ok(rows
        .iter()
        .map(|r| {
            let ok = runnable(r, &bundled);
            RuntimeInfo {
                id: s(r, "id"),
                label: s(r, "label"),
                version: s(r, "version"),
                license: s(r, "license"),
                wire: s(r, "wire"),
                vetted: s(r, "vetted"),
                delivery: s(r, "delivery"),
                acp: s(r, "acp"),
                runnable: ok.is_ok(),
                reason: ok.err(),
            }
        })
        .collect())
}

/// Refuses unless `id` runs in this build (the reason says why not).
pub fn check_runnable(
    lock_json: &str,
    id: &str,
    bundled: Result<(), String>,
) -> Result<(), String> {
    let lock: Value =
        serde_json::from_str(lock_json).map_err(|e| format!("agents.lock.json: {e}"))?;
    let row = lock["agents"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"].as_str() == Some(id)))
        .ok_or_else(|| format!("\"{id}\" is not an agent this build knows"))?;
    runnable(row, &bundled)
}

/// The ACP prompt for one member message: a single text block, non-empty and bounded.
pub fn prompt_blocks(text: &str) -> Result<Vec<Value>, String> {
    if text.trim().is_empty() {
        return Err("the message is empty".into());
    }
    if text.len() > MAX_PROMPT_TEXT_BYTES {
        return Err(format!(
            "the message is larger than {MAX_PROMPT_TEXT_BYTES} bytes"
        ));
    }
    Ok(vec![json!({"type": "text", "text": text})])
}

/// An events read's wait, bounded.
pub fn clamp_wait(ms: u64) -> Duration {
    Duration::from_millis(ms.min(MAX_EVENTS_WAIT_MS))
}

/// A session this module opened: its route label and whether the route is a cloud one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub route_label: String,
    pub cloud: bool,
}

static OPENED: LazyLock<Mutex<HashMap<String, Opened>>> = LazyLock::new(Default::default);

fn opened() -> std::sync::MutexGuard<'static, HashMap<String, Opened>> {
    OPENED.lock().unwrap_or_else(|p| p.into_inner())
}

/// The session `key` this module opened, or why it cannot be used.
pub fn opened_session(key: &str) -> Result<Opened, String> {
    opened()
        .get(key)
        .cloned()
        .ok_or_else(|| "no such agent session (it was closed or never opened)".into())
}

/// Forgets `key` and revokes its route (idempotent).
pub fn forget(key: &str, proxy: Option<&ModelProxy>) -> Option<Opened> {
    let o = opened().remove(key);
    if let (Some(o), Some(p)) = (&o, proxy) {
        p.revoke_session(&o.route_label);
    }
    o
}

#[cfg(test)]
pub(crate) fn remember_for_test(key: &str, o: Opened) {
    opened().insert(key.to_string(), o);
}

/// A route label for one Hermes ACP session (revoked with the agent's routes on sign-out too).
pub fn new_route_label() -> Result<String, String> {
    let id = AgentId::parse(HERMES).map_err(|e| e.to_string())?;
    Ok(format!(
        "{}{:016x}",
        agent_auth::agent_route_prefix(&id),
        rand::random::<u64>()
    ))
}

/// What `agent_session_new` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionOpened {
    pub session_id: String,
    pub runtime_id: String,
    pub model: String,
    pub cloud: bool,
    /// The folder the agent works in.
    pub work_path: String,
    /// The session's own branch when it has a worktree.
    pub branch: Option<String>,
    /// Why the session has no worktree, when it has none.
    pub work_reason: Option<String>,
}

/// The work description of a session from where it was placed (`None`: the agent's home).
pub fn work_of(
    work: Option<&WorkDir>,
    home: &std::path::Path,
) -> (String, Option<String>, Option<String>) {
    match work {
        Some(WorkDir::Worktree(w)) => (w.path.display().to_string(), Some(w.branch.clone()), None),
        Some(WorkDir::Folder { path, reason }) => {
            (path.display().to_string(), None, Some(reason.clone()))
        }
        None => (
            home.display().to_string(),
            None,
            Some("no granted workspace; the agent works in its own folder".into()),
        ),
    }
}

/// The member-facing reason of a failed start: the host's reason, whether the agent wants a
/// sign-in, and the agent's newest stderr (already redacted by the host), bounded.
pub fn describe_failure(f: &citrate_acp_host::StartFailure) -> String {
    let mut out = f.reason.clone();
    if f.auth_required {
        out.push_str(" (the agent asks for a sign-in)");
    }
    let tail = f.stderr_tail.trim();
    if !tail.is_empty() {
        let cut: String = tail
            .chars()
            .rev()
            .take(600)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        out.push_str(&format!("; the agent said: {cut}"));
    }
    out
}

/// Ties `end` (the route's revocation) to the agent's life through `register` (the session's
/// `on_exit`, which runs it at once when the agent has exited already). With no session to
/// register on (it was signed out or removed between the start and here), `end` runs now and the
/// start is refused, so no route outlives its agent until a close that never comes.
pub fn end_with_agent<F>(register: Option<F>, end: Box<dyn FnOnce() + Send>) -> Result<(), String>
where
    F: FnOnce(Box<dyn FnOnce() + Send>),
{
    match register {
        Some(r) => {
            r(end);
            Ok(())
        }
        None => {
            end();
            Err(format!(
                "{HERMES}: stopped while starting (the agent was signed out or removed)"
            ))
        }
    }
}

fn homes_for_app<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<AgentHomes, String> {
    use tauri::Manager;
    let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(AgentHomes::new(&data))
}

#[cfg(unix)]
fn granted_workspace<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<PathBuf> {
    use tauri::Manager;
    let home = app.path().home_dir().ok()?;
    let store = crate::agent_grants::GrantStore::for_app(app).ok()?;
    super::workspace_default::granted_workspace(&home, &store)
}

#[cfg(not(unix))]
fn granted_workspace<R: tauri::Runtime>(_app: &tauri::AppHandle<R>) -> Option<PathBuf> {
    None
}

/// Mints the session's route: the member's cloud choice (only while remote sends are allowed), or
/// Core's running llama-server. Answers the grant and the model it is bound to.
fn mint_route<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    proxy: &ModelProxy,
    label: &str,
    cloud: bool,
) -> Result<(ProxyGrant, String), String> {
    if cloud {
        let route_dir = crate::chat_route::route_dir(app)?;
        crate::chat_route::remote_chat_allowed(&route_dir)?;
        let pref = crate::provider_preferred::route(proxy.dir(), label)?;
        let model = pref.model.clone();
        let grant = proxy
            .mint_route(
                ProxyRoute {
                    provider: pref.provider,
                    model: pref.model,
                    session_id: label.to_string(),
                },
                route_dir,
            )
            .map_err(|e| e.to_string())?;
        return Ok((grant, model));
    }
    let serve = tauri::Manager::try_state::<crate::serve::ServeState>(app)
        .ok_or("internal: serve state unavailable")?;
    if !serve.0.is_running() {
        return Err(
            "the local model isn't running yet: start it from Models, then try again".into(),
        );
    }
    let model = serve.0.current_model_file();
    let grant = proxy
        .mint_local_route(label, &model, LocalSource::CoreLlama)
        .map_err(|e| e.to_string())?;
    Ok((grant, model))
}

fn open_hermes<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    system_prompt: &str,
    cloud: bool,
    worktree: bool,
) -> Result<SessionOpened, String> {
    let bin = crate::hermes::resolve_hermes_bin(app);
    check_runnable(
        rt::AGENTS_LOCK_JSON,
        HERMES,
        bin.as_ref().map(|_| ()).map_err(Clone::clone),
    )?;
    let bin = bin?;
    rt::check_system_prompt(system_prompt)?;
    let homes = homes_for_app(app)?;
    let proxy = crate::ai::proxy_for_app(app)?;
    let label = new_route_label()?;
    let (grant, model) = mint_route(app, &proxy, &label, cloud)?;
    let revoke = |e: String| {
        proxy.revoke_session(&label);
        e
    };
    let launch = rt::prepare_hermes_launch(
        &homes,
        &bin,
        rt::AGENTS_LOCK_JSON,
        std::env::vars(),
        Route {
            grant: &grant,
            model: &model,
        },
        system_prompt,
    )
    .map_err(revoke)?;
    drop(grant);
    let home = homes.home(&AgentId::parse(HERMES).map_err(|e| e.to_string())?);
    let workspace = if worktree {
        granted_workspace(app)
    } else {
        None
    };
    let (key, work) = match workspace {
        Some(ws) => rt::open_session(&homes, launch, &ws, true)
            .map(|(k, w)| (k, Some(w)))
            .map_err(|f| revoke(describe_failure(&f)))?,
        None => rt::start_session(launch)
            .map(|k| (k, None))
            .map_err(|f| revoke(describe_failure(&f)))?,
    };
    // The route ends with the agent, whatever ends it.
    let p: Arc<ModelProxy> = proxy.clone();
    let l = label.clone();
    end_with_agent(
        rt::session(&key).map(|s| move |f| s.on_exit(f)),
        Box::new(move || p.revoke_session(&l)),
    )?;
    opened().insert(
        key.clone(),
        Opened {
            route_label: label.clone(),
            cloud,
        },
    );
    let (work_path, branch, work_reason) = work_of(work.as_ref(), &home);
    Ok(SessionOpened {
        session_id: key,
        runtime_id: HERMES.into(),
        model,
        cloud,
        work_path,
        branch,
        work_reason,
    })
}

/// `agent_runtimes_list`: the harness picker's rows. Data source: `release/agents.lock.json` and
/// whether Core's bundled Hermes binary is present.
/// Data source: `release/agents.lock.json` (compiled in) and Core's bundled `hermes` binary.
#[tauri::command]
pub async fn agent_runtimes_list(app: tauri::AppHandle) -> Result<Vec<RuntimeInfo>, String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        let bundled = crate::hermes::resolve_hermes_bin(&app).map(|_| ());
        runtimes_from_lock(rt::AGENTS_LOCK_JSON, bundled)
    })
    .await
}

/// `agent_session_new { runtimeId, systemPrompt, cloud, worktree }`: start an ACP session with the
/// runtime (only `hermes` runs in this build). Blocks until the agent answered `initialize` and
/// `session/new`.
/// Data source: the agent process's ACP stdio through Core's host, the model proxy, the grant store.
#[tauri::command]
pub async fn agent_session_new(
    app: tauri::AppHandle,
    runtime_id: String,
    system_prompt: String,
    cloud: bool,
    worktree: bool,
) -> Result<SessionOpened, String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        if runtime_id != HERMES {
            // Every other agent waits on its signed delivery: answer the lock's reason, never a start.
            return Err(
                match check_runnable(rt::AGENTS_LOCK_JSON, &runtime_id, Err("not bundled".into())) {
                    Err(why) => why,
                    Ok(()) => format!("{runtime_id}: no ACP launch for it in this build"),
                },
            );
        }
        open_hermes(&app, &system_prompt, cloud, worktree)
    })
    .await
}

/// `agent_session_prompt { sessionId, text }`: one member turn; resolves with its stop reason
/// (`end_turn`, `cancelled`, ...). A cloud session's turn starts only while remote sends are allowed.
/// Data source: the agent process's ACP stdio (`session/prompt`) through Core's host.
#[tauri::command]
pub async fn agent_session_prompt(
    app: tauri::AppHandle,
    session_id: String,
    text: String,
) -> Result<Value, String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        let o = opened_session(&session_id)?;
        if o.cloud {
            let route_dir = crate::chat_route::route_dir(&app)?;
            crate::chat_route::remote_chat_allowed(&route_dir)?;
        }
        let blocks = prompt_blocks(&text)?;
        let s = rt::session(&session_id).ok_or("the agent session has ended")?;
        let stop = s.prompt(blocks)?;
        Ok(json!({ "stopReason": stop }))
    })
    .await
}

/// `agent_session_cancel { sessionId }`: Stop. `session/cancel`, then the agent's process group is
/// killed if the turn has not ended within the grace.
/// Data source: the agent process's ACP stdio (`session/cancel`) and its process group.
#[tauri::command]
pub async fn agent_session_cancel(session_id: String) -> Result<(), String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        opened_session(&session_id)?;
        match rt::session(&session_id) {
            Some(s) => s.cancel(),
            None => Ok(()),
        }
    })
    .await
}

/// `agent_session_events { sessionId, after, waitMs }`: the events after `after` (long-poll, the
/// same contract as `hermes_session_events`), and the newest sequence number.
/// Data source: the session's event log in Core's ACP host (the agent's `session/update`).
#[tauri::command]
pub async fn agent_session_events(
    session_id: String,
    after: u64,
    wait_ms: u64,
) -> Result<Value, String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        opened_session(&session_id)?;
        let s = rt::session(&session_id).ok_or("the agent session has ended")?;
        let (events, last) = s.events(after, clamp_wait(wait_ms));
        Ok(json!({ "events": events, "lastSeq": last }))
    })
    .await
}

/// What closing a session did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionClosed {
    pub closed: bool,
    pub worktree: Option<WorktreeClose>,
}

/// `agent_session_close { sessionId }`: stop the agent, revoke the route, and close the worktree
/// (kept, with its branch named, when it holds work).
/// Data source: Core's ACP host, the model proxy and the session's git worktree.
#[tauri::command]
pub async fn agent_session_close(
    app: tauri::AppHandle,
    session_id: String,
) -> Result<SessionClosed, String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        opened_session(&session_id)?;
        let proxy = crate::ai::proxy_for_app(&app).ok();
        let ended = rt::end_session(&session_id);
        forget(&session_id, proxy.as_deref());
        let worktree = match &ended {
            Some(Ok(Some(c))) => Some(WorktreeClose {
                session: session_id.clone(),
                outcome: WorktreeOutcome::of(Ok(c.clone())),
            }),
            Some(Err(e)) => Some(WorktreeClose {
                session: session_id.clone(),
                outcome: WorktreeOutcome::of(Err(e.clone())),
            }),
            _ => None,
        };
        Ok(SessionClosed {
            closed: ended.is_some(),
            worktree,
        })
    })
    .await
}

#[cfg(test)]
#[path = "acp_chat_tests.rs"]
mod tests;
