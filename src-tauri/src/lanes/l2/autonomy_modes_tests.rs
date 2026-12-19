//! 0.6.3 AI-5 tests: the terms core composes for "Auto for safe actions" and for an approved
//! plan, and the plan's record before its envelope. BDD from AUTONOMY-REVIEW 3.9: "Auto for safe
//! actions still asks before anything leaves the computer", "An approved plan runs its steps",
//! "A step outside the plan asks".

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::*;
use crate::lanes::l2::envelope_ipc::{discard, grant_confirm};
use crate::lanes::l2::hic::action::{ActionClass, ActionCost, ActionRequest, ActionScope, Harness};
use crate::lanes::l2::hic::envelope::SpendCaps;
use crate::provider_fixtures_tests::MemKeyring;

const NOW: u64 = 1_800_000_000_000;
const WORK: &str = "/home/m/work";
const READS: &str = "/home/m/docs";

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> Dir {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!(
        "citrate-autonomy-modes-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).expect("tempdir");
    Dir(d)
}

fn store(d: &Dir) -> EnvelopeStore {
    EnvelopeStore::open(d.0.join("agent"), Arc::new(MemKeyring::default()))
}

fn grants() -> Vec<GrantedRoot> {
    vec![
        GrantedRoot {
            root: PathBuf::from(WORK),
            write: true,
        },
        GrantedRoot {
            root: PathBuf::from(READS),
            write: false,
        },
    ]
}

/// Records every event; fails a `hic.decision` when asked to.
#[derive(Default)]
struct Rec {
    kinds: Mutex<Vec<String>>,
    events: Mutex<Vec<HicEvent>>,
    fail_decision: bool,
    fail_kind: Option<&'static str>,
}
impl ChangeRecorder for Rec {
    fn record(&self, ev: HicEvent, _now_ms: u64) -> Result<(), String> {
        if (self.fail_decision && ev.kind == "hic.decision")
            || self.fail_kind.is_some_and(|k| k == ev.kind)
        {
            return Err("outbox full".into());
        }
        crate::hic_records::validate(&ev)?;
        self.kinds.lock().expect("lock").push(ev.kind.clone());
        self.events.lock().expect("lock").push(ev);
        Ok(())
    }
}

const PLAN: &str = "Goal: fix the failing login test
Folders: /home/m/work/app
Actions: edit files, run commands, local git, push
Hours: 2
Steps:
1. Run the tests
2. Fix the login check
3. Commit on a local branch
";

fn req(class: ActionClass, path: &str) -> ActionRequest {
    ActionRequest {
        session_id: "s1".into(),
        agent_id: "hermes".into(),
        harness: Harness::Hermes,
        class,
        scope: ActionScope {
            path: Some(PathBuf::from(path)),
            ..Default::default()
        },
        cost: ActionCost {
            ops: 1,
            ..Default::default()
        },
        tainted: false,
        in_sandbox: false,
        command_checked: false,
        summary: "test".into(),
    }
}

// ---- Auto for safe actions ----------------------------------------------------------------------

#[test]
fn safe_terms_cover_reads_edits_commands_and_local_git_in_write_grants_only() {
    let t = safe_terms(&grants(), 8, NOW).expect("terms");
    assert_eq!(
        t.action_classes,
        vec!["FsRead", "FsWrite", "ShellExec", "GitLocal"]
    );
    assert_eq!(
        t.scope_roots,
        vec![WORK.to_string()],
        "a read-only grant is no scope"
    );
    assert_eq!(t.expires_at_ms, NOW + 8 * HOUR_MS);
    assert_eq!(t.max_wall_ms, 8 * HOUR_MS);
    assert_eq!(t.model_spend_micro_usd, 0);
    assert!(!t.faucet);
}

#[test]
fn safe_terms_never_name_what_leaves_the_computer_or_deletes() {
    // BDD: "Auto for safe actions still asks before anything leaves the computer".
    let t = safe_terms(&grants(), 1, NOW).expect("terms");
    for out in [
        "NetEgress",
        "McpWrite",
        "PackageInstall",
        "FsDelete",
        "ModelSpend",
        "FaucetRequest",
        "DevnetTx",
        "DevnetDeploy",
    ] {
        assert!(
            !t.action_classes.iter().any(|c| c == out),
            "{out} must still ask"
        );
    }
}

#[test]
fn safe_terms_need_a_write_grant() {
    let only_reads = vec![GrantedRoot {
        root: PathBuf::from(READS),
        write: false,
    }];
    let e = safe_terms(&only_reads, 8, NOW).expect_err("no write grant");
    assert!(e.contains("Grant a folder for writing first"), "{e}");
}

#[test]
fn a_mode_runs_one_to_twenty_four_hours() {
    assert!(safe_terms(&grants(), 0, NOW).is_err());
    assert!(safe_terms(&grants(), 25, NOW).is_err());
    assert!(safe_terms(&grants(), 24, NOW).is_ok());
}

#[test]
fn safe_terms_list_each_write_folder_once() {
    let mut g = grants();
    g.push(GrantedRoot {
        root: PathBuf::from(WORK),
        write: true,
    });
    assert_eq!(safe_terms(&g, 1, NOW).expect("terms").scope_roots.len(), 1);
}

#[test]
fn safe_prepare_grants_nothing_until_confirmed_and_then_covers_an_edit() {
    let d = dir();
    let env = store(&d);
    let p = safe_prepare(&env, &grants(), 8, NOW).expect("prepared");
    assert_eq!(p.folders, vec![WORK.to_string()]);
    assert!(p.confirmation.session_id.is_none(), "the default envelope");
    assert!(env.list(NOW).expect("list").is_empty());
    let rec = Rec::default();
    let e = grant_confirm(&env, &p.confirmation.id, &grants(), 0, NOW + 1, &rec, None)
        .expect("granted");
    assert_eq!(e.session_id, None);
    let live = env
        .envelope_for("any-session", NOW + 2)
        .expect("default envelope");
    let caps = SpendCaps::default();
    assert!(live
        .covers(
            &req(ActionClass::FsWrite, "/home/m/work/a.ts"),
            ActionClass::FsWrite,
            &caps,
            NOW + 2
        )
        .is_some());
    assert!(live
        .covers(
            &req(ActionClass::FsWrite, "/home/m/other/a.ts"),
            ActionClass::FsWrite,
            &caps,
            NOW + 2
        )
        .is_none());
    assert!(live
        .covers(
            &req(ActionClass::FsDelete, "/home/m/work/a.ts"),
            ActionClass::FsDelete,
            &caps,
            NOW + 2
        )
        .is_none());
}

// ---- Approve the plan ----------------------------------------------------------------------------

#[test]
fn a_plan_compiles_to_its_folders_actions_and_hours() {
    let p = compile_plan(PLAN, &grants(), None, NOW).expect("plan");
    assert_eq!(p.goal, "fix the failing login test");
    assert_eq!(
        p.steps,
        vec![
            "Run the tests",
            "Fix the login check",
            "Commit on a local branch"
        ]
    );
    assert_eq!(p.folders, vec!["/home/m/work/app".to_string()]);
    assert_eq!(
        p.actions,
        vec!["read files", "edit files", "run commands", "local git"]
    );
    assert_eq!(
        p.still_asks,
        vec!["Pushing a branch or opening a pull request".to_string()]
    );
    assert_eq!(p.hours, 2);
    assert_eq!(
        p.terms.action_classes,
        vec!["FsRead", "FsWrite", "ShellExec", "GitLocal"]
    );
    assert_eq!(p.terms.scope_roots, vec!["/home/m/work/app".to_string()]);
    assert_eq!(p.terms.expires_at_ms, NOW + 2 * HOUR_MS);
    assert!(p.plan_sha256.starts_with("0x") && p.plan_sha256.len() == 66);
}

#[test]
fn a_plan_never_grants_push_or_what_leaves_the_computer() {
    let text = "Goal: g\nFolders: /home/m/work\nActions: edit files, push, install packages, use the internet, connected apps, send messages, spend\nSteps:\n- one\n";
    let p = compile_plan(text, &grants(), None, NOW).expect("plan");
    assert_eq!(p.terms.action_classes, vec!["FsRead", "FsWrite"]);
    assert_eq!(p.still_asks.len(), 6);
}

#[test]
fn a_plan_without_hours_runs_three() {
    let text = "Goal: g\nFolders: /home/m/work\nActions: run commands\nSteps:\n- one\n";
    assert_eq!(
        compile_plan(text, &grants(), None, NOW)
            .expect("plan")
            .hours,
        DEFAULT_PLAN_HOURS
    );
    let text =
        "Goal: g\nFolders: /home/m/work\nActions: run commands\nHours: 5 hours\nSteps:\n- one\n";
    assert_eq!(
        compile_plan(text, &grants(), None, NOW)
            .expect("plan")
            .hours,
        5
    );
}

#[test]
fn a_plan_folder_outside_the_write_grants_is_refused() {
    // BDD: "A step outside the plan asks" starts with a plan that cannot reach past its grant.
    for f in [
        "/home/m/docs",
        "/home/m/other",
        "relative/path",
        "/home/m/work/../other",
    ] {
        let text = format!("Goal: g\nFolders: {f}\nActions: edit files\nSteps:\n- one\n");
        assert!(
            compile_plan(&text, &grants(), None, NOW).is_err(),
            "{f} must be refused"
        );
    }
}

#[test]
fn a_plan_folder_may_start_at_home() {
    let text = "Goal: g\nFolders:\n- ~/work/app\nActions: edit files\nSteps:\n- one\n";
    let p =
        compile_plan(text, &grants(), Some(std::path::Path::new("/home/m")), NOW).expect("plan");
    assert_eq!(p.folders, vec!["/home/m/work/app".to_string()]);
    assert!(
        compile_plan(text, &grants(), None, NOW).is_err(),
        "no home known"
    );
}

#[test]
fn a_plan_must_name_a_goal_a_folder_a_step_and_an_action_that_runs() {
    let cases = [
        (
            "Folders: /home/m/work\nActions: edit files\nSteps:\n- one\n",
            "Goal",
        ),
        ("Goal: g\nActions: edit files\nSteps:\n- one\n", "folder"),
        (
            "Goal: g\nFolders: /home/m/work\nActions: edit files\n",
            "step",
        ),
        (
            "Goal: g\nFolders: /home/m/work\nActions: read files, push\nSteps:\n- one\n",
            "at least one action",
        ),
    ];
    for (text, why) in cases {
        let e = compile_plan(text, &grants(), None, NOW).expect_err(why);
        assert!(e.contains(why), "{e} should mention {why}");
    }
}

#[test]
fn an_unknown_action_word_is_refused_and_the_known_words_are_named() {
    let text = "Goal: g\nFolders: /home/m/work\nActions: edit files, do anything\nSteps:\n- one\n";
    let e = compile_plan(text, &grants(), None, NOW).expect_err("unknown");
    assert!(
        e.contains("do anything") && e.contains("edit files") && e.contains("push"),
        "{e}"
    );
}

#[test]
fn a_line_outside_a_section_and_bad_hours_are_refused() {
    assert!(compile_plan("hello\nGoal: g", &grants(), None, NOW).is_err());
    let text = "Goal: g\nFolders: /home/m/work\nActions: edit files\nHours: 25\nSteps:\n- one\n";
    assert!(compile_plan(text, &grants(), None, NOW).is_err());
    let text = "Goal: g\nFolders: /home/m/work\nActions: edit files\nHours: soon\nSteps:\n- one\n";
    assert!(compile_plan(text, &grants(), None, NOW).is_err());
}

#[test]
fn a_long_plan_and_too_many_steps_are_refused() {
    let long = "x".repeat(MAX_PLAN_BYTES + 1);
    assert!(compile_plan(&long, &grants(), None, NOW).is_err());
    let mut text = String::from("Goal: g\nFolders: /home/m/work\nActions: edit files\nSteps:\n");
    for i in 0..=MAX_STEPS {
        text.push_str(&format!("- step {i}\n"));
    }
    assert!(compile_plan(&text, &grants(), None, NOW).is_err());
}

#[test]
fn the_same_plan_always_has_the_same_hash_and_line_ends_do_not_change_it() {
    let a = compile_plan(PLAN, &grants(), None, NOW).expect("a");
    let b = compile_plan(&PLAN.replace('\n', "\r\n"), &grants(), None, NOW + 5).expect("b");
    assert_eq!(a.plan_sha256, b.plan_sha256);
    let c = compile_plan(
        &PLAN.replace("Fix the login", "Fix the signup"),
        &grants(),
        None,
        NOW,
    )
    .expect("c");
    assert_ne!(a.plan_sha256, c.plan_sha256);
}

#[test]
fn an_approved_plan_is_recorded_before_its_envelope_and_covers_only_its_folder() {
    // BDD: "An approved plan runs its steps" and "A step outside the plan asks".
    let d = dir();
    let env = store(&d);
    let p = plan_prepare(&env, PLAN, &grants(), None, NOW).expect("prepared");
    assert!(
        env.list(NOW).expect("list").is_empty(),
        "nothing before approval"
    );
    let rec = Rec::default();
    let e = plan_confirm(&env, &p.confirmation.id, &grants(), NOW + 1, &rec).expect("granted");
    assert_eq!(e.scope_roots, vec!["/home/m/work/app".to_string()]);
    assert_eq!(
        rec.kinds.lock().expect("lock").clone(),
        vec![
            "hic.decision".to_string(),
            "hic.envelope_granted".to_string()
        ],
        "the plan is recorded first"
    );
    let first = rec.events.lock().expect("lock")[0].clone();
    assert_eq!(first.decision, "approved");
    assert_eq!(first.evidence[0].kind, PLAN_EVIDENCE_KIND);
    assert_eq!(
        first.evidence[0].digest.as_deref(),
        Some(p.plan.plan_sha256.as_str())
    );
    let live = env.envelope_for("s1", NOW + 2).expect("default envelope");
    let caps = SpendCaps::default();
    assert!(live
        .covers(
            &req(ActionClass::FsWrite, "/home/m/work/app/src/a.ts"),
            ActionClass::FsWrite,
            &caps,
            NOW + 2
        )
        .is_some());
    assert!(live
        .covers(
            &req(ActionClass::FsWrite, "/home/m/work/other/readme.md"),
            ActionClass::FsWrite,
            &caps,
            NOW + 2
        )
        .is_none());
}

#[test]
fn a_plan_whose_record_fails_grants_nothing_and_its_id_is_used_up() {
    let d = dir();
    let env = store(&d);
    let p = plan_prepare(&env, PLAN, &grants(), None, NOW).expect("prepared");
    let failing = Rec {
        fail_decision: true,
        ..Rec::default()
    };
    let e =
        plan_confirm(&env, &p.confirmation.id, &grants(), NOW + 1, &failing).expect_err("refused");
    assert!(e.contains("not granted"), "{e}");
    assert!(env.list(NOW + 2).expect("list").is_empty());
    // The envelope path cannot take the same id afterwards.
    assert!(grant_confirm(
        &env,
        &p.confirmation.id,
        &grants(),
        0,
        NOW + 3,
        &Rec::default(),
        None
    )
    .is_err());
}

#[test]
fn a_plan_id_is_one_shot_and_expires() {
    let d = dir();
    let env = store(&d);
    let rec = Rec::default();
    let p = plan_prepare(&env, PLAN, &grants(), None, NOW).expect("prepared");
    plan_confirm(&env, &p.confirmation.id, &grants(), NOW + 1, &rec).expect("granted");
    // A used id and a late id write no plan record: nothing says a plan was approved again.
    let again = Rec::default();
    assert!(plan_confirm(&env, &p.confirmation.id, &grants(), NOW + 2, &again).is_err());
    assert!(
        again.kinds.lock().expect("lock").is_empty(),
        "no record for a used id"
    );
    let late = plan_prepare(&env, PLAN, &grants(), None, NOW).expect("prepared");
    let after = Rec::default();
    let e = plan_confirm(
        &env,
        &late.confirmation.id,
        &grants(),
        late.confirmation.expires_at_ms,
        &after,
    )
    .expect_err("late");
    assert!(e.contains("passed"), "{e}");
    assert!(
        after.kinds.lock().expect("lock").is_empty(),
        "no record for a late id"
    );
}

#[test]
fn a_plan_confirm_rechecks_the_grants_of_now() {
    let d = dir();
    let env = store(&d);
    let p = plan_prepare(&env, PLAN, &grants(), None, NOW).expect("prepared");
    let revoked: Vec<GrantedRoot> = vec![];
    let rec = Rec::default();
    assert!(plan_confirm(&env, &p.confirmation.id, &revoked, NOW + 1, &rec).is_err());
    assert!(env.list(NOW + 2).expect("list").is_empty());
    // A grant refused before its record writes no plan record: the outbox never says a plan was
    // approved when nothing was granted.
    assert!(
        rec.kinds.lock().expect("lock").is_empty(),
        "no plan record for a refused grant"
    );
}

#[test]
fn the_envelope_confirm_refuses_a_plan_id_so_no_plan_envelope_lacks_its_record() {
    let d = dir();
    let env = store(&d);
    let p = plan_prepare(&env, PLAN, &grants(), None, NOW).expect("prepared");
    let rec = Rec::default();
    let e = grant_confirm(&env, &p.confirmation.id, &grants(), 0, NOW + 1, &rec, None)
        .expect_err("a plan id on the envelope path");
    assert!(e.contains("plan"), "{e}");
    assert!(env.list(NOW + 2).expect("list").is_empty());
    assert!(rec.kinds.lock().expect("lock").is_empty());
    // The id is used up: the plan path cannot take it afterwards either.
    let after = Rec::default();
    assert!(plan_confirm(&env, &p.confirmation.id, &grants(), NOW + 3, &after).is_err());
    assert!(after.kinds.lock().expect("lock").is_empty());
    assert!(env.list(NOW + 4).expect("list").is_empty());
}

#[test]
fn the_plan_path_refuses_an_envelope_id() {
    let d = dir();
    let env = store(&d);
    let s = safe_prepare(&env, &grants(), 2, NOW).expect("prepared");
    let rec = Rec::default();
    assert!(plan_confirm(&env, &s.confirmation.id, &grants(), NOW + 1, &rec).is_err());
    assert!(env.list(NOW + 2).expect("list").is_empty());
    assert!(rec.kinds.lock().expect("lock").is_empty());
}

#[test]
fn the_plan_record_and_the_grant_record_name_each_other() {
    let d = dir();
    let env = store(&d);
    let p = plan_prepare(&env, PLAN, &grants(), None, NOW).expect("prepared");
    let rec = Rec::default();
    let e = plan_confirm(&env, &p.confirmation.id, &grants(), NOW + 1, &rec).expect("granted");
    let events = rec.events.lock().expect("lock").clone();
    assert_eq!(events.len(), 2);
    let sha = p.plan.plan_sha256.as_str();
    let envelope_uri = format!("hic:envelope:{}", e.id);
    let (plan, grant) = (&events[0], &events[1]);
    assert_eq!(plan.kind, "hic.decision");
    assert!(
        plan.evidence.iter().any(|x| x.uri == envelope_uri),
        "the plan record names its envelope: {:?}",
        plan.evidence
    );
    assert!(plan
        .evidence
        .iter()
        .any(|x| x.kind == PLAN_EVIDENCE_KIND && x.digest.as_deref() == Some(sha)));
    assert_eq!(grant.kind, "hic.envelope_granted");
    assert!(grant.subject.contains(&e.id), "{}", grant.subject);
    assert!(
        grant
            .evidence
            .iter()
            .any(|x| x.kind == PLAN_EVIDENCE_KIND && x.digest.as_deref() == Some(sha)),
        "the grant record names the plan: {:?}",
        grant.evidence
    );
}

#[test]
fn a_plan_whose_grant_record_fails_is_recorded_as_not_granted() {
    let d = dir();
    let env = store(&d);
    let p = plan_prepare(&env, PLAN, &grants(), None, NOW).expect("prepared");
    let rec = Rec {
        fail_kind: Some("hic.envelope_granted"),
        ..Rec::default()
    };
    assert!(plan_confirm(&env, &p.confirmation.id, &grants(), NOW + 1, &rec).is_err());
    assert!(env.list(NOW + 2).expect("list").is_empty());
    let events = rec.events.lock().expect("lock").clone();
    assert_eq!(events.len(), 2, "the plan, then that it was not granted");
    assert_eq!(events[0].outcome, None);
    assert_eq!(events[1].kind, "hic.decision");
    assert_eq!(events[1].outcome.as_deref(), Some("failed"));
    assert_eq!(events[1].evidence, events[0].evidence);
}

#[test]
fn the_plan_record_passes_the_outbox_checks() {
    let sha = format!("0x{}", "ab".repeat(32));
    let ev = plan_record(&"g".repeat(400), &sha, "env-0123");
    crate::hic_records::validate(&ev).expect("valid");
    assert!(ev.subject.len() <= 300);
    let not = plan_not_granted(&ev, "the grants changed");
    crate::hic_records::validate(&not).expect("valid");
    assert_eq!(not.outcome.as_deref(), Some("failed"));
}

#[test]
fn the_plan_view_is_camel_case_and_hides_the_raw_terms() {
    let p = compile_plan(PLAN, &grants(), None, NOW).expect("plan");
    let v = serde_json::to_value(&p).expect("json");
    assert!(v.get("stillAsks").is_some() && v.get("planSha256").is_some());
    assert!(v.get("terms").is_none());
}

#[test]
fn a_plan_id_whose_terms_turn_the_faucet_on_is_refused_and_records_nothing() {
    let d = dir();
    let env = store(&d);
    let plan = compile_plan(PLAN, &grants(), None, NOW).expect("plan");
    let mut terms = plan.terms.clone();
    terms.faucet = true;
    terms.action_classes.push("FaucetRequest".into());
    let bind = PlanBinding {
        goal: plan.goal.clone(),
        sha: plan.plan_sha256.clone(),
    };
    let c = grant_prepare_plan(&env, &terms, &grants(), bind, NOW).expect("prepared");
    let rec = Rec::default();
    let e = plan_confirm(&env, &c.id, &grants(), NOW + 1, &rec).expect_err("faucet");
    assert!(e.contains("spending"), "{e}");
    assert!(rec.kinds.lock().expect("lock").is_empty());
    assert!(env.list(NOW + 2).expect("list").is_empty());
}

// --- 0.6.3 #1889: each mode's untrusted-content rule (owner D2) is sealed with its envelope. ---

#[test]
fn each_mode_envelope_keeps_its_untrusted_content_rule_and_a_card_grant_stays_strict() {
    use crate::lanes::l2::hic::envelope::TaintRule;
    use crate::lanes::l2::hic::envelope_store::StoredTaint;
    let d = dir();
    let env = store(&d);
    let rec = Rec::default();
    // "Auto for safe actions": 0.6.4 (owner A1) the safe-commands rule: checked commands outside
    // Core's sandbox before untrusted content, local undoable effects only after it.
    let s = safe_prepare(&env, &grants(), 2, NOW).expect("prepared");
    let e = grant_confirm(&env, &s.confirmation.id, &grants(), 0, NOW + 1, &rec, None)
        .expect("granted");
    assert_eq!(e.taint, StoredTaint::SafeCommands);
    assert_eq!(
        env.envelope_for("any", NOW + 2).expect("live").taint,
        TaintRule::SafeCommands
    );
    // "Approve the plan": waived for what the plan covers.
    let p = plan_prepare(&env, PLAN, &grants(), None, NOW + 3).expect("prepared");
    let e = plan_confirm(&env, &p.confirmation.id, &grants(), NOW + 4, &rec).expect("granted");
    assert_eq!(e.taint, StoredTaint::Waived);
    assert_eq!(
        env.envelope_for("any", NOW + 5).expect("live").taint,
        TaintRule::Waived
    );
    // The envelope card's terms (the webview's) never carry a rule: strict.
    let t = safe_terms(&grants(), 2, NOW + 6).expect("terms");
    let c = crate::lanes::l2::envelope_ipc::grant_prepare(&env, &t, None, &grants(), 0, NOW + 6)
        .expect("prepared");
    let e = grant_confirm(&env, &c.id, &grants(), 0, NOW + 7, &rec, None).expect("granted");
    assert_eq!(e.taint, StoredTaint::Strict);
    assert_eq!(
        env.envelope_for("any", NOW + 8).expect("live").taint,
        TaintRule::Strict
    );
}

// --- 0.6.4 (owner: fewer prompts): the setup default, renewal while in use, and "Allow for this
// session". The engine's rules are unchanged; these compose envelopes it already understands. ---

use crate::lanes::l2::hic::envelope_store::StoredTaint;
use crate::lanes::l2::hic::level::HicLevel;
use crate::lanes::l2::hic::store::LevelStore;

fn two_write_grants() -> Vec<GrantedRoot> {
    let mut g = grants();
    g.push(GrantedRoot {
        root: PathBuf::from("/home/m/other"),
        write: true,
    });
    g
}

fn grant_safe(env: &EnvelopeStore, hours: u32, at: u64, rec: &Rec) -> StoredEnvelope {
    let p = safe_prepare_in(env, &grants(), Some(WORK), hours, at).expect("prepared");
    grant_confirm(env, &p.confirmation.id, &grants(), 0, at + 1, rec, None).expect("granted")
}

#[test]
fn setup_safe_terms_cover_only_the_named_folder() {
    let t = safe_terms_in(&two_write_grants(), Some(WORK), 8, NOW).expect("terms");
    assert_eq!(t.scope_roots, vec![WORK.to_string()]);
    assert_eq!(t.action_classes, SAFE_CLASSES.map(str::to_string).to_vec());
    // A folder inside a write grant is its own scope.
    let inner = safe_terms_in(&grants(), Some("/home/m/work/app"), 8, NOW).expect("inner");
    assert_eq!(inner.scope_roots, vec!["/home/m/work/app".to_string()]);
    // None keeps every write grant (the mode panel's answer).
    let all = safe_terms_in(&two_write_grants(), None, 8, NOW).expect("all");
    assert_eq!(all.scope_roots.len(), 2);
}

#[test]
fn setup_safe_terms_refuse_a_folder_outside_the_write_grants() {
    for bad in [
        READS,
        "/home/m/elsewhere",
        "relative/work",
        "/home/m/work/../docs",
    ] {
        let e = safe_terms_in(&grants(), Some(bad), 8, NOW).expect_err(bad);
        assert!(
            e.contains("granted for writing") || e.contains("full folder path"),
            "{bad}: {e}"
        );
    }
}

#[test]
fn the_setup_envelope_is_the_safe_mode_over_the_workspace_only() {
    let d = dir();
    let env = store(&d);
    let p = safe_prepare_in(&env, &two_write_grants(), Some(WORK), 8, NOW).expect("prepared");
    assert_eq!(p.folders, vec![WORK.to_string()]);
    let e = grant_confirm(
        &env,
        &p.confirmation.id,
        &two_write_grants(),
        0,
        NOW + 1,
        &Rec::default(),
        None,
    )
    .expect("granted");
    assert_eq!(e.scope_roots, vec![WORK.to_string()]);
    assert_eq!(e.taint, StoredTaint::SafeCommands);
    assert!(is_safe_mode(&e));
}

#[test]
fn a_live_safe_envelope_renews_while_in_use_and_keeps_its_terms() {
    let d = dir();
    let env = store(&d);
    let rec = Rec::default();
    let first = grant_safe(&env, 8, NOW, &rec);
    // Early in its window nothing changes.
    let early = safe_renew(&env, &grants(), HicLevel::Envelope, NOW + HOUR_MS, &rec).expect("ok");
    assert!(early.is_none());
    // Past half its window it is granted again from now, on the same terms, and replaces itself.
    let at = NOW + 5 * HOUR_MS;
    let renewed = safe_renew(&env, &grants(), HicLevel::Envelope, at, &rec)
        .expect("ok")
        .expect("renewed");
    assert_ne!(renewed.id, first.id);
    assert_eq!(renewed.expires_at_ms, at + 8 * HOUR_MS);
    assert_eq!(renewed.scope_roots, first.scope_roots);
    assert_eq!(renewed.action_classes, first.action_classes);
    assert_eq!(
        renewed.taint, first.taint,
        "a renewal keeps the rule it was granted with"
    );
    assert_eq!(renewed.session_id, None);
    let live = env.list(at + 1).expect("list");
    assert_eq!(
        live.len(),
        1,
        "the old envelope is replaced, not kept beside it"
    );
    assert_eq!(live[0].id, renewed.id);
    // The renewal is one grant record that names the envelope it replaces.
    let events = rec.events.lock().expect("events");
    let last = events.last().expect("record");
    assert_eq!(last.kind, KIND_GRANTED);
    assert!(
        last.reason.contains(&format!("replaces {}", first.id)),
        "{}",
        last.reason
    );
}

#[test]
fn renewal_never_revives_an_ended_or_revoked_envelope() {
    let d = dir();
    let env = store(&d);
    let rec = Rec::default();
    grant_safe(&env, 1, NOW, &rec);
    let after = NOW + 2 * HOUR_MS;
    assert!(safe_renew(&env, &grants(), HicLevel::Envelope, after, &rec)
        .expect("ok")
        .is_none());
    assert!(env.list(after).expect("list").is_empty());
    // Granted straight through the store: a prepare at `after` would expire every other test's
    // pending confirmation in the process-wide list (they were prepared at NOW).
    let terms = safe_terms_in(&grants(), Some(WORK), 2, after).expect("terms");
    let e = env
        .grant_with_taint(
            "env-00000000000000000000abcd",
            &terms,
            crate::lanes::l2::hic::envelope::TaintRule::LocalUndoable {
                shell_unsandboxed: false,
            },
            None,
            &grants(),
            0,
            after,
            &rec,
        )
        .expect("granted");
    env.revoke(&e.id, after + 2, &rec).expect("revoked");
    assert!(safe_renew(
        &env,
        &grants(),
        HicLevel::Envelope,
        after + 90 * 60_000,
        &rec
    )
    .expect("ok")
    .is_none());
}

#[test]
fn renewal_leaves_a_plan_a_card_envelope_and_a_session_envelope_alone() {
    let d = dir();
    let env = store(&d);
    let rec = Rec::default();
    // The plan runs 2 hours: 90 minutes in, less than half is left, so only its kind stops it.
    let late = NOW + 90 * 60_000;
    // A plan's envelope (waived rule) is never renewed.
    let p = plan_prepare(&env, PLAN, &grants(), None, NOW).expect("plan");
    plan_confirm(&env, &p.confirmation.id, &grants(), NOW + 1, &rec).expect("granted");
    assert_eq!(
        env.list(late).expect("list").len(),
        1,
        "the plan is still live"
    );
    assert!(safe_renew(&env, &grants(), HicLevel::Envelope, late, &rec)
        .expect("ok")
        .is_none());
    // An envelope card's terms (strict rule), even with the safe classes, are never renewed.
    let t = safe_terms(&grants(), 2, NOW).expect("terms");
    let c = crate::lanes::l2::envelope_ipc::grant_prepare(&env, &t, None, &grants(), 0, NOW)
        .expect("p");
    grant_confirm(&env, &c.id, &grants(), 0, NOW + 1, &rec, None).expect("granted");
    assert!(
        safe_renew(&env, &grants(), HicLevel::Envelope, NOW + 90 * 60_000, &rec)
            .expect("ok")
            .is_none()
    );
}

#[test]
fn renewal_needs_the_default_level_at_hic2() {
    let d = dir();
    let env = store(&d);
    let rec = Rec::default();
    grant_safe(&env, 2, NOW, &rec);
    for level in [
        HicLevel::ApproveEach,
        HicLevel::Observe,
        HicLevel::Sandboxed,
        HicLevel::Quarantined,
    ] {
        assert!(safe_renew(&env, &grants(), level, NOW + 90 * 60_000, &rec)
            .expect("ok")
            .is_none());
    }
}

#[test]
fn renewal_checks_the_write_grants_of_now_and_keeps_the_old_envelope_when_refused() {
    let d = dir();
    let env = store(&d);
    let rec = Rec::default();
    let first = grant_safe(&env, 2, NOW, &rec);
    let only_reads = vec![GrantedRoot {
        root: PathBuf::from(READS),
        write: false,
    }];
    let at = NOW + 90 * 60_000;
    assert!(safe_renew(&env, &only_reads, HicLevel::Envelope, at, &rec).is_err());
    let live = env.list(at).expect("list");
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].id, first.id, "the envelope in force is untouched");
}

const SESSION: &str = "codex:s1";

#[test]
fn session_allow_covers_safe_classes_in_the_session_folder_only() {
    let d = dir();
    let env = store(&d);
    let levels = LevelStore::new(d.0.join("levels"));
    let rec = Rec::default();
    let p = session_allow_prepare(
        &env,
        &levels,
        &grants(),
        SESSION,
        Some(Path::new("/home/m/work/app")),
        NOW,
    )
    .expect("prepared");
    assert_eq!(p.session_id, SESSION);
    assert_eq!(p.folders, vec!["/home/m/work/app".to_string()]);
    assert_eq!(p.hours, SESSION_ALLOW_HOURS);
    assert_eq!(p.confirmation.session_id.as_deref(), Some(SESSION));
    assert!(
        env.list(NOW).expect("list").is_empty(),
        "nothing before the confirm"
    );
    let e = grant_confirm(&env, &p.confirmation.id, &grants(), 0, NOW + 1, &rec, None)
        .expect("granted");
    assert_eq!(e.session_id.as_deref(), Some(SESSION));
    assert_eq!(e.taint, StoredTaint::SafeCommands);
    assert_eq!(e.action_classes, SAFE_CLASSES.map(str::to_string).to_vec());
    assert!(
        !is_safe_mode(&e),
        "a session envelope is not the default mode and is never renewed"
    );
    let own = env
        .own_envelope_for(SESSION, NOW + 2)
        .expect("own envelope");
    let caps = SpendCaps::default();
    let mut edit = req(ActionClass::FsWrite, "/home/m/work/app/a.ts");
    edit.session_id = SESSION.into();
    assert!(own
        .covers(&edit, ActionClass::FsWrite, &caps, NOW + 2)
        .is_some());
    let mut beside = req(ActionClass::FsWrite, "/home/m/work/other.ts");
    beside.session_id = SESSION.into();
    assert!(own
        .covers(&beside, ActionClass::FsWrite, &caps, NOW + 2)
        .is_none());
    // Another session gets nothing from it.
    assert!(env.own_envelope_for("codex:s2", NOW + 2).is_none());
}

#[test]
fn session_allow_never_names_chain_key_money_publish_or_control() {
    let d = dir();
    let env = store(&d);
    let levels = LevelStore::new(d.0.join("levels"));
    let p = session_allow_prepare(
        &env,
        &levels,
        &grants(),
        SESSION,
        Some(Path::new(WORK)),
        NOW,
    )
    .expect("prepared");
    let all = p.confirmation.consequences.join(" ");
    for out in [
        "ChainTx",
        "KeyOp",
        "ModelSpend",
        "FaucetRequest",
        "NetEgress",
        "McpWrite",
        "PackageInstall",
        "FsDelete",
        "Grant",
    ] {
        assert!(!all.contains(out), "{out} must still ask: {all}");
    }
    // The pending list is shared by every test in the process (16 slots): leave nothing in it.
    discard(&p.confirmation.id);
}

#[test]
fn session_allow_refuses_a_session_without_a_granted_folder() {
    let d = dir();
    let env = store(&d);
    let levels = LevelStore::new(d.0.join("levels"));
    let none =
        session_allow_prepare(&env, &levels, &grants(), SESSION, None, NOW).expect_err("no folder");
    assert!(none.contains("no folder"), "{none}");
    let outside = session_allow_prepare(
        &env,
        &levels,
        &grants(),
        SESSION,
        Some(Path::new("/tmp/agent-home")),
        NOW,
    )
    .expect_err("outside");
    assert!(outside.contains("granted for writing"), "{outside}");
    let bad = session_allow_prepare(
        &env,
        &levels,
        &grants(),
        "bad id!",
        Some(Path::new(WORK)),
        NOW,
    )
    .expect_err("bad id");
    assert!(bad.contains("session id"), "{bad}");
}

#[test]
fn session_allow_prepares_the_session_level_only_when_it_is_below_hic2() {
    let d = dir();
    let env = store(&d);
    let levels = LevelStore::new(d.0.join("levels"));
    let rec = Rec::default();
    // No setup answer: the session runs at HIC-1, so HIC-2 for this session is prepared too.
    let p = session_allow_prepare(
        &env,
        &levels,
        &grants(),
        SESSION,
        Some(Path::new(WORK)),
        NOW,
    )
    .expect("prepared");
    let level = p.level.expect("a level change");
    assert_eq!(level.from, HicLevel::ApproveEach);
    assert_eq!(level.to, HicLevel::Envelope);
    // Setup answered HIC-2: nothing to change for the session.
    let c = levels.default_set_prepare("2", NOW).expect("prepare");
    levels
        .default_set_confirm(&c.id, NOW + 1, &rec)
        .expect("confirm");
    let p = session_allow_prepare(
        &env,
        &levels,
        &grants(),
        SESSION,
        Some(Path::new(WORK)),
        NOW + 2,
    )
    .expect("prepared");
    assert!(p.level.is_none());
    discard(&p.confirmation.id);
}

#[test]
fn session_allow_view_is_camel_case() {
    let d = dir();
    let env = store(&d);
    let levels = LevelStore::new(d.0.join("levels"));
    let p = session_allow_prepare(
        &env,
        &levels,
        &grants(),
        SESSION,
        Some(Path::new(WORK)),
        NOW,
    )
    .expect("prepared");
    let v = serde_json::to_value(&p).expect("json");
    for k in ["sessionId", "folders", "hours", "confirmation", "level"] {
        assert!(v.get(k).is_some(), "{k}");
    }
    discard(&p.confirmation.id);
}

#[test]
fn a_sessions_own_envelope_never_falls_back_to_the_default() {
    let d = dir();
    let env = store(&d);
    let rec = Rec::default();
    grant_safe(&env, 8, NOW, &rec);
    assert!(
        env.envelope_for(SESSION, NOW + 2).is_some(),
        "the default covers every session"
    );
    assert!(
        env.own_envelope_for(SESSION, NOW + 2).is_none(),
        "only an envelope granted for this session is its own"
    );
}

// ---- 0.6.4 owner A1 (ADR-2026-12-19-agent-runs-ordinary-commands) ------------------------------

/// An "Auto for safe actions" granted before 0.6.4 (local-undoable, commands only in the sandbox)
/// is still the safe mode and renews, but keeps its rule: a renewal never widens what the member
/// confirmed.
#[test]
fn a_safe_mode_granted_before_0_6_4_renews_with_its_own_rule() {
    let d = dir();
    let env = store(&d);
    let rec = Rec::default();
    let terms = safe_terms_in(&grants(), Some(WORK), 8, NOW).expect("terms");
    let old = env
        .grant_with_taint(
            "env-00000000000000000000beef",
            &terms,
            crate::lanes::l2::hic::envelope::TaintRule::LocalUndoable {
                shell_unsandboxed: false,
            },
            None,
            &grants(),
            0,
            NOW,
            &rec,
        )
        .expect("granted");
    assert!(is_safe_mode(&old));
    let at = NOW + 5 * HOUR_MS;
    let renewed = safe_renew(&env, &grants(), HicLevel::Envelope, at, &rec)
        .expect("ok")
        .expect("renewed");
    assert_eq!(renewed.taint, StoredTaint::LocalUndoable);
}

#[test]
fn hermes_session_allow_takes_the_held_commands_folder_from_hermes_list() {
    let pending = serde_json::json!([
        {"id": "sh-1", "tool": "shell_run", "argv": ["cargo", "test"], "cwd": "/home/m/work/app"},
        {"id": "sh-2", "tool": "shell_run", "argv": ["ls"], "cwd": "relative/dir"},
        {"id": "sh-3", "tool": "other", "cwd": "/home/m/work"},
        {"id": "sh-4", "tool": "shell_run", "argv": ["ls"], "cwd": "/home/m/../etc"},
        {"id": "sh-5", "tool": "shell_run", "argv": ["ls"], "cwd": "/a"},
        {"id": "sh-5", "tool": "shell_run", "argv": ["ls"], "cwd": "/b"},
    ]);
    assert_eq!(
        held_folder(&pending, "sh-1").expect("folder"),
        std::path::PathBuf::from("/home/m/work/app")
    );
    for bad in ["sh-2", "sh-3", "sh-4", "sh-5", "sh-9"] {
        assert!(held_folder(&pending, bad).is_err(), "{bad}");
    }
    assert!(held_folder(&serde_json::json!({}), "sh-1").is_err());
}

#[test]
fn a_hermes_session_allowance_is_the_safe_rule_in_the_held_folder() {
    use crate::lanes::l2::hic::envelope_store::StoredTaint;
    let d = dir();
    let env = store(&d);
    let levels = LevelStore::new(d.0.join("levels"));
    let folder = std::path::PathBuf::from("/home/m/work/app");
    let p = session_allow_prepare(&env, &levels, &grants(), "hermes-s1", Some(&folder), NOW)
        .expect("prepared");
    assert_eq!(p.folders, vec!["/home/m/work/app".to_string()]);
    let e = grant_confirm(
        &env,
        &p.confirmation.id,
        &grants(),
        0,
        NOW + 1,
        &Rec::default(),
        None,
    )
    .expect("granted");
    assert_eq!(e.taint, StoredTaint::SafeCommands);
    assert_eq!(e.session_id.as_deref(), Some("hermes-s1"));
}

/// 0.6.4 review hardening: the Hermes allowance takes the held folder where it really is, as the
/// ACP path does (a link inside a grant that points elsewhere is judged where it points).
#[test]
fn the_hermes_held_folder_is_judged_where_it_really_is() {
    let d = dir();
    let real = d.0.join("elsewhere");
    std::fs::create_dir_all(&real).expect("real");
    let link = d.0.join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &link).expect("link");
    #[cfg(not(unix))]
    std::fs::create_dir_all(&link).expect("dir");
    let pending = serde_json::json!([
        {"id": "sh-1", "tool": "shell_run", "argv": ["ls"], "cwd": link.to_string_lossy()},
        {"id": "sh-2", "tool": "shell_run", "argv": ["ls"], "cwd": d.0.join("missing").to_string_lossy()},
    ]);
    let got = held_folder_real(&pending, "sh-1").expect("folder");
    assert_eq!(got, std::fs::canonicalize(&real).expect("canonical"));
    assert!(
        held_folder_real(&pending, "sh-2").is_err(),
        "a folder that does not exist is refused"
    );
}

// Review note on #1931: the allowance only RAISES a session that asks before each step (HIC-1) to
// HIC-2. A session the member set to HIC-3 keeps HIC-3 (no change prepared), and a session at HIC-0
// (observe only) is refused: nothing runs at HIC-0, so an allowance there would grant nothing.
#[test]
fn session_allow_keeps_a_hic3_session_at_hic3() {
    let d = dir();
    let env = store(&d);
    let levels = LevelStore::new(d.0.join("levels"));
    let rec = Rec::default();
    let c = levels.lower_prepare(SESSION, "3", NOW).expect("prepare");
    levels.lower_confirm(&c.id, NOW + 1, &rec).expect("confirm");
    let p = session_allow_prepare(
        &env,
        &levels,
        &grants(),
        SESSION,
        Some(Path::new(WORK)),
        NOW + 2,
    )
    .expect("prepared");
    assert!(p.level.is_none(), "HIC-3 is never moved to HIC-2");
    discard(&p.confirmation.id);
}

#[test]
fn session_allow_refuses_a_hic0_session_and_never_moves_it() {
    let d = dir();
    let env = store(&d);
    let levels = LevelStore::new(d.0.join("levels"));
    let rec = Rec::default();
    levels
        .raise_control(SESSION, "0", NOW, &rec)
        .expect("observe only");
    let e = session_allow_prepare(
        &env,
        &levels,
        &grants(),
        SESSION,
        Some(Path::new(WORK)),
        NOW + 1,
    )
    .expect_err("HIC-0 is refused");
    assert!(e.contains("HIC-0"), "{e}");
    assert_eq!(
        levels.read(Some(SESSION)).0.in_force(),
        HicLevel::Observe,
        "the level is untouched"
    );
}
