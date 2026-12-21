//! The membership mint proof: open the seed, prove, wipe, and build the mint calldata.
//!
//! [`prove_mint`] takes the seed BY VALUE, so the caller's copy is gone the moment it is called,
//! and the seed and the secret derived from it are dropped (wiped) before the proof is returned,
//! whether proving succeeds or fails. Proving runs on its own rayon pool of [`PROVER_THREADS`]
//! threads (the spike's laptop-class point: about 145 ms on 4 threads), so it never takes over
//! the app's other pools.

use std::time::Instant;

use citrate_stark::member::{self as m, Limbs as Digest, MerklePath};
use citrate_stark::membership::{Statement, DIGEST, NUM_PV};
use serde::Serialize;
use sha3::{Digest as _, Keccak256};

use crate::seed::MemberSeed;

/// Prover threads (spike target: about 150 ms native on 4 threads).
pub const PROVER_THREADS: usize = 4;

/// The mint function on the network's membership mint contract.
///
/// INTERFACE (citrate-chain#566 `MemberSBTv2`, MINT ABI V2 confirmed by STARK-CHAIN and
/// GENESIS-BUILDER in codex/LOG.md 2026-12-08T16:21Z): `mint(address to, (bytes root, bytes
/// nullifier, bytes proof) p, address attestor)`, selector 0x0c8e0e23; root and nullifier are
/// 48-byte digests (12 KoalaBear limbs, big endian). The message and scope are computed by the
/// verifier contract (`mintMessage(consumer, to)`, `sbtScope()`), never by the app. Pinned by
/// `mint_selector_is_pinned` and changed only with the contract.
pub const MINT_SIGNATURE: &str = "mint(address,(bytes,bytes,bytes),address)";

/// What the UI shows while a mint is prepared (kebab-case on the wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    /// Checking the member's path (identity's hint) with the registry (PROVE-066).
    ReadingChain,
    /// The path leads to the attestor's current root and the registry holds the commitment, live.
    /// (The wire name predates PROVE-066, when the whole tree was rebuilt from events.)
    TreeChecked,
    /// The proof is being made.
    Proving,
    /// The proof passed the same check 0x0131 runs.
    SelfChecked,
    /// The mint transaction waits for the member's approval.
    AwaitingApproval,
}

/// The 0x0131 AIR id of the membership proof (AIR_MEMBERSHIP_V2; id 1 is retired).
pub const AIR_ID: u32 = citrate_stark::AirId::MembershipV2 as u32;

/// The one parameter set 0x0131 accepts (its name is part of the transcript domain tag).
pub fn param_set() -> &'static str {
    citrate_stark::PARAMS_B_PROVEN.name
}

/// The public output of one prove call. Nothing in it is secret.
#[derive(Debug, Clone)]
pub struct MintProof {
    pub statement: Statement,
    pub proof: Vec<u8>,
    pub prove_ms: u64,
}

impl MintProof {
    /// The 43 public limbs: root (12), nullifier (12), scope (11), message (8).
    pub fn limbs(&self) -> [u32; NUM_PV] {
        self.statement.to_u32s()
    }

    pub fn root(&self) -> Digest {
        let l = self.limbs();
        core::array::from_fn(|i| l[i])
    }

    pub fn nullifier(&self) -> Digest {
        let l = self.limbs();
        core::array::from_fn(|i| l[DIGEST + i])
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum MintError {
    Prove(m::MemberProveError),
    Pool(String),
}

impl std::fmt::Display for MintError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MintError::Prove(e) => write!(f, "{e}"),
            MintError::Pool(e) => write!(f, "the prover could not start ({e})"),
        }
    }
}

impl std::error::Error for MintError {}

/// Prove membership for a mint. `seed` is consumed and wiped; `on_stage` sees `Proving` then
/// `SelfChecked` (the self-check is inside `citrate_stark::membership::prove`).
pub fn prove_mint(
    seed: MemberSeed,
    path: &MerklePath,
    root: &Digest,
    scope_word: &[u8; 32],
    message_word: &[u8; 32],
    on_stage: &mut dyn FnMut(Stage),
) -> Result<MintProof, MintError> {
    let secret = seed.secret();
    drop(seed);
    let scope = m::scope_from_bytes32(scope_word);
    let message = m::message_from_bytes32(message_word);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(PROVER_THREADS)
        .thread_name(|i| format!("membership-prover-{i}"))
        .build()
        .map_err(|e| MintError::Pool(e.to_string()))?;
    on_stage(Stage::Proving);
    let t0 = Instant::now();
    let out = pool.install(|| m::prove(&secret, path, root, &scope, &message));
    drop(secret);
    let (statement, proof) = out.map_err(MintError::Prove)?;
    let prove_ms = t0.elapsed().as_millis() as u64;
    on_stage(Stage::SelfChecked);
    Ok(MintProof {
        statement,
        proof,
        prove_ms,
    })
}

/// The 4-byte selector of [`MINT_SIGNATURE`].
pub fn mint_selector() -> [u8; 4] {
    let h = Keccak256::digest(MINT_SIGNATURE.as_bytes());
    [h[0], h[1], h[2], h[3]]
}

fn addr_word(a: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

fn u_word(n: usize) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&(n as u64).to_be_bytes());
    w
}

/// ABI `bytes` tail: length word, then the data right-padded to a whole word.
fn bytes_tail(out: &mut Vec<u8>, b: &[u8]) {
    out.extend_from_slice(&u_word(b.len()));
    out.extend_from_slice(b);
    out.resize(out.len() + (b.len().div_ceil(32) * 32 - b.len()), 0);
}

fn padded(n: usize) -> usize {
    32 + n.div_ceil(32) * 32
}

/// ABI calldata for [`MINT_SIGNATURE`]: `mint(to, (root48, nullifier48, proof), attestor)`.
pub fn mint_calldata(to: &[u8; 20], p: &MintProof, attestor: &[u8; 20]) -> Vec<u8> {
    let root = m::digest_to_bytes(&p.root());
    let nullifier = m::digest_to_bytes(&p.nullifier());
    let proof = &p.proof;
    let mut out = Vec::with_capacity(4 + 32 * 6 + padded(48) * 2 + padded(proof.len()));
    out.extend_from_slice(&mint_selector());
    // head: to, offset of the tuple (dynamic: it holds bytes), attestor
    out.extend_from_slice(&addr_word(to));
    out.extend_from_slice(&u_word(3 * 32));
    out.extend_from_slice(&addr_word(attestor));
    // tuple head: three offsets relative to the tuple's start
    let o_root = 3 * 32;
    let o_null = o_root + padded(root.len());
    let o_proof = o_null + padded(nullifier.len());
    out.extend_from_slice(&u_word(o_root));
    out.extend_from_slice(&u_word(o_null));
    out.extend_from_slice(&u_word(o_proof));
    bytes_tail(&mut out, &root);
    bytes_tail(&mut out, &nullifier);
    bytes_tail(&mut out, proof);
    out
}

/// The re-proof function on the membership contract (MEMBER-TOKEN-064, R9).
///
/// INTERFACE (citrate-chain `NonRevocationReproof.reprove`, inherited by MemberSBTv2):
/// `reprove(uint256 tokenId, (bytes root, bytes nullifier, bytes proof) p)`, selector 0xc2f397d9.
/// Permissionless: the proof's message is the verifier's `reproofMessage(consumer, tokenId,
/// nonce)` and the nullifier must be the token's own. Pinned by `reprove_selector_is_pinned`.
pub const REPROVE_SIGNATURE: &str = "reprove(uint256,(bytes,bytes,bytes))";

/// The 4-byte selector of [`REPROVE_SIGNATURE`].
pub fn reprove_selector() -> [u8; 4] {
    let h = Keccak256::digest(REPROVE_SIGNATURE.as_bytes());
    [h[0], h[1], h[2], h[3]]
}

/// ABI calldata for [`REPROVE_SIGNATURE`]: `reprove(tokenId, (root48, nullifier48, proof))`.
/// `token_id` is the uint256 word, big endian. The tuple is laid out as in [`mint_calldata`].
pub fn reprove_calldata(token_id: &[u8; 32], p: &MintProof) -> Vec<u8> {
    let root = m::digest_to_bytes(&p.root());
    let nullifier = m::digest_to_bytes(&p.nullifier());
    let proof = &p.proof;
    let mut out = Vec::with_capacity(4 + 32 * 5 + padded(48) * 2 + padded(proof.len()));
    out.extend_from_slice(&reprove_selector());
    // head: tokenId, offset of the tuple
    out.extend_from_slice(token_id);
    out.extend_from_slice(&u_word(2 * 32));
    let o_root = 3 * 32;
    let o_null = o_root + padded(root.len());
    let o_proof = o_null + padded(nullifier.len());
    out.extend_from_slice(&u_word(o_root));
    out.extend_from_slice(&u_word(o_null));
    out.extend_from_slice(&u_word(o_proof));
    bytes_tail(&mut out, &root);
    bytes_tail(&mut out, &nullifier);
    bytes_tail(&mut out, proof);
    out
}

/// The 0x0131 input the contract forwards for this proof (for the local cross-check).
pub fn precompile_input(p: &MintProof) -> Vec<u8> {
    m::precompile_input(&p.statement, &p.proof)
}
