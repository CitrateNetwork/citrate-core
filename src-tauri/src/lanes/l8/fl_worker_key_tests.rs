// L8-WP05: this computer's FL device worker key and its join file. Pure: temp dirs and an
// in-memory keyring that records every account it is asked for.
use super::*;
use crate::custody::{CustodyError, Keyring};
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

const CHAIN: u64 = 40204;
const LEDGER: &str = "0x25fc02fbfad9589d0dde84f858d0962bfa0253c5";
const CLUSTER: &str = "0x397c2359c0daeb9b337a0341b7d4c447ca657f89d5ef712692418ac36280a08f";
const NOW_S: u64 = 1_764_460_800;

struct TestDir(std::path::PathBuf);

impl TestDir {
    fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "citrate-flwk-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&p);
        TestDir(p)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct MemKeyring {
    store: StdMutex<HashMap<String, Vec<u8>>>,
    asked: StdMutex<Vec<String>>,
}

impl Keyring for MemKeyring {
    fn get(&self, account: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        self.asked.lock().unwrap().push(account.to_string());
        Ok(self.store.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> std::result::Result<(), CustodyError> {
        self.asked.lock().unwrap().push(account.to_string());
        self.store
            .lock()
            .unwrap()
            .insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> std::result::Result<(), CustodyError> {
        self.asked.lock().unwrap().push(account.to_string());
        self.store.lock().unwrap().remove(account);
        Ok(())
    }
}

struct DeadKeyring;

impl Keyring for DeadKeyring {
    fn get(&self, _a: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn set(&self, _a: &str, _s: &[u8]) -> std::result::Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn delete(&self, _a: &str) -> std::result::Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
}

fn recover(digest: &[u8; 32], sig_hex: &str) -> [u8; 20] {
    let sig = parse_hex::<65>(sig_hex, "sig").expect("sig hex");
    let s = Signature::from_slice(&sig[..64]).expect("r||s");
    assert!(s.normalize_s().is_none(), "low s");
    let rec = RecoveryId::from_byte(sig[64]).expect("v is 0 or 1");
    let vk = k256::ecdsa::VerifyingKey::recover_from_prehash(digest, &s, rec).expect("recover");
    let point = vk.to_encoded_point(false);
    let h = keccak(&[&point.as_bytes()[1..]]);
    let mut a = [0u8; 20];
    a.copy_from_slice(&h[12..]);
    a
}

fn digest_of(r: &JoinRequest) -> [u8; 32] {
    join_digest(
        r.v,
        r.chain_id,
        &parse_hex::<20>(&r.ledger, "ledger").expect("ledger"),
        &parse_hex::<32>(&r.cluster_id, "cluster").expect("cluster"),
        &parse_hex::<20>(&r.device, "device").expect("device"),
        &r.label,
        r.issued_at,
    )
}

#[test]
fn no_key_until_the_member_sets_this_computer_up() {
    let d = TestDir::new("none");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    assert_eq!(status(&s).expect("status"), None);
    // Reading the status minted nothing, not even the work key.
    assert!(k.store.lock().unwrap().is_empty());
    assert!(!d.0.join("worker-key.sealed").exists());
    let err = join_request(&s, CHAIN, CHAIN, LEDGER, CLUSTER, "studio", NOW_S).unwrap_err();
    assert!(err.contains("set this computer up"), "{err}");
}

#[test]
fn the_key_is_made_once_sealed_and_kept() {
    let d = TestDir::new("once");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    let made = create(&s, 1_000).expect("create");
    assert!(made.address.starts_with("0x") && made.address.len() == 42);
    assert_eq!(made.created_at, 1_000);
    assert_eq!(status(&s).expect("status"), Some(made.clone()));
    let err = create(&s, 2_000).unwrap_err();
    assert!(err.contains("already has a worker key"), "{err}");
    assert_eq!(status(&s).expect("status"), Some(made));
    // The file on disk is sealed: no secret or address bytes in the clear.
    let raw = std::fs::read(d.0.join("worker-key.sealed")).expect("file");
    assert!(raw.starts_with(b"CITRFLW\0"));
    assert!(!raw.windows(4).any(|w| w == b"FLWK"));
}

#[test]
fn worker_key_is_not_the_wallet_key() {
    let d = TestDir::new("wallet");
    let k = MemKeyring::default();
    // A wallet-style secret in the same keyring is never read.
    k.store
        .lock()
        .unwrap()
        .insert("wallet-signer-key".into(), vec![7u8; 32]);
    let s = WorkStore::new(&d.0, &k);
    let a = create(&s, 1).expect("create");
    let wallet_addr = hex0x(&address_of(
        &SigningKey::from_slice(&[7u8; 32]).expect("key"),
    ));
    assert_ne!(a.address, wallet_addr);
    let asked: Vec<String> = k.asked.lock().unwrap().clone();
    assert!(!asked.is_empty());
    assert!(
        asked.iter().all(|acct| acct == crate::fl_work::KEY_ACCOUNT),
        "only the FL work key account is touched: {asked:?}"
    );
    // Two computers never share a worker key.
    let d2 = TestDir::new("wallet2");
    let k2 = MemKeyring::default();
    let b = create(&WorkStore::new(&d2.0, &k2), 1).expect("create");
    assert_ne!(a.address, b.address);
}

#[test]
fn worker_key_never_reaches_webview() {
    let d = TestDir::new("webview");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    create(&s, 1).expect("create");
    let key = load(&s).expect("load").expect("key");
    let secret_hex = hex::encode(key.signing.to_bytes());
    let st = serde_json::to_string(&status(&s).expect("status")).expect("json");
    let jr = serde_json::to_string(
        &join_request(&s, CHAIN, CHAIN, LEDGER, CLUSTER, "studio", NOW_S).expect("join"),
    )
    .expect("json");
    let dbg = format!("{key:?}");
    for out in [&st, &jr, &dbg] {
        assert!(!out.contains(&secret_hex), "secret leaked in {out}");
    }
    assert!(st.contains("\"address\"") && st.contains("\"createdAt\""));
}

#[test]
fn worker_key_absent_from_recovery_kit() {
    // The key that seals the worker key, and the worker key itself, are not kit keys.
    for spec in crate::recovery_kit::DEVICE_KEYS {
        assert_ne!(spec.account, crate::fl_work::KEY_ACCOUNT);
        assert!(!spec.account.contains("worker"), "{}", spec.account);
    }
}

#[test]
fn a_record_that_does_not_open_is_never_replaced() {
    let d = TestDir::new("tamper");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    create(&s, 1).expect("create");
    let path = d.0.join("worker-key.sealed");
    let mut raw = std::fs::read(&path).expect("file");
    let last = raw.len() - 1;
    raw[last] ^= 1;
    std::fs::write(&path, &raw).expect("write");
    assert!(status(&s).is_err());
    assert!(create(&s, 2).is_err());
    assert_eq!(std::fs::read(&path).expect("file"), raw, "left as it is");
}

#[test]
fn a_lost_keyring_entry_refuses_and_mints_nothing() {
    let d = TestDir::new("lost");
    let k = MemKeyring::default();
    create(&WorkStore::new(&d.0, &k), 1).expect("create");
    let fresh = MemKeyring::default();
    let s = WorkStore::new(&d.0, &fresh);
    assert!(status(&s).is_err());
    assert!(create(&s, 2).is_err());
    assert!(
        fresh.store.lock().unwrap().is_empty(),
        "no new work key over a sealed file"
    );
}

#[test]
fn an_unreachable_keyring_refuses_everything() {
    let d = TestDir::new("dead");
    let s = WorkStore::new(&d.0, &DeadKeyring);
    assert!(status(&s).is_err());
    assert!(create(&s, 1).is_err());
    assert!(!d.0.join("worker-key.sealed").exists());
}

#[test]
fn the_join_file_is_signed_by_the_worker_key_for_one_cluster() {
    let d = TestDir::new("join");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    let me = create(&s, 1).expect("create");
    let r = join_request(&s, CHAIN, CHAIN, LEDGER, CLUSTER, "studio-mac", NOW_S).expect("join");
    assert_eq!(r.v, JOIN_VERSION);
    assert_eq!(r.device, me.address);
    assert_eq!(r.ledger, LEDGER);
    assert_eq!(r.cluster_id, CLUSTER);
    assert_eq!(hex0x(&recover(&digest_of(&r), &r.signature)), me.address);
    // Any bound field changed and the signature no longer recovers to the device.
    let mut other = r.clone();
    other.cluster_id = format!("0x{}", "11".repeat(32));
    assert_ne!(
        hex0x(&recover(&digest_of(&other), &r.signature)),
        me.address
    );
}

#[test]
fn join_inputs_are_checked() {
    let d = TestDir::new("inputs");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    create(&s, 1).expect("create");
    assert!(join_request(&s, CHAIN, 1, LEDGER, CLUSTER, "x", NOW_S)
        .unwrap_err()
        .contains("chain"));
    assert!(join_request(&s, CHAIN, CHAIN, "0x1234", CLUSTER, "x", NOW_S).is_err());
    assert!(join_request(&s, CHAIN, CHAIN, LEDGER, "0x12", "x", NOW_S).is_err());
    let zero20 = format!("0x{}", "00".repeat(20));
    let zero32 = format!("0x{}", "00".repeat(32));
    assert!(join_request(&s, CHAIN, CHAIN, &zero20, CLUSTER, "x", NOW_S).is_err());
    assert!(join_request(&s, CHAIN, CHAIN, LEDGER, &zero32, "x", NOW_S).is_err());
    for bad in ["", "  ", "a\nb", &"a".repeat(MAX_LABEL_BYTES + 1)] {
        assert!(
            join_request(&s, CHAIN, CHAIN, LEDGER, CLUSTER, bad, NOW_S).is_err(),
            "{bad:?}"
        );
    }
    assert!(join_request(
        &s,
        CHAIN,
        CHAIN,
        LEDGER,
        CLUSTER,
        &"a".repeat(MAX_LABEL_BYTES),
        NOW_S
    )
    .is_ok());
}

/// The vector citrate-compute-pool's `fl::join` checks: same digest, same deterministic signature.
#[test]
fn the_shared_join_v1_vector_holds() {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/join-v1/vector.json")).expect("vector");
    let preimage = v["key_preimage"].as_str().expect("preimage");
    let key = WorkerKey {
        signing: SigningKey::from_slice(&keccak(&[preimage.as_bytes()])).expect("key"),
        address: [0; 20],
        created_at: 0,
    };
    let key = WorkerKey {
        address: address_of(&key.signing),
        ..key
    };
    let want: JoinRequest = serde_json::from_value(v["request"].clone()).expect("request");
    assert_eq!(want.device, hex0x(&key.address));
    let digest = digest_of(&want);
    assert_eq!(hex0x(&digest), v["digest"].as_str().expect("digest"));
    assert_eq!(
        hex0x(&key.sign_digest(&digest).expect("sign")),
        want.signature
    );
    // Through the sealed store too: a record holding this key signs the same file.
    let d = TestDir::new("vector");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    s.create_worker_key_record(&key.encode()).expect("seal");
    let got = join_request(
        &s,
        want.chain_id,
        want.chain_id,
        &want.ledger,
        &want.cluster_id,
        &want.label,
        want.issued_at,
    )
    .expect("join");
    assert_eq!(got, want);
}

#[test]
fn the_record_round_trips_and_rejects_other_shapes() {
    let key = WorkerKey::mint(42);
    let enc = key.encode();
    assert_eq!(enc.len(), RECORD_LEN);
    let back = WorkerKey::decode(&enc).expect("decode");
    assert_eq!(back.address, key.address);
    assert_eq!(back.created_at, 42);
    let mut wrong = enc.to_vec();
    wrong[4] = 2;
    assert!(WorkerKey::decode(&wrong).is_err());
    assert!(WorkerKey::decode(&enc[..RECORD_LEN - 1]).is_err());
    let mut zero = enc.to_vec();
    for b in &mut zero[13..] {
        *b = 0;
    }
    assert!(
        WorkerKey::decode(&zero).is_err(),
        "a zero scalar is not a key"
    );
}
