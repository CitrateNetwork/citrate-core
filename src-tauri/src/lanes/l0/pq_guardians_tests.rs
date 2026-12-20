//! Tests for the guardian setup (`pq_guardians`, GUARDIANS-064).
//!
//! The chain is a test double answering `eth_getCode` and the PQAccount views per address, so the
//! guardian reads, the new config, the calldata and the card's view are checked without a network.

use std::collections::HashMap;

use serde_json::{json, Value};

use super::*;
use crate::lanes::l0::pq_call::{account_setup_refusal, ACCOUNT_SETUP_SELECTORS};
use citrate_wallet_core::pq_account::clone_runtime_code;

const IMPL: [u8; 20] = [0x1a; 20];

fn stack() -> AaStack {
    AaStack {
        chain_id: 40204,
        entry_point: [0xe0; 20],
        factory: [0xfa; 20],
        implementation: IMPL,
        paymaster: [0x9a; 20],
        bundler_url: "https://bundler.example/rpc".into(),
        sponsor_url: "https://bundler.example/paymaster".into(),
    }
}

fn a(x: &[u8; 20]) -> String {
    format!("0x{}", hex::encode(x))
}

fn w(v: u64) -> Vec<u8> {
    word_u64(v).to_vec()
}

fn enc_b32(v: &[[u8; 32]]) -> Vec<u8> {
    let mut out = w(32);
    out.extend(b32_array(v));
    out
}

fn enc_addr(v: &[[u8; 20]]) -> Vec<u8> {
    let mut out = w(32);
    out.extend(addr_array(v));
    out
}

/// One account's views, as the contract answers them.
#[derive(Clone)]
struct Acct {
    code: Vec<u8>,
    views: HashMap<[u8; 4], Vec<u8>>,
}

fn acct(on: &OnChainAccount) -> Acct {
    let mut views = HashMap::new();
    views.insert(selector(SIGNERS), enc_b32(&on.signers));
    views.insert(selector(SIGNER_COSIGNERS), enc_addr(&on.signer_cosigners));
    views.insert(selector(THRESHOLD), w(u64::from(on.threshold)));
    views.insert(selector(MODE), w(u64::from(on.mode)));
    views.insert(selector(GUARDIANS), enc_b32(&on.guardians));
    views.insert(
        selector(GUARDIAN_COSIGNERS),
        enc_addr(&on.guardian_cosigners),
    );
    views.insert(
        selector(GUARDIAN_THRESHOLD),
        w(u64::from(on.guardian_threshold)),
    );
    views.insert(selector(RECOVERY_DELAY), w(u64::from(on.recovery_delay)));
    views.insert(
        selector(PENDING_RECOVERY_HASH),
        on.pending_recovery.unwrap_or([0u8; 32]).to_vec(),
    );
    views.insert(
        selector(RECOVERY_EXECUTE_AFTER),
        w(on.recovery_execute_after),
    );
    Acct {
        code: clone_runtime_code(&IMPL),
        views,
    }
}

#[derive(Default)]
struct Chain {
    accounts: HashMap<String, Acct>,
}

impl Chain {
    fn with(mut self, at: &[u8; 20], ac: Acct) -> Self {
        self.accounts.insert(a(at), ac);
        self
    }
}

impl RpcTransport for Chain {
    fn call(&self, body: Value) -> Result<Value, crate::rpc::RpcError> {
        let method = body["method"].as_str().unwrap_or_default();
        let result = match method {
            "eth_getCode" => {
                let at = body["params"][0]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase();
                let code = self
                    .accounts
                    .get(&at)
                    .map(|x| x.code.clone())
                    .unwrap_or_default();
                json!(format!("0x{}", hex::encode(code)))
            }
            "eth_call" => {
                let at = body["params"][0]["to"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase();
                let data = body["params"][0]["data"].as_str().unwrap_or_default();
                let raw = hex::decode(data.trim_start_matches("0x")).unwrap_or_default();
                let sel: [u8; 4] = raw
                    .get(..4)
                    .and_then(|s| s.try_into().ok())
                    .unwrap_or_default();
                let out = self
                    .accounts
                    .get(&at)
                    .and_then(|x| x.views.get(&sel).cloned())
                    .unwrap_or_default();
                json!(format!("0x{}", hex::encode(out)))
            }
            other => panic!("unexpected {other}"),
        };
        Ok(json!({ "jsonrpc": "2.0", "id": body["id"].clone(), "result": result }))
    }
}

fn rpc(chain: Chain) -> RpcClient<Chain> {
    RpcClient::with_transport(chain)
}

/// A Core member account: one hybrid pair, threshold 1, no guardians.
fn member(key: u8, cosigner: u8) -> OnChainAccount {
    OnChainAccount {
        signers: vec![[key; 32]],
        signer_cosigners: vec![[cosigner; 20]],
        threshold: 1,
        mode: 1,
        guardians: vec![],
        guardian_cosigners: vec![],
        guardian_threshold: 0,
        recovery_delay: 0,
        pending_recovery: None,
        recovery_execute_after: 0,
    }
}

fn me() -> AccountConfig {
    member(0x11, 0xaa).config().expect("config")
}

fn g(k: u8, c: u8) -> GuardianKey {
    GuardianKey {
        key_hash: [k; 32],
        cosigner: [c; 20],
    }
}

// ------------------------------------------------------------------------------ calldata

#[test]
fn rotate_calldata_matches_cast() {
    // `cast calldata "rotate((bytes32[],address[],uint8,uint8,bytes32[],address[],uint8,uint32))"
    //   "([0x11..],[0xaa..],1,1,[0x22..,0x33..],[0xbb..,0xcc..],2,1209600)"` (foundry 1.x).
    let golden = include_str!("../../../tests/fixtures/aa/pq-guardians-rotate-v1.hex").trim();
    let mut cfg = me();
    cfg.guardians = vec![[0x22; 32], [0x33; 32]];
    cfg.guardian_cosigners = vec![[0xbb; 20], [0xcc; 20]];
    cfg.guardian_threshold = 2;
    cfg.recovery_delay = RECOVERY_DELAY_SECS;
    assert_eq!(hex0x(&rotate_calldata(&cfg)), golden);
}

#[test]
fn setup_selectors_are_the_sponsor_rules() {
    assert_eq!(hex0x(&selector(ROTATE_SIGNATURE)), "0x7353a2b1");
    assert_eq!(hex0x(&cancel_recovery_calldata()), "0x0ba234d6");
    assert_eq!(ACCOUNT_SETUP_SELECTORS[0], selector(ROTATE_SIGNATURE));
    assert_eq!(
        ACCOUNT_SETUP_SELECTORS[1],
        selector(CANCEL_RECOVERY_SIGNATURE)
    );
}

#[test]
fn account_setup_calls_only_go_to_the_sender_with_no_value() {
    let me_addr = [0x42; 20];
    let rotate = CallRequest {
        to: me_addr,
        value: 0,
        data: rotate_calldata(&me()),
    };
    assert!(account_setup_refusal(&me_addr, &rotate).is_ok());
    let cancel = CallRequest {
        to: me_addr,
        value: 0,
        data: cancel_recovery_calldata(),
    };
    assert!(account_setup_refusal(&me_addr, &cancel).is_ok());
    let elsewhere = CallRequest {
        to: [0x43; 20],
        ..rotate.clone()
    };
    assert!(account_setup_refusal(&me_addr, &elsewhere).is_err());
    let with_value = CallRequest {
        value: 1,
        ..rotate.clone()
    };
    assert!(account_setup_refusal(&me_addr, &with_value).is_err());
    // execute(...) on itself, or any other selector, is not account setup.
    let other = CallRequest {
        data: selector("execute(address,uint256,bytes)").to_vec(),
        ..rotate.clone()
    };
    assert!(account_setup_refusal(&me_addr, &other).is_err());
    let empty = CallRequest {
        data: vec![],
        ..rotate
    };
    assert!(account_setup_refusal(&me_addr, &empty).is_err());
}

// ------------------------------------------------------------------------------ the config

#[test]
fn default_threshold_is_two_of_three_and_a_majority_above() {
    assert_eq!(default_threshold(0), 0);
    assert_eq!(default_threshold(1), 0);
    assert_eq!(default_threshold(2), 2);
    assert_eq!(default_threshold(3), 2);
    assert_eq!(default_threshold(4), 3);
    assert_eq!(default_threshold(5), 3);
}

#[test]
fn two_of_three_keeps_the_signer_sorts_guardians_and_waits_14_days() {
    let cfg =
        guardian_config(&me(), &[g(0x33, 0xcc), g(0x22, 0xbb), g(0x44, 0xdd)], 2).expect("valid");
    assert_eq!(cfg.signers, me().signers);
    assert_eq!(cfg.signer_cosigners, me().signer_cosigners);
    assert_eq!(cfg.threshold, 1);
    // Sorted by key hash, each co-signer moved with its key.
    assert_eq!(cfg.guardians, vec![[0x22; 32], [0x33; 32], [0x44; 32]]);
    assert_eq!(
        cfg.guardian_cosigners,
        vec![[0xbb; 20], [0xcc; 20], [0xdd; 20]]
    );
    assert_eq!(cfg.guardian_threshold, 2);
    assert_eq!(cfg.recovery_delay, 14 * 86_400);
    cfg.validate().expect("the contract's rules hold");
}

#[test]
fn an_empty_list_removes_guardians() {
    let mut with = me();
    with.guardians = vec![[0x22; 32], [0x33; 32]];
    with.guardian_cosigners = vec![[0xbb; 20], [0xcc; 20]];
    with.guardian_threshold = 2;
    with.recovery_delay = RECOVERY_DELAY_SECS;
    let cfg = guardian_config(&with, &[], 0).expect("valid");
    assert!(cfg.guardians.is_empty() && cfg.guardian_cosigners.is_empty());
    assert_eq!((cfg.guardian_threshold, cfg.recovery_delay), (0, 0));
    assert!(guardian_config(&with, &[], 2).is_err());
}

#[test]
fn refusals_before_anything_is_built() {
    let two = [g(0x22, 0xbb), g(0x33, 0xcc)];
    // One guardian could start a recovery alone: the contract refuses, so does Core.
    assert!(guardian_config(&me(), &two[..1], 1).is_err());
    assert!(guardian_config(&me(), &two[..1], 2).is_err());
    // Threshold 1, or above the count.
    assert!(guardian_config(&me(), &two, 1).is_err());
    assert!(guardian_config(&me(), &two, 3).is_err());
    // Too many for this setup.
    let six: Vec<_> = (0..6u8).map(|i| g(0x50 + i, 0x60 + i)).collect();
    assert!(guardian_config(&me(), &six, 2).is_err());
    // The member's own key or wallet key.
    let own_key = guardian_config(&me(), &[g(0x11, 0xbb), g(0x33, 0xcc)], 2).unwrap_err();
    assert!(own_key.contains("your own member account"), "{own_key}");
    let own_wallet = guardian_config(&me(), &[g(0x22, 0xaa), g(0x33, 0xcc)], 2).unwrap_err();
    assert!(
        own_wallet.contains("your own member account"),
        "{own_wallet}"
    );
    // The same person twice (same key, or same wallet key).
    let twice = guardian_config(&me(), &[g(0x22, 0xbb), g(0x22, 0xbb)], 2).unwrap_err();
    assert!(twice.contains("listed twice"), "{twice}");
    assert!(guardian_config(&me(), &[g(0x22, 0xbb), g(0x33, 0xbb)], 2).is_err());
}

// ------------------------------------------------------------------------------ chain reads

#[test]
fn arrays_decode_and_malformed_answers_are_refused() {
    let keys = [[0x22; 32], [0x33; 32]];
    assert_eq!(decode_b32_array(&enc_b32(&keys)).unwrap(), keys.to_vec());
    let addrs = [[0xbb; 20], [0xcc; 20]];
    assert_eq!(
        decode_addr_array(&enc_addr(&addrs)).unwrap(),
        addrs.to_vec()
    );
    assert_eq!(
        decode_b32_array(&enc_b32(&[])).unwrap(),
        Vec::<[u8; 32]>::new()
    );
    // Empty answer (no contract), short answer, a non-address word, an absurd length.
    assert!(decode_b32_array(&[]).is_err());
    let mut short = enc_b32(&keys);
    short.truncate(short.len() - 1);
    assert!(decode_b32_array(&short).is_err());
    let mut bad = enc_addr(&addrs);
    bad[64] = 1;
    assert!(decode_addr_array(&bad).is_err());
    let mut long = w(32);
    long.extend(w(17));
    long.extend(vec![0u8; 17 * 32]);
    assert!(decode_b32_array(&long).is_err());
}

#[test]
fn a_member_account_resolves_to_its_hybrid_pair() {
    let ana = [0xa1; 20];
    let r = rpc(Chain::default().with(&ana, acct(&member(0x22, 0xbb))));
    assert_eq!(resolve_guardian(&r, &stack(), &ana).unwrap(), g(0x22, 0xbb));
}

#[test]
fn an_account_not_on_the_network_is_refused_with_the_next_step() {
    let r = rpc(Chain::default());
    let e = resolve_guardian(&r, &stack(), &[0xa1; 20]).unwrap_err();
    assert_eq!(e, GUARDIAN_NOT_ON_NETWORK);
}

#[test]
fn foreign_code_and_other_account_shapes_are_refused() {
    let x = [0xa2; 20];
    let mut foreign = acct(&member(0x22, 0xbb));
    foreign.code = vec![0x60, 0x80, 0x60, 0x40];
    let r = rpc(Chain::default().with(&x, foreign));
    assert!(resolve_guardian(&r, &stack(), &x).is_err());

    let mut multi = member(0x22, 0xbb);
    multi.signers.push([0x23; 32]);
    multi.signer_cosigners.push([0xbc; 20]);
    let r = rpc(Chain::default().with(&x, acct(&multi)));
    assert!(resolve_guardian(&r, &stack(), &x)
        .unwrap_err()
        .contains("one-person member account"));

    let mut pq_only = member(0x22, 0xbb);
    pq_only.mode = 0;
    pq_only.signer_cosigners.clear();
    let r = rpc(Chain::default().with(&x, acct(&pq_only)));
    assert!(resolve_guardian(&r, &stack(), &x).is_err());

    let mut two_of_two = member(0x22, 0xbb);
    two_of_two.threshold = 2;
    let r = rpc(Chain::default().with(&x, acct(&two_of_two)));
    assert!(resolve_guardian(&r, &stack(), &x).is_err());
}

#[test]
fn read_account_reads_guardians_and_a_pending_recovery() {
    let x = [0xa3; 20];
    let mut on = member(0x11, 0xaa);
    on.guardians = vec![[0x22; 32], [0x33; 32]];
    on.guardian_cosigners = vec![[0xbb; 20], [0xcc; 20]];
    on.guardian_threshold = 2;
    on.recovery_delay = RECOVERY_DELAY_SECS;
    on.pending_recovery = Some([0x77; 32]);
    on.recovery_execute_after = 1_800_000_000;
    let r = rpc(Chain::default().with(&x, acct(&on)));
    assert_eq!(read_account(&r, &x).unwrap(), on);
}

#[test]
fn addresses_parse_strictly() {
    assert_eq!(parse_address(&a(&[0xa1; 20])).unwrap(), [0xa1; 20]);
    assert!(parse_address("0x1234").is_err());
    assert!(parse_address(&a(&[0u8; 20])).is_err());
    assert!(parse_address("ana@example.com").is_err());
}

// ------------------------------------------------------------------------------ the card

#[test]
fn before_the_account_is_on_the_network_the_card_says_no_guardians() {
    let s = status_of(&[0x42; 20], None, &[], |_, _| None);
    assert!(s.available && !s.deployed);
    assert!(s.guardians.is_empty());
    assert!(s.summary.starts_with("No recovery guardians yet"));
    assert_eq!(s.my_guardian_address, None);
}

#[test]
fn the_card_names_guardians_and_flags_changed_keys() {
    let mut on = member(0x11, 0xaa);
    on.guardians = vec![[0x22; 32], [0x33; 32], [0x44; 32]];
    on.guardian_cosigners = vec![[0xbb; 20], [0xcc; 20], [0xdd; 20]];
    on.guardian_threshold = 2;
    on.recovery_delay = RECOVERY_DELAY_SECS;
    let labels = vec![
        GuardianLabel {
            key_hash: hex0x(&[0x22; 32]),
            address: a(&[0xa1; 20]),
            name: "Ana".into(),
        },
        GuardianLabel {
            key_hash: hex0x(&[0x33; 32]).to_uppercase().replacen("0X", "0x", 1),
            address: a(&[0xa2; 20]),
            name: String::new(),
        },
    ];
    let s = status_of(&[0x42; 20], Some(&on), &labels, |addr, _| {
        Some(addr != a(&[0xa2; 20]))
    });
    assert_eq!(s.summary, "2 of 3 guardians set.");
    assert_eq!(
        s.my_guardian_address.as_deref(),
        Some(a(&[0x42; 20]).as_str())
    );
    assert_eq!(s.guardians[0].name.as_deref(), Some("Ana"));
    assert_eq!(s.guardians[0].still_matches, Some(true));
    assert_eq!(s.guardians[1].name, None); // an empty name is no name
    assert_eq!(s.guardians[1].still_matches, Some(false));
    assert_eq!(s.guardians[2].address, None); // added elsewhere: shown by key only
    assert_eq!(s.guardians[2].still_matches, None);
    assert_eq!(s.recovery_delay_secs, 14 * 86_400);
}

#[test]
fn a_pending_recovery_leads_the_card() {
    let mut on = member(0x11, 0xaa);
    on.guardians = vec![[0x22; 32], [0x33; 32]];
    on.guardian_cosigners = vec![[0xbb; 20], [0xcc; 20]];
    on.guardian_threshold = 2;
    on.recovery_delay = RECOVERY_DELAY_SECS;
    on.pending_recovery = Some([0x77; 32]);
    on.recovery_execute_after = 1_800_000_000;
    let s = status_of(&[0x42; 20], Some(&on), &[], |_, _| None);
    assert_eq!(s.summary, "A recovery of this account has been started.");
    let p = s.pending_recovery.expect("pending");
    assert_eq!(p.config_hash, hex0x(&[0x77; 32]));
    assert_eq!(p.execute_after_secs, 1_800_000_000);
}

#[test]
fn the_plan_is_plain_and_honest() {
    let names = vec!["Ana".to_string(), "Ben".to_string(), "Cy".to_string()];
    let p = plan_sentence(2, &names);
    assert!(
        p.contains("Any 2 of your 3 guardians (Ana, Ben, Cy)"),
        "{p}"
    );
    assert!(p.contains("14 days"), "{p}");
    assert!(p.contains("this device can stop it"), "{p}");
    assert!(p.contains("cannot spend"), "{p}");
    assert!(plan_sentence(2, &names[..2]).contains("All 2 of your guardians"));
    assert!(plan_sentence(0, &[]).contains("Remove all recovery guardians"));
    // The wallet-copy rules (contractDeltas tripwire): no "UserOp", no "guardian recovery".
    for s in [
        p,
        plan_sentence(0, &[]),
        status_summary(3, 2, false),
        status_summary(0, 0, false),
    ] {
        assert!(
            !s.contains("UserOp") && !s.to_lowercase().contains("guardian recovery"),
            "{s}"
        );
    }
}

// ------------------------------------------------------------------------------ names

#[test]
fn names_are_one_short_line() {
    assert_eq!(clean_name("  Ana \n Smith\t"), "Ana Smith");
    assert_eq!(clean_name(&"x".repeat(100)).chars().count(), MAX_NAME_CHARS);
    assert_eq!(clean_name("\u{7}"), "");
}

#[test]
fn names_are_kept_on_this_device_by_key_hash() {
    let dir = std::env::temp_dir().join(format!("pq-guardians-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = LabelStore::in_dir(&dir);
    assert!(store.load().is_empty());
    let ana = GuardianLabel {
        key_hash: hex0x(&[0x22; 32]),
        address: a(&[0xa1; 20]),
        name: "Ana".into(),
    };
    store.remember(std::slice::from_ref(&ana)).unwrap();
    let renamed = GuardianLabel {
        name: "Ana S".into(),
        ..ana.clone()
    };
    store.remember(std::slice::from_ref(&renamed)).unwrap();
    assert_eq!(store.load(), vec![renamed]);
    // A broken file is no names, not an error.
    std::fs::write(dir.join("guardians").join("labels.json"), b"{not json").unwrap();
    assert!(store.load().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn setup_needs_the_account_on_the_network() {
    assert_eq!(require_deployed(None).unwrap_err(), ACCOUNT_NOT_ON_NETWORK);
    let on = member(0x11, 0xaa);
    assert_eq!(require_deployed(Some(&on)).unwrap(), &on);
}
