// Tests for L0-WP36 TOK1B producer enrollment. Included into `node_enroll::tests`.
//
// Golden values were computed independently of this Rust code:
// - digests, node id and calldata with foundry `cast keccak` / `cast abi-encode` / `cast calldata`
//   over the contract's type strings (ValidatorRegistryV2 @ citrate-chain e604d67a), 2026-12-20;
// - the bindKeys digest and VRF key hash vector is citrate-chain's own
//   `core/consensus/tests/fixtures/vr2_bind_digest_vectors.json` (vector 0);
// - the VRF public keys with a plain-Python P-256 implementation of
//   `k = (SHA256("ECVRF-P256-KEY-DERIVATION" || seed) mod (n - 1)) + 1`, `K = k * G`.

use super::*;
use std::cell::RefCell;

fn h32(s: &str) -> [u8; 32] {
    parse_word(s).expect("word")
}

fn sel(sig: &str) -> [u8; 4] {
    let k = keccak(sig.as_bytes());
    [k[0], k[1], k[2], k[3]]
}

const R: [u8; 20] = [0x11; 20];
const K: [u8; 32] = [0x33; 32];

fn token7() -> [u8; 32] {
    h32("0x07")
}

#[test]
fn selectors_match_their_signatures() {
    assert_eq!(REGISTER_NODE, sel("registerNode(bytes32,bytes,uint256,bytes32,uint8)"));
    assert_eq!(BIND_KEYS, sel("bindKeys(uint256,bytes32,bytes32,bytes,uint256[4],bytes,bytes)"));
    assert_eq!(MEMBER_OF, sel("memberOf(address)"));
    assert_eq!(IS_LIVE, sel("isLive(uint256)"));
    assert_eq!(NODES, sel("nodes(bytes32)"));
    assert_eq!(KEY_SET_OF, sel("keySetOf(uint256)"));
    assert_eq!(BIND_NONCE, sel("bindNonce(uint256)"));
}

#[test]
fn register_node_digest_and_node_id_match_the_contract() {
    assert_eq!(
        keccak(REGISTER_NODE_TYPE.as_bytes()),
        h32("0x6bf01f1d7ea84b4e0d5a8cb79904967faef8b18deba3e61db928d1f464832ebf")
    );
    assert_eq!(
        register_node_digest(40204, &R, &token7(), &[0u8; 32], &K, 0),
        h32("0xff01ee22e258ec27f538bea3af0d41983d312e01257c4bbbc243ad8cda55f06f")
    );
    // The class is bound: a Server registration has another digest.
    assert_eq!(
        register_node_digest(40204, &R, &token7(), &[0u8; 32], &K, 1),
        h32("0x595096d5de1e29c21f0b9b77b4a8f1e021a0ce638b6ce9f6b6001c28abb858b7")
    );
    assert_eq!(
        node_id_of(&K),
        h32("0x98fcccd123d4bdc79ce652505d0e7a449daf5fcbf333bf853efb521a40eb3897")
    );
}

#[test]
fn bind_keys_digest_matches_the_chain_fixture() {
    let x = [0x44; 32];
    let y = [0x55; 32];
    let vh = vrf_key_hash(&x, &y);
    assert_eq!(vh, h32("0x60c25b70d66af589f985b3cf4732585b8f7ecea5df88cb12368650edfe7e6f50"));
    assert_eq!(
        bind_keys_digest(40204, &R, &token7(), &[0x22; 32], &[0x33; 32], &vh, &[0x66; 32], 0),
        h32("0xd07e577db0174d02ac2728b7f9ed6129c79665b16decaf559abe45f7f2505d67")
    );
}

#[test]
fn calldata_matches_cast() {
    let reg = register_node_calldata(&K, &[0xab; 64], &token7(), 0);
    // Head of 5 words, then the 64-byte sig as length + 2 words.
    assert_eq!(reg.len(), 4 + 5 * 32 + 32 + 64);
    assert_eq!(
        keccak(&reg),
        h32("0x24e119e8772116c6d24bc559aab82947c57ac48fe0ca6ff87466ec930941f8f3")
    );
    let bind = bind_keys_calldata(&BindArgs {
        token_id: token7(),
        node_id: [0x22; 32],
        ed_key: K,
        ed_sig: [0xcd; 64],
        vrf: [[0x44; 32], [0x55; 32], [0x66; 32], [0x77; 32]],
        mldsa_pk: vec![0x01; MLDSA_PK_LEN],
        mldsa_pop: vec![0x02; MLDSA_SIG_LEN],
    });
    // Head 10 words; tails: sig 32+64, pk 32+1952 (61 words, no pad), pop 32+3309
    // padded to 3328. Matches cast's calldata (11531 chars with 0x and newline).
    assert_eq!(bind.len(), 4 + 320 + 96 + 1984 + 3360);
    assert_eq!(
        keccak(&bind),
        h32("0x8c8c3cfdf79e0aec1042d2ae91ba04b20fa4de6fdddf58cb7d12e0e95a56f845")
    );
}

#[test]
fn vrf_key_is_derived_as_the_node_derives_it() {
    for (seed, x, y) in [
        (
            [9u8; 32],
            "0xd14a05a9a3247df7e148185e9f52bf55b33462776776f0ba530c02af98dabd40",
            "0x84ef987e59c5a8dc583293892e2009fc132355103d85d460390e9ca087888f8f",
        ),
        (
            [42u8; 32],
            "0xc1a8bc31457accde0c3a61f15f37465304f45999e3352eeb575f1c341ba42ca3",
            "0xf5826f5ab72fde0a776dac9f14cd3476dd4044148ccc99ab07dc9b6f66126509",
        ),
    ] {
        let k = node_keys_from_seed(&seed).expect("keys");
        assert_eq!(k.vrf_x, h32(x));
        assert_eq!(k.vrf_y, h32(y));
        assert_eq!(k.ed_key, SigningKey::from_bytes(&seed).verifying_key().to_bytes());
    }
}

#[test]
fn signatures_verify_as_the_registry_checks_them() {
    use ed25519_dalek::Verifier as _;
    use p256::ecdsa::signature::hazmat::PrehashVerifier as _;
    let seed = [9u8; 32];
    let keys = node_keys_from_seed(&seed).expect("keys");
    for digest in [[0u8; 32], [0x5a; 32], keccak(b"citrate")] {
        let sig = ed_sign(&seed, &digest);
        ed25519_dalek::VerifyingKey::from_bytes(&keys.ed_key)
            .expect("ed key")
            .verify(&digest, &ed25519_dalek::Signature::from_bytes(&sig))
            .expect("ed25519 verifies over the digest bytes");
        let (r, s) = vrf_sign(&seed, &digest).expect("vrf sig");
        // Low s: P256.verifySignature refuses s > n/2.
        let half = h32("0x7fffffff800000007fffffffffffffffde737d56d38bcf4279dce5617e3192a8");
        assert!(s <= half, "s is low");
        let mut sec1 = vec![4u8];
        sec1.extend_from_slice(&keys.vrf_x);
        sec1.extend_from_slice(&keys.vrf_y);
        let vk = p256::ecdsa::VerifyingKey::from_sec1_bytes(&sec1).expect("vrf key");
        let mut rs = [0u8; 64];
        rs[..32].copy_from_slice(&r);
        rs[32..].copy_from_slice(&s);
        let sig = p256::ecdsa::Signature::from_slice(&rs).expect("sig");
        vk.verify_prehash(&digest, &sig).expect("P-256 verifies over the digest as the hash");
    }
}

#[test]
fn built_calls_carry_the_nodes_own_signatures() {
    let seed = [9u8; 32];
    let keys = node_keys_from_seed(&seed).expect("keys");
    let reg = build_register_node(&seed, 40204, &R, &token7()).expect("reg");
    assert_eq!(&reg[..4], &REGISTER_NODE);
    assert_eq!(&reg[4..36], &keys.ed_key, "nodeKey is the proposer key");
    let pq = PqKeygenOut {
        mldsa_pk: vec![1; MLDSA_PK_LEN],
        mldsa_pop: vec![2; MLDSA_SIG_LEN],
    };
    let bind = build_bind_keys(&seed, 40204, &R, &token7(), 3, &pq).expect("bind");
    assert_eq!(&bind[..4], &BIND_KEYS);
    assert_eq!(&bind[36..68], &node_id_of(&keys.ed_key));
    assert_eq!(&bind[68..100], &keys.ed_key);
    assert_eq!(&bind[132..164], &keys.vrf_x);
    assert_eq!(&bind[164..196], &keys.vrf_y);
}

fn keygen_json(keys: &NodeKeys, digest: &[u8; 32], pk: &[u8]) -> String {
    format!(
        "2026-12-20 INFO starting\n{{\n  \"schema\": \"citrate-validator-pq-key/1\",\n  \"ed_key\": \"{}\",\n  \"vrf_x\": \"{}\",\n  \"vrf_y\": \"{}\",\n  \"mldsa_pk\": \"{}\",\n  \"mldsa_pop\": \"{}\",\n  \"bind_digest\": \"{}\"\n}}\n",
        hex0x(&keys.ed_key),
        hex0x(&keys.vrf_x),
        hex0x(&keys.vrf_y),
        hex0x(pk),
        hex0x(&[2u8; MLDSA_SIG_LEN]),
        hex0x(digest)
    )
}

#[test]
fn pq_keygen_output_is_used_only_when_it_matches_cores_own_keys_and_digest() {
    let keys = node_keys_from_seed(&[9u8; 32]).expect("keys");
    let pk = vec![1u8; MLDSA_PK_LEN];
    let expect = |pk_hash: &[u8; 32]| {
        bind_keys_digest(40204, &R, &token7(), &[0x22; 32], &keys.ed_key, &[0; 32], pk_hash, 0)
    };
    let good = expect(&keccak(&pk));
    let out = check_pq_keygen(&keygen_json(&keys, &good, &pk), &keys, expect).expect("accepted");
    assert_eq!(out.mldsa_pk, pk);
    // Another digest (another nonce or token at the node): refused.
    assert!(check_pq_keygen(&keygen_json(&keys, &[7u8; 32], &pk), &keys, expect).is_err());
    // Other node keys: refused.
    let other = node_keys_from_seed(&[42u8; 32]).expect("keys");
    assert!(check_pq_keygen(&keygen_json(&other, &good, &pk), &keys, expect).is_err());
    // A short key: refused.
    assert!(check_pq_keygen(&keygen_json(&keys, &good, &[1u8; 32]), &keys, expect).is_err());
    assert!(check_pq_keygen("no json here", &keys, expect).is_err());
}

#[test]
fn pq_keygen_argv_names_the_registry_token_node_nonce_and_mints() {
    let a = pq_keygen_args(
        Some(std::path::Path::new("/d/node.toml")),
        std::path::Path::new("/d"),
        "0x00076bab33b52ea8423d14074c5e26e9cf3c80b4",
        &token7(),
        &[0x22; 32],
        4,
    );
    let s = a.join(" ");
    assert!(s.starts_with("--config /d/node.toml --data-dir /d validator pq-keygen --registry 0x00076bab"));
    assert!(s.contains(&format!("--token-id 0x{}07", "00".repeat(31))));
    assert!(s.contains(&format!("--node-id 0x{}", "22".repeat(32))));
    assert!(s.ends_with("--nonce 4 --mint"));
}

// ------------------------------------------------------------------------------ decide

fn standing() -> Standing {
    Standing {
        token_id: Some(token7()),
        token_live: true,
        node: None,
        key_set: None,
        bind_nonce: Some(0),
        verifier_deployed: true,
    }
}

#[test]
fn decide_walks_the_member_from_no_token_to_enrolled() {
    let k = K;
    let mine = KeySetRow { node_id: node_id_of(&k), ed_key: k, live: true };
    let s = Standing { token_id: None, ..standing() };
    assert_eq!(decide(&s, Some(&k)), EnrollState::NoMemberToken);
    let s = Standing { token_live: false, ..standing() };
    assert_eq!(decide(&s, Some(&k)), EnrollState::TokenNotLive);
    assert_eq!(decide(&standing(), None), EnrollState::NodeKeyMissing);
    let s = Standing { verifier_deployed: false, ..standing() };
    assert_eq!(decide(&s, Some(&k)), EnrollState::NetworkNotOpen);
    assert_eq!(decide(&standing(), Some(&k)), EnrollState::RegisterNode);
    let reg = Standing { node: Some(NodeRow { token_id: token7(), live: true }), ..standing() };
    assert_eq!(decide(&reg, Some(&k)), EnrollState::BindKeys);
    let done = Standing { key_set: Some(mine.clone()), ..reg.clone() };
    assert_eq!(decide(&done, Some(&k)), EnrollState::Enrolled);
    // Enrolled stays enrolled even if the verifier later reads absent (nothing left to bind).
    let done2 = Standing { verifier_deployed: false, ..done };
    assert_eq!(decide(&done2, Some(&k)), EnrollState::Enrolled);
}

#[test]
fn decide_refuses_what_the_registry_would_refuse() {
    let k = K;
    let other_keys = KeySetRow { node_id: [1; 32], ed_key: [2; 32], live: true };
    let s = Standing { key_set: Some(other_keys), ..standing() };
    assert_eq!(decide(&s, Some(&k)), EnrollState::KeysOnAnotherNode);
    let s = Standing { node: Some(NodeRow { token_id: h32("0x08"), live: true }), ..standing() };
    assert_eq!(decide(&s, Some(&k)), EnrollState::NodeOfAnotherToken);
    // A removed node's key never registers again (nodeIdUsed).
    let s = Standing { node: Some(NodeRow { token_id: token7(), live: false }), ..standing() };
    assert_eq!(decide(&s, Some(&k)), EnrollState::NodeOfAnotherToken);
    // A retired key set (live false) is bound again from the live node.
    let retired = KeySetRow { node_id: node_id_of(&k), ed_key: k, live: false };
    let s = Standing {
        key_set: Some(retired),
        node: Some(NodeRow { token_id: token7(), live: true }),
        ..standing()
    };
    assert_eq!(decide(&s, Some(&k)), EnrollState::BindKeys);
}

#[test]
fn only_the_two_ready_states_have_a_step_and_the_unverified_sentence_is_the_owners() {
    for s in [
        EnrollState::NotThisNetwork,
        EnrollState::NoMemberToken,
        EnrollState::TokenNotLive,
        EnrollState::NodeKeyMissing,
        EnrollState::NetworkNotOpen,
        EnrollState::NodeOfAnotherToken,
        EnrollState::KeysOnAnotherNode,
        EnrollState::Enrolled,
    ] {
        assert_eq!(s.step(), None, "{s:?}");
        assert!(!s.sentence().contains('\u{2014}'), "no em-dash");
    }
    assert_eq!(EnrollState::RegisterNode.step(), Some("registerNode"));
    assert_eq!(EnrollState::BindKeys.step(), Some("bindKeys"));
    assert_eq!(
        EnrollState::NoMemberToken.sentence(),
        "Not producing: verify your ID to start producing and earning."
    );
    assert_eq!(
        serde_json::to_value(EnrollState::RegisterNode).expect("json"),
        serde_json::json!("register-node")
    );
}

// ------------------------------------------------------------------------------ the chain read

struct Chain {
    answers: Vec<(String, String)>,
    code: &'static str,
    seen: RefCell<Vec<Value>>,
}

impl RpcTransport for Chain {
    fn call(&self, body: Value) -> Result<Value, crate::rpc::RpcError> {
        self.seen.borrow_mut().push(body.clone());
        let result = match body["method"].as_str() {
            Some("eth_getCode") => json!(self.code),
            Some("eth_call") => {
                let data = body["params"][0]["data"].as_str().unwrap_or("");
                match self.answers.iter().find(|(p, _)| data.starts_with(p.as_str())) {
                    Some((_, a)) => json!(a),
                    None => return Err(crate::rpc::RpcError::Transport("no answer".into())),
                }
            }
            _ => return Err(crate::rpc::RpcError::Transport("method".into())),
        };
        Ok(json!({ "jsonrpc": "2.0", "id": body["id"], "result": result }))
    }
}

fn wd(v: u64) -> String {
    format!("{v:064x}")
}

#[test]
fn read_standing_reads_token_node_keys_nonce_and_the_verifier() {
    let holder = [0xa1u8; 20];
    let k = K;
    let chain = Chain {
        answers: vec![
            ("0x3b4c9891".into(), format!("0x{}{}{}", wd(7), wd(1), wd(99))),
            ("0x27507458".into(), format!("0x{}", wd(1))),
            ("0xd86e697d".into(), format!("0x{}{}{}{}", wd(7), wd(0), wd(0), wd(1))),
            (
                "0x227f4e1b".into(),
                format!("0x{}{}{}{}{}{}{}", hex::encode(node_id_of(&k)), hex::encode(k), wd(1), wd(2), wd(9), wd(1), wd(3)),
            ),
            ("0x2ac55094".into(), format!("0x{}", wd(1))),
        ],
        code: "0x6000",
        seen: RefCell::new(vec![]),
    };
    let rpc = RpcClient::with_transport(chain);
    let s = read_standing(&rpc, "0xsbt", "0xreg", &holder, Some(&k)).expect("read");
    assert_eq!(s.token_id, Some(token7()));
    assert!(s.token_live);
    assert_eq!(s.node, Some(NodeRow { token_id: token7(), live: true }));
    assert_eq!(s.key_set, Some(KeySetRow { node_id: node_id_of(&k), ed_key: k, live: true }));
    assert_eq!(s.bind_nonce, Some(1));
    assert!(s.verifier_deployed);
    assert_eq!(decide(&s, Some(&k)), EnrollState::Enrolled);
    let seen = rpc.transport().seen.borrow().clone();
    assert_eq!(seen[0]["params"][0]["to"], "0xsbt");
    assert_eq!(
        seen[0]["params"][0]["data"],
        format!("0x3b4c9891{}{}", "00".repeat(12), "a1".repeat(20))
    );
    assert!(seen.iter().any(|b| b["method"] == "eth_getCode"
        && b["params"][0] == "0xc2b78104907f722dabac4c69f826a522b2754de4"));
}

#[test]
fn a_holder_without_a_token_reads_no_token_and_a_failed_read_is_an_error() {
    let chain = Chain {
        answers: vec![("0x3b4c9891".into(), format!("0x{}", wd(0).repeat(3)))],
        code: "0x",
        seen: RefCell::new(vec![]),
    };
    let rpc = RpcClient::with_transport(chain);
    let s = read_standing(&rpc, "0xsbt", "0xreg", &[1; 20], Some(&K)).expect("read");
    assert_eq!(s.token_id, None);
    assert_eq!(s.bind_nonce, None, "no token, no bindKeys counter to sign over");
    assert!(!s.verifier_deployed);
    assert_eq!(decide(&s, Some(&K)), EnrollState::NoMemberToken);
    let down = RpcClient::with_transport(Chain { answers: vec![], code: "0x", seen: RefCell::new(vec![]) });
    assert!(read_standing(&down, "0xsbt", "0xreg", &[1; 20], Some(&K)).is_err());
}

#[test]
fn the_tok1b_coinbase_is_the_member_account_when_there_is_one() {
    assert_eq!(
        tok1b_coinbase(Some([0xa1; 20]), "0xeoa".into()),
        format!("0x{}", "a1".repeat(20))
    );
    assert_eq!(tok1b_coinbase(None, "0xeoa".into()), "0xeoa");
}

#[test]
fn the_shipped_network_is_tok1b_and_names_its_membership_token() {
    // The embedded book has no r1007 ValidatorRegistry; the active profile names MemberSBTv2.
    assert_eq!(crate::addresses::validator_registry(), "");
    assert_eq!(
        tok1b_member_sbt().as_deref(),
        Some("0xb35848ea81b1070849641d382b6052b486c7ad3c")
    );
    // An r1007 book on this thread is not a TOK1B network.
    crate::addresses::set_thread_test_book(include_str!("../../../../src/fl/fixtures/r1007-book.json"))
        .expect("r1007 book");
    let r1007 = tok1b_member_sbt();
    crate::addresses::clear_thread_test_book();
    assert_eq!(r1007, None);
}

#[test]
fn the_registry_is_read_from_the_token_and_a_zero_answer_is_refused() {
    assert_eq!(SLASHER, sel("slasher()"));
    let chain = Chain {
        answers: vec![(
            "0xb1344271".into(),
            format!("0x{}{}", "00".repeat(12), "00076bab33b52ea8423d14074c5e26e9cf3c80b4"),
        )],
        code: "0x",
        seen: RefCell::new(vec![]),
    };
    let rpc = RpcClient::with_transport(chain);
    assert_eq!(
        registry_of(&rpc, "0xsbt").expect("registry"),
        "0x00076bab33b52ea8423d14074c5e26e9cf3c80b4"
    );
    assert_eq!(rpc.transport().seen.borrow()[0]["params"][0]["to"], "0xsbt");
    let zero = RpcClient::with_transport(Chain {
        answers: vec![("0xb1344271".into(), format!("0x{}", wd(0)))],
        code: "0x",
        seen: RefCell::new(vec![]),
    });
    assert!(registry_of(&zero, "0xsbt").is_err());
    let dirty = RpcClient::with_transport(Chain {
        answers: vec![("0xb1344271".into(), format!("0x{}", "ff".repeat(32)))],
        code: "0x",
        seen: RefCell::new(vec![]),
    });
    assert!(registry_of(&dirty, "0xsbt").is_err());
}

#[test]
fn key_output_must_start_on_its_own_line() {
    let keys = node_keys_from_seed(&[9u8; 32]).expect("keys");
    let pk = vec![1u8; MLDSA_PK_LEN];
    let expect = |pk_hash: &[u8; 32]| {
        bind_keys_digest(40204, &R, &token7(), &[0x22; 32], &keys.ed_key, &[0; 32], pk_hash, 0)
    };
    let good = keygen_json(&keys, &expect(&keccak(&pk)), &pk);
    let bare = good.trim_start_matches("2026-12-20 INFO starting\n").to_string();
    assert!(bare.starts_with("{\n"));
    assert!(check_pq_keygen(&bare, &keys, expect).is_ok(), "output with no log line");
    // A log line carrying a brace before the object does not hide it: the object on its own
    // line is the output.
    let noisy = format!("note {{x}}\n{good}");
    assert!(check_pq_keygen(&noisy, &keys, expect).is_ok());
    // Text after the object: refused, never half read.
    let trailing = format!("{good}trailing log line\n");
    assert!(check_pq_keygen(&trailing, &keys, expect).is_err());
    // No object on its own line: refused.
    assert!(check_pq_keygen("{\"schema\": 1}", &keys, expect).is_err());
}

// ------------------------------------------------------------------ the producer key (UI-RECONCILE-066)

fn key_dir(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let d = std::env::temp_dir().join(format!("ui066-key-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).expect("dir");
    d
}

/// UI-RECONCILE-066: on TOK1B the node mints `proposer.key` only when started with a valid
/// coinbase (citrate-chain bcffc385 node/src/main.rs, `load_or_generate_proposer_key`), and the app
/// passes `--coinbase` only with `--mine`, which the mining gate allows only once enrolled, which
/// needs the key: a loop. Core breaks it by creating the key itself, in the format the node loads
/// (a 32-byte ed25519 seed, 0600, never overwritten), once the member token is live.
#[test]
fn ui_reconcile_066_core_creates_the_producer_key_once_in_the_nodes_format() {
    let d = key_dir("create");
    assert_eq!(ensure_proposer_key(&d), Ok(true), "created");
    let bytes = std::fs::read(d.join(PROPOSER_KEY_FILE)).expect("file");
    assert_eq!(bytes.len(), 32, "a 32-byte seed, as the node's loader requires");
    assert_ne!(bytes, vec![0u8; 32], "random, not zero");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(d.join(PROPOSER_KEY_FILE)).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "owner read/write only, as the node writes it");
    }
    // The node and Core read the same key from it.
    let k1 = node_key(&d).expect("key reads");
    assert_eq!(k1, crate::validator::proposer_pubkey_from_seed(&bytes.clone().try_into().expect("32")));
    // Never overwritten: a second call keeps the first key.
    assert_eq!(ensure_proposer_key(&d), Ok(false), "kept");
    assert_eq!(std::fs::read(d.join(PROPOSER_KEY_FILE)).expect("file"), bytes);
    // No temporary file is left beside it.
    let left: Vec<_> = std::fs::read_dir(&d).expect("ls").filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
    assert_eq!(left, vec![std::ffi::OsString::from(PROPOSER_KEY_FILE)], "{left:?}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn ui_reconcile_066_a_key_the_node_made_is_kept_and_a_missing_data_dir_is_said() {
    let d = key_dir("kept");
    std::fs::write(d.join(PROPOSER_KEY_FILE), [9u8; 32]).expect("node's key");
    assert_eq!(ensure_proposer_key(&d), Ok(false));
    assert_eq!(std::fs::read(d.join(PROPOSER_KEY_FILE)).expect("file"), vec![9u8; 32]);
    let _ = std::fs::remove_dir_all(&d);
    let gone = d.join("never-started");
    let e = ensure_proposer_key(&gone).expect_err("no data dir");
    assert!(e.contains("node"), "{e}");
    assert!(!gone.exists(), "Core does not invent the node's data dir");
}

/// The status read creates the key exactly when it is the missing piece (the token is live), and
/// the sentence no longer tells the member to wait for a "first start" that never comes.
#[test]
fn ui_reconcile_066_the_key_is_made_when_the_token_is_live_and_the_sentence_is_honest() {
    assert!(key_needed(&standing(), None), "a live token and no key: make it");
    assert!(!key_needed(&standing(), Some(&K)), "a key already");
    let s = Standing { token_id: None, ..standing() };
    assert!(!key_needed(&s, None), "no token: no key yet");
    let s = Standing { token_live: false, ..standing() };
    assert!(!key_needed(&s, None), "a lapsed token: no key yet");
    let said = EnrollState::NodeKeyMissing.sentence();
    assert!(!said.contains("first start"), "{said}");
    assert!(!said.contains("Leave it running"), "{said}");
    assert!(said.contains("producer key"), "{said}");
    let src = include_str!("node_enroll.rs");
    let body = &src[src.find("fn status_for(").expect("status_for")..];
    let body = &body[..body.find("\n}\n").expect("end")];
    assert!(body.contains("key_after_status_read("), "status_for makes the missing key");
}

/// REV-065 (6450309343): two callers in one process (node_enroll_status runs off the main thread,
/// so a poll and a card refresh can overlap) may create the key at once. Exactly one creates it; every other call sees it;
/// the published file is always the full 32 bytes; no temp file is left. Repeated over fresh
/// folders, with the threads released together, to give the old shared temp name its interleaving.
#[test]
fn ui_reconcile_066_concurrent_key_creation_in_one_process_publishes_one_full_key() {
    use std::sync::{Arc, Barrier};
    const THREADS: usize = 8;
    for round in 0..25 {
        let d = Arc::new(key_dir(&format!("race-{round}")));
        let barrier = Arc::new(Barrier::new(THREADS));
        let handles: Vec<_> = (0..THREADS)
            .map(|_| {
                let (d, barrier) = (Arc::clone(&d), Arc::clone(&barrier));
                std::thread::spawn(move || {
                    barrier.wait();
                    ensure_proposer_key(&d)
                })
            })
            .collect();
        let results: Vec<Result<bool, String>> = handles
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect();
        assert_eq!(
            results.iter().filter(|r| **r == Ok(true)).count(),
            1,
            "round {round}: exactly one creates it: {results:?}"
        );
        assert!(
            results.iter().all(|r| r.is_ok()),
            "round {round}: no call fails: {results:?}"
        );
        let bytes = std::fs::read(d.join(PROPOSER_KEY_FILE)).expect("key");
        assert_eq!(bytes.len(), 32, "round {round}: a full seed, never short");
        assert!(node_key(&d).is_some(), "round {round}: the key reads");
        let left: Vec<_> = std::fs::read_dir(&*d)
            .expect("ls")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            left,
            vec![std::ffi::OsString::from(PROPOSER_KEY_FILE)],
            "round {round}: no temp left: {left:?}"
        );
        let _ = std::fs::remove_dir_all(&*d);
    }
}

/// Each call writes its own temp name (pid plus a per-process sequence), so a stale temp from an
/// earlier run under the same pid never blocks or truncates a later call.
#[test]
fn ui_reconcile_066_a_stale_temp_file_never_blocks_or_truncates_the_key() {
    let d = key_dir("stale-tmp");
    let stale = d.join(format!(".{PROPOSER_KEY_FILE}.{}.0.tmp", std::process::id()));
    std::fs::write(&stale, [1u8; 5]).expect("stale temp");
    assert_eq!(ensure_proposer_key(&d), Ok(true));
    assert_eq!(std::fs::read(d.join(PROPOSER_KEY_FILE)).expect("key").len(), 32);
    let src = include_str!("node_enroll.rs");
    let body = &src[src.find("pub fn ensure_proposer_key(").expect("fn")..];
    let body = &body[..body.find("\n}\n").expect("end")];
    assert!(body.contains("KEY_LOCK.lock()"), "calls are serialised");
    assert!(body.contains("TMP_SEQ.fetch_add"), "each call has its own temp name");
    assert!(body.contains("ErrorKind::AlreadyExists => last = e"), "a stale temp name is skipped, not removed");
    assert!(stale.exists(), "the stale temp is not this call's file and is left alone");
    let _ = std::fs::remove_dir_all(&d);
}

/// Lead decision 2026-12-21 (0.6.6 hotfix): the enrollment status read is the only place Core
/// creates the producer key; node.rs is not changed for it. The key that read creates is the key
/// the mining gate then reads: the same file in the same `<app data>/node` folder, through the
/// gate's own reader (`validator::read_proposer_pubkey`, which `NodeManager::proposer_pubkey`
/// calls), and the gate's cached verdict lasts at most 30 s, so the next read after that sees it.
#[test]
fn ui_reconcile_066_the_status_read_creates_the_key_and_the_gate_reader_then_sees_it() {
    let d = key_dir("status-then-gate");
    // Before: the gate's reader has no key (the TOK1B hold is NodeKeyMissing).
    assert!(crate::validator::read_proposer_pubkey(&d).is_err(), "no key yet");
    // No token, or a lapsed one: the status read makes nothing.
    let none = Standing { token_id: None, ..standing() };
    assert_eq!(key_after_status_read(&none, &d, None), None);
    let lapsed = Standing { token_live: false, ..standing() };
    assert_eq!(key_after_status_read(&lapsed, &d, None), None);
    assert!(!d.join(PROPOSER_KEY_FILE).exists(), "no key without a live token");
    // A live token and no key: the status read creates it and returns it.
    let made = key_after_status_read(&standing(), &d, None).expect("the status read creates the key");
    // The gate's reader now sees the same key.
    let gate = crate::validator::read_proposer_pubkey(&d).expect("the gate reads the key");
    assert_eq!(gate, hex0x(&made), "the gate sees the key the status read created");
    // A second read keeps it (never replaced) and returns the key it was given.
    let again = key_after_status_read(&standing(), &d, Some(made));
    assert_eq!(again, Some(made));
    assert_eq!(crate::validator::read_proposer_pubkey(&d).expect("key"), gate);
    // The wiring the test above stands in for, read from the shipped sources: the status read
    // and both NodeManager builders use `<app data>/node`; the gate reads proposer.key through
    // proposer_pubkey with a 30 s cache; node.rs creates no key.
    let enroll = include_str!("node_enroll.rs");
    let dir_fn = &enroll[enroll.find("fn node_data_dir(").expect("node_data_dir")..];
    let dir_fn = &dir_fn[..dir_fn.find("\n}\n").expect("end")];
    assert!(dir_fn.contains("app_data_dir()") && dir_fn.contains(".join(\"node\")"), "{dir_fn}");
    let node = include_str!("../../node.rs");
    let build = &node[node.find("pub fn build_node_state").expect("build_node_state")..];
    assert!(build.contains("let data_dir = data_root.join(\"node\");"), "in-app node dir");
    assert!(include_str!("svc_run.rs").contains("paths.data_root.join(\"node\"),"), "service node dir");
    let gate_fn = &node[node.find("fn mining_gate(&self)").expect("gate")..];
    let gate_fn = &gate_fn[..gate_fn.find("\n    }\n").expect("end")];
    assert!(gate_fn.contains("Duration::from_secs(30)"), "the gate's cache is 30 s");
    assert!(gate_fn.contains("self.proposer_pubkey()"), "the gate reads this node's key");
    assert!(node.contains("crate::validator::read_proposer_pubkey(&self.data_dir)"), "through the validator reader");
    assert!(!node.contains("ensure_proposer_key"), "node.rs creates no key (not a chain-touch change)");
    let _ = std::fs::remove_dir_all(&d);
}
