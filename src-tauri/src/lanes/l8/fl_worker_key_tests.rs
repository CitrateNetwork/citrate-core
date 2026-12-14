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
const MARKET: &str = "0x4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d4d";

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

fn net() -> Network {
    Network {
        chain_id: CHAIN,
        market: Some(MARKET.into()),
    }
}

/// A member wallet for tests (the app's real wallet signs through the ceremony).
fn member(n: u8) -> SigningKey {
    SigningKey::from_slice(&keccak(&[b"fl worker key test member wallet", &[n]])).expect("key")
}

/// `personal_sign` of a 32-byte message, `v` 27/28 as wallets return it.
fn personal_sign(key: &SigningKey, message: &[u8; 32]) -> String {
    let hash = keccak(&[b"\x19Ethereum Signed Message:\n32", message]);
    let (sig, rec) = key.sign_prehash_recoverable(&hash).expect("sign");
    let mut out = [0u8; 65];
    out[..64].copy_from_slice(&sig.to_bytes());
    out[64] = rec.to_byte() + 27;
    hex0x(&out)
}

/// The member wallet `n` binds this computer's key, then the join file is signed.
fn signed_join(s: &WorkStore<'_>, n: u8, label: &str) -> Result<JoinRequest, String> {
    let wallet = hex0x(&address_of(&member(n)));
    let b = binding_request(s, &net(), &wallet)?;
    let sig = personal_sign(&member(n), &parse_hex::<32>(&b.digest, "d").expect("d"));
    join_request(
        s,
        &net(),
        CHAIN,
        LEDGER,
        CLUSTER,
        label,
        &wallet,
        &sig,
        NOW_S,
    )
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
        &parse_hex::<20>(&r.binding.wallet, "wallet").expect("wallet"),
        &parse_hex::<20>(&r.binding.market, "market").expect("market"),
    )
}

fn binding_digest_of(r: &JoinRequest) -> [u8; 32] {
    binding_digest(
        r.chain_id,
        &parse_hex::<20>(&r.binding.market, "market").expect("market"),
        &parse_hex::<20>(&r.device, "device").expect("device"),
        &parse_hex::<20>(&r.binding.wallet, "wallet").expect("wallet"),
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
    let err = signed_join(&s, 1, "studio").unwrap_err();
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
    // The file on disk is sealed: no record bytes in the clear.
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
    let r = signed_join(&s, 1, "studio").expect("join");
    assert_ne!(
        r.device, r.binding.wallet,
        "the roster entry is the device key, not the wallet"
    );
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
    let br = serde_json::to_string(
        &binding_request(&s, &net(), &hex0x(&address_of(&member(1)))).expect("binding"),
    )
    .expect("json");
    let jr = serde_json::to_string(&signed_join(&s, 1, "studio").expect("join")).expect("json");
    let dbg = format!("{key:?}");
    // The failure message names the output by index only, so a failing run never prints the key.
    for (i, out) in [&st, &br, &jr, &dbg].iter().enumerate() {
        assert!(
            !out.contains(&secret_hex),
            "the secret appears in output {i}"
        );
    }
    assert!(st.contains("\"address\"") && st.contains("\"createdAt\""));
}

#[test]
fn worker_key_absent_from_recovery_kit() {
    // The key that seals the worker key, and the worker key itself, are not kit keys.
    for spec in crate::recovery_kit::DEVICE_KEYS {
        assert_ne!(spec.account, crate::fl_work::KEY_ACCOUNT);
        assert!(
            !spec.account.contains("worker"),
            "a recovery kit account names the worker key"
        );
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
fn the_join_file_is_signed_by_the_worker_key_and_carries_the_wallet_binding() {
    let d = TestDir::new("join");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    let me = create(&s, 1).expect("create");
    let r = signed_join(&s, 1, "studio-mac").expect("join");
    assert_eq!(r.v, JOIN_VERSION);
    assert_eq!(r.device, me.address);
    assert_eq!(r.ledger, LEDGER);
    assert_eq!(r.cluster_id, CLUSTER);
    assert_eq!(r.binding.market, MARKET);
    assert_eq!(r.binding.wallet, hex0x(&address_of(&member(1))));
    assert_eq!(
        hex0x(&recover_personal(&digest_of(&r), &r.signature).expect("device sig")),
        me.address
    );
    assert_eq!(
        recover_personal(&binding_digest_of(&r), &r.binding.signature).expect("binding"),
        address_of(&member(1))
    );
    // Any bound field changed and the signature no longer recovers to the device.
    let mut other = r.clone();
    other.cluster_id = format!("0x{}", "11".repeat(32));
    assert_ne!(
        recover_personal(&digest_of(&other), &r.signature)
            .map(|a| hex0x(&a))
            .unwrap_or_default(),
        me.address
    );
}

#[test]
fn a_binding_from_another_wallet_or_for_another_computer_is_refused() {
    let d = TestDir::new("bind");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    create(&s, 1).expect("create");
    let wallet1 = hex0x(&address_of(&member(1)));
    let b = binding_request(&s, &net(), &wallet1).expect("binding");
    let digest = parse_hex::<32>(&b.digest, "d").expect("d");
    // Wallet 2 signs, the request names wallet 1.
    let wrong = personal_sign(&member(2), &digest);
    let err = join_request(
        &s,
        &net(),
        CHAIN,
        LEDGER,
        CLUSTER,
        "x",
        &wallet1,
        &wrong,
        NOW_S,
    )
    .unwrap_err();
    assert!(err.contains("not signed by that wallet"), "{err}");
    // Wallet 1's binding for another computer's key.
    let d2 = TestDir::new("bind2");
    let k2 = MemKeyring::default();
    let s2 = WorkStore::new(&d2.0, &k2);
    create(&s2, 1).expect("create");
    let b2 = binding_request(&s2, &net(), &wallet1).expect("binding");
    let sig2 = personal_sign(&member(1), &parse_hex::<32>(&b2.digest, "d").expect("d"));
    assert!(join_request(
        &s,
        &net(),
        CHAIN,
        LEDGER,
        CLUSTER,
        "x",
        &wallet1,
        &sig2,
        NOW_S
    )
    .is_err());
    // Raw (not personal_sign) and high-s signatures.
    let (sig, rec) = member(1).sign_prehash_recoverable(&digest).expect("sign");
    let mut raw = [0u8; 65];
    raw[..64].copy_from_slice(&sig.to_bytes());
    raw[64] = rec.to_byte();
    assert!(join_request(
        &s,
        &net(),
        CHAIN,
        LEDGER,
        CLUSTER,
        "x",
        &wallet1,
        &hex0x(&raw),
        NOW_S
    )
    .is_err());
    let good = parse_hex::<65>(&personal_sign(&member(1), &digest), "s").expect("s");
    let sg = Signature::from_slice(&good[..64]).expect("sig");
    let (r_part, s_part) = sg.split_scalars();
    let high = Signature::from_scalars(r_part, -*s_part).expect("high");
    let mut hs = [0u8; 65];
    hs[..64].copy_from_slice(&high.to_bytes());
    hs[64] = good[64] ^ 1;
    assert!(recover_personal(&digest, &hex0x(&hs)).is_err());
    assert_eq!(
        recover_personal(&digest, &hex0x(&good)).expect("good"),
        address_of(&member(1))
    );
    // No WorkMarket in the book: no binding at all.
    let no_market = Network {
        chain_id: CHAIN,
        market: None,
    };
    assert!(binding_request(&s, &no_market, &wallet1)
        .unwrap_err()
        .contains("no WorkMarket"));
}

#[test]
fn join_inputs_are_checked() {
    let d = TestDir::new("inputs");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    create(&s, 1).expect("create");
    let wallet = hex0x(&address_of(&member(1)));
    let b = binding_request(&s, &net(), &wallet).expect("binding");
    let sig = personal_sign(&member(1), &parse_hex::<32>(&b.digest, "d").expect("d"));
    let j = |chain: u64, ledger: &str, cluster: &str, label: &str| {
        join_request(
            &s,
            &net(),
            chain,
            ledger,
            cluster,
            label,
            &wallet,
            &sig,
            NOW_S,
        )
    };
    assert!(j(1, LEDGER, CLUSTER, "x").unwrap_err().contains("chain"));
    assert!(j(CHAIN, "0x1234", CLUSTER, "x").is_err());
    assert!(j(CHAIN, LEDGER, "0x12", "x").is_err());
    let zero20 = format!("0x{}", "00".repeat(20));
    let zero32 = format!("0x{}", "00".repeat(32));
    assert!(j(CHAIN, &zero20, CLUSTER, "x").is_err());
    assert!(j(CHAIN, LEDGER, &zero32, "x").is_err());
    for bad in [
        "",
        "  ",
        "a\nb",
        "cam\u{202E}gpj.exe",
        "a\u{200B}b",
        &"a".repeat(MAX_LABEL_BYTES + 1),
    ] {
        assert!(j(CHAIN, LEDGER, CLUSTER, bad).is_err(), "{bad:?}");
    }
    assert!(j(CHAIN, LEDGER, CLUSTER, &"a".repeat(MAX_LABEL_BYTES)).is_ok());
    assert!(binding_request(&s, &net(), &zero20).is_err());
}

/// The vector citrate-compute-pool's `fl::join` checks: same digests, same deterministic
/// signatures, from both keys.
#[test]
fn the_shared_join_v1_vector_holds() {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/join-v1/vector.json")).expect("vector");
    let pre = |k: &str| keccak(&[v[k].as_str().expect("preimage").as_bytes()]);
    let signing = SigningKey::from_slice(&pre("device_key_preimage")).expect("key");
    let wallet_key = SigningKey::from_slice(&pre("wallet_key_preimage")).expect("key");
    let key = WorkerKey {
        address: address_of(&signing),
        signing,
        created_at: 0,
    };
    let want: JoinRequest = serde_json::from_value(v["request"].clone()).expect("request");
    assert_eq!(want.device, hex0x(&key.address));
    assert_eq!(want.binding.wallet, hex0x(&address_of(&wallet_key)));
    let digest = digest_of(&want);
    assert_eq!(hex0x(&digest), v["join_digest"].as_str().expect("digest"));
    let bd = binding_digest_of(&want);
    assert_eq!(hex0x(&bd), v["binding_digest"].as_str().expect("digest"));
    assert_eq!(personal_sign(&wallet_key, &bd), want.binding.signature);
    assert_eq!(
        hex0x(&key.sign_digest(&eip191_hash(&digest)).expect("sign")),
        want.signature
    );
    // Through the sealed store too: a record holding this key produces the same file.
    let d = TestDir::new("vector");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    s.create_worker_key_record(&key.encode()).expect("seal");
    let vnet = Network {
        chain_id: want.chain_id,
        market: Some(want.binding.market.clone()),
    };
    let got = join_request(
        &s,
        &vnet,
        want.chain_id,
        &want.ledger,
        &want.cluster_id,
        &want.label,
        &want.binding.wallet,
        &want.binding.signature,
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

#[test]
fn worker_key_zeroized_after_handoff() {
    let d = TestDir::new("pipe");
    let k = MemKeyring::default();
    let s = WorkStore::new(&d.0, &k);
    assert!(
        key_for_worker_pipe(&s).is_err(),
        "no key, nothing to hand over"
    );
    let me = create(&s, 1).expect("create");
    let bytes = key_for_worker_pipe(&s).expect("bytes");
    // The worker's pipe format: 64 hex characters and a newline, for the address core shows.
    assert_eq!(bytes.len(), 65);
    assert_eq!(bytes[64], b'\n');
    let text = std::str::from_utf8(&bytes[..64]).expect("utf8");
    assert!(
        text.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "the pipe carries lowercase hex only"
    );
    let signing = SigningKey::from_slice(&hex::decode(text).expect("hex")).expect("key");
    assert_eq!(hex0x(&address_of(&signing)), me.address);
    // The handover buffer is a wiping type: its contents are cleared when it is dropped.
    fn wipes_on_drop<T: zeroize::ZeroizeOnDrop>(_: &T) {}
    wipes_on_drop(&bytes);
}
