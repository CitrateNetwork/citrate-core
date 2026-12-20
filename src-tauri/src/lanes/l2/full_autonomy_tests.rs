//! 0.6.3 AI-7: Full autonomy (AUTONOMY-REVIEW 3.5 and 3.9 scenarios "Full autonomy needs two
//! confirmations", "never signs", "never widens its own permissions", "does not message people
//! unless the member ticked it", "expires"; owner D1, D2, D3, D12; the review requirement that a
//! revoked profile ends it at once).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::hic_records::HicEvent;
use crate::lanes::l2::hic::action::{ActionClass, ActionCost, ActionRequest, ActionScope, Harness};
use crate::lanes::l2::hic::engine::{
    AllowBasis, ApprovalRoute, Decision, DecisionRecorder, HicEngine, PolicySource,
};
use crate::lanes::l2::hic::envelope::{GrantedRoot, TaintRule};
use crate::lanes::l2::hic::level::HicLevel;
use crate::lanes::l2::hic::store::{ChangeRecorder, LevelStore};
use crate::lanes::l2::runtime_profile::{
    ask_each_time, default_terms, profile_roots, ProfileSource, ProfileStore, ProfileTerms,
    ProfileVersion, Signer,
};
use crate::provider_fixtures_tests::MemKeyring;

const NOW: u64 = 1_800_000_000_000;
const WORK: &str = "/home/m/Work";
const HOUR: u64 = 3_600_000;

fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!(
        "core-full-autonomy-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn grants() -> Vec<GrantedRoot> {
    vec![GrantedRoot {
        root: PathBuf::from(WORK),
        write: true,
    }]
}

fn who() -> Signer {
    Signer {
        member: "0x00000000000000000000000000000000000000aa".into(),
        device: "dev_0123456789".into(),
    }
}

/// Keeps every record after checking it against the outbox's own rules, or refuses them all.
#[derive(Default)]
struct Rec {
    events: Mutex<Vec<HicEvent>>,
    fail: bool,
}

impl Rec {
    fn failing() -> Rec {
        Rec {
            fail: true,
            ..Rec::default()
        }
    }
    fn events(&self) -> Vec<HicEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl ChangeRecorder for Rec {
    fn record(&self, ev: HicEvent, _: u64) -> Result<(), String> {
        crate::hic_records::validate(&ev)?;
        if self.fail {
            return Err("outbox down".into());
        }
        self.events.lock().unwrap().push(ev);
        Ok(())
    }
}

struct Decisions;

impl DecisionRecorder for Decisions {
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

fn profiles(tag: &str) -> ProfileStore {
    ProfileStore::open(tmp(tag), Arc::new(MemKeyring::default()))
}

fn sign(store: &ProfileStore, terms: ProfileTerms) -> ProfileVersion {
    store
        .sign_off(&terms, None, &grants(), &who(), NOW, &Rec::default())
        .expect("signed")
}

fn goose() -> ProfileTerms {
    default_terms("goose", &[WORK.to_string()])
}

fn hermes() -> ProfileTerms {
    default_terms("hermes", &[WORK.to_string()])
}

fn ask(runtimes: &[&str], hours: u32, messages: bool) -> FullAutonomyRequest {
    FullAutonomyRequest {
        runtimes: runtimes.iter().map(|s| (*s).to_string()).collect(),
        hours,
        messages,
        typed: TYPED_PHRASE.into(),
    }
}

/// Turns Full autonomy on for `runtimes` through both steps.
fn turn_on(fa: &FullAutonomy, store: &ProfileStore, runtimes: &[&str], messages: bool) -> Rec {
    let rec = Rec::default();
    let c = fa
        .prepare(store, &ask(runtimes, DEFAULT_HOURS, messages), NOW)
        .expect("prepared");
    fa.confirm(store, &c.id, NOW + 1, &rec).expect("on");
    rec
}

fn req(session: &str, class: ActionClass, path: Option<&str>) -> ActionRequest {
    let harness = match session.split(':').next() {
        Some("codex") => Harness::Codex,
        Some("hermes") => Harness::Hermes,
        _ => Harness::Goose,
    };
    ActionRequest {
        session_id: session.into(),
        agent_id: "agent".into(),
        harness,
        class,
        scope: ActionScope {
            path: path.map(PathBuf::from),
            ..ActionScope::default()
        },
        cost: ActionCost::default(),
        tainted: true,
        in_sandbox: false,
        command_checked: false,
        summary: "an action".into(),
    }
}

fn engine(store: &ProfileStore, fa: &Arc<FullAutonomy>, tag: &str) -> HicEngine {
    let levels = LevelStore::new(tmp(tag));
    let p2 = store.clone();
    let src = ProfileSource::new(Box::new(levels.clone()), levels, move || p2.clone())
        .with_grants(|_| Ok(grants()))
        .with_full_autonomy(fa.clone());
    HicEngine::new(Box::new(src), Box::new(Decisions))
}

fn is_full_allow(d: &Decision) -> bool {
    matches!(d, Decision::Allow { basis: AllowBasis::Envelope { id, .. }, .. } if id.starts_with(FULL_ENVELOPE_PREFIX))
}

fn asks(d: &Decision, route: ApprovalRoute) -> bool {
    matches!(d, Decision::Ask { route: r, .. } if *r == route)
}

// ---- D3: time ----

#[test]
fn two_hours_by_default_and_eight_at_most() {
    assert_eq!(DEFAULT_HOURS, 2);
    assert_eq!(MAX_HOURS, 8);
    // The panel offers the same default and maximum.
    let ts = include_str!("../../../../src/agent/modes/fullAutonomy.ts");
    assert!(ts.contains(&format!(
        "export const DEFAULT_FULL_HOURS = {DEFAULT_HOURS};"
    )));
    assert!(
        ts.contains(&format!("{MAX_HOURS}]")),
        "FULL_HOURS ends at the maximum"
    );
    let store = profiles("hours");
    sign(&store, goose());
    let fa = FullAutonomy::default();
    for bad in [0, 9, 24] {
        assert!(
            fa.prepare(&store, &ask(&["goose"], bad, false), NOW)
                .is_err(),
            "{bad} hours"
        );
    }
    let c = fa
        .prepare(&store, &ask(&["goose"], 8, false), NOW)
        .expect("8 hours");
    assert_eq!(c.hours, 8);
    let rec = Rec::default();
    let v = fa.confirm(&store, &c.id, NOW + 10, &rec).expect("on");
    assert_eq!(v.ends_at_ms, Some(NOW + 10 + 8 * HOUR));
}

// ---- turning it on: typed, two steps, recorded first ----

#[test]
fn turning_on_needs_the_typed_phrase() {
    let store = profiles("typed");
    sign(&store, goose());
    let fa = FullAutonomy::default();
    let mut r = ask(&["goose"], 2, false);
    for typed in ["", "yes", "turn on full", "turn on full autonomy now"] {
        r.typed = typed.into();
        let e = fa.prepare(&store, &r, NOW).unwrap_err();
        assert!(e.contains(TYPED_PHRASE), "{typed:?}: {e}");
    }
    r.typed = "  Turn On Full Autonomy ".into();
    assert!(fa.prepare(&store, &r, NOW).is_ok());
}

#[test]
fn only_runtimes_with_a_signed_auto_profile_can_be_picked() {
    let store = profiles("bind");
    sign(&store, goose());
    let fa = FullAutonomy::default();
    let e = fa
        .prepare(&store, &ask(&["codex"], 2, false), NOW)
        .unwrap_err();
    assert!(e.contains("Sign its profile first"), "{e}");
    assert!(fa.prepare(&store, &ask(&[], 2, false), NOW).is_err());
    assert!(fa
        .prepare(&store, &ask(&["goose", "goose"], 2, false), NOW)
        .is_err());
    assert!(fa
        .prepare(&store, &ask(&["gemini-cli"], 2, false), NOW)
        .is_err());
    sign(&store, ask_each_time("codex"));
    assert!(
        fa.prepare(&store, &ask(&["codex"], 2, false), NOW).is_err(),
        "an ask-each-time profile gives nothing to stay inside"
    );
    // Sending as the member cannot be ticked in this build: Core cannot tell a message from a
    // pull request in a connector call (D1, D12).
    assert_eq!(
        fa.prepare(&store, &ask(&["goose"], 2, true), NOW)
            .expect_err("messages refused"),
        MESSAGES_UNAVAILABLE
    );
    let c = fa
        .prepare(&store, &ask(&["goose"], 2, false), NOW)
        .expect("prepared");
    assert_eq!(c.runtimes[0].runtime_id, "goose");
    assert_eq!(c.runtimes[0].version, 1);
    assert!(!c.messages);
    assert!(c
        .consequences
        .iter()
        .any(|s| s.contains("not undone automatically")));
    assert!(!c.consequences.iter().any(|s| s.contains("can be undone")));
    assert!(c.always_asks.iter().any(|s| s.contains("Signing")));
    assert!(c.always_asks.iter().any(|s| s.contains("pull request")));
    // The box is gone (review round 1): the list says messages always ask, nothing about ticking.
    assert!(c
        .always_asks
        .iter()
        .any(|s| *s == "Sending messages as you"));
    assert!(!c.always_asks.iter().any(|s| s.contains("tick")));
}

#[test]
fn prepare_changes_nothing_and_confirm_records_first() {
    let store = profiles("confirm");
    sign(&store, goose());
    let fa = FullAutonomy::default();
    let c = fa
        .prepare(&store, &ask(&["goose"], 2, false), NOW)
        .expect("prepared");
    assert!(
        !fa.status(&store, NOW, &Rec::default()).on,
        "prepare turns nothing on"
    );
    // A record that cannot be written turns nothing on, and the id is used up.
    assert!(fa.confirm(&store, &c.id, NOW + 1, &Rec::failing()).is_err());
    assert!(!fa.status(&store, NOW + 2, &Rec::default()).on);
    assert!(fa.confirm(&store, &c.id, NOW + 3, &Rec::default()).is_err());

    let c = fa
        .prepare(&store, &ask(&["goose"], 2, false), NOW)
        .expect("prepared");
    let rec = Rec::default();
    let v = fa.confirm(&store, &c.id, NOW + 1, &rec).expect("on");
    assert!(v.on);
    assert_eq!(v.ends_at_ms, Some(NOW + 1 + 2 * HOUR));
    let ev = rec.events();
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].kind, "hic.level_changed");
    assert!(ev[0].subject.contains("full autonomy on for goose"));
    assert_eq!(ev[0].evidence[0].kind, EVIDENCE_KIND);
    assert!(ev[0].reason.contains("messages as the member ask"));
    assert!(
        fa.confirm(&store, &c.id, NOW + 2, &Rec::default()).is_err(),
        "one-shot"
    );
}

#[test]
fn a_confirmation_expires_and_a_changed_profile_refuses_it() {
    let store = profiles("expire");
    sign(&store, goose());
    let fa = FullAutonomy::default();
    let c = fa
        .prepare(&store, &ask(&["goose"], 2, false), NOW)
        .expect("prepared");
    assert!(fa
        .confirm(&store, &c.id, NOW + CONFIRM_WINDOW_MS, &Rec::default())
        .is_err());
    let c = fa
        .prepare(&store, &ask(&["goose"], 2, false), NOW)
        .expect("prepared");
    let mut narrower = goose();
    narrower.still_asks = vec!["ShellExec".into()];
    let base = store
        .current("goose")
        .signed()
        .map(|v| v.terms_hash.clone());
    store
        .sign_off(
            &narrower,
            base.as_deref(),
            &grants(),
            &who(),
            NOW,
            &Rec::default(),
        )
        .expect("v2");
    let e = fa
        .confirm(&store, &c.id, NOW + 1, &Rec::default())
        .unwrap_err();
    assert!(e.contains("changed"), "{e}");
    assert!(!fa.status(&store, NOW + 2, &Rec::default()).on);
}

// ---- the envelope: inside the signed profile ----

#[test]
fn the_envelope_stays_inside_each_signed_profile() {
    use ActionClass as C;
    let store = profiles("env");
    let g = sign(&store, goose());
    let h = sign(&store, hermes());
    let wt = PathBuf::from("/home/m/.citrate/wt/s1");
    let c = sign(&store, default_terms("codex", &[]));
    let fa = FullAutonomy::default();
    let roots = |v: &ProfileVersion, w: Option<&std::path::Path>| {
        profile_roots(v, w, &grants()).expect("roots")
    };
    assert_eq!(
        fa.envelope_for(&g, "goose:s1", roots(&g, None), false, 0, NOW),
        None,
        "off"
    );
    let _ = turn_on(&fa, &store, &["codex", "goose", "hermes"], false);

    let e = fa
        .envelope_for(&g, "goose:s1", roots(&g, None), false, 0, NOW)
        .expect("goose");
    assert_eq!(
        e.action_classes,
        vec![C::FsWrite, C::FsDelete, C::ShellExec, C::NetEgress]
    );
    assert_eq!(e.scope_roots, vec![PathBuf::from(WORK)]);
    assert_eq!(e.taint, TaintRule::Waived);
    assert_eq!(e.expires_at_ms, NOW + 1 + 2 * HOUR);
    assert!(e.id.starts_with(FULL_ENVELOPE_PREFIX));
    assert!(!e.faucet && e.model_spend_micro_usd == 0);

    // Codex: its worktree only; its network is the registry allowlist, so the internet asks;
    // its commands leave its own sandbox only by asking, so commands ask.
    let e = fa
        .envelope_for(&c, "codex:s1", roots(&c, Some(&wt)), false, 0, NOW)
        .expect("codex");
    assert_eq!(e.action_classes, vec![C::FsWrite, C::FsDelete, C::GitLocal]);
    assert_eq!(e.scope_roots, vec![wt]);

    // Hermes over ACP has no sandbox: no commands. Its held commands run sandboxed: commands.
    let e = fa
        .envelope_for(&h, "hermes:s1", roots(&h, None), false, 0, NOW)
        .expect("hermes acp");
    assert!(!e.action_classes.contains(&C::ShellExec));
    let e = fa
        .envelope_for(&h, "hermes:s1", roots(&h, None), true, 0, NOW)
        .expect("hermes shell");
    assert!(e.action_classes.contains(&C::ShellExec));

    for e in [
        fa.envelope_for(&g, "goose:s1", roots(&g, None), true, 0, NOW),
        fa.envelope_for(&h, "hermes:s1", roots(&h, None), true, 0, NOW),
    ]
    .into_iter()
    .flatten()
    {
        for cl in &e.action_classes {
            assert!(cl.envelope_eligible(), "{cl:?}");
            assert!(*cl != C::McpWrite, "messages were not ticked");
        }
    }
    assert_eq!(
        fa.envelope_for(&g, "goose:s1", vec![], false, 0, NOW),
        None,
        "no folder, nothing"
    );
    assert_eq!(
        fa.envelope_for(
            &g,
            "goose:s1",
            roots(&g, None),
            false,
            0,
            NOW + 1 + 2 * HOUR
        ),
        None,
        "time is up"
    );
}

#[test]
fn messages_only_when_ticked_and_still_asks_come_out() {
    use ActionClass as C;
    let store = profiles("msg");
    let mut t = goose();
    t.still_asks = vec!["ShellExec".into()];
    let g = sign(&store, t);
    let fa = FullAutonomy::default();
    // Messages cannot be ticked in this build, so connector writes are never in the envelope.
    assert!(fa.prepare(&store, &ask(&["goose"], 2, true), NOW).is_err());
    let _ = turn_on(&fa, &store, &["goose"], false);
    let e = fa
        .envelope_for(&g, "goose:s1", vec![PathBuf::from(WORK)], false, 0, NOW)
        .expect("envelope");
    assert!(!e.action_classes.contains(&C::McpWrite));
    assert!(
        !e.action_classes.contains(&C::ShellExec),
        "the member's still-asks win"
    );
}

#[test]
fn a_version_it_was_not_turned_on_with_gives_nothing() {
    let store = profiles("ver");
    let g = sign(&store, goose());
    let fa = FullAutonomy::default();
    let _ = turn_on(&fa, &store, &["goose"], false);
    let mut other = g.clone();
    other.version = 2;
    assert_eq!(
        fa.envelope_for(&other, "goose:s1", vec![PathBuf::from(WORK)], false, 0, NOW),
        None
    );
    let mut revoked = g.clone();
    revoked.revoked_at_ms = Some(NOW);
    assert_eq!(
        fa.envelope_for(
            &revoked,
            "goose:s1",
            vec![PathBuf::from(WORK)],
            false,
            0,
            NOW
        ),
        None
    );
    let mut forged = g.clone();
    forged.terms_hash = format!("0x{}", "0".repeat(64));
    assert_eq!(
        fa.envelope_for(
            &forged,
            "goose:s1",
            vec![PathBuf::from(WORK)],
            false,
            0,
            NOW
        ),
        None
    );
}

// ---- the engine: what runs and what always asks (D1, D12) ----

#[test]
fn the_engine_runs_the_envelope_and_always_asks_for_the_rest() {
    let store = profiles("engine");
    sign(&store, goose());
    let fa = Arc::new(FullAutonomy::default());
    let eng = engine(&store, &fa, "engine-levels");
    let inside = "/home/m/Work/notes.md";
    // Before: the profile envelope has no delete.
    let d = eng.decide(&req("goose:s1", ActionClass::FsDelete, Some(inside)), NOW);
    assert!(asks(&d, ApprovalRoute::ControlDecision), "{d:?}");

    let _ = turn_on(&fa, &store, &["goose"], false);
    let d = eng.decide(
        &req("goose:s1", ActionClass::FsDelete, Some(inside)),
        NOW + 2,
    );
    assert!(is_full_allow(&d), "tainted delete inside the folder: {d:?}");
    let d = eng.decide(
        &req("goose:s1", ActionClass::FsWrite, Some("/home/m/Other/a.md")),
        NOW + 3,
    );
    assert!(
        asks(&d, ApprovalRoute::ControlDecision),
        "outside the profile folder"
    );
    for class in [
        ActionClass::ChainTxPropose,
        ActionClass::KeyOp,
        ActionClass::Publish40204,
    ] {
        let d = eng.decide(&req("goose:s1", class, None), NOW + 4);
        assert!(
            asks(&d, ApprovalRoute::SignatureCeremony),
            "{class:?}: {d:?}"
        );
    }
    for class in [ActionClass::GrantChange, ActionClass::HicLevelChange] {
        let d = eng.decide(&req("goose:s1", class, None), NOW + 5);
        assert!(asks(&d, ApprovalRoute::ControlDecision), "{class:?}: {d:?}");
    }
    let d = eng.decide(&req("goose:s1", ActionClass::GitPush, Some(WORK)), NOW + 6);
    assert!(asks(&d, ApprovalRoute::ControlDecision), "push asks (D12)");
    let d = eng.decide(&req("goose:s1", ActionClass::McpWrite, None), NOW + 7);
    assert!(
        asks(&d, ApprovalRoute::ControlDecision),
        "messages not ticked"
    );
    let mut spend = req("goose:s1", ActionClass::FsWrite, Some(inside));
    spend.cost.wei = 1;
    let d = eng.decide(&spend, NOW + 8);
    assert!(!is_full_allow(&d), "nothing that moves value");
    // Another runtime with no activation is untouched.
    let d = eng.decide(
        &req("codex:s1", ActionClass::FsDelete, Some(inside)),
        NOW + 9,
    );
    assert!(!is_full_allow(&d));

    // Stop: back to the signed profile, not to every effect asking.
    let stopped = fa.stop(NOW + 10, &Rec::default());
    assert!(!stopped.view.on && stopped.record_error.is_none());
    let d = eng.decide(
        &req("goose:s1", ActionClass::FsDelete, Some(inside)),
        NOW + 11,
    );
    assert!(asks(&d, ApprovalRoute::ControlDecision));
    let d = eng.decide(
        &req("goose:s1", ActionClass::FsWrite, Some(inside)),
        NOW + 12,
    );
    assert!(
        matches!(d, Decision::Allow { .. }),
        "the profile still holds: {d:?}"
    );
}

#[test]
fn ticked_messages_run_but_a_pull_request_still_asks() {
    let store = profiles("pr");
    sign(&store, goose());
    let fa = Arc::new(FullAutonomy::default());
    let eng = engine(&store, &fa, "pr-levels");
    // Messages cannot be ticked in this build (no structured connector identity): every
    // connector write asks, whatever the agent titles it, a message as much as a pull request.
    let _ = turn_on(&fa, &store, &["goose"], false);
    for title in ["slack__send_message", "Post the weekly update", "other"] {
        let mut w = req("goose:s1", ActionClass::McpWrite, None);
        w.scope.tool = Some("other".into());
        w.summary = format!("goose: {title}");
        let d = eng.decide(&w, NOW + 2);
        assert!(asks(&d, ApprovalRoute::ControlDecision), "{title}: {d:?}");
    }
    for tool in [
        "github__create_pull_request",
        "github__merge_pull_request",
        "github__push_files",
        "gitlab__create-pr",
    ] {
        let mut pr = req("goose:s1", ActionClass::McpWrite, None);
        pr.scope.tool = Some(tool.into());
        let d = eng.decide(&pr, NOW + 3);
        assert!(asks(&d, ApprovalRoute::ControlDecision), "{tool}: {d:?}");
    }
}

#[test]
fn push_or_pull_request_matches_only_those() {
    let mut r = req("goose:s1", ActionClass::McpWrite, None);
    for (tool, hit) in [
        ("slack__send_message", false),
        ("gsheets__append_row", false),
        ("github__create_issue_comment", false),
        ("github__create_pull_request", true),
        ("github__push_files", true),
        ("github__merge_pull_request", true),
        ("Open PR", true),
    ] {
        r.scope.tool = Some(tool.into());
        assert_eq!(push_or_pull_request(&r), hit, "{tool}");
    }
}

// ---- revoke, change and time end it at once ----

#[test]
fn a_revoked_profile_ends_full_autonomy_at_once() {
    let store = profiles("revoke");
    sign(&store, goose());
    let fa = Arc::new(FullAutonomy::default());
    let eng = engine(&store, &fa, "revoke-levels");
    let _ = turn_on(&fa, &store, &["goose"], false);
    let inside = "/home/m/Work/a.md";
    assert!(is_full_allow(&eng.decide(
        &req("goose:s1", ActionClass::FsDelete, Some(inside)),
        NOW + 2
    )));
    store
        .revoke("goose", &who(), NOW + 3, &Rec::default())
        .expect("revoked");
    // The next ask: nothing from Full autonomy or the profile.
    let d = eng.decide(
        &req("goose:s1", ActionClass::FsWrite, Some(inside)),
        NOW + 4,
    );
    assert!(asks(&d, ApprovalRoute::ControlDecision), "{d:?}");
    // The status read ends it with a record.
    let rec = Rec::default();
    let v = fa.status(&store, NOW + 5, &rec);
    assert!(!v.on);
    assert!(v.ended.iter().any(|w| w.contains("goose")));
    assert!(rec.events()[0]
        .subject
        .contains("full autonomy ended for goose"));
}

#[test]
fn ending_one_runtime_keeps_the_others_and_is_recorded() {
    let store = profiles("end-one");
    sign(&store, goose());
    sign(&store, hermes());
    let fa = FullAutonomy::default();
    let _ = turn_on(&fa, &store, &["goose", "hermes"], false);
    let rec = Rec::default();
    assert_eq!(fa.end_runtime("goose", "revoked", NOW + 2, &rec), None);
    let v = fa.status(&store, NOW + 3, &Rec::default());
    assert!(v.on);
    assert_eq!(v.runtimes.len(), 1);
    assert_eq!(v.runtimes[0].runtime_id, "hermes");
    assert_eq!(rec.events().len(), 1);
    // A record that fails is reported; it still ends.
    let e = fa.end_runtime("hermes", "revoked", NOW + 4, &Rec::failing());
    assert!(e.is_some());
    assert!(!fa.status(&store, NOW + 5, &Rec::default()).on);
    assert_eq!(
        fa.end_runtime("hermes", "again", NOW + 6, &Rec::default()),
        None
    );
}

#[test]
fn time_running_out_ends_it_with_a_record() {
    let store = profiles("time");
    sign(&store, goose());
    let fa = FullAutonomy::default();
    let _ = turn_on(&fa, &store, &["goose"], false);
    let rec = Rec::default();
    assert!(fa.status(&store, NOW + 2 * HOUR, &rec).on);
    let v = fa.status(&store, NOW + 1 + 2 * HOUR, &rec);
    assert!(!v.on);
    assert!(v.ended.iter().any(|w| w.contains("time ran out")));
    assert_eq!(rec.events().len(), 1);
}

#[test]
fn a_stop_between_the_read_and_the_use_wins() {
    let store = profiles("race");
    let g = sign(&store, goose());
    let fa = FullAutonomy::default();
    let _ = turn_on(&fa, &store, &["goose"], false);
    let e = fa
        .envelope_for(&g, "goose:s1", vec![PathBuf::from(WORK)], false, 0, NOW)
        .expect("envelope");
    let r = req("goose:s1", ActionClass::FsWrite, Some("/home/m/Work/a"));
    assert!(fa.check_use(&r, &e.id, NOW + 2).is_ok());
    let _ = fa.stop(NOW + 3, &Rec::default());
    assert!(fa.check_use(&r, &e.id, NOW + 4).is_err());
    // A later activation does not revive an envelope of the earlier one.
    let _ = turn_on(&fa, &store, &["goose"], false);
    assert!(fa.check_use(&r, &e.id, NOW + 5).is_err());
}

#[test]
fn an_envelope_read_before_the_end_is_not_used_after_it() {
    let store = profiles("race-end");
    let g = sign(&store, goose());
    let fa = FullAutonomy::default();
    let _ = turn_on(&fa, &store, &["goose"], false);
    let ends = NOW + 1 + u64::from(DEFAULT_HOURS) * HOUR;
    let e = fa
        .envelope_for(
            &g,
            "goose:s1",
            vec![PathBuf::from(WORK)],
            false,
            0,
            ends - 1,
        )
        .expect("envelope just before the end");
    let r = req("goose:s1", ActionClass::FsWrite, Some("/home/m/Work/a"));
    assert!(fa.check_use(&r, &e.id, ends - 1).is_ok());
    // No status read ended it yet; the use itself sees the time has run out.
    assert!(fa.check_use(&r, &e.id, ends).is_err());
}

#[test]
fn renewing_is_turning_it_on_again() {
    let store = profiles("renew");
    sign(&store, goose());
    let fa = FullAutonomy::default();
    let _ = turn_on(&fa, &store, &["goose"], false);
    let c = fa
        .prepare(&store, &ask(&["goose"], 4, false), NOW + HOUR)
        .expect("prepared");
    let v = fa
        .confirm(&store, &c.id, NOW + HOUR, &Rec::default())
        .expect("renewed");
    assert_eq!(v.ends_at_ms, Some(NOW + HOUR + 4 * HOUR));
}

// ---- only the member: no agent path ----

#[test]
fn no_agent_tool_reaches_full_autonomy() {
    for (file, text) in [
        ("node_mcp_tools.rs", include_str!("../../node_mcp_tools.rs")),
        (
            "node_mcp_hermes.rs",
            include_str!("../../node_mcp_hermes.rs"),
        ),
        (
            "lanes/l1/chat_tools.rs",
            include_str!("../l1/chat_tools.rs"),
        ),
        (
            "lanes/l1/connector_tools.rs",
            include_str!("../l1/connector_tools.rs"),
        ),
    ] {
        assert!(
            !text.contains("full_autonomy"),
            "{file} names Full autonomy"
        );
    }
    let main = include_str!("../../../permissions/l2-commands.toml");
    for c in [
        "full_autonomy_prepare",
        "full_autonomy_confirm",
        "full_autonomy_stop",
    ] {
        assert!(main.contains(&format!("\"{c}\"")), "{c} main window only");
    }
    let popout = include_str!("../../../capabilities/popout.json");
    assert!(!popout.contains("full_autonomy") && !popout.contains("l2-commands"));
}

// ---- Hermes's held commands ----

fn hermes_source(store: &ProfileStore, fa: &Arc<FullAutonomy>, tag: &str) -> HermesShellSource {
    let levels = LevelStore::new(tmp(tag));
    let p2 = store.clone();
    HermesShellSource {
        inner: Box::new(levels.clone()),
        levels,
        profiles: Box::new(move || Ok(p2.clone())),
        grants: Box::new(|_| Ok(grants())),
        full: fa.clone(),
        used: Mutex::default(),
    }
}

#[test]
fn hermes_held_commands_run_under_full_autonomy_and_stop_on_revoke() {
    let store = profiles("hermes-shell");
    sign(&store, hermes());
    let fa = Arc::new(FullAutonomy::default());
    let eng = HicEngine::new(
        Box::new(hermes_source(&store, &fa, "hermes-shell-levels")),
        Box::new(Decisions),
    );
    let mut cmd = req("hermes-s1", ActionClass::ShellExec, Some(WORK));
    cmd.in_sandbox = true;
    cmd.summary = format!(
        "{}: cargo with 1 arguments (in {WORK})",
        crate::lanes::l2::hic::auto_decider::BUILD_TEST_GIT_LABEL
    );
    let d = eng.decide(&cmd, NOW);
    assert!(asks(&d, ApprovalRoute::ControlDecision), "off: {d:?}");
    let _ = turn_on(&fa, &store, &["hermes"], false);
    let d = eng.decide(&cmd, NOW + 2);
    assert!(
        is_full_allow(&d),
        "tainted held command in the folder: {d:?}"
    );
    // Outside Core's sandbox a held command still asks, whatever the sidecar says.
    let mut bare = cmd.clone();
    bare.in_sandbox = false;
    let d = eng.decide(&bare, NOW + 2);
    assert!(
        asks(&d, ApprovalRoute::ControlDecision),
        "unsandboxed: {d:?}"
    );
    store
        .revoke("hermes", &who(), NOW + 3, &Rec::default())
        .expect("revoked");
    let d = eng.decide(&cmd, NOW + 4);
    assert!(asks(&d, ApprovalRoute::ControlDecision), "revoked: {d:?}");
}

#[test]
fn a_revoked_hermes_profile_ends_and_refuses_modes() {
    let store = profiles("hermes-mode");
    assert!(
        !profile_revoked(&store, "hermes"),
        "never signed is not revoked"
    );
    sign(&store, hermes());
    assert!(!profile_revoked(&store, "hermes"));
    store
        .revoke("hermes", &who(), NOW + 1, &Rec::default())
        .expect("revoked");
    assert!(profile_revoked(&store, "hermes"));
    assert!(crate::lanes::l2::autonomy_modes::mode_refusal(true).is_err());
    assert!(crate::lanes::l2::autonomy_modes::mode_refusal(false).is_ok());
    // The source drops the mode envelope the inner store gives.
    struct WithEnvelope;
    impl PolicySource for WithEnvelope {
        fn policy(&self, _: &str, _: u64) -> crate::lanes::l2::hic::engine::SessionPolicy {
            crate::lanes::l2::hic::engine::SessionPolicy {
                level: crate::lanes::l2::hic::level::LevelRead::Set(HicLevel::Envelope),
                envelope: Some(crate::lanes::l2::hic::envelope::Envelope {
                    id: "env-1".into(),
                    action_classes: vec![ActionClass::ShellExec],
                    scope_roots: vec![PathBuf::from(WORK)],
                    max_ops: 10,
                    ops_used: 0,
                    max_wall_ms: HOUR,
                    wall_used_ms: 0,
                    expires_at_ms: NOW + HOUR,
                    model_spend_micro_usd: 0,
                    model_spent_micro_usd: 0,
                    faucet: false,
                    taint: TaintRule::Strict,
                }),
                worktree: None,
                caps: Default::default(),
            }
        }
        fn consume_envelope(
            &self,
            _: &ActionRequest,
            _: &str,
            _: &crate::lanes::l2::hic::envelope::SpendCaps,
            _: u64,
        ) -> Result<u32, String> {
            Ok(1)
        }
    }
    let fa = Arc::new(FullAutonomy::default());
    let mut src = hermes_source(&store, &fa, "hermes-mode-levels");
    src.inner = Box::new(WithEnvelope);
    assert!(src.policy("hermes-s1", NOW + 2).envelope.is_none());
    let mut broken = hermes_source(&store, &fa, "hermes-mode-levels-2");
    broken.inner = Box::new(WithEnvelope);
    broken.profiles = Box::new(|| Err("no app data".into()));
    assert!(broken.policy("hermes-s1", NOW + 2).envelope.is_none());
}

// ---- review round 1 (#1904) ----

#[test]
fn hermes_runs_only_the_commands_its_profile_allows() {
    let store = profiles("hermes-cmds");
    sign(&store, hermes());
    let fa = Arc::new(FullAutonomy::default());
    let eng = HicEngine::new(
        Box::new(hermes_source(&store, &fa, "hermes-cmds-levels")),
        Box::new(Decisions),
    );
    let _ = turn_on(&fa, &store, &["hermes"], false);
    let mut build = req("hermes-s1", ActionClass::ShellExec, Some(WORK));
    build.in_sandbox = true;
    build.summary = format!(
        "{}: cargo with 1 arguments (in {WORK})",
        crate::lanes::l2::hic::auto_decider::BUILD_TEST_GIT_LABEL
    );
    assert!(is_full_allow(&eng.decide(&build, NOW + 2)));
    // Any other command asks under the default "builds, tests and local git" profile, even in
    // the sandbox.
    let mut other = build.clone();
    other.summary = format!("shell_run: bash with 2 arguments (in {WORK})");
    let d = eng.decide(&other, NOW + 3);
    assert!(asks(&d, ApprovalRoute::ControlDecision), "{d:?}");
}

#[test]
fn hermes_command_rule_follows_the_profile() {
    let b = format!(
        "{}: git with 2 arguments (in /w)",
        crate::lanes::l2::hic::auto_decider::BUILD_TEST_GIT_LABEL
    );
    let any = "shell_run: python3 with 1 arguments (in /w)";
    assert!(hermes_command_allowed(Some(Commands::AnyInFolder), any).is_ok());
    assert!(hermes_command_allowed(Some(Commands::BuildTestGit), &b).is_ok());
    assert!(hermes_command_allowed(Some(Commands::BuildTestGit), any).is_err());
    assert!(hermes_command_allowed(Some(Commands::None), &b).is_err());
    assert!(
        hermes_command_allowed(None, &b).is_err(),
        "no readable profile"
    );
}

#[test]
fn a_daemon_run_never_gets_full_autonomy() {
    let store = profiles("hermes-daemon");
    sign(&store, hermes());
    let fa = Arc::new(FullAutonomy::default());
    let src = hermes_source(&store, &fa, "hermes-daemon-levels");
    let _ = turn_on(&fa, &store, &["hermes"], false);
    assert!(src
        .policy("hermes-attended-1", NOW + 2)
        .envelope
        .is_some_and(|e| e.id.starts_with(FULL_ENVELOPE_PREFIX)));
    mark_unattended("hermes-daemon-run-1");
    assert!(is_unattended("hermes-daemon-run-1"));
    assert!(!is_unattended("hermes-attended-1"));
    assert!(src
        .policy("hermes-daemon-run-1", NOW + 2)
        .envelope
        .is_none_or(|e| !e.id.starts_with(FULL_ENVELOPE_PREFIX)));
}
