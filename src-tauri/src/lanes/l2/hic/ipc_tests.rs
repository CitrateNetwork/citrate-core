//! L2-WP04 command bodies and events (L2 sections 3.2 and 3.4) and the lane Gherkin.

use std::sync::Mutex;

use super::engine::ApprovalRoute;
use super::ipc::{
    approval_requested, default_set_confirm, default_view, level_view, lower_confirm,
    raise_control, stop_all, valid_approval_id, HicApprovalRequested, HicEvents, LevelChangedEvent,
    QuarantinedEvent, SessionStopper, APPROVAL_LINK_PREFIX, EVENT_APPROVAL_REQUESTED,
    EVENT_LEVEL_CHANGED, EVENT_QUARANTINED,
};
use super::level::HicLevel;
use super::record::{KIND_LEVEL_CHANGED, KIND_QUARANTINE};
use super::store::{LevelSource, LevelStore};
use super::store_tests::{never_write, tmp, Rec};

const NOW: u64 = 1_700_000_000_000;

#[derive(Default)]
struct Events {
    changed: Mutex<Vec<LevelChangedEvent>>,
    quarantined: Mutex<Vec<QuarantinedEvent>>,
    approvals: Mutex<Vec<HicApprovalRequested>>,
}

impl HicEvents for Events {
    fn level_changed(&self, ev: &LevelChangedEvent) {
        self.changed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ev.clone());
    }
    fn quarantined(&self, ev: &QuarantinedEvent) {
        self.quarantined
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ev.clone());
    }
    fn approval_requested(&self, ev: &HicApprovalRequested) {
        self.approvals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ev.clone());
    }
}

struct Stopper {
    calls: Mutex<u32>,
    fail: bool,
    /// The running sessions it reports stopping (`None`: it cannot list them).
    live: Option<Vec<String>>,
}

impl SessionStopper for Stopper {
    fn stop_all_sessions(&self) -> Result<Option<Vec<String>>, String> {
        *self.calls.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        if self.fail {
            Err("Hermes did not stop".into())
        } else {
            Ok(self.live.clone())
        }
    }
}

fn to_hic3(s: &LevelStore, rec: &Rec, ev: &Events, session: &str) {
    let c = s.lower_prepare(session, "3", NOW).expect("prepare");
    lower_confirm(s, rec, ev, &c.id, NOW + 1).expect("confirm");
}

#[test]
fn raise_applies_immediately_and_emits_event() {
    let s = LevelStore::new(tmp("raise"));
    let rec = Rec::default();
    let ev = Events::default();
    to_hic3(&s, &rec, &ev, "s1");
    ev.changed.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let v = raise_control(&s, &rec, &ev, "s1", "1", NOW + 2).expect("raise");
    assert_eq!(v.level, HicLevel::ApproveEach);
    assert_eq!(v.source, LevelSource::Session);
    assert_eq!(v.session_id.as_deref(), Some("s1"));
    // The next read (the engine's next decision) sees HIC-1 at once.
    assert_eq!(level_view(&s, Some("s1")).level, HicLevel::ApproveEach);
    let changed = ev.changed.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(
        changed,
        vec![LevelChangedEvent {
            session_id: Some("s1".into()),
            from: HicLevel::Sandboxed,
            to: HicLevel::ApproveEach,
            by: "member",
        }]
    );
    let json = serde_json::to_value(&changed[0]).expect("json");
    assert_eq!(
        json,
        serde_json::json!({"sessionId":"s1","from":"3","to":"1","by":"member"})
    );
    assert_eq!(rec.kinds(), vec![KIND_LEVEL_CHANGED.to_string(); 2]);
    // An unchanged raise announces nothing.
    raise_control(&s, &rec, &ev, "s1", "1", NOW + 3).expect("same");
    assert_eq!(
        ev.changed.lock().unwrap_or_else(|e| e.into_inner()).len(),
        1
    );
}

#[test]
fn lowering_control_needs_a_confirmation_scenario() {
    // Gherkin: lowering control needs a confirmation.
    let s = LevelStore::new(tmp("gherkin-lower"));
    let rec = Rec::default();
    let ev = Events::default();
    assert_eq!(level_view(&s, Some("s1")).level, HicLevel::ApproveEach);
    let c = s.lower_prepare("s1", "3", NOW).expect("prepare");
    assert!(!c.consequences.is_empty());
    assert_eq!(c.expires_at_ms - NOW, 120_000);
    assert_eq!(level_view(&s, Some("s1")).level, HicLevel::ApproveEach);
    assert!(ev
        .changed
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty());
    let v = lower_confirm(&s, &rec, &ev, &c.id, NOW + 1).expect("confirm");
    assert_eq!(v.level, HicLevel::Sandboxed);
    assert_eq!(rec.kinds(), vec![KIND_LEVEL_CHANGED.to_string()]);
    let json = serde_json::to_value(&c).expect("json");
    for k in ["id", "from", "to", "expiresAtMs", "consequences"] {
        assert!(json.get(k).is_some(), "HicLevelConfirmation.{k}");
    }
}

#[test]
fn the_level_view_has_the_frozen_shape() {
    let s = LevelStore::new(tmp("view"));
    let json = serde_json::to_value(level_view(&s, None)).expect("json");
    let obj = json.as_object().expect("object");
    let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "changedAtMs",
            "envelopeId",
            "level",
            "loadError",
            "sandbox",
            "sessionId",
            "source"
        ]
    );
    assert_eq!(json["level"], "1");
    assert_eq!(json["source"], "fallback");
    assert_eq!(json["sessionId"], serde_json::Value::Null);
    assert!(["seatbelt", "bubblewrap", "appcontainer", "none"]
        .contains(&json["sandbox"]["backend"].as_str().expect("backend")));
    assert_eq!(json["sandbox"]["network"], "denied");
    let d = serde_json::to_value(default_view(&s)).expect("json");
    assert_eq!(d["answered"], false);
    assert_eq!(d["level"], "1");
    assert_eq!(d["preselect"], "3");
}

#[test]
fn the_setup_answer_is_confirmed_and_announced() {
    let s = LevelStore::new(tmp("setup"));
    let rec = Rec::default();
    let ev = Events::default();
    let c = s.default_set_prepare("3", NOW).expect("prepare");
    assert!(!default_view(&s).answered, "not before the confirmation");
    let d = default_set_confirm(&s, &rec, &ev, &c.id, NOW + 1).expect("confirm");
    assert!(d.answered);
    assert_eq!(d.level, HicLevel::Sandboxed);
    assert_eq!(level_view(&s, Some("new")).source, LevelSource::Setup);
    let changed = ev.changed.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].session_id, None);
}

#[test]
fn approval_event_has_deep_link_and_no_action() {
    for (route, wire) in [
        (ApprovalRoute::ControlDecision, "control"),
        (ApprovalRoute::SignatureCeremony, "ceremony"),
    ] {
        let ev = approval_requested("hic-0123abcd", "s1", route, "write src/lib.rs").expect("ok");
        assert_eq!(ev.deep_link, format!("{APPROVAL_LINK_PREFIX}hic-0123abcd"));
        assert_eq!(ev.deep_link, "citrate://approvals/hic-0123abcd");
        let json = serde_json::to_value(&ev).expect("json");
        let obj = json.as_object().expect("object");
        let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["approvalId", "deepLink", "route", "sessionId", "summary"]
        );
        assert_eq!(json["route"], wire);
        let text = json.to_string().to_ascii_lowercase();
        for word in ["approve", "reject", "action", "allow", "decide"] {
            assert!(!text.contains(word), "the event carries no {word}");
        }
    }
    // The sink takes the event as built; nothing is added on the way to the webview.
    let sink = Events::default();
    let ev =
        approval_requested("hic-2", "s1", ApprovalRoute::SignatureCeremony, "publish").expect("ok");
    sink.approval_requested(&ev);
    assert_eq!(
        *sink.approvals.lock().unwrap_or_else(|e| e.into_inner()),
        vec![ev]
    );
    assert_eq!(EVENT_APPROVAL_REQUESTED, "hic://approval-requested");
    assert_eq!(EVENT_LEVEL_CHANGED, "hic://level-changed");
    assert_eq!(EVENT_QUARANTINED, "hic://quarantined");
    let long = approval_requested(
        "hic-1",
        "s1",
        ApprovalRoute::ControlDecision,
        &"a".repeat(900),
    )
    .expect("ok");
    assert!(long.summary.len() <= 300);
}

/// core #1007: a running session at the inherited setup default has no entry of its own; stop
/// all still marks it X (so resuming it by id keeps it quarantined), and the view reports how
/// many running sessions were stopped apart from how many were marked.
#[test]
fn stop_all_marks_running_sessions_without_a_level_of_their_own() {
    let s = LevelStore::new(tmp("stop-live"));
    let rec = Rec::default();
    let ev = Events::default();
    let c = s.default_set_prepare("3", NOW).expect("prepare");
    default_set_confirm(&s, &rec, &ev, &c.id, NOW + 1).expect("answer");
    raise_control(&s, &rec, &ev, "s1", "1", NOW + 2).expect("s1");
    let stopper = Stopper {
        calls: Mutex::new(0),
        fail: false,
        live: Some(vec!["s1".into(), "live-a".into(), "bad id!".into()]),
    };
    let v = stop_all(&s, &rec, &ev, &stopper, NOW + 3);
    assert_eq!(v.error, None);
    assert_eq!(v.stopped_sessions, 2, "s1 and live-a are now X");
    assert_eq!(
        v.live_stopped,
        Some(3),
        "the stopper stopped three running sessions"
    );
    for id in ["s1", "live-a"] {
        assert_eq!(
            level_view(&s, Some(id)).level,
            HicLevel::Quarantined,
            "{id}"
        );
    }
    // A new session (and a malformed id, never stored) runs at HIC-1 with the answer withdrawn.
    assert_eq!(level_view(&s, Some("other")).level, HicLevel::ApproveEach);
    let q = ev
        .quarantined
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .len();
    assert_eq!(q, 2);
    // A stopper that cannot list its sessions says so instead of a guessed count.
    let none = Stopper {
        calls: Mutex::new(0),
        fail: false,
        live: None,
    };
    assert_eq!(stop_all(&s, &rec, &ev, &none, NOW + 4).live_stopped, None);
}

#[test]
fn stop_all_quarantines_every_session_and_records_it() {
    let s = LevelStore::new(tmp("stop"));
    let rec = Rec::default();
    let ev = Events::default();
    let c = s.default_set_prepare("3", NOW).expect("prepare");
    default_set_confirm(&s, &rec, &ev, &c.id, NOW + 1).expect("answer");
    raise_control(&s, &rec, &ev, "s1", "1", NOW + 2).expect("s1");
    raise_control(&s, &rec, &ev, "s2", "0", NOW + 2).expect("s2");
    let pending = s
        .lower_prepare("s2", "3", NOW + 3)
        .expect("a pending lowering");
    let stopper = Stopper {
        calls: Mutex::new(0),
        fail: false,
        live: None,
    };
    let v = stop_all(&s, &rec, &ev, &stopper, NOW + 4);
    assert_eq!(v.stopped_sessions, 2);
    assert_eq!(v.error, None);
    assert_eq!(*stopper.calls.lock().unwrap_or_else(|e| e.into_inner()), 1);
    for id in ["s1", "s2"] {
        assert_eq!(
            level_view(&s, Some(id)).level,
            HicLevel::Quarantined,
            "{id}"
        );
    }
    // The setup answer is withdrawn: a new session runs at HIC-1 until the member answers again.
    assert_eq!(level_view(&s, Some("new")).level, HicLevel::ApproveEach);
    assert!(!default_view(&s).answered);
    // A lowering prepared before the switch can no longer be confirmed.
    assert!(lower_confirm(&s, &rec, &ev, &pending.id, NOW + 5).is_err());
    assert_eq!(
        rec.kinds().last().map(String::as_str),
        Some(KIND_QUARANTINE)
    );
    let q = ev
        .quarantined
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    assert_eq!(
        q.iter().map(|e| e.session_id.as_str()).collect::<Vec<_>>(),
        ["s1", "s2"]
    );
    // Section 3.4: each mark is also a level change by "quarantine", and so is the withdrawn
    // setup answer (sessions without a level of their own now run at HIC-1).
    let changed = ev.changed.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let by_quarantine: Vec<_> = changed.iter().filter(|c| c.by == "quarantine").collect();
    assert_eq!(
        by_quarantine
            .iter()
            .map(|c| (c.session_id.as_deref(), c.from, c.to))
            .collect::<Vec<_>>(),
        [
            (Some("s1"), HicLevel::ApproveEach, HicLevel::Quarantined),
            (Some("s2"), HicLevel::Observe, HicLevel::Quarantined),
            (None, HicLevel::Sandboxed, HicLevel::ApproveEach),
        ]
    );
    // A second stop all marks nothing new: no level change for an already quarantined session.
    let before = changed.len();
    stop_all(&s, &rec, &ev, &stopper, NOW + 6);
    assert_eq!(
        ev.changed.lock().unwrap_or_else(|e| e.into_inner()).len(),
        before
    );
}

/// The Rust link builder takes the same ids the TS parser accepts (`parseApprovalDeepLink`),
/// and builds no link from any other id.
#[test]
fn approval_link_ids_match_the_ts_parser() {
    for ok in ["a", "hic-0123abcd", "A_b-9", &"z".repeat(128)] {
        assert!(valid_approval_id(ok), "{ok}");
        let ev = approval_requested(ok, "s1", ApprovalRoute::ControlDecision, "x").expect("ok");
        assert_eq!(ev.deep_link, format!("{APPROVAL_LINK_PREFIX}{ok}"));
    }
    for bad in [
        "",
        &"z".repeat(129),
        "a/b",
        "a?x=1",
        "a#b",
        "a b",
        "a%2Fb",
        "a.b",
        "a:b",
        "\u{e9}",
        "../x",
    ] {
        assert!(!valid_approval_id(bad), "{bad}");
        assert!(
            approval_requested(bad, "s1", ApprovalRoute::ControlDecision, "x").is_err(),
            "{bad}"
        );
    }
}

#[test]
fn stop_all_is_unconditional() {
    // A record that fails, a damaged file, a stopper that fails: the processes are still stopped,
    // and every failure is reported.
    let s = LevelStore::new(tmp("stop-fail"));
    std::fs::create_dir_all(s.file().parent().expect("dir")).expect("mkdir");
    std::fs::write(s.file(), "{damaged").expect("write");
    let ev = Events::default();
    let stopper = Stopper {
        calls: Mutex::new(0),
        fail: true,
        live: None,
    };
    let v = stop_all(&s, &Rec::failing(), &ev, &stopper, NOW);
    assert_eq!(*stopper.calls.lock().unwrap_or_else(|e| e.into_inner()), 1);
    let err = v.error.expect("reported");
    assert!(err.contains("outbox") && err.contains("Hermes"), "{err}");
    assert_eq!(level_view(&s, Some("s1")).level, HicLevel::ApproveEach);
    assert_eq!(
        level_view(&s, Some("s1")).load_error,
        None,
        "a fresh file replaced the damaged one"
    );
    // Works with the rollback flag off too.
    let off = LevelStore::new(tmp("stop-off")).with_flag(false);
    let ok = Stopper {
        calls: Mutex::new(0),
        fail: false,
        live: None,
    };
    assert_eq!(stop_all(&off, &Rec::default(), &ev, &ok, NOW).error, None);
    assert_eq!(*ok.calls.lock().unwrap_or_else(|e| e.into_inner()), 1);
}

/// A stopper that notes what the store and the records said when it was called.
struct OrderStopper<'a> {
    store: &'a LevelStore,
    rec: &'a Rec,
    seen: Mutex<Vec<(HicLevel, usize)>>,
}

impl SessionStopper for OrderStopper<'_> {
    fn stop_all_sessions(&self) -> Result<Option<Vec<String>>, String> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).push((
            level_view(self.store, Some("s1")).level,
            self.rec.kinds().len(),
        ));
        Ok(None)
    }
}

#[test]
fn stop_all_stops_the_agents_before_it_touches_the_store() {
    // 04 section 5 (immediate): the agent processes are stopped first, so a slow disk, a held
    // store lock or a slow record can never keep an agent running.
    let s = LevelStore::new(tmp("stop-first"));
    let rec = Rec::default();
    let ev = Events::default();
    to_hic3(&s, &rec, &ev, "s1");
    let recorded = rec.kinds().len();
    let stopper = OrderStopper {
        store: &s,
        rec: &rec,
        seen: Mutex::new(Vec::new()),
    };
    let v = stop_all(&s, &rec, &ev, &stopper, NOW + 4);
    assert_eq!(v.error, None);
    assert_eq!(
        *stopper.seen.lock().unwrap_or_else(|e| e.into_inner()),
        [(HicLevel::Sandboxed, recorded)],
        "stopped before any mark or record"
    );
    assert_eq!(level_view(&s, Some("s1")).level, HicLevel::Quarantined);
}

#[test]
fn stop_all_announces_nothing_it_could_not_save() {
    // The kill switch never overstates: when the marks cannot be saved, the agents are still
    // stopped, the error is reported, and no event, count or record claims a quarantine.
    let dir = tmp("stop-nosave");
    let s = LevelStore::new(dir.clone());
    let rec = Rec::default();
    let ev = Events::default();
    let c = s.default_set_prepare("3", NOW).expect("prepare");
    default_set_confirm(&s, &rec, &ev, &c.id, NOW + 1).expect("answer");
    raise_control(&s, &rec, &ev, "s1", "1", NOW + 2).expect("s1");
    let before = std::fs::read(s.file()).expect("file");
    let broken = LevelStore::new(dir).with_write(never_write);
    let rec2 = Rec::default();
    let ev2 = Events::default();
    let stopper = Stopper {
        calls: Mutex::new(0),
        fail: false,
        live: None,
    };
    let v = stop_all(&broken, &rec2, &ev2, &stopper, NOW + 5);
    assert_eq!(*stopper.calls.lock().unwrap_or_else(|e| e.into_inner()), 1);
    assert!(v.error.is_some(), "the store error is reported");
    assert_eq!(v.stopped_sessions, 0);
    assert!(ev2
        .quarantined
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty());
    assert!(ev2
        .changed
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty());
    assert!(rec2.kinds().is_empty(), "no record claims a quarantine");
    assert_eq!(std::fs::read(s.file()).expect("file"), before);
    assert_eq!(level_view(&s, Some("s1")).level, HicLevel::ApproveEach);
    assert_eq!(level_view(&s, Some("new")).level, HicLevel::Sandboxed);
}
