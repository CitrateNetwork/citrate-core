//! L2-WP07 core part 2 RED list (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP07, session-bound wiring):
//! `flag_off_is_always_a_card_and_posts_nothing`, `the_flag_reads_like_the_level_flag`,
//! `an_allow_posts_the_held_argv_and_cwd_once`, `the_hold_is_found_by_id_in_the_sidecars_list`,
//! `an_id_not_held_exactly_once_is_a_card`, `hic1_golden_never_posts`,
//! `taint_sources_from_the_sidecar_ask_at_hic2`, `a_hic_reason_alone_counts_as_taint`,
//! `malformed_taint_fields_count_as_tainted`, `a_decline_posts_allow_false`,
//! `a_failed_allow_post_is_a_card`, `a_failed_decline_post_stays_declined`,
//! `a_failed_record_is_a_card_and_posts_nothing`, `a_pending_list_that_is_not_a_list_is_a_card`,
//! `the_request_carries_the_session_the_command_is_held_in`.

use std::path::PathBuf;
use std::sync::Mutex;

use super::action::{ActionClass, ActionRequest};
use super::engine::{AllowBasis, DecisionRecorder, HicEngine, PolicySource, SessionPolicy};
use super::envelope::{Envelope, SpendCaps};
use super::level::{HicLevel, LevelRead};
use super::shell_auto::*;

const ROOT: &str = "/work/lemon";
const NOW: u64 = 1_000_000;

struct Fixed {
    policy: SessionPolicy,
    seen_session: Mutex<Vec<String>>,
}
impl PolicySource for Fixed {
    fn policy(&self, session_id: &str, _: u64) -> SessionPolicy {
        self.seen_session
            .lock()
            .expect("lock")
            .push(session_id.to_string());
        self.policy.clone()
    }
    fn consume_envelope(
        &self,
        _: &ActionRequest,
        _: &str,
        _: &SpendCaps,
        _: u64,
    ) -> Result<u32, String> {
        Ok(49)
    }
}

struct Rec(Result<String, String>);
impl DecisionRecorder for Rec {
    fn record_allow(
        &self,
        _: &ActionRequest,
        _: HicLevel,
        _: &AllowBasis,
        _: u64,
    ) -> Result<String, String> {
        self.0.clone()
    }
}

fn envelope() -> Envelope {
    Envelope {
        id: "env-1".into(),
        action_classes: vec![ActionClass::ShellExec],
        scope_roots: vec![PathBuf::from(ROOT)],
        max_ops: 50,
        ops_used: 0,
        max_wall_ms: 3_600_000,
        wall_used_ms: 0,
        expires_at_ms: NOW + 3_600_000,
        model_spend_micro_usd: 0,
        model_spent_micro_usd: 0,
        faucet: false,
        taint: crate::lanes::l2::hic::envelope::TaintRule::Strict,
    }
}

fn engine_with(level: HicLevel, record: Result<String, String>) -> HicEngine {
    HicEngine::new(
        Box::new(Fixed {
            policy: SessionPolicy {
                level: LevelRead::Set(level),
                envelope: Some(envelope()),
                worktree: None,
                caps: SpendCaps::default(),
            },
            seen_session: Mutex::new(Vec::new()),
        }),
        Box::new(Rec(record)),
    )
}

fn engine(level: HicLevel) -> HicEngine {
    engine_with(level, Ok("core-hic-9".into()))
}

fn held(id: &str, cwd: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id, "callId": "call_0", "tool": "shell_run", "hic": "required",
        "argv": ["forge", "test", "--match-test", "a b"],
        "resolvedProgram": "/opt/homebrew/bin/forge",
        "cwd": cwd, "timeoutSecs": 120, "expiresInSecs": 300,
        "sandbox": { "backend": "seatbelt", "enforced": true, "network": "denied",
                     "writable": [cwd], "readable_extra": [], "summary": "macOS Seatbelt" }
    })
}

type Posted = Vec<(String, bool, Vec<String>, String)>;

/// Runs the wiring with a recording `post`, which answers `answer`.
fn run(
    enabled: bool,
    e: &HicEngine,
    pending: serde_json::Value,
    id: &str,
    answer: Result<(), String>,
) -> (AutoDecideView, Posted) {
    let posted = Mutex::new(Vec::new());
    let v = auto_decide_held(
        enabled,
        e,
        "s1",
        &pending,
        id,
        NOW,
        |i: &str, allow: bool, argv: &[String], cwd: &str| {
            posted.lock().expect("lock").push((
                i.to_string(),
                allow,
                argv.to_vec(),
                cwd.to_string(),
            ));
            answer.clone()
        },
    );
    (v, posted.into_inner().expect("lock"))
}

#[test]
fn flag_off_is_always_a_card_and_posts_nothing() {
    let (v, posted) = run(
        false,
        &engine(HicLevel::Envelope),
        serde_json::json!([held("sh-7", ROOT)]),
        "sh-7",
        Ok(()),
    );
    assert_eq!(v.outcome, Outcome::Card);
    assert!(v.reason.contains(FLAG), "{}", v.reason);
    assert!(posted.is_empty());
}

#[test]
fn the_flag_reads_like_the_level_flag() {
    assert_eq!(FLAG, "CITRATE_HIC_AUTO_DECIDE");
    for off in ["0", "off", "OFF", " false ", "no"] {
        assert!(!enabled(Some(off)), "{off}");
    }
    for on in [None, Some("1"), Some("on"), Some(""), Some("yes")] {
        assert!(enabled(on), "{on:?}");
    }
}

#[test]
fn an_allow_posts_the_held_argv_and_cwd_once() {
    let (v, posted) = run(
        true,
        &engine(HicLevel::Envelope),
        serde_json::json!([held("sh-7", ROOT)]),
        "sh-7",
        Ok(()),
    );
    assert_eq!(v.outcome, Outcome::Allowed, "{}", v.reason);
    assert_eq!(v.record_id.as_deref(), Some("core-hic-9"));
    assert_eq!(
        posted,
        vec![(
            "sh-7".to_string(),
            true,
            vec![
                "forge".into(),
                "test".into(),
                "--match-test".into(),
                "a b".into()
            ],
            ROOT.to_string()
        )]
    );
}

#[test]
fn the_hold_is_found_by_id_in_the_sidecars_list() {
    let other = format!("{ROOT}/sub");
    let (v, posted) = run(
        true,
        &engine(HicLevel::Envelope),
        serde_json::json!([held("sh-6", "/etc"), held("sh-7", &other)]),
        "sh-7",
        Ok(()),
    );
    assert_eq!(v.outcome, Outcome::Allowed, "{}", v.reason);
    assert_eq!(posted.len(), 1);
    assert_eq!(posted[0].0, "sh-7");
    assert_eq!(posted[0].3, other);
}

#[test]
fn an_id_not_held_exactly_once_is_a_card() {
    for pending in [
        serde_json::json!([held("sh-6", ROOT)]),
        serde_json::json!([]),
        serde_json::json!([held("sh-7", ROOT), held("sh-7", ROOT)]),
    ] {
        let (v, posted) = run(true, &engine(HicLevel::Envelope), pending, "sh-7", Ok(()));
        assert_eq!(v.outcome, Outcome::Card);
        assert!(posted.is_empty());
    }
}

#[test]
fn a_pending_list_that_is_not_a_list_is_a_card() {
    let (v, posted) = run(
        true,
        &engine(HicLevel::Envelope),
        serde_json::json!({ "pending": [held("sh-7", ROOT)] }),
        "sh-7",
        Ok(()),
    );
    assert_eq!(v.outcome, Outcome::Card);
    assert!(posted.is_empty());
}

/// Golden: at HIC-1 the decision sequence is today's (a card for every command; core posts
/// nothing), whatever the command, folder, sandbox or envelope.
#[test]
fn hic1_golden_never_posts() {
    let e = engine(HicLevel::ApproveEach);
    let mut seq = Vec::new();
    for (id, cwd) in [("sh-1", ROOT), ("sh-2", "/etc"), ("sh-3", "/work/lemon/x")] {
        let (v, posted) = run(true, &e, serde_json::json!([held(id, cwd)]), id, Ok(()));
        assert!(posted.is_empty(), "{id}");
        seq.push(v.outcome);
    }
    assert_eq!(seq, vec![Outcome::Card, Outcome::Card, Outcome::Card]);
}

#[test]
fn taint_sources_from_the_sidecar_ask_at_hic2() {
    let mut item = held("sh-7", ROOT);
    item["taintSources"] = serde_json::json!(["web_fetch"]);
    let (v, posted) = run(
        true,
        &engine(HicLevel::Envelope),
        serde_json::json!([item]),
        "sh-7",
        Ok(()),
    );
    assert_eq!(v.outcome, Outcome::Card);
    assert!(posted.is_empty());
}

#[test]
fn a_hic_reason_alone_counts_as_taint() {
    let mut item = held("sh-7", ROOT);
    item["hicReason"] = serde_json::json!("the session read a web page");
    assert!(held_taint(&item));
    let (v, posted) = run(
        true,
        &engine(HicLevel::Envelope),
        serde_json::json!([item]),
        "sh-7",
        Ok(()),
    );
    assert_eq!(v.outcome, Outcome::Card);
    assert!(posted.is_empty());
}

#[test]
fn malformed_taint_fields_count_as_tainted() {
    let clean = held("sh-7", ROOT);
    assert!(!held_taint(&clean));
    let mut empty = clean.clone();
    empty["taintSources"] = serde_json::json!([]);
    assert!(!held_taint(&empty));
    for bad in [
        serde_json::json!("web_fetch"),
        serde_json::json!({}),
        serde_json::json!(null),
        serde_json::json!([1]),
        serde_json::json!(true),
    ] {
        let mut item = clean.clone();
        item["taintSources"] = bad.clone();
        assert!(held_taint(&item), "{bad}");
    }
    let mut item = clean;
    item["hicReason"] = serde_json::json!(7);
    assert!(held_taint(&item));
}

#[test]
fn a_decline_posts_allow_false() {
    for level in [HicLevel::Observe, HicLevel::Quarantined] {
        let (v, posted) = run(
            true,
            &engine(level),
            serde_json::json!([held("sh-7", ROOT)]),
            "sh-7",
            Ok(()),
        );
        assert_eq!(v.outcome, Outcome::Declined, "{level:?}");
        assert_eq!(posted.len(), 1);
        assert!(!posted[0].1, "{level:?} must post allow=false");
        assert_eq!(posted[0].3, ROOT);
    }
}

#[test]
fn a_failed_allow_post_is_a_card() {
    let (v, posted) = run(
        true,
        &engine(HicLevel::Envelope),
        serde_json::json!([held("sh-7", ROOT)]),
        "sh-7",
        Err("SHELL_DECISION_REFUSED: no longer waiting".into()),
    );
    assert_eq!(v.outcome, Outcome::Card);
    assert!(v.reason.contains("did not reach Hermes"), "{}", v.reason);
    assert_eq!(posted.len(), 1);
}

#[test]
fn a_failed_decline_post_stays_declined() {
    let (v, _) = run(
        true,
        &engine(HicLevel::Quarantined),
        serde_json::json!([held("sh-7", ROOT)]),
        "sh-7",
        Err("Hermes is not running; start it first".into()),
    );
    // Never a card the member could approve: the hold expires and the sidecar declines it.
    assert_eq!(v.outcome, Outcome::Declined);
    assert!(v.reason.contains("did not reach Hermes"), "{}", v.reason);
}

#[test]
fn a_failed_record_is_a_card_and_posts_nothing() {
    let (v, posted) = run(
        true,
        &engine_with(HicLevel::Envelope, Err("disk full".into())),
        serde_json::json!([held("sh-7", ROOT)]),
        "sh-7",
        Ok(()),
    );
    assert_eq!(v.outcome, Outcome::Card);
    assert!(posted.is_empty());
}

#[test]
fn outside_the_envelope_is_a_card() {
    let (v, posted) = run(
        true,
        &engine(HicLevel::Envelope),
        serde_json::json!([held("sh-7", "/etc")]),
        "sh-7",
        Ok(()),
    );
    assert_eq!(v.outcome, Outcome::Card);
    assert!(posted.is_empty());
}

#[test]
fn the_request_carries_the_session_the_command_is_held_in() {
    let src: &'static Mutex<Vec<String>> = Box::leak(Box::new(Mutex::new(Vec::new())));
    struct Spy(&'static Mutex<Vec<String>>);
    impl PolicySource for Spy {
        fn policy(&self, session_id: &str, _: u64) -> SessionPolicy {
            self.0.lock().expect("lock").push(session_id.to_string());
            SessionPolicy {
                level: LevelRead::Set(HicLevel::ApproveEach),
                envelope: None,
                worktree: None,
                caps: SpendCaps::default(),
            }
        }
        fn consume_envelope(
            &self,
            _: &ActionRequest,
            _: &str,
            _: &SpendCaps,
            _: u64,
        ) -> Result<u32, String> {
            Err("none".into())
        }
    }
    let e = HicEngine::new(Box::new(Spy(src)), Box::new(Rec(Ok("r".into()))));
    let _ = run(
        true,
        &e,
        serde_json::json!([held("sh-7", ROOT)]),
        "sh-7",
        Ok(()),
    );
    assert_eq!(*src.lock().expect("lock"), vec!["s1".to_string()]);
}
