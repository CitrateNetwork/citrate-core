//! Tests for the member PQAccount (`pq_member_account`). Red first.
//!
//! `tests/fixtures/aa/member-account-v1.json` holds two independent halves for one member
//! account, both generated on the build host: `rust` from citrate-wallet-core `pq_account` at
//! citrate-chain#620 (key, config hash, CREATE2 address, userOpHash, a known-answer ML-DSA-65
//! signature and the encoded account signature) and `ts` from the citrate-bundler sponsor's own
//! encoders (`createAccount` factoryData, the CREATE2 address again, `execute` callData,
//! paymasterAndData). Core must reproduce every value byte for byte.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::custody::CustodyError;
use crate::lanes::l0::aa_client::Service;
use crate::network_profile::PqAccounts;
use citrate_wallet_core::pq_account::{CTX_1271, CTX_USEROP};

// ------------------------------------------------------------------------------ fixture

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../tests/fixtures/aa/member-account-v1.json"
    ))
    .expect("fixture json")
}

fn hx(v: &Value) -> Vec<u8> {
    hex::decode(v.as_str().expect("hex string").trim_start_matches("0x")).expect("hex")
}

fn h20(v: &Value) -> [u8; 20] {
    hx(v).try_into().expect("20 bytes")
}

fn h32(v: &Value) -> [u8; 32] {
    hx(v).try_into().expect("32 bytes")
}

fn u128_hi_lo(w: &[u8]) -> (u128, u128) {
    let hi = u128::from_be_bytes(w[..16].try_into().expect("16"));
    let lo = u128::from_be_bytes(w[16..].try_into().expect("16"));
    (hi, lo)
}

fn fixture_stack(f: &Value) -> AaStack {
    let r = &f["rust"];
    AaStack {
        chain_id: r["chainId"].as_u64().expect("chainId"),
        entry_point: h20(&r["entryPoint"]),
        factory: h20(&r["factory"]),
        implementation: h20(&r["implementation"]),
        paymaster: [0x9a; 20],
        bundler_url: "https://bundler.example/rpc".into(),
        sponsor_url: "https://bundler.example/paymaster".into(),
    }
}

/// The fixture's op, rebuilt as Core's unpacked UserOp from its packed fields.
fn fixture_op(f: &Value) -> UserOp {
    let o = &f["rust"]["op"];
    let (vgl, cgl) = u128_hi_lo(&hx(&o["accountGasLimits"]));
    let (prio, max) = u128_hi_lo(&hx(&o["gasFees"]));
    let pvg = u128_hi_lo(&hx(&o["preVerificationGas"])).1;
    let init = hx(&o["initCode"]);
    let pmd = hx(&o["paymasterAndData"]);
    UserOp {
        sender: h20(&f["rust"]["account"]),
        nonce: h32(&o["nonce"]),
        factory: Some(init[..20].try_into().expect("factory")),
        factory_data: init[20..].to_vec(),
        call_data: hx(&o["callData"]),
        call_gas_limit: cgl,
        verification_gas_limit: vgl,
        pre_verification_gas: pvg,
        max_fee_per_gas: max,
        max_priority_fee_per_gas: prio,
        paymaster: Some(PaymasterFields {
            address: pmd[..20].try_into().expect("pm"),
            verification_gas_limit: u128::from_be_bytes(pmd[20..36].try_into().expect("16")),
            post_op_gas_limit: u128::from_be_bytes(pmd[36..52].try_into().expect("16")),
            data: pmd[52..].to_vec(),
        }),
        signature: vec![],
    }
}

// ------------------------------------------------------------------------------ vectors

#[test]
fn the_member_account_matches_wallet_core_and_the_sponsor() {
    let f = fixture();
    let (r, t) = (&f["rust"], &f["ts"]);
    let key = PqKey::from_seed(&h32(&r["seed"]));
    assert_eq!(key.public_key().to_vec(), hx(&r["publicKey"]));
    assert_eq!(key.public_key_hash(), h32(&r["publicKeyHash"]));

    let acct = member_account(
        &fixture_stack(&f),
        key.public_key_hash(),
        h20(&r["cosigner"]),
    )
    .expect("account");
    assert_eq!(acct.config.config_hash(), h32(&r["configHash"]));
    assert_eq!(acct.config.config_hash(), h32(&t["configHash"]));
    assert_eq!(acct.address, h20(&r["account"]), "wallet-core CREATE2");
    assert_eq!(acct.address, h20(&t["account"]), "sponsor predictAccount");
    assert_eq!(
        acct.factory_data,
        hx(&t["factoryData"]),
        "sponsor encodeCreateAccount"
    );
}

#[test]
fn execute_calldata_matches_the_sponsors_encoder() {
    let t = &fixture()["ts"];
    assert_eq!(
        execute_calldata(&h20(&t["mintContract"]), 0, &hx(&t["mintData"])),
        hx(&t["callData"])
    );
    assert_eq!(selector(EXECUTE_SIGNATURE), [0xb6, 0x1d, 0x27, 0xf6]);
    assert_eq!(selector(GET_NONCE_SIGNATURE), [0x35, 0x56, 0x7e, 0x1a]);
}

#[test]
fn the_op_packs_and_hashes_as_wallet_core_does() {
    let f = fixture();
    let op = fixture_op(&f);
    let o = &f["rust"]["op"];
    // The fixture op is the one the TS half encoded.
    assert_eq!(op.call_data, hx(&f["ts"]["callData"]));
    assert_eq!(op.packed().init_code, hx(&f["ts"]["initCode"]));
    assert_eq!(
        op.packed().paymaster_and_data,
        hx(&f["ts"]["paymasterAndData"])
    );
    let p = packed_for_hash(&op);
    assert_eq!(p.account_gas_limits.to_vec(), hx(&o["accountGasLimits"]));
    assert_eq!(p.gas_fees.to_vec(), hx(&o["gasFees"]));
    assert_eq!(
        p.pre_verification_gas.to_vec(),
        hx(&o["preVerificationGas"])
    );
    assert_eq!(
        op_hash(&op, &fixture_stack(&f)),
        h32(&f["rust"]["userOpHash"])
    );
}

#[test]
fn the_account_signature_layout_matches_wallet_core() {
    let r = &fixture()["rust"];
    let key = PqKey::from_seed(&h32(&r["seed"]));
    let hash = h32(&r["userOpHash"]);
    let sig = key
        .sign_digest_with_randomness(PqContext::UserOp, &hash, &h32(&r["mldsaRandomness"]))
        .expect("sign");
    assert_eq!(
        sig.to_vec(),
        hx(&r["mldsaSignature"]),
        "ML-DSA-65 known answer"
    );
    let enc = encode_signature(&[PqSigPart {
        index: 0,
        public_key: key.public_key().to_vec(),
        signature: sig.to_vec(),
        ecdsa: hx(&r["ecdsaSignature"]),
    }]);
    assert_eq!(enc, hx(&r["encodedSignature"]));
    // The estimation stub has exactly the real signature's size.
    assert_eq!(estimate_signature(key.public_key()).len(), enc.len());
}

// ------------------------------------------------------------------------------ signing

fn wallet() -> (k256::ecdsa::SigningKey, [u8; 20]) {
    let sk = k256::ecdsa::SigningKey::random(&mut rand::rngs::OsRng);
    let point = sk.verifying_key().to_encoded_point(false);
    let h = keccak(&point.as_bytes()[1..]);
    let mut a = [0u8; 20];
    a.copy_from_slice(&h[12..]);
    (sk, a)
}

fn personal_sign(sk: &k256::ecdsa::SigningKey, hash: &[u8; 32]) -> Vec<u8> {
    let (s, rid) = sk
        .sign_prehash_recoverable(&eth_signed_message_hash(hash))
        .expect("sign");
    let mut out = s.to_bytes().to_vec();
    out.push(rid.to_byte() + 27);
    out
}

#[test]
fn personal_sign_recovers_like_openzeppelin() {
    let (sk, addr) = wallet();
    let hash = keccak(b"op");
    let sig = personal_sign(&sk, &hash);
    assert_eq!(recover_personal(&hash, &sig), Ok(addr));
    // Another hash recovers someone else.
    assert_ne!(recover_personal(&keccak(b"other"), &sig).ok(), Some(addr));
    // v must be 27/28 (a bare recovery id is refused), length 65, s low.
    let mut raw_v = sig.clone();
    raw_v[64] -= 27;
    assert!(recover_personal(&hash, &raw_v).is_err());
    assert!(recover_personal(&hash, &sig[..64]).is_err());
    let s = k256::ecdsa::Signature::from_slice(&sig[..64]).expect("sig");
    let (r, s_low) = s.split_scalars();
    let high = k256::ecdsa::Signature::from_scalars(r, -*s_low).expect("high s");
    let mut hs = high.to_bytes().to_vec();
    hs.push(sig[64] ^ 1);
    assert!(recover_personal(&hash, &hs).is_err(), "high s is refused");
}

fn test_stack() -> AaStack {
    AaStack {
        chain_id: 40204,
        entry_point: [0xe0; 20],
        factory: [0xfa; 20],
        implementation: [0x1a; 20],
        paymaster: [0x9a; 20],
        bundler_url: "https://bundler.example/rpc".into(),
        sponsor_url: "https://bundler.example/paymaster".into(),
    }
}

#[test]
fn the_pq_half_is_made_only_over_an_approved_co_signature() {
    let (sk, addr) = wallet();
    let key = PqKey::generate();
    let acct = member_account(&test_stack(), key.public_key_hash(), addr).expect("account");
    let hash = keccak(b"approved op");

    let enc = complete_signature(&key, &acct, &hash, &personal_sign(&sk, &hash)).expect("signed");
    // abi.encode(PQSig[1], bytes[1]): the ML-DSA signature over the hash verifies.
    let sig_at = enc
        .windows(SIGNATURE_LEN)
        .position(|w| verify_digest(key.public_key(), CTX_USEROP, &hash, w));
    assert!(
        sig_at.is_some(),
        "the encoded signature carries a valid ML-DSA-65 signature"
    );

    // A co-signature over another hash, or from another key, never unlocks the PQ key.
    let other = personal_sign(&sk, &keccak(b"something else"));
    assert!(complete_signature(&key, &acct, &hash, &other).is_err());
    let (sk2, _) = wallet();
    assert!(complete_signature(&key, &acct, &hash, &personal_sign(&sk2, &hash)).is_err());
    // A key that is not the account's signer is refused.
    let stranger = PqKey::generate();
    assert!(complete_signature(&stranger, &acct, &hash, &personal_sign(&sk, &hash)).is_err());
}

#[test]
fn the_config_is_one_hybrid_pair_without_guardians() {
    let cfg = member_config([7u8; 32], [9u8; 20]).expect("config");
    assert_eq!(cfg.signers, vec![[7u8; 32]]);
    assert_eq!(cfg.signer_cosigners, vec![[9u8; 20]]);
    assert_eq!((cfg.threshold, cfg.mode), (1, Mode::Hybrid));
    assert!(cfg.guardians.is_empty());
    assert!(
        member_config([7u8; 32], [0u8; 20]).is_err(),
        "a zero co-signer is refused"
    );
}

// ------------------------------------------------------------------------------ sealed key

#[derive(Default)]
struct MemKeyring {
    store: StdMutex<HashMap<String, Vec<u8>>>,
}

impl Keyring for MemKeyring {
    fn get(&self, account: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.store.lock().expect("lock").get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> std::result::Result<(), CustodyError> {
        self.store
            .lock()
            .expect("lock")
            .insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> std::result::Result<(), CustodyError> {
        self.store.lock().expect("lock").remove(account);
        Ok(())
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pq-member-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("dir");
    d
}

#[test]
fn the_key_is_made_once_sealed_and_reopened() {
    let dir = tmp("seal");
    let kr = MemKeyring::default();
    let store = PqKeyStore::new(&dir, &kr);
    assert!(store.open().expect("open").is_none());
    let k1 = store.open_or_create().expect("create");
    let k2 = store.open_or_create().expect("reopen");
    assert_eq!(k1.public_key_hash(), k2.public_key_hash(), "never replaced");
    let k3 = store.open().expect("open").expect("present");
    assert_eq!(k1.public_key_hash(), k3.public_key_hash());
    // The file is sealed: the seed is not in it.
    let bytes = std::fs::read(dir.join("member-pq-key.sealed")).expect("file");
    let seed = k1.seed();
    let seed: &[u8] = &seed[..];
    assert!(!bytes.windows(32).any(|w| w == seed));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_or_orphaned_key_fails_closed() {
    let dir = tmp("damaged");
    let kr = MemKeyring::default();
    let store = PqKeyStore::new(&dir, &kr);
    store.open_or_create().expect("create");
    let path = dir.join("member-pq-key.sealed");
    let mut bytes = std::fs::read(&path).expect("file");
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&path, &bytes).expect("write");
    assert!(store.open().is_err());
    assert!(
        store.open_or_create().is_err(),
        "a damaged key is never replaced"
    );

    // The keychain entry gone while the file remains: refused, not re-made.
    let dir2 = tmp("orphan");
    let kr2 = MemKeyring::default();
    let s2 = PqKeyStore::new(&dir2, &kr2);
    s2.open_or_create().expect("create");
    kr2.delete(KEY_ACCOUNT).expect("delete");
    assert!(s2.open().is_err());
    assert!(s2.open_or_create().is_err());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

// ------------------------------------------------------------------------------ the op

/// The chain as the RPC answers (test double): code at the account, the nonce, the gas price.
struct Chain {
    code: Vec<u8>,
    nonce: u64,
    gas_price: u64,
    seen: RefCell<Vec<String>>,
}

impl RpcTransport for Chain {
    fn call(&self, body: Value) -> Result<Value, crate::rpc::RpcError> {
        let method = body["method"].as_str().unwrap_or_default().to_string();
        self.seen.borrow_mut().push(method.clone());
        let result = match method.as_str() {
            "eth_getCode" => json!(format!("0x{}", hex::encode(&self.code))),
            "eth_gasPrice" => json!(format!("0x{:x}", self.gas_price)),
            "eth_call" => {
                let data = body["params"][0]["data"].as_str().unwrap_or_default();
                assert!(data.starts_with("0x35567e1a"), "getNonce only");
                json!(format!("0x{}", hex::encode(word_u64(self.nonce))))
            }
            other => panic!("unexpected {other}"),
        };
        Ok(json!({ "jsonrpc": "2.0", "id": body["id"], "result": result }))
    }
}

/// The sponsor and the bundler as one recorder (each client posts to its own URL).
struct Services {
    seen: RefCell<Vec<(String, Value)>>,
    /// The bundler's `eth_estimateUserOperationGas` answer.
    estimate: Value,
}

impl JsonRpcPost for &Services {
    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        _t: Duration,
        headers: &[(&'static str, String)],
    ) -> Result<(u16, Vec<u8>), String> {
        let req: Value = serde_json::from_slice(body).expect("json");
        // The recorded copy carries the creation header (null when none was sent).
        let mut rec = req.clone();
        rec["_creation"] = headers
            .iter()
            .find(|(k, _)| *k == crate::lanes::l0::aa_client::CREATION_HEADER)
            .map(|(_, v)| json!(v))
            .unwrap_or(Value::Null);
        self.seen.borrow_mut().push((url.to_string(), rec));
        let method = req["method"].as_str().unwrap_or_default();
        let pm = |data: &str| {
            json!({
                "paymaster": format!("0x{}", "9a".repeat(20)),
                "paymasterData": data,
                "paymasterVerificationGasLimit": "0x30d40",
                "paymasterPostOpGasLimit": "0x0",
            })
        };
        let result = match method {
            "pm_getPaymasterStubData" => pm("0x00"),
            "pm_getPaymasterData" => pm("0x5150"),
            "eth_estimateUserOperationGas" => self.estimate.clone(),
            other => panic!("unexpected {other}"),
        };
        let out = json!({ "jsonrpc": "2.0", "id": req["id"], "result": result });
        Ok((200, serde_json::to_vec(&out).expect("json")))
    }
}

/// The toy estimate most tests use (verification 1,000, call 10,000, pre-verification 100).
fn toy_estimate() -> Value {
    json!({
        "preVerificationGas": "0x64",
        "verificationGasLimit": "0x3e8",
        "callGasLimit": "0x2710",
    })
}

fn run_prepare(
    code: Vec<u8>,
) -> (
    Result<PreparedOp, String>,
    Vec<(String, Value)>,
    MemberAccount,
) {
    run_prepare_with(code, toy_estimate())
}

fn run_prepare_with(
    code: Vec<u8>,
    estimate: Value,
) -> (
    Result<PreparedOp, String>,
    Vec<(String, Value)>,
    MemberAccount,
) {
    run_prepare_call(
        code,
        estimate,
        execute_calldata(&[0xb7; 20], 0, &[0x0c, 0x8e, 0x0e, 0x23]),
    )
}

fn run_prepare_call(
    code: Vec<u8>,
    estimate: Value,
    call_data: Vec<u8>,
) -> (
    Result<PreparedOp, String>,
    Vec<(String, Value)>,
    MemberAccount,
) {
    let stack = test_stack();
    let key = PqKey::generate();
    let acct = member_account(&stack, key.public_key_hash(), [0x77; 20]).expect("account");
    let rpc = RpcClient::with_transport(Chain {
        code,
        nonce: 3,
        gas_price: 1_000_000_000,
        seen: RefCell::new(vec![]),
    });
    let svc = Services {
        seen: RefCell::new(vec![]),
        estimate,
    };
    let sponsor = AaClient::new(&svc, stack.sponsor_url.clone(), Service::Sponsor);
    let bundler = AaClient::new(&svc, stack.bundler_url.clone(), Service::Bundler);
    let out = prepare_op(
        OpKind::Mint,
        &rpc,
        &sponsor,
        &bundler,
        &stack,
        &acct,
        key.public_key(),
        call_data,
    )
    .map_err(|e| e.plain());
    let seen = svc.seen.borrow().clone();
    (out, seen, acct)
}

#[test]
fn the_first_op_deploys_the_account_and_is_sponsored_at_the_estimated_limits() {
    let (out, seen, acct) = run_prepare(vec![]);
    let p = out.expect("prepared");
    let methods: Vec<&str> = seen
        .iter()
        .map(|(_, r)| r["method"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        methods,
        [
            "pm_getPaymasterStubData",
            "eth_estimateUserOperationGas",
            "pm_getPaymasterData"
        ]
    );
    assert!(p.deploying);
    assert_eq!(p.op.factory, Some([0xfa; 20]));
    assert_eq!(p.op.factory_data, acct.factory_data);
    assert_eq!(p.op.sender, acct.address);
    assert_eq!(p.op.nonce, word_u64(3));
    // Margins over the estimate: verification +30 %, call +20 %, pre-verification +10 %.
    assert_eq!(p.op.verification_gas_limit, 1300);
    assert_eq!(p.op.call_gas_limit, 12_000);
    // Pre-verification: (100 + 12 for the stub paymasterData's one zero byte) + 10 %.
    assert_eq!(p.op.pre_verification_gas, 123);
    // The final paymaster fields are the signed ones, and the op carries no signature yet.
    assert_eq!(
        p.op.paymaster.as_ref().map(|x| x.data.clone()),
        Some(vec![0x51, 0x50])
    );
    assert!(p.op.signature.is_empty());
    assert_eq!(p.hash, op_hash(&p.op, &test_stack()));
    assert_eq!(
        p.max_cost_wei,
        (1300 + 12_000 + 200_000 + 123) * 1_000_000_000
    );
    // A deploying op names no creation context; the estimate ran with the full-size stub.
    assert_eq!(seen[0].1["params"][3], json!({}));
    let est_sig = seen[1].1["params"][0]["signature"].as_str().expect("sig");
    assert!(
        est_sig.len() > 2 * SIGNATURE_LEN,
        "the stub signature is full size"
    );
    // The sponsor signs the limits the op is sent with.
    assert_eq!(
        seen[2].1["params"][0]["verificationGasLimit"],
        json!("0x514")
    );
    assert_eq!(seen[0].0, "https://bundler.example/paymaster");
    assert_eq!(seen[1].0, "https://bundler.example/rpc");
}

#[test]
fn a_deployed_account_sends_its_creation_as_sponsor_context() {
    let (out, seen, acct) = run_prepare(clone_runtime_code(&[0x1a; 20]));
    let p = out.expect("prepared");
    assert!(!p.deploying);
    assert_eq!(p.op.factory, None);
    assert!(p.op.factory_data.is_empty());
    assert_eq!(
        seen[0].1["params"][3],
        json!({ "pqAccount": { "factoryData": format!("0x{}", hex::encode(&acct.factory_data)) } })
    );
}

#[test]
fn foreign_code_at_the_account_address_is_refused() {
    let (out, seen, _) = run_prepare(vec![0x60, 0x00]);
    assert!(out.unwrap_err().contains("not a PQAccount clone"));
    assert!(seen.is_empty(), "no service was asked");
}

#[test]
fn the_profile_stack_feeds_the_account() {
    // The same stack read through the profile section gives the same address.
    let p = PqAccounts {
        entry_point: format!("0x{}", "e0".repeat(20)),
        factory: format!("0x{}", "fa".repeat(20)),
        implementation: format!("0x{}", "1a".repeat(20)),
        paymaster: format!("0x{}", "9a".repeat(20)),
        bundler_url: "https://bundler.example/rpc".into(),
        sponsor_url: "https://bundler.example/paymaster".into(),
    };
    let s = AaStack::from_profile(Some(&p), Some(40204)).expect("stack");
    assert_eq!(s, test_stack());
}

#[test]
fn the_identity_binding_signature_is_the_accounts_erc1271_form() {
    // identity verifies a counterfactual binding as PQAccount.isValidSignature would: ML-DSA-65
    // under CTX_1271 over the ERC-1271 digest, and the co-signer's EIP-191 signature over the
    // same digest.
    let (sk, addr) = wallet();
    let key = PqKey::generate();
    let acct = member_account(&test_stack(), key.public_key_hash(), addr).expect("account");
    let digest = keccak(b"erc1271 digest of a binding");

    let enc = complete_signature_for(
        &key,
        &acct,
        &digest,
        &personal_sign(&sk, &digest),
        PqContext::Erc1271,
    )
    .expect("signed");
    let ok_1271 = enc
        .windows(SIGNATURE_LEN)
        .any(|w| verify_digest(key.public_key(), CTX_1271, &digest, w));
    assert!(ok_1271, "the ML-DSA half verifies under CTX_1271");
    let as_userop = enc
        .windows(SIGNATURE_LEN)
        .any(|w| verify_digest(key.public_key(), CTX_USEROP, &digest, w));
    assert!(!as_userop, "and not under the UserOp context");

    // The same co-signature rules as the UserOp path.
    let other = personal_sign(&sk, &keccak(b"something else"));
    assert!(complete_signature_for(&key, &acct, &digest, &other, PqContext::Erc1271).is_err());
    // The UserOp entry point still signs under CTX_USEROP.
    let uo =
        complete_signature(&key, &acct, &digest, &personal_sign(&sk, &digest)).expect("userop");
    assert!(uo.windows(SIGNATURE_LEN).any(|w| verify_digest(
        key.public_key(),
        CTX_USEROP,
        &digest,
        w
    )));
}

// ------------------------------------------------------------------------------ the per-op gas cap

// LEAD DECISION 2026-12-10 (REVIEWER-C3 on #1645 @d1b7e090): the sponsor and the gate refuse a
// sponsored op whose verification + call + pre-verification + paymaster gas exceeds the cap.
// Core keeps its margins but never declares more than the cap, and refuses up front when the
// least it could declare is already over it. 0.6.2 (lead default 2026-12-14): the cap is
// 28,000,000 in Core, the sponsor and the gate, under the bundler's 29,000,000 bundle limit and
// the network's 30,000,000 block ceiling; a membership mint declares 24.9M to 25.2M bare.

const PM_GAS: u128 = 200_000;

#[test]
fn the_per_op_gas_cap_is_the_sponsors() {
    assert_eq!(MAX_OP_GAS, 28_000_000);
}

#[test]
fn one_operation_fits_one_bundle_and_one_bundle_fits_one_block() {
    assert_eq!(BUNDLE_GAS_LIMIT, 29_000_000);
    assert_eq!(BLOCK_GAS_CEILING, 30_000_000);
    const { assert!(MAX_OP_GAS < BUNDLE_GAS_LIMIT) };
    const { assert!(BUNDLE_GAS_LIMIT < BLOCK_GAS_CEILING) };
    // The cap has one definition: nothing else in the member-account code spells the figure.
    for src in [
        include_str!("pq_member_account.rs"),
        include_str!("pq_call.rs"),
        include_str!("membership_pq_mint.rs"),
        include_str!("aa_client.rs"),
    ] {
        assert!(
            src.matches(&["28_000", "_000"].concat()).count() <= 1,
            "the cap is written out more than once"
        );
        assert!(!src.contains(&["24_000", "_000"].concat()), "the old cap");
    }
}

#[test]
fn intrinsic_gas_is_the_transaction_base_plus_the_call_datas_bytes() {
    assert_eq!(intrinsic_gas(&[]), 21_000);
    assert_eq!(intrinsic_gas(&[0, 1, 0, 0xff]), 21_000 + 4 + 16 + 4 + 16);
    let call = execute_calldata(&[0xb7; 20], 0, &[0x0c, 0x8e, 0x0e, 0x23]);
    assert_eq!(
        intrinsic_gas(&call),
        21_000 + u128::from(calldata_gas(&call))
    );
}

#[test]
fn realistic_estimates_under_the_cap_keep_their_full_margins() {
    // C3's realistic estimate: pre-verification 10.2M, call 7M, verification 2M.
    let (v, c, p) =
        clamp_to_op_cap(OpKind::Mint, 2_000_000, 7_000_000, 10_200_000, PM_GAS, 0).expect("fits");
    assert_eq!((v, c, p), (2_600_000, 8_400_000, 11_220_000));
    assert!(v + c + p + PM_GAS <= MAX_OP_GAS);
    // A small estimate keeps its percentage margin (the fixed headroom is a floor, not an extra).
    let (v, c, p) = clamp_to_op_cap(OpKind::Send, 1_000, 10_000, 100, 0, 0).expect("fits");
    assert_eq!((v, c, p), (1_300, 12_000, 110));
}

#[test]
fn rehearsal_sized_estimates_are_clamped_to_the_cap_never_below_the_estimate() {
    // A mint-sized estimate: pre-verification 11M, call 10.5M, verification 2.5M. Full margins
    // would declare 28.15M; the room goes to pre-verification, then call, then verification.
    let (ev, ec, ep) = (2_500_000u128, 10_500_000u128, 11_000_000u128);
    let (v, c, p) = clamp_to_op_cap(OpKind::Mint, ev, ec, ep, PM_GAS, 0).expect("clamped");
    assert_eq!(v + c + p + PM_GAS, MAX_OP_GAS, "the whole cap, no more");
    assert!(
        v >= ev && c >= ec && p >= ep,
        "never below the bare estimate"
    );
    assert_eq!(p, 12_100_000, "pre-verification keeps its full +10 %");
    assert_eq!(c, 12_600_000, "call keeps its full +20 %");
    assert_eq!(v, 3_100_000, "verification gets what is left");
}

#[test]
fn a_bare_estimate_over_the_cap_is_refused_up_front() {
    let e = clamp_to_op_cap(OpKind::Mint, 3_000_000, 13_000_000, 11_500_000, 600_000, 0)
        .expect_err("over");
    assert!(e.contains("28,000,000"), "{e}");
    // The least it could declare: the estimate plus verification's 100,000 headroom.
    assert!(e.contains("28,200,000"), "{e}");
    assert!(e.contains("nothing was signed or sent"), "{e}");
    // Exactly at the cap with only verification's headroom is still sendable.
    let (v, c, p) = clamp_to_op_cap(OpKind::Mint, 2_000_000, 12_900_000, 12_800_000, PM_GAS, 0)
        .expect("at the cap");
    assert_eq!((v, c, p), (2_100_000, 12_900_000, 12_800_000));
    // One gas more is refused.
    assert!(clamp_to_op_cap(OpKind::Mint, 2_000_000, 12_900_001, 12_800_000, PM_GAS, 0).is_err());
}

#[test]
fn verification_keeps_its_headroom_before_any_other_margin() {
    // Room for 150,000 over the bare estimate: verification's 100,000 comes first, and
    // pre-verification gets the rest.
    let (v, c, p) =
        clamp_to_op_cap(OpKind::Mint, 2_000_000, 12_850_000, 12_800_000, PM_GAS, 0).expect("fits");
    assert_eq!((v, c, p), (2_100_000, 12_850_000, 12_850_000));
}

#[test]
fn the_call_declares_its_figure_less_the_call_datas_own_cost_when_the_whole_does_not_fit() {
    // The call figure 13M holds 9M of call data cost that pre-verification already pays.
    let (ev, ec, ep, pm, call_data_gas) = (
        3_000_000u128,
        13_000_000u128,
        11_500_000u128,
        600_000u128,
        9_000_000u128,
    );
    let (v, c, p) = clamp_to_op_cap(OpKind::Mint, ev, ec, ep, pm, call_data_gas).expect("fits");
    assert_eq!(p, 12_650_000, "pre-verification keeps its full +10 %");
    assert_eq!(v, 3_100_000, "verification keeps its headroom");
    assert_eq!(c, 11_650_000, "the call gets the rest of the cap");
    assert!(
        c >= ec - call_data_gas,
        "never below its figure less the call data"
    );
    assert_eq!(v + c + p + pm, MAX_OP_GAS);
    // When everything fits, the same call data cost changes nothing: full margins.
    let small = clamp_to_op_cap(OpKind::Send, 1_000_000, 100_000, 60_000, PM_GAS, 22_000);
    assert_eq!(small.expect("fits"), (1_300_000, 120_000, 66_000));
}

#[test]
fn a_call_figure_that_does_not_fit_without_its_call_data_cost_is_refused() {
    // A proof-sized call from an account that already has code: the figure is the node's buffer
    // over call data cost AND execution. Less the call data cost it is still over the cap.
    let e = clamp_to_op_cap(
        OpKind::Mint,
        2_200_000,
        34_200_000,
        10_600_000,
        PM_GAS,
        10_100_000,
    )
    .expect_err("over");
    assert!(e.contains("this mint needs 37,200,000 gas"), "{e}");
    assert!(e.contains("28,000,000"), "{e}");
}

fn hex_q(v: u128) -> String {
    format!("0x{v:x}")
}

#[test]
fn a_rehearsal_sized_mint_is_sponsored_within_the_cap() {
    let est = json!({
        "preVerificationGas": hex_q(11_000_000),
        "verificationGasLimit": hex_q(2_500_000),
        "callGasLimit": hex_q(10_500_000),
    });
    let (out, seen, _) = run_prepare_with(vec![], est);
    let p = out.expect("prepared");
    let pm = p.op.paymaster.as_ref().expect("paymaster");
    let total = p.op.verification_gas_limit
        + p.op.call_gas_limit
        + p.op.pre_verification_gas
        + pm.verification_gas_limit
        + pm.post_op_gas_limit;
    assert!(total <= MAX_OP_GAS, "declared {total}");
    // The sponsor signed exactly the clamped limits.
    assert_eq!(
        seen[2].1["params"][0]["preVerificationGas"],
        json!(hex_q(p.op.pre_verification_gas))
    );
    assert_eq!(
        seen[2].1["params"][0]["verificationGasLimit"],
        json!(hex_q(p.op.verification_gas_limit))
    );
}

#[test]
fn a_mint_over_the_cap_is_refused_before_the_sponsor_signs() {
    let est = json!({
        "preVerificationGas": hex_q(12_000_000),
        "verificationGasLimit": hex_q(3_000_000),
        "callGasLimit": hex_q(13_000_000),
    });
    let (out, seen, _) = run_prepare_with(vec![], est);
    let e = out.expect_err("over the cap");
    assert!(e.contains("28,000,000"), "{e}");
    let methods: Vec<&str> = seen
        .iter()
        .map(|(_, r)| r["method"].as_str().unwrap_or_default())
        .collect();
    assert!(
        !methods.contains(&"pm_getPaymasterData"),
        "the sponsor was not asked to sign: {methods:?}"
    );
}

// ------------------------------------------------------------------------------ a proof-sized first operation (0.6.2)
//
// The membership mint is a member's first operation and carries a proof of about 630 KB. For an
// account with no code yet the bundler's call figure is the node's estimate of sending the call
// data to an address with no code: the node's buffer (twice) over the call data's own cost, with
// no execution in it. The call data's cost is already paid by pre-verification gas.

/// `execute(mint, 0, <a proof of 630,000 non-zero bytes>)`.
fn proof_sized_call() -> Vec<u8> {
    let proof: Vec<u8> = (0..630_000u32).map(|i| (i % 251) as u8 + 1).collect();
    execute_calldata(&[0xb7; 20], 0, &proof)
}

#[test]
fn a_first_mint_whose_call_figure_is_only_call_data_cost_is_prepared_within_the_cap() {
    let call_data = proof_sized_call();
    let intrinsic = 21_000 + u128::from(calldata_gas(&call_data));
    let (est_v, est_c, est_p) = (2_200_000u128, 2 * intrinsic, 10_600_000u128);
    let est = json!({
        "preVerificationGas": hex_q(est_p),
        "verificationGasLimit": hex_q(est_v),
        "callGasLimit": hex_q(est_c),
    });
    let (out, _, _) = run_prepare_call(vec![], est, call_data);
    let p = out.expect("prepared");
    assert!(p.deploying);
    let pm = p.op.paymaster.as_ref().expect("paymaster");
    let total = p.op.verification_gas_limit
        + p.op.call_gas_limit
        + p.op.pre_verification_gas
        + pm.verification_gas_limit
        + pm.post_op_gas_limit;
    assert!(total <= MAX_OP_GAS, "declared {total}");
    // The call keeps its figure less the call data's own cost, and never the doubled figure.
    assert!(
        p.op.call_gas_limit >= est_c - intrinsic,
        "call {}",
        p.op.call_gas_limit
    );
    assert!(p.op.call_gas_limit < est_c, "call {}", p.op.call_gas_limit);
    // Pre-verification keeps its full margin; verification keeps headroom over the estimate.
    assert!(
        p.op.pre_verification_gas >= est_p + est_p / 10,
        "pre-verification {}",
        p.op.pre_verification_gas
    );
    assert!(
        p.op.verification_gas_limit >= est_v + 100_000,
        "verification {}",
        p.op.verification_gas_limit
    );
}

// ------------------------------------------------------------------------------ estimate gas (PQ-SEND devnet e2e 2026-12-13)
//
// The devnet end to end (citrate-swarm/evidence/pqsend-e2e-20261213, TOK1B rehearsal chain,
// citrate-bundler #30) found the estimate op unusable: verificationGasLimit 0 failed the bundler's
// simulateHandleOp, and the all-zero stub signature under-priced preVerificationGas so the bundler
// refused the real op. Red on the code before this change.

/// EIP-2028 calldata gas of `b` (4 per zero byte, 16 per non-zero byte).
fn calldata_gas(b: &[u8]) -> u64 {
    b.iter().map(|x| if *x == 0 { 4 } else { 16 }).sum()
}

#[test]
fn the_estimate_op_declares_the_bundlers_default_verification_limit() {
    let (out, seen, _) = run_prepare(vec![]);
    out.expect("prepared");
    // eth-infinitism fills a MISSING verificationGasLimit with 10,000,000; Core sends that value.
    for i in [0, 1] {
        assert_eq!(
            seen[i].1["params"][0]["verificationGasLimit"],
            json!("0x989680"),
            "request {i} ({})",
            seen[i].1["method"]
        );
    }
    assert_eq!(ESTIMATE_VERIFICATION_GAS, 10_000_000);
    const { assert!(ESTIMATE_VERIFICATION_GAS < MAX_OP_GAS) };
}

#[test]
fn the_estimate_signature_costs_at_least_the_real_signatures_calldata_gas() {
    let (sk, addr) = wallet();
    let key = PqKey::generate();
    let acct = member_account(&test_stack(), key.public_key_hash(), addr).expect("account");
    let hash = keccak(b"approved op");
    let real = complete_signature(&key, &acct, &hash, &personal_sign(&sk, &hash)).expect("signed");
    let placeholder = estimate_signature(key.public_key());
    assert_eq!(placeholder.len(), real.len(), "same size");
    assert!(
        calldata_gas(&placeholder) >= calldata_gas(&real),
        "placeholder {} < real {} calldata gas",
        calldata_gas(&placeholder),
        calldata_gas(&real)
    );
}

#[test]
fn the_layout_paymaster_datas_zero_bytes_are_priced_into_pre_verification() {
    let mut op = UserOp {
        sender: [1; 20],
        nonce: [0; 32],
        factory: None,
        factory_data: vec![],
        call_data: vec![],
        call_gas_limit: 0,
        verification_gas_limit: 0,
        pre_verification_gas: 0,
        max_fee_per_gas: 1,
        max_priority_fee_per_gas: 1,
        paymaster: None,
        signature: vec![],
    };
    assert_eq!(layout_zero_byte_gas(&op), 0);
    op.paymaster = Some(PaymasterFields {
        address: [0x9a; 20],
        verification_gas_limit: 1,
        post_op_gas_limit: 0,
        data: vec![0, 0, 7, 0],
    });
    assert_eq!(layout_zero_byte_gas(&op), 36);
}

#[test]
fn a_deployed_account_sends_its_creation_proof_to_the_gate_and_a_deploying_one_does_not() {
    let (out, seen, acct) = run_prepare(clone_runtime_code(&[0x1a; 20]));
    let p = out.expect("prepared");
    let proof = json!(format!("0x{}", hex::encode(&acct.factory_data)));
    // the bundler's estimate carries the header; the sponsor calls do not need it
    assert_eq!(seen[1].1["method"], json!("eth_estimateUserOperationGas"));
    assert_eq!(seen[1].1["_creation"], proof);
    assert_eq!(seen[0].1["_creation"], Value::Null);
    assert_eq!(
        creation_proof(&p.op, &acct),
        Some(acct.factory_data.as_slice())
    );

    let (out, seen, acct) = run_prepare(vec![]);
    let p = out.expect("prepared");
    assert_eq!(
        seen[1].1["_creation"],
        Value::Null,
        "the initCode is the proof"
    );
    assert_eq!(creation_proof(&p.op, &acct), None);
}

#[test]
fn the_bundler_client_puts_the_creation_proof_on_the_request() {
    let svc = Services {
        seen: RefCell::new(vec![]),
        estimate: toy_estimate(),
    };
    let stack = test_stack();
    let bundler = AaClient::new(&svc, stack.bundler_url.clone(), Service::Bundler);
    let op = UserOp {
        sender: [1; 20],
        nonce: [0; 32],
        factory: None,
        factory_data: vec![],
        call_data: vec![],
        call_gas_limit: 0,
        verification_gas_limit: 0,
        pre_verification_gas: 0,
        max_fee_per_gas: 1,
        max_priority_fee_per_gas: 1,
        paymaster: None,
        signature: vec![],
    };
    // The fake answers eth_estimateUserOperationGas only; the header is what is checked here.
    let _ = bundler.estimate_gas_for(&op, &stack, Some(&[0xab, 0xcd]));
    assert_eq!(svc.seen.borrow()[0].1["_creation"], json!("0xabcd"));
}

#[test]
fn the_gas_cap_refusal_names_the_operation_it_refuses() {
    // SEND-FIX B7: a send or a contract call over the cap was told "this mint needs ...".
    for (kind, word) in [
        (OpKind::Mint, "this mint needs"),
        (OpKind::Send, "this send needs"),
        (OpKind::Call, "this call needs"),
    ] {
        let e =
            clamp_to_op_cap(kind, 3_000_000, 13_000_000, 11_500_000, 600_000, 0).expect_err("over");
        assert!(e.contains(word), "{e}");
        if kind != OpKind::Mint {
            assert!(!e.contains("mint"), "{e}");
        }
    }
}
