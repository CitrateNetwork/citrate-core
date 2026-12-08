//! L9-WP14 characterization: a golden of the FL work-settings store (`fl_work`, its own private
//! copy of the v1 envelope: ML-KEM-768 + HKDF-SHA256 + AES-256-GCM, magic `CITRFLW\0`, HKDF info
//! `citrate.core.fl-work.kek.v1`, keyring record `FLW1`). The fixture under
//! `fixtures/pqc/fl-work-v1/` was written once by the shipped store (a one-shot writer on #1259 at
//! e0a25cb3, removed here because the v1 writer it called no longer exists) and is only ever read here, through the store's public API. When `fl_work` moves onto
//! `pqc_seal`, these tests must keep passing unchanged.
//!
//! The key record in the fixture is a test key minted for the fixture; it protects nothing else.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::custody::{CustodyError, Keyring};
use crate::fl_work::{Hours, WorkStore, WorkerTerms, KEY_ACCOUNT};

#[derive(Default)]
struct FixtureKeyring {
    store: Mutex<HashMap<String, Vec<u8>>>,
}

impl Keyring for FixtureKeyring {
    fn get(&self, account: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.store.lock().expect("lock").get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> Result<(), CustodyError> {
        self.store
            .lock()
            .expect("lock")
            .insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), CustodyError> {
        self.store.lock().expect("lock").remove(account);
        Ok(())
    }
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/pqc/fl-work-v1")
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("l9-golden-flw-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

fn unhex(s: &str) -> Vec<u8> {
    let s = s.trim();
    assert!(s.len().is_multiple_of(2), "odd hex length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}

fn golden_terms() -> WorkerTerms {
    WorkerTerms {
        // Written by 0.5.x as a plain string; the field is now optional and the old record
        // still opens (serde default for the fields added since: level, idle_only,
        // max_hours_per_day).
        floor_salt_per_unit: Some("1.25".into()),
        hours: Hours::Window {
            start: "22:30".into(),
            end: "06:45".into(),
        },
        weekdays_only: true,
        mains_only: false,
        data_classes: vec!["support-tickets".into(), "docs".into()],
        level: None,
        idle_only: false,
        max_hours_per_day: None,
    }
}

/// A store over a fresh folder holding a copy of the fixture's `terms.sealed` and a keyring
/// holding the fixture's key record.
fn store_with_fixture(tag: &str) -> (PathBuf, FixtureKeyring) {
    let dir = tmp(tag);
    let sealed = std::fs::read(fixture_dir().join("terms.sealed"))
        .expect("read fixtures/pqc/fl-work-v1/terms.sealed");
    std::fs::write(dir.join("terms.sealed"), sealed).expect("copy sealed file");
    let kr = FixtureKeyring::default();
    let record = std::fs::read_to_string(fixture_dir().join("keyring-record.hex"))
        .expect("read fixtures/pqc/fl-work-v1/keyring-record.hex");
    kr.set(KEY_ACCOUNT, &unhex(&record)).expect("keyring");
    (dir, kr)
}

#[test]
fn golden_fl_work_v1_opens() {
    let (dir, kr) = store_with_fixture("open");
    let got = WorkStore::new(&dir, &kr)
        .terms()
        .expect("the v1 golden opens");
    assert_eq!(got, Some(golden_terms()));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The v1 header and key record the migration must recognise.
#[test]
fn golden_fl_work_v1_header_and_record() {
    let b = std::fs::read(fixture_dir().join("terms.sealed")).expect("sealed");
    assert_eq!(&b[..8], b"CITRFLW\0", "fl-work magic");
    assert_eq!(b[8], 1, "format version 1");
    assert_eq!(&b[9..13], &1u32.to_be_bytes(), "key generation 1");
    assert_eq!(
        &b[13..17],
        &1088u32.to_be_bytes(),
        "ML-KEM-768 ciphertext part"
    );
    let record =
        unhex(&std::fs::read_to_string(fixture_dir().join("keyring-record.hex")).expect("record"));
    assert_eq!(&record[..4], b"FLW1");
    assert_eq!(
        record.len(),
        4 + 4 + 64,
        "generation and one 64-byte ML-KEM-768 seed"
    );
}

#[test]
fn golden_fl_work_v1_any_changed_byte_does_not_open() {
    let b = std::fs::read(fixture_dir().join("terms.sealed")).expect("sealed");
    for at in [0, 8, 9, 13, 17, 600, b.len() - 40, b.len() - 1] {
        let (dir, kr) = store_with_fixture(&format!("tamper{at}"));
        let mut t = b.clone();
        t[at] ^= 1;
        std::fs::write(dir.join("terms.sealed"), &t).expect("write");
        assert!(WorkStore::new(&dir, &kr).terms().is_err(), "byte {at}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The v1 fixture was written once (2026-11-30) by the shipped `fl_work.rs`, whose private v1
/// envelope this change removes (fixture README). It cannot be regenerated: the store now writes
/// only version 2, so a fresh save of the same terms under a fresh key is CPE-1 and differs from
/// the committed bytes. This keeps the "never regenerate" rule true by construction instead of an
/// ignored writer.
#[test]
fn fl_work_v1_golden_cannot_be_regenerated_by_the_current_store() {
    let dir = tmp("regen");
    let kr = FixtureKeyring::default();
    WorkStore::new(&dir, &kr)
        .save_terms(golden_terms(), 1_764_400_000_000)
        .expect("save");
    let fresh = std::fs::read(dir.join("terms.sealed")).expect("sealed file");
    let golden = std::fs::read(fixture_dir().join("terms.sealed")).expect("golden");
    assert_eq!(&fresh[..8], b"CITRFLW\0");
    assert_eq!(fresh[8], 2, "the current store writes version 2 only");
    assert_eq!(golden[8], 1, "the committed golden is version 1");
    assert_ne!(fresh, golden);
    let record = kr.get(KEY_ACCOUNT).expect("get").expect("key minted");
    assert_eq!(
        record.len(),
        unhex(
            std::fs::read_to_string(fixture_dir().join("keyring-record.hex"))
                .expect("record")
                .trim()
        )
        .len(),
        "the FLW1 record format is unchanged"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// L9-WP14 (3/4): the next save moves the golden v1 file to version 2 (CPE-1), the key record
/// is unchanged, and the saved terms read back.
#[test]
fn golden_fl_work_v1_rewritten_as_v2_on_next_write() {
    let (dir, kr) = store_with_fixture("rewrite");
    let record_before = kr.get(KEY_ACCOUNT).expect("get").expect("record");
    let store = WorkStore::new(&dir, &kr);
    let mut t = golden_terms();
    t.floor_salt_per_unit = Some("1.50".into());
    store
        .save_terms(t.clone(), 1_764_500_000_000)
        .expect("save");
    let b = std::fs::read(dir.join("terms.sealed")).expect("rewritten file");
    assert_eq!(&b[..8], b"CITRFLW\0");
    assert_eq!(b[8], 2, "rewritten as format version 2");
    assert_eq!(&b[13..17], b"CPE1");
    assert_eq!(store.terms().expect("opens"), Some(t));
    assert_eq!(
        kr.get(KEY_ACCOUNT).expect("get").expect("record"),
        record_before,
        "the FLW1 key record is unchanged"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
