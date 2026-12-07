//! Secret-bearing types. Every one of them wipes itself on drop, has no `Clone`, and prints
//! nothing but its type name through `Debug`, so a log line or a panic message cannot carry the
//! member's identity secret or any witness value derived from it.

use ark_bn254::Fr;
use zeroize::{Zeroize, Zeroizing};

use crate::field::U256;

/// Order of the Baby Jubjub prime-order subgroup. Semaphore v4 requires the secret scalar to be
/// below it (the circuit asserts `secret < l`).
pub const BABYJUB_SUBGROUP_ORDER: &str =
    "2736030358979909402780800718157159386076813972158567259200215660948447373041";

/// The Semaphore identity secret scalar (32 bytes, big-endian). Built from bytes the key module
/// (kit custody) hands over for one prove call; wiped when dropped.
pub struct SecretScalar(Zeroizing<[u8; 32]>);

impl SecretScalar {
    /// Takes the bytes and wipes the caller's copy.
    pub fn from_be_bytes(bytes: &mut [u8; 32]) -> SecretScalar {
        let s = SecretScalar(Zeroizing::new(*bytes));
        bytes.zeroize();
        s
    }

    /// Test and tooling helper: a decimal scalar. Never used with a real member secret (real
    /// secrets arrive as bytes from the key module).
    pub fn from_dec(s: &str) -> Option<SecretScalar> {
        let mut v = U256::from_dec(s).ok()?;
        let out = SecretScalar::from_be_bytes(&mut v.0);
        Some(out)
    }

    /// Little-endian u32 limbs, for the witness calculator's input channel.
    pub(crate) fn limbs32_le(&self) -> Zeroizing<[u32; 8]> {
        let mut out = Zeroizing::new([0u32; 8]);
        for (i, w) in out.iter_mut().enumerate() {
            let start = 32 - 4 * (i + 1);
            let mut b = [0u8; 4];
            b.copy_from_slice(&self.0[start..start + 4]);
            *w = u32::from_be_bytes(b);
            b.zeroize();
        }
        out
    }
}

impl std::fmt::Debug for SecretScalar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretScalar(redacted)")
    }
}

/// A full circuit witness. It holds the secret (and values derived from it) in clear, so it is
/// wiped on drop and never printed.
pub struct Witness(pub(crate) Vec<Fr>);

impl Witness {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// sha256 over every value as a 32-byte big-endian word (a test fingerprint: it equals the
    /// snarkjs witness of the same inputs). TEST SUPPORT ONLY: compiled only with the
    /// `test-support` feature, which only this crate's own dev-dependency enables, so no
    /// application build can publish a digest over a real (private) witness.
    #[cfg(feature = "test-support")]
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for v in &self.0 {
            let mut w = crate::vk::fr_to_u256(v);
            h.update(w.0);
            w.0.zeroize();
        }
        hex::encode(h.finalize())
    }
}

impl Drop for Witness {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for Witness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Witness(redacted, {} values)", self.0.len())
    }
}
