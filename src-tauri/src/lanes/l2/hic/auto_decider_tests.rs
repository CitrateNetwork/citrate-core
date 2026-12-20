//! L2-WP07 core part 1 RED list (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP07):
//! `auto_decision_carries_the_exact_argv_and_cwd`, `hic1_never_auto_decides`,
//! `hic3_requires_enforced_sandbox_summary`, `taint_asks_at_hic2`,
//! `outside_the_worktree_asks_at_hic3`, `a_malformed_pending_item_is_never_auto_allowed`,
//! `quarantine_declines`, `the_request_is_a_shell_exec_in_the_folder_shown`,
//! `a_failed_record_leaves_it_for_the_card`, `taint_inside_sandbox_at_hic3_follows_adr_q2`,
//! `the_record_names_a_windows_program_by_its_basename`.

use std::path::PathBuf;
use std::sync::Mutex;

use super::action::{ActionClass, ActionRequest, Harness};
use super::auto_decider::*;
use super::engine::{AllowBasis, DecisionRecorder, HicEngine, PolicySource, SessionPolicy};
use super::envelope::SpendCaps;
use super::level::{HicLevel, LevelRead};

const WT: &str = "/work/sessions/s1/wt";
const NOW: u64 = 1_000_000;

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
        Err("no envelope store".into())
    }
}

/// Keeps every request it records.
#[derive(Default)]
struct Seen(Mutex<Vec<ActionRequest>>);
impl DecisionRecorder for &'static Seen {
    fn record_allow(
        &self,
        req: &ActionRequest,
        _: HicLevel,
        _: &AllowBasis,
        _: u64,
    ) -> Result<String, String> {
        self.0.lock().expect("lock").push(req.clone());
        Ok("rec-1".into())
    }
}

fn engine(level: HicLevel) -> (HicEngine, &'static Seen) {
    let seen: &'static Seen = Box::leak(Box::default());
    (
        HicEngine::new(
            Box::new(Fixed(SessionPolicy {
                level: LevelRead::Set(level),
                envelope: None,
                worktree: Some(PathBuf::from(WT)),
                caps: SpendCaps::default(),
            })),
            Box::new(seen),
        ),
        seen,
    )
}

fn item(cwd: &str, enforced: Option<bool>) -> serde_json::Value {
    let mut v = serde_json::json!({
        "id": "sh-7", "callId": "call_0", "tool": "shell_run", "hic": "required",
        "argv": ["forge", "test", "--match-test", "a b"],
        "resolvedProgram": "/opt/homebrew/bin/forge",
        "cwd": cwd, "timeoutSecs": 120, "expiresInSecs": 300,
    });
    if let Some(e) = enforced {
        v["sandbox"] = serde_json::json!({
            "backend": "seatbelt", "enforced": e, "network": "denied",
            "writable": [cwd], "readable_extra": [], "summary": "macOS Seatbelt"
        });
    }
    v
}

fn caller() -> Caller<'static> {
    Caller {
        session_id: "s1",
        agent_id: "hermes",
        harness: Harness::Hermes,
        tainted: false,
    }
}

#[test]
fn auto_decision_carries_the_exact_argv_and_cwd() {
    let (e, _) = engine(HicLevel::Sandboxed);
    let d = decide_pending(&e, &caller(), &item(WT, Some(true)), NOW);
    match d {
        AutoDecision::Allow {
            id,
            argv,
            cwd,
            record_id,
            ..
        } => {
            assert_eq!(id, "sh-7");
            assert_eq!(argv, vec!["forge", "test", "--match-test", "a b"]);
            assert_eq!(cwd, WT);
            assert_eq!(record_id, "rec-1");
        }
        other => panic!("expected an allow, got {other:?}"),
    }
}

#[test]
fn hic1_never_auto_decides() {
    for level in [HicLevel::ApproveEach, HicLevel::Observe] {
        let (e, seen) = engine(level);
        let d = decide_pending(&e, &caller(), &item(WT, Some(true)), NOW);
        assert!(!matches!(d, AutoDecision::Allow { .. }), "{level:?}: {d:?}");
        assert!(
            seen.0.lock().expect("lock").is_empty(),
            "nothing recorded as allowed"
        );
    }
    let (e, _) = engine(HicLevel::ApproveEach);
    assert!(matches!(
        decide_pending(&e, &caller(), &item(WT, Some(true)), NOW),
        AutoDecision::Ask { .. }
    ));
}

#[test]
fn hic3_requires_enforced_sandbox_summary() {
    let (e, _) = engine(HicLevel::Sandboxed);
    for it in [item(WT, Some(false)), item(WT, None)] {
        let d = decide_pending(&e, &caller(), &it, NOW);
        assert!(matches!(d, AutoDecision::Ask { .. }), "{d:?}");
    }
    // `enforced` must be the boolean true, not a truthy string.
    let mut s = item(WT, Some(true));
    s["sandbox"]["enforced"] = serde_json::json!("true");
    assert!(matches!(
        decide_pending(&e, &caller(), &s, NOW),
        AutoDecision::Ask { .. }
    ));
}

#[test]
fn taint_asks_at_hic2() {
    let (e, _) = engine(HicLevel::Envelope);
    let mut c = caller();
    c.tainted = true;
    let d = decide_pending(&e, &c, &item(WT, Some(true)), NOW);
    assert!(matches!(d, AutoDecision::Ask { .. }), "{d:?}");
}

#[test]
fn outside_the_worktree_asks_at_hic3() {
    let (e, _) = engine(HicLevel::Sandboxed);
    let d = decide_pending(&e, &caller(), &item("/Users/m/other", Some(true)), NOW);
    assert!(matches!(d, AutoDecision::Ask { .. }), "{d:?}");
}

#[test]
fn a_malformed_pending_item_is_never_auto_allowed() {
    let (e, seen) = engine(HicLevel::Sandboxed);
    let mut bad_id = item(WT, Some(true));
    bad_id["id"] = serde_json::json!("x-1");
    let mut no_argv = item(WT, Some(true));
    no_argv["argv"] = serde_json::json!("forge test");
    let mut empty_argv = item(WT, Some(true));
    empty_argv["argv"] = serde_json::json!([]);
    let mut rel = item(WT, Some(true));
    rel["cwd"] = serde_json::json!("work/../etc");
    let mut other_tool = item(WT, Some(true));
    other_tool["tool"] = serde_json::json!("file_write");
    for it in [bad_id, no_argv, empty_argv, rel, other_tool] {
        let d = decide_pending(&e, &caller(), &it, NOW);
        assert!(matches!(d, AutoDecision::Leave { .. }), "{it}: {d:?}");
    }
    assert!(seen.0.lock().expect("lock").is_empty());
}

#[test]
fn quarantine_declines() {
    let (e, _) = engine(HicLevel::Quarantined);
    let d = decide_pending(&e, &caller(), &item(WT, Some(true)), NOW);
    match d {
        AutoDecision::Decline { id, argv, cwd, .. } => {
            assert_eq!((id.as_str(), cwd.as_str()), ("sh-7", WT));
            assert_eq!(argv.len(), 4);
        }
        other => panic!("expected a decline, got {other:?}"),
    }
}

#[test]
fn the_request_is_a_shell_exec_in_the_folder_shown() {
    let (e, seen) = engine(HicLevel::Sandboxed);
    decide_pending(&e, &caller(), &item(WT, Some(true)), NOW);
    let reqs = seen.0.lock().expect("lock");
    let r = reqs.first().expect("recorded");
    assert_eq!(r.class, ActionClass::ShellExec);
    assert_eq!(r.scope.path.as_deref(), Some(std::path::Path::new(WT)));
    assert_eq!(r.scope.tool.as_deref(), Some("shell_run"));
    assert!(r.in_sandbox);
    assert_eq!(r.cost.ops, 1);
    assert_eq!(r.cost.wall_ms, 120_000);
    assert!(
        r.summary.contains("forge with 3 arguments"),
        "{}",
        r.summary
    );
    assert!(
        !r.summary.contains("--match-test") && !r.summary.contains("a b"),
        "arguments stay out of the record: {}",
        r.summary
    );
}

struct FailRec;
impl DecisionRecorder for FailRec {
    fn record_allow(
        &self,
        _: &ActionRequest,
        _: HicLevel,
        _: &AllowBasis,
        _: u64,
    ) -> Result<String, String> {
        Err("disk full".into())
    }
}

#[test]
fn a_failed_record_leaves_it_for_the_card() {
    let e = HicEngine::new(
        Box::new(Fixed(SessionPolicy {
            level: LevelRead::Set(HicLevel::Sandboxed),
            envelope: None,
            worktree: Some(PathBuf::from(WT)),
            caps: SpendCaps::default(),
        })),
        Box::new(FailRec),
    );
    let d = decide_pending(&e, &caller(), &item(WT, Some(true)), NOW);
    assert!(matches!(d, AutoDecision::Leave { .. }), "{d:?}");
}

/// Owner Q-2 (recommended answer, spec section 2 item 4): taint does not force a card for an
/// effect that stays inside the enforced sandbox at HIC-3; outside it, it asks.
#[test]
fn taint_inside_sandbox_at_hic3_follows_adr_q2() {
    let (e, _) = engine(HicLevel::Sandboxed);
    let mut c = caller();
    c.tainted = true;
    assert!(matches!(
        decide_pending(&e, &c, &item(WT, Some(true)), NOW),
        AutoDecision::Allow { .. }
    ));
    assert!(matches!(
        decide_pending(&e, &c, &item("/Users/m/other", Some(true)), NOW),
        AutoDecision::Ask { .. }
    ));
    assert!(matches!(
        decide_pending(&e, &c, &item(WT, Some(false)), NOW),
        AutoDecision::Ask { .. }
    ));
}

#[test]
fn the_record_names_a_windows_program_by_its_basename() {
    let (e, seen) = engine(HicLevel::Sandboxed);
    let mut it = item(WT, Some(true));
    it["argv"] = serde_json::json!(["C:\\Users\\m\\.foundry\\bin\\forge.exe", "build"]);
    decide_pending(&e, &caller(), &it, NOW);
    let reqs = seen.0.lock().expect("lock");
    let r = reqs.first().expect("recorded");
    assert!(
        r.summary
            .starts_with("shell_run: forge.exe with 1 arguments"),
        "{}",
        r.summary
    );
    assert!(!r.summary.contains("Users\\m"), "{}", r.summary);
}

// --- 0.6.3 AI-7 review: Core reads the whole argv for a "builds, tests and local git" profile. ---

#[test]
fn build_test_or_local_git_reads_the_whole_argv() {
    let v = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
    for yes in [
        "cargo test",
        "/usr/bin/cargo build --release",
        "npm test",
        "pnpm run build",
        "go vet ./...",
        "forge test",
        "make",
        "pytest -q",
        "git status",
        "git commit -m fix",
    ] {
        assert!(build_test_or_local_git(&v(yes)), "{yes}");
    }
    for no in [
        "",
        "bash -c make",
        "sh build.sh",
        "python3 setup.py",
        "cargo install x",
        "cargo run",
        "npm install",
        "npm run deploy",
        "git push",
        "git status push",
        "git fetch",
        "git -c core.sshCommand=x status",
        "curl https://x",
        "forge script Deploy",
    ] {
        assert!(!build_test_or_local_git(&v(no)), "{no}");
    }
}
