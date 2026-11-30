//! Reader for snarkjs Groth16 proving keys (`.zkey`, binfile "zkey" version 1), the format of the
//! pinned Semaphore artifacts. Only a [`PinnedArtifact`] of kind Zkey is read, so the bytes were
//! matched to their pin first; the reader still checks every length and refuses anything that
//! does not fit, and checks the key's alpha, beta and delta against the embedded verification key
//! of the same depth.
//!
//! Encodings (snarkjs / ffjavascript): base-field coordinates are little-endian Montgomery form;
//! G2 coordinates are (c0, c1); the point at infinity is all zero bytes; constraint coefficients
//! are Montgomery form applied twice (x R^2 mod r), so that a Montgomery product with a plain
//! witness value gives the Montgomery form of the product.

use ark_bn254::{Fq, Fq2, Fr, G1Affine, G2Affine};
use ark_ec::AffineRepr;
use ark_ff::{BigInt, PrimeField};

use crate::artifact::{ArtifactKind, PinnedArtifact};
use crate::vk::VerifyingKeys;

#[derive(Debug, PartialEq, Eq)]
pub enum ZkeyError {
    WrongArtifact,
    Malformed(&'static str),
    BadPoint(&'static str),
    /// The proving key does not belong to the verification key of its depth.
    KeyMismatch(&'static str),
}

impl std::fmt::Display for ZkeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ZkeyError::WrongArtifact => write!(f, "not a proving key artifact"),
            ZkeyError::Malformed(w) => write!(f, "proving key malformed: {w}"),
            ZkeyError::BadPoint(w) => write!(f, "proving key holds an invalid point: {w}"),
            ZkeyError::KeyMismatch(w) => {
                write!(f, "proving key does not match the verification key: {w}")
            }
        }
    }
}

impl std::error::Error for ZkeyError {}

/// One R1CS coefficient: matrix (0 = A, 1 = B), constraint row, signal, value.
pub(crate) struct Coef {
    pub(crate) matrix: u8,
    pub(crate) constraint: u32,
    pub(crate) signal: u32,
    pub(crate) value: Fr,
}

pub struct ProvingKey {
    pub(crate) depth: u32,
    pub(crate) n_vars: usize,
    pub(crate) n_public: usize,
    pub(crate) domain_size: usize,
    pub(crate) alpha1: G1Affine,
    pub(crate) beta1: G1Affine,
    pub(crate) beta2: G2Affine,
    pub(crate) delta1: G1Affine,
    pub(crate) delta2: G2Affine,
    pub(crate) coefs: Vec<Coef>,
    pub(crate) a: Vec<G1Affine>,
    pub(crate) b1: Vec<G1Affine>,
    pub(crate) b2: Vec<G2Affine>,
    pub(crate) c: Vec<G1Affine>,
    pub(crate) h: Vec<G1Affine>,
}

impl std::fmt::Debug for ProvingKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "ProvingKey(depth {}, {} vars, domain {})",
            self.depth, self.n_vars, self.domain_size
        )
    }
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ZkeyError> {
        let end = self
            .p
            .checked_add(n)
            .ok_or(ZkeyError::Malformed("length overflow"))?;
        let s = self
            .b
            .get(self.p..end)
            .ok_or(ZkeyError::Malformed("truncated"))?;
        self.p = end;
        Ok(s)
    }
    fn u32(&mut self) -> Result<u32, ZkeyError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn u64(&mut self) -> Result<u64, ZkeyError> {
        let s = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(s);
        Ok(u64::from_le_bytes(a))
    }
    fn limbs(&mut self) -> Result<[u64; 4], ZkeyError> {
        let s = self.take(32)?;
        let mut out = [0u64; 4];
        for (i, l) in out.iter_mut().enumerate() {
            let mut a = [0u8; 8];
            a.copy_from_slice(&s[8 * i..8 * i + 8]);
            *l = u64::from_le_bytes(a);
        }
        Ok(out)
    }
    /// A base-field element stored in Montgomery form; refuses a non-canonical representation.
    fn fq_mont(&mut self) -> Result<Fq, ZkeyError> {
        let l = self.limbs()?;
        // A Montgomery representation is canonical when it is below q.
        Fq::from_bigint(BigInt::new(l)).ok_or(ZkeyError::Malformed("coordinate not below q"))?;
        Ok(Fq::new_unchecked(BigInt::new(l)))
    }
    fn g1(&mut self, what: &'static str) -> Result<G1Affine, ZkeyError> {
        let x = self.fq_mont()?;
        let y = self.fq_mont()?;
        if x == Fq::from(0u64) && y == Fq::from(0u64) {
            return Ok(G1Affine::zero());
        }
        let p = G1Affine::new_unchecked(x, y);
        if !p.is_on_curve() {
            return Err(ZkeyError::BadPoint(what));
        }
        Ok(p)
    }
    fn g2(&mut self, what: &'static str) -> Result<G2Affine, ZkeyError> {
        let x = Fq2::new(self.fq_mont()?, self.fq_mont()?);
        let y = Fq2::new(self.fq_mont()?, self.fq_mont()?);
        if x == Fq2::from(0u64) && y == Fq2::from(0u64) {
            return Ok(G2Affine::zero());
        }
        let p = G2Affine::new_unchecked(x, y);
        if !p.is_on_curve() || !p.is_in_correct_subgroup_assuming_on_curve() {
            return Err(ZkeyError::BadPoint(what));
        }
        Ok(p)
    }
}

/// BN254 base and scalar moduli, little-endian limbs (the zkey header carries both).
const Q_LIMBS: [u64; 4] = [
    0x3c20_8c16_d87c_fd47,
    0x9781_6a91_6871_ca8d,
    0xb850_45b6_8181_585d,
    0x3064_4e72_e131_a029,
];
const R_LIMBS: [u64; 4] = [
    0x43e1_f593_f000_0001,
    0x2833_e848_79b9_7091,
    0xb850_45b6_8181_585d,
    0x3064_4e72_e131_a029,
];

impl ProvingKey {
    /// Reads a pinned proving key and checks it against `vks` for its depth.
    pub fn read(zkey: &PinnedArtifact, vks: &VerifyingKeys) -> Result<ProvingKey, ZkeyError> {
        if zkey.kind() != ArtifactKind::Zkey {
            return Err(ZkeyError::WrongArtifact);
        }
        let bytes = zkey.bytes();
        let mut r = Rd { b: bytes, p: 0 };
        if r.take(4)? != b"zkey" || r.u32()? != 1 {
            return Err(ZkeyError::Malformed("not a version 1 zkey"));
        }
        let n_sections = r.u32()?;
        let mut sections: [Option<(usize, usize)>; 11] = [None; 11];
        for _ in 0..n_sections {
            let id = r.u32()? as usize;
            let len =
                usize::try_from(r.u64()?).map_err(|_| ZkeyError::Malformed("section length"))?;
            let start = r.p;
            r.take(len)?;
            if (1..=10).contains(&id) {
                if sections[id].is_some() {
                    return Err(ZkeyError::Malformed("duplicate section"));
                }
                sections[id] = Some((start, len));
            }
        }
        let sec = |id: usize| -> Result<Rd<'_>, ZkeyError> {
            let (s, l) = sections[id].ok_or(ZkeyError::Malformed("missing section"))?;
            Ok(Rd {
                b: &bytes[s..s + l],
                p: 0,
            })
        };
        let done = |rd: &Rd<'_>| -> Result<(), ZkeyError> {
            if rd.p == rd.b.len() {
                Ok(())
            } else {
                Err(ZkeyError::Malformed("trailing bytes in a section"))
            }
        };

        let mut s1 = sec(1)?;
        if s1.u32()? != 1 {
            return Err(ZkeyError::Malformed("not a groth16 key"));
        }
        done(&s1)?;

        let mut s2 = sec(2)?;
        if s2.u32()? != 32 || s2.limbs()? != Q_LIMBS || s2.u32()? != 32 || s2.limbs()? != R_LIMBS {
            return Err(ZkeyError::Malformed("not a BN254 key"));
        }
        let n_vars = s2.u32()? as usize;
        let n_public = s2.u32()? as usize;
        let domain_size = s2.u32()? as usize;
        if n_public != crate::vk::N_PUBLIC
            || !domain_size.is_power_of_two()
            || n_vars <= n_public + 1
        {
            return Err(ZkeyError::Malformed("header sizes"));
        }
        let alpha1 = s2.g1("alpha1")?;
        let beta1 = s2.g1("beta1")?;
        let beta2 = s2.g2("beta2")?;
        let _gamma2 = s2.g2("gamma2")?;
        let delta1 = s2.g1("delta1")?;
        let delta2 = s2.g2("delta2")?;
        done(&s2)?;

        let depth = zkey.depth();
        let i = (depth - 1) as usize;
        if alpha1 != vks.alpha {
            return Err(ZkeyError::KeyMismatch("alpha"));
        }
        if beta2 != vks.beta {
            return Err(ZkeyError::KeyMismatch("beta"));
        }
        if delta2 != vks.delta[i] {
            return Err(ZkeyError::KeyMismatch("delta"));
        }

        let mut s3 = sec(3)?;
        for (j, ic) in vks.ic[i].iter().enumerate() {
            let _ = j;
            if s3.g1("IC")? != *ic {
                return Err(ZkeyError::KeyMismatch("IC"));
            }
        }
        done(&s3)?;

        let mut s4 = sec(4)?;
        let n_coefs = s4.u32()? as usize;
        let mut coefs = Vec::with_capacity(n_coefs.min(1 << 24));
        for _ in 0..n_coefs {
            let matrix = s4.u32()?;
            let constraint = s4.u32()?;
            let signal = s4.u32()?;
            let l = s4.limbs()?;
            if matrix > 1 || constraint as usize >= domain_size || signal as usize >= n_vars {
                return Err(ZkeyError::Malformed("coefficient out of range"));
            }
            // x R^2: read as Montgomery once (gives x R), then once more (gives x).
            Fr::from_bigint(BigInt::new(l))
                .ok_or(ZkeyError::Malformed("coefficient not below r"))?;
            let once = Fr::new_unchecked(BigInt::new(l));
            let value = Fr::new_unchecked(once.into_bigint());
            coefs.push(Coef {
                matrix: matrix as u8,
                constraint,
                signal,
                value,
            });
        }
        done(&s4)?;

        let g1s = |id: usize, n: usize, what: &'static str| -> Result<Vec<G1Affine>, ZkeyError> {
            let mut rd = sec(id)?;
            let v = (0..n).map(|_| rd.g1(what)).collect::<Result<Vec<_>, _>>()?;
            done(&rd)?;
            Ok(v)
        };
        let a = g1s(5, n_vars, "A")?;
        let b1 = g1s(6, n_vars, "B1")?;
        let mut s7 = sec(7)?;
        let b2 = (0..n_vars)
            .map(|_| s7.g2("B2"))
            .collect::<Result<Vec<_>, _>>()?;
        done(&s7)?;
        let c = g1s(8, n_vars - n_public - 1, "C")?;
        let h = g1s(9, domain_size, "H")?;

        Ok(ProvingKey {
            depth,
            n_vars,
            n_public,
            domain_size,
            alpha1,
            beta1,
            beta2,
            delta1,
            delta2,
            coefs,
            a,
            b1,
            b2,
            c,
            h,
        })
    }

    pub fn depth(&self) -> u32 {
        self.depth
    }
}
