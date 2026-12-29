//! L2-WP16: publishing on 40204 as an agent tool (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP16).
//!
//! The publish tool is the existing node MCP `deploy_propose` (`node_mcp_tools.rs`, L1) under the
//! HIC engine: class `Publish40204`, which the engine always answers with
//! `Ask { SignatureCeremony }` (H-1; `engine_tests::publishing_on_40204_asks_the_ceremony_at_every_proposing_level`)
//! and denies at HIC-0. The agent can propose; only the member's approval in the ceremony signs.
//!
//! Order for one call, so a NOT READY contract never reaches an approval:
//! 1. [`publish_preflight`]: the D-4 gate must be READY for exactly these init-code bytes, or the
//!    call is refused naming the failing items, before the engine is asked;
//! 2. [`publish_request`] goes to `engine::decide`;
//! 3. on `Ask`, `contract_deploy::propose_deploy` opens the ceremony through
//!    `GateStore::open_ceremony` (re-checked under the store lock) with [`publish_origin`] as its
//!    origin, and [`publish_approval`] is the `hic://approval-requested` event. That event (and any
//!    notification built from it) carries a summary and a deep link to the ceremony sheet, never an
//!    approve action (F-13).
//!
//! Status: implemented and unit-tested, not exposed. The node MCP write tools stay off until the
//! owner signs off `HERMES_NODE_WRITE_TOOLS` (08 Open 3), and L1's MCP gateway calls these per
//! call. No edit to `contract_deploy.rs`, the gate or the ceremony. Rule 3: nothing here signs.
#![cfg_attr(not(test), allow(dead_code))]

use crate::deploy_gate::{initcode_from_hex, initcode_hash, GateStore};
use crate::lanes::l2::hic::action::{ActionClass, ActionCost, ActionRequest, ActionScope, Harness};
use crate::lanes::l2::hic::engine::ApprovalRoute;
use crate::lanes::l2::hic::ipc::{approval_requested, HicApprovalRequested};

/// The node MCP tool that publishes (opens a deploy ceremony on 40204).
pub(crate) const PUBLISH_TOOL: &str = "deploy_propose";
/// Citrate's chain id, from the network profile (never a literal here: K6).
pub(crate) use crate::rpc::CITRATE_CHAIN_ID;
/// The longest origin shown in the ceremony sheet.
const MAX_ORIGIN_CHARS: usize = 140;

/// Whether `tool` is the publish tool.
pub(crate) fn is_publish_tool(tool: &str) -> bool {
    tool == PUBLISH_TOOL
}

/// Who is calling: from the session, never from the agent's arguments.
pub(crate) struct PublishCaller<'a> {
    pub session_id: &'a str,
    pub agent_id: &'a str,
    pub harness: Harness,
    pub tainted: bool,
    /// From the session's launch record.
    pub in_sandbox: bool,
}

/// Step 1: the gate must be READY for the init code of (`bytecode_hex`, `constructor_args_hex`).
/// `Ok` is that init code's hash; `Err` names the failing items (or that no record exists).
pub(crate) fn publish_preflight(
    gate: &GateStore,
    bytecode_hex: &str,
    constructor_args_hex: Option<&str>,
) -> Result<String, String> {
    let initcode = initcode_from_hex(bytecode_hex, constructor_args_hex)?;
    gate.require_ready(&initcode)?;
    Ok(initcode_hash(&initcode))
}

/// Step 2: the engine request for publishing the init code `initcode_hash` on 40204.
pub(crate) fn publish_request(caller: &PublishCaller<'_>, initcode_hash: &str) -> ActionRequest {
    ActionRequest {
        session_id: caller.session_id.to_string(),
        agent_id: caller.agent_id.to_string(),
        harness: caller.harness.clone(),
        class: ActionClass::Publish40204,
        scope: ActionScope {
            chain_id: Some(CITRATE_CHAIN_ID),
            tool: Some(PUBLISH_TOOL.to_string()),
            ..Default::default()
        },
        cost: ActionCost {
            ops: 1,
            ..Default::default()
        },
        tainted: caller.tainted,
        in_sandbox: caller.in_sandbox,
        command_checked: false,
        summary: format!(
            "publish the contract with init code {initcode_hash} on Citrate ({CITRATE_CHAIN_ID})"
        ),
    }
}

/// The ceremony's origin: the agent and its session, so the member sees who proposed it.
/// Control and bidi characters are dropped (the sheet shows it as-is).
pub(crate) fn publish_origin(session_id: &str, agent_id: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .filter(|c| !crate::node_mcp_tools::is_unsafe_display_char(*c))
            .take(48)
            .collect()
    };
    format!("agent session {} ({})", clean(session_id), clean(agent_id))
        .chars()
        .take(MAX_ORIGIN_CHARS)
        .collect()
}

/// Step 3: the approval event for a publish: routed to the ceremony, a summary and a deep link,
/// no action. Refused for a malformed approval id.
pub(crate) fn publish_approval(
    approval_id: &str,
    session_id: &str,
    initcode_hash: &str,
) -> Result<HicApprovalRequested, String> {
    approval_requested(
        approval_id,
        session_id,
        ApprovalRoute::SignatureCeremony,
        &format!("Sign to publish the contract with init code {initcode_hash} on Citrate"),
    )
}
