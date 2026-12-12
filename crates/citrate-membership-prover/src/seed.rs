//! The member seed: the 32 random bytes the whole membership identity derives from
//! (`citrate_stark::member::Secret::from_seed`). The app keeps it sealed at rest
//! (src-tauri `membership_stark`, PQ envelope) and opens it only for one prove call.
//!
//! The type wipes itself on drop, has no `Clone`, no `Serialize`/`Deserialize`, and prints only its
//! type name, so it cannot be logged, copied by accident, or encoded onto the IPC bridge.

use rand::RngCore;
use zeroize::{Zeroize, Zeroizing};

pub const SEED_LEN: usize = 32;

pub struct MemberSeed(Zeroizing<[u8; SEED_LEN]>);

impl MemberSeed {
    /// A fresh seed from the OS RNG.
    pub fn generate() -> MemberSeed {
        let mut s = Zeroizing::new([0u8; SEED_LEN]);
        rand::rngs::OsRng.fill_bytes(&mut s[..]);
        MemberSeed(s)
    }

    /// Takes the bytes (an opened sealed file) and wipes the caller's copy.
    pub fn from_bytes(bytes: &mut [u8; SEED_LEN]) -> MemberSeed {
        let s = MemberSeed(Zeroizing::new(*bytes));
        bytes.zeroize();
        s
    }

    /// The bytes, for sealing only (the caller seals and drops the borrow).
    pub fn expose_for_sealing(&self) -> &[u8; SEED_LEN] {
        &self.0
    }

    /// The membership secret this seed maps to. Both wipe on drop.
    pub fn secret(&self) -> citrate_stark::member::Secret {
        citrate_stark::member::Secret::from_seed(&self.0)
    }

    /// The identity commitment (public: the leaf the attestor registers).
    pub fn commitment(&self) -> citrate_stark::member::Limbs {
        self.secret().commitment()
    }
}

impl std::fmt::Debug for MemberSeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MemberSeed(redacted)")
    }
}
