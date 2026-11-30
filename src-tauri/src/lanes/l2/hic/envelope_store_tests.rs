//! L2-WP05 part 2: the sealed envelope store (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP05 RED list:
//! `edited_file_fails_closed_to_no_envelope`, `revoke_is_immediate`; the write-ahead use and
//! exhaustion tests come with the use, next part).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::envelope::{EnvelopeTerms, GrantedRoot};
use super::envelope_store::*;
use super::store::ChangeRecorder;
use super::store_tests::tmp;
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
    kr: &MemKeyring,
    session: Option<&str>,
    max_ops: u32,
) -> (EnvelopeStore, String) {
    let s = EnvelopeStore::open(dir, kr);
    let e = s
        .grant(&terms(max_ops), session, &grants(), 0, NOW, &Rec::default())
        .expect("grant");
    (s, e.id)
}

#[test]
fn edited_file_fails_closed_to_no_envelope() {
    let (dir, kr) = (tmp("env-edit"), MemKeyring::default());
    let (s, _) = granted(&dir, &kr, Some("s1"), 3);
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
    // An unsealed document is not trusted either.
    let plain = r#"{"version":1,"envelopes":[]}"#;
    std::fs::write(s.file(), plain).expect("write");
    assert!(s.list(NOW + 1).is_err());
    // Nor is a good file whose key is gone from the keyring.
    std::fs::write(s.file(), &raw).expect("restore");
    assert!(s.envelope_for("s1", NOW + 1).is_some());
    assert!(EnvelopeStore::open(&dir, &MemKeyring::default())
        .envelope_for("s1", NOW + 1)
        .is_none());
    // A keyring that cannot be read holds nothing and grants nothing.
    let down = EnvelopeStore::open(&dir, &MemKeyring::failing());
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
    let (dir, kr) = (tmp("env-rv"), MemKeyring::default());
    let (s, id) = granted(&dir, &kr, None, 50);
    assert!(s.envelope_for("s1", NOW + 1).is_some());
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
    assert!(s.revoke(&id, NOW + 3, &Rec::default()).is_err());
    let (_, id) = granted(&dir, &kr, Some("s1"), 5);
    let rec = Rec::default();
    let (left, err) = s.revoke(&id, NOW + 4, &rec).expect("revoke");
    assert!(left.is_empty() && err.is_none());
    assert_eq!(rec.kinds(), vec![KIND_REVOKED]);
}

#[test]
fn a_session_envelope_wins_and_a_new_grant_replaces_the_old() {
    let (dir, kr) = (tmp("env-sess"), MemKeyring::default());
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
    let (dir, kr) = (tmp("env-bad"), MemKeyring::default());
    let s = EnvelopeStore::open(&dir, &kr);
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
    let (dir, kr) = (tmp("env-outbox"), MemKeyring::default());
    let s = EnvelopeStore::open(&dir, &kr);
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
    let (dir, kr) = (tmp("env-mode"), MemKeyring::default());
    let (s, _) = granted(&dir, &kr, None, 3);
    let key = kr
        .map
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(MAC_ACCOUNT)
        .cloned();
    assert_eq!(key.map(|k| k.len()), Some(64));
    let raw = std::fs::read_to_string(s.file()).expect("read");
    assert!(
        !raw.contains(&kr.values()[0]),
        "the key never reaches the file"
    );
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
