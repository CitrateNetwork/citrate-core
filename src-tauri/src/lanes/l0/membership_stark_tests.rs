//! TOK1B B21: the in-app STARK membership mint. Red first: written before `membership_stark.rs`.
//! PROVE-066: the mint section was rewritten red first for the identity-path proof.
use super::*;
use crate::custody::CustodyError;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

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
    let d = std::env::temp_dir().join(format!("membership-stark-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("dir");
    d
}

fn hex32(b: &[u8; 32]) -> String {
    format!("0x{}", hex::encode(b))
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

const REGISTRY: &str = "0x00000000000000000000000000000000000a7e57";
const MINT: &str = "0x0000000000000000000000000000000000005b72";

fn net() -> StarkMembership {
    serde_json::from_value(json!({
        "verifierPrecompile": VERIFIER_PRECOMPILE,
        "airId": mint::AIR_ID,
        "paramSet": mint::param_set(),
        "mintContract": MINT,
        "attestorRegistry": REGISTRY,
        "credScope": 1,
        "registryFromBlock": 0
    }))
    .expect("starkMembership parses")
}

// ------------------------------------------------------------------------------ the gate

#[test]
fn a_network_without_0x0131_fails_closed() {
    assert_eq!(gate(None).err(), Some(NO_VERIFIER.to_string()));
    // Every network this build ships today predates the STARK genesis: none may open the mint.
    for p in crate::network_profile::profiles().expect("profiles") {
        if p.stark_membership.is_none() {
            assert_eq!(
                gate(p.stark_membership.as_ref()).err(),
                Some(NO_VERIFIER.to_string()),
                "{}",
                p.id
            );
        }
    }
}

#[test]
fn the_gate_refuses_another_verifier_air_or_parameter_set() {
    let good = net();
    assert!(gate(Some(&good)).is_ok());
    let mut other = good.clone();
    other.verifier_precompile = "0x0000000000000000000000000000000000000108".into();
    assert!(gate(Some(&other)).is_err());
    let mut air = good.clone();
    air.air_id = mint::AIR_ID + 1;
    assert!(gate(Some(&air)).is_err());
    let mut params = good.clone();
    params.param_set = "B-conjectured/v1".into();
    assert!(gate(Some(&params)).is_err());
}

#[test]
fn stark_membership_refuses_unknown_keys() {
    let mut v = serde_json::to_value(json!({
        "verifierPrecompile": VERIFIER_PRECOMPILE, "airId": 1, "paramSet": "x", "mintContract": MINT,
        "attestorRegistry": REGISTRY, "credScope": 1, "registryFromBlock": 0
    }))
    .expect("json");
    v["skipVerify"] = json!(true);
    assert!(serde_json::from_value::<StarkMembership>(v).is_err());
}

// ------------------------------------------------------------------------------ the sealed seed

#[test]
fn identity_is_created_once_sealed_and_reopens_to_the_same_commitment() {
    let dir = tmp("create");
    let kr = MemKeyring::default();
    let s = SeedStore::new(&dir, &kr);
    assert_eq!(s.view().expect("view"), IdentityView { commitment: None });
    let c = s.create().expect("create");
    let shown = s.view().expect("view").commitment.expect("commitment");
    assert_eq!(shown, hex_digest(&c));
    assert_eq!(shown.len(), 2 + 96, "a 12-limb digest is 48 bytes");
    assert!(
        s.create().is_err(),
        "an identity is never replaced silently"
    );
    let seed = s.open().expect("open").expect("seed");
    let raw = *seed.expose_for_sealing();
    // At rest: the sealed file never holds the seed in clear.
    let file = std::fs::read(dir.join("member-seed.sealed")).expect("file");
    assert!(file.starts_with(b"CITRMSD\0"));
    assert!(!contains(&file, &raw));
    // Another keyring (another device) cannot open it.
    let other = MemKeyring::default();
    assert!(SeedStore::new(&dir, &other).open().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

// ------------------------------------------------------------------------------ IPC boundary

/// The seed and secret never cross IPC: every value a command returns or emits is one of these
/// types; serialize them for a real identity and look for the seed in every encoding.
#[test]
fn the_seed_never_appears_in_anything_a_command_returns_or_emits() {
    let dir = tmp("ipc");
    let kr = MemKeyring::default();
    let s = SeedStore::new(&dir, &kr);
    s.create().expect("create");
    let seed = s.open().expect("open").expect("seed");
    let raw = *seed.expose_for_sealing();
    let encodings = [
        hex::encode(raw),
        hex::encode(raw).to_uppercase(),
        format!("{:?}", raw.to_vec()),
        serde_json::to_string(&raw.to_vec()).expect("json"),
    ];
    let mut wire = vec![serde_json::to_string(&s.view().expect("view")).expect("json")];
    for stage in [
        Stage::ReadingChain,
        Stage::TreeChecked,
        Stage::Proving,
        Stage::SelfChecked,
        Stage::AwaitingApproval,
    ] {
        wire.push(serde_json::to_string(&ProgressEvent { stage }).expect("json"));
    }
    let (calldata, proof) = mint_against_mock(&s, 2);
    wire.push(hex::encode(&calldata));
    wire.push(hex::encode(&proof.proof));
    for w in &wire {
        for e in &encodings {
            assert!(
                !w.contains(e.as_str()),
                "the seed crossed the bridge: {}",
                &w[..w.len().min(120)]
            );
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Source check: the three commands take only the app handle and public strings, return only the
/// public view types, and nothing outside this module's sealing path touches the seed bytes.
#[test]
fn commands_take_and_return_no_secret_types() {
    let src = include_str!("membership_stark.rs");
    let mut n = 0;
    for chunk in src.split("#[tauri::command]").skip(1) {
        let sig = &chunk[..chunk.find('{').expect("body")];
        n += 1;
        for bad in ["MemberSeed", "Secret", "seed", "secret", "Vec<u8>", "[u8"] {
            assert!(
                !sig.contains(bad),
                "a command signature mentions {bad}: {sig}"
            );
        }
        assert!(
            sig.contains("Result<IdentityView, String>"),
            "unexpected return type: {sig}"
        );
    }
    assert_eq!(
        n, 2,
        "membership_stark has exactly two commands (identity, identity_create); no mint command"
    );
    assert_eq!(
        src.matches("expose_for_sealing").count(),
        1,
        "the seed bytes are read only to seal them"
    );
    // No other file in the app reads the seed bytes.
    let lib = include_str!("../../lib.rs");
    assert!(!lib.contains("expose_for_sealing"));
}

// ------------------------------------------------------------------------------ the mint

/// A scripted chain (PROVE-066): the registry's four path reads (`commitmentRoot`, `rootStatus`,
/// `commitmentCount`, `commitmentInfo`) for a tree holding `commitment` at `index` of five leaves,
/// and the mint contract's message and scope. It answers no `eth_getLogs`: the mint never scans
/// the registry's events.
struct Chain {
    leaves: Vec<m::Limbs>,
    /// The root before the latest batch, when one replaced it (posted, then superseded).
    prev_root: Option<m::Limbs>,
    /// The registry has revoked the member's commitment.
    revoked: bool,
    seen: std::cell::RefCell<Vec<String>>,
}

fn sel(sig: &str) -> String {
    format!("0x{}", hex::encode(selector(sig)))
}

fn ok(v: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "result": v})
}

fn n32(v: u64) -> [u8; 32] {
    let mut b = [0u8; 32];
    b[24..].copy_from_slice(&v.to_be_bytes());
    b
}

const SUPERSEDED_AT: u64 = 1_766_000_000;

impl Chain {
    fn new(commitment: m::Limbs, index: usize) -> Self {
        let mut leaves: Vec<m::Limbs> = (0..4u8)
            .map(|i| MemberSeed::from_bytes(&mut [0x70 + i; 32]).commitment())
            .collect();
        leaves.insert(index, commitment);
        Chain {
            leaves,
            prev_root: None,
            revoked: false,
            seen: Default::default(),
        }
    }
    fn root(&self) -> m::Limbs {
        m::tree::root(&self.leaves).expect("root")
    }
    /// What identity serves for the leaf at `index` (its view of the chain's current tree).
    fn hint(&self, index: usize) -> PathHint {
        let p = m::tree::path(&self.leaves, index).expect("path");
        PathHint {
            commitment: m::digest_to_bytes(&self.leaves[index]),
            leaf_index: index as u64,
            root: m::digest_to_bytes(&self.root()),
            siblings: p.siblings.iter().map(m::digest_to_bytes).collect(),
            path_index: p.index as u64,
        }
    }
    /// The attestor posts another batch: the root identity served is superseded.
    fn post_batch(&mut self) {
        self.prev_root = Some(self.root());
        self.leaves
            .push(MemberSeed::from_bytes(&mut [0x7f; 32]).commitment());
    }
    fn read(&self, s: &str) -> usize {
        self.seen
            .borrow()
            .iter()
            .filter(|x| x.as_str() == s)
            .count()
    }
}

/// The 48-byte `bytes` argument after (address, uint8) in a registry call's data.
fn digest_arg(data: &str) -> m::Limbs {
    let args = hex::decode(&data[10..]).expect("hex");
    assert_eq!(&args[64..96], &n32(0x60)[..], "the bytes argument's offset");
    assert_eq!(&args[96..128], &n32(48)[..], "a 48-byte digest");
    assert!(args[176..].iter().all(|&b| b == 0), "right-padded");
    assert_eq!(args.len(), 192, "head, length, one padded digest");
    m::digest_from_bytes(&<[u8; 48]>::try_from(&args[128..176]).expect("48")).expect("canonical")
}

impl RpcTransport for Chain {
    fn call(&self, body: Value) -> Result<Value, crate::rpc::RpcError> {
        let method = body["method"].as_str().unwrap_or_default().to_string();
        let data = body["params"][0]["data"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let s = data[..data.len().min(10)].to_string();
        self.seen.borrow_mut().push(if method == "eth_call" {
            s.clone()
        } else {
            method.clone()
        });
        let w32 = |b: [u8; 32]| ok(json!(hex32(&b)));
        let words = |ws: &[[u8; 32]]| ok(json!(format!("0x{}", hex::encode(ws.concat()))));
        Ok(match method.as_str() {
            "eth_call" if s == sel("commitmentRoot(address,uint8)") => {
                let mut b = vec![];
                b.extend_from_slice(&n32(32));
                b.extend_from_slice(&n32(48));
                b.extend_from_slice(&m::digest_to_bytes(&self.root()));
                b.extend_from_slice(&[0u8; 16]);
                ok(json!(format!("0x{}", hex::encode(b))))
            }
            "eth_call" if s == sel("rootStatus(address,uint8,bytes)") => {
                let r = digest_arg(&data);
                let (known, at) = if r == self.root() {
                    (1, 0)
                } else if Some(r) == self.prev_root {
                    (1, SUPERSEDED_AT)
                } else {
                    (0, 0)
                };
                words(&[n32(known), n32(at)])
            }
            "eth_call" if s == sel("commitmentCount(address,uint8)") => {
                w32(n32(self.leaves.len() as u64))
            }
            "eth_call" if s == sel("commitmentInfo(address,uint8,bytes)") => {
                let c = digest_arg(&data);
                let args = hex::decode(&data[10..]).expect("hex");
                if self.leaves.contains(&c) {
                    let attestor = <[u8; 32]>::try_from(&args[..32]).expect("word");
                    words(&[attestor, n32(1), n32(self.revoked as u64)])
                } else {
                    words(&[[0u8; 32], n32(0), n32(0)])
                }
            }
            "eth_call" if s == sel("membershipVerifier()") => {
                let mut b = [0u8; 32];
                b[12..].copy_from_slice(&[0x13; 20]);
                w32(b)
            }
            "eth_call" if s == sel("mintMessage(address,address)") => w32([0x3a; 32]),
            "eth_call" if s == sel("sbtScope()") => w32([0x5c; 32]),
            // MEMBER-TOKEN-064 (R9): the token's nonce, then the message bound to (token, nonce).
            "eth_call" if s == sel("reproofNonce(uint256)") => w32(n32(2)),
            "eth_call" if s == sel("reproofMessage(address,uint256,uint256)") => {
                // the message is only for token 7 at nonce 2
                let args = &data[10..];
                assert!(
                    args.ends_with(&format!("{:064x}{:064x}", 7, 2)),
                    "message read for token 7 at nonce 2"
                );
                w32([0x4b; 32])
            }
            _ => json!({"error": {"message": format!("unscripted {method} {s}")}}),
        })
    }
}

const ATTESTOR: [u8; 20] = [0xa7; 20];

fn mint_against_mock(s: &SeedStore<'_>, index: usize) -> (Vec<u8>, MintProof) {
    let c = s.open().expect("open").expect("seed").commitment();
    let chain = Chain::new(c, index);
    let hint = chain.hint(index);
    let rpc = RpcClient::with_transport(chain);
    let mut stages = vec![];
    let out = prove_for(&rpc, &net(), s, &ATTESTOR, &hint, &[0x11; 20], &mut |st| {
        stages.push(st)
    })
    .expect("proof made");
    // Proving stops at the self-check: what is sent (the member PQAccount's sponsored UserOp) is
    // built by membership_pq_mint, never here.
    assert_eq!(
        stages,
        vec![
            Stage::ReadingChain,
            Stage::TreeChecked,
            Stage::Proving,
            Stage::SelfChecked
        ]
    );
    out
}

#[test]
fn a_mint_proves_against_the_registry_and_builds_the_0x0131_checked_mint_calldata() {
    let dir = tmp("mint");
    let kr = MemKeyring::default();
    let s = SeedStore::new(&dir, &kr);
    s.create().expect("create");
    let (calldata, proof) = mint_against_mock(&s, 3);
    // The same check 0x0131 runs accepts the proof.
    m::verify_precompile_input(&mint::precompile_input(&proof)).expect("0x0131 accepts");
    assert_eq!(&calldata[..4], &mint::mint_selector()[..]);
    assert_eq!(
        &calldata[4..36],
        &word_addr(&[0x11; 20])[..],
        "minted to `to`"
    );
    assert!(
        calldata.len() < (1 << 20),
        "mint calldata is under the 1 MiB rule"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// PROVE-066: identity's path is confirmed with four cheap registry reads; there is no event scan
/// and no head read, so the cost does not grow with the chain.
#[test]
fn a_mint_confirms_identitys_path_with_four_registry_reads_and_no_log_scan() {
    let dir = tmp("cheap");
    let kr = MemKeyring::default();
    let s = SeedStore::new(&dir, &kr);
    let c = s.create().expect("create");
    let chain = Chain::new(c, 1);
    let hint = chain.hint(1);
    let rpc = RpcClient::with_transport(chain);
    prove_for(&rpc, &net(), &s, &ATTESTOR, &hint, &[0x11; 20], &mut |_| {}).expect("proof");
    let chain = rpc.transport();
    for g in [
        "commitmentRoot(address,uint8)",
        "rootStatus(address,uint8,bytes)",
        "commitmentCount(address,uint8)",
        "commitmentInfo(address,uint8,bytes)",
    ] {
        assert_eq!(chain.read(&sel(g)), 1, "{g} read once");
    }
    assert_eq!(chain.read("eth_getLogs"), 0, "no registry event scan");
    assert_eq!(chain.read("eth_blockNumber"), 0, "no head read for a scan");
    for gone in [
        "commitmentLog(address,uint8)",
        "revocationCount(address,uint8)",
        "revocationLog(address,uint8)",
    ] {
        assert_eq!(chain.read(&sel(gone)), 0, "{gone} is a scan check only");
    }
    // Source check: the module has no log scan left to fall back to.
    let src = include_str!("membership_stark.rs");
    for bad in ["get_logs", "eth_getLogs", "registry_from_block", "LOG_PAGE"] {
        assert!(!src.contains(bad), "membership_stark still scans ({bad})");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// MEMBER-TOKEN-064 (R9): a re-proof proves against the same checked path with the message the
/// verifier binds to (token, nonce), and builds `reprove(tokenId, p)` with the same tuple.
#[test]
fn a_reproof_proves_with_the_token_and_nonce_message_and_builds_reprove_calldata() {
    let dir = tmp("reproof");
    let kr = MemKeyring::default();
    let s = SeedStore::new(&dir, &kr);
    s.create().expect("create");
    let c = s.open().expect("open").expect("seed").commitment();
    let chain = Chain::new(c, 1);
    let hint = chain.hint(1);
    let rpc = RpcClient::with_transport(chain);
    let mut id = [0u8; 32];
    id[31] = 7;
    let mut stages = vec![];
    let (calldata, proof) = prove_reproof_for(&rpc, &net(), &s, &ATTESTOR, &hint, &id, &mut |st| {
        stages.push(st)
    })
    .expect("re-proof made");
    assert_eq!(
        stages,
        vec![
            Stage::ReadingChain,
            Stage::TreeChecked,
            Stage::Proving,
            Stage::SelfChecked
        ]
    );
    m::verify_precompile_input(&mint::precompile_input(&proof)).expect("0x0131 accepts");
    assert_eq!(&calldata[..4], &mint::reprove_selector()[..]);
    assert_eq!(&calldata[4..36], &id[..]);
    assert_eq!(
        rpc.transport().read("eth_getLogs"),
        0,
        "no scan for a re-proof"
    );
    // the same member, same path: only the message differs from a mint proof's
    let (_, mint_proof) = prove_for(&rpc, &net(), &s, &ATTESTOR, &hint, &[0x11; 20], &mut |_| {})
        .expect("mint proof");
    assert_eq!(proof.statement.root, mint_proof.statement.root);
    assert_eq!(proof.statement.nullifier, mint_proof.statement.nullifier);
    assert_ne!(
        proof.statement.message, mint_proof.statement.message,
        "the proof carries the re-proof message, not the mint message"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_mint_without_an_identity_or_outside_the_tree_is_refused_before_proving() {
    let dir = tmp("none");
    let kr = MemKeyring::default();
    let s = SeedStore::new(&dir, &kr);
    let outsider = MemberSeed::from_bytes(&mut [0x99; 32]).commitment();
    let chain = Chain::new(outsider, 0);
    let hint = chain.hint(0);
    let rpc = RpcClient::with_transport(chain);
    let mut stages = vec![];
    let e = prove_for(&rpc, &net(), &s, &ATTESTOR, &hint, &[0x11; 20], &mut |st| {
        stages.push(st)
    })
    .expect_err("refused");
    assert!(e.to_string().contains("no membership identity"), "{e}");
    s.create().expect("create");
    let mut stages = vec![];
    let e = prove_for(&rpc, &net(), &s, &ATTESTOR, &hint, &[0x11; 20], &mut |st| {
        stages.push(st)
    })
    .expect_err("refused");
    // identity's path is for another commitment: refused by name, before any chain read.
    assert_eq!(e, ProveError::NotConfirmed(PathError::NotOurs));
    assert_eq!(e.to_string(), NOT_CONFIRMED);
    assert!(
        !stages.contains(&Stage::Proving),
        "no proving work for an identity outside the tree"
    );
    assert_eq!(rpc.transport().seen.borrow().len(), 0, "nothing read");
    let _ = std::fs::remove_dir_all(&dir);
}

/// identity served a path against a root the attestor has since replaced: refused by name before
/// proving, and the member sees the plain sentence, never the reason code.
#[test]
fn a_superseded_or_unposted_root_or_a_revoked_leaf_is_refused_before_proving() {
    let dir = tmp("stale");
    let kr = MemKeyring::default();
    let s = SeedStore::new(&dir, &kr);
    let c = s.create().expect("create");
    let refuse = |chain: Chain, hint: &PathHint| {
        let rpc = RpcClient::with_transport(chain);
        let mut stages = vec![];
        let e = prove_for(&rpc, &net(), &s, &ATTESTOR, hint, &[0x11; 20], &mut |st| {
            stages.push(st)
        })
        .expect_err("refused");
        assert_eq!(
            stages,
            vec![Stage::ReadingChain],
            "stopped before the tree check"
        );
        assert_eq!(e.to_string(), NOT_CONFIRMED);
        match e {
            ProveError::NotConfirmed(p) => p,
            other => panic!("not a path refusal: {other:?}"),
        }
    };
    // A later batch superseded the root identity served.
    let mut chain = Chain::new(c, 2);
    let hint = chain.hint(2);
    chain.post_batch();
    assert_eq!(refuse(chain, &hint), PathError::StaleRoot);
    // identity is ahead of the chain: its root is not posted yet.
    let mut ahead = Chain::new(c, 2);
    ahead.post_batch();
    let hint = ahead.hint(2);
    let behind = Chain::new(c, 2);
    assert_eq!(refuse(behind, &hint), PathError::UnknownRoot);
    // The registry has revoked the commitment.
    let mut chain = Chain::new(c, 2);
    chain.revoked = true;
    let hint = chain.hint(2);
    assert_eq!(refuse(chain, &hint), PathError::Revoked);
    // A tampered sibling never reaches the chain.
    let chain = Chain::new(c, 2);
    let mut hint = chain.hint(2);
    hint.siblings[4][47] ^= 1;
    assert_eq!(refuse(chain, &hint), PathError::PathMismatch);
    let _ = std::fs::remove_dir_all(&dir);
}

/// identity's answer becomes the hint: a transport fault is a plain failure, an answer without a
/// usable path is a named "not confirmed".
#[test]
fn identitys_answer_becomes_the_hint_or_a_named_refusal() {
    use crate::oidc::{AuthError, CodedError};
    let e = hint_from_identity(Err(CodedError {
        error: AuthError::Network,
        code: None,
    }))
    .expect_err("no answer");
    assert!(matches!(e, ProveError::Failed(_)), "{e:?}");
    assert!(e.to_string().contains("could not reach"), "{e}");
    let e = hint_from_identity(Ok(
        json!({"status": "queued", "commitment": format!("0x{}", "11".repeat(48))}).to_string(),
    ))
    .expect_err("no path yet");
    assert_eq!(e, ProveError::NotConfirmed(PathError::NoPath));
    let chain = Chain::new(MemberSeed::from_bytes(&mut [0x21; 32]).commitment(), 0);
    let h = chain.hint(0);
    let body = json!({
        "status": "committed", "kycStatus": "verified",
        "commitment": format!("0x{}", hex::encode(h.commitment)),
        "attestor": format!("0x{}", hex::encode(ATTESTOR)), "scope": 1,
        "leafIndex": h.leaf_index, "root": format!("0x{}", hex::encode(h.root)),
        "siblings": h.siblings.iter().map(|d| format!("0x{}", hex::encode(d))).collect::<Vec<_>>(),
        "pathIndex": h.path_index,
    });
    assert_eq!(hint_from_identity(Ok(body.to_string())).expect("hint"), h);
}

// ------------------------------------------------------------------------------ PQ-only mint

/// LEAD DECISION 2026-12-10 (PQ-mandatory; owner R3.1: an EOA only bootstraps a PQAccount): the
/// app never sends a membership mint as a plain secp256k1 wallet transaction. The only member mint
/// is the member PQAccount's sponsored UserOp (membership_pq_mint, citrate-core#1645). So no IPC
/// command, ACL entry or webview call can mint from the wallet EOA: an `invoke` of the old command
/// is refused by Tauri as an unknown, unpermitted command.
#[test]
fn the_ipc_refuses_a_mint_from_the_wallet_eoa() {
    let registry = crate::commands::registry_source();
    let acl = crate::commands::acl_source();
    assert!(
        !registry.contains("membership_stark_mint"),
        "a wallet-EOA mint command is registered"
    );
    assert!(
        !acl.contains("\"membership_stark_mint\""),
        "a wallet-EOA mint command is permitted"
    );
    let src = include_str!("membership_stark.rs");
    for bad in [
        "IntentKind::Transaction",
        "estimate_gas",
        "SignatureIntent",
        "address_auto_unlocked",
    ] {
        assert!(
            !src.contains(bad),
            "membership_stark builds or signs a wallet transaction ({bad})"
        );
    }
    let ts = include_str!("../../../../src/identity/starkMembership.ts");
    assert!(
        !ts.contains("membership_stark_mint"),
        "the webview still calls a wallet-EOA mint"
    );
}

/// The mint reads chain state (registry events and roots, the mint message and scope) from the
/// ACTIVE network profile's RPC, never the fixed default RPC: on another network the default would
/// prove against the wrong registry. A profile without a checked RPC refuses.
#[test]
fn the_mint_reads_the_active_profiles_rpc_not_the_default() {
    const SOAK_RPC: &str = "https://rpc-soak.citrate.ai";
    let p = crate::network_profile::shipped_profile_with("genesis-2026-12", |r| {
        r["rpcUrl"] = json!(SOAK_RPC);
    })
    .expect("parses");
    assert_eq!(p.ready().expect("ready").rpc_url, SOAK_RPC);
    assert_eq!(chain_rpc_url(&p).expect("rpc"), SOAK_RPC);
    assert_ne!(chain_rpc_url(&p).expect("rpc"), crate::rpc::CITRATE_RPC_URL);
    let shipped =
        crate::network_profile::shipped_profile_with("genesis-2026-12", |_| {}).expect("parses");
    assert_eq!(
        chain_rpc_url(&shipped).expect("rpc"),
        shipped.ready().expect("ready").rpc_url
    );
    let none = crate::network_profile::shipped_profile_with("genesis-2026-12", |r| {
        r.as_object_mut().expect("object").remove("rpcUrl");
    })
    .expect("parses");
    let e = chain_rpc_url(&none).expect_err("no RPC refuses");
    assert!(e.contains("RPC"), "{e}");
    let src = include_str!("membership_stark.rs");
    assert!(
        !src.contains("RpcClient::citrate()"),
        "membership_stark reads the fixed default RPC"
    );
}
