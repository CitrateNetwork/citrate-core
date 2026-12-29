//! L1-WP18a (planset v060, lanes/L1_AGENT_RUNTIME.md WP18; owner sign-off 2026-11-30 ~05:00Z,
//! relayed by the lead): the HIC gate in front of every Hermes node MCP write tool.
//!
//! The owner signed off exposing the node write tools to Hermes (`HERMES_NODE_WRITE_TOOLS`):
//! `tx_propose`, `deploy_propose`, `faucet_request`, `pin_add`, `cluster_join`, `cluster_share`,
//! `invite_create`, `invite_revoke` ([`WRITE_TOOLS`]), plus L2's `contract_compile`,
//! `deploy_gate_run` (#1266) and the 40204 publish tool (#1281) when they land. Each call is gated
//! by the L2 HIC engine at the session's level (D-5), never bypassing it:
//!
//! - **Deny** (HIC-0 observe, a quarantined session, a path outside scope, a decision record that
//!   cannot be written): the call is refused before anything is queued ([`GateOutcome::Refuse`]).
//! - **Ask** (HIC-1, and every chain effect at any level): the call goes on to the node server's
//!   own approval card or SignatureCeremony, where the member decides ([`GateOutcome::Propose`]).
//!   HIC-1 therefore only ever proposes.
//! - **Allow** (an HIC-2 envelope or HIC-3 sandbox basis): still the same path; the node write
//!   tools have no unattended effect of their own, so an allow never skips the member's card or
//!   the ceremony either.
//!
//! The gate reads the engine's matrix only ([`evaluate`] over the session's policy), never
//! `HicEngine::decide`: it spends no envelope operation and writes no "allowed within budget"
//! record, because the call does not run without the member. [`GateOutcome::Propose`] says the
//! member is asked and why; the card or the ceremony records the member's own decision (review
//! reviewer-J @42a9da39: `decide` here spent the envelope and recorded an automatic allow for a
//! call that still went to the card).
//!
//! Reads are not gated here: CH-8's read scope is unchanged. The node MCP dispatch
//! (`node_mcp_protocol.rs`, L0) calls [`gate`] for a Hermes caller through the L0-WP10p seam;
//! [`write_gate_over`] is the closure the app's node MCP server is built with
//! (`node_mcp::build_node_mcp_state`, L0-WP09v), over the app's level store
//! ([`write_gate_for_app`]). Data source (Rule 7): the engine's `PolicySource` (the L2 level
//! store `<app data>/agent/hic-levels.json`) and the call's own name and arguments.
// `WRITE_TOOLS` and `GateOutcome::Propose { asked }` are read by tests and the review record only.
#![cfg_attr(not(test), allow(dead_code))]

use crate::lanes::l2::hic::action::{ActionClass, ActionCost, ActionRequest, ActionScope, Harness};
use crate::lanes::l2::hic::engine::{evaluate, PolicySource, Verdict};
use crate::node_mcp_protocol::{CallerCtx, WriteGate};
use crate::node_mcp_tools::ToolKind;
use serde_json::Value;
use std::sync::Arc;

/// The session the node MCP server judges Hermes's writes as. Hermes reaches the node server
/// through its own connect token, which names no chat session, so the level in force is the
/// member's default level (or HIC-1 when there is no answer). A per-session level or quarantine
/// set on one Hermes chat is not seen here; HIC-0 (observe) as the default refuses every write.
pub(crate) const NODE_MCP_SESSION: &str = "hermes-node-mcp";

/// The node write tools the owner's sign-off exposes to Hermes: every non-read tool in today's
/// catalog (the 11 the sign-off packet lists), each gated here.
pub(crate) const WRITE_TOOLS: &[&str] = &[
    "tx_propose",
    "deploy_propose",
    "faucet_request",
    "pin_add",
    "anchor_propose",
    "cluster_join",
    "cluster_share",
    "invite_create",
    "invite_revoke",
    "hermes_session_send",
    "hermes_session_stop",
];

/// Who is calling, from the node MCP caller (never from the agent's arguments).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GateCaller {
    pub session_id: String,
    pub agent_id: String,
    /// The session read untrusted content (the sidecar's `hic: required`).
    pub tainted: bool,
}

/// What the dispatch does with one write call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GateOutcome {
    /// Refused before anything is queued; the text says why (shown to the agent).
    Refuse(String),
    /// On to the node server's approval card or SignatureCeremony: the member is asked. `asked` is
    /// why (the engine's reason, or that a write the policy would allow still asks). Nothing was
    /// spent or recorded as allowed.
    Propose { asked: String },
}

/// The HIC class of node tool `name` of `kind`; `None` for a read.
pub(crate) fn class_for(name: &str, kind: ToolKind) -> Option<ActionClass> {
    if kind == ToolKind::Read {
        return None;
    }
    Some(match name {
        "tx_propose" | "deploy_propose" | "anchor_propose" => ActionClass::ChainTxPropose,
        "faucet_request" => ActionClass::FaucetRequest,
        // Membership of a group and who may join it are grant changes.
        "cluster_join" | "invite_create" | "invite_revoke" => ActionClass::GrantChange,
        // Keeping or sharing a file sends it to other machines.
        "pin_add" | "cluster_share" => ActionClass::NetEgress,
        // Any other write the catalog gains is judged as a chain effect until it is classed here:
        // the strictest route (the ceremony), never an allow.
        _ => ActionClass::ChainTxPropose,
    })
}

fn chain_id_of(args: &Value) -> Option<u64> {
    args.get("chainId")
        .or_else(|| args.get("chain_id"))
        .and_then(Value::as_u64)
}

/// The engine request for one write call, or `None` for a read.
pub(crate) fn request_for(
    caller: &GateCaller,
    name: &str,
    kind: ToolKind,
    args: &Value,
) -> Option<ActionRequest> {
    let class = class_for(name, kind)?;
    Some(ActionRequest {
        session_id: caller.session_id.clone(),
        agent_id: caller.agent_id.clone(),
        harness: Harness::Hermes,
        class,
        scope: ActionScope {
            tool: Some(name.to_string()),
            chain_id: chain_id_of(args),
            ..Default::default()
        },
        cost: ActionCost {
            ops: 1,
            ..Default::default()
        },
        tainted: caller.tainted,
        // The node MCP caller runs outside the L2 sandbox.
        in_sandbox: false,
        command_checked: false,
        summary: format!("node tool {name}"),
    })
}

/// The gate for one call: `None` for a read (not gated here), else the matrix's answer for the
/// session's policy from `source` (the L2 level and envelope stores). Pure over `source`: it
/// never spends an envelope operation or writes a decision record.
pub(crate) fn gate(
    source: &dyn PolicySource,
    caller: &GateCaller,
    name: &str,
    kind: ToolKind,
    args: &Value,
    now_ms: u64,
) -> Option<GateOutcome> {
    let req = request_for(caller, name, kind, args)?;
    let policy = source.policy(&req.session_id, now_ms);
    Some(match evaluate(&policy, &req, now_ms) {
        Verdict::Deny { reason, .. } => {
            GateOutcome::Refuse(format!("{name} was not run: {reason}. Nothing was queued."))
        }
        Verdict::Ask { reason, .. } => GateOutcome::Propose { asked: reason },
        Verdict::Allow { .. } => GateOutcome::Propose {
            asked: format!("{name} is inside the session's policy, but a node write tool always asks the member"),
        },
    })
}

/// The caller the gate judges for a Hermes node MCP call. Tainted always: the node server cannot
/// see whether the chat read untrusted content, so it never lets an HIC-2 envelope stand in for
/// the member (a taint only ever turns an allow into an ask; it never refuses).
pub(crate) fn hermes_caller(_ctx: &CallerCtx) -> GateCaller {
    GateCaller {
        session_id: NODE_MCP_SESSION.to_string(),
        agent_id: "hermes".to_string(),
        tainted: true,
    }
}

/// The write gate the node MCP server calls for every write by Hermes's own connect token,
/// over `source`.
pub(crate) fn write_gate_over(source: Arc<dyn PolicySource>) -> Arc<WriteGate> {
    Arc::new(
        move |ctx: &CallerCtx, name: &str, kind: ToolKind, args: &Value, now_ms: u64| {
            gate(
                source.as_ref(),
                &hermes_caller(ctx),
                name,
                kind,
                args,
                now_ms,
            )
        },
    )
}

/// A gate that refuses every write, with `why` (the level store could not be opened). Fail
/// closed: nothing is queued.
pub(crate) fn refusing_gate(why: String) -> Arc<WriteGate> {
    Arc::new(
        move |_: &CallerCtx, name: &str, kind: ToolKind, _: &Value, _: u64| {
            (kind != ToolKind::Read).then(|| {
                GateOutcome::Refuse(format!(
                    "{name} was not run: the HIC level store is not available ({why}). Nothing was queued."
                ))
            })
        },
    )
}

/// The app's write gate: [`write_gate_over`] the level store under `<app data>/agent`. A store
/// that cannot be opened gives [`refusing_gate`].
pub(crate) fn write_gate_for_app<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Arc<WriteGate> {
    match crate::lanes::l2::hic::store::LevelStore::for_app(app) {
        Ok(store) => write_gate_over(Arc::new(store)),
        Err(e) => refusing_gate(e),
    }
}
