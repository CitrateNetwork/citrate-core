//! L9-WP14 characterization: golden files of the at-rest seal formats Core ships today, so the
//! X-Wing (CPE-1) migration in `pqc_seal` is proven to read every one of them byte for byte.
//!
//! This file covers the group chat history store (`lanes::l4::groups_history`, L4-WP03a, D16):
//! v1 envelope of `hermes_history::seal_in` (ML-KEM-768 + HKDF-SHA256 + AES-256-GCM) under the
//! store's own domain (magic `CITRGHS\0`, HKDF info `citrate.core.groups-history.kek.v1`,
//! keyring account `groups-history-key-v1`). The fixture under `fixtures/pqc/groups-history-v1/`
//! was written once by the shipped store (`write_groups_history_v1_golden`, ignored) and is only
//! ever read here, through the store's public API. When `pqc_seal` replaces the envelope, these
//! tests must keep passing unchanged: that is the "every existing sealed file still opens" rule.
//!
//! The key record in the fixture is a test key minted for the fixture; it protects nothing else.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::custody::{CustodyError, Keyring};
use crate::lanes::l4::groups_history::{GroupsHistoryStore, HistoryMsg, KEY_ACCOUNT};

const GROUP: &str = "c9a1f00d5eed0b0e6a7a11ce0f0fa11d5ea1ed0ff1ce0b1e55ed0dea1bead0c5";
const OTHER_GROUP: &str = "0000000000000000000000000000000000000000000000000000000000000001";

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
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/pqc/groups-history-v1")
}

fn sealed_name(group: &str) -> String {
    format!("g-{group}.sealed")
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("l9-golden-{tag}-{}", std::process::id()));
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

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The fixture's messages: ids, unicode, a missing and a present `sentAt`, equal timestamps.
fn golden_messages() -> Vec<HistoryMsg> {
    vec![
        HistoryMsg {
            id: "m-0001".into(),
            sender: "alice".into(),
            body: "groups-history v1 golden: the first message".into(),
            ts: 1_764_400_000_000,
            sent_at: Some(1_764_400_000_000),
            received_at: 1_764_400_000_250,
        },
        HistoryMsg {
            id: "m-0002".into(),
            sender: "bob".into(),
            body: "second, with unicode: \u{00e9}\u{00e8} \u{4e2d}\u{6587} \u{1f34a}".into(),
            ts: 1_764_400_001_000,
            sent_at: None,
            received_at: 1_764_400_001_000,
        },
        HistoryMsg {
            id: "m-0003".into(),
            sender: "alice".into(),
            body: "third, same ts as the second".into(),
            ts: 1_764_400_001_000,
            sent_at: Some(1_764_400_000_990),
            received_at: 1_764_400_001_010,
        },
    ]
}

/// A store over a fresh folder holding a copy of the fixture file (under `name`) and a keyring
/// holding the fixture's key record.
fn store_with_fixture(tag: &str, name: &str, bytes: &[u8]) -> (PathBuf, FixtureKeyring) {
    let dir = tmp(tag);
    std::fs::write(dir.join(name), bytes).expect("copy sealed file");
    let kr = FixtureKeyring::default();
    let record = std::fs::read_to_string(fixture_dir().join("keyring-record.hex"))
        .expect("read fixtures/pqc/groups-history-v1/keyring-record.hex");
    kr.set(KEY_ACCOUNT, &unhex(&record)).expect("keyring");
    (dir, kr)
}

fn sealed_bytes() -> Vec<u8> {
    std::fs::read(fixture_dir().join(sealed_name(GROUP)))
        .expect("read the groups-history v1 golden sealed file")
}

#[test]
fn golden_groups_history_v1_opens() {
    let (dir, kr) = store_with_fixture("open", &sealed_name(GROUP), &sealed_bytes());
    let page = GroupsHistoryStore::new(&dir, &kr)
        .load(GROUP, None, 500)
        .expect("the v1 golden file opens");
    assert_eq!(page.messages, golden_messages());
    assert!(!page.more);
    let _ = std::fs::remove_dir_all(&dir);
}

/// L9-WP14: the next write moves the golden v1 file to version 2 (CPE-1), and every message
/// (the golden ones and the new one) still loads.
#[test]
fn golden_groups_history_v1_rewritten_as_v2_on_next_write() {
    let (dir, kr) = store_with_fixture("rewrite", &sealed_name(GROUP), &sealed_bytes());
    let store = GroupsHistoryStore::new(&dir, &kr);
    let new = HistoryMsg {
        id: "m-v2-0001".into(),
        sender: "carol".into(),
        body: "written after the upgrade".into(),
        ts: 1_764_500_000_000,
        sent_at: None,
        received_at: 1_764_500_000_000,
    };
    store.append(GROUP, vec![new.clone()]).expect("append");
    let b = std::fs::read(dir.join(sealed_name(GROUP))).expect("read rewritten file");
    assert_eq!(&b[..8], b"CITRGHS\0");
    assert_eq!(b[8], 2, "rewritten as format version 2");
    assert_eq!(&b[13..17], b"CPE1");
    let page = store
        .load(GROUP, None, 500)
        .expect("the rewritten file opens");
    let mut want = golden_messages();
    want.push(new);
    assert_eq!(page.messages, want);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The v1 header the migration must recognise: magic, format version 1, key generation 1.
#[test]
fn golden_groups_history_v1_header_is_the_v1_envelope() {
    let b = sealed_bytes();
    assert_eq!(&b[..8], b"CITRGHS\0", "groups-history domain magic");
    assert_eq!(b[8], 1, "envelope format version 1");
    assert_eq!(&b[9..13], &1u32.to_be_bytes(), "key generation 1");
    let record =
        unhex(&std::fs::read_to_string(fixture_dir().join("keyring-record.hex")).expect("record"));
    assert_eq!(&record[..4], b"HHK1", "keyring record magic");
    assert_eq!(
        record.len(),
        4 + 4 + 64 + 1,
        "one key generation, no previous key"
    );
}

/// The v1 layout: a 13-byte header (magic, version, key generation), then three parts, each a
/// 4-byte big-endian length and its bytes: KEM ciphertext, wrapped DEK (nonce, DEK, tag),
/// payload (nonce, ciphertext, tag). Returns each part's (start, len) after its length prefix.
fn v1_parts(b: &[u8]) -> Vec<(usize, usize)> {
    let mut i = 13;
    let mut parts = Vec::new();
    while i < b.len() {
        let n = u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
        parts.push((i + 4, n));
        i += 4 + n;
    }
    assert_eq!(i, b.len(), "parts end exactly at the end of the file");
    parts
}

fn assert_does_not_open(dir: &Path, kr: &FixtureKeyring, group: &str, what: &str) {
    let err = GroupsHistoryStore::new(dir, kr)
        .load(group, None, 500)
        .expect_err(what);
    assert!(
        err.contains("does not open"),
        "{what}: unexpected error {err}"
    );
}

#[test]
fn golden_groups_history_v1_any_changed_byte_does_not_open() {
    let good = sealed_bytes();
    let parts = v1_parts(&good);
    assert_eq!(parts.len(), 3, "KEM ciphertext, wrapped DEK, payload");
    assert_eq!(parts[0].1, 1088, "ML-KEM-768 ciphertext");
    assert_eq!(parts[1].1, 12 + 32 + 16, "wrapped DEK: nonce, DEK, tag");
    let (kem, wrap, pay) = (parts[0], parts[1], parts[2]);
    // Every region the crypto covers: header (AAD), KEM ciphertext, the DEK wrap's nonce, body
    // and tag, the payload's nonce, body and tag.
    let positions = [
        8,                   // format version (header, in the AAD)
        12,                  // key generation (header, in the AAD)
        kem.0,               // KEM ciphertext, first byte
        kem.0 + kem.1 - 1,   // KEM ciphertext, last byte
        wrap.0,              // DEK-wrap nonce
        wrap.0 + 12,         // wrapped DEK
        wrap.0 + wrap.1 - 1, // DEK-wrap tag
        pay.0,               // payload nonce
        pay.0 + 12,          // payload ciphertext, first byte
        pay.0 + pay.1 / 2,   // payload ciphertext, middle
        pay.0 + pay.1 - 1,   // payload tag
    ];
    for i in positions {
        let mut bad = good.clone();
        bad[i] ^= 0x01;
        let (dir, kr) = store_with_fixture("tamper", &sealed_name(GROUP), &bad);
        assert_does_not_open(&dir, &kr, GROUP, &format!("byte {i} changed must not open"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn golden_groups_history_v1_is_bound_to_its_group() {
    let (dir, kr) = store_with_fixture("moved", &sealed_name(OTHER_GROUP), &sealed_bytes());
    assert_does_not_open(
        &dir,
        &kr,
        OTHER_GROUP,
        "a file renamed to another group must not open (AAD binds the group)",
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// One-shot writer for the fixture, run by hand on the build host against the shipped store:
/// `CITRATE_WRITE_SEAL_GOLDEN=1 cargo test -p citrate-core --lib write_groups_history_v1_golden -- --ignored`.
/// Never regenerate: the point of the fixture is that it was written by the v1 code.
#[test]
#[ignore = "writes fixtures/pqc/groups-history-v1 once; never regenerate, #1057"]
fn write_groups_history_v1_golden() {
    assert_eq!(
        std::env::var("CITRATE_WRITE_SEAL_GOLDEN").as_deref(),
        Ok("1"),
        "refusing to overwrite the golden fixture without CITRATE_WRITE_SEAL_GOLDEN=1"
    );
    let dir = tmp("write");
    let kr = FixtureKeyring::default();
    GroupsHistoryStore::new(&dir, &kr)
        .append(GROUP, golden_messages())
        .expect("append");
    let out = fixture_dir();
    std::fs::create_dir_all(&out).expect("fixture dir");
    let sealed = std::fs::read(dir.join(sealed_name(GROUP))).expect("sealed file");
    std::fs::write(out.join(sealed_name(GROUP)), sealed).expect("write sealed");
    let record = kr.get(KEY_ACCOUNT).expect("get").expect("key minted");
    std::fs::write(
        out.join("keyring-record.hex"),
        format!("{}\n", hex(&record)),
    )
    .expect("write record");
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------------ the v2 golden (L9-WP14)
// Written once by the v2 code (`write_groups_history_v2_golden`, ignored), so a later change to
// the X-Wing seed derivation or the v2 framing cannot pass unnoticed: every v2 file already on a
// member's disk must keep opening.

fn v2_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/pqc/groups-history-v2")
}

fn v2_store() -> (PathBuf, FixtureKeyring) {
    let dir = tmp("v2open");
    let name = sealed_name(GROUP);
    std::fs::write(
        dir.join(&name),
        std::fs::read(v2_dir().join(&name)).expect("read the groups-history v2 golden"),
    )
    .expect("copy");
    let kr = FixtureKeyring::default();
    let record = std::fs::read_to_string(v2_dir().join("keyring-record.hex")).expect("record");
    kr.set(KEY_ACCOUNT, &unhex(&record)).expect("keyring");
    (dir, kr)
}

#[test]
fn golden_groups_history_v2_opens() {
    let (dir, kr) = v2_store();
    let page = GroupsHistoryStore::new(&dir, &kr)
        .load(GROUP, None, 500)
        .expect("the v2 golden file opens");
    assert_eq!(page.messages, golden_messages());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn golden_groups_history_v2_header_and_x_wing_key() {
    let b = std::fs::read(v2_dir().join(sealed_name(GROUP))).expect("v2 golden");
    assert_eq!(&b[..8], b"CITRGHS\0");
    assert_eq!(b[8], 2, "envelope format version 2");
    assert_eq!(&b[9..13], &1u32.to_be_bytes(), "key generation 1");
    assert_eq!(&b[13..17], b"CPE1");
    assert_eq!(&b[21..29], b"CITRGHS\0", "CPE-1 domain magic");
    // Known answer: the generation's X-Wing public key derived from the fixture's seed.
    let record = unhex(&std::fs::read_to_string(v2_dir().join("keyring-record.hex")).expect("r"));
    let keys = crate::lanes::l9::pqc_seal::KeySet::decode(&record).expect("HHK1 record");
    use sha2::Digest;
    let got = hex(&sha2::Sha256::digest(keys.cur.xwing_public_key()));
    let want = std::fs::read_to_string(v2_dir().join("x-wing-public-key.sha256")).expect("kat");
    assert_eq!(got, want.trim(), "X-Wing seed derivation changed");
}

/// `CITRATE_WRITE_SEAL_GOLDEN=1 cargo test -p citrate-core --lib write_groups_history_v2_golden -- --ignored`.
#[test]
#[ignore = "writes fixtures/pqc/groups-history-v2 once; never regenerate (fixture made in #1202)"]
fn write_groups_history_v2_golden() {
    assert_eq!(
        std::env::var("CITRATE_WRITE_SEAL_GOLDEN").as_deref(),
        Ok("1"),
        "refusing to overwrite the golden fixture without CITRATE_WRITE_SEAL_GOLDEN=1"
    );
    let out = v2_dir();
    assert!(
        !out.join(sealed_name(GROUP)).exists(),
        "the v2 golden exists; never regenerate"
    );
    let dir = tmp("v2write");
    let kr = FixtureKeyring::default();
    GroupsHistoryStore::new(&dir, &kr)
        .append(GROUP, golden_messages())
        .expect("append");
    let sealed = std::fs::read(dir.join(sealed_name(GROUP))).expect("sealed file");
    assert_eq!(sealed[8], 2, "written as version 2");
    std::fs::create_dir_all(&out).expect("fixture dir");
    std::fs::write(out.join(sealed_name(GROUP)), sealed).expect("write sealed");
    let record = kr.get(KEY_ACCOUNT).expect("get").expect("key minted");
    std::fs::write(
        out.join("keyring-record.hex"),
        format!("{}\n", hex(&record)),
    )
    .expect("record");
    let keys = crate::lanes::l9::pqc_seal::KeySet::decode(&record).expect("HHK1 record");
    use sha2::Digest;
    std::fs::write(
        out.join("x-wing-public-key.sha256"),
        format!(
            "{}\n",
            hex(&sha2::Sha256::digest(keys.cur.xwing_public_key()))
        ),
    )
    .expect("kat");
    let _ = std::fs::remove_dir_all(&dir);
}
