//! TOK1B B21: the in-app STARK membership mint (ADR 2026-12-07 M5). It replaces the Semaphore
//! (Groth16 over BN254) prover of #1534, which never merged.
//!
//! **Where the secret lives.** The member seed (32 random bytes; the membership secret, the
//! identity commitment and every nullifier derive from it) is generated here, sealed at rest with
//! the app's post-quantum envelope (`lanes::l9::pqc_seal`, domain `MEMBER_SEED`, X-Wing, which is
//! ML-KEM-768 with X25519; key in the OS keyring), and opened only inside [`prepare_mint`] for one
//! prove call,
//! where `citrate_membership_prover::mint::prove_mint` takes it by value and wipes it. No command
//! takes or returns the seed or the secret: the webview sees the identity commitment (public, the
//! leaf the attestor registers), the stage of a mint, and a pending SignatureCeremony.
//!
//! **Data sources (Rule 7).**
//! - `starkMembership` in the active network profile (`network/profiles.json`): the 0x0131
//!   verifier, its AIR id and parameter set, the mint contract, the attestor registry, the scope,
//!   the registry's first block. Absent = the network has no STARK verifier; the mint is refused.
//! - The member's path (PROVE-066): identity's `GET /membership/stark/commitment` for the
//!   signed-in member (`leafIndex`, `root`, `siblings`, `pathIndex`), read by the caller and
//!   passed in as a [`PathHint`]. It is a hint only (`citrate_membership_prover::path`).
//! - The chain, through the ACTIVE network profile's checked `rpcUrl` ([`chain_rpc`]), never the
//!   fixed default RPC: the attestor registry's `commitmentRoot`, `rootStatus`,
//!   `commitmentCount` and `commitmentInfo` ([`path_chain_check`]; identity's path is checked
//!   against them before it is proved with, and refused by name when it does not hold), and the
//!   mint contract's `mintMessage(to)` and `sbtScope()` (the contract computes both). No
//!   registry event-log scan: the cost of a mint or a re-proof no longer grows with the chain.
//!
//! **What is sent: nothing from here.** This module proves membership and returns the mint
//! calldata for `to` ([`prove_for`]). PQ-mandatory (lead decision 2026-12-10; owner R3.1: an EOA
//! only bootstraps a post-quantum account): the only member mint is the member PQAccount's
//! sponsored UserOp (`membership_pq_mint`, citrate-core#1645), signed in the SignatureCeremony.
//! There is no IPC command that mints from the wallet EOA.

// The proving half (`prove_for`, `prove_with_app`, the chain reads, `gate`, the progress event)
// has no wallet-EOA caller any more (lead decision 2026-12-10): its one caller is the member
// PQAccount mint (`membership_pq_mint`, citrate-core#1645). The IPC surface here is the two
// identity commands.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use citrate_membership_prover::mint::{self, MintProof, Stage};
use citrate_membership_prover::path as member_path;
pub use citrate_membership_prover::path::{ChainCheck, PathError, PathHint};
use citrate_membership_prover::seed::{MemberSeed, SEED_LEN};
use citrate_membership_prover::stark as m;
use serde::Serialize;
use serde_json::json;
use zeroize::{Zeroize, Zeroizing};

use crate::custody::Keyring;
use crate::hermes_history::{open_in, seal_in, KeyGen, KeySet, SealDomain};
use crate::network_profile::StarkMembership;
use crate::rpc::{HttpTransport, RpcClient, RpcTransport};

/// The keyring account (legacy `ai.citrate.core` service) holding the seed's sealing key.
pub const KEY_ACCOUNT: &str = "member-seed-key-v1";
/// The app-data folder holding the sealed seed.
pub const SEED_DIR: &str = "membership";
const SEED_STEM: &str = "member-seed";
const SEED_EXT: &str = "sealed";
const DOMAIN: SealDomain = crate::lanes::l9::pqc_seal::MEMBER_SEED;
/// The event a mint's stages are emitted on (payload [`ProgressEvent`]).
pub const PROGRESS_EVENT: &str = "membership-stark://progress";
/// The precompile every STARK membership network must name.
pub const VERIFIER_PRECOMPILE: &str = "0x0000000000000000000000000000000000000131";
/// The largest sealed seed file (header, KEM ciphertext, wrapped key, nonces, tags, 32 bytes).
const MAX_SEALED: u64 = 16 * 1024;

/// The refusal when the active network has no STARK verifier.
pub const NO_VERIFIER: &str = "This network has no STARK membership verifier (precompile 0x0131), so a membership mint cannot be made or checked here. Nothing was proved or sent.";

/// PROVE-066: what the member reads when identity's path does not check out against the chain
/// (the reason code goes to "Details for support", never into this sentence).
pub const NOT_CONFIRMED: &str =
    "Core could not confirm your membership on the network yet; it will try again.";

/// Why a proof was not made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProveError {
    /// identity's path did not check out against the chain (named); nothing was proved. It may
    /// pass on a later try (the next root post, the chain catching up with identity).
    NotConfirmed(PathError),
    /// Anything else: no identity on this device, a chain or identity read failed, the prover.
    Failed(String),
}

impl std::fmt::Display for ProveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProveError::NotConfirmed(_) => f.write_str(NOT_CONFIRMED),
            ProveError::Failed(e) => f.write_str(e),
        }
    }
}

impl From<String> for ProveError {
    fn from(e: String) -> Self {
        ProveError::Failed(e)
    }
}

impl From<ProveError> for String {
    fn from(e: ProveError) -> Self {
        e.to_string()
    }
}

/// Serializes the seed's mint and every read of it in this process.
static SEED_LOCK: Mutex<()> = Mutex::new(());

// ------------------------------------------------------------------------------ wire types

/// The member's identity as the webview sees it: the commitment only (public).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityView {
    /// `0x` + 96 hex: the identity commitment (12 KoalaBear limbs, big-endian), or `None` when no
    /// identity exists on this device yet.
    pub commitment: Option<String>,
}

/// One stage of a mint, emitted on [`PROGRESS_EVENT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    pub stage: Stage,
}

/// A 12-limb digest as `0x` + 96 hex (48 bytes, big endian).
fn hex_digest(d: &m::Limbs) -> String {
    format!("0x{}", hex::encode(m::digest_to_bytes(d)))
}

// ------------------------------------------------------------------------------ the gate

/// The active network's STARK membership settings, or [`NO_VERIFIER`]. Fails closed on a profile
/// that names another precompile, AIR or parameter set than this build proves for.
pub fn gate(p: Option<&StarkMembership>) -> Result<&StarkMembership, String> {
    let s = p.ok_or_else(|| NO_VERIFIER.to_string())?;
    if !s
        .verifier_precompile
        .eq_ignore_ascii_case(VERIFIER_PRECOMPILE)
    {
        return Err(format!(
            "This network names {} as its membership verifier; this build proves only for 0x0131. Nothing was proved or sent.",
            s.verifier_precompile
        ));
    }
    if s.air_id != mint::AIR_ID || s.param_set != mint::param_set() {
        return Err(format!(
            "This network's membership verifier expects AIR {} / {}; this build proves AIR {} / {}. Update Citrate Core. Nothing was proved or sent.",
            s.air_id,
            s.param_set,
            mint::AIR_ID,
            mint::param_set()
        ));
    }
    Ok(s)
}

// ------------------------------------------------------------------------------ sealed seed

/// The sealed seed under one folder, keyed from `keyring`.
pub struct SeedStore<'a> {
    dir: PathBuf,
    keyring: &'a dyn Keyring,
}

impl<'a> SeedStore<'a> {
    pub fn new(dir: impl Into<PathBuf>, keyring: &'a dyn Keyring) -> Self {
        Self {
            dir: dir.into(),
            keyring,
        }
    }

    fn unreachable() -> String {
        "the keychain is not reachable; the membership identity stays closed".into()
    }

    fn path(&self) -> PathBuf {
        self.dir.join(format!("{SEED_STEM}.{SEED_EXT}"))
    }

    fn keys(&self, mint_key: bool) -> Result<Option<KeySet>, String> {
        let stored = self
            .keyring
            .get(KEY_ACCOUNT)
            .map_err(|_| Self::unreachable())?;
        let Some(raw) = stored.map(Zeroizing::new) else {
            if self.path().exists() {
                return Err("a membership identity exists on this device but its key is not in the keychain; it cannot be opened".into());
            }
            if !mint_key {
                return Ok(None);
            }
            let keys = KeySet {
                cur: KeyGen::mint(1),
                prev: None,
            };
            self.keyring
                .set(KEY_ACCOUNT, &keys.encode())
                .map_err(|_| Self::unreachable())?;
            return Ok(Some(keys));
        };
        KeySet::decode(&raw).map(Some).map_err(|_| {
            "the membership key in the keychain is malformed; the identity stays closed".into()
        })
    }

    /// Open the seed, or `None` when this device has no identity.
    pub fn open(&self) -> Result<Option<MemberSeed>, String> {
        let _g = SEED_LOCK
            .lock()
            .map_err(|_| "membership identity lock poisoned".to_string())?;
        self.open_locked()
    }

    fn open_locked(&self) -> Result<Option<MemberSeed>, String> {
        let path = self.path();
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // A key without a file is fine (an erase finished halfway); no identity.
                return Ok(None);
            }
            Err(e) => {
                return Err(format!(
                    "the membership identity cannot be read ({})",
                    e.kind()
                ))
            }
        };
        let damaged = || {
            "the membership identity does not open (changed, moved, or sealed under another key)"
                .to_string()
        };
        if !meta.is_file() || meta.len() > MAX_SEALED {
            return Err(damaged());
        }
        let keys = self.keys(false)?.ok_or_else(damaged)?;
        let bytes = std::fs::read(&path)
            .map_err(|e| format!("the membership identity cannot be read ({})", e.kind()))?;
        let mut plain = open_in(&DOMAIN, &keys, SEED_STEM, &bytes).ok_or_else(damaged)?;
        if plain.len() != SEED_LEN {
            plain.zeroize();
            return Err(damaged());
        }
        let mut raw = Zeroizing::new([0u8; SEED_LEN]);
        raw.copy_from_slice(&plain);
        plain.zeroize();
        Ok(Some(MemberSeed::from_bytes(&mut raw)))
    }

    /// Create the identity: a fresh seed, sealed. Refuses when one exists (an identity is never
    /// replaced silently: its commitment may already be registered).
    pub fn create(&self) -> Result<m::Limbs, String> {
        let _g = SEED_LOCK
            .lock()
            .map_err(|_| "membership identity lock poisoned".to_string())?;
        if self.open_locked()?.is_some() {
            return Err("a membership identity already exists on this device".into());
        }
        let keys = self.keys(true)?.ok_or_else(Self::unreachable)?;
        let seed = MemberSeed::generate();
        let sealed = seal_in(&DOMAIN, &keys.cur, SEED_STEM, seed.expose_for_sealing())
            .map_err(|_| "the membership identity could not be sealed".to_string())?;
        create_private_dir(&self.dir)?;
        let path = self.path();
        let staged = crate::atomic_file::stage_secret(&path, &sealed)
            .map_err(|e| format!("the membership identity could not be saved ({})", e.kind()))?;
        crate::atomic_file::commit_staged(&staged, &path)
            .map_err(|e| format!("the membership identity could not be saved ({})", e.kind()))?;
        Ok(seed.commitment())
    }

    /// The identity commitment, or `None` when no identity exists.
    pub fn view(&self) -> Result<IdentityView, String> {
        Ok(IdentityView {
            commitment: self.open()?.map(|s| hex_digest(&s.commitment())),
        })
    }
}

fn create_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("the membership folder cannot be made ({})", e.kind()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("the membership folder cannot be protected ({})", e.kind()))?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ chain reads

fn selector(sig: &str) -> [u8; 4] {
    use sha3::{Digest as _, Keccak256};
    let h = Keccak256::digest(sig.as_bytes());
    [h[0], h[1], h[2], h[3]]
}

fn word_addr(a: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

fn word_u8(v: u8) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[31] = v;
    w
}

pub fn parse_addr(s: &str) -> Result<[u8; 20], String> {
    let h = s
        .strip_prefix("0x")
        .ok_or_else(|| format!("{s} is not an address"))?;
    let v = hex::decode(h).map_err(|_| format!("{s} is not an address"))?;
    <[u8; 20]>::try_from(v.as_slice()).map_err(|_| format!("{s} is not an address"))
}

fn call32<T: RpcTransport>(
    rpc: &RpcClient<T>,
    to: &str,
    data: Vec<u8>,
    what: &str,
) -> Result<[u8; 32], String> {
    let out = rpc
        .eth_call(json!({ "to": to, "data": format!("0x{}", hex::encode(data)) }))
        .map_err(|e| format!("could not read {what} from the chain: {e}"))?;
    <[u8; 32]>::try_from(out.get(..32).unwrap_or_default()).map_err(|_| {
        format!("{what}: the contract returned no value (is it deployed on this network?)")
    })
}

/// An `eth_call` returning one ABI `bytes` value that must be exactly one 48-byte digest.
fn call_digest<T: RpcTransport>(
    rpc: &RpcClient<T>,
    to: &str,
    data: Vec<u8>,
    what: &str,
) -> Result<[u8; m::DIGEST_BYTES], String> {
    let out = rpc
        .eth_call(json!({ "to": to, "data": format!("0x{}", hex::encode(data)) }))
        .map_err(|e| format!("could not read {what} from the chain: {e}"))?;
    let word =
        |i: usize| -> Option<[u8; 32]> { <[u8; 32]>::try_from(out.get(32 * i..32 * i + 32)?).ok() };
    let bad = || {
        format!("{what}: the contract did not return a 48-byte digest (is it deployed on this network?)")
    };
    let off = as_u64(&word(0).ok_or_else(bad)?, what)?;
    let len = as_u64(&word(1).ok_or_else(bad)?, what)?;
    if off != 32 || len != m::DIGEST_BYTES as u64 {
        return Err(bad());
    }
    <[u8; m::DIGEST_BYTES]>::try_from(out.get(64..64 + m::DIGEST_BYTES).ok_or_else(bad)?)
        .map_err(|_| bad())
}

fn as_u64(w: &[u8; 32], what: &str) -> Result<u64, String> {
    if w[..24].iter().any(|&b| b != 0) {
        return Err(format!("{what} is out of range"));
    }
    let mut b = [0u8; 8];
    b.copy_from_slice(&w[24..]);
    Ok(u64::from_be_bytes(b))
}

/// `(address, uint8, bytes48)` call data for a registry getter taking one digest.
fn digest_call(sig: &str, attestor: &[u8; 20], scope: u8, d: &[u8; m::DIGEST_BYTES]) -> Vec<u8> {
    let mut out = selector(sig).to_vec();
    out.extend_from_slice(&word_addr(attestor));
    out.extend_from_slice(&word_u8(scope));
    out.extend_from_slice(&word_u8(0x60));
    out.extend_from_slice(&word_u8(m::DIGEST_BYTES as u8));
    out.extend_from_slice(d);
    out.resize(out.len() + (64 - m::DIGEST_BYTES), 0);
    out
}

/// An `eth_call` returning `n` static words.
fn call_words<T: RpcTransport>(
    rpc: &RpcClient<T>,
    to: &str,
    data: Vec<u8>,
    n: usize,
    what: &str,
) -> Result<Vec<[u8; 32]>, String> {
    let out = rpc
        .eth_call(json!({ "to": to, "data": format!("0x{}", hex::encode(data)) }))
        .map_err(|e| format!("could not read {what} from the chain: {e}"))?;
    (0..n)
        .map(|i| {
            out.get(32 * i..32 * i + 32)
                .and_then(|w| <[u8; 32]>::try_from(w).ok())
                .ok_or_else(|| {
                    format!(
                        "{what}: the contract returned no value (is it deployed on this network?)"
                    )
                })
        })
        .collect()
}

/// An ABI `bool` word: exactly 0 or 1.
fn as_bool(w: &[u8; 32], what: &str) -> Result<bool, String> {
    match as_u64(w, what)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(format!("{what} is not a boolean")),
    }
}

/// PROVE-066: the registry's four answers about identity's path for `attestor` in the network's
/// scope (`citrate_membership_prover::path` says what each is checked for). Four `eth_call`s, no
/// log scan.
pub fn path_chain_check<T: RpcTransport>(
    rpc: &RpcClient<T>,
    net: &StarkMembership,
    attestor: &[u8; 20],
    hint: &PathHint,
) -> Result<ChainCheck, String> {
    let reg = &net.attestor_registry;
    let scope = net.cred_scope;
    let mut root_call = selector("commitmentRoot(address,uint8)").to_vec();
    root_call.extend_from_slice(&word_addr(attestor));
    root_call.extend_from_slice(&word_u8(scope));
    let current_root = call_digest(rpc, reg, root_call, "the attestor's root")?;
    let status = call_words(
        rpc,
        reg,
        digest_call(
            "rootStatus(address,uint8,bytes)",
            attestor,
            scope,
            &hint.root,
        ),
        2,
        "the root's status",
    )?;
    let mut count_call = selector("commitmentCount(address,uint8)").to_vec();
    count_call.extend_from_slice(&word_addr(attestor));
    count_call.extend_from_slice(&word_u8(scope));
    let count = as_u64(
        &call32(rpc, reg, count_call, "the commitment count")?,
        "the commitment count",
    )?;
    let info = call_words(
        rpc,
        reg,
        digest_call(
            "commitmentInfo(address,uint8,bytes)",
            attestor,
            scope,
            &hint.commitment,
        ),
        3,
        "the commitment's standing",
    )?;
    if info[0][..12].iter().any(|&b| b != 0) {
        return Err("the commitment's standing: the registry returned an invalid address".into());
    }
    let mut committed_by = [0u8; 20];
    committed_by.copy_from_slice(&info[0][12..]);
    Ok(ChainCheck {
        current_root,
        root_known: as_bool(&status[0], "the root's status")?,
        root_superseded_at: as_u64(&status[1], "the root's replacement time")?,
        count,
        committed_by,
        revoked: as_bool(&info[2], "the commitment's revocation")?,
    })
}

/// identity's `GET /membership/stark/commitment` answer as a [`PathHint`]: a failed read is
/// [`ProveError::Failed`] with identity's remedy; an answer without a usable path is
/// [`ProveError::NotConfirmed`].
pub fn hint_from_identity(got: crate::oidc::CodedResult<String>) -> Result<PathHint, ProveError> {
    let body = got.map_err(|e| {
        ProveError::Failed(super::membership_stark_register::register_error(e, false))
    })?;
    PathHint::from_identity(&body).map_err(ProveError::NotConfirmed)
}

/// The mint's message and scope, from the verifier the mint contract names
/// (`MemberSBTv2.membershipVerifier()`, then `mintMessage(mintContract, to)` and `sbtScope()` on
/// CitrateMembershipVerifierV2, citrate-chain#566): the app never computes either.
pub fn message_and_scope<T: RpcTransport>(
    rpc: &RpcClient<T>,
    net: &StarkMembership,
    to: &[u8; 20],
) -> Result<([u8; 32], [u8; 32]), String> {
    let verifier = membership_verifier(rpc, net)?;
    let consumer = parse_addr(&net.mint_contract)?;
    let mut d = selector("mintMessage(address,address)").to_vec();
    d.extend_from_slice(&word_addr(&consumer));
    d.extend_from_slice(&word_addr(to));
    let message = call32(rpc, &verifier, d, "the mint message")?;
    Ok((message, sbt_scope(rpc, &verifier)?))
}

/// `MemberSBTv2.membershipVerifier()` as `0x` + 40 hex.
fn membership_verifier<T: RpcTransport>(
    rpc: &RpcClient<T>,
    net: &StarkMembership,
) -> Result<String, String> {
    let v = call32(
        rpc,
        &net.mint_contract,
        selector("membershipVerifier()").to_vec(),
        "the membership verifier",
    )?;
    if v[..12].iter().any(|&b| b != 0) || v[12..].iter().all(|&b| b == 0) {
        return Err("the mint contract names no membership verifier".to_string());
    }
    Ok(format!("0x{}", hex::encode(&v[12..])))
}

fn sbt_scope<T: RpcTransport>(rpc: &RpcClient<T>, verifier: &str) -> Result<[u8; 32], String> {
    call32(
        rpc,
        verifier,
        selector("sbtScope()").to_vec(),
        "the membership scope",
    )
}

/// MEMBER-TOKEN-064 (R9): a re-proof's message and scope for `token_id` (uint256 word): the
/// token's current `reproofNonce(tokenId)` on the mint contract, then the verifier's
/// `reproofMessage(mintContract, tokenId, nonce)` and `sbtScope()`. The app computes neither.
pub fn reproof_message_and_scope<T: RpcTransport>(
    rpc: &RpcClient<T>,
    net: &StarkMembership,
    token_id: &[u8; 32],
) -> Result<([u8; 32], [u8; 32]), String> {
    let mut n = selector("reproofNonce(uint256)").to_vec();
    n.extend_from_slice(token_id);
    let nonce = call32(rpc, &net.mint_contract, n, "the re-proof nonce")?;
    let verifier = membership_verifier(rpc, net)?;
    let consumer = parse_addr(&net.mint_contract)?;
    let mut d = selector("reproofMessage(address,uint256,uint256)").to_vec();
    d.extend_from_slice(&word_addr(&consumer));
    d.extend_from_slice(token_id);
    d.extend_from_slice(&nonce);
    let message = call32(rpc, &verifier, d, "the re-proof message")?;
    Ok((message, sbt_scope(rpc, &verifier)?))
}

// ------------------------------------------------------------------------------ the mint

/// The proof and the mint calldata for `to`, the account the SBT is minted to (the member
/// PQAccount; the contract's `mintMessage(mintContract, to)` binds the proof to it), from
/// identity's path `hint` once it checks out against the chain. The chain reads and the prover
/// are injected so tests drive it without a network. Stops at [`Stage::SelfChecked`]; the caller
/// (`membership_pq_mint`, `member_token_auto`) wraps the calldata in the PQAccount's operation.
pub fn prove_for<T: RpcTransport>(
    rpc: &RpcClient<T>,
    net: &StarkMembership,
    store: &SeedStore<'_>,
    attestor: &[u8; 20],
    hint: &PathHint,
    to: &[u8; 20],
    on_stage: &mut dyn FnMut(Stage),
) -> Result<(Vec<u8>, MintProof), ProveError> {
    let proof = prove_on_path(rpc, net, store, attestor, hint, on_stage, |rpc| {
        message_and_scope(rpc, net, to)
    })?;
    Ok((mint::mint_calldata(to, &proof, attestor), proof))
}

/// MEMBER-TOKEN-064 (R9): the proof and the `reprove(tokenId, p)` calldata for the member's token,
/// against `attestor`'s tree (the token's bound attestor, `attestorOf(tokenId)`). The same path
/// and the same checks as [`prove_for`] (PROVE-066); only the message differs (it binds the token
/// and its re-proof nonce).
pub fn prove_reproof_for<T: RpcTransport>(
    rpc: &RpcClient<T>,
    net: &StarkMembership,
    store: &SeedStore<'_>,
    attestor: &[u8; 20],
    hint: &PathHint,
    token_id: &[u8; 32],
    on_stage: &mut dyn FnMut(Stage),
) -> Result<(Vec<u8>, MintProof), ProveError> {
    let proof = prove_on_path(rpc, net, store, attestor, hint, on_stage, |rpc| {
        reproof_message_and_scope(rpc, net, token_id)
    })?;
    Ok((mint::reprove_calldata(token_id, &proof), proof))
}

/// PROVE-066: check identity's path for this device's commitment (locally, then against the
/// registry), read the message and scope, and prove. A path that does not hold is
/// [`ProveError::NotConfirmed`] and no proving work is done.
fn prove_on_path<T: RpcTransport>(
    rpc: &RpcClient<T>,
    net: &StarkMembership,
    store: &SeedStore<'_>,
    attestor: &[u8; 20],
    hint: &PathHint,
    on_stage: &mut dyn FnMut(Stage),
    message_and_scope: impl FnOnce(&RpcClient<T>) -> Result<([u8; 32], [u8; 32]), String>,
) -> Result<MintProof, ProveError> {
    on_stage(Stage::ReadingChain);
    let no_identity = || {
        "this device has no membership identity yet; create one and have your attestor register it"
            .to_string()
    };
    // The commitment only: the seed is dropped (wiped) at once and opened again just to prove.
    let ours = store.open()?.ok_or_else(no_identity)?.commitment();
    let (path, root) = member_path::check_hint(hint, &ours).map_err(ProveError::NotConfirmed)?;
    let chain = path_chain_check(rpc, net, attestor, hint)?;
    member_path::check_chain(hint, attestor, &chain).map_err(ProveError::NotConfirmed)?;
    on_stage(Stage::TreeChecked);
    let (message, scope) = message_and_scope(rpc)?;
    let seed = store.open()?.ok_or_else(no_identity)?;
    if seed.commitment() != ours {
        return Err(
            "the membership identity changed while the proof was prepared; nothing was proved"
                .to_string()
                .into(),
        );
    }
    mint::prove_mint(seed, &path, &root, &scope, &message, on_stage)
        .map_err(|e| ProveError::Failed(e.to_string()))
}

/// The RPC the mint reads the chain through: the ACTIVE network profile's checked `rpcUrl`
/// (`NetworkProfile::ready`), so a mint on any network proves against that network's registry.
/// A profile that is not ready (no checked RPC) refuses; the fixed default RPC is never used.
pub fn chain_rpc_url(profile: &crate::network_profile::NetworkProfile) -> Result<String, String> {
    profile.ready().map(|r| r.rpc_url).map_err(|e| {
        format!("the active network profile has no checked RPC ({e}); nothing was read or proved")
    })
}

/// [`chain_rpc_url`] as a client.
pub fn chain_rpc(
    profile: &crate::network_profile::NetworkProfile,
) -> Result<RpcClient<HttpTransport>, String> {
    Ok(RpcClient::with_transport(HttpTransport::new(
        chain_rpc_url(profile)?,
    )))
}

// ------------------------------------------------------------------------------ commands

/// [`prove_for`] with the app's sealed seed (for `membership_pq_mint` and `member_token_auto`).
pub fn prove_with_app<T: RpcTransport>(
    app: &tauri::AppHandle,
    rpc: &RpcClient<T>,
    net: &StarkMembership,
    attestor: &[u8; 20],
    hint: &PathHint,
    to: &[u8; 20],
    on_stage: &mut dyn FnMut(Stage),
) -> Result<(Vec<u8>, MintProof), ProveError> {
    with_store(app, |s| {
        prove_for(rpc, net, s, attestor, hint, to, on_stage)
    })
}

/// [`prove_reproof_for`] with the app's sealed seed (for `member_token_auto`).
pub fn prove_reproof_with_app<T: RpcTransport>(
    app: &tauri::AppHandle,
    rpc: &RpcClient<T>,
    net: &StarkMembership,
    attestor: &[u8; 20],
    hint: &PathHint,
    token_id: &[u8; 32],
    on_stage: &mut dyn FnMut(Stage),
) -> Result<(Vec<u8>, MintProof), ProveError> {
    with_store(app, |s| {
        prove_reproof_for(rpc, net, s, attestor, hint, token_id, on_stage)
    })
}

/// [`SeedStore::create`] with the app's store, for the automatic path (`member_token_auto`):
/// the commitment only, never the seed.
pub(crate) fn create_identity_with_app(app: &tauri::AppHandle) -> Result<IdentityView, String> {
    with_store(app, |s| {
        let c = s.create()?;
        Ok(IdentityView {
            commitment: Some(hex_digest(&c)),
        })
    })
}

/// The device's identity view (the public commitment only) for the registration with identity
/// (`membership_stark_register`, MINT-062). Never the seed or the secret.
pub(crate) fn identity_with_app(app: &tauri::AppHandle) -> Result<IdentityView, String> {
    with_store(app, |s| s.view())
}

fn with_store<T: Send + 'static, E: From<String>>(
    app: &tauri::AppHandle,
    f: impl FnOnce(&SeedStore<'_>) -> Result<T, E>,
) -> Result<T, E> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| E::from(e.to_string()))?
        .join(SEED_DIR);
    if crate::grant_deny::denied_location(&dir).is_none() {
        return Err(E::from("the membership folder is outside Citrate Core's protected data folder; the identity stays closed".to_string()));
    }
    let keyring = crate::custody::OsKeyring::legacy();
    f(&SeedStore::new(dir, &keyring))
}

/// **membership_stark_identity**: the identity commitment on this device, if any; only the
/// commitment (public) is returned.
/// Data source: the sealed seed in `<app data>/membership/`, opened with the key in the OS keyring.
#[tauri::command]
pub async fn membership_stark_identity(app: tauri::AppHandle) -> Result<IdentityView, String> {
    crate::blocking::off_main(move || with_store(&app, |s| s.view())).await
}

/// **membership_stark_identity_create**: make the device's membership identity (a fresh seed,
/// sealed) and return its commitment for the attestor to register. Refuses when one exists.
/// Data source: a fresh seed from the OS random source, sealed to `<app data>/membership/` under
/// the key in the OS keyring.
#[tauri::command]
pub async fn membership_stark_identity_create(
    app: tauri::AppHandle,
) -> Result<IdentityView, String> {
    crate::blocking::off_main(move || {
        with_store(&app, |s| {
            let c = s.create()?;
            Ok(IdentityView {
                commitment: Some(hex_digest(&c)),
            })
        })
    })
    .await
}

#[cfg(test)]
#[path = "membership_stark_tests.rs"]
mod tests;
