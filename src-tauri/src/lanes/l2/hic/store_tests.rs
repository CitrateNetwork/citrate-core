//! L2-WP04 level store: fail-closed load, transitions, prepare/confirm, migration, flag.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::engine::{evaluate, PolicySource, Verdict};
use super::level::{transition, HicLevel, LevelRead, Transition};
use super::record::{KIND_LEVEL_CHANGED, KIND_QUARANTINE};
use super::store::{
    pending_count, sandboxed_platform_notes, ChangeRecorder, LevelSource, LevelStore, StoreError,
    CONFIRM_WINDOW_SECS, LEVELS_FILE, SETUP_PRESELECT,
};
use crate::hic_records::{HicEvent, HicOutbox};

const NOW: u64 = 1_700_000_000_000;

pub(super) fn tmp(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!(
        "core-hic-store-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// A recorder that keeps what it was given (or refuses everything).
#[derive(Default)]
pub(super) struct Rec {
    pub events: Mutex<Vec<HicEvent>>,
    pub fail: bool,
}

impl Rec {
    pub fn failing() -> Self {
        Rec {
            events: Mutex::new(Vec::new()),
            fail: true,
        }
    }
    pub fn kinds(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|e| e.kind.clone())
            .collect()
    }
}

impl ChangeRecorder for Rec {
    fn record(&self, ev: HicEvent, _now_ms: u64) -> Result<(), String> {
        if self.fail {
            return Err("the outbox is full".into());
        }
        crate::hic_records::validate(&HicEvent {
            // The kind is new (L0 seam pending); every other field must pass today's rules.
            kind: "grant.reset".into(),
            decision: ev.decision.clone(),
            ..ev.clone()
        })?;
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ev);
        Ok(())
    }
}

fn store(tag: &str) -> LevelStore {
    LevelStore::new(tmp(tag))
}

fn level(s: &LevelStore, session: &str) -> HicLevel {
    s.read(Some(session)).0.in_force()
}

fn answer(s: &LevelStore, to: &str, rec: &Rec) {
    let c = s.default_set_prepare(to, NOW).expect("prepare");
    s.default_set_confirm(&c.id, NOW + 1, rec).expect("confirm");
}

#[test]
fn missing_file_is_hic1_with_no_answer() {
    let s = store("missing");
    assert!(!s.file().exists());
    let (read, source, at) = s.read(Some("s1"));
    assert_eq!(read, LevelRead::NoAnswer);
    assert_eq!(read.in_force(), HicLevel::ApproveEach);
    assert_eq!(source, LevelSource::Fallback);
    assert_eq!(at, None);
    assert_eq!(s.read(None).0, LevelRead::NoAnswer);
    // Reading never creates the file.
    assert!(!s.file().exists());
}

#[test]
fn corrupt_file_is_hic1_and_says_so() {
    let rec = Rec::default();
    for (tag, body) in [
        ("garbage", "{not json".to_string()),
        (
            "x-default",
            r#"{"version":1,"default":{"level":"X","changedAtMs":1},"sessions":{}}"#.into(),
        ),
        (
            "version",
            r#"{"version":9,"default":null,"sessions":{}}"#.into(),
        ),
        (
            "bad-id",
            r#"{"version":1,"default":null,"sessions":{"../x":{"level":"3","changedAtMs":1}}}"#
                .into(),
        ),
        (
            "extra",
            r#"{"version":1,"default":{"level":"3","changedAtMs":1},"sessions":{},"open":true}"#
                .into(),
        ),
    ] {
        let s = store(tag);
        std::fs::create_dir_all(s.file().parent().expect("dir")).expect("mkdir");
        std::fs::write(s.file(), body).expect("write");
        let (read, source, _) = s.read(Some("s1"));
        assert!(
            matches!(read, LevelRead::Unreadable(ref e) if e.contains("HIC-1")),
            "{tag}: {read:?}"
        );
        assert_eq!(read.in_force(), HicLevel::ApproveEach, "{tag}");
        assert_eq!(source, LevelSource::Fallback);
        // Nothing that adds authority writes over it.
        assert!(
            matches!(
                s.lower_prepare("s1", "3", NOW),
                Err(StoreError::Unreadable(_))
            ),
            "{tag}"
        );
        assert!(
            matches!(
                s.default_set_prepare("3", NOW),
                Err(StoreError::Unreadable(_))
            ),
            "{tag}"
        );
        // Adding control starts a fresh file and keeps the damaged one beside it.
        let c = s
            .raise_control("s1", "1", NOW, &rec)
            .expect("raise on a damaged file");
        assert_eq!(c.to, HicLevel::ApproveEach);
        assert_eq!(s.read(Some("s1")).0, LevelRead::Set(HicLevel::ApproveEach));
        assert_eq!(
            s.read(Some("s2")).0,
            LevelRead::NoAnswer,
            "{tag}: the damaged answer is not revived"
        );
        let kept = std::fs::read_dir(s.file().parent().expect("dir"))
            .expect("ls")
            .filter_map(|e| e.ok())
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(&format!("{LEVELS_FILE}.corrupt-"))
            });
        assert!(kept, "{tag}: the damaged file is kept");
    }
}

/// core #1007: setting a damaged file aside never lifts a quarantine it still shows. Well-formed
/// X entries carry into the fresh file; anything else in it is dropped (H-9: nothing widens).
#[test]
fn quarantines_in_a_damaged_file_carry_into_the_fresh_one() {
    let rec = Rec::default();
    let s = store("carry-x");
    std::fs::create_dir_all(s.file().parent().expect("dir")).expect("mkdir");
    let damaged = serde_json::json!({
        "version": 1,
        "unexpected": true,
        "default": {"level": "3", "changedAtMs": 1},
        "sessions": {
            "qa": {"level": "X", "changedAtMs": 5, "reason": "escape"},
            "lo": {"level": "3", "changedAtMs": 5},
            "bad id!": {"level": "X", "changedAtMs": 5},
            "qb": {"level": "X", "changedAtMs": "not a number"}
        }
    });
    std::fs::write(s.file(), damaged.to_string()).expect("write");
    assert!(matches!(s.read(Some("qa")).0, LevelRead::Unreadable(_)));
    s.raise_control("s1", "1", NOW, &rec).expect("raise");
    assert_eq!(s.read(Some("qa")).0, LevelRead::Set(HicLevel::Quarantined));
    assert_eq!(
        s.read(Some("lo")).0,
        LevelRead::NoAnswer,
        "only X carries over"
    );
    assert_eq!(
        s.read(Some("qb")).0,
        LevelRead::NoAnswer,
        "a malformed entry is dropped"
    );
    assert_eq!(
        s.read(None).0,
        LevelRead::NoAnswer,
        "the damaged answer is not revived"
    );
    // Stop all on a damaged file keeps them too.
    std::fs::write(s.file(), damaged.to_string()).expect("write");
    let out = s.stop_all(NOW + 1, &rec, &["live".to_string()]);
    assert_eq!(out.store_error, None);
    for id in ["qa", "live"] {
        assert_eq!(
            s.read(Some(id)).0,
            LevelRead::Set(HicLevel::Quarantined),
            "{id}"
        );
    }
}

#[test]
fn lower_needs_prepare_then_confirm_within_window() {
    let rec = Rec::default();
    let s = store("lower");
    // HIC-1 to HIC-3 is not a raise.
    assert!(matches!(
        s.raise_control("s1", "3", NOW, &rec),
        Err(StoreError::Refused(_))
    ));
    assert!(matches!(
        s.raise_control("s1", "2", NOW, &rec),
        Err(StoreError::Refused(_))
    ));
    let c = s.lower_prepare("s1", "3", NOW).expect("prepare");
    assert_eq!((c.from, c.to), (HicLevel::ApproveEach, HicLevel::Sandboxed));
    assert_eq!(c.expires_at_ms, NOW + CONFIRM_WINDOW_SECS * 1000);
    assert_eq!(CONFIRM_WINDOW_SECS, 120);
    assert!(c.consequences.iter().any(|l| l.contains("sandbox")));
    assert!(c
        .consequences
        .iter()
        .any(|l| l.contains("signature ceremony")));
    assert!(c.consequences.iter().any(|l| l.contains("120 seconds")));
    assert!(
        c.consequences.iter().all(|l| !l.contains('\u{2014}')),
        "no em-dashes"
    );
    // Nothing changed before the confirmation.
    assert_eq!(level(&s, "s1"), HicLevel::ApproveEach);
    assert!(rec.kinds().is_empty());
    let done = s
        .lower_confirm(&c.id, NOW + 119_999, &rec)
        .expect("confirm in window");
    assert_eq!(done.to, HicLevel::Sandboxed);
    assert_eq!(level(&s, "s1"), HicLevel::Sandboxed);
    assert_eq!(rec.kinds(), vec![KIND_LEVEL_CHANGED.to_string()]);

    // Past the window: refused, nothing changes.
    let c = s.lower_prepare("s2", "2", NOW).expect("prepare");
    assert!(s.lower_confirm(&c.id, NOW + 120_000, &rec).is_err());
    assert_eq!(level(&s, "s2"), HicLevel::ApproveEach);

    // HIC-3 to HIC-2 is a move between two kinds of authority: it asks too.
    assert!(matches!(
        s.raise_control("s1", "2", NOW, &rec),
        Err(StoreError::Refused(_))
    ));
    let c = s.lower_prepare("s1", "2", NOW).expect("3 to 2 asks");
    s.lower_confirm(&c.id, NOW + 1, &rec).expect("confirm");
    assert_eq!(level(&s, "s1"), HicLevel::Envelope);
}

#[test]
fn confirm_id_is_one_shot() {
    let rec = Rec::default();
    let s = store("oneshot");
    let c = s.lower_prepare("s1", "3", NOW).expect("prepare");
    s.lower_confirm(&c.id, NOW + 1, &rec).expect("first");
    assert!(
        s.lower_confirm(&c.id, NOW + 2, &rec).is_err(),
        "a second use is refused"
    );
    // A wrong id consumes nothing; a newer prepare replaces the older one.
    let a = s.lower_prepare("s2", "3", NOW).expect("a");
    let b = s.lower_prepare("s2", "2", NOW).expect("b");
    assert!(s.lower_confirm(&a.id, NOW + 1, &rec).is_err(), "replaced");
    assert!(s.lower_confirm("not-an-id", NOW + 1, &rec).is_err());
    s.lower_confirm(&b.id, NOW + 1, &rec).expect("b holds");
    assert_eq!(level(&s, "s2"), HicLevel::Envelope);
    // An expired id is gone too, even when retried inside a new window.
    let e = s.lower_prepare("s3", "3", NOW).expect("e");
    assert!(s.lower_confirm(&e.id, NOW + 200_000, &rec).is_err());
    assert!(s.lower_confirm(&e.id, NOW + 1, &rec).is_err());
    // A session confirmation never answers the setup question, nor the reverse.
    let d = s.default_set_prepare("3", NOW).expect("d");
    assert!(s.lower_confirm(&d.id, NOW + 1, &rec).is_err());
    let l = s.lower_prepare("s4", "3", NOW).expect("l");
    assert!(s.default_set_confirm(&l.id, NOW + 1, &rec).is_err());
    assert_eq!(pending_count(&s.file()), 2);
    // A confirmation prepared against a level that has since changed is refused.
    let stale = s.lower_prepare("s5", "3", NOW).expect("stale");
    s.raise_control("s5", "0", NOW + 1, &rec)
        .expect("raise in between");
    assert!(s.lower_confirm(&stale.id, NOW + 2, &rec).is_err());
    assert_eq!(level(&s, "s5"), HicLevel::Observe);
}

#[test]
fn x_is_refused_by_every_setter() {
    let rec = Rec::default();
    let s = store("x");
    for bad in ["X", "x", "4", "", " 3", "2 ", "post-hoc", "-1"] {
        assert!(
            matches!(
                s.raise_control("s1", bad, NOW, &rec),
                Err(StoreError::Refused(_))
            ),
            "{bad:?}"
        );
        assert!(
            matches!(s.lower_prepare("s1", bad, NOW), Err(StoreError::Refused(_))),
            "{bad:?}"
        );
        assert!(
            matches!(s.default_set_prepare(bad, NOW), Err(StoreError::Refused(_))),
            "{bad:?}"
        );
    }
    assert!(!s.file().exists(), "no refused setter writes anything");
    assert!(rec.kinds().is_empty());
    // A malformed session id is refused before any path or entry is built.
    for bad in ["", "../s", "a/b", &"s".repeat(129)] {
        assert!(s.raise_control(bad, "1", NOW, &rec).is_err());
        assert!(s.lower_prepare(bad, "3", NOW).is_err());
    }
}

#[test]
fn every_ordered_pair_follows_the_transition_rule() {
    let rec = Rec::default();
    let settable = ["0", "1", "2", "3"];
    let lvl = |s: &str| match s {
        "0" => HicLevel::Observe,
        "1" => HicLevel::ApproveEach,
        "2" => HicLevel::Envelope,
        _ => HicLevel::Sandboxed,
    };
    for from in settable {
        for to in settable {
            let s = store("pairs");
            let c = s.lower_prepare("s", from, NOW);
            if from != "1" {
                match c {
                    Ok(c) => {
                        s.lower_confirm(&c.id, NOW + 1, &rec).expect("set from");
                    }
                    Err(_) => {
                        s.raise_control("s", from, NOW, &rec).expect("set from");
                    }
                }
            }
            assert_eq!(level(&s, "s"), lvl(from));
            let raised = s.raise_control("s", to, NOW + 2, &rec);
            match transition(lvl(from), lvl(to)) {
                Transition::Instant => {
                    assert!(raised.is_ok(), "{from}->{to} is instant");
                    assert_eq!(level(&s, "s"), lvl(to));
                }
                Transition::Unchanged => assert!(raised.is_ok(), "{from}->{to}"),
                Transition::NeedsConfirmation => {
                    assert!(raised.is_err(), "{from}->{to} is not a raise");
                    assert_eq!(level(&s, "s"), lvl(from));
                    assert!(
                        s.lower_prepare("s", to, NOW + 3).is_ok(),
                        "{from}->{to} asks"
                    );
                }
                Transition::Refused => unreachable!(),
            }
        }
    }
}

#[test]
fn upgrade_from_059_starts_at_hic1() {
    // A 0.5.9 app data folder: grants, the terminal switch (off), no level file.
    let data = tmp("upgrade");
    let agent = data.join("agent");
    let hermes = data.join("hermes");
    std::fs::create_dir_all(&agent).expect("mkdir");
    std::fs::create_dir_all(&hermes).expect("mkdir");
    let grants = r#"{"version":1,"nextId":1,"grants":[]}"#;
    std::fs::write(agent.join("agent-grants.json"), grants).expect("grants");
    let terminal = r#"{"enabled":false,"changedAtMs":1}"#;
    std::fs::write(hermes.join("terminal-settings.json"), terminal).expect("terminal");
    let s = LevelStore::new(&agent);
    for session in ["hermes-1", "codex-acp-7", "s"] {
        assert_eq!(s.read(Some(session)).0, LevelRead::NoAnswer);
        assert_eq!(level(&s, session), HicLevel::ApproveEach);
    }
    assert!(!crate::hermes_terminal::enabled(&hermes));
    // The setup question preselects HIC-2 (0.6.4: Auto for safe actions in the workspace) but
    // nothing applies until it is answered.
    assert_eq!(SETUP_PRESELECT, HicLevel::Envelope);
    let rec = Rec::default();
    answer(&s, "3", &rec);
    assert_eq!(level(&s, "hermes-1"), HicLevel::Sandboxed);
    assert_eq!(s.read(Some("hermes-1")).1, LevelSource::Setup);
    // The 0.5.x files are read, never changed or deleted.
    assert_eq!(
        std::fs::read_to_string(agent.join("agent-grants.json")).expect("g"),
        grants
    );
    assert_eq!(
        std::fs::read_to_string(hermes.join("terminal-settings.json")).expect("t"),
        terminal
    );
}

#[test]
fn a_failed_record_puts_a_lowering_back_and_never_blocks_a_raise() {
    let s = store("record");
    let ok = Rec::default();
    let c = s.lower_prepare("s1", "3", NOW).expect("prepare");
    let err = s
        .lower_confirm(&c.id, NOW + 1, &Rec::failing())
        .expect_err("refused");
    assert!(matches!(err, StoreError::Record(_)));
    assert_eq!(level(&s, "s1"), HicLevel::ApproveEach, "put back");
    assert!(
        !s.file().exists(),
        "a file that did not exist is removed again"
    );
    let c = s.lower_prepare("s1", "3", NOW).expect("prepare");
    s.lower_confirm(&c.id, NOW + 1, &ok).expect("confirm");
    let before = std::fs::read(s.file()).expect("file");
    let c = s.lower_prepare("s1", "2", NOW + 2).expect("prepare");
    assert!(s.lower_confirm(&c.id, NOW + 3, &Rec::failing()).is_err());
    assert_eq!(
        std::fs::read(s.file()).expect("file"),
        before,
        "byte for byte"
    );
    // Adding control holds even when the record fails, and says so.
    let r = s
        .raise_control("s1", "1", NOW + 4, &Rec::failing())
        .expect("raise holds");
    assert!(r.record_error.is_some());
    assert_eq!(level(&s, "s1"), HicLevel::ApproveEach);
}

#[test]
fn the_outbox_records_a_lowering_a_setup_answer_and_a_quarantine() {
    // #1006: the L0 seam added the HIC kinds to the outbox validator (and the sidecar's
    // /records/core takes them), so a lowering, a setup answer and a stop-all are recorded.
    let s = store("outbox");
    let outbox = HicOutbox::new(tmp("outbox-dir"));
    let c = s.lower_prepare("s1", "3", NOW).expect("prepare");
    s.lower_confirm(&c.id, NOW + 1, &outbox)
        .expect("a recorded lowering");
    assert_eq!(level(&s, "s1"), HicLevel::Sandboxed);
    let d = s
        .default_set_prepare("2", NOW + 2)
        .expect("prepare the answer");
    s.default_set_confirm(&d.id, NOW + 3, &outbox)
        .expect("a recorded setup answer");
    let stop = s.stop_all(NOW + 4, &outbox, &[]);
    assert_eq!(stop.record_error, None);
    assert_eq!(level(&s, "s1"), HicLevel::Quarantined);
    let kinds: Vec<String> = outbox
        .records()
        .expect("the chain verifies")
        .into_iter()
        .map(|r| r.event.kind)
        .collect();
    assert_eq!(
        kinds,
        ["hic.level_changed", "hic.level_changed", "hic.quarantine"]
    );
}

#[test]
fn the_file_is_owner_only() {
    let s = store("mode");
    let rec = Rec::default();
    s.raise_control("s1", "0", NOW, &rec).expect("write");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(s.file())
            .expect("meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let dir = std::fs::metadata(s.file().parent().expect("dir")).expect("meta");
        assert_eq!(
            dir.permissions().mode() & 0o077,
            0,
            "the folder is owner-only"
        );
    }
}

#[test]
fn the_flag_off_is_hic1_and_never_lifts_a_quarantine() {
    let rec = Rec::default();
    let on = store("flag");
    answer(&on, "3", &rec);
    let c = on.lower_prepare("s2", "2", NOW).expect("prepare");
    on.lower_confirm(&c.id, NOW + 1, &rec).expect("confirm");
    on.raise_control("s1", "0", NOW, &rec).expect("s1");
    on.stop_all(NOW + 5, &rec, &[]);
    let c = on
        .lower_prepare("s3", "1", NOW + 6)
        .expect_err("no answer: 1 to 1 is unchanged");
    assert!(matches!(c, StoreError::Refused(_)));
    let off = on.clone().with_flag(false);
    assert!(on.enabled() && !off.enabled());
    assert_eq!(off.read(Some("s3")).0, LevelRead::NoAnswer);
    assert_eq!(
        off.read(Some("s1")).0,
        LevelRead::Set(HicLevel::Quarantined)
    );
    assert!(off.raise_control("s9", "0", NOW, &rec).is_err());
    assert!(off.lower_prepare("s9", "3", NOW).is_err());
    assert!(off.default_set_prepare("3", NOW).is_err());
    assert!(super::store::flag_on(None));
    assert!(super::store::flag_on(Some("1")));
    for v in ["0", "off", "FALSE", " no "] {
        assert!(!super::store::flag_on(Some(v)), "{v}");
    }
}

#[test]
fn a_quarantined_session_is_released_only_with_a_confirmation() {
    let rec = Rec::default();
    let s = store("release");
    s.raise_control("s1", "0", NOW, &rec).expect("known");
    s.stop_all(NOW + 1, &rec, &[]);
    assert_eq!(level(&s, "s1"), HicLevel::Quarantined);
    assert!(s.raise_control("s1", "1", NOW + 2, &rec).is_err());
    assert!(s.raise_control("s1", "0", NOW + 2, &rec).is_err());
    let c = s.lower_prepare("s1", "1", NOW + 2).expect("release asks");
    assert_eq!(c.from, HicLevel::Quarantined);
    assert!(c.consequences[0].contains("quarantined"));
    s.lower_confirm(&c.id, NOW + 3, &rec).expect("released");
    assert_eq!(level(&s, "s1"), HicLevel::ApproveEach);
    assert!(rec.kinds().contains(&KIND_QUARANTINE.to_string()));
}

#[test]
fn the_engine_reads_the_level_from_the_store() {
    use super::action::{ActionClass, ActionCost, ActionRequest, ActionScope, Harness};
    let rec = Rec::default();
    let s = store("engine");
    let req = |session: &str| ActionRequest {
        session_id: session.into(),
        agent_id: "a".into(),
        harness: Harness::Hermes,
        class: ActionClass::FsWrite,
        scope: ActionScope {
            path: Some(PathBuf::from("/w/f")),
            host: None,
            chain_id: None,
            tool: None,
        },
        cost: ActionCost {
            micro_usd: 0,
            wei: 0,
            ops: 1,
            wall_ms: 0,
        },
        tainted: false,
        in_sandbox: false,
        command_checked: false,
        summary: "write".into(),
    };
    s.raise_control("s0", "0", NOW, &rec).expect("s0");
    let p = s.policy("s0", NOW);
    assert!(matches!(
        evaluate(&p, &req("s0"), NOW),
        Verdict::Deny { .. }
    ));
    let p = s.policy("s1", NOW);
    assert_eq!(p.level, LevelRead::NoAnswer);
    assert!(matches!(evaluate(&p, &req("s1"), NOW), Verdict::Ask { .. }));
}

#[test]
fn eviction_never_drops_a_quarantined_session() {
    use super::store::{LevelDoc, LevelEntry, MAX_SESSIONS};
    let rec = Rec::default();
    let write = |s: &LevelStore, doc: &LevelDoc| {
        std::fs::create_dir_all(s.file().parent().expect("dir")).expect("mkdir");
        std::fs::write(s.file(), serde_json::to_vec(doc).expect("json")).expect("write");
    };
    let x = |at: u64| LevelEntry {
        level: HicLevel::Quarantined,
        changed_at_ms: at,
        reason: Some("test".into()),
    };
    let s = store("evict");
    let mut doc = LevelDoc::default();
    for i in 0..MAX_SESSIONS - 1 {
        doc.sessions.insert(format!("q{i}"), x(i as u64));
    }
    doc.sessions.insert(
        "old".into(),
        LevelEntry {
            level: HicLevel::ApproveEach,
            changed_at_ms: 0,
            reason: None,
        },
    );
    write(&s, &doc);
    s.raise_control("new", "0", NOW, &rec)
        .expect("room is made");
    let after = s.load().expect("load");
    assert_eq!(after.sessions.len(), MAX_SESSIONS);
    assert!(
        !after.sessions.contains_key("old"),
        "the entry equal to the default goes first"
    );
    assert_eq!(
        after
            .sessions
            .values()
            .filter(|e| e.level == HicLevel::Quarantined)
            .count(),
        MAX_SESSIONS - 1
    );
    // Only quarantined sessions left: the change is refused rather than drop one.
    let full = store("evict-full");
    let mut doc = LevelDoc::default();
    for i in 0..MAX_SESSIONS {
        doc.sessions.insert(format!("q{i}"), x(i as u64));
    }
    write(&full, &doc);
    assert!(full.raise_control("z", "0", NOW, &rec).is_err());
    assert_eq!(full.load().expect("load"), doc);
}

#[test]
fn the_setup_answer_says_it_reaches_running_sessions() {
    let s = store("default-text");
    let c = s.default_set_prepare("3", NOW).expect("prepare");
    assert!(c.consequences[0].contains("including sessions running now"));
    let c = s.lower_prepare("s1", "3", NOW).expect("prepare");
    assert!(!c.consequences.iter().any(|l| l.contains("running now")));
}

/// H-2: past the bound, an entry is dropped only when its session loses no control by falling
/// back to the setup default. HIC-0 or HIC-1 under an HIC-3 default, and HIC-2 against HIC-3,
/// are kept like X: dropping one would change that session's authority with no confirmation,
/// record or event.
#[test]
fn eviction_never_drops_an_entry_that_would_lose_control() {
    use super::store::{LevelDoc, LevelEntry, MAX_SESSIONS};
    let rec = Rec::default();
    let write = |s: &LevelStore, doc: &LevelDoc| {
        std::fs::create_dir_all(s.file().parent().expect("dir")).expect("mkdir");
        std::fs::write(s.file(), serde_json::to_vec(doc).expect("json")).expect("write");
    };
    let at = |level: HicLevel, at: u64| LevelEntry {
        level,
        changed_at_ms: at,
        reason: (level == HicLevel::Quarantined).then(|| "test".into()),
    };
    let cycle = [
        HicLevel::Observe,
        HicLevel::ApproveEach,
        HicLevel::Envelope,
        HicLevel::Quarantined,
    ];
    // A: default HIC-3 and every entry would lose control by falling back: nothing is dropped,
    // the change is refused and the file is unchanged.
    let a = store("evict-keep");
    let mut doc = LevelDoc {
        default: Some(at(HicLevel::Sandboxed, 0)),
        ..LevelDoc::default()
    };
    for i in 0..MAX_SESSIONS {
        doc.sessions
            .insert(format!("k{i}"), at(cycle[i % cycle.len()], i as u64));
    }
    write(&a, &doc);
    assert!(a.raise_control("new", "0", NOW, &rec).is_err());
    assert_eq!(a.load().expect("load"), doc);
    assert_eq!(level(&a, "k0"), HicLevel::Observe, "the oldest HIC-0 stays");
    assert_eq!(
        level(&a, "k1"),
        HicLevel::ApproveEach,
        "the oldest HIC-1 stays"
    );
    assert_eq!(
        level(&a, "k2"),
        HicLevel::Envelope,
        "HIC-2 is not under HIC-3"
    );
    // B: the one entry equal to the default goes, even though it is the newest.
    let b = store("evict-equal");
    let mut doc = LevelDoc {
        default: Some(at(HicLevel::Sandboxed, 0)),
        ..LevelDoc::default()
    };
    for i in 0..MAX_SESSIONS - 1 {
        doc.sessions
            .insert(format!("k{i}"), at(cycle[i % cycle.len()], i as u64));
    }
    doc.sessions
        .insert("same".into(), at(HicLevel::Sandboxed, u64::MAX / 2));
    write(&b, &doc);
    b.raise_control("new", "0", NOW, &rec)
        .expect("room is made");
    let after = b.load().expect("load");
    assert_eq!(after.sessions.len(), MAX_SESSIONS);
    assert!(!after.sessions.contains_key("same"));
    assert!(after.sessions.contains_key("k0") && after.sessions.contains_key("k1"));
    // C: no setup answer (HIC-1): HIC-2 and HIC-3 only gain control by falling back, so the
    // oldest of them goes; an older HIC-0 entry is kept.
    let c = store("evict-instant");
    let mut doc = LevelDoc::default();
    doc.sessions
        .insert("observe".into(), at(HicLevel::Observe, 0));
    doc.sessions
        .insert("env".into(), at(HicLevel::Envelope, 10));
    for i in 0..MAX_SESSIONS - 2 {
        doc.sessions
            .insert(format!("o{i}"), at(HicLevel::Observe, 20 + i as u64));
    }
    write(&c, &doc);
    c.raise_control("new", "0", NOW, &rec)
        .expect("room is made");
    let after = c.load().expect("load");
    assert_eq!(after.sessions.len(), MAX_SESSIONS);
    assert!(!after.sessions.contains_key("env"));
    assert_eq!(level(&c, "env"), HicLevel::ApproveEach, "it gained control");
    assert_eq!(level(&c, "observe"), HicLevel::Observe);
}

/// A file that cannot be read (here a folder in its place) is not damage: no change sets it
/// aside, so its quarantined sessions and setup answer are never lost to a transient error.
#[test]
fn an_unreadable_file_is_never_set_aside() {
    let s = store("unreadable");
    std::fs::create_dir_all(s.file()).expect("a folder where the file goes");
    let rec = Rec::default();
    assert_eq!(level(&s, "s1"), HicLevel::ApproveEach);
    assert!(s.raise_control("s1", "0", NOW, &rec).is_err());
    assert!(s.stop_all(NOW, &rec, &[]).store_error.is_some());
    assert!(s.file().is_dir(), "left where it is");
    let kept = std::fs::read_dir(s.file().parent().expect("dir"))
        .expect("list")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
        .count();
    assert_eq!(kept, 0, "nothing set aside");
}

/// The prepared confirmations of one store are bounded across session ids; the oldest goes
/// first and can no longer be confirmed.
#[test]
fn pending_confirmations_are_bounded() {
    use super::store::MAX_PENDING;
    let s = store("pending-bound");
    let rec = Rec::default();
    let first = s.lower_prepare("p0", "3", NOW).expect("prepare");
    for i in 1..MAX_PENDING + 10 {
        s.lower_prepare(&format!("p{i}"), "3", NOW)
            .expect("prepare");
    }
    assert_eq!(pending_count(&s.file()), MAX_PENDING);
    assert!(s.lower_confirm(&first.id, NOW + 1, &rec).is_err());
    assert_eq!(level(&s, "p0"), HicLevel::ApproveEach);
}

// ---- lead decision on #955: a failed save never leaves a change in force or claims one ----

/// A disk that writes the file and then fails (the parent folder sync after the rename).
pub(super) fn write_then_fail(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(file, bytes)?;
    Err(std::io::Error::other(
        "the folder sync failed after the rename",
    ))
}

/// A disk that refuses every write.
pub(super) fn never_write(_file: &Path, _bytes: &[u8]) -> std::io::Result<()> {
    Err(std::io::Error::other("the disk is full"))
}

#[test]
fn a_lowering_whose_save_fails_after_the_rename_is_put_back() {
    // H-8: a confirmed lowering is in force only once it is recorded. A save that fails after
    // the new file is already in place must put the old one back, and record nothing.
    let dir = tmp("save-after-rename");
    let broken = LevelStore::new(dir.clone()).with_write(write_then_fail);
    let rec = Rec::default();
    let c = broken.lower_prepare("s1", "3", NOW).expect("prepare");
    assert!(matches!(
        broken.lower_confirm(&c.id, NOW + 1, &rec),
        Err(StoreError::Io(_))
    ));
    assert_eq!(level(&broken, "s1"), HicLevel::ApproveEach, "put back");
    assert!(
        !broken.file().exists(),
        "a file that did not exist is removed again"
    );
    assert!(rec.kinds().is_empty(), "nothing recorded");

    // With a stored file: the bytes are put back exactly.
    let s = LevelStore::new(dir.clone());
    s.raise_control("s1", "0", NOW + 2, &rec).expect("raise");
    let before = std::fs::read(s.file()).expect("file");
    let recorded = rec.kinds().len();
    let c = broken.lower_prepare("s1", "1", NOW + 3).expect("prepare");
    assert!(broken.lower_confirm(&c.id, NOW + 4, &rec).is_err());
    assert_eq!(
        std::fs::read(s.file()).expect("file"),
        before,
        "byte for byte"
    );
    assert_eq!(level(&s, "s1"), HicLevel::Observe);
    assert_eq!(rec.kinds().len(), recorded, "nothing recorded");

    // The setup answer shares the confirmation path.
    let c = broken.default_set_prepare("3", NOW + 5).expect("prepare");
    assert!(broken.default_set_confirm(&c.id, NOW + 6, &rec).is_err());
    assert_eq!(
        std::fs::read(s.file()).expect("file"),
        before,
        "byte for byte"
    );
}

/// A recorder that, while the store records a change, reads the session's level from another
/// thread and notes whether that read had to wait.
struct ReadDuringRecord {
    store: LevelStore,
    reader: Mutex<Option<std::thread::JoinHandle<HicLevel>>>,
    waited: Mutex<Option<bool>>,
}

impl ChangeRecorder for ReadDuringRecord {
    fn record(&self, _ev: HicEvent, _now_ms: u64) -> Result<(), String> {
        let s = self.store.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let h = std::thread::spawn(move || {
            let l = s.read(Some("s1")).0.in_force();
            let _ = tx.send(());
            l
        });
        let waited = rx
            .recv_timeout(std::time::Duration::from_millis(300))
            .is_err();
        *self.waited.lock().unwrap_or_else(|e| e.into_inner()) = Some(waited);
        *self.reader.lock().unwrap_or_else(|e| e.into_inner()) = Some(h);
        Err("the outbox is full".into())
    }
}

#[test]
fn a_read_never_sees_a_change_that_is_not_recorded_yet() {
    // A level read while a confirmation is being recorded waits for it, so it can never see a
    // lowering that is then put back.
    let s = store("read-during-record");
    let rec = ReadDuringRecord {
        store: s.clone(),
        reader: Mutex::new(None),
        waited: Mutex::new(None),
    };
    let c = s.lower_prepare("s1", "3", NOW).expect("prepare");
    assert!(matches!(
        s.lower_confirm(&c.id, NOW + 1, &rec),
        Err(StoreError::Record(_))
    ));
    let seen = rec
        .reader
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .expect("the reader ran")
        .join()
        .expect("the reader finished");
    assert_eq!(
        *rec.waited.lock().unwrap_or_else(|e| e.into_inner()),
        Some(true),
        "the read waited for the confirmation to finish"
    );
    assert_eq!(
        seen,
        HicLevel::ApproveEach,
        "the put-back level, never HIC-3"
    );
}

// L2-WP11b (Windows, lead decision for 0.6.0): HIC-3 on Windows says what the sandbox there does
// not run, and that commands run for the agent there are not sandboxed.
#[test]
fn hic3_on_windows_says_git_does_not_run_inside_the_sandbox() {
    let notes = sandboxed_platform_notes(true);
    assert!(notes
        .iter()
        .any(|l| l.contains("git") && l.contains("Windows")));
    assert!(notes.iter().any(|l| l.contains("not sandboxed")));
    assert!(sandboxed_platform_notes(false).is_empty());
    assert!(
        notes.iter().all(|l| !l.contains('\u{2014}')),
        "no em-dashes"
    );
    let s = store("hic3-windows");
    let c = s.lower_prepare("s1", "3", NOW).expect("prepare");
    for n in sandboxed_platform_notes(true) {
        assert_eq!(c.consequences.iter().any(|l| l == n), cfg!(windows), "{n}");
    }
}
