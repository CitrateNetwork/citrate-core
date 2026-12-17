//! L1-WP06 tests: ACP permission requests through L2's HIC engine (planset v060
//! lanes/L1_AGENT_RUNTIME.md WP06). The engine, its matrix and the card list are the real ones;
//! only the level source, the recorder and the event sink are test doubles.

use super::*;
use crate::lanes::l2::hic::engine::{AllowBasis, DecisionRecorder, PolicySource, SessionPolicy};
use crate::lanes::l2::hic::envelope::SpendCaps;
use crate::lanes::l2::hic::level::{HicLevel, LevelRead};
use citrate_acp_host::permission::outcome;
use serde_json::json;

const T0: u64 = 1_700_000_000_000;

struct Level(HicLevel, Option<PathBuf>);

impl PolicySource for Level {
    fn policy(&self, _session_id: &str, _now_ms: u64) -> SessionPolicy {
        SessionPolicy {
            level: LevelRead::Set(self.0),
            envelope: None,
            worktree: self.1.clone(),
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
        Err("no envelope store".into())
    }
}

#[derive(Clone, Default)]
struct Records(Arc<Mutex<Vec<(String, HicLevel)>>>);

impl DecisionRecorder for Records {
    fn record_allow(
        &self,
        req: &ActionRequest,
        level: HicLevel,
        _basis: &AllowBasis,
        _now_ms: u64,
    ) -> Result<String, String> {
        let mut v = self.0.lock().expect("records");
        v.push((req.summary.clone(), level));
        Ok(format!("rec-{}", v.len()))
    }
}

struct Unwritable;

impl DecisionRecorder for Unwritable {
    fn record_allow(
        &self,
        _: &ActionRequest,
        _: HicLevel,
        _: &AllowBasis,
        _: u64,
    ) -> Result<String, String> {
        Err("outbox not writable".into())
    }
}

#[derive(Clone, Default)]
struct Opened(Arc<Mutex<Vec<HicApprovalRequested>>>);

impl CardEvents for Opened {
    fn opened(&self, ev: &HicApprovalRequested) {
        self.0.lock().expect("opened").push(ev.clone());
    }
}

struct Known {
    in_sandbox: bool,
}

impl SessionFactsSource for Known {
    fn facts(&self, runtime_id: &str, acp_session_id: &str) -> Option<SessionFacts> {
        (acp_session_id == "s1").then(|| SessionFacts {
            agent_id: runtime_id.to_string(),
            harness: harness_of(runtime_id),
            in_sandbox: self.in_sandbox,
            tainted: true,
        })
    }
}

fn clock() -> u64 {
    T0
}

fn worktree(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("l1-wp06-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    std::fs::canonicalize(&d).expect("canonical")
}

struct Fixture {
    policy: HicPermissionPolicy,
    records: Records,
    opened: Opened,
    cards: Arc<Cards>,
}

fn fixture(level: HicLevel, wt: Option<PathBuf>, in_sandbox: bool) -> Fixture {
    let records = Records::default();
    let opened = Opened::default();
    let cards = Arc::new(Cards::default());
    let policy = HicPermissionPolicy {
        engine: HicEngine::new(
            Box::new(Level(level, wt.clone())),
            Box::new(records.clone()),
        ),
        sessions: Box::new(Known { in_sandbox }),
        cards: cards.clone(),
        events: Box::new(opened.clone()),
        clock,
    };
    Fixture {
        policy,
        records,
        opened,
        cards,
    }
}

fn ask(kind: &str, title: &str, locations: &[&Path]) -> PermissionAsk {
    let mut a = PermissionAsk::from_request(&json!({
        "sessionId": "s1",
        "toolCall": {"toolCallId": "t1", "kind": kind, "title": title,
                     "locations": locations.iter().map(|p| json!({"path": p})).collect::<Vec<_>>()},
        "options": [
            {"optionId": "aa", "name": "Always", "kind": "allow_always"},
            {"optionId": "ao", "name": "Allow", "kind": "allow_once"},
            {"optionId": "rj", "name": "Reject", "kind": "reject_once"}
        ]
    }));
    a.runtime_id = "codex".into();
    a
}

fn is_now_allow(a: &Answer) -> bool {
    matches!(a, Answer::Now(Verdict::Allow(_)))
}

fn is_now_deny(a: &Answer) -> bool {
    matches!(a, Answer::Now(Verdict::Deny(_)))
}

use std::path::Path;

#[test]
fn hic1_always_cards() {
    let wt = worktree("hic1");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    let file = wt.join("src.rs");
    // The answers stay alive: a card whose agent stopped waiting is swept from the list.
    let mut waiting = Vec::new();
    // 0.6.3 (AI-6 review): one session holds at most MAX_CARDS_PER_SESSION (4) cards, so the
    // fifth kind asks from a second session (another agent's).
    for (i, kind) in ["edit", "delete", "execute", "fetch", "other"]
        .iter()
        .enumerate()
    {
        let mut a = ask(kind, "work", &[&file]);
        if i >= MAX_CARDS_PER_SESSION {
            a.runtime_id = "goose".into();
        }
        let a = f.policy.answer(&a);
        assert!(
            matches!(a, Answer::Parked { .. }),
            "{kind}: HIC-1 opens a card the run is parked on"
        );
        waiting.push(a);
    }
    assert_eq!(f.opened.0.lock().expect("opened").len(), 5);
    assert!(f.records.0.lock().expect("records").is_empty());
    let listed = f.cards.list(T0);
    assert_eq!(listed.len(), 5);
    // 0.6.3 (AI-6, owner D6): an ACP permission card has no deadline.
    assert!(listed.iter().all(|c| c.route == "control"
        && (c.session_id == "codex:s1" || c.session_id == "goose:s1")
        && c.expires_at_ms.is_none()
        && c.opened_at_ms == T0));
    assert_eq!(
        listed.iter().filter(|c| c.session_id == "codex:s1").count(),
        MAX_CARDS_PER_SESSION
    );
}

#[test]
fn hic1_maps_allow_always_to_once() {
    let wt = worktree("once");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    let a = ask("edit", "write a file", &[&wt.join("a.txt")]);
    let Answer::Parked {
        card_id,
        mut decided,
    } = f.policy.answer(&a)
    else {
        panic!("a parked card")
    };
    f.cards.decide(&card_id, true, T0 + 1).expect("decide");
    let v = decided.try_recv().expect("the member's answer");
    assert!(matches!(v, Verdict::Allow(_)));
    assert_eq!(
        outcome(&v, &a.options),
        json!({"outcome": "selected", "optionId": "ao"})
    );
}

#[test]
fn hic3_worktree_edit_auto_allows_and_audits() {
    let wt = worktree("hic3");
    let f = fixture(HicLevel::Sandboxed, Some(wt.clone()), true);
    let a = f
        .policy
        .answer(&ask("edit", "edit src.rs", &[&wt.join("src.rs")]));
    assert!(is_now_allow(&a), "inside the worktree at HIC-3");
    let recs = f.records.0.lock().expect("records").clone();
    assert_eq!(recs.len(), 1, "the allow was recorded first");
    assert_eq!(recs[0].1, HicLevel::Sandboxed);
    assert!(f.opened.0.lock().expect("opened").is_empty());
}

#[test]
fn hic3_outside_the_worktree_or_unsandboxed_asks() {
    let wt = worktree("hic3-out");
    let other = worktree("hic3-other");
    let f = fixture(HicLevel::Sandboxed, Some(wt.clone()), true);
    assert!(matches!(
        f.policy.answer(&ask("edit", "edit", &[&other.join("x")])),
        Answer::Parked { .. }
    ));
    // One location inside and one outside: the whole call asks.
    assert!(matches!(
        f.policy
            .answer(&ask("move", "move", &[&wt.join("a"), &other.join("b")])),
        Answer::Parked { .. }
    ));
    // No sandbox launch record: the session is not at HIC-3.
    let g = fixture(HicLevel::Sandboxed, Some(wt.clone()), false);
    assert!(matches!(
        g.policy.answer(&ask("edit", "edit", &[&wt.join("a")])),
        Answer::Parked { .. }
    ));
}

#[cfg(unix)]
#[test]
fn symlink_out_of_the_worktree_is_judged_where_it_points() {
    let wt = worktree("link");
    let outside = worktree("link-target");
    std::os::unix::fs::symlink(&outside, wt.join("escape")).expect("symlink");
    let f = fixture(HicLevel::Sandboxed, Some(wt.clone()), true);
    let a = f.policy.answer(&ask(
        "edit",
        "edit",
        &[&wt.join("escape").join("id_ed25519")],
    ));
    assert!(
        !is_now_allow(&a),
        "a symlinked path is resolved before the check"
    );
}

#[test]
fn a_relative_location_is_refused() {
    let wt = worktree("rel");
    let f = fixture(HicLevel::Sandboxed, Some(wt), true);
    let a = f
        .policy
        .answer(&ask("edit", "edit", &[Path::new("src/../../x")]));
    assert!(is_now_deny(&a));
}

#[test]
fn signing_subject_never_policy_answered() {
    let wt = worktree("sign");
    let titles = [
        "node__tx_propose",
        "mcp__citrate__deploy_propose",
        "Call faucet_request for gas",
        "eth_sendTransaction",
        "personal_sign the login",
    ];
    for level in HicLevel::ALL {
        for in_sandbox in [true, false] {
            let f = fixture(level, Some(wt.clone()), in_sandbox);
            for title in titles {
                for kind in ["read", "think", "edit", "execute", "other"] {
                    let a = f.policy.answer(&ask(kind, title, &[&wt.join("f")]));
                    assert!(
                        !is_now_allow(&a),
                        "{level:?} {kind} {title}: never policy-allowed"
                    );
                    if let Answer::Parked { card_id, .. } = &a {
                        let card = f
                            .cards
                            .list(T0)
                            .into_iter()
                            .find(|c| &c.card_id == card_id)
                            .expect("listed");
                        assert_eq!(card.route, "ceremony", "{level:?} {title}");
                    }
                }
            }
            assert!(f.records.0.lock().expect("records").is_empty());
        }
    }
}

#[test]
fn quarantine_denies_all() {
    let wt = worktree("x");
    let f = fixture(HicLevel::Quarantined, Some(wt.clone()), true);
    for kind in [
        "read", "search", "think", "edit", "delete", "move", "execute", "fetch", "other",
    ] {
        assert!(
            is_now_deny(&f.policy.answer(&ask(kind, "anything", &[&wt.join("a")]))),
            "{kind}"
        );
    }
    assert!(f.cards.list(T0).is_empty());
}

/// A card with a deadline (a gateway connector card, [`decide_tool`]'s [`CARD_TTL_MS`]) ends at
/// it. 0.6.3 (AI-6): an ACP permission card has none ([`parked_card_outlives_any_deadline`]).
#[test]
fn expired_request_answers_cancelled() {
    let cards = Cards::default();
    let view = CardView {
        card_id: "gw-1".into(),
        session_id: "codex:s1".into(),
        route: "control",
        summary: "a connector write".into(),
        expires_at_ms: Some(T0 + CARD_TTL_MS),
        opened_at_ms: T0,
        detail: None,
    };
    let _keep = cards.open_card(view, T0).expect("open");
    assert_eq!(cards.list(T0 + CARD_TTL_MS - 1).len(), 1);
    let e = cards
        .decide("gw-1", true, T0 + CARD_TTL_MS)
        .expect_err("expired");
    assert!(e.contains("expired"), "{e}");
    assert!(cards.list(T0 + CARD_TTL_MS).is_empty());
}

// 0.6.3 (AI-6, owner D6) BDD "A held call waits instead of failing": the member is away well past
// the old 15 minute card limit; the card is still listed and their answer still reaches the agent.
#[test]
fn parked_card_outlives_any_deadline() {
    let wt = worktree("parked");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    let Answer::Parked {
        card_id,
        mut decided,
    } = f.policy.answer(&ask("edit", "e", &[&wt.join("a")]))
    else {
        panic!("a parked card")
    };
    let later = T0 + 100 * CARD_TTL_MS;
    let listed = f.cards.list(later);
    assert_eq!(listed.len(), 1, "still waiting for the member");
    assert_eq!(listed[0].card_id, card_id);
    f.cards
        .decide(&card_id, true, later)
        .expect("a late answer");
    assert!(matches!(decided.try_recv(), Ok(Verdict::Allow(_))));
}

// 0.6.3 (AI-6): the session's agent exits or is stopped: its parked cards close and the waiting
// request is answered cancelled; another session's card stays.
#[test]
fn closing_a_session_cancels_only_its_cards() {
    let wt = worktree("close");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    let Answer::Parked {
        card_id,
        mut decided,
    } = f.policy.answer(&ask("edit", "e", &[&wt.join("a")]))
    else {
        panic!("a parked card")
    };
    let other = CardView {
        card_id: "other-1".into(),
        session_id: "goose:s9".into(),
        route: "control",
        summary: "another session".into(),
        expires_at_ms: None,
        opened_at_ms: T0,
        detail: None,
    };
    let _other = f.cards.open_card(other, T0).expect("open");
    assert_eq!(f.cards.close_session("codex:s1"), 1);
    assert!(matches!(decided.try_recv(), Ok(Verdict::Cancelled(_))));
    assert!(f.cards.decide(&card_id, true, T0 + 1).is_err());
    let left = f.cards.list(T0 + 1);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].card_id, "other-1");
    assert_eq!(
        f.cards.close_session("codex:s1"),
        0,
        "nothing left to close"
    );
}

#[test]
fn a_card_whose_agent_stopped_waiting_cannot_be_allowed() {
    let wt = worktree("gone");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    let Answer::Parked {
        card_id, decided, ..
    } = f.policy.answer(&ask("edit", "e", &[&wt.join("a")]))
    else {
        panic!("a card")
    };
    drop(decided);
    assert!(f.cards.decide(&card_id, true, T0 + 1).is_err());
}

#[test]
fn card_decided_once() {
    let wt = worktree("once2");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    let Answer::Parked {
        card_id,
        decided: _keep,
        ..
    } = f.policy.answer(&ask("execute", "run", &[&wt]))
    else {
        panic!("a card")
    };
    f.cards.decide(&card_id, false, T0 + 1).expect("first");
    assert!(
        f.cards.decide(&card_id, true, T0 + 2).is_err(),
        "never twice"
    );
}

#[test]
fn an_unknown_session_is_denied() {
    let wt = worktree("unknown");
    let f = fixture(HicLevel::Sandboxed, Some(wt.clone()), true);
    let mut a = ask("read", "r", &[&wt.join("a")]);
    a.session_id = "not-ours".into();
    assert!(is_now_deny(&f.policy.answer(&a)));
}

#[test]
fn an_unwritable_record_denies_the_allow() {
    let wt = worktree("unwritable");
    let p = HicPermissionPolicy {
        engine: HicEngine::new(
            Box::new(Level(HicLevel::Sandboxed, Some(wt.clone()))),
            Box::new(Unwritable),
        ),
        sessions: Box::new(Known { in_sandbox: true }),
        cards: Arc::new(Cards::default()),
        events: Box::new(Opened::default()),
        clock,
    };
    assert!(is_now_deny(&p.answer(&ask("edit", "e", &[&wt.join("a")]))));
}

#[test]
fn open_cards_are_bounded() {
    let wt = worktree("bound");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    // 0.6.3 (AI-6): one session holds at most MAX_CARDS_PER_SESSION, so the list is filled from
    // several sessions; this session's own ask then finds it full.
    let mut keep = Vec::new();
    for i in 0..MAX_OPEN_CARDS {
        let view = CardView {
            card_id: format!("fill-{i}"),
            session_id: format!("goose:fill{}", i / MAX_CARDS_PER_SESSION),
            route: "control",
            summary: "a waiting card".into(),
            expires_at_ms: None,
            opened_at_ms: T0,
            detail: None,
        };
        keep.push(f.cards.open_card(view, T0).expect("open"));
    }
    let over = f.policy.answer(&ask("edit", "one more", &[&wt.join("g")]));
    assert!(is_now_deny(&over), "a full card list denies");
}

#[test]
fn the_app_policy_denies_until_installed() {
    // INSTALLED is set only by the app's start-up hook, which tests never run.
    let a = ask("read", "r", &[]);
    assert!(is_now_deny(&AppPolicy.answer(&a)));
}

#[test]
fn class_of_maps_every_acp_kind() {
    let c = |k: &str| class_of(&ask(k, "plain", &[]));
    assert_eq!(c("read"), ActionClass::FsRead);
    assert_eq!(c("search"), ActionClass::FsRead);
    assert_eq!(c("think"), ActionClass::FsRead);
    assert_eq!(c("edit"), ActionClass::FsWrite);
    assert_eq!(c("move"), ActionClass::FsWrite);
    assert_eq!(c("delete"), ActionClass::FsDelete);
    assert_eq!(c("execute"), ActionClass::ShellExec);
    assert_eq!(c("fetch"), ActionClass::NetEgress);
    assert_eq!(c("other"), ActionClass::McpWrite);
    assert_eq!(c("made-up"), ActionClass::McpWrite);
    assert!(!names_signing_call("design the signup page"));
    assert!(!names_signing_call("node__balance"));
}

// --- L1-WP26b: a card Core opens on its own rule writes no allow record. ---

/// A policy source that counts envelope uses.
struct Counting(Level, Arc<std::sync::atomic::AtomicUsize>);

impl PolicySource for Counting {
    fn policy(&self, session_id: &str, now_ms: u64) -> SessionPolicy {
        self.0.policy(session_id, now_ms)
    }
    fn consume_envelope(
        &self,
        req: &ActionRequest,
        id: &str,
        caps: &SpendCaps,
        now_ms: u64,
    ) -> Result<u32, String> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.0.consume_envelope(req, id, caps, now_ms)
    }
}

fn connector_request(class: ActionClass) -> ActionRequest {
    ActionRequest {
        session_id: "goose:wp26b".into(),
        agent_id: "goose".into(),
        harness: harness_of("goose"),
        class,
        scope: ActionScope {
            path: None,
            host: Some("api.github.com".into()),
            chain_id: None,
            tool: Some("github__search_issues".into()),
        },
        cost: ActionCost::default(),
        tainted: true,
        in_sandbox: false,
        summary: "goose: Search issues (github)".into(),
    }
}

#[test]
fn a_forced_card_is_planned_from_the_matrix_alone_with_no_allow_record_and_no_envelope_use() {
    let uses = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let source = Counting(Level(HicLevel::ApproveEach, None), uses.clone());
    // The matrix allows a zero-cost read. A forced card still asks, under the id an ask of the
    // engine's own would carry, and says why.
    let read = connector_request(ActionClass::McpRead);
    match forced_plan(&source, &read, T0) {
        Forced::Card {
            approval_id,
            route,
            reason,
        } => {
            assert_eq!(
                approval_id,
                crate::lanes::l2::hic::engine::approval_id(&read, T0)
            );
            assert_eq!(route, ApprovalRoute::ControlDecision);
            assert_eq!(reason, FORCED_REASON);
        }
        Forced::Deny(why) => panic!("a read the matrix allows is not denied: {why}"),
    }
    // Where the matrix itself asks, its own route and reason are kept.
    let write = connector_request(ActionClass::McpWrite);
    let engine_says =
        crate::lanes::l2::hic::engine::evaluate(&source.policy("goose:wp26b", T0), &write, T0);
    match (forced_plan(&source, &write, T0), engine_says) {
        (
            Forced::Card { route, reason, .. },
            crate::lanes::l2::hic::engine::Verdict::Ask {
                route: want_route,
                reason: want_reason,
            },
        ) => assert_eq!((route, reason), (want_route, want_reason)),
        (Forced::Card { reason, .. }, crate::lanes::l2::hic::engine::Verdict::Allow { .. }) => {
            assert_eq!(reason, FORCED_REASON)
        }
        (got, want) => panic!(
            "the plan follows the matrix: {want:?}, {}",
            matches!(got, Forced::Deny(_))
        ),
    }
    // A quarantined session is refused before any card.
    let quarantined = Counting(Level(HicLevel::Quarantined, None), uses.clone());
    assert!(matches!(
        forced_plan(&quarantined, &read, T0),
        Forced::Deny(_)
    ));
    // Planning a card used no envelope. It has no recorder to write an allow record with: the
    // member's answer is what the gateway's audit log records.
    assert_eq!(uses.load(std::sync::atomic::Ordering::SeqCst), 0);
}

// --- 0.6.3 (HERMES-CODEX): a read-only task is default deny. ---

fn read_only_fixture(name: &str) -> (Fixture, PathBuf) {
    let wt = worktree(name);
    // The widest level, in a sandbox, inside the worktree: the engine would allow or ask; the
    // read-only gate must answer first.
    let f = fixture(HicLevel::Sandboxed, Some(wt.clone()), true);
    super::super::acp_chat::remember_read_only("ro-codex:s1");
    (f, wt)
}

/// An ask of the read-only test session (its own key, so no other test's session is read-only).
fn ro_ask(kind: &str, title: &str, locations: &[&Path]) -> PermissionAsk {
    let mut a = ask(kind, title, locations);
    a.runtime_id = "ro-codex".into();
    a
}

fn refused_read_only(a: &Answer) -> bool {
    matches!(a, Answer::Now(Verdict::Deny(m)) if m.contains("read-only"))
}

#[test]
fn a_read_only_task_refuses_every_ask_that_is_not_a_read_before_any_card() {
    let (f, wt) = read_only_fixture("ro-deny");
    let file = wt.join("a.rs");
    for kind in [
        "edit",
        "Edit",
        "EXECUTE",
        "delete",
        "move",
        "fetch",
        "Fetch",
        "other",
        "switch_mode",
        "made-up",
        "",
    ] {
        let a = f.policy.answer(&ro_ask(kind, "work", &[&file]));
        assert!(
            refused_read_only(&a),
            "{kind:?}: refused by the read-only gate"
        );
    }
    // No kind at all.
    let mut none = ro_ask("read", "work", &[&file]);
    none.tool_kind = None;
    assert!(refused_read_only(&f.policy.answer(&none)), "no kind");
    // A read whose title names a signing call is not a read.
    let a = f
        .policy
        .answer(&ro_ask("read", "eth_sendTransaction to 0xabc", &[&file]));
    assert!(refused_read_only(&a), "a signing title");
    assert!(
        f.opened.0.lock().expect("opened").is_empty(),
        "no card opened"
    );
    assert!(f.cards.list(T0).is_empty(), "no card listed");
    assert!(
        f.records.0.lock().expect("records").is_empty(),
        "no allow recorded"
    );
}

#[test]
fn a_read_only_task_passes_plain_reads_in_any_case_to_the_engine() {
    let (f, wt) = read_only_fixture("ro-read");
    let file = wt.join("a.rs");
    for kind in ["read", "Read", "SEARCH", "think", " search "] {
        let a = f.policy.answer(&ro_ask(kind, "look", &[&file]));
        assert!(!refused_read_only(&a), "{kind:?} goes to the HIC engine");
    }
}

#[test]
fn read_only_refusal_follows_class_of_with_the_kind_in_lower_case() {
    for kind in ["read", "READ", "Search", "think"] {
        assert_eq!(read_only_refusal(&ask(kind, "plain", &[])), None, "{kind}");
    }
    for kind in [
        "edit",
        "Move",
        "delete",
        "execute",
        "fetch",
        "other",
        "switch_mode",
        "x",
    ] {
        assert!(
            read_only_refusal(&ask(kind, "plain", &[])).is_some(),
            "{kind}"
        );
    }
}

#[test]
fn a_session_that_is_not_read_only_still_asks_as_before() {
    let wt = worktree("rw");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    let mut a = ask("fetch", "work", &[&wt.join("a")]);
    a.session_id = "s1".into();
    a.runtime_id = "goose".into();
    // goose:s1 was never marked read-only: HIC-1 opens a card.
    assert!(matches!(f.policy.answer(&a), Answer::Parked { .. }));
}

// 0.6.3 (AI-6) review: one session holds at most MAX_CARDS_PER_SESSION waiting cards; its next ask
// is refused (fail closed) while another session still opens a card.
#[test]
fn one_session_cannot_hold_every_card_slot() {
    let wt = worktree("per-session");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    let mut keep = Vec::new();
    for i in 0..MAX_CARDS_PER_SESSION {
        match f
            .policy
            .answer(&ask("edit", &format!("e{i}"), &[&wt.join(format!("p{i}"))]))
        {
            Answer::Parked { decided, .. } => keep.push(decided),
            _ => panic!("card {i} should open"),
        }
    }
    let over = f.policy.answer(&ask("edit", "one more", &[&wt.join("q")]));
    assert!(is_now_deny(&over), "the session's cap denies");
    assert_eq!(f.cards.list(T0).len(), MAX_CARDS_PER_SESSION);
    let other = CardView {
        card_id: "other-session".into(),
        session_id: "goose:s2".into(),
        route: "control",
        summary: "another session".into(),
        expires_at_ms: None,
        opened_at_ms: T0,
        detail: None,
    };
    let _other = f
        .cards
        .open_card(other, T0)
        .expect("another session still opens a card");
    // An answer frees the slot.
    let first = f
        .cards
        .list(T0)
        .into_iter()
        .find(|c| c.session_id == "codex:s1")
        .expect("a codex card")
        .card_id;
    f.cards.decide(&first, false, T0 + 1).expect("decide");
    assert!(matches!(
        f.policy.answer(&ask("edit", "after", &[&wt.join("r")])),
        Answer::Parked { .. }
    ));
}

// 0.6.3 (AI-6) review: Stop (`agent_session_cancel`) closes the session's parked cards, so the
// agent is answered cancelled and a later Approve finds no card; another session's card stays.
// The card closes also when `session/cancel` could not be sent, and with no live session.
#[test]
fn stop_closes_the_sessions_parked_cards_as_cancelled() {
    use super::super::acp_chat::stop_session_turn;
    let wt = worktree("stop");
    let f = fixture(HicLevel::ApproveEach, Some(wt.clone()), true);
    let other = CardView {
        card_id: "other-stop".into(),
        session_id: "goose:s3".into(),
        route: "control",
        summary: "another session".into(),
        expires_at_ms: None,
        opened_at_ms: T0,
        detail: None,
    };
    let _other = f.cards.open_card(other, T0).expect("open");
    for (n, cancel) in [
        (1, Some(Ok(()))),
        (2, Some(Err("the agent session has ended".to_string()))),
        (3, None),
    ] {
        let Answer::Parked {
            card_id,
            mut decided,
        } = f
            .policy
            .answer(&ask("edit", &format!("stop{n}"), &[&wt.join("a")]))
        else {
            panic!("a parked card")
        };
        let sent = std::cell::Cell::new(false);
        let c = cancel
            .clone()
            .map(|r| -> Box<dyn FnOnce() -> Result<(), String> + '_> {
                Box::new(|| {
                    sent.set(true);
                    r
                })
            });
        let out = stop_session_turn("codex:s1", &f.cards, c);
        assert_eq!(out, cancel.clone().unwrap_or(Ok(())), "case {n}");
        assert_eq!(sent.get(), cancel.is_some(), "case {n}");
        assert!(
            matches!(decided.try_recv(), Ok(Verdict::Cancelled(_))),
            "case {n}: the waiting request is answered cancelled"
        );
        assert!(
            f.cards.decide(&card_id, true, T0 + 1).is_err(),
            "case {n}: Approve after Stop finds no card"
        );
        let left = f.cards.list(T0 + 1);
        assert_eq!(left.len(), 1, "case {n}");
        assert_eq!(left[0].card_id, "other-stop");
    }
}
