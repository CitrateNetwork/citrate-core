//! L9-WP15 part 2 (AR-E15.7): private files sealed before they reach the IPFS (kubo) store.
//!
//! The member's Files are added to the local kubo repo, which keeps every object in plain bytes.
//! A file added as private is first sealed through [`crate::lanes::l9::pqc_seal`] (CPE-1: X-Wing =
//! ML-KEM-768 + X25519, HKDF-SHA-256, AES-256-GCM) under its own domain and keyring account, so
//! the kubo datastore and the CID's content hold ciphertext only:
//!
//! ```text
//! object = pqc_seal file (domain CITRIPF\0, version 2, key generation) ; AAD stem "ipfs-object"
//! ```
//!
//! Retrieval opens an object that carries this domain's header with the key in the OS keyring and
//! returns everything else unchanged (public artifacts, older plain adds). An object with this
//! header that does not open (another device's key, a changed byte) is an error, never shown.
//!
//! Limits (stated, not hidden): the key lives in this device's keyring, so a sealed object opens on
//! this device only until linked-device key sharing exists; a sealed CID is not useful to anyone
//! else (that is the point). Whether `storage_add` seals by default is the flag
//! [`SEAL_PRIVATE_ENV`] (owner decision; off by default until the Files UI offers the choice).
//!
//! Rule 7: the data source is the member's file (sealing) or the kubo object (opening), and the
//! key in the OS keyring (legacy `ai.citrate.core` service, [`KEY_ACCOUNT`]). No network here.

use zeroize::Zeroizing;

use super::pqc_seal::{file_gen_in, open_in, seal_in, KeyGen, KeySet, SealDomain};
use crate::custody::Keyring;

/// The keyring account holding the private-files key.
pub const KEY_ACCOUNT: &str = "ipfs-private-key-v1";
/// `1` makes `storage_add` seal every file it adds (owner decision on the default).
pub const SEAL_PRIVATE_ENV: &str = "CITRATE_IPFS_SEAL_PRIVATE";
/// The AAD stem of every sealed object (the CID is not known before sealing).
const STEM: &str = "ipfs-object";

/// Private IPFS objects. Its own magic and label (no other store shares either).
pub(crate) const IPFS_PRIVATE: SealDomain = SealDomain {
    magic: b"CITRIPF\0",
    hkdf_info: b"citrate.core.ipfs-private.kek.v1",
};

/// Whether `value` (the [`SEAL_PRIVATE_ENV`] value) turns sealing on: `1` only.
pub fn seal_private_from(value: Option<&str>) -> bool {
    value.map(str::trim) == Some("1")
}

fn unreachable() -> String {
    "the keychain is not reachable, so private files stay closed".into()
}

fn keys(keyring: &dyn Keyring, mint: bool) -> Result<Option<KeySet>, String> {
    let Some(raw) = keyring
        .get(KEY_ACCOUNT)
        .map_err(|_| unreachable())?
        .map(Zeroizing::new)
    else {
        if !mint {
            return Ok(None);
        }
        let keys = KeySet {
            cur: KeyGen::mint(1),
            prev: None,
        };
        keyring
            .set(KEY_ACCOUNT, &keys.encode())
            .map_err(|_| unreachable())?;
        return Ok(Some(keys));
    };
    KeySet::decode(&raw)
        .map(Some)
        .map_err(|_| "the private-files key in the keychain is malformed".into())
}

/// Seal `plain` for the kubo store. The key is minted on first use.
pub fn seal_object(keyring: &dyn Keyring, plain: &[u8]) -> Result<Vec<u8>, String> {
    let keys = keys(keyring, true)?.ok_or_else(unreachable)?;
    seal_in(&IPFS_PRIVATE, &keys.cur, STEM, plain)
}

/// Whether `bytes` is a sealed private object (its header names this domain).
pub fn is_sealed(bytes: &[u8]) -> bool {
    file_gen_in(&IPFS_PRIVATE, bytes).is_some()
}

/// Open an object from the kubo store: `None` for a plain object (returned as it is by the
/// caller), the plaintext for a sealed one, and an error for a sealed one that does not open here.
pub fn open_object(
    keyring: &dyn Keyring,
    bytes: &[u8],
) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    if !is_sealed(bytes) {
        return Ok(None);
    }
    let keys = keys(keyring, false)?
        .ok_or("this private file was sealed on another device or its key is gone")?;
    open_in(&IPFS_PRIVATE, &keys, STEM, bytes)
        .map(Some)
        .ok_or_else(|| "this private file does not open with this device's key".into())
}
