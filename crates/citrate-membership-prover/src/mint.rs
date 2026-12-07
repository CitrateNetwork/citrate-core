//! The membership mint proof: open the seed, prove, wipe, and build the mint calldata.
//!
//! [`prove_mint`] takes the seed BY VALUE, so the caller's copy is gone the moment it is called,
//! and the seed and the secret derived from it are dropped (wiped) before the proof is returned,
//! whether proving succeeds or fails. Proving runs on its own rayon pool of [`PROVER_THREADS`]
//! threads (the spike's laptop-class point: about 145 ms on 4 threads), so it never takes over
//! the app's other pools.

use std::time::Instant;

use citrate_stark::member::{self as m, Limbs as Digest, MerklePath};
use citrate_stark::membership::Statement;
use serde::Serialize;
use sha3::{Digest as _, Keccak256};

use crate::seed::MemberSeed;

/// Prover threads (spike target: about 150 ms native on 4 threads).
pub const PROVER_THREADS: usize = 4;

/// The mint function on the network's membership mint contract.
///
/// INTERFACE (posted to STARK-CHAIN / CHAIN-GENESIS in codex/LOG.md, B21): `MemberSBTv2` keeps its
/// `mint(attestor, proof, to)` shape; the proof struct becomes `(root, nullifier, bytes proof)`,
/// with message and scope computed by the contract (`mintMessage(to)`, `sbtScope()`), never by the
/// app. Pinned by `mint_selector_is_pinned` and changed only with the contract.
pub const MINT_SIGNATURE: &str = "mint(address,(bytes32,bytes32,bytes),address)";

/// What the UI shows while a mint is prepared (kebab-case on the wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    /// Reading the attestor's tree, the contract's message and scope.
    ReadingChain,
    /// The tree was rebuilt and matches the registry.
    TreeChecked,
    /// The proof is being made.
    Proving,
    /// The proof passed the same check 0x0131 runs.
    SelfChecked,
    /// The mint transaction waits for the member's approval.
    AwaitingApproval,
}

/// The 0x0131 AIR id of the membership proof.
pub const AIR_ID: u32 = citrate_stark::AirId::MembershipV1 as u32;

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
    /// The 31 public limbs: root (8), nullifier (8), scope (7), message (8).
    pub fn limbs(&self) -> [u32; 31] {
        self.statement.to_u32s()
    }

    pub fn root(&self) -> Digest {
        let l = self.limbs();
        core::array::from_fn(|i| l[i])
    }

    pub fn nullifier(&self) -> Digest {
        let l = self.limbs();
        core::array::from_fn(|i| l[8 + i])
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

/// ABI calldata for [`MINT_SIGNATURE`]: `mint(attestor, (root, nullifier, proof), to)`.
pub fn mint_calldata(attestor: &[u8; 20], p: &MintProof, to: &[u8; 20]) -> Vec<u8> {
    let proof = &p.proof;
    let padded = proof.len().div_ceil(32) * 32;
    let mut out = Vec::with_capacity(4 + 32 * 8 + padded);
    out.extend_from_slice(&mint_selector());
    // head: attestor, offset of the tuple (dynamic: it holds bytes), to
    out.extend_from_slice(&addr_word(attestor));
    out.extend_from_slice(&u_word(3 * 32));
    out.extend_from_slice(&addr_word(to));
    // tuple: root, nullifier, offset of bytes (relative to the tuple), then the bytes
    out.extend_from_slice(&m::digest_to_bytes32(&p.root()));
    out.extend_from_slice(&m::digest_to_bytes32(&p.nullifier()));
    out.extend_from_slice(&u_word(3 * 32));
    out.extend_from_slice(&u_word(proof.len()));
    out.extend_from_slice(proof);
    out.resize(out.len() + (padded - proof.len()), 0);
    out
}

/// The 0x0131 input the contract forwards for this proof (for the local cross-check).
pub fn precompile_input(p: &MintProof) -> Vec<u8> {
    m::precompile_input(&p.statement, &p.proof)
}
