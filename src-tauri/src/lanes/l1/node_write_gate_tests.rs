//! L1-WP18a (owner sign-off 2026-11-30 ~05:00Z, relayed by the lead): every Hermes node write tool
//! is gated per call by the L2 HIC engine at the session's level. A denial refuses the call before
//! anything is queued; HIC-1 only ever proposes (the member's card or SignatureCeremony decides);
//! a read is not gated here (CH-8 keeps reads as they are).

use super::node_write_gate::{class_for, gate, request_for, GateCaller, GateOutcome, WRITE_TOOLS};
use crate::lanes::l2::hic::action::{ActionClass, ActionRequest};
use crate::lanes::l2::hic::engine::{PolicySource, SessionPolicy};
use crate::lanes::l2::hic::envelope::SpendCaps;
use crate::lanes::l2::hic::level::{HicLevel, LevelRead};
use crate::node_mcp_tools::{tool, ToolKind, TOOLS};
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

struct Fixed(SessionPolicy);
impl PolicySource for Fixed {
    fn policy(&self, _: &str, _: u64) -> SessionPolicy {
        self.0.clone()
    }
    fn consume_envelope(
        &self,
        _: &ActionRequest,
        _: &str,
        _: &SpendCaps,
        _: u64,
    ) -> Result<u32, String> {
        Err("no envelope".into())
    }
}

fn source(level: LevelRead) -> Fixed {
    Fixed(SessionPolicy {
        level,
        envelope: None,
        worktree: None,
        caps: SpendCaps::default(),
    })
}

fn caller() -> GateCaller {
    GateCaller {
        session_id: "hermes-1".into(),
        agent_id: "hermes".into(),
        tainted: false,
    }
}

#[test]
fn every_write_tool_in_the_catalog_has_an_hic_class_and_no_read_does() {
    for t in TOOLS {
        match t.kind {
            ToolKind::Read => assert_eq!(class_for(t.name, t.kind), None, "{} is a read", t.name),
            _ => assert!(
                class_for(t.name, t.kind).is_some(),
                "{} has no HIC class",
                t.name
            ),
        }
    }
    for name in WRITE_TOOLS {
        let t = tool(name).unwrap_or_else(|| panic!("{name} is in the node catalog"));
        assert_ne!(t.kind, ToolKind::Read, "{name}");
    }
    // WRITE_TOOLS is exactly the catalog's non-read tools (the 11 the sign-off packet lists), so a
    // write added later fails here until it is listed and reviewed.
    let mut catalog: Vec<&str> = crate::node_mcp_tools::all_tools()
        .filter(|t| t.kind != ToolKind::Read)
        .map(|t| t.name)
        .collect();
    let mut listed: Vec<&str> = WRITE_TOOLS.to_vec();
    catalog.sort_unstable();
    listed.sort_unstable();
    assert_eq!(listed, catalog);
    assert_eq!(WRITE_TOOLS.len(), 11);
    assert_eq!(
        class_for("tx_propose", ToolKind::Signature),
        Some(ActionClass::ChainTxPropose)
    );
    assert_eq!(
        class_for("deploy_propose", ToolKind::Signature),
        Some(ActionClass::ChainTxPropose)
    );
    assert_eq!(
        class_for("faucet_request", ToolKind::Budgeted),
        Some(ActionClass::FaucetRequest)
    );
}

#[test]
fn each_write_tool_is_refused_when_the_engine_denies() {
    // HIC-0 (observe) and a quarantined session deny every effect.
    for level in [
        LevelRead::Set(HicLevel::Observe),
        LevelRead::Set(HicLevel::Quarantined),
    ] {
        let e = source(level.clone());
        for name in WRITE_TOOLS {
            let t = tool(name).expect("tool");
            match gate(&e, &caller(), t.name, t.kind, &json!({}), 1_000) {
                Some(GateOutcome::Refuse(why)) => assert!(!why.is_empty(), "{name}"),
                other => panic!("{name} at {level:?}: {other:?}"),
            }
        }
    }
}

#[test]
fn hic_1_only_proposes() {
    let e = source(LevelRead::Set(HicLevel::ApproveEach));
    for name in WRITE_TOOLS {
        let t = tool(name).expect("tool");
        let out = gate(&e, &caller(), t.name, t.kind, &json!({}), 1_000);
        assert!(
            matches!(out, Some(GateOutcome::Propose { .. })),
            "{name} at HIC-1 goes to the member's card or ceremony, never straight to an effect: {out:?}"
        );
    }
    // No answer yet and an unreadable level store both mean HIC-1 (H-9, H-10).
    for level in [
        LevelRead::NoAnswer,
        LevelRead::Unreadable("bad json".into()),
    ] {
        let t = tool("tx_propose").expect("tool");
        let out = gate(&source(level), &caller(), t.name, t.kind, &json!({}), 1_000);
        assert!(matches!(out, Some(GateOutcome::Propose { .. })), "{out:?}");
    }
}

#[test]
fn reads_are_not_gated_here() {
    let e = source(LevelRead::Set(HicLevel::Observe));
    let t = tool("node_status").expect("tool");
    assert_eq!(gate(&e, &caller(), t.name, t.kind, &json!({}), 1_000), None);
}

#[test]
fn the_request_names_the_tool_the_caller_and_the_chain() {
    let t = tool("tx_propose").expect("tool");
    let r = request_for(
        &caller(),
        t.name,
        t.kind,
        &json!({"to": "0x00", "chainId": 40204}),
    )
    .expect("a write");
    assert_eq!(r.session_id, "hermes-1");
    assert_eq!(r.agent_id, "hermes");
    assert_eq!(r.scope.tool.as_deref(), Some("tx_propose"));
    assert_eq!(r.scope.chain_id, Some(40204));
    assert!(!r.in_sandbox, "the node MCP caller is not sandboxed");
}

/// Review (reviewer-J @42a9da39): a node write tool always reaches the member's card or ceremony,
/// so the gate must never spend an envelope operation or write an "allowed within budget" record
/// for it, even where the engine's matrix would allow it (HIC-2 with an envelope that covers the
/// class). The member's own decision is recorded by the card; the gate says it asked.
struct Spendable {
    policy: SessionPolicy,
    uses: Arc<AtomicU64>,
}
impl PolicySource for Spendable {
    fn policy(&self, _: &str, _: u64) -> SessionPolicy {
        self.policy.clone()
    }
    fn consume_envelope(
        &self,
        _: &ActionRequest,
        _: &str,
        _: &SpendCaps,
        _: u64,
    ) -> Result<u32, String> {
        self.uses.fetch_add(1, Ordering::SeqCst);
        Ok(9)
    }
}

fn hic2_covering(class: ActionClass) -> SessionPolicy {
    SessionPolicy {
        level: LevelRead::Set(HicLevel::Envelope),
        envelope: Some(crate::lanes::l2::hic::envelope::Envelope {
            id: "env-1".into(),
            action_classes: vec![class],
            scope_roots: vec![],
            max_ops: 10,
            ops_used: 0,
            max_wall_ms: 60_000,
            wall_used_ms: 0,
            expires_at_ms: u64::MAX,
            model_spend_micro_usd: 0,
            model_spent_micro_usd: 0,
            faucet: true,
            taint: crate::lanes::l2::hic::envelope::TaintRule::Strict,
        }),
        worktree: None,
        // The faucet window has a request left, so the envelope covers faucet_request.
        caps: SpendCaps {
            faucet_available: true,
            ..SpendCaps::default()
        },
    }
}

#[test]
fn at_hic_2_a_covered_write_asks_without_spending_the_envelope_or_recording_an_allow() {
    // faucet_request is the node write an HIC-2 envelope can cover today (pin_add and
    // cluster_share are NetEgress, which an envelope covers only for a named host, and the node
    // tool request names none).
    let (name, class) = ("faucet_request", ActionClass::FaucetRequest);
    let uses = Arc::new(AtomicU64::new(0));
    let src = Spendable {
        policy: hic2_covering(class),
        uses: uses.clone(),
    };
    let t = tool(name).expect("in the catalog");
    // The gate takes only a policy source: it holds no DecisionRecorder, so it cannot write an
    // allow record at all; the envelope use is the source's, counted here.
    let out = gate(&src, &caller(), name, t.kind, &json!({}), 1_000);
    assert!(
        matches!(out, Some(GateOutcome::Propose { .. })),
        "{name}: {out:?}"
    );
    assert_eq!(
        uses.load(Ordering::SeqCst),
        0,
        "{name}: an envelope op was spent"
    );
    // The matrix would allow it (so this is the arm review J named), and the member still decides.
    let req = request_for(&caller(), name, t.kind, &json!({})).expect("a write");
    assert!(
        matches!(
            crate::lanes::l2::hic::engine::evaluate(&hic2_covering(class), &req, 1_000),
            crate::lanes::l2::hic::engine::Verdict::Allow { .. }
        ),
        "{name}: the fixture must reach the Allow arm"
    );
}

// --- L0-WP09v: the gate as the app's node MCP server runs it, with HERMES_NODE_WRITE_TOOLS on ---
//
// The server is built the way `node_mcp::build_node_mcp_state` builds it
// (`NodeMcpState::with_write_gate` over `write_gate_over`), Hermes's connect token is the one
// `hermes_token` issues, and each call carries the caller the HTTP transport builds from that
// token (`TokenStore::verify`). The backend records every effect the server could cause: a
// ceremony opened (the member's signature card), a ceremony closed, a faucet call. Approving and
// running an action happen only in the app's `node_mcp_decide` command, on the member's click.

use super::node_write_gate::{hermes_caller, refusing_gate, write_gate_over, NODE_MCP_SESSION};
use crate::node_mcp::NodeMcpState;
use crate::node_mcp_approvals::RequestState;
use crate::node_mcp_protocol::{CallerCtx, NodeBackend, ProposedSignature, RpcRead};
use crate::node_mcp_token::TokenStore;
use crate::node_mcp_tools::all_tools;
use serde_json::Value;
use std::sync::Mutex;

#[derive(Default)]
struct Effects {
    opened: Mutex<Vec<String>>,
    closed: Mutex<Vec<String>>,
    faucet: Mutex<Vec<String>>,
    next: AtomicU64,
}

impl Effects {
    fn open(&self, what: &str) -> ProposedSignature {
        let id = format!("c{}", self.next.fetch_add(1, Ordering::SeqCst) + 1);
        self.opened
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!("{what}:{id}"));
        ProposedSignature {
            ceremony_id: id.clone(),
            ceremony: json!({"id": id, "requiresRawAck": false}),
        }
    }
    fn count(m: &Mutex<Vec<String>>) -> usize {
        m.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

impl NodeBackend for Effects {
    fn node_status(&self) -> Result<Value, String> {
        Ok(json!({"state": "running"}))
    }
    fn rpc_read(&self, method: &str, _params: Value) -> Result<RpcRead, String> {
        Err(format!("no chain in this test ({method})"))
    }
    fn wallet_address(&self) -> Result<String, String> {
        Ok("0x00000000000000000000000000000000000000aa".into())
    }
    fn memory_search(&self, _: &str, _: &str, _: usize) -> Result<Value, String> {
        Ok(json!({"hits": []}))
    }
    fn groups(&self) -> Result<Value, String> {
        Ok(json!({"groups": []}))
    }
    fn cluster_status(&self, group: &str) -> Result<Value, String> {
        Ok(json!({"groupId": group}))
    }
    fn cluster_peers(&self, _: &str) -> Result<Value, String> {
        Ok(json!({"peers": []}))
    }
    fn invites(&self, _: &str) -> Result<Value, String> {
        Ok(json!({"invites": []}))
    }
    fn propose_transaction(
        &self,
        _origin: &str,
        _to: &str,
        _value_wei: u128,
        _data: &str,
    ) -> Result<ProposedSignature, String> {
        Ok(self.open("tx"))
    }
    fn close_ceremony(&self, ceremony_id: &str) {
        self.closed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ceremony_id.to_string());
    }
    fn faucet_request(&self, origin: &str, _initcode_hash: &str) -> Result<Value, String> {
        self.faucet
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(origin.to_string());
        Ok(json!({"outcome": "not_granted"}))
    }
    fn devices(&self) -> Result<Value, String> {
        Ok(json!({"links": []}))
    }
    fn pins(&self) -> Result<Value, String> {
        Ok(json!({"pins": []}))
    }
    fn propose_deploy(
        &self,
        _origin: &str,
        _bytecode: &str,
        _constructor_args: &str,
        _value_wei: u128,
        _gas: Option<u64>,
    ) -> Result<ProposedSignature, String> {
        Ok(self.open("deploy"))
    }
    fn anchor_ready(&self) -> Result<(), String> {
        Ok(())
    }
    fn contract_abi(&self, address: &str) -> Result<Value, String> {
        Ok(json!({"address": address, "status": "not verified"}))
    }
}

/// Valid arguments for every write tool in today's catalog; a tool added later fails here until
/// it has a line, so the properties below always cover the whole catalog.
fn args_for(name: &str) -> Value {
    match name {
        "tx_propose" => {
            json!({"to": "0x0000000000000000000000000000000000000002", "value_wei": "1"})
        }
        "deploy_propose" => json!({"bytecode": "0x6000"}),
        "pin_add" => json!({"cid": "bafybeigdyrzt5"}),
        "anchor_propose" => json!({}),
        "cluster_join" => json!({"group": "grp_a"}),
        "cluster_share" => json!({"group": "grp_a", "cid": "bafybeigdyrzt5"}),
        "invite_create" => json!({"group": "grp_a", "for_handle": "@ana"}),
        "invite_revoke" => json!({"group": "grp_a", "invite_id": "0123456789abcdef"}),
        "faucet_request" => json!({"initcode_hash": format!("0x{}", "ab".repeat(32))}),
        "hermes_session_send" => json!({"session": "s1-ab", "text": "hi"}),
        "hermes_session_stop" => json!({"session": "s1-ab"}),
        other => panic!("{other} is a write tool with no test arguments: add it to args_for"),
    }
}

/// The write tools that wait for the member's card when Hermes calls them: every one (D-5). The
/// two Signature tools open a SignatureCeremony; the rest, faucet_request included, an approval
/// request.
fn carded_writes() -> Vec<&'static crate::node_mcp_tools::ToolDef> {
    all_tools().filter(|t| t.kind != ToolKind::Read).collect()
}

/// The app's server over `effects`, gated by the production closure over `level`, and the caller
/// the transport builds for Hermes's own token.
fn hermes_server(effects: &Arc<Effects>, level: LevelRead) -> (NodeMcpState, CallerCtx) {
    let gate = write_gate_over(Arc::new(source(level)));
    let state = NodeMcpState::with_write_gate(effects.clone(), TokenStore::in_memory(), None, gate);
    let token = state.hermes_token(None).expect("a Hermes token");
    let auth = state
        .shared()
        .tokens
        .verify(token.expose(), 1)
        .expect("the token verifies");
    let ctx = CallerCtx {
        token_id: auth.id,
        token_label: auth.label,
        read_only: auth.read_only,
        client_name: Some("hermes".into()),
    };
    (state, ctx)
}

fn call_tool(state: &NodeMcpState, ctx: &CallerCtx, name: &str, args: Value) -> Value {
    state
        .shared()
        .core
        .dispatch(
            ctx,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}),
        )
        .expect("a reply")["result"]
        .clone()
}

fn pending(state: &NodeMcpState) -> Vec<crate::node_mcp_approvals::McpRequest> {
    let core = &state.shared().core;
    core.inbox().list(core.now()).0
}

#[test]
fn l0_wp09v_hermes_gets_a_full_token_and_is_offered_every_write_tool() {
    const { assert!(crate::hermes_mcp::HERMES_NODE_WRITE_TOOLS) };
    let effects = Arc::new(Effects::default());
    let (state, ctx) = hermes_server(&effects, LevelRead::Set(HicLevel::ApproveEach));
    assert!(
        !ctx.read_only,
        "the signed-off flag issues Hermes a full token"
    );
    assert_eq!(ctx.token_label, crate::hermes_mcp::HERMES_NODE_TOKEN_LABEL);
    let listed = state
        .shared()
        .core
        .dispatch(
            &ctx,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}),
        )
        .expect("a reply");
    let names: Vec<String> = listed["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect();
    for t in all_tools().filter(|t| t.kind != ToolKind::Read) {
        assert!(
            names.iter().any(|n| n == t.name),
            "{} is not offered",
            t.name
        );
    }
}

#[test]
fn l0_wp09v_no_hermes_write_runs_without_the_members_approval_at_any_level() {
    // HIC-1, no answer and an unreadable store (both HIC-1), HIC-2 with an envelope that would
    // cover the class, and HIC-3: every carded write only becomes a pending request.
    let levels = [
        LevelRead::Set(HicLevel::ApproveEach),
        LevelRead::NoAnswer,
        LevelRead::Unreadable("bad json".into()),
        LevelRead::Set(HicLevel::Envelope),
        LevelRead::Set(HicLevel::Sandboxed),
    ];
    let writes = carded_writes();
    assert!(
        writes.len() >= 10,
        "the catalog's carded writes: {}",
        writes.len()
    );
    for level in levels {
        let effects = Arc::new(Effects::default());
        let (state, ctx) = hermes_server(&effects, level.clone());
        for t in &writes {
            let r = call_tool(&state, &ctx, t.name, args_for(t.name));
            assert_ne!(r["isError"], json!(true), "{} at {level:?}: {r}", t.name);
            assert_eq!(
                r["structuredContent"]["state"], "pending",
                "{} at {level:?}: the member decides",
                t.name
            );
        }
        let queued = pending(&state);
        assert_eq!(
            queued.len(),
            writes.len(),
            "{level:?}: one request per write"
        );
        assert!(
            queued.iter().all(|q| q.state == RequestState::Pending),
            "{level:?}: nothing was approved or run"
        );
        // The two signature tools opened their ceremony (the member's signature card); nothing
        // was signed (this server cannot sign) and no faucet was asked.
        let signatures = writes
            .iter()
            .filter(|t| t.kind == ToolKind::Signature)
            .count();
        assert_eq!(Effects::count(&effects.opened), signatures, "{level:?}");
        assert_eq!(Effects::count(&effects.faucet), 0, "{level:?}");
    }
}

#[test]
fn l0_wp09v_a_declined_card_refuses_the_write_and_nothing_can_run_it_after() {
    let effects = Arc::new(Effects::default());
    let (state, ctx) = hermes_server(&effects, LevelRead::Set(HicLevel::ApproveEach));
    for t in carded_writes() {
        call_tool(&state, &ctx, t.name, args_for(t.name));
    }
    let inbox = state.shared().core.inbox().clone();
    for q in pending(&state) {
        // The member's Decline on the card (node_mcp_decide with approve = false).
        let (decided, _) = inbox.begin_decision(&q.id, false, 5).expect("decline");
        assert!(
            matches!(decided.state, RequestState::Rejected { .. }),
            "{}: {:?}",
            q.summary,
            decided.state
        );
        // A declined request can never be approved, started or given a result afterwards.
        assert!(
            inbox.begin_decision(&q.id, true, 6).is_err(),
            "{}",
            q.summary
        );
        assert!(
            inbox.finish(&q.id, Ok(json!({"ran": true})), 7).is_none(),
            "{}",
            q.summary
        );
        // Hermes is told it was declined.
        let s = call_tool(&state, &ctx, "request_status", json!({"id": q.id}));
        assert_eq!(
            s["structuredContent"]["state"], "rejected",
            "{}: {s}",
            q.summary
        );
    }
    assert!(pending(&state)
        .iter()
        .all(|q| matches!(q.state, RequestState::Rejected { .. })));
    assert_eq!(Effects::count(&effects.faucet), 0);
}

#[test]
fn l0_wp09v_hic_0_or_a_quarantine_refuses_every_hermes_write_before_anything_is_queued() {
    for level in [
        LevelRead::Set(HicLevel::Observe),
        LevelRead::Set(HicLevel::Quarantined),
    ] {
        let effects = Arc::new(Effects::default());
        let (state, ctx) = hermes_server(&effects, level.clone());
        for t in all_tools().filter(|t| t.kind != ToolKind::Read) {
            let r = call_tool(&state, &ctx, t.name, args_for(t.name));
            assert_eq!(r["isError"], json!(true), "{} at {level:?}: {r}", t.name);
            let text = r["content"][0]["text"].as_str().unwrap_or_default();
            assert!(text.contains("Nothing was queued"), "{}: {text}", t.name);
        }
        assert!(pending(&state).is_empty(), "{level:?}");
        assert_eq!(
            Effects::count(&effects.opened),
            0,
            "{level:?}: no ceremony opened"
        );
        assert_eq!(
            Effects::count(&effects.faucet),
            0,
            "{level:?}: no faucet call"
        );
        // Reads still answer.
        let r = call_tool(&state, &ctx, "node_status", json!({}));
        assert_ne!(r["isError"], json!(true), "{r}");
    }
}

#[test]
fn l0_wp09v_a_level_store_that_cannot_be_opened_refuses_every_write() {
    let effects = Arc::new(Effects::default());
    let gate = refusing_gate("no app data folder".into());
    let state = NodeMcpState::with_write_gate(effects.clone(), TokenStore::in_memory(), None, gate);
    let token = state.hermes_token(None).expect("token");
    let auth = state
        .shared()
        .tokens
        .verify(token.expose(), 1)
        .expect("verifies");
    let ctx = CallerCtx {
        token_id: auth.id,
        token_label: auth.label,
        read_only: auth.read_only,
        client_name: None,
    };
    for t in all_tools().filter(|t| t.kind != ToolKind::Read) {
        let r = call_tool(&state, &ctx, t.name, args_for(t.name));
        assert_eq!(r["isError"], json!(true), "{}", t.name);
    }
    assert!(pending(&state).is_empty());
    assert_eq!(
        Effects::count(&effects.opened) + Effects::count(&effects.faucet),
        0
    );
}

#[test]
fn l0_wp09v_hermes_faucet_request_waits_for_the_members_card_and_a_decline_sends_nothing() {
    // D-5: Hermes's faucet_request is a card like every other write. Nothing reaches the faucet
    // until the member approves (node_mcp_decide runs it, under the faucet's own rules); a
    // declined card never does. At HIC-0 it is refused before any card.
    let t = tool("faucet_request").expect("in the catalog");
    assert_eq!(t.kind, ToolKind::Budgeted);
    let effects = Arc::new(Effects::default());
    let (state, ctx) = hermes_server(&effects, LevelRead::Set(HicLevel::ApproveEach));
    let r = call_tool(&state, &ctx, t.name, args_for(t.name));
    assert_eq!(r["structuredContent"]["state"], "pending", "{r}");
    assert_eq!(
        Effects::count(&effects.faucet),
        0,
        "nothing before the member decides"
    );
    let queued = pending(&state);
    assert_eq!(queued.len(), 1);
    assert!(
        queued[0].summary.contains("faucet"),
        "{}",
        queued[0].summary
    );
    assert_eq!(queued[0].origin, "mcp:Hermes (built-in) via hermes");
    match &queued[0].kind {
        crate::node_mcp_approvals::RequestKind::Action {
            action:
                crate::node_mcp_approvals::McpAction::FaucetRequest {
                    initcode_hash,
                    origin,
                },
        } => {
            assert_eq!(initcode_hash, &format!("0x{}", "ab".repeat(32)));
            assert_eq!(origin, "mcp:Hermes (built-in) via hermes");
        }
        other => panic!("not a faucet card: {other:?}"),
    }
    let inbox = state.shared().core.inbox().clone();
    inbox
        .begin_decision(&queued[0].id, false, 5)
        .expect("decline");
    assert!(inbox.begin_decision(&queued[0].id, true, 6).is_err());
    assert_eq!(
        Effects::count(&effects.faucet),
        0,
        "a declined card sends nothing"
    );
    // A bad hash queues nothing.
    let bad = call_tool(&state, &ctx, t.name, json!({"initcode_hash": "0x12"}));
    assert_eq!(bad["isError"], json!(true), "{bad}");
    assert_eq!(pending(&state).len(), 1);
    // HIC-0: refused before any card.
    let effects = Arc::new(Effects::default());
    let (state, ctx) = hermes_server(&effects, LevelRead::Set(HicLevel::Observe));
    call_tool(&state, &ctx, t.name, args_for(t.name));
    assert!(pending(&state).is_empty());
    assert_eq!(Effects::count(&effects.faucet), 0);
}

#[test]
fn l0_wp09v_other_clients_keep_the_faucet_grant_as_their_consent() {
    // A member's own MCP client (not Hermes's reserved token) is unchanged: its faucet_request
    // goes to the faucet at once, whose rules (the member's grant) decide.
    let effects = Arc::new(Effects::default());
    let state = NodeMcpState::with_write_gate(
        effects.clone(),
        TokenStore::in_memory(),
        None,
        write_gate_over(Arc::new(source(LevelRead::Set(HicLevel::ApproveEach)))),
    );
    let ctx = CallerCtx {
        token_id: "member".into(),
        token_label: "Claude Code".into(),
        read_only: false,
        client_name: None,
    };
    call_tool(&state, &ctx, "faucet_request", args_for("faucet_request"));
    assert_eq!(Effects::count(&effects.faucet), 1);
    assert!(pending(&state).is_empty());
}

#[test]
fn l0_wp09v_the_server_judges_hermes_as_tainted_at_the_default_level() {
    let ctx = CallerCtx {
        token_id: "t".into(),
        token_label: crate::hermes_mcp::HERMES_NODE_TOKEN_LABEL.into(),
        read_only: false,
        client_name: None,
    };
    let c = hermes_caller(&ctx);
    assert_eq!(c.session_id, NODE_MCP_SESSION);
    assert_eq!(c.agent_id, "hermes");
    assert!(c.tainted, "an envelope never stands in for the member here");
}
