//! PROVE-066: the member's Merkle path, taken from identity and checked against the chain before
//! it is proved with. Identity is a hint; the registry is the authority.
//!
//! **Why.** Rebuilding the attestor's tree from `CommitmentsAdded` / `CommitmentsRevoked` logs
//! ([`crate::registry::MemberTree`]) costs one `eth_getLogs` page per 1,000 blocks from the
//! registry's first block (about 40 s a page on TOK1B), on every mint and every monthly re-proof,
//! and it grows with the chain. Identity already holds the tree (it is the attestor that posts it)
//! and serves the member's path. This module checks that path instead, with a fixed number of
//! cheap reads.
//!
//! **Data sources (Rule 7).**
//! - The hint: citrate-identity `GET /membership/stark/commitment` for the signed-in member
//!   (`StarkMembershipView` in `src/attestor/stark-membership.ts`): `status`, `commitment`,
//!   `leafIndex`, `root`, `siblings`, `pathIndex`. Identity serves the path only for a
//!   `committed` leaf with a current verification, against the root its chain mirror reads as
//!   the registry's current root.
//! - The authority: the `AttestorRegistry` on the active network (citrate-chain
//!   `contracts/src/identity/AttestorRegistry.sol`), four `eth_call`s ([`ChainCheck`]):
//!   `commitmentRoot(attestor, scope)`, `rootStatus(attestor, scope, root)`,
//!   `commitmentCount(attestor, scope)`, `commitmentInfo(attestor, scope, commitment)`.
//!
//! **What is checked, and why it is enough.**
//! 1. Locally ([`check_hint`]): the answer is for this device's commitment; `leafIndex` equals
//!    `pathIndex`; the 20 siblings and the root are canonical 12-limb digests; and the commitment
//!    with the siblings, hashed bottom-up with the circuit's own node hash
//!    (`citrate_stark::member::root_from_path`, the hash `AIR_MEMBERSHIP_V2` constrains), gives
//!    the root identity named.
//! 2. Against the chain ([`check_chain`]): the registry holds the commitment for this attestor
//!    and has not revoked it; the leaf index is below the registry's commitment count; and the
//!    root is the attestor's CURRENT root (equal to `commitmentRoot`, and `rootStatus` says posted
//!    and not superseded). A root the attestor replaced is refused (identity serves a fresh path
//!    on the next read); a root it never posted is refused.
//!
//! The registry has no getter for the leaf at an index. None is needed: a path that hashes the
//! member's commitment at `pathIndex` up to a root the attestor posted shows the commitment is
//! that leaf of the posted tree (Poseidon2 collision resistance, the same assumption the STARK
//! relies on), and the precompile accepts a proof against exactly the roots `rootStatus` reports
//! (citrate-chain `IMembershipRootSource`). What the scan also checked, that the attestor's
//! posted root matches its own event history, is a check on the attestor, not on the member's
//! proof: the verifier accepts any posted root, so it never changed whether a proof would pass.

use citrate_stark::member::{self as m, Limbs as Digest, MerklePath, DEPTH, DIGEST_BYTES};
use serde_json::Value;

use crate::registry::DigestBytes;

const ZERO: DigestBytes = [0u8; DIGEST_BYTES];

/// identity's path for the member, as served. Never trusted until [`check_hint`] and
/// [`check_chain`] pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathHint {
    /// The commitment identity answered for (48 bytes, 12 limbs big endian).
    pub commitment: DigestBytes,
    /// The leaf's index in the registry (commit order).
    pub leaf_index: u64,
    /// The root identity says the path leads to: the registry's current root, by its mirror.
    pub root: DigestBytes,
    /// Siblings bottom-up, [`DEPTH`] of them.
    pub siblings: Vec<DigestBytes>,
    /// The path's direction bits (bit i set = the node on level i is a right child).
    pub path_index: u64,
}

/// The registry's answers about a hint, one `eth_call` each (see the module notes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainCheck {
    /// `commitmentRoot(attestor, scope)`: the current root (the zero digest when empty).
    pub current_root: DigestBytes,
    /// `rootStatus(attestor, scope, hint.root)`: posted ever.
    pub root_known: bool,
    /// `rootStatus(attestor, scope, hint.root)`: 0 while current, else when it was replaced.
    pub root_superseded_at: u64,
    /// `commitmentCount(attestor, scope)`: commitments ever added.
    pub count: u64,
    /// `commitmentInfo(attestor, scope, hint.commitment)`: the attestor when the registry holds
    /// the commitment, else the zero address.
    pub committed_by: [u8; 20],
    /// `commitmentInfo(...)`: the registry has revoked the commitment.
    pub revoked: bool,
}

/// Why identity's path was not used. Each has a stable code (for "Details for support"); the
/// member is shown one plain sentence for all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathError {
    /// identity's answer carries no path: queued, revoked, or withheld (no current verification).
    NoPath,
    /// identity's answer does not decode as a path.
    Malformed(&'static str),
    /// identity answered for another commitment than this device's.
    NotOurs,
    /// `leafIndex` and `pathIndex` disagree.
    IndexMismatch,
    /// The commitment and siblings do not give the root identity named.
    PathMismatch,
    /// The attestor never posted that root on chain.
    UnknownRoot,
    /// The attestor posted that root but has replaced it since.
    StaleRoot,
    /// The leaf index is past the registry's commitment count.
    IndexOutOfRange,
    /// The registry does not hold the commitment for this attestor.
    NotOnChain,
    /// The registry has revoked the commitment.
    Revoked,
}

impl PathError {
    /// A stable code for support (snake case; never the member's sentence).
    pub fn code(&self) -> &'static str {
        match self {
            PathError::NoPath => "path_not_served",
            PathError::Malformed(_) => "path_malformed",
            PathError::NotOurs => "path_other_commitment",
            PathError::IndexMismatch => "path_index_mismatch",
            PathError::PathMismatch => "path_root_mismatch",
            PathError::UnknownRoot => "root_not_posted",
            PathError::StaleRoot => "root_superseded",
            PathError::IndexOutOfRange => "leaf_index_out_of_range",
            PathError::NotOnChain => "commitment_not_on_chain",
            PathError::Revoked => "commitment_revoked",
        }
    }
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match self {
            PathError::NoPath => "identity served no membership path".to_string(),
            PathError::Malformed(w) => format!("identity's membership path does not decode ({w})"),
            PathError::NotOurs => "identity's membership path is for another commitment".into(),
            PathError::IndexMismatch => "identity's leaf index and path index disagree".into(),
            PathError::PathMismatch => {
                "identity's membership path does not lead to the root it names".into()
            }
            PathError::UnknownRoot => "the attestor never posted that root on the network".into(),
            PathError::StaleRoot => "the attestor has replaced that root on the network".into(),
            PathError::IndexOutOfRange => {
                "the leaf index is past the registry's commitment count".into()
            }
            PathError::NotOnChain => {
                "the registry does not hold this commitment for the attestor".into()
            }
            PathError::Revoked => "the registry has revoked this commitment".into(),
        };
        write!(f, "{what} ({}); nothing was proved", self.code())
    }
}

impl std::error::Error for PathError {}

fn digest_hex(v: &Value, what: &'static str) -> Result<DigestBytes, PathError> {
    let s = v.as_str().ok_or(PathError::Malformed(what))?;
    let h = s.strip_prefix("0x").ok_or(PathError::Malformed(what))?;
    let b = hex::decode(h).map_err(|_| PathError::Malformed(what))?;
    let d = <DigestBytes>::try_from(b.as_slice()).map_err(|_| PathError::Malformed(what))?;
    m::digest_from_bytes(&d).ok_or(PathError::Malformed(what))?;
    Ok(d)
}

impl PathHint {
    /// The path from identity's `StarkMembershipView` JSON. Anything but a `committed` answer
    /// carrying the whole path is [`PathError::NoPath`]; a path that does not decode is
    /// [`PathError::Malformed`]. Nothing here is trusted yet.
    pub fn from_identity(body: &str) -> Result<PathHint, PathError> {
        let v: Value =
            serde_json::from_str(body).map_err(|_| PathError::Malformed("answer is not JSON"))?;
        let commitment = digest_hex(&v["commitment"], "commitment")?;
        if v["status"].as_str() != Some("committed") {
            return Err(PathError::NoPath);
        }
        let (leaf, root, sibs, idx) =
            (&v["leafIndex"], &v["root"], &v["siblings"], &v["pathIndex"]);
        if root.is_null() || sibs.is_null() || idx.is_null() || leaf.is_null() {
            return Err(PathError::NoPath);
        }
        let leaf_index = leaf.as_u64().ok_or(PathError::Malformed("leafIndex"))?;
        let path_index = idx.as_u64().ok_or(PathError::Malformed("pathIndex"))?;
        if path_index >= (1u64 << DEPTH) {
            return Err(PathError::Malformed("pathIndex"));
        }
        let root = digest_hex(root, "root")?;
        let siblings = sibs
            .as_array()
            .ok_or(PathError::Malformed("siblings"))?
            .iter()
            .map(|s| digest_hex(s, "siblings"))
            .collect::<Result<Vec<_>, _>>()?;
        if siblings.len() != DEPTH {
            return Err(PathError::Malformed("siblings"));
        }
        Ok(PathHint {
            commitment,
            leaf_index,
            root,
            siblings,
            path_index,
        })
    }
}

/// The local half: the hint is for `ours`, well formed, and its siblings lead from `ours` to the
/// root it names with the circuit's node hash. Returns the path and root to prove with. Reads
/// nothing.
pub fn check_hint(hint: &PathHint, ours: &Digest) -> Result<(MerklePath, Digest), PathError> {
    if hint.commitment != m::digest_to_bytes(ours) || hint.commitment == ZERO {
        return Err(PathError::NotOurs);
    }
    if hint.leaf_index != hint.path_index {
        return Err(PathError::IndexMismatch);
    }
    let index = u32::try_from(hint.path_index)
        .ok()
        .filter(|&i| (i as u64) < (1u64 << DEPTH))
        .ok_or(PathError::Malformed("pathIndex"))?;
    if hint.siblings.len() != DEPTH {
        return Err(PathError::Malformed("siblings"));
    }
    if hint.root == ZERO {
        return Err(PathError::Malformed("root is the empty tree"));
    }
    let root = m::digest_from_bytes(&hint.root).ok_or(PathError::Malformed("root"))?;
    let mut siblings = [[0u32; DIGEST_BYTES / 4]; DEPTH];
    for (slot, s) in siblings.iter_mut().zip(&hint.siblings) {
        *slot = m::digest_from_bytes(s).ok_or(PathError::Malformed("siblings"))?;
    }
    let path = MerklePath { siblings, index };
    if m::root_from_path(ours, &path) != root {
        return Err(PathError::PathMismatch);
    }
    Ok((path, root))
}

/// The chain half: the registry holds the hint's commitment for `attestor`, live, at an index it
/// has, and the hint's root is the attestor's current posted root.
pub fn check_chain(
    hint: &PathHint,
    attestor: &[u8; 20],
    chain: &ChainCheck,
) -> Result<(), PathError> {
    if chain.committed_by != *attestor || *attestor == [0u8; 20] {
        return Err(PathError::NotOnChain);
    }
    if chain.revoked {
        return Err(PathError::Revoked);
    }
    if hint.leaf_index >= chain.count {
        return Err(PathError::IndexOutOfRange);
    }
    if !chain.root_known {
        return Err(PathError::UnknownRoot);
    }
    if chain.root_superseded_at != 0 || chain.current_root != hint.root {
        return Err(PathError::StaleRoot);
    }
    Ok(())
}
