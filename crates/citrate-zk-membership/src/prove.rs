//! The in-app membership prover (TOK1B I3-4): Semaphore v4 Groth16 proofs made in Rust, so the
//! member's secret never crosses into the webview. Same algorithm and output as snarkjs 0.7.5
//! `groth16.prove` (what `@semaphore-protocol/proof@4.14.5` calls), on ark 0.4.
//!
//! [`prove_membership`] refuses to return a proof unless (1) the circuit's computed root equals
//! the root the caller read from chain for this attestor (a wrong secret or a stale path is
//! refused here, before anything is signed), and (2) the finished proof verifies under the
//! embedded verification key, with the chain's checks. The blinding scalars r and s, the witness,
//! and every polynomial derived from it are wiped before return.

use ark_bn254::{Fr, G1Affine, G1Projective, G2Affine, G2Projective};
use ark_ec::{AffineRepr, CurveGroup};
use ark_ff::{BigInt, Field, PrimeField, UniformRand, Zero};
use ark_poly::{EvaluationDomain, Radix2EvaluationDomain};
use zeroize::{Zeroize, Zeroizing};

use crate::artifact::PinnedArtifact;
use crate::field::{hash_to_field, U256};
use crate::secret::{SecretScalar, Witness};
use crate::verify::{verify_membership, MembershipProof, VerifyError};
use crate::vk::{fq_to_u256, fr_to_u256, VerifyingKeys};
use crate::witness::{self, PublicPathInputs, WitnessError};
use crate::zkey::{ProvingKey, ZkeyError};

#[derive(Debug, PartialEq, Eq)]
pub enum ProveError {
    Witness(WitnessError),
    Zkey(ZkeyError),
    /// The calculator and the proving key are for different depths or circuits.
    ArtifactMismatch,
    /// The circuit's root is not the expected root: wrong secret, wrong path, or a stale tree.
    RootMismatch,
    /// The finished proof failed its own check (never returned).
    SelfCheck(VerifyError),
}

impl std::fmt::Display for ProveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProveError::Witness(e) => write!(f, "{e}"),
            ProveError::Zkey(e) => write!(f, "{e}"),
            ProveError::ArtifactMismatch => write!(f, "membership circuit and proving key do not match"),
            ProveError::RootMismatch => write!(
                f,
                "this identity is not in the attestor's current tree (wrong secret, wrong path or a stale tree); no proof made"
            ),
            ProveError::SelfCheck(e) => write!(f, "the new proof did not pass its own check: {e}"),
        }
    }
}

impl std::error::Error for ProveError {}

impl From<WitnessError> for ProveError {
    fn from(e: WitnessError) -> Self {
        ProveError::Witness(e)
    }
}

/// What the member proves: the path in the attestor's tree (built locally from chain events),
/// the root read from chain for that attestor, and the message and scope read from chain
/// (`verifier.mintMessage` / `reproofMessage`, `verifier.sbtScope()`).
pub struct MembershipStatement<'a> {
    pub expected_root: U256,
    pub merkle_proof_length: u32,
    pub merkle_proof_index: u64,
    /// Exactly the circuit depth, zero-padded.
    pub merkle_proof_siblings: &'a [U256],
    pub message: U256,
    pub scope: U256,
}

/// A Groth16 proof (A, B, C) with the witness's public outputs.
struct RawProof {
    a: G1Affine,
    b: G2Affine,
    c: G1Affine,
}

fn ifft_shift_fft(domain: &Radix2EvaluationDomain<Fr>, shift: Fr, v: &mut Vec<Fr>) {
    domain.ifft_in_place(v);
    Radix2EvaluationDomain::<Fr>::distribute_powers_and_mul_by_const(v, shift, Fr::ONE);
    domain.fft_in_place(v);
}

/// snarkjs groth16 prove: A, B, C evaluations from the key's coefficients, the quotient on the
/// odd coset of the 2n domain, then the five multi-scalar multiplications and the blinding.
fn groth16(pk: &ProvingKey, w: &Witness) -> Result<RawProof, ProveError> {
    let w = &w.0;
    if w.len() != pk.n_vars {
        return Err(ProveError::ArtifactMismatch);
    }
    let n = pk.domain_size;
    let domain = Radix2EvaluationDomain::<Fr>::new(n).ok_or(ProveError::ArtifactMismatch)?;
    if domain.size() != n {
        return Err(ProveError::ArtifactMismatch);
    }
    let shift = Radix2EvaluationDomain::<Fr>::new(2 * n)
        .ok_or(ProveError::ArtifactMismatch)?
        .element(1);

    let mut a = Zeroizing::new(vec![Fr::zero(); n]);
    let mut b = Zeroizing::new(vec![Fr::zero(); n]);
    for k in &pk.coefs {
        let t = k.value * w[k.signal as usize];
        if k.matrix == 0 {
            a[k.constraint as usize] += t;
        } else {
            b[k.constraint as usize] += t;
        }
    }
    let mut c: Zeroizing<Vec<Fr>> =
        Zeroizing::new(a.iter().zip(b.iter()).map(|(x, y)| *x * y).collect());
    ifft_shift_fft(&domain, shift, &mut a);
    ifft_shift_fft(&domain, shift, &mut b);
    ifft_shift_fft(&domain, shift, &mut c);
    let h: Zeroizing<Vec<Fr>> = Zeroizing::new((0..n).map(|i| a[i] * b[i] - c[i]).collect());
    drop(a);
    drop(b);
    drop(c);

    let mut rng = rand::rngs::OsRng;
    let r = Zeroizing::new(Fr::rand(&mut rng));
    let s = Zeroizing::new(Fr::rand(&mut rng));

    // The scalars go to the MSM as big integers held in wiping vectors, and the MSM is the in-crate
    // msm_wiped: ark's msm / msm_bigint would keep unwiped copies (big integers, wNAF digits).
    let ints = |v: &[Fr]| -> Zeroizing<Vec<BigInt<4>>> {
        Zeroizing::new(v.iter().map(|x| x.into_bigint()).collect())
    };
    let w_int = ints(w);
    let h_int = ints(&h);
    drop(h);
    let check = |bases: usize, scalars: usize| -> Result<(), ProveError> {
        if bases == scalars {
            Ok(())
        } else {
            Err(ProveError::ArtifactMismatch)
        }
    };
    check(pk.a.len(), w_int.len())?;
    check(pk.b1.len(), w_int.len())?;
    check(pk.b2.len(), w_int.len())?;
    check(pk.c.len(), w_int.len() - (pk.n_public + 1))?;
    check(pk.h.len(), h_int.len())?;
    let mut pi_a = msm_wiped::<G1Projective>(&pk.a, &w_int) + pk.alpha1 + pk.delta1 * *r;
    let mut pi_b = msm_wiped::<G2Projective>(&pk.b2, &w_int) + pk.beta2 + pk.delta2 * *s;
    let mut pib1 = msm_wiped::<G1Projective>(&pk.b1, &w_int) + pk.beta1 + pk.delta1 * *s;
    let mut pi_c = msm_wiped::<G1Projective>(&pk.c, &w_int[pk.n_public + 1..])
        + msm_wiped::<G1Projective>(&pk.h, &h_int);
    drop(w_int);
    drop(h_int);
    pi_c += pi_a * *s;
    pi_c += pib1 * *r;
    pi_c -= pk.delta1 * (*r * *s);
    let out = RawProof {
        a: pi_a.into_affine(),
        b: pi_b.into_affine(),
        c: pi_c.into_affine(),
    };
    pi_a.zeroize();
    pi_b.zeroize();
    pib1.zeroize();
    pi_c.zeroize();
    Ok(out)
}

/// Proves membership for `secret` and returns the chain tuple. `wasm` and `zkey` must be the
/// pinned artifacts of one depth; `vks` the embedded verification keys.
pub fn prove_membership(
    wasm: &PinnedArtifact,
    zkey: &PinnedArtifact,
    vks: &VerifyingKeys,
    secret: &SecretScalar,
    st: &MembershipStatement<'_>,
) -> Result<MembershipProof, ProveError> {
    if wasm.depth() != zkey.depth() {
        return Err(ProveError::ArtifactMismatch);
    }
    let pk = ProvingKey::read(zkey, vks).map_err(ProveError::Zkey)?;
    let inputs = PublicPathInputs {
        merkle_proof_length: st.merkle_proof_length,
        merkle_proof_index: st.merkle_proof_index,
        merkle_proof_siblings: st.merkle_proof_siblings,
        message_hash: hash_to_field(&st.message),
        scope_hash: hash_to_field(&st.scope),
    };
    let w = witness::calculate(wasm, secret, &inputs)?;
    if w.len() != pk.n_vars || w.len() < 5 {
        return Err(ProveError::ArtifactMismatch);
    }
    // Public signals: w[1] = root, w[2] = nullifier, w[3] = hash(message), w[4] = hash(scope).
    let root = fr_to_u256(&w.0[1]);
    if root != st.expected_root {
        return Err(ProveError::RootMismatch);
    }
    let nullifier = fr_to_u256(&w.0[2]);
    if fr_to_u256(&w.0[3]) != inputs.message_hash || fr_to_u256(&w.0[4]) != inputs.scope_hash {
        return Err(ProveError::ArtifactMismatch);
    }
    let raw = groth16(&pk, &w)?;
    drop(w);
    let proof = MembershipProof {
        merkle_tree_depth: U256::from_u64(u64::from(pk.depth)),
        merkle_tree_root: root,
        nullifier,
        scope: st.scope,
        points: [
            fq_to_u256(&raw.a.x),
            fq_to_u256(&raw.a.y),
            fq_to_u256(&raw.b.x.c1),
            fq_to_u256(&raw.b.x.c0),
            fq_to_u256(&raw.b.y.c1),
            fq_to_u256(&raw.b.y.c0),
            fq_to_u256(&raw.c.x),
            fq_to_u256(&raw.c.y),
        ],
    };
    if raw.a.is_zero() || raw.b.is_zero() || raw.c.is_zero() {
        return Err(ProveError::SelfCheck(VerifyError::BadPoint("identity")));
    }
    verify_membership(vks, &proof, &st.message, &st.scope).map_err(ProveError::SelfCheck)?;
    Ok(proof)
}

/// Window width for [`msm_wiped`] (Pippenger): about ln(n) + 2, as ark uses, capped at 16.
fn msm_window(n: usize) -> usize {
    if n < 32 {
        3
    } else {
        ((usize::BITS - n.leading_zeros()) as usize * 69 / 100 + 2).min(16)
    }
}

/// `c` bits of `s` starting at bit `start` (little-endian limbs).
fn window_bits(s: &BigInt<4>, start: usize, c: usize) -> usize {
    let limb = start / 64;
    if limb >= 4 {
        return 0;
    }
    let off = start % 64;
    let mut v = s.0[limb] >> off;
    if off + c > 64 && limb + 1 < 4 {
        v |= s.0[limb + 1] << (64 - off);
    }
    (v & ((1u64 << c) - 1)) as usize
}

/// Sum of scalars[i] * bases[i] (unsigned-window Pippenger) that keeps nothing derived from the
/// scalars outside wiping storage: the scalars are read in place, a window's digit lives only in a
/// register-sized local, and the buckets, running sums and accumulator are wiped before return.
/// ark-ec 0.4.2's msm_bigint takes the wNAF path for these curves and keeps an unwiped `Vec<i64>`
/// of every scalar's digits (make_digits); the witness is secret, so the prover uses this instead.
///
/// NOT constant time (boundary for the L9 decision): which bucket a base is added to is chosen by a
/// secret digit, so the memory access pattern, and the point-addition timing, depend on the
/// witness. The same holds for ark's MSM and for snarkjs. The threat it leaves is a local
/// cache/timing observer on the member's own machine during proving.
fn msm_wiped<G: CurveGroup + Zeroize>(bases: &[G::Affine], scalars: &[BigInt<4>]) -> G {
    let n = bases.len().min(scalars.len());
    if n == 0 {
        return G::zero();
    }
    let c = msm_window(n);
    let num_bits = Fr::MODULUS_BIT_SIZE as usize;
    let windows = num_bits.div_ceil(c);
    let mut total = Zeroizing::new(G::zero());
    // Bucket 0 takes the zero digits and is discarded, so there is no branch on a secret digit.
    let mut buckets: Zeroizing<Vec<G>> = Zeroizing::new(vec![G::zero(); 1 << c]);
    for w in (0..windows).rev() {
        for _ in 0..c {
            total.double_in_place();
        }
        for b in buckets.iter_mut() {
            *b = G::zero();
        }
        for (s, base) in scalars[..n].iter().zip(&bases[..n]) {
            buckets[window_bits(s, w * c, c)] += base;
        }
        let mut running = Zeroizing::new(G::zero());
        let mut sum = Zeroizing::new(G::zero());
        for b in buckets[1..].iter().rev() {
            *running += b;
            *sum += *running;
        }
        *total += *sum;
    }
    // A copy for the caller, who wipes it; `total` itself is wiped on drop.
    *total
}

#[cfg(test)]
mod msm_wiped_tests {
    use super::*;
    use ark_ec::VariableBaseMSM;
    use rand::{rngs::StdRng, SeedableRng};

    fn check<G: CurveGroup<ScalarField = Fr> + Zeroize + VariableBaseMSM>(n: usize)
    where
        G::Affine: Copy,
    {
        let mut rng = StdRng::seed_from_u64(0x1334);
        let bases: Vec<G::Affine> = (0..n).map(|_| G::rand(&mut rng).into_affine()).collect();
        let mut scalars: Vec<BigInt<4>> =
            (0..n).map(|_| Fr::rand(&mut rng).into_bigint()).collect();
        if n > 2 {
            scalars[0] = BigInt::zero();
            scalars[1] = (-Fr::from(1u64)).into_bigint(); // r - 1, the top of the field
        }
        let want = <G as VariableBaseMSM>::msm_bigint(&bases, &scalars);
        assert_eq!(msm_wiped::<G>(&bases, &scalars), want, "n = {n}");
    }

    /// RED TEST (I3-4 zeroize): the in-crate MSM equals ark's for every size class, so the prover
    /// can use it instead of ark's msm_bigint, whose wNAF path keeps an unwiped digit copy of the
    /// witness (ark-ec 0.4.2 make_digits).
    #[test]
    fn msm_wiped_matches_ark_g1_and_g2() {
        for n in [0usize, 1, 2, 3, 31, 32, 33, 300] {
            check::<G1Projective>(n);
        }
        for n in [1usize, 5, 64] {
            check::<G2Projective>(n);
        }
    }
}
