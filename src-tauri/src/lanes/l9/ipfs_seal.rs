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
//! else (that is the point). `storage_add` seals BY DEFAULT (owner round 8, 2026-12-09: on in
//! the soak release, tested during the soak). The choice is per call ([`seal_for_add`]): the Files
//! tab (no argument, or `private = true`) is sealed unless [`SEAL_PRIVATE_ENV`] is exactly `0`; a
//! group share passes `private = false`, because a CID sealed to this device's key is unreadable
//! to the other members (sealing shares to the members' ML-KEM keys is a follow-up).
//!
//! Rule 7: the data source is the member's file (sealing) or the kubo object (opening), and the
//! key in the OS keyring (legacy `ai.citrate.core` service, [`KEY_ACCOUNT`]). No network here.

use zeroize::Zeroizing;

use super::pqc_seal::{file_gen_in, open_in, seal_in, KeyGen, KeySet, SealDomain};
use crate::custody::Keyring;

/// The keyring account holding the private-files key.
pub const KEY_ACCOUNT: &str = "ipfs-private-key-v1";
/// `storage_add` seals every file it adds unless this is exactly `0` (owner round 8: sealed by
/// default).
pub const SEAL_PRIVATE_ENV: &str = "CITRATE_IPFS_SEAL_PRIVATE";
/// The AAD stem of every sealed object (the CID is not known before sealing).
const STEM: &str = "ipfs-object";

/// Private IPFS objects. Its own magic and label (no other store shares either).
pub(crate) const IPFS_PRIVATE: SealDomain = SealDomain {
    magic: b"CITRIPF\0",
    hkdf_info: b"citrate.core.ipfs-private.kek.v1",
};

/// Whether `storage_add` seals one add: `private = Some(false)` (a group share) never seals;
/// `None` (the caller did not say) and `Some(true)` seal unless `env` (the [`SEAL_PRIVATE_ENV`]
/// value) is exactly `0`.
pub fn seal_for_add(private: Option<bool>, env: Option<&str>) -> bool {
    match private {
        Some(false) => false,
        Some(true) | None => seal_private_from(env),
    }
}

/// Whether a private add seals, from the [`SEAL_PRIVATE_ENV`] value: yes unless it is exactly
/// `0` (unset, empty or any other value keeps the sealed default; fail closed). Turning it off
/// says so on stderr.
pub fn seal_private_from(value: Option<&str>) -> bool {
    let off = value.map(str::trim) == Some("0");
    if off {
        eprintln!(
            "[ipfs] {SEAL_PRIVATE_ENV}=0: files added to IPFS are NOT sealed in this process \
             (unset it to restore the sealed default)"
        );
    }
    !off
}

fn unreachable() -> String {
    "the keychain is not reachable, so private files stay closed".into()
}

/// Serializes the first-use mint (review follow-up): without it, two private adds on a fresh
/// install (storage_add runs on the blocking pool) could each see no key, each mint one, and the
/// second write would orphan every object sealed under the first. One process holds the keyring
/// (the app is single-instance), so a process-wide lock makes check-then-create atomic.
static MINT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn decode(raw: &[u8]) -> Result<KeySet, String> {
    KeySet::decode(raw).map_err(|_| "the private-files key in the keychain is malformed".into())
}

fn keys(keyring: &dyn Keyring, mint: bool) -> Result<Option<KeySet>, String> {
    let read = |kr: &dyn Keyring| -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        Ok(kr
            .get(KEY_ACCOUNT)
            .map_err(|_| unreachable())?
            .map(Zeroizing::new))
    };
    if let Some(raw) = read(keyring)? {
        return decode(&raw).map(Some);
    }
    if !mint {
        return Ok(None);
    }
    let _one_minter = MINT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    // Re-check under the lock: another add may have minted while this one waited.
    if let Some(raw) = read(keyring)? {
        return decode(&raw).map(Some);
    }
    let fresh = KeySet {
        cur: KeyGen::mint(1),
        prev: None,
    };
    keyring
        .set(KEY_ACCOUNT, &fresh.encode())
        .map_err(|_| unreachable())?;
    // Re-read: seal only under the key the keychain actually holds.
    let stored = read(keyring)?.ok_or_else(unreachable)?;
    decode(&stored).map(Some)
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
