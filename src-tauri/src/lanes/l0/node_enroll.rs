//! L0-WP36 (PRODUCE-EARN-064, owner 2026-12-20): enroll this node as the member's TOK1B producer,
//! so it produces and earns with no extra lift beyond the member's approvals.
//!
//! **What the chain asks (citrate-chain e604d67a, read at the code).** On a TOK1B genesis any node
//! may seal blocks, but a block's consensus share is paid only when the proposer's ed25519 key K
//! resolves in `ValidatorRegistryV2`: `keyHolderOf(K)` is the member token t, `keySetOf(t)` is live
//! with `edKey == K`, `MemberSBTv2.ownerOf(t)` is the block's coinbase, that owner has code, and t
//! is live (`core/execution/src/tok1b_settlement.rs::resolve_operator_owner`, called from
//! `executor/mergeset.rs`). No bond is read for the payout; the `NodeGrantPool` bond feeds weight
//! only. So enrollment needs a live member token and nothing else:
//!
//! 1. `registerNode(nodeKey, sig, t, 0, HomeDevice)`: nodeKey is this node's proposer key (its
//!    `proposer.key` seed), `sig` its ed25519 signature over
//!    `registerNodeDigest`. The node key and the validator key burn in separate namespaces
//!    (`nodeIdUsed`, `_useKey`), so one key serves both.
//! 2. `bindKeys(t, nodeId, edKey, edSig, [vrfX, vrfY, r, s], mldsaPk, mldsaPop)`: the ed25519 key,
//!    the P-256 VRF key (derived from the same seed exactly as the node derives it) and the node's
//!    own ML-DSA-65 consensus key each sign ONE `bindKeysDigest`. The ML-DSA key is made and kept by
//!    the node binary (`citrate-node validator pq-keygen --mint`, `<data dir>/proposer.mldsa.key`,
//!    0600); Core never sees it and checks the node's public output against its own digest and keys
//!    before using it.
//!
//! Both calls must come from the token holder, the member's PQAccount (lead decision D1: the
//! PQAccount is holder and payee everywhere), so each goes as one sponsored member-account call
//! through `pq_call` (HIC-1: the member approves each in the wallet review; nothing is signed by
//! the account without that approval). The node's own signatures here are proofs of key
//! possession over public digests, made from the node's key files; they move nothing.
//!
//! **Network precondition.** `bindKeys` checks the VRF signature through the P-256 verifier at
//! [`P256_VERIFIER`] (`contracts/src/aa/lib/webauthn/P256.sol`). Without code there the check
//! fails and every `bindKeys` reverts, so Core does not ask for approvals until it exists
//! ([`EnrollState::NetworkNotOpen`]).
//!
//! **Which contracts.** The only pinned address is the membership token the active network profile
//! already names (`starkMembership.mintContract`, `MemberSBTv2`), as in `node_grant`. The registry
//! is found through the chain's own sealed wiring: `MemberSBTv2.slasher()` is the
//! `ValidatorRegistryV2` (immutable in the token). A TOK1B network is one whose embedded book has
//! no r1007 `ValidatorRegistry` (the condition `mining_gate::network_hold` uses) and whose profile
//! names the membership token.
//!
//! **The producer key (UI-RECONCILE-066).** The node mints `proposer.key` only when it starts with
//! a valid coinbase (citrate-chain bcffc385 `node/src/main.rs`, `load_or_generate_proposer_key`),
//! and that same key becomes its checkpoint vote signer (`finality_driver::spawn`). The app passes
//! `--coinbase` only with `--mine`, armed only once enrolled, which needs the key: a loop. Core does
//! not start the node with a bare coinbase (it would vote once enrolled while still catching up);
//! it creates the key itself ([`ensure_proposer_key`]) in exactly the node's format (a 32-byte
//! ed25519 seed, 0600, never overwritten), and only once the member token is live ([`key_needed`]).
//!
//! **Data sources (Rule 7).** `MemberSBTv2.slasher/memberOf/isLive` and `ValidatorRegistryV2.nodes/
//! keySetOf/bindNonce` and `eth_getCode` of
//! the verifier, through the active profile's checked RPC; the node's `proposer.key` (read, never
//! returned, wiped after use); the node binary's `validator pq-keygen` public output.

use ed25519_dalek::{Signer as _, SigningKey};
use p256::ecdsa::signature::hazmat::PrehashSigner as _;
use p256::elliptic_curve::ops::ReduceNonZero as _;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};
use sha3::Keccak256;
use zeroize::Zeroizing;

use crate::rpc::{RpcClient, RpcTransport};

/// `ValidatorRegistryV2.REGISTER_NODE_TYPEHASH` preimage.
pub const REGISTER_NODE_TYPE: &str = "RegisterNode(uint256 chainId,address registry,uint256 tokenId,bytes32 instId,bytes32 nodeKey,uint8 nodeClass)";
/// `ValidatorRegistryV2.BIND_KEYS_TYPEHASH` preimage.
pub const BIND_KEYS_TYPE: &str = "BindKeys(uint256 chainId,address registry,uint256 tokenId,bytes32 nodeId,bytes32 edKey,bytes32 vrfKeyHash,bytes32 mldsaPkHash,uint256 nonce)";
/// `ValidatorRegistryV2.nodeIdOf` tag.
pub const NODE_ID_TAG: &[u8] = b"citrate/node-id/v1";
/// citrate-chain `core/consensus/src/ecvrf.rs::secret_to_scalar` domain tag.
pub const VRF_KEY_TAG: &[u8] = b"ECVRF-P256-KEY-DERIVATION";
/// `ValidatorRegistryV2.NodeClass.HomeDevice`: a member's node on its own hardware.
pub const NODE_CLASS_HOME_DEVICE: u8 = 0;
/// `ValidatorRegistryV2.MLDSA_PUBKEY_LEN` / `MLDSA_SIG_LEN`.
pub const MLDSA_PK_LEN: usize = 1952;
pub const MLDSA_SIG_LEN: usize = 3309;
/// The P-256 verifier `P256.verifySignature` calls (Daimo p256-verifier, a fixed CREATE2 address).
pub const P256_VERIFIER: [u8; 20] = [
    0xc2, 0xb7, 0x81, 0x04, 0x90, 0x7f, 0x72, 0x2d, 0xab, 0xac, 0x4c, 0x69, 0xf8, 0x26, 0xa5, 0x22,
    0xb2, 0x75, 0x4d, 0xe4,
];
/// The node's proposer key file in its data dir (citrate-chain WP-11).
pub const PROPOSER_KEY_FILE: &str = "proposer.key";

// Selectors, drift-tested against keccak256 of the signature.
/// `registerNode(bytes32,bytes,uint256,bytes32,uint8)`.
pub const REGISTER_NODE: [u8; 4] = [0xb8, 0xcd, 0xbc, 0xfe];
/// `bindKeys(uint256,bytes32,bytes32,bytes,uint256[4],bytes,bytes)`.
pub const BIND_KEYS: [u8; 4] = [0x14, 0x62, 0xd2, 0x46];
/// `MemberSBTv2.memberOf(address)`.
pub const MEMBER_OF: [u8; 4] = [0x3b, 0x4c, 0x98, 0x91];
/// `MemberSBTv2.isLive(uint256)`.
pub const IS_LIVE: [u8; 4] = [0x27, 0x50, 0x74, 0x58];
/// `ValidatorRegistryV2.nodes(bytes32)`.
pub const NODES: [u8; 4] = [0xd8, 0x6e, 0x69, 0x7d];
/// `ValidatorRegistryV2.keySetOf(uint256)`.
pub const KEY_SET_OF: [u8; 4] = [0x22, 0x7f, 0x4e, 0x1b];
/// `ValidatorRegistryV2.bindNonce(uint256)`.
pub const BIND_NONCE: [u8; 4] = [0x2a, 0xc5, 0x50, 0x94];
/// `MemberSBTv2.slasher()`: the `ValidatorRegistryV2`.
pub const SLASHER: [u8; 4] = [0xb1, 0x34, 0x42, 0x71];

fn keccak(b: &[u8]) -> [u8; 32] {
    Keccak256::digest(b).into()
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

fn word_u64(v: u64) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&v.to_be_bytes());
    w
}

fn word_addr(a: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

/// `0x` + 40 hex -> 20 bytes.
pub fn parse_addr(s: &str) -> Result<[u8; 20], String> {
    let raw = s.strip_prefix("0x").unwrap_or(s);
    let b = hex::decode(raw).map_err(|_| format!("{s} is not an address"))?;
    <[u8; 20]>::try_from(b.as_slice()).map_err(|_| format!("{s} is not an address"))
}

/// `0x` + up to 64 hex -> a 32-byte big-endian word.
pub fn parse_word(s: &str) -> Result<[u8; 32], String> {
    let raw = s.strip_prefix("0x").unwrap_or(s);
    let b = hex::decode(raw).map_err(|_| format!("{s} is not hex"))?;
    let start = 32usize
        .checked_sub(b.len())
        .ok_or_else(|| format!("{s} is longer than 32 bytes"))?;
    let mut w = [0u8; 32];
    w[start..].copy_from_slice(&b);
    Ok(w)
}

// ------------------------------------------------------------------------------ the node's keys

/// The public keys of this node's key set (nothing secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeKeys {
    /// The ed25519 proposer key: node key, validator key and block-signing key.
    pub ed_key: [u8; 32],
    /// The ECVRF-P256 key, uncompressed affine coordinates.
    pub vrf_x: [u8; 32],
    pub vrf_y: [u8; 32],
}

fn vrf_scalar(seed: &[u8; 32]) -> Result<p256::NonZeroScalar, String> {
    let mut h = Sha256::new();
    h.update(VRF_KEY_TAG);
    h.update(seed);
    let hash = h.finalize();
    // citrate-chain `secret_to_scalar`: `Scalar::reduce_nonzero_bytes` of the SHA-256.
    let s = p256::Scalar::reduce_nonzero_bytes(p256::FieldBytes::from_slice(&hash));
    Option::from(p256::NonZeroScalar::new(s))
        .ok_or_else(|| "the VRF key derived to zero".to_string())
}

/// The node's public keys from its 32-byte `proposer.key` seed, derived exactly as citrate-chain
/// does (`crypto::block_signing_key_from_seed`, `ecvrf::derive_public_key`).
pub fn node_keys_from_seed(seed: &[u8; 32]) -> Result<NodeKeys, String> {
    use p256::elliptic_curve::sec1::ToEncodedPoint as _;
    let ed_key = crate::validator::proposer_pubkey_from_seed(seed);
    let pk = p256::PublicKey::from_secret_scalar(&vrf_scalar(seed)?);
    let pt = pk.to_encoded_point(false);
    let (Some(x), Some(y)) = (pt.x(), pt.y()) else {
        return Err("the VRF key is not an affine point".into());
    };
    let mut vrf_x = [0u8; 32];
    let mut vrf_y = [0u8; 32];
    vrf_x.copy_from_slice(x);
    vrf_y.copy_from_slice(y);
    Ok(NodeKeys {
        ed_key,
        vrf_x,
        vrf_y,
    })
}

/// ed25519 signature of the node key over a 32-byte digest (the registry verifies the digest bytes
/// as the message through precompile 0x0120).
pub fn ed_sign(seed: &[u8; 32], digest: &[u8; 32]) -> [u8; 64] {
    SigningKey::from_bytes(seed).sign(digest).to_bytes()
}

/// ECDSA-P256 signature `(r, s)` of the VRF key over the 32-byte digest as the message hash, with
/// low `s` (`P256.verifySignature` refuses `s > n/2`).
pub fn vrf_sign(seed: &[u8; 32], digest: &[u8; 32]) -> Result<([u8; 32], [u8; 32]), String> {
    let key = p256::ecdsa::SigningKey::from(vrf_scalar(seed)?);
    let sig: p256::ecdsa::Signature = key
        .sign_prehash(digest)
        .map_err(|e| format!("the VRF key could not sign: {e}"))?;
    let sig = sig.normalize_s().unwrap_or(sig);
    let (r, s) = sig.split_bytes();
    let mut rr = [0u8; 32];
    let mut ss = [0u8; 32];
    rr.copy_from_slice(&r);
    ss.copy_from_slice(&s);
    Ok((rr, ss))
}

/// Read the node's `proposer.key` seed and run `f` on it; the copy is wiped afterwards.
pub fn with_proposer_seed<T>(
    data_dir: &std::path::Path,
    f: impl FnOnce(&[u8; 32]) -> T,
) -> Result<T, String> {
    let bytes = Zeroizing::new(
        std::fs::read(data_dir.join(PROPOSER_KEY_FILE)).map_err(|_| {
            "this node has no producer key yet; Core creates it once your member token is live"
                .to_string()
        })?,
    );
    if bytes.len() != 32 {
        return Err(format!(
            "the node's producer key file is {} bytes, expected 32",
            bytes.len()
        ));
    }
    let mut seed = Zeroizing::new([0u8; 32]);
    seed.copy_from_slice(&bytes);
    Ok(f(&seed))
}

/// UI-RECONCILE-066: create this node's `proposer.key` in `data_dir` when it has none, exactly as
/// the node itself would (citrate-chain `load_or_generate_proposer_key`: 32 random bytes, the
/// ed25519 seed, mode 0600). `Ok(true)` when created, `Ok(false)` when a key is already there (the
/// node's or an earlier one: never replaced). The bytes are written to a temporary file first and
/// linked into place, which fails if a key appeared meanwhile, so the node never reads a partial
/// file and a key is never overwritten. Calls in one process are serialised by a lock and each
/// writes its own temp name (REV-065), so no call removes or links another's half-written file.
/// The node's data dir must exist (the node has started on this device once); Core does not create
/// it. The seed never leaves this function.
pub fn ensure_proposer_key(data_dir: &std::path::Path) -> Result<bool, String> {
    use rand::RngCore as _;
    use std::io::Write as _;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    // REV-065 (6450309343): node_enroll_status runs off the main thread, so two reads (the poll
    // and a card refresh) may run at once. One lock serialises them, and each call writes its own
    // temp name, so no call can remove or link another call's half-written file.
    static KEY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    static ERROR_LOGGED: AtomicBool = AtomicBool::new(false);
    let _guard = KEY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = data_dir.join(PROPOSER_KEY_FILE);
    if path.exists() {
        return Ok(false);
    }
    if !data_dir.is_dir() {
        return Err("the node has not started on this device yet, so it has no data folder for its producer key".into());
    }
    let mut seed = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng.fill_bytes(&mut seed[..]);
    // A temp name this call owns: created with create_new, and a name a stale file from an earlier
    // run already holds is skipped, never removed (it is not this call's file).
    let open_tmp = || -> std::io::Result<(std::path::PathBuf, std::fs::File)> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut last = std::io::Error::from(std::io::ErrorKind::AlreadyExists);
        for _ in 0..16 {
            let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp = data_dir.join(format!(
                ".{PROPOSER_KEY_FILE}.{}.{seq}.tmp",
                std::process::id()
            ));
            match options.open(&tmp) {
                Ok(f) => return Ok((tmp, f)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = e,
                Err(e) => return Err(e),
            }
        }
        Err(last)
    };
    let (tmp, linked) = match open_tmp() {
        Ok((tmp, mut f)) => {
            let written = f.write_all(&seed[..]).and_then(|()| f.sync_all());
            drop(f);
            let linked = written.and_then(|()| std::fs::hard_link(&tmp, &path));
            (Some(tmp), linked)
        }
        Err(e) => (None, Err(e)),
    };
    if let Some(tmp) = tmp {
        let _ = std::fs::remove_file(&tmp);
    }
    match linked {
        Ok(()) => {
            // The node prints the same note when it mints its own key (citrate-chain bcffc385).
            eprintln!(
                "[node-key] Core created this node's producer key ({PROPOSER_KEY_FILE} in the node data folder). It cannot be recovered from public data: back it up alongside noise.key."
            );
            Ok(true)
        }
        Err(_) if path.exists() => Ok(false),
        Err(e) => {
            // Logged once per run: a folder that cannot hold the key (for example no hard links on
            // exFAT) would otherwise repeat the same answer without a trace.
            if !ERROR_LOGGED.swap(true, Ordering::Relaxed) {
                eprintln!(
                    "[node-key] could not create this node's producer key: {:?}",
                    e.kind()
                );
            }
            Err(format!(
                "Core could not create this node's producer key ({})",
                e.kind()
            ))
        }
    }
}

/// UI-RECONCILE-066: the producer key is the missing piece: a live member token and no key (pure).
pub fn key_needed(s: &Standing, node_key: Option<&[u8; 32]>) -> bool {
    node_key.is_none() && s.token_id.is_some() && s.token_live
}

/// UI-RECONCILE-066: the key step of `node_enroll_status`. With a live member token and no key,
/// Core creates the key in `data_dir` ([`ensure_proposer_key`]) and returns the key read back;
/// otherwise the key it was given. This read is the only place Core creates the key: the mining
/// gate (`node.rs`, not changed for this) reads `proposer.key` from the same `<app data>/node`
/// folder on its next uncached read, at most 30 s later, so it never needs a coinbase-only start.
pub(crate) fn key_after_status_read(
    s: &Standing,
    data_dir: &std::path::Path,
    key: Option<[u8; 32]>,
) -> Option<[u8; 32]> {
    if key_needed(s, key.as_ref()) && ensure_proposer_key(data_dir).is_ok() {
        return node_key(data_dir);
    }
    key
}

// ------------------------------------------------------------------------------ digests + calldata

/// `ValidatorRegistryV2.nodeIdOf(nodeKey)`.
pub fn node_id_of(node_key: &[u8; 32]) -> [u8; 32] {
    let mut b = NODE_ID_TAG.to_vec();
    b.extend_from_slice(node_key);
    keccak(&b)
}

/// `ValidatorRegistryV2.registerNodeDigest(tokenId, instId, nodeKey, nodeClass)` at `chain_id`.
pub fn register_node_digest(
    chain_id: u64,
    registry: &[u8; 20],
    token_id: &[u8; 32],
    inst_id: &[u8; 32],
    node_key: &[u8; 32],
    node_class: u8,
) -> [u8; 32] {
    let mut b = Vec::with_capacity(7 * 32);
    b.extend_from_slice(&keccak(REGISTER_NODE_TYPE.as_bytes()));
    b.extend_from_slice(&word_u64(chain_id));
    b.extend_from_slice(&word_addr(registry));
    b.extend_from_slice(token_id);
    b.extend_from_slice(inst_id);
    b.extend_from_slice(node_key);
    b.extend_from_slice(&word_u64(u64::from(node_class)));
    keccak(&b)
}

/// `keccak256(abi.encode(vrfX, vrfY))`.
pub fn vrf_key_hash(x: &[u8; 32], y: &[u8; 32]) -> [u8; 32] {
    let mut b = [0u8; 64];
    b[..32].copy_from_slice(x);
    b[32..].copy_from_slice(y);
    keccak(&b)
}

/// `ValidatorRegistryV2.bindKeysDigest(...)` at `chain_id`.
#[allow(clippy::too_many_arguments)]
pub fn bind_keys_digest(
    chain_id: u64,
    registry: &[u8; 20],
    token_id: &[u8; 32],
    node_id: &[u8; 32],
    ed_key: &[u8; 32],
    vrf_hash: &[u8; 32],
    mldsa_pk_hash: &[u8; 32],
    nonce: u64,
) -> [u8; 32] {
    let mut b = Vec::with_capacity(9 * 32);
    b.extend_from_slice(&keccak(BIND_KEYS_TYPE.as_bytes()));
    b.extend_from_slice(&word_u64(chain_id));
    b.extend_from_slice(&word_addr(registry));
    b.extend_from_slice(token_id);
    b.extend_from_slice(node_id);
    b.extend_from_slice(ed_key);
    b.extend_from_slice(vrf_hash);
    b.extend_from_slice(mldsa_pk_hash);
    b.extend_from_slice(&word_u64(nonce));
    keccak(&b)
}

/// ABI tail of one `bytes` value: length word, then the data padded to 32.
fn abi_bytes(data: &[u8]) -> Vec<u8> {
    let mut out = word_u64(data.len() as u64).to_vec();
    out.extend_from_slice(data);
    let pad = (32 - data.len() % 32) % 32;
    out.extend_from_slice(&vec![0u8; pad]);
    out
}

/// `registerNode(nodeKey, sig, tokenId, 0, nodeClass)` calldata.
pub fn register_node_calldata(
    node_key: &[u8; 32],
    sig: &[u8; 64],
    token_id: &[u8; 32],
    node_class: u8,
) -> Vec<u8> {
    let mut out = REGISTER_NODE.to_vec();
    out.extend_from_slice(node_key);
    out.extend_from_slice(&word_u64(5 * 32)); // offset of `sig`
    out.extend_from_slice(token_id);
    out.extend_from_slice(&[0u8; 32]); // instId = 0: own hardware
    out.extend_from_slice(&word_u64(u64::from(node_class)));
    out.extend_from_slice(&abi_bytes(sig));
    out
}

/// Everything `bindKeys` takes.
#[derive(Debug, Clone)]
pub struct BindArgs {
    pub token_id: [u8; 32],
    pub node_id: [u8; 32],
    pub ed_key: [u8; 32],
    pub ed_sig: [u8; 64],
    /// x, y, r, s.
    pub vrf: [[u8; 32]; 4],
    pub mldsa_pk: Vec<u8>,
    pub mldsa_pop: Vec<u8>,
}

/// `bindKeys(tokenId, nodeId, edKey, edSig, vrf, mldsaPk, mldsaPop)` calldata.
pub fn bind_keys_calldata(a: &BindArgs) -> Vec<u8> {
    // Head: tokenId, nodeId, edKey, off(edSig), vrf[4] inline, off(pk), off(pop) = 10 words.
    let head_len = 10 * 32u64;
    let sig_tail = abi_bytes(&a.ed_sig);
    let pk_tail = abi_bytes(&a.mldsa_pk);
    let pop_tail = abi_bytes(&a.mldsa_pop);
    let mut out = BIND_KEYS.to_vec();
    out.extend_from_slice(&a.token_id);
    out.extend_from_slice(&a.node_id);
    out.extend_from_slice(&a.ed_key);
    out.extend_from_slice(&word_u64(head_len));
    for w in &a.vrf {
        out.extend_from_slice(w);
    }
    out.extend_from_slice(&word_u64(head_len + sig_tail.len() as u64));
    out.extend_from_slice(&word_u64(
        head_len + sig_tail.len() as u64 + pk_tail.len() as u64,
    ));
    out.extend_from_slice(&sig_tail);
    out.extend_from_slice(&pk_tail);
    out.extend_from_slice(&pop_tail);
    out
}

// ------------------------------------------------------------------------------ the node's ML-DSA key

/// The node binary's `validator pq-keygen` public output, checked.
#[derive(Debug, Clone)]
pub struct PqKeygenOut {
    pub mldsa_pk: Vec<u8>,
    pub mldsa_pop: Vec<u8>,
}

fn field_bytes(v: &Value, k: &str) -> Result<Vec<u8>, String> {
    let s = v
        .get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("the node's key output has no {k}"))?;
    hex::decode(s.strip_prefix("0x").unwrap_or(s))
        .map_err(|_| format!("the node's key output {k} is not hex"))
}

/// Parse and check `citrate-node validator pq-keygen` stdout (schema `citrate-validator-pq-key/1`)
/// against what Core computed itself: the same ed25519 and VRF keys, the same bind digest, and key
/// and proof lengths the registry accepts. Anything else is refused, so a node binary that derives
/// differently can never make Core send a `bindKeys` that would revert or bind the wrong keys.
pub fn check_pq_keygen(
    stdout: &str,
    keys: &NodeKeys,
    expected_digest_without_pk: impl Fn(&[u8; 32]) -> [u8; 32],
) -> Result<PqKeygenOut, String> {
    // The node may log before the JSON. The key output is the pretty-printed object that starts on
    // its own line (a line that is exactly `{`) and runs to the end of stdout; anything after it
    // makes the parse fail (fails closed).
    let start = stdout
        .find("\n{\n")
        .map(|i| i + 1)
        .or_else(|| stdout.starts_with("{\n").then_some(0))
        .ok_or_else(|| "the node printed no key output".to_string())?;
    let v: Value = serde_json::from_str(stdout[start..].trim())
        .map_err(|_| "the node's key output is not JSON".to_string())?;
    if v.get("schema").and_then(Value::as_str) != Some("citrate-validator-pq-key/1") {
        return Err("the node's key output has an unknown schema".into());
    }
    let ed = field_bytes(&v, "ed_key")?;
    let vx = field_bytes(&v, "vrf_x")?;
    let vy = field_bytes(&v, "vrf_y")?;
    if ed != keys.ed_key || vx != keys.vrf_x || vy != keys.vrf_y {
        return Err(
            "the node's producer keys differ from the ones Core derived; nothing was signed".into(),
        );
    }
    let pk = field_bytes(&v, "mldsa_pk")?;
    let pop = field_bytes(&v, "mldsa_pop")?;
    if pk.len() != MLDSA_PK_LEN || pop.len() != MLDSA_SIG_LEN {
        return Err("the node's ML-DSA-65 key or proof has the wrong length".into());
    }
    let digest = field_bytes(&v, "bind_digest")?;
    if digest != expected_digest_without_pk(&keccak(&pk)) {
        return Err(
            "the node signed another binding than the one Core prepared; nothing was signed".into(),
        );
    }
    Ok(PqKeygenOut {
        mldsa_pk: pk,
        mldsa_pop: pop,
    })
}

// ------------------------------------------------------------------------------ the chain read

/// This node's row in the registry (`nodes(nodeId)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeRow {
    pub token_id: [u8; 32],
    pub live: bool,
}

/// The token's key set (`keySetOf(t)`), the parts Core needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySetRow {
    pub node_id: [u8; 32],
    pub ed_key: [u8; 32],
    pub live: bool,
}

/// What the chain says about enrolling `holder`'s node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    /// The holder's member token, `None` when it holds none.
    pub token_id: Option<[u8; 32]>,
    pub token_live: bool,
    /// This node's registry row (`None`: never registered).
    pub node: Option<NodeRow>,
    pub key_set: Option<KeySetRow>,
    /// The registry's `bindKeys` replay counter for the token (`None`: the holder has no token,
    /// so there is nothing to bind).
    pub bind_nonce: Option<u64>,
    /// The P-256 verifier `bindKeys` needs has code.
    pub verifier_deployed: bool,
}

fn call<T: RpcTransport>(rpc: &RpcClient<T>, to: &str, data: Vec<u8>) -> Result<Vec<u8>, String> {
    rpc.eth_call(json!({ "to": to, "data": hex0x(&data) }))
        .map_err(|e| format!("the chain could not be read ({e})"))
}

fn word(ret: &[u8], i: usize) -> Result<[u8; 32], String> {
    ret.get(i * 32..i * 32 + 32)
        .and_then(|s| <[u8; 32]>::try_from(s).ok())
        .ok_or_else(|| "the chain answered a short value".to_string())
}

fn is_true(w: &[u8; 32]) -> bool {
    w[31] == 1 && w[..31].iter().all(|b| *b == 0)
}

fn small(w: &[u8; 32]) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&w[24..]);
    u64::from_be_bytes(b)
}

/// Read the standing of `holder` (the member's PQAccount) and of the node with `node_key`.
/// Any failed read is an error, never a default (unknown is not "not enrolled").
pub fn read_standing<T: RpcTransport>(
    rpc: &RpcClient<T>,
    sbt: &str,
    registry: &str,
    holder: &[u8; 20],
    node_key: Option<&[u8; 32]>,
) -> Result<Standing, String> {
    let mut data = MEMBER_OF.to_vec();
    data.extend_from_slice(&word_addr(holder));
    let m = call(rpc, sbt, data)?;
    let t = word(&m, 0)?;
    let verifier_deployed = !rpc
        .get_code(&hex0x(&P256_VERIFIER))
        .map_err(|e| format!("the chain could not be read ({e})"))?
        .is_empty();
    if t == [0u8; 32] {
        return Ok(Standing {
            token_id: None,
            token_live: false,
            node: None,
            key_set: None,
            bind_nonce: None,
            verifier_deployed,
        });
    }
    let mut data = IS_LIVE.to_vec();
    data.extend_from_slice(&t);
    let token_live = is_true(&word(&call(rpc, sbt, data)?, 0)?);
    let node = match node_key {
        Some(k) => {
            let mut data = NODES.to_vec();
            data.extend_from_slice(&node_id_of(k));
            let r = call(rpc, registry, data)?;
            let tok = word(&r, 0)?;
            let live = is_true(&word(&r, 3)?);
            (tok != [0u8; 32] || live).then_some(NodeRow {
                token_id: tok,
                live,
            })
        }
        None => None,
    };
    let mut data = KEY_SET_OF.to_vec();
    data.extend_from_slice(&t);
    let ks = call(rpc, registry, data)?;
    let key_set = {
        let node_id = word(&ks, 0)?;
        let ed_key = word(&ks, 1)?;
        let live = is_true(&word(&ks, 5)?);
        (ed_key != [0u8; 32]).then_some(KeySetRow {
            node_id,
            ed_key,
            live,
        })
    };
    let mut data = BIND_NONCE.to_vec();
    data.extend_from_slice(&t);
    let bind_nonce = small(&word(&call(rpc, registry, data)?, 0)?);
    Ok(Standing {
        token_id: Some(t),
        token_live,
        node,
        key_set,
        bind_nonce: Some(bind_nonce),
        verifier_deployed,
    })
}

/// The TOK1B membership token the active profile names, when this is a TOK1B network (no r1007
/// `ValidatorRegistry` in the book, and the profile names `starkMembership.mintContract`).
pub fn tok1b_member_sbt() -> Option<String> {
    if !crate::addresses::validator_registry().is_empty() {
        return None;
    }
    let profile = crate::network_profile::active().ok()?;
    let sbt = profile.stark_membership.as_ref()?.mint_contract.trim();
    parse_addr(sbt).ok().map(|a| hex0x(&a))
}

/// `MemberSBTv2.slasher()`, the `ValidatorRegistryV2` (lowercase `0x`). A zero or short answer is
/// an error, never a default.
pub fn registry_of<T: RpcTransport>(rpc: &RpcClient<T>, sbt: &str) -> Result<String, String> {
    let ret = call(rpc, sbt, SLASHER.to_vec())?;
    let w = word(&ret, 0)?;
    if w[..12].iter().any(|b| *b != 0) || w[12..].iter().all(|b| *b == 0) {
        return Err("the membership token names no producer registry".into());
    }
    Ok(hex0x(&w[12..]))
}

/// The TOK1B `(MemberSBTv2, ValidatorRegistryV2)` pair, `Ok(None)` off a TOK1B network.
pub fn tok1b_contracts<T: RpcTransport>(
    rpc: &RpcClient<T>,
) -> Result<Option<(String, String)>, String> {
    let Some(sbt) = tok1b_member_sbt() else {
        return Ok(None);
    };
    let registry = registry_of(rpc, &sbt)?;
    Ok(Some((sbt, registry)))
}

// ------------------------------------------------------------------------------ the decision

/// Where enrollment stands. Ordered as the member meets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EnrollState {
    /// This network has no TOK1B producer registry (not a TOK1B book) or no member accounts.
    NotThisNetwork,
    /// No member account on this device, or it holds no member token: ID not verified yet, or the
    /// token not minted yet. The node runs as a full node that does not produce.
    NoMemberToken,
    /// The member token lapsed (its re-proof window ended) or was suspended.
    TokenNotLive,
    /// This node has no producer key and Core could not create one just now (UI-RECONCILE-066:
    /// Core creates it once the token is live; see [`ensure_proposer_key`]).
    NodeKeyMissing,
    /// The network cannot accept key bindings yet (the P-256 verifier has no code).
    NetworkNotOpen,
    /// This node's key is registered to another member token.
    NodeOfAnotherToken,
    /// The token's key set is live on another node.
    KeysOnAnotherNode,
    /// Next: `registerNode` (approval 1 of 2).
    RegisterNode,
    /// Next: `bindKeys` (approval 2 of 2, or 1 of 1 when the node is already registered).
    BindKeys,
    /// Enrolled: this node's key is the token's live validator key. It produces and earns for the
    /// member account once the mining gate passes (in sync, peers, coinbase = the member account).
    Enrolled,
}

impl EnrollState {
    /// The sentence the node card shows (owner decision 2026-12-20 for the unverified case).
    pub fn sentence(self) -> &'static str {
        match self {
            EnrollState::NotThisNetwork => "Not producing: this network has no member producer registration.",
            EnrollState::NoMemberToken => "Not producing: verify your ID to start producing and earning.",
            EnrollState::TokenNotLive => "Not producing: your membership needs its periodic renewal before this node can produce and earn.",
            EnrollState::NodeKeyMissing => "Not producing yet: Core could not create this node's producer key just now. It tries again shortly; start the node if it is stopped.",
            EnrollState::NetworkNotOpen => "Not producing yet: the network is not accepting producer registrations yet. Core enrolls this node as soon as it is.",
            EnrollState::NodeOfAnotherToken => "Not producing: this node's producer key is registered to another membership.",
            EnrollState::KeysOnAnotherNode => "Not producing: your producer keys are bound to another of your nodes.",
            EnrollState::RegisterNode => "Ready to produce: approve once to register this node as your producer (step 1 of 2).",
            EnrollState::BindKeys => "Ready to produce: approve to bind this node's producer keys to your membership (step 2 of 2).",
            EnrollState::Enrolled => "Enrolled: this node produces and earns for your member account while it is in sync.",
        }
    }

    /// The registry call the member approves next, if any.
    pub fn step(self) -> Option<&'static str> {
        match self {
            EnrollState::RegisterNode => Some("registerNode"),
            EnrollState::BindKeys => Some("bindKeys"),
            _ => None,
        }
    }
}

/// The decision. Pure.
pub fn decide(s: &Standing, node_key: Option<&[u8; 32]>) -> EnrollState {
    let Some(token) = s.token_id else {
        return EnrollState::NoMemberToken;
    };
    if !s.token_live {
        return EnrollState::TokenNotLive;
    }
    let Some(key) = node_key else {
        return EnrollState::NodeKeyMissing;
    };
    if let Some(ks) = &s.key_set {
        if ks.live {
            return if ks.ed_key == *key && ks.node_id == node_id_of(key) {
                EnrollState::Enrolled
            } else {
                EnrollState::KeysOnAnotherNode
            };
        }
    }
    if let Some(n) = &s.node {
        if n.token_id != token {
            return EnrollState::NodeOfAnotherToken;
        }
    }
    if !s.verifier_deployed {
        return EnrollState::NetworkNotOpen;
    }
    match &s.node {
        Some(n) if n.live => EnrollState::BindKeys,
        // A node removed earlier cannot register its key again (nodeIdUsed).
        Some(_) => EnrollState::NodeOfAnotherToken,
        None => EnrollState::RegisterNode,
    }
}

// ------------------------------------------------------------------------------ the calls

/// The `registerNode` call for `token` from the node's seed.
pub fn build_register_node(
    seed: &[u8; 32],
    chain_id: u64,
    registry: &[u8; 20],
    token: &[u8; 32],
) -> Result<Vec<u8>, String> {
    let keys = node_keys_from_seed(seed)?;
    let digest = register_node_digest(
        chain_id,
        registry,
        token,
        &[0u8; 32],
        &keys.ed_key,
        NODE_CLASS_HOME_DEVICE,
    );
    let sig = ed_sign(seed, &digest);
    Ok(register_node_calldata(
        &keys.ed_key,
        &sig,
        token,
        NODE_CLASS_HOME_DEVICE,
    ))
}

/// The `bindKeys` call for `token` from the node's seed and the node binary's ML-DSA output.
pub fn build_bind_keys(
    seed: &[u8; 32],
    chain_id: u64,
    registry: &[u8; 20],
    token: &[u8; 32],
    nonce: u64,
    pq: &PqKeygenOut,
) -> Result<Vec<u8>, String> {
    let keys = node_keys_from_seed(seed)?;
    let node_id = node_id_of(&keys.ed_key);
    let digest = bind_keys_digest(
        chain_id,
        registry,
        token,
        &node_id,
        &keys.ed_key,
        &vrf_key_hash(&keys.vrf_x, &keys.vrf_y),
        &keccak(&pq.mldsa_pk),
        nonce,
    );
    let ed_sig = ed_sign(seed, &digest);
    let (r, s) = vrf_sign(seed, &digest)?;
    Ok(bind_keys_calldata(&BindArgs {
        token_id: *token,
        node_id,
        ed_key: keys.ed_key,
        ed_sig,
        vrf: [keys.vrf_x, keys.vrf_y, r, s],
        mldsa_pk: pq.mldsa_pk.clone(),
        mldsa_pop: pq.mldsa_pop.clone(),
    }))
}

// ------------------------------------------------------------------------------ app glue

/// What the node card and onboarding read.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollStatus {
    pub state: EnrollState,
    /// The member's sentence for `state`.
    pub sentence: String,
    /// `registerNode` or `bindKeys` when an approval is next.
    pub step: Option<String>,
    /// The member account (token holder, payee and coinbase), when this device has one.
    pub holder: Option<String>,
    pub token_id: Option<String>,
    /// This node's producer key (`0x` + 64 hex), once minted.
    pub ed_key: Option<String>,
    pub node_id: Option<String>,
    pub verifier_deployed: Option<bool>,
    /// The `ValidatorRegistryV2` read from the token (`slasher()`).
    pub registry: Option<String>,
}

impl EnrollStatus {
    fn of(state: EnrollState) -> Self {
        EnrollStatus {
            state,
            sentence: state.sentence().to_string(),
            step: state.step().map(str::to_string),
            holder: None,
            token_id: None,
            ed_key: None,
            node_id: None,
            verifier_deployed: None,
            registry: None,
        }
    }
}

/// A registry call for `pq_call_prepare` (`to`, `valueWei`, `data`): the member reviews and
/// approves it in the wallet review like any member-account call.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollCall {
    pub step: String,
    pub to: String,
    pub value_wei: String,
    pub data: String,
}

/// The member's PQAccount on a TOK1B network, from the sealed member key's public key hash and
/// the unlocked wallet. `None`: not a TOK1B book, no account stack, no member key, or no wallet.
pub fn tok1b_member_account(app: &tauri::AppHandle) -> Option<[u8; 20]> {
    tok1b_member_sbt()?;
    let profile = crate::network_profile::active().ok()?;
    let stack =
        super::aa_client::AaStack::from_profile(profile.pq_accounts.as_ref(), profile.chain_id)
            .ok()?;
    let wallet = super::membership_pq_mint::wallet_address(app).ok()?;
    let key = super::membership_pq_mint::with_keys(app, |s| s.open()).ok()??;
    let account =
        super::pq_member_account::member_account(&stack, key.public_key_hash(), wallet).ok()?;
    Some(account.address)
}

/// [`tok1b_member_account`] for an app handle of any runtime: the member key and wallet are read
/// only through the app's real runtime (the default one); any other runtime (a test harness) has
/// no member account.
pub fn tok1b_member_account_of<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<[u8; 20]> {
    let any: &dyn std::any::Any = app;
    any.downcast_ref::<tauri::AppHandle>()
        .and_then(tok1b_member_account)
}

/// The coinbase the node mines to. On a TOK1B network it is the member's PQAccount, the token
/// holder the consensus payout requires as coinbase (lead decision D1: the PQAccount is holder and
/// payee everywhere; a custody-EOA coinbase has no code, so the node refuses to produce and every
/// share is forfeited). Elsewhere, or with no member account on this device yet,
/// `crate::node::resolve_coinbase` as before. `None` (locked wallet) starts a plain follower.
/// Data source: the sealed member key's public key hash, the unlocked wallet and the active
/// profile's account stack ([`tok1b_member_account`]).
pub fn coinbase_for<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    custody: &crate::custody::CustodyVault,
) -> Option<String> {
    let eoa = crate::node::resolve_coinbase(custody)?;
    Some(tok1b_coinbase(tok1b_member_account_of(app), eoa))
}

/// The member account when there is one, else the wallet coinbase (pure).
pub fn tok1b_coinbase(member_account: Option<[u8; 20]>, fallback: String) -> String {
    match member_account {
        Some(a) => hex0x(&a),
        None => fallback,
    }
}

fn node_data_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    use tauri::Manager;
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("node"))
}

fn node_key(data_dir: &std::path::Path) -> Option<[u8; 32]> {
    with_proposer_seed(data_dir, node_keys_from_seed)
        .ok()
        .and_then(Result::ok)
        .map(|k| k.ed_key)
}

fn status_for(app: &tauri::AppHandle) -> Result<EnrollStatus, String> {
    if tok1b_member_sbt().is_none() {
        return Ok(EnrollStatus::of(EnrollState::NotThisNetwork));
    }
    let Some(holder) = tok1b_member_account(app) else {
        return Ok(EnrollStatus::of(EnrollState::NoMemberToken));
    };
    let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
    let rpc = super::membership_stark::chain_rpc(profile)?;
    let Some((sbt, registry)) = tok1b_contracts(&rpc)? else {
        return Ok(EnrollStatus::of(EnrollState::NotThisNetwork));
    };
    let dir = node_data_dir(app)?;
    let mut key = node_key(&dir);
    let mut standing = read_standing(&rpc, &sbt, &registry, &holder, key.as_ref())?;
    // UI-RECONCILE-066: the key is the missing piece: Core makes it (never a coinbase-only start).
    let made = key_after_status_read(&standing, &dir, key);
    if made != key {
        key = made;
        standing = read_standing(&rpc, &sbt, &registry, &holder, key.as_ref())?;
    }
    let state = decide(&standing, key.as_ref());
    let mut st = EnrollStatus::of(state);
    st.holder = Some(hex0x(&holder));
    st.token_id = standing.token_id.map(|t| hex0x(&t));
    st.ed_key = key.map(|k| hex0x(&k));
    st.node_id = key.map(|k| hex0x(&node_id_of(&k)));
    st.verifier_deployed = Some(standing.verifier_deployed);
    st.registry = Some(registry);
    Ok(st)
}

/// **node_enroll_status**: where this node's producer enrollment stands, with the sentence the
/// node card shows. Read only: never signs, never opens a review.
/// Data source: `MemberSBTv2.memberOf/isLive`, `ValidatorRegistryV2.nodes/keySetOf/bindNonce` and
/// `eth_getCode` of the P-256 verifier over the active profile's checked RPC; the member account
/// from the sealed member key's public key hash and the unlocked wallet; the node's
/// `proposer.key` (public key only leaves this module), created here when the token is live and the
/// node has none (UI-RECONCILE-066, [`ensure_proposer_key`]).
#[tauri::command]
pub async fn node_enroll_status(app: tauri::AppHandle) -> Result<EnrollStatus, String> {
    crate::blocking::off_main(move || status_for(&app)).await
}

/// **node_enroll_next_call**: the next registry call (`registerNode` or `bindKeys`) for this node,
/// built and signed with the node's own keys, for the member to approve through
/// `pq_call_prepare` (HIC-1). Refuses when no approval is due. For `bindKeys` the node binary
/// makes or loads its ML-DSA-65 key (`validator pq-keygen --mint`) and proves possession; Core
/// checks that output against its own digest before using it.
/// Data source: as [`node_enroll_status`], plus the node binary's `validator pq-keygen` output.
#[tauri::command]
pub async fn node_enroll_next_call(app: tauri::AppHandle) -> Result<EnrollCall, String> {
    crate::blocking::off_main(move || {
        let st = status_for(&app)?;
        let step = st
            .state
            .step()
            .ok_or_else(|| format!("{} Nothing to approve now.", st.state.sentence()))?;
        let registry_s = st
            .registry
            .clone()
            .ok_or_else(|| "this network has no producer registry".to_string())?;
        let registry_s = registry_s.as_str();
        let registry = parse_addr(registry_s)?;
        let token = parse_word(st.token_id.as_deref().unwrap_or(""))?;
        let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
        let chain_id = profile.chain_id.ok_or_else(|| {
            "the network profile names no chain id; nothing was signed".to_string()
        })?;
        let dir = node_data_dir(&app)?;
        let data = match step {
            "registerNode" => with_proposer_seed(&dir, |s| {
                build_register_node(s, chain_id, &registry, &token)
            })??,
            _ => {
                let rpc = super::membership_stark::chain_rpc(profile)?;
                let holder = parse_addr(st.holder.as_deref().unwrap_or(""))?;
                let sbt = tok1b_member_sbt()
                    .ok_or_else(|| "this network has no membership token".to_string())?;
                let nonce = read_standing(&rpc, &sbt, registry_s, &holder, None)?
                    .bind_nonce
                    .ok_or_else(|| "the member holds no token to bind keys to".to_string())?;
                let keys = with_proposer_seed(&dir, node_keys_from_seed)??;
                let node_id = node_id_of(&keys.ed_key);
                // The node writes its config on first start; pq-keygen reads the chain id there.
                let cfg = Some(dir.join("node.toml")).filter(|c| c.exists());
                let bin = crate::node::resolve_node_bin(&app)?;
                let out = run_pq_keygen(
                    &bin,
                    cfg.as_deref(),
                    &dir,
                    registry_s,
                    &token,
                    &node_id,
                    nonce,
                )?;
                let pq = check_pq_keygen(&out, &keys, |pk_hash| {
                    bind_keys_digest(
                        chain_id,
                        &registry,
                        &token,
                        &node_id,
                        &keys.ed_key,
                        &vrf_key_hash(&keys.vrf_x, &keys.vrf_y),
                        pk_hash,
                        nonce,
                    )
                })?;
                with_proposer_seed(&dir, |s| {
                    build_bind_keys(s, chain_id, &registry, &token, nonce, &pq)
                })??
            }
        };
        Ok(EnrollCall {
            step: step.to_string(),
            to: registry_s.to_string(),
            value_wei: "0".into(),
            data: hex0x(&data),
        })
    })
    .await
}

/// The node binary's argv for `validator pq-keygen` (pure, tested).
pub fn pq_keygen_args(
    cfg: Option<&std::path::Path>,
    data_dir: &std::path::Path,
    registry: &str,
    token: &[u8; 32],
    node_id: &[u8; 32],
    nonce: u64,
) -> Vec<String> {
    let mut a = Vec::new();
    if let Some(c) = cfg {
        a.push("--config".into());
        a.push(c.to_string_lossy().to_string());
    }
    a.push("--data-dir".into());
    a.push(data_dir.to_string_lossy().to_string());
    a.extend([
        "validator".to_string(),
        "pq-keygen".to_string(),
        "--registry".to_string(),
        registry.to_string(),
        "--token-id".to_string(),
        hex0x(token),
        "--node-id".to_string(),
        hex0x(node_id),
        "--nonce".to_string(),
        nonce.to_string(),
        "--mint".to_string(),
    ]);
    a
}

fn run_pq_keygen(
    bin: &std::path::Path,
    cfg: Option<&std::path::Path>,
    data_dir: &std::path::Path,
    registry: &str,
    token: &[u8; 32],
    node_id: &[u8; 32],
    nonce: u64,
) -> Result<String, String> {
    let mut command = std::process::Command::new(bin);
    command
        .args(pq_keygen_args(
            cfg, data_dir, registry, token, node_id, nonce,
        ))
        .env("NO_COLOR", "1");
    crate::subprocess::no_console_window(&mut command);
    let out = command.output().map_err(|e| {
        format!(
            "the node could not be asked for its ML-DSA-65 key ({})",
            e.kind()
        )
    })?;
    if !out.status.success() {
        return Err(
            "the node could not make its ML-DSA-65 producer key; nothing was signed".into(),
        );
    }
    String::from_utf8(out.stdout).map_err(|_| "the node's key output is not text".into())
}

#[cfg(test)]
mod tests {
    include!("node_enroll_tests.rs");
}
