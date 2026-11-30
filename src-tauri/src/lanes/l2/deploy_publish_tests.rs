//! L2-WP16 RED list (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP16): `publish_without_ready_opens_no_ceremony_at_any_level`,
//! `publish_at_hic3_still_asks_signature`, `publish_event_has_no_action`,
//! `publish_origin_names_the_agent_session`.

use std::path::PathBuf;

use super::deploy_publish::*;
use super::hic::action::{ActionClass, ActionRequest, Harness};
use super::hic::engine::{
    AllowBasis, ApprovalRoute, Decision, DecisionRecorder, HicEngine, PolicySource, SessionPolicy,
};
use super::hic::envelope::SpendCaps;
use super::hic::level::{HicLevel, LevelRead};
use crate::deploy_gate::GateStore;

const WT: &str = "/home/m/worktrees/s1";
/// A plain contract creation (PUSH1 0 PUSH1 0 RETURN).
const BYTECODE: &str = "0x60006000f3";

struct Fixed(SessionPolicy);
impl PolicySource for Fixed {
    fn policy(&self, _: &str, _: u64) -> SessionPolicy {
        self.0.clone()
    }
    /// These policies hold no envelope (Publish40204 is never an envelope class), so the
    /// fixture refuses like the engine's default source.
    fn consume_envelope(
        &self,
        _: &ActionRequest,
        _: &str,
        _: &SpendCaps,
        _: u64,
    ) -> Result<u32, String> {
        Err("no envelope store".into())
    }
}

struct Recorded;
impl DecisionRecorder for Recorded {
    fn record_allow(
        &self,
        _: &ActionRequest,
        _: HicLevel,
        _: &AllowBasis,
        _: u64,
    ) -> Result<String, String> {
        Ok("rec-1".into())
    }
}

fn engine(level: LevelRead) -> HicEngine {
    HicEngine::new(
        Box::new(Fixed(SessionPolicy {
            level,
            envelope: None,
            worktree: Some(PathBuf::from(WT)),
            caps: SpendCaps::default(),
        })),
        Box::new(Recorded),
    )
}

fn agent() -> PublishCaller<'static> {
    PublishCaller {
        session_id: "s1",
        agent_id: "agent-a",
        harness: Harness::Hermes,
        tainted: false,
        in_sandbox: true,
    }
}

fn every_level() -> Vec<LevelRead> {
    vec![
        LevelRead::Set(HicLevel::Observe),
        LevelRead::Set(HicLevel::ApproveEach),
        LevelRead::Set(HicLevel::Envelope),
        LevelRead::Set(HicLevel::Sandboxed),
        LevelRead::NoAnswer,
        LevelRead::Unreadable("damaged".into()),
    ]
}

#[test]
fn publish_without_ready_opens_no_ceremony_at_any_level() {
    let gate = GateStore::default();
    // The gate is checked before the engine is asked, so no approval and no ceremony exist.
    let err = publish_preflight(&gate, BYTECODE, None).expect_err("no READY record");
    assert!(err.contains("NOT READY") || err.contains("gate"), "{err}");
    // Even with a request built, no level turns a publish into an Allow.
    let req = publish_request(&agent(), "0xabc");
    for level in every_level() {
        let d = engine(level.clone()).decide(&req, 1);
        assert!(!matches!(d, Decision::Allow { .. }), "{level:?}: {d:?}");
    }
    // And the gate store never calls the opener without READY.
    let mut opened = false;
    let initcode = crate::deploy_gate::initcode_from_hex(BYTECODE, None).expect("initcode");
    let r = gate.open_ceremony(
        &initcode,
        || {
            opened = true;
            Err("unreachable".into())
        },
        |_| {},
    );
    assert!(r.is_err());
    assert!(!opened, "a ceremony was opened without a READY gate");
}

#[test]
fn publish_at_hic3_still_asks_signature() {
    let mut req = publish_request(&agent(), "0xabc");
    req.scope.path = Some(PathBuf::from(WT));
    for level in [
        HicLevel::Sandboxed,
        HicLevel::Envelope,
        HicLevel::ApproveEach,
    ] {
        match engine(LevelRead::Set(level)).decide(&req, 1) {
            Decision::Ask { route, .. } => {
                assert_eq!(route, ApprovalRoute::SignatureCeremony, "{level:?}")
            }
            other => panic!("{level:?}: {other:?}"),
        }
    }
}

#[test]
fn publish_request_is_a_40204_publish_from_the_agent_session() {
    let req = publish_request(&agent(), "0xabc");
    assert_eq!(req.class, ActionClass::Publish40204);
    assert_eq!(req.scope.chain_id, Some(CITRATE_CHAIN_ID));
    assert_eq!(req.scope.tool.as_deref(), Some(PUBLISH_TOOL));
    assert_eq!(
        (req.session_id.as_str(), req.agent_id.as_str()),
        ("s1", "agent-a")
    );
    assert!(req.summary.contains("0xabc"), "{}", req.summary);
    assert!(is_publish_tool("deploy_propose"));
    assert!(!is_publish_tool("tx_propose"));
}

#[test]
fn publish_event_has_no_action() {
    let ev = publish_approval("appr-1", "s1", "0xabc").expect("event");
    let v = serde_json::to_value(&ev).expect("json");
    let mut keys: Vec<&str> = v
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        vec!["approvalId", "deepLink", "route", "sessionId", "summary"]
    );
    assert_eq!(v["route"], "ceremony");
    assert_eq!(v["deepLink"], "citrate://approvals/appr-1");
    let all = v.to_string().to_lowercase();
    assert!(!all.contains("approve\""), "{all}");
    assert!(publish_approval("bad id", "s1", "0xabc").is_err());
}

#[test]
fn publish_origin_names_the_agent_session() {
    let o = publish_origin("s1", "agent-a");
    assert!(o.contains("s1") && o.contains("agent-a"), "{o}");
    assert!(o.starts_with("agent session"), "{o}");
    // The ids are shown as-is in the ceremony sheet: control characters never survive.
    let o = publish_origin("s1\u{202e}x", "a\nb");
    assert!(!o.contains('\u{202e}') && !o.contains('\n'), "{o:?}");
    assert!(publish_origin(&"x".repeat(500), "a").chars().count() <= 140);
}
