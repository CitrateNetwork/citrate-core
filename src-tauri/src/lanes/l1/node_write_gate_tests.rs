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
    for (name, class) in [("faucet_request", ActionClass::FaucetRequest)] {
        let uses = Arc::new(AtomicU64::new(0));
        let records = Arc::new(AtomicU64::new(0));
        let engine = HicEngine::new(
            Box::new(Spendable {
                policy: hic2_covering(class),
                uses: uses.clone(),
            }),
            Box::new(Rec(records.clone())),
        );
        let t = tool(name).expect("in the catalog");
        let out = gate(&engine, &caller(), name, t.kind, &json!({}), 1_000);
        assert!(
            matches!(out, Some(GateOutcome::Propose { .. })),
            "{name}: {out:?}"
        );
        assert_eq!(uses.load(Ordering::SeqCst), 0, "{name}: an envelope op was spent");
        assert_eq!(records.load(Ordering::SeqCst), 0, "{name}: an allow was recorded");
    }
}
