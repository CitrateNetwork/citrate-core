//! L9-WP18 part 5 (E15.8): the post-quantum half of a signed catalog (the Component catalog and
//! the Store catalog). Each catalog keeps its detached minisign signature (`citrate_components`);
//! the PQ half is a dual signature, Ed25519 + ML-DSA-65 (P-RELEASE), in a second detached object
//! next to it, over the message citrate-pqc `release::catalog_message` defines:
//!
//! ```text
//! msg = "citrate-core/catalog-pq/v1" || 0x00 || lp(catalog name) || SHA-512(catalog bytes)
//! detached object: { "alg": "ml-dsa-65", "ed25519": b64(64), "sig": b64(3309), "sha512": hex(64) }
//! ```
//!
//! The catalog name ("components" or "store") is in the message, so a Store signature never
//! verifies as a Component catalog. The catalog keys come from the key ceremony and must differ
//! from the updater's release keys ([`keys_are_separate`]), as the minisign keys must today.
//!
//! Policy is the updater's: no catalog keys pinned yet, so the minisign signature alone decides
//! (`NotPinned`); once pinned, both halves are required. The Store catalog checks it on every
//! fetch and cached read (`store_catalog.rs`); the Component catalog is a later WP18 part.

// Not wired yet (a later WP18 part calls `check` from the catalog verifiers); tests use every item.
#![cfg_attr(not(test), allow(dead_code))]

use citrate_pqc::sig::{verify_dual, DualPolicy, DualSignature, PqSigAlg};
use sha2::{Digest, Sha512};

use super::update_pq_sig::{FeedPq, PqCheck, ReleaseKeys, ALG};

/// The domain of the catalog message (frozen; citrate-pqc `release::CATALOG_DOMAIN`).
pub const CATALOG_DOMAIN: &[u8] = b"citrate-core/catalog-pq/v1";
/// The catalogs that carry a PQ half.
pub const CATALOGS: [&str; 2] = ["components", "store"];
const MAX_B64: usize = 8 * 1024;

/// SHA-512 of the catalog bytes as fetched.
pub fn catalog_sha512(bytes: &[u8]) -> [u8; 64] {
    Sha512::digest(bytes).into()
}

/// The message both halves sign.
pub fn signed_message(catalog: &str, sha512: &[u8; 64]) -> Vec<u8> {
    let mut m = Vec::with_capacity(CATALOG_DOMAIN.len() + 5 + catalog.len() + 64);
    m.extend_from_slice(CATALOG_DOMAIN);
    m.push(0x00);
    m.extend_from_slice(
        &u32::try_from(catalog.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    m.extend_from_slice(catalog.as_bytes());
    m.extend_from_slice(sha512);
    m
}

/// The catalog keys pinned in this build (`pq_release_keys.json`, role `"catalog"`), or `None`
/// before the ceremony.
pub fn pinned_catalog_keys() -> Option<ReleaseKeys> {
    super::update_pq_sig::keys_from_json(include_str!("pq_release_keys.json"), "catalog")
        .ok()
        .flatten()
}

/// Check a fetched catalog against its detached PQ object (`<catalog>.pq.json`, the JSON
/// `release-sign catalog` prints). Before catalog keys are pinned nothing is read; once pinned a
/// missing or unparseable object is refused (no minisign-only path).
pub fn check_detached(
    pinned: Option<&ReleaseKeys>,
    catalog: &str,
    catalog_bytes: &[u8],
    pq_json: Option<&[u8]>,
) -> Result<PqCheck, String> {
    if pinned.is_none() {
        return Ok(PqCheck::NotPinned);
    }
    let entry = match pq_json {
        None => None,
        Some(b) => Some(
            serde_json::from_slice::<FeedPq>(b)
                .map_err(|_| "the catalog's pq object is malformed".to_string())?,
        ),
    };
    check(
        pinned,
        catalog,
        entry.as_ref(),
        &catalog_sha512(catalog_bytes),
    )
}

/// Catalog keys must not be the updater's: a signature that installs the app must never pass
/// as a catalog, and the reverse (key separation, as `components/src/key.rs` does for minisign).
pub fn keys_are_separate(update: &ReleaseKeys, catalog: &ReleaseKeys) -> bool {
    update.ed25519 != catalog.ed25519 && update.ml_dsa_65 != catalog.ml_dsa_65
}

fn b64(s: &str, what: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    if s.len() > MAX_B64 {
        return Err(format!("the catalog's {what} is too long"));
    }
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .map_err(|_| format!("the catalog's {what} is not base64"))
}

/// Check the PQ half of `catalog`. `sha512` is computed by the caller from the bytes it fetched
/// (never taken from the detached object). Errors carry no key or signature bytes.
pub fn check(
    pinned: Option<&ReleaseKeys>,
    catalog: &str,
    entry: Option<&FeedPq>,
    sha512: &[u8; 64],
) -> Result<PqCheck, String> {
    if !CATALOGS.contains(&catalog) {
        return Err(format!("unknown catalog {catalog:?}"));
    }
    let Some(keys) = pinned else {
        return Ok(PqCheck::NotPinned);
    };
    let entry = entry.ok_or_else(|| "pq signature missing".to_string())?;
    if entry.alg != ALG {
        return Err(format!(
            "pq signature algorithm {:?} is not {ALG}",
            entry.alg
        ));
    }
    let claimed = hex::decode(entry.sha512.trim())
        .map_err(|_| "the catalog's sha512 is not hex".to_string())?;
    if claimed.as_slice() != sha512.as_slice() {
        return Err("the fetched catalog does not match the signed digest".into());
    }
    let ed: [u8; 64] = b64(&entry.ed25519, "Ed25519 signature")?
        .try_into()
        .map_err(|_| "the catalog's Ed25519 signature is not 64 bytes".to_string())?;
    let sig = DualSignature {
        classical_ed25519: ed,
        pq_alg: PqSigAlg::MlDsa65,
        pq: b64(&entry.sig, "pq signature")?,
    };
    verify_dual(
        DualPolicy::RequireBoth,
        &signed_message(catalog, sha512),
        &sig,
        &keys.ed25519,
        Some(&keys.ml_dsa_65),
    )
    .map(|()| PqCheck::Verified)
    .map_err(|_| "the catalog's post-quantum signature does not verify".to_string())
}
