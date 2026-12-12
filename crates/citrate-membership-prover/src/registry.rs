//! The attestor's member tree, rebuilt locally from `AttestorRegistry` events and checked against
//! the registry's own state before any path is used (Rule 7 data source: the registry contract on
//! the active network, `CommitmentsAdded` / `CommitmentsRevoked` logs plus `commitmentRoot`,
//! `commitmentCount`, `commitmentLog`, `revocationCount`, `revocationLog`).
//!
//! The registry keeps two hash chains, `log = keccak256(log || c)` over the 48 bytes of every
//! added commitment (citrate-chain#622 `_logStep`) and `revLog` the same over every revoked one. Replaying the events must give both
//! chains and both counts exactly, so a missing, reordered or invented event is refused; then the
//! rebuilt tree (citrate-stark `tree`, the same code the attestor service and the verifier use)
//! must give the registry's current root. Only then is a path handed to the prover.

use citrate_stark::member::{self as m, tree, Limbs as Digest, MerklePath, DIGEST_BYTES};
use sha3::{Digest as _, Keccak256};

/// A digest on the wire: 12 limbs, big endian.
pub type DigestBytes = [u8; DIGEST_BYTES];

/// `CommitmentsAdded(address,uint8,uint256,bytes[],bytes,bytes32)` (citrate-chain#622: full
/// 48-byte digests).
pub const ADDED_SIG: &str = "CommitmentsAdded(address,uint8,uint256,bytes[],bytes,bytes32)";
/// `CommitmentsRevoked(address,uint8,bytes[],bytes,bytes32)`.
pub const REVOKED_SIG: &str = "CommitmentsRevoked(address,uint8,bytes[],bytes,bytes32)";

const ZERO: Digest = [0u32; DIGEST_BYTES / 4];

pub fn topic0(sig: &str) -> [u8; 32] {
    Keccak256::digest(sig.as_bytes()).into()
}

/// One registry event for one (attestor, scope), in chain order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryEvent {
    Added {
        first_index: u64,
        commitments: Vec<DigestBytes>,
        log: [u8; 32],
    },
    Revoked {
        commitments: Vec<DigestBytes>,
        rev_log: [u8; 32],
    },
}

/// The registry's own state for the tree (one `eth_call` each).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryState {
    /// `commitmentRoot(attestor, scope)`: 48 bytes (the zero digest when empty).
    pub root: DigestBytes,
    pub count: u64,
    pub log: [u8; 32],
    pub revoked: u64,
    pub rev_log: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    /// An event's data does not decode.
    Malformed(&'static str),
    /// A commitment is not 12 canonical KoalaBear limbs (a pre-B21 or foreign registry).
    NonCanonical,
    /// Events skip or repeat an index.
    Gap { expected: u64, got: u64 },
    /// A revocation names a commitment that was never added (or was already revoked).
    UnknownRevocation,
    /// The replayed chains or counts differ from the registry: events are missing or invented.
    LogMismatch,
    /// The rebuilt tree does not give the registry's root.
    RootMismatch,
    /// More leaves than the tree holds.
    TooManyLeaves,
    /// This identity is not a live leaf of the tree.
    NotRegistered,
}

impl std::fmt::Display for TreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TreeError::Malformed(w) => write!(f, "the registry returned an event that does not decode ({w})"),
            TreeError::NonCanonical => f.write_str("the attestor's tree holds a commitment that is not a STARK membership commitment"),
            TreeError::Gap { expected, got } => write!(f, "the registry events skip from index {expected} to {got}; the history is incomplete"),
            TreeError::UnknownRevocation => f.write_str("the registry events revoke a commitment they never added; the history is incomplete"),
            TreeError::LogMismatch => f.write_str("the registry events do not match the registry's own log (missing or extra events); no proof was made"),
            TreeError::RootMismatch => f.write_str("the rebuilt member tree does not match the attestor's posted root; no proof was made"),
            TreeError::TooManyLeaves => f.write_str("the attestor's tree is larger than the membership circuit allows"),
            TreeError::NotRegistered => f.write_str("this identity is not registered with that attestor (or it was revoked)"),
        }
    }
}

impl std::error::Error for TreeError {}

fn word_at(data: &[u8], byte_off: usize) -> Result<[u8; 32], TreeError> {
    data.get(
        byte_off
            ..byte_off
                .checked_add(32)
                .ok_or(TreeError::Malformed("offset"))?,
    )
    .and_then(|s| <[u8; 32]>::try_from(s).ok())
    .ok_or(TreeError::Malformed("short data"))
}

fn word(data: &[u8], i: usize) -> Result<[u8; 32], TreeError> {
    word_at(data, 32 * i)
}

fn small(w: &[u8; 32]) -> Result<u64, TreeError> {
    if w[..24].iter().any(|&b| b != 0) {
        return Err(TreeError::Malformed("integer out of range"));
    }
    let mut b = [0u8; 8];
    b.copy_from_slice(&w[24..]);
    Ok(u64::from_be_bytes(b))
}

fn offset(w: &[u8; 32]) -> Result<usize, TreeError> {
    let o = small(w)? as usize;
    if !o.is_multiple_of(32) {
        return Err(TreeError::Malformed("offset"));
    }
    Ok(o)
}

/// One ABI `bytes` value at `byte_off` that must be exactly one digest.
fn digest_at(data: &[u8], byte_off: usize) -> Result<DigestBytes, TreeError> {
    let len = small(&word_at(data, byte_off)?)? as usize;
    if len != DIGEST_BYTES {
        return Err(TreeError::Malformed("digest length"));
    }
    let start = byte_off + 32;
    data.get(start..start + DIGEST_BYTES)
        .and_then(|s| <DigestBytes>::try_from(s).ok())
        .ok_or(TreeError::Malformed("short data"))
}

/// The `bytes[]` whose head offset is word `head_word`: every element one digest.
fn digest_array(data: &[u8], head_word: usize) -> Result<Vec<DigestBytes>, TreeError> {
    let base = offset(&word(data, head_word)?)?;
    let len = small(&word_at(data, base)?)? as usize;
    if len == 0 || len > (1usize << m::DEPTH) {
        return Err(TreeError::Malformed("array length"));
    }
    let elems = base + 32;
    (0..len)
        .map(|i| {
            let rel = offset(&word_at(data, elems + 32 * i)?)?;
            digest_at(data, elems + rel)
        })
        .collect()
}

/// Decode a `CommitmentsAdded` log's data: `(firstIndex, bytes[] commitments, bytes newRoot,
/// bytes32 log)`.
pub fn decode_added(data: &[u8]) -> Result<RegistryEvent, TreeError> {
    Ok(RegistryEvent::Added {
        first_index: small(&word(data, 0)?)?,
        commitments: digest_array(data, 1)?,
        log: word(data, 3)?,
    })
}

/// Decode a `CommitmentsRevoked` log's data: `(bytes[] commitments, bytes newRoot, bytes32 revLog)`.
pub fn decode_revoked(data: &[u8]) -> Result<RegistryEvent, TreeError> {
    Ok(RegistryEvent::Revoked {
        commitments: digest_array(data, 0)?,
        rev_log: word(data, 2)?,
    })
}

/// One log step: keccak256(previous || the digest's 48 bytes).
fn chain(h: &[u8; 32], c: &DigestBytes) -> [u8; 32] {
    let mut k = Keccak256::new();
    k.update(h);
    k.update(c);
    k.finalize().into()
}

/// The member tree's leaves (zero digest = revoked), after every check above.
#[derive(Debug, Clone)]
pub struct MemberTree {
    leaves: Vec<Digest>,
    root: Digest,
}

impl MemberTree {
    pub fn rebuild(
        events: &[RegistryEvent],
        state: &RegistryState,
    ) -> Result<MemberTree, TreeError> {
        let mut leaves: Vec<Digest> = Vec::new();
        let mut index: std::collections::HashMap<DigestBytes, usize> =
            std::collections::HashMap::new();
        let mut log = [0u8; 32];
        let mut rev_log = [0u8; 32];
        let mut revoked = 0u64;
        for ev in events {
            match ev {
                RegistryEvent::Added {
                    first_index,
                    commitments,
                    log: ev_log,
                } => {
                    if *first_index != leaves.len() as u64 {
                        return Err(TreeError::Gap {
                            expected: leaves.len() as u64,
                            got: *first_index,
                        });
                    }
                    for c in commitments {
                        let d = m::digest_from_bytes(c).ok_or(TreeError::NonCanonical)?;
                        if d == ZERO {
                            return Err(TreeError::NonCanonical);
                        }
                        if index.insert(*c, leaves.len()).is_some() {
                            return Err(TreeError::LogMismatch);
                        }
                        leaves.push(d);
                        log = chain(&log, c);
                    }
                    if &log != ev_log {
                        return Err(TreeError::LogMismatch);
                    }
                }
                RegistryEvent::Revoked {
                    commitments,
                    rev_log: ev_rev,
                } => {
                    for c in commitments {
                        let i = *index.get(c).ok_or(TreeError::UnknownRevocation)?;
                        if leaves[i] == ZERO {
                            return Err(TreeError::UnknownRevocation);
                        }
                        leaves[i] = ZERO;
                        revoked += 1;
                        rev_log = chain(&rev_log, c);
                    }
                    if &rev_log != ev_rev {
                        return Err(TreeError::LogMismatch);
                    }
                }
            }
        }
        if leaves.len() as u64 != state.count
            || log != state.log
            || revoked != state.revoked
            || rev_log != state.rev_log
        {
            return Err(TreeError::LogMismatch);
        }
        if leaves.len() > (1usize << m::DEPTH) {
            return Err(TreeError::TooManyLeaves);
        }
        let root = tree::root(&leaves).ok_or(TreeError::TooManyLeaves)?;
        if m::digest_from_bytes(&state.root) != Some(root) {
            return Err(TreeError::RootMismatch);
        }
        Ok(MemberTree { leaves, root })
    }

    pub fn root(&self) -> Digest {
        self.root
    }

    pub fn len(&self) -> usize {
        self.leaves.len()
    }

    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    /// The path of a live leaf equal to `commitment`.
    pub fn path_for(&self, commitment: &Digest) -> Result<MerklePath, TreeError> {
        if *commitment == ZERO {
            return Err(TreeError::NotRegistered);
        }
        let i = self
            .leaves
            .iter()
            .position(|l| l == commitment)
            .ok_or(TreeError::NotRegistered)?;
        tree::path(&self.leaves, i).ok_or(TreeError::NotRegistered)
    }
}
