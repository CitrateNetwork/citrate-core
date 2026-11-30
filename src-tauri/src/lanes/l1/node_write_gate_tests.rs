//! L1-WP18a (owner sign-off 2026-11-30 ~05:00Z, relayed by the lead): every Hermes node write tool
//! is gated per call by the L2 HIC engine at the session's level. A denial refuses the call before
//! anything is queued; HIC-1 only ever proposes (the member's card or SignatureCeremony decides);
//! a read is not gated here (CH-8 keeps reads as they are).

use super::node_write_gate::{class_for, gate, request_for, GateCaller, GateOutcome, WRITE_TOOLS};
use crate::lanes::l2::hic::action::{ActionClass, ActionRequest};
use crate::lanes::l2::hic::engine::{
    AllowBasis, DecisionRecorder, HicEngine, PolicySource, SessionPolicy,
};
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

struct Rec(Arc<AtomicU64>);
impl DecisionRecorder for Rec {
    fn record_allow(
        &self,
        _: &ActionRequest,
        _: HicLevel,
        _: &AllowBasis,
        _: u64,
    ) -> Result<String, String> {
        Ok(format!("rec-{}", self.0.fetch_add(1, Ordering::SeqCst)))
    }
}

fn engine(level: LevelRead) -> HicEngine {
    HicEngine::new(
        Box::new(Fixed(SessionPolicy {
            level,
            envelope: None,
            worktree: None,
            caps: SpendCaps::default(),
        })),
        Box::new(Rec(Arc::new(AtomicU64::new(0)))),
    )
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
        let e = engine(level.clone());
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
    let e = engine(LevelRead::Set(HicLevel::ApproveEach));
    for name in WRITE_TOOLS {
        let t = tool(name).expect("tool");
        assert_eq!(
            gate(&e, &caller(), t.name, t.kind, &json!({}), 1_000),
            Some(GateOutcome::Propose),
            "{name} at HIC-1 goes to the member's card or ceremony, never straight to an effect"
        );
    }
    // No answer yet and an unreadable level store both mean HIC-1 (H-9, H-10).
    for level in [
        LevelRead::NoAnswer,
        LevelRead::Unreadable("bad json".into()),
    ] {
        let t = tool("tx_propose").expect("tool");
        assert_eq!(
            gate(&engine(level), &caller(), t.name, t.kind, &json!({}), 1_000),
            Some(GateOutcome::Propose)
        );
    }
}

#[test]
fn reads_are_not_gated_here() {
    let e = engine(LevelRead::Set(HicLevel::Observe));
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
