//! L2-WP05 part 2: the sealed envelope store (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP05 RED list:
//! `ops_and_wall_time_are_consumed_write_ahead`, `exhaustion_escalates_to_hic1`,
//! `edited_file_fails_closed_to_no_envelope`, `revoke_is_immediate`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::action::{ActionClass, ActionCost, ActionRequest, ActionScope, Harness};
use super::engine::{AllowBasis, ApprovalRoute, Decision, DecisionRecorder, HicEngine};
use super::envelope::{EnvelopeTerms, GrantedRoot, SpendCaps};
use super::envelope_store::*;
use super::level::HicLevel;
use super::store::{ChangeRecorder, LevelStore};
use super::store_tests::tmp;
use crate::ai::{AiError, AiKeyring};
use crate::hic_records::{HicEvent, HicOutbox};
use crate::provider_fixtures_tests::MemKeyring;

const NOW: u64 = 1_800_000_000_000;
const HOUR: u64 = 3_600_000;
const WORK: &str = "/home/m/work";

/// Keeps what it was given (or refuses everything). Every field but the kind must pass today's
/// outbox rules (the kinds are new; the L0 seam adds them).
#[derive(Default)]
struct Rec {
    events: Mutex<Vec<HicEvent>>,
    fail: bool,
}

impl Rec {
    fn kinds(&self) -> Vec<String> {
        let ev = self.events.lock().unwrap_or_else(|e| e.into_inner());
        ev.iter().map(|e| e.kind.clone()).collect()
    }
}

impl ChangeRecorder for Rec {
    fn record(&self, ev: HicEvent, _: u64) -> Result<(), String> {
        if self.fail {
            return Err("the outbox is full".into());
        }
        crate::hic_records::validate(&HicEvent {
            kind: "faucet.topup".into(),
            ..ev.clone()
        })?;
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(ev);
        Ok(())
    }
}

fn grants() -> Vec<GrantedRoot> {
    vec![GrantedRoot {
        root: PathBuf::from(WORK),
        write: true,
    }]
}

fn terms(max_ops: u32) -> EnvelopeTerms {
    EnvelopeTerms {
        action_classes: vec!["FsWrite".into(), "ShellExec".into()],
        scope_roots: vec![format!("{WORK}/lemon")],
        max_ops,
        max_wall_ms: 1_000,
        expires_at_ms: NOW + HOUR,
        model_spend_micro_usd: 0,
        faucet: false,
    }
}

fn granted(
    dir: &Path,
    kr: &Arc<MemKeyring>,
    session: Option<&str>,
    max_ops: u32,
) -> (EnvelopeStore, String) {
    let s = EnvelopeStore::open(dir, kr.clone());
    let e = s
        .grant(&terms(max_ops), session, &grants(), 0, NOW, &Rec::default())
        .expect("grant");
    (s, e.id)
}

struct Allowed;

impl DecisionRecorder for Allowed {
    fn record_allow(
        &self,
        _: &ActionRequest,
        _: HicLevel,
        _: &AllowBasis,
        _: u64,
    ) -> Result<String, String> {
        Ok("rec".into())
    }
}

fn req(session: &str, wall_ms: u64) -> ActionRequest {
    ActionRequest {
        session_id: session.into(),
        agent_id: "agent-a".into(),
        harness: Harness::Hermes,
        class: ActionClass::ShellExec,
        scope: ActionScope {
            path: Some(PathBuf::from(format!("{WORK}/lemon"))),
            ..Default::default()
        },
        cost: ActionCost {
            ops: 1,
            wall_ms,
            ..Default::default()
        },
        tainted: false,
        // Core's sandbox holds the command: outside it a command under these envelopes asks
        // (#1887), see `a_command_outside_the_sandbox_asks_under_every_stored_envelope`.
        in_sandbox: true,
        command_checked: false,
        summary: "cargo fmt".into(),
    }
}

fn fail_write(_: &Path, _: &[u8]) -> std::io::Result<()> {
    Err(std::io::Error::other("disk full"))
}

/// An engine over a level store with `s1` at HIC-2 and the envelope store in `dir`.
fn engine(dir: &Path, kr: &Arc<MemKeyring>) -> HicEngine {
    let levels = LevelStore::new(dir);
    let rec = super::store_tests::Rec::default();
    let c = levels.lower_prepare("s1", "2", NOW).expect("prepare");
    levels.lower_confirm(&c.id, NOW, &rec).expect("confirm");
    let policy = HicPolicy {
        levels,
        envelopes: EnvelopeStore::open(dir, kr.clone()),
        recorder: Box::new(Rec::default()),
    };
    HicEngine::new(Box::new(policy), Box::new(Allowed))
}

#[test]
fn ops_and_wall_time_are_consumed_write_ahead() {
    let (dir, kr) = (tmp("env-wa"), Arc::new(MemKeyring::default()));
    let (s, id) = granted(&dir, &kr, Some("s1"), 3);
    let rec = Rec::default();
    assert_eq!(
        s.consume(&req("s1", 400), &id, &SpendCaps::default(), NOW + 1, &rec),
        Ok(2)
    );
    assert_eq!(rec.kinds(), vec![KIND_USED]);
    // Durable before the effect: a fresh store over the same file sees the use.
    let e = EnvelopeStore::open(&dir, kr.clone())
        .envelope_for("s1", NOW + 2)
        .expect("envelope");
    assert_eq!((e.ops_used, e.wall_used_ms), (1, 400));
    // Wall time is a bound too: 400 + 700 > 1000.
    assert!(s
        .consume(&req("s1", 700), &id, &SpendCaps::default(), NOW + 3, &rec)
        .is_err());
    // A use that cannot be written, or recorded, uses nothing.
    let broken = EnvelopeStore::open(&dir, kr.clone()).with_write(fail_write);
    assert!(broken
        .consume(&req("s1", 100), &id, &SpendCaps::default(), NOW + 4, &rec)
        .is_err());
    let failing = Rec {
        fail: true,
        ..Rec::default()
    };
    assert!(s
        .consume(
            &req("s1", 100),
            &id,
            &SpendCaps::default(),
            NOW + 5,
            &failing
        )
        .is_err());
    let e = s.envelope_for("s1", NOW + 6).expect("envelope");
    assert_eq!((e.ops_used, e.wall_used_ms), (1, 400));
}

#[test]
fn exhaustion_escalates_to_hic1() {
    let (dir, kr) = (tmp("env-ex"), Arc::new(MemKeyring::default()));
    granted(&dir, &kr, None, 2);
    let eng = engine(&dir, &kr);
    for left in [1, 0] {
        match eng.decide(&req("s1", 10), NOW + 10) {
            Decision::Allow {
                basis: AllowBasis::Envelope { remaining, .. },
                ..
            } => assert_eq!(remaining, left),
            other => panic!("expected an envelope allow, got {other:?}"),
        }
    }
    assert!(matches!(
        eng.decide(&req("s1", 10), NOW + 20),
        Decision::Ask {
            route: ApprovalRoute::ControlDecision,
            ..
        }
    ));
    // Outside the scope root asks as well, with budget or not.
    let mut outside = req("s1", 0);
    outside.scope.path = Some(PathBuf::from("/etc"));
    assert!(matches!(
        eng.decide(&outside, NOW + 21),
        Decision::Ask { .. }
    ));
}

#[test]
fn edited_file_fails_closed_to_no_envelope() {
    let (dir, kr) = (tmp("env-edit"), Arc::new(MemKeyring::default()));
    let (s, id) = granted(&dir, &kr, Some("s1"), 3);
    let raw = std::fs::read_to_string(s.file()).expect("read");
    std::fs::write(
        s.file(),
        raw.replace(r#"\"maxOps\":3"#, r#"\"maxOps\":3000"#),
    )
    .expect("edit");
    assert_ne!(
        std::fs::read_to_string(s.file()).expect("read"),
        raw,
        "the edit landed"
    );
    assert!(s.envelope_for("s1", NOW + 1).is_none());
    assert!(s.list(NOW + 1).is_err());
    let caps = SpendCaps::default();
    let one = req("s1", 1);
    assert!(s
        .consume(&one, &id, &caps, NOW + 1, &Rec::default())
        .is_err());
    assert!(matches!(
        engine(&dir, &kr).decide(&one, NOW + 1),
        Decision::Ask { .. }
    ));
    // An unsealed document is not trusted either.
    let plain = r#"{"version":1,"envelopes":[]}"#;
    std::fs::write(s.file(), plain).expect("write");
    assert!(s.list(NOW + 1).is_err());
    // Nor is a good file whose key is gone from the keyring.
    std::fs::write(s.file(), &raw).expect("restore");
    assert!(s.envelope_for("s1", NOW + 1).is_some());
    assert!(EnvelopeStore::open(&dir, Arc::new(MemKeyring::default()))
        .envelope_for("s1", NOW + 1)
        .is_none());
    // A keyring that cannot be read holds nothing and grants nothing.
    let down = EnvelopeStore::open(&dir, Arc::new(MemKeyring::failing()));
    assert!(down.envelope_for("s1", NOW + 1).is_none());
    assert!(down
        .grant(&terms(3), None, &grants(), 0, NOW, &Rec::default())
        .is_err());
    // A new grant over a damaged file keeps the damaged file aside.
    std::fs::write(s.file(), plain).expect("write");
    s.grant(
        &terms(3),
        Some("s1"),
        &grants(),
        0,
        NOW + 2,
        &Rec::default(),
    )
    .expect("grant");
    assert!(dir
        .join(format!("{ENVELOPES_FILE}.corrupt-{}", NOW + 2))
        .exists());
    assert_eq!(s.list(NOW + 3).expect("list").len(), 1);
}

#[test]
fn revoke_is_immediate() {
    let (dir, kr) = (tmp("env-rv"), Arc::new(MemKeyring::default()));
    let (s, id) = granted(&dir, &kr, None, 50);
    assert!(s.envelope_for("s1", NOW + 1).is_some());
    let eng = engine(&dir, &kr);
    assert!(matches!(
        eng.decide(&req("s1", 1), NOW + 1),
        Decision::Allow { .. }
    ));
    // Never refused for a record: the revoke holds and the record error is reported.
    let (left, err) = s
        .revoke(
            &id,
            NOW + 2,
            &Rec {
                fail: true,
                ..Rec::default()
            },
        )
        .expect("revoke");
    assert!(left.is_empty() && err.is_some());
    assert!(s.envelope_for("s1", NOW + 2).is_none());
    assert!(matches!(
        eng.decide(&req("s1", 1), NOW + 2),
        Decision::Ask { .. }
    ));
    assert!(s.revoke(&id, NOW + 3, &Rec::default()).is_err());
    let (_, id) = granted(&dir, &kr, Some("s1"), 5);
    let rec = Rec::default();
    let (left, err) = s.revoke(&id, NOW + 4, &rec).expect("revoke");
    assert!(left.is_empty() && err.is_none());
    assert_eq!(rec.kinds(), vec![KIND_REVOKED]);
}

#[test]
fn a_session_envelope_wins_and_a_new_grant_replaces_the_old() {
    let (dir, kr) = (tmp("env-sess"), Arc::new(MemKeyring::default()));
    let (s, default_id) = granted(&dir, &kr, None, 5);
    let rec = Rec::default();
    let own = s
        .grant(&terms(7), Some("s1"), &grants(), 0, NOW, &rec)
        .expect("grant");
    assert_eq!(
        s.envelope_for("s1", NOW + 1).map(|e| e.id),
        Some(own.id.clone())
    );
    assert_eq!(
        s.envelope_for("s2", NOW + 1).map(|e| e.id),
        Some(default_id.clone())
    );
    // The default cannot be spent by s1 while it has its own.
    let one = req("s1", 1);
    assert!(s
        .consume(&one, &default_id, &SpendCaps::default(), NOW + 1, &rec)
        .is_err());
    let again = s
        .grant(&terms(9), Some("s1"), &grants(), 0, NOW + 2, &rec)
        .expect("grant");
    assert_eq!(s.list(NOW + 3).expect("list").len(), 2);
    assert_eq!(s.envelope_for("s1", NOW + 3).map(|e| e.id), Some(again.id));
    assert_eq!(rec.kinds(), vec![KIND_GRANTED, KIND_GRANTED]);
    let last = rec.events.lock().unwrap_or_else(|e| e.into_inner())[1]
        .reason
        .clone();
    assert!(last.starts_with(&format!("replaces {}", own.id)), "{last}");
    // Expired envelopes cover nothing.
    assert!(s.envelope_for("s2", NOW + HOUR).is_none());
}

#[test]
fn invalid_terms_and_unrecorded_grants_leave_nothing() {
    let (dir, kr) = (tmp("env-bad"), Arc::new(MemKeyring::default()));
    let s = EnvelopeStore::open(&dir, kr.clone());
    let mut t = terms(3);
    t.scope_roots = vec!["/etc".into()];
    assert!(s
        .grant(&t, None, &grants(), 0, NOW, &Rec::default())
        .is_err());
    assert!(s
        .grant(
            &terms(3),
            Some("bad id!"),
            &grants(),
            0,
            NOW,
            &Rec::default()
        )
        .is_err());
    let failing = Rec {
        fail: true,
        ..Rec::default()
    };
    assert!(s
        .grant(&terms(3), None, &grants(), 0, NOW, &failing)
        .is_err());
    assert!(!s.file().exists());
    assert!(s.envelope_for("s1", NOW).is_none());
}

#[test]
fn the_outbox_records_an_envelope_grant_and_its_revoke() {
    // L0-WP01t: the outbox validator takes the hic.envelope_* kinds (the pinned sidecar's
    // /records/core does too), so a grant through the real outbox is in force only once it is
    // recorded, and a revoke is recorded. Read back through the chain-verified records().
    let (dir, kr) = (tmp("env-outbox"), Arc::new(MemKeyring::default()));
    let s = EnvelopeStore::open(&dir, kr.clone());
    let outbox = HicOutbox::new(tmp("env-outbox-dir"));
    let g = s
        .grant(&terms(3), None, &grants(), 0, NOW, &outbox)
        .expect("a recorded grant");
    assert!(s.envelope_for("s1", NOW).is_some());
    let (left, err) = s.revoke(&g.id, NOW + 1, &outbox).expect("revoke");
    assert_eq!(err, None);
    assert!(left.is_empty());
    let kinds: Vec<(String, String)> = outbox
        .records()
        .expect("the chain verifies")
        .into_iter()
        .map(|r| (r.event.kind, r.event.decision))
        .collect();
    assert_eq!(
        kinds,
        [
            (KIND_GRANTED.to_string(), "approved".to_string()),
            (KIND_REVOKED.to_string(), "approved".to_string())
        ]
    );
}

#[test]
fn the_file_is_owner_only_and_the_key_is_in_the_keyring() {
    let (dir, kr) = (tmp("env-mode"), Arc::new(MemKeyring::default()));
    let (s, _) = granted(&dir, &kr, None, 3);
    let key = kr
        .map
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(MAC_ACCOUNT)
        .cloned();
    let key = key.expect("key");
    assert_eq!(key.len(), 64);
    let raw = std::fs::read_to_string(s.file()).expect("read");
    assert!(!raw.contains(&key), "the key never reaches the file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(s.file())
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn the_outbox_records_an_envelope_use_before_it_counts() {
    // L0-WP01t: the outbox validator takes hic.envelope_used (auto_within_budget), so a use
    // through the real outbox is recorded and counted once. Read back through the chain-verified
    // records().
    let (dir, kr) = (tmp("env-used-outbox"), Arc::new(MemKeyring::default()));
    let (s, id) = granted(&dir, &kr, None, 3);
    let outbox = HicOutbox::new(tmp("env-used-outbox-dir"));
    let caps = SpendCaps::default();
    s.consume(&req("s1", 1), &id, &caps, NOW + 1, &outbox)
        .expect("a recorded use");
    assert_eq!(s.envelope_for("s1", NOW + 2).map(|e| e.ops_used), Some(1));
    let kinds: Vec<(String, String)> = outbox
        .records()
        .expect("the chain verifies")
        .into_iter()
        .map(|r| (r.event.kind, r.event.decision))
        .collect();
    assert_eq!(
        kinds,
        [(KIND_USED.to_string(), "auto_within_budget".to_string())]
    );
}

fn gen_of(kr: &MemKeyring) -> Option<String> {
    kr.map
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(GEN_ACCOUNT)
        .cloned()
}

#[test]
fn an_older_sealed_file_does_not_bring_back_a_revoked_envelope_or_a_spent_budget() {
    let (dir, kr) = (tmp("env-rollback"), Arc::new(MemKeyring::default()));
    let (s, id) = granted(&dir, &kr, None, 50);
    let old = std::fs::read(s.file()).expect("read");
    s.revoke(&id, NOW + 1, &Rec::default()).expect("revoke");
    // A backup or a copy put back verifies under the same key, but it is not the latest state.
    std::fs::write(s.file(), &old).expect("put the old file back");
    assert!(s.envelope_for("s1", NOW + 2).is_none());
    assert!(s.list(NOW + 2).is_err());
    assert!(matches!(
        engine(&dir, &kr).decide(&req("s1", 1), NOW + 2),
        Decision::Ask { .. }
    ));
    // The same for a budget: putting back the file from before a use does not refund it.
    let (dir, kr) = (tmp("env-rollback-use"), Arc::new(MemKeyring::default()));
    let (s, id) = granted(&dir, &kr, None, 2);
    let fresh = std::fs::read(s.file()).expect("read");
    let caps = SpendCaps::default();
    for at in [NOW + 1, NOW + 2] {
        s.consume(&req("s1", 1), &id, &caps, at, &Rec::default())
            .expect("use");
    }
    std::fs::write(s.file(), &fresh).expect("put the unused file back");
    assert!(s.envelope_for("s1", NOW + 3).is_none());
    assert!(s
        .consume(&req("s1", 1), &id, &caps, NOW + 3, &Rec::default())
        .is_err());
}

/// Snapshots the file and the committed generation when the record is written (what a crash at
/// that moment leaves on disk and in the keyring).
struct Snapshot {
    file: PathBuf,
    kr: Arc<MemKeyring>,
    taken: Mutex<Option<(Vec<u8>, Option<String>)>>,
}

impl ChangeRecorder for Snapshot {
    fn record(&self, _: HicEvent, _: u64) -> Result<(), String> {
        let bytes = std::fs::read(&self.file).map_err(|e| e.to_string())?;
        *self.taken.lock().unwrap_or_else(|e| e.into_inner()) = Some((bytes, gen_of(&self.kr)));
        Ok(())
    }
}

#[test]
fn a_grant_interrupted_before_its_record_is_never_in_force() {
    let (dir, kr) = (tmp("env-crash"), Arc::new(MemKeyring::default()));
    let (s, old_id) = granted(&dir, &kr, Some("s1"), 5);
    let snap = Snapshot {
        file: s.file(),
        kr: kr.clone(),
        taken: Mutex::new(None),
    };
    let new = s
        .grant(&terms(9), Some("s1"), &grants(), 0, NOW + 1, &snap)
        .expect("grant");
    assert_eq!(s.envelope_for("s1", NOW + 2).map(|e| e.id), Some(new.id));
    // Crash at the record: put that state back (file and committed generation) and restart.
    let (bytes, generation) = snap
        .taken
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .expect("snapshot");
    std::fs::write(s.file(), bytes).expect("write");
    kr.set(GEN_ACCOUNT, &generation.expect("generation"))
        .expect("set");
    let restarted = EnvelopeStore::open(&dir, kr.clone());
    // The unrecorded grant is not in force and not listed; the envelope it would replace still is.
    assert_eq!(
        restarted.envelope_for("s1", NOW + 2).map(|e| e.id),
        Some(old_id.clone())
    );
    assert_eq!(restarted.list(NOW + 2).expect("list").len(), 1);
    // The next write drops the pending entry.
    let again = restarted
        .grant(
            &terms(3),
            Some("s1"),
            &grants(),
            0,
            NOW + 3,
            &Rec::default(),
        )
        .expect("grant");
    let ids: Vec<String> = restarted
        .list(NOW + 4)
        .expect("list")
        .into_iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(ids, vec![again.id]);
}

#[test]
fn a_generation_the_keyring_cannot_commit_grants_nothing() {
    let (dir, kr) = (tmp("env-gen-down"), Arc::new(MemKeyring::default()));
    let s = EnvelopeStore::open(&dir, kr.clone());
    *kr.fail_set_account
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(GEN_ACCOUNT.to_string());
    assert!(s
        .grant(&terms(3), None, &grants(), 0, NOW, &Rec::default())
        .is_err());
    assert!(s.envelope_for("s1", NOW + 1).is_none());
    *kr.fail_set_account
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    s.grant(&terms(3), None, &grants(), 0, NOW + 2, &Rec::default())
        .expect("grant once the keyring works");
    assert_eq!(s.list(NOW + 3).expect("list").len(), 1);
}

/// A keyring whose first read of a missing entry is slow, so two first opens overlap.
#[derive(Default)]
struct SlowFirstOpen(MemKeyring);

impl AiKeyring for SlowFirstOpen {
    fn get(&self, account: &str) -> Result<Option<String>, AiError> {
        let v = self.0.get(account)?;
        if v.is_none() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Ok(v)
    }
    fn set(&self, account: &str, value: &str) -> Result<(), AiError> {
        self.0.set(account, value)
    }
    fn delete(&self, account: &str) -> Result<(), AiError> {
        self.0.delete(account)
    }
}

#[test]
fn concurrent_first_opens_agree_on_one_key() {
    let dir = tmp("env-first-open");
    let kr: Arc<dyn AiKeyring> = Arc::new(SlowFirstOpen::default());
    let stores: Vec<EnvelopeStore> = (0..4)
        .map(|_| {
            let (dir, kr) = (dir.clone(), kr.clone());
            std::thread::spawn(move || EnvelopeStore::open(dir, kr))
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().expect("open"))
        .collect();
    stores[0]
        .grant(&terms(3), None, &grants(), 0, NOW, &Rec::default())
        .expect("grant");
    for s in stores
        .iter()
        .chain([&EnvelopeStore::open(&dir, kr.clone())])
    {
        assert!(s.envelope_for("s1", NOW + 1).is_some());
    }
}

thread_local! {
    /// Writes left before `write_then_fail` starts failing (per test thread).
    static WRITES_LEFT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The first `WRITES_LEFT` writes go to disk; every later one fails (a disk that fills up between
/// a change and its rollback).
fn write_then_fail(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if WRITES_LEFT.with(|n| n.replace(n.get().saturating_sub(1))) == 0 {
        return fail_write(file, bytes);
    }
    std::fs::write(file, bytes)
}

/// #1155 N3: the rollback (`put_back`) fails too. A use whose record and rollback both fail stays
/// counted (the safe direction): the budget never comes back and nothing is widened.
#[test]
fn a_use_whose_record_and_rollback_both_fail_stays_counted() {
    let (dir, kr) = (tmp("env-n3-use"), Arc::new(MemKeyring::default()));
    let (_, id) = granted(&dir, &kr, Some("s1"), 2);
    WRITES_LEFT.with(|n| n.set(1));
    let s = EnvelopeStore::open(&dir, kr.clone()).with_write(write_then_fail);
    let failing = Rec {
        fail: true,
        ..Rec::default()
    };
    let caps = SpendCaps::default();
    let err = s
        .consume(&req("s1", 100), &id, &caps, NOW + 1, &failing)
        .expect_err("a use that cannot be recorded is refused");
    assert!(err.contains("or undone"), "{err}");
    // Restart: the use is still counted, so one operation is left, not two.
    let fresh = EnvelopeStore::open(&dir, kr.clone());
    let e = fresh.envelope_for("s1", NOW + 2).expect("envelope");
    assert_eq!((e.ops_used, e.wall_used_ms), (1, 100));
    assert_eq!(
        fresh.consume(&req("s1", 1), &id, &caps, NOW + 3, &Rec::default()),
        Ok(0)
    );
    assert!(fresh
        .consume(&req("s1", 1), &id, &caps, NOW + 4, &Rec::default())
        .is_err());
}

/// #1155 N3: a grant whose record and rollback both fail leaves only its pending entry, which is
/// never in force; the envelope it would have replaced stays the one in force.
#[test]
fn a_grant_whose_record_and_rollback_both_fail_is_never_in_force() {
    let (dir, kr) = (tmp("env-n3-grant"), Arc::new(MemKeyring::default()));
    let (_, old_id) = granted(&dir, &kr, Some("s1"), 5);
    WRITES_LEFT.with(|n| n.set(1));
    let s = EnvelopeStore::open(&dir, kr.clone()).with_write(write_then_fail);
    let failing = Rec {
        fail: true,
        ..Rec::default()
    };
    let err = s
        .grant(&terms(9), Some("s1"), &grants(), 0, NOW + 1, &failing)
        .expect_err("an unrecorded grant is refused");
    assert!(err.contains("never in force"), "{err}");
    let fresh = EnvelopeStore::open(&dir, kr.clone());
    let live = fresh.list(NOW + 2).expect("list");
    assert_eq!(
        live.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
        vec![old_id.clone()]
    );
    let e = fresh.envelope_for("s1", NOW + 2).expect("envelope");
    assert_eq!((e.id, e.max_ops), (old_id, 5));
}

#[test]
fn a_grant_under_a_chosen_id_keeps_it_and_refuses_a_malformed_or_used_one() {
    // 0.6.3 AI-5: an approved plan's record names its envelope before the grant.
    let d = tmp("grant-as");
    let kr = Arc::new(MemKeyring::default());
    let s = EnvelopeStore::open(&d, kr);
    let id = new_envelope_id();
    let rec = Rec::default();
    let e = s
        .grant_as(&id, &terms(3), None, &grants(), 0, NOW, &rec)
        .expect("grant");
    assert_eq!(e.id, id);
    assert!(rec.events.lock().expect("lock")[0].subject.contains(&id));
    for bad in [
        "",
        "env-",
        "env-0123456789abcdef0123456",
        "env-0123456789abcdef012345678",
        "env-0123456789ABCDEF01234567",
        "xyz-0123456789abcdef01234567",
        "env-0123456789abcdef0123456g",
    ] {
        let none = Rec::default();
        assert!(
            s.grant_as(bad, &terms(3), Some("s2"), &grants(), 0, NOW, &none)
                .is_err(),
            "{bad:?}"
        );
        assert!(none.kinds().is_empty(), "{bad:?}");
    }
    // The id in force cannot be granted again, for another session either.
    let again = Rec::default();
    assert!(s
        .grant_as(&id, &terms(3), Some("s2"), &grants(), 0, NOW, &again)
        .is_err());
    assert!(again.kinds().is_empty());
    assert_eq!(s.list(NOW).expect("list").len(), 1);
}

// --- 0.6.3 #1887 (hardening): the engine's store source requires the sandbox for a command. ---
// 0.6.4 (owner A1, ADR-2026-12-19-agent-runs-ordinary-commands): unless the envelope's rule is the
// safe-commands rule and Core checked the command in an untainted session (renamed from
// `a_command_outside_the_sandbox_asks_under_every_stored_envelope`, which is no longer every one).

#[test]
fn a_command_outside_the_sandbox_asks_unless_the_safe_rule_and_cores_check_let_it_run() {
    let (dir, kr) = (tmp("env-shell-sandbox"), Arc::new(MemKeyring::default()));
    let (s, _) = granted(&dir, &kr, Some("s1"), 3);
    let eng = engine(&dir, &kr);
    let mut bare = req("s1", 1);
    bare.in_sandbox = false;
    match eng.decide(&bare, NOW + 1) {
        Decision::Ask { route, reason, .. } => {
            assert_eq!(route, ApprovalRoute::ControlDecision);
            assert!(reason.contains("sandbox"), "{reason}");
        }
        d => panic!("an unsandboxed command must ask: {d:?}"),
    }
    // Nothing was counted for it.
    assert_eq!(s.envelope_for("s1", NOW + 2).expect("live").ops_used, 0);
    // The same command inside the sandbox runs and is counted.
    assert!(matches!(
        eng.decide(&req("s1", 1), NOW + 3),
        Decision::Allow { .. }
    ));
    assert_eq!(s.envelope_for("s1", NOW + 4).expect("live").ops_used, 1);
    // A file write needs no sandbox (the envelope's folder bounds it).
    let mut write = req("s1", 1);
    write.class = ActionClass::FsWrite;
    write.scope.path = Some(PathBuf::from(format!("{WORK}/lemon/a.rs")));
    write.in_sandbox = false;
    assert!(matches!(
        eng.decide(&write, NOW + 5),
        Decision::Allow { .. }
    ));
}

#[test]
fn shell_needs_sandbox_is_only_about_commands() {
    use super::envelope::TaintRule;
    let strict = TaintRule::Strict;
    let mut r = req("s1", 1);
    assert!(shell_needs_sandbox(&r, strict).is_ok());
    r.in_sandbox = false;
    assert!(shell_needs_sandbox(&r, strict).is_err());
    for class in [
        ActionClass::FsWrite,
        ActionClass::FsDelete,
        ActionClass::GitLocal,
    ] {
        r.class = class;
        assert!(shell_needs_sandbox(&r, strict).is_ok(), "{class:?}");
    }
}

/// 0.6.4 (owner A1): outside the sandbox, only the safe-commands rule, only a command Core
/// checked, only before untrusted content.
#[test]
fn only_the_safe_rule_runs_a_checked_command_outside_the_sandbox() {
    use super::envelope::TaintRule;
    let mut r = req("s1", 1);
    r.in_sandbox = false;
    r.command_checked = true;
    assert!(shell_needs_sandbox(&r, TaintRule::SafeCommands).is_ok());
    for rule in [
        TaintRule::Strict,
        TaintRule::LocalUndoable {
            shell_unsandboxed: false,
        },
        TaintRule::LocalUndoable {
            shell_unsandboxed: true,
        },
        TaintRule::Waived,
    ] {
        let e = shell_needs_sandbox(&r, rule).unwrap_err();
        assert!(e.contains("sandbox"), "{rule:?}: {e}");
    }
    let mut unchecked = r.clone();
    unchecked.command_checked = false;
    assert!(shell_needs_sandbox(&unchecked, TaintRule::SafeCommands).is_err());
    let mut tainted = r.clone();
    tainted.tainted = true;
    assert!(shell_needs_sandbox(&tainted, TaintRule::SafeCommands).is_err());
}

#[test]
fn a_checked_command_runs_and_is_counted_under_a_stored_safe_envelope() {
    use super::envelope::TaintRule;
    let (dir, kr) = (tmp("env-safe-cmd"), Arc::new(MemKeyring::default()));
    let s = granted_with(&dir, &kr, TaintRule::SafeCommands);
    let eng = engine(&dir, &kr);
    let mut cmd = req("s1", 1);
    cmd.in_sandbox = false;
    cmd.command_checked = true;
    assert!(matches!(eng.decide(&cmd, NOW + 1), Decision::Allow { .. }));
    assert_eq!(s.envelope_for("s1", NOW + 2).expect("live").ops_used, 1);
    // Not checked: it asks and nothing is counted.
    let mut bare = cmd.clone();
    bare.command_checked = false;
    assert!(matches!(eng.decide(&bare, NOW + 3), Decision::Ask { .. }));
    assert_eq!(s.envelope_for("s1", NOW + 4).expect("live").ops_used, 1);
}

// --- 0.6.4 (owner C1): the default envelope covers an ACP session working inside its folder. ---

#[test]
fn the_default_envelope_covers_a_session_only_when_its_folder_is_inside() {
    let (dir, kr) = (tmp("env-workdir"), Arc::new(MemKeyring::default()));
    let (s, id) = granted(&dir, &kr, None, 3);
    let inside = PathBuf::from(format!("{WORK}/lemon/app"));
    let outside = PathBuf::from(format!("{WORK}/lime"));
    assert_eq!(
        s.envelope_for_workdir("codex:a", Some(&inside), NOW + 1)
            .expect("covered")
            .id,
        id
    );
    assert!(s
        .envelope_for_workdir("codex:a", Some(&outside), NOW + 1)
        .is_none());
    assert!(s.envelope_for_workdir("codex:a", None, NOW + 1).is_none());
    // A session's own envelope wins wherever it works.
    let own = s
        .grant(
            &terms(3),
            Some("codex:a"),
            &grants(),
            0,
            NOW,
            &Rec::default(),
        )
        .expect("own");
    assert_eq!(
        s.envelope_for_workdir("codex:a", Some(&outside), NOW + 1)
            .expect("own")
            .id,
        own.id
    );
}

// --- 0.6.3 #1889: the untrusted-content rule is stored and sealed with the envelope. ---

fn granted_with(
    dir: &Path,
    kr: &Arc<MemKeyring>,
    taint: super::envelope::TaintRule,
) -> EnvelopeStore {
    let s = EnvelopeStore::open(dir, kr.clone());
    s.grant_with_taint(
        &new_envelope_id(),
        &terms(3),
        taint,
        Some("s1"),
        &grants(),
        0,
        NOW,
        &Rec::default(),
    )
    .expect("grant");
    s
}

#[test]
fn each_untrusted_content_rule_is_restored_exactly() {
    use super::envelope::TaintRule;
    for rule in [
        TaintRule::Strict,
        TaintRule::LocalUndoable {
            shell_unsandboxed: false,
        },
        TaintRule::LocalUndoable {
            shell_unsandboxed: true,
        },
        TaintRule::SafeCommands,
        TaintRule::Waived,
    ] {
        let (dir, kr) = (tmp("env-taint"), Arc::new(MemKeyring::default()));
        let s = granted_with(&dir, &kr, rule);
        assert_eq!(s.envelope_for("s1", NOW + 1).expect("live").taint, rule);
        // A store opened again (the app restarted) reads the same rule.
        let again = EnvelopeStore::open(&dir, kr.clone());
        assert_eq!(again.envelope_for("s1", NOW + 1).expect("live").taint, rule);
    }
}

#[test]
fn a_strict_envelope_is_saved_as_before_and_an_old_file_reads_strict() {
    let (dir, kr) = (tmp("env-taint-old"), Arc::new(MemKeyring::default()));
    let (s, _) = granted(&dir, &kr, Some("s1"), 3);
    let raw = std::fs::read_to_string(s.file()).expect("read");
    assert!(
        !raw.contains("taint"),
        "a strict envelope adds no field: {raw}"
    );
    assert_eq!(
        s.envelope_for("s1", NOW + 1).expect("live").taint,
        super::envelope::TaintRule::Strict
    );
}

#[test]
fn an_edited_rule_breaks_the_seal() {
    use super::envelope::TaintRule;
    let (dir, kr) = (tmp("env-taint-edit"), Arc::new(MemKeyring::default()));
    let s = granted_with(
        &dir,
        &kr,
        TaintRule::LocalUndoable {
            shell_unsandboxed: false,
        },
    );
    let raw = std::fs::read_to_string(s.file()).expect("read");
    assert!(raw.contains(r#"\"taint\":\"local_undoable\""#), "{raw}");
    std::fs::write(
        s.file(),
        raw.replace(r#"\"taint\":\"local_undoable\""#, r#"\"taint\":\"waived\""#),
    )
    .expect("edit");
    assert!(s.envelope_for("s1", NOW + 1).is_none());
    // Adding a rule to a strict envelope breaks it too.
    let (dir2, kr2) = (tmp("env-taint-add"), Arc::new(MemKeyring::default()));
    let (s2, _) = granted(&dir2, &kr2, Some("s1"), 3);
    let raw2 = std::fs::read_to_string(s2.file()).expect("read");
    std::fs::write(
        s2.file(),
        raw2.replace(
            r#"\"faucet\":false"#,
            r#"\"faucet\":false,\"taint\":\"waived\""#,
        ),
    )
    .expect("edit");
    assert!(s2.envelope_for("s1", NOW + 1).is_none());
}

#[test]
fn the_engine_uses_the_stored_rule_for_a_tainted_session() {
    use super::envelope::TaintRule;
    let (dir, kr) = (tmp("env-taint-engine"), Arc::new(MemKeyring::default()));
    granted_with(
        &dir,
        &kr,
        TaintRule::LocalUndoable {
            shell_unsandboxed: false,
        },
    );
    let e = engine(&dir, &kr);
    let mut write = req("s1", 1);
    write.class = ActionClass::FsWrite;
    write.scope.path = Some(PathBuf::from(format!("{WORK}/lemon/a.rs")));
    write.tainted = true;
    assert!(
        matches!(e.decide(&write, NOW + 1), Decision::Allow { .. }),
        "a local undoable write runs after untrusted content"
    );
    let mut shell = req("s1", 1);
    shell.in_sandbox = false;
    shell.tainted = true;
    assert!(
        matches!(e.decide(&shell, NOW + 2), Decision::Ask { .. }),
        "a command outside the sandbox asks after untrusted content"
    );
    // The strict rule (every envelope before #1889) asks for both.
    let (dir2, kr2) = (
        tmp("env-taint-engine-strict"),
        Arc::new(MemKeyring::default()),
    );
    granted(&dir2, &kr2, Some("s1"), 3);
    let e2 = engine(&dir2, &kr2);
    assert!(matches!(e2.decide(&write, NOW + 1), Decision::Ask { .. }));
}
