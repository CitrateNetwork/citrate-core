//! TOK1B B21: the in-app STARK membership mint. Red first: written before `membership_stark.rs`.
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

/// A scripted chain: the registry (state + events) for a tree holding `commitment` at `index` of
/// five leaves, the mint contract's message and scope, a head and a gas estimate.
struct Chain {
    leaves: Vec<m::Limbs>,
    seen: std::cell::RefCell<Vec<String>>,
}

fn sel(sig: &str) -> String {
    format!("0x{}", hex::encode(selector(sig)))
}

fn ok(v: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "result": v})
}

impl Chain {
    fn new(commitment: m::Limbs, index: usize) -> Self {
        let mut leaves: Vec<m::Limbs> = (0..4u8)
            .map(|i| MemberSeed::from_bytes(&mut [0x70 + i; 32]).commitment())
            .collect();
        leaves.insert(index, commitment);
        Chain {
            leaves,
            seen: Default::default(),
        }
    }
    fn log(&self) -> [u8; 32] {
        use sha3::{Digest as _, Keccak256};
        self.leaves.iter().fold([0u8; 32], |h, l| {
            let mut k = Keccak256::new();
            k.update(h);
            k.update(m::digest_to_bytes(l));
            k.finalize().into()
        })
    }
}

impl RpcTransport for Chain {
    fn call(&self, body: Value) -> Result<Value, crate::rpc::RpcError> {
        let method = body["method"].as_str().unwrap_or_default().to_string();
        let data = body["params"][0]["data"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        self.seen.borrow_mut().push(method.clone());
        let w32 = |b: [u8; 32]| ok(json!(hex32(&b)));
        let n = |v: u64| {
            let mut b = [0u8; 32];
            b[24..].copy_from_slice(&v.to_be_bytes());
            b
        };
        let s = &data[..data.len().min(10)];
        Ok(match method.as_str() {
            "eth_blockNumber" => ok(json!("0x10")),
            "eth_estimateGas" => ok(json!("0x989680")),
            "eth_getLogs" => {
                // CommitmentsAdded data (citrate-chain#622): firstIndex, bytes[] commitments,
                // bytes newRoot, bytes32 log.
                let k = self.leaves.len();
                let digest_bytes = |out: &mut Vec<u8>, d: &m::Limbs| {
                    out.extend_from_slice(&n(48));
                    out.extend_from_slice(&m::digest_to_bytes(d));
                    out.extend_from_slice(&[0u8; 16]);
                };
                let arr_size = 32 + 32 * k + 96 * k;
                let mut d = vec![];
                d.extend_from_slice(&n(0));
                d.extend_from_slice(&n(0x80));
                d.extend_from_slice(&n((0x80 + arr_size) as u64));
                d.extend_from_slice(&self.log());
                d.extend_from_slice(&n(k as u64));
                for i in 0..k {
                    d.extend_from_slice(&n((32 * k + 96 * i) as u64));
                }
                for l in &self.leaves {
                    digest_bytes(&mut d, l);
                }
                digest_bytes(&mut d, &m::tree::root(&self.leaves).expect("root"));
                ok(json!([{
                    "topics": [hex32(&registry::topic0(registry::ADDED_SIG)), hex32(&[0u8; 32]), hex32(&n(1))],
                    "data": format!("0x{}", hex::encode(d)),
                    "blockNumber": "0x1",
                }]))
            }
            "eth_call" if s == sel("commitmentRoot(address,uint8)") => {
                let mut b = vec![];
                b.extend_from_slice(&n(32));
                b.extend_from_slice(&n(48));
                b.extend_from_slice(&m::digest_to_bytes(
                    &m::tree::root(&self.leaves).expect("root"),
                ));
                b.extend_from_slice(&[0u8; 16]);
                ok(json!(format!("0x{}", hex::encode(b))))
            }
            "eth_call" if s == sel("commitmentCount(address,uint8)") => {
                w32(n(self.leaves.len() as u64))
            }
            "eth_call" if s == sel("commitmentLog(address,uint8)") => w32(self.log()),
            "eth_call" if s == sel("revocationCount(address,uint8)") => w32(n(0)),
            "eth_call" if s == sel("revocationLog(address,uint8)") => w32([0u8; 32]),
            "eth_call" if s == sel("membershipVerifier()") => {
                let mut b = [0u8; 32];
                b[12..].copy_from_slice(&[0x13; 20]);
                w32(b)
            }
            "eth_call" if s == sel("mintMessage(address,address)") => w32([0x3a; 32]),
            "eth_call" if s == sel("sbtScope()") => w32([0x5c; 32]),
            // MEMBER-TOKEN-064 (R9): the token's nonce, then the message bound to (token, nonce).
            "eth_call" if s == sel("reproofNonce(uint256)") => w32(n(2)),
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

fn mint_against_mock(s: &SeedStore<'_>, index: usize) -> (Vec<u8>, MintProof) {
    let c = s.open().expect("open").expect("seed").commitment();
    let rpc = RpcClient::with_transport(Chain::new(c, index));
    let mut stages = vec![];
    let out = prove_for(&rpc, &net(), s, &[0u8; 20], &[0x11; 20], &mut |st| {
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

/// MEMBER-TOKEN-064 (R9): a re-proof proves against the same checked tree with the message the
/// verifier binds to (token, nonce), and builds `reprove(tokenId, p)` with the same tuple.
#[test]
fn a_reproof_proves_with_the_token_and_nonce_message_and_builds_reprove_calldata() {
    let dir = tmp("reproof");
    let kr = MemKeyring::default();
    let s = SeedStore::new(&dir, &kr);
    s.create().expect("create");
    let c = s.open().expect("open").expect("seed").commitment();
    let rpc = RpcClient::with_transport(Chain::new(c, 1));
    let mut id = [0u8; 32];
    id[31] = 7;
    let mut stages = vec![];
    let (calldata, proof) =
        prove_reproof_for(&rpc, &net(), &s, &[0u8; 20], &id, &mut |st| stages.push(st))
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
    // the same member, same tree: only the message differs from a mint proof's
    let (_, mint_proof) =
        prove_for(&rpc, &net(), &s, &[0u8; 20], &[0x11; 20], &mut |_| {}).expect("mint proof");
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
    let rpc = RpcClient::with_transport(Chain::new(outsider, 0));
    let mut stages = vec![];
    let e = prove_for(&rpc, &net(), &s, &[0u8; 20], &[0x11; 20], &mut |st| {
        stages.push(st)
    })
    .expect_err("refused");
    assert!(e.contains("no membership identity"), "{e}");
    s.create().expect("create");
    let mut stages = vec![];
    let e = prove_for(&rpc, &net(), &s, &[0u8; 20], &[0x11; 20], &mut |st| {
        stages.push(st)
    })
    .expect_err("refused");
    assert!(e.contains("not registered"), "{e}");
    assert!(
        !stages.contains(&Stage::Proving),
        "no proving work for an identity outside the tree"
    );
    let _ = std::fs::remove_dir_all(&dir);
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
