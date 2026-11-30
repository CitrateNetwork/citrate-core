//! Off-chain check of a `MembershipProof` (TOK1B I3-9, the node proof duty), equal in outcome to
//! chain `CitrateMembershipVerifier.verify` minus the root-source lookup (the root's status is a
//! chain read: `rootStatus(attestor, credScope, root)`, by eth_call).
//!
//! Order of checks, as on chain: depth in 1..32, root != 0, scope == the Citrate SBT scope, then
//! the Groth16 pairing check over [root, nullifier, hash(message), hash(scope)]. Root and nullifier
//! must be canonical scalars (< r) like the vendored verifier's `checkField`; every proof
//! coordinate must be canonical (< q), on the curve and in the subgroup like the 0x06-0x08
//! precompiles. One difference, stricter: a point at infinity is refused outright (the
//! precompiles would take (0, 0) as infinity and the pairing would then fail anyway).

use ark_bn254::{Bn254, Fr, G1Affine, G1Projective};
use ark_ec::pairing::Pairing;
use ark_ec::{AffineRepr, CurveGroup};
use ark_ff::{BigInt, PrimeField, Zero};

use crate::field::{hash_to_field, U256};
use crate::pins::{MAX_DEPTH, MIN_DEPTH};
use crate::vk::{g1_checked, g2_checked, VerifyingKeys, N_PUBLIC};

/// The chain tuple `MembershipProof(uint256 merkleTreeDepth, uint256 merkleTreeRoot, uint256
/// nullifier, uint256 scope, uint256[8] points)`, points in Semaphore's packed order
/// [A.x, A.y, B.x.c1, B.x.c0, B.y.c1, B.y.c0, C.x, C.y].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MembershipProof {
    pub merkle_tree_depth: U256,
    pub merkle_tree_root: U256,
    pub nullifier: U256,
    pub scope: U256,
    pub points: [U256; 8],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerifyError {
    DepthNotSupported,
    /// Root 0 is refused (chain A2K-05: an out-of-range merkleProofLength proves root 0).
    RootZero,
    WrongScope,
    /// A public input (root or nullifier) is not below the scalar modulus r.
    NonCanonicalSignal(&'static str),
    /// A proof point is non-canonical, off the curve, outside the subgroup, or the identity.
    BadPoint(&'static str),
    InvalidProof,
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VerifyError::DepthNotSupported => write!(f, "membership proof depth is outside 1..32"),
            VerifyError::RootZero => write!(f, "membership proof root is 0"),
            VerifyError::WrongScope => write!(
                f,
                "membership proof is not for the Citrate SBT scope of this chain"
            ),
            VerifyError::NonCanonicalSignal(w) => {
                write!(f, "membership proof {w} is not a canonical field element")
            }
            VerifyError::BadPoint(w) => {
                write!(f, "membership proof point {w} is not a valid curve point")
            }
            VerifyError::InvalidProof => write!(f, "membership proof does not verify"),
        }
    }
}

impl std::error::Error for VerifyError {}

fn depth_of(p: &MembershipProof) -> Result<u32, VerifyError> {
    let l = p.merkle_tree_depth.to_limbs_le();
    if l[1] != 0
        || l[2] != 0
        || l[3] != 0
        || l[0] < u64::from(MIN_DEPTH)
        || l[0] > u64::from(MAX_DEPTH)
    {
        return Err(VerifyError::DepthNotSupported);
    }
    Ok(l[0] as u32)
}

fn fr_canonical(v: &U256, what: &'static str) -> Result<Fr, VerifyError> {
    Fr::from_bigint(BigInt::new(v.to_limbs_le())).ok_or(VerifyError::NonCanonicalSignal(what))
}

/// The Groth16 check alone (no scope policy): does `p` prove membership in `p.merkle_tree_root`
/// with this nullifier, for `message` and `p.scope`?
pub fn verify_proof(
    vks: &VerifyingKeys,
    p: &MembershipProof,
    message: &U256,
) -> Result<(), VerifyError> {
    let depth = depth_of(p)?;
    if p.merkle_tree_root.is_zero() {
        return Err(VerifyError::RootZero);
    }
    let public: [Fr; N_PUBLIC] = [
        fr_canonical(&p.merkle_tree_root, "root")?,
        fr_canonical(&p.nullifier, "nullifier")?,
        fr_canonical(&hash_to_field(message), "message hash")?,
        fr_canonical(&hash_to_field(&p.scope), "scope hash")?,
    ];
    let pt = &p.points;
    let a = g1_checked(&pt[0], &pt[1]).ok_or(VerifyError::BadPoint("A"))?;
    let b = g2_checked(&pt[3], &pt[2], &pt[5], &pt[4]).ok_or(VerifyError::BadPoint("B"))?;
    let c = g1_checked(&pt[6], &pt[7]).ok_or(VerifyError::BadPoint("C"))?;

    let i = (depth - 1) as usize;
    let ic = &vks.ic[i];
    let mut vk_x: G1Projective = ic[0].into_group();
    for (s, base) in public.iter().zip(ic.iter().skip(1)) {
        vk_x += base.mul_bigint(s.into_bigint());
    }
    let vk_x: G1Affine = vk_x.into_affine();

    // e(-A, B) * e(alpha, beta) * e(vk_x, gamma) * e(C, delta) == 1
    let out = Bn254::multi_pairing(
        [(-a.into_group()).into_affine(), vks.alpha, vk_x, c],
        [b, vks.beta, vks.gamma, vks.delta[i]],
    );
    if out.is_zero() {
        Ok(())
    } else {
        Err(VerifyError::InvalidProof)
    }
}

/// The full off-chain check for this chain: `expected_scope` is [`crate::field::sbt_scope`] of the
/// chain id. The scope is compared before any curve work, as on chain.
pub fn verify_membership(
    vks: &VerifyingKeys,
    p: &MembershipProof,
    message: &U256,
    expected_scope: &U256,
) -> Result<(), VerifyError> {
    depth_of(p)?;
    if p.merkle_tree_root.is_zero() {
        return Err(VerifyError::RootZero);
    }
    if p.scope != *expected_scope {
        return Err(VerifyError::WrongScope);
    }
    verify_proof(vks, p, message)
}
