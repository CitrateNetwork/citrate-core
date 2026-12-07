//! Semaphore v4 verification keys (`verification-keys.json`, `@semaphore-protocol/proof@4.14.5`),
//! one Groth16 key per tree depth 1..32. The file is embedded and its sha256 is checked against
//! [`crate::pins::VK_JSON_SHA256`] before it is parsed. Each point is checked canonical (every
//! coordinate below the base-field modulus), on the curve and in the prime-order subgroup.
//!
//! snarkjs JSON layout: G1 = [x, y, "1"]; G2 = [[x.c0, x.c1], [y.c0, y.c1], ["1", "0"]]. (The
//! Solidity verifier stores G2 the other way round, c1 first, as the 0x08 precompile expects; the
//! tests check both views agree for alpha, beta and gamma.)

use ark_bn254::{Fq, Fq2, G1Affine, G2Affine};
use ark_ec::AffineRepr;
use ark_ff::{BigInt, PrimeField};
use serde_json::Value;

use crate::artifact::sha256_hex;
use crate::field::U256;
use crate::pins::{MAX_DEPTH, VK_JSON_SHA256};

/// The embedded file, byte-identical to the npm package (its sha256 is the pin).
pub const EMBEDDED_VK_JSON: &[u8] =
    include_bytes!("../artifacts/semaphore-4.14.5/verification-keys.json");

/// Public inputs per proof: [merkleTreeRoot, nullifier, hash(message), hash(scope)].
pub const N_PUBLIC: usize = 4;

#[derive(Debug, PartialEq, Eq)]
pub enum VkError {
    /// The bytes do not hash to the pin. Nothing was parsed.
    PinMismatch(String),
    Malformed(&'static str),
    BadPoint(&'static str),
}

impl std::fmt::Display for VkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VkError::PinMismatch(got) => write!(
                f,
                "verification keys do not match the pinned sha256 (got {got}); refused before use"
            ),
            VkError::Malformed(w) => write!(f, "verification keys malformed: {w}"),
            VkError::BadPoint(w) => write!(f, "verification keys hold an invalid curve point: {w}"),
        }
    }
}

impl std::error::Error for VkError {}

/// One Groth16 key per depth, sharing alpha, beta and gamma (Semaphore's layout).
#[derive(Clone, Debug)]
pub struct VerifyingKeys {
    pub(crate) alpha: G1Affine,
    pub(crate) beta: G2Affine,
    pub(crate) gamma: G2Affine,
    /// index = depth - 1
    pub(crate) delta: Vec<G2Affine>,
    /// index = depth - 1; IC[0] + sum(public[i] * IC[i + 1])
    pub(crate) ic: Vec<[G1Affine; N_PUBLIC + 1]>,
}

/// A base-field element from a canonical U256 (None when >= q).
pub(crate) fn fq_canonical(v: &U256) -> Option<Fq> {
    Fq::from_bigint(BigInt::new(v.to_limbs_le()))
}

/// A G1 point from canonical affine coordinates; the identity and off-curve points are refused.
/// (BN254 G1 has cofactor 1, so on-curve means in the subgroup.)
pub(crate) fn g1_checked(x: &U256, y: &U256) -> Option<G1Affine> {
    if x.is_zero() && y.is_zero() {
        return None;
    }
    let p = G1Affine::new_unchecked(fq_canonical(x)?, fq_canonical(y)?);
    (p.is_on_curve() && p.is_in_correct_subgroup_assuming_on_curve()).then_some(p)
}

/// A G2 point from canonical coordinates x = x_c0 + x_c1 * u, y = y_c0 + y_c1 * u; the identity,
/// off-curve and out-of-subgroup points are refused (BN254 G2 has a large cofactor).
pub(crate) fn g2_checked(x_c0: &U256, x_c1: &U256, y_c0: &U256, y_c1: &U256) -> Option<G2Affine> {
    if [x_c0, x_c1, y_c0, y_c1].iter().all(|v| v.is_zero()) {
        return None;
    }
    let x = Fq2::new(fq_canonical(x_c0)?, fq_canonical(x_c1)?);
    let y = Fq2::new(fq_canonical(y_c0)?, fq_canonical(y_c1)?);
    let p = G2Affine::new_unchecked(x, y);
    (p.is_on_curve() && p.is_in_correct_subgroup_assuming_on_curve()).then_some(p)
}

fn dec(v: &Value) -> Result<U256, VkError> {
    let s = v
        .as_str()
        .ok_or(VkError::Malformed("coordinate is not a string"))?;
    U256::from_dec(s).map_err(|_| VkError::Malformed("coordinate is not a canonical decimal"))
}

fn g1_json(v: &Value, what: &'static str) -> Result<G1Affine, VkError> {
    let a = v.as_array().ok_or(VkError::Malformed(what))?;
    if a.len() != 3 || a[2].as_str() != Some("1") {
        return Err(VkError::Malformed(what));
    }
    g1_checked(&dec(&a[0])?, &dec(&a[1])?).ok_or(VkError::BadPoint(what))
}

fn g2_json(v: &Value, what: &'static str) -> Result<G2Affine, VkError> {
    let a = v.as_array().ok_or(VkError::Malformed(what))?;
    let pair = |i: usize| -> Result<(U256, U256), VkError> {
        let p = a
            .get(i)
            .and_then(Value::as_array)
            .ok_or(VkError::Malformed(what))?;
        if p.len() != 2 {
            return Err(VkError::Malformed(what));
        }
        Ok((dec(&p[0])?, dec(&p[1])?))
    };
    if a.len() != 3 {
        return Err(VkError::Malformed(what));
    }
    let (x0, x1) = pair(0)?;
    let (y0, y1) = pair(1)?;
    let (z0, z1) = pair(2)?;
    if z0 != U256::from_u64(1) || !z1.is_zero() {
        return Err(VkError::Malformed(what));
    }
    g2_checked(&x0, &x1, &y0, &y1).ok_or(VkError::BadPoint(what))
}

impl VerifyingKeys {
    /// The embedded keys, checked against the pin and parsed.
    pub fn embedded() -> Result<VerifyingKeys, VkError> {
        VerifyingKeys::from_pinned_json(EMBEDDED_VK_JSON)
    }

    /// Accepts `bytes` only if they hash to [`VK_JSON_SHA256`]; only then are they parsed.
    pub fn from_pinned_json(bytes: &[u8]) -> Result<VerifyingKeys, VkError> {
        let got = sha256_hex(bytes);
        if got != VK_JSON_SHA256 {
            return Err(VkError::PinMismatch(got));
        }
        let v: Value = serde_json::from_slice(bytes).map_err(|_| VkError::Malformed("not JSON"))?;
        if v.get("protocol").and_then(Value::as_str) != Some("groth16")
            || v.get("curve").and_then(Value::as_str) != Some("bn128")
            || v.get("nPublic").and_then(Value::as_u64) != Some(N_PUBLIC as u64)
        {
            return Err(VkError::Malformed(
                "not a groth16 bn128 key with 4 public inputs",
            ));
        }
        let alpha = g1_json(&v["vk_alpha_1"], "alpha")?;
        let beta = g2_json(&v["vk_beta_2"], "beta")?;
        let gamma = g2_json(&v["vk_gamma_2"], "gamma")?;
        let deltas = v["vk_delta_2"]
            .as_array()
            .ok_or(VkError::Malformed("delta"))?;
        let ics = v["IC"].as_array().ok_or(VkError::Malformed("IC"))?;
        if deltas.len() != MAX_DEPTH as usize || ics.len() != MAX_DEPTH as usize {
            return Err(VkError::Malformed("expected one key per depth 1..32"));
        }
        let delta = deltas
            .iter()
            .map(|d| g2_json(d, "delta"))
            .collect::<Result<Vec<_>, _>>()?;
        let mut ic = Vec::with_capacity(ics.len());
        for set in ics {
            let pts = set.as_array().ok_or(VkError::Malformed("IC"))?;
            if pts.len() != N_PUBLIC + 1 {
                return Err(VkError::Malformed("IC set size"));
            }
            let mut arr = [G1Affine::zero(); N_PUBLIC + 1];
            for (slot, p) in arr.iter_mut().zip(pts) {
                *slot = g1_json(p, "IC")?;
            }
            ic.push(arr);
        }
        Ok(VerifyingKeys {
            alpha,
            beta,
            gamma,
            delta,
            ic,
        })
    }

    /// alpha as (x, y), for cross-checking against the Solidity verifier's constants.
    pub fn alpha_xy(&self) -> (U256, U256) {
        (fq_to_u256(&self.alpha.x), fq_to_u256(&self.alpha.y))
    }

    /// beta as Solidity stores it: (x1, x2, y1, y2) = (x.c1, x.c0, y.c1, y.c0).
    pub fn beta_solidity(&self) -> [U256; 4] {
        g2_solidity(&self.beta)
    }

    /// gamma as Solidity stores it: (x1, x2, y1, y2) = (x.c1, x.c0, y.c1, y.c0).
    pub fn gamma_solidity(&self) -> [U256; 4] {
        g2_solidity(&self.gamma)
    }

    /// The 14 key words of one depth in the order of the chain's vendored
    /// `SemaphoreVerifierKeyPts.getPts`: delta (x.c1, x.c0, y.c1, y.c0), then IC[0..5] as (x, y).
    /// None outside 1..32.
    pub fn key_words(&self, depth: u32) -> Option<[U256; 14]> {
        if !(crate::pins::MIN_DEPTH..=MAX_DEPTH).contains(&depth) {
            return None;
        }
        let i = (depth - 1) as usize;
        let mut w = [U256::ZERO; 14];
        w[..4].copy_from_slice(&g2_solidity(&self.delta[i]));
        for (j, p) in self.ic[i].iter().enumerate() {
            w[4 + 2 * j] = fq_to_u256(&p.x);
            w[5 + 2 * j] = fq_to_u256(&p.y);
        }
        Some(w)
    }
}

pub(crate) fn fr_to_u256(v: &ark_bn254::Fr) -> U256 {
    U256::from_limbs_le(v.into_bigint().0)
}

pub(crate) fn fq_to_u256(v: &Fq) -> U256 {
    U256::from_limbs_le(v.into_bigint().0)
}

fn g2_solidity(p: &G2Affine) -> [U256; 4] {
    [
        fq_to_u256(&p.x.c1),
        fq_to_u256(&p.x.c0),
        fq_to_u256(&p.y.c1),
        fq_to_u256(&p.y.c0),
    ]
}
