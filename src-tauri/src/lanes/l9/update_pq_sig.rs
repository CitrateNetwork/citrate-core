//! L9-WP18 part 1 (E15.8): the post-quantum half of an update's signature.
//!
//! tauri-plugin-updater verifies minisign (Ed25519) only and cannot take a second algorithm without
//! a fork. So Core checks a dual signature itself before it hands the artifact to the plugin. The
//! signature is Ed25519 + ML-DSA-65 (FIPS 204), federation profile P-RELEASE, from
//! `citrate_pqc::sig`. It covers the artifact's SHA-512 and also the version and target the feed
//! names, so a valid signature cannot be replayed onto another version or platform:
//!
//! ```text
//! msg = "citrate-core/update-pq/v1" || 0x00 || lp(version) || lp(target) || SHA-512(artifact)
//! feed entry: "pq": { "alg": "ml-dsa-65", "ed25519": b64(64), "sig": b64(3309), "sha512": hex(64) }
//! ```
//!
//! Policy: until the release keys from the component key ceremony (E3.2, OWNER) are pinned in the
//! app, there is nothing to check against, so the minisign signature alone decides. That is how a
//! 0.5.x app installs the first 0.6.0 release. Once keys are pinned, every update needs both halves
//! (`DualPolicy::RequireBoth`). A missing, malformed or invalid PQ half, or a digest that is not
//! the artifact's, refuses the install. There is no "either one" path.
//!
//! Data source: the feed entry's `pq` object (latest.json) and the downloaded artifact bytes. No
//! network here. The updater flow (`update_commands`, WP18 part 2b) reaches [`check`] through
//! the gate once keys are pinned.

// Wired through `update_gate` (part 2b); some items are read only by tests.
#![cfg_attr(not(test), allow(dead_code))]

use citrate_pqc::sig::{verify_dual, DualPolicy, DualSignature, PqSigAlg};
use serde::Deserialize;
use sha2::{Digest, Sha512};

/// The domain of the signed message (frozen once a release carries it).
pub const DOMAIN: &[u8] = b"citrate-core/update-pq/v1";
/// The only `alg` value accepted for updates (P-RELEASE).
pub const ALG: &str = "ml-dsa-65";
/// Caps on the feed fields before decoding (an ML-DSA-65 signature is 3309 bytes).
const MAX_B64: usize = 8 * 1024;

/// The `pq` object of a feed platform entry.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedPq {
    pub alg: String,
    pub ed25519: String,
    pub sig: String,
    pub sha512: String,
}

/// The release keys pinned in the app after the ceremony: the Ed25519 half and the ML-DSA-65 key.
#[derive(Debug, Clone)]
pub struct ReleaseKeys {
    pub ed25519: [u8; 32],
    pub ml_dsa_65: Vec<u8>,
}

/// The release keys pinned in this build. `None` until the owner's key ceremony (E3.2) and a
/// both-halves feed entry that verifies live (SIGNING_AND_REROLL_RUNBOOK_0.6.0 section 7); then a
/// reviewed change returns the Ed25519 and ML-DSA-65 public keys here and every update needs both
/// halves.
pub fn pinned_release_keys() -> Option<ReleaseKeys> {
    None
}

/// What the check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PqCheck {
    /// No release keys are pinned yet: the minisign signature alone decides (the classical phase).
    NotPinned,
    /// Keys are pinned and both halves verify over this artifact, version and target.
    Verified,
}

/// SHA-512 of the downloaded artifact.
pub fn artifact_sha512(artifact: &[u8]) -> [u8; 64] {
    Sha512::digest(artifact).into()
}

/// The message both halves sign.
pub fn signed_message(version: &str, target: &str, sha512: &[u8; 64]) -> Vec<u8> {
    let mut m = Vec::with_capacity(DOMAIN.len() + 9 + version.len() + target.len() + 64);
    m.extend_from_slice(DOMAIN);
    m.push(0x00);
    for field in [version.as_bytes(), target.as_bytes()] {
        m.extend_from_slice(&u32::try_from(field.len()).unwrap_or(u32::MAX).to_be_bytes());
        m.extend_from_slice(field);
    }
    m.extend_from_slice(sha512);
    m
}

fn b64(s: &str, what: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    if s.len() > MAX_B64 {
        return Err(format!("the update's {what} is too long"));
    }
    base64::engine::general_purpose::STANDARD
        .decode(s.trim())
        .map_err(|_| format!("the update's {what} is not base64"))
}

/// Check the PQ half of an update. `artifact_sha512` is computed by the caller from the bytes it
/// downloaded (never taken from the feed). Errors are the reason shown and logged; they carry no
/// key or signature bytes.
pub fn check(
    pinned: Option<&ReleaseKeys>,
    version: &str,
    target: &str,
    entry: Option<&FeedPq>,
    artifact_sha512: &[u8; 64],
) -> Result<PqCheck, String> {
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
        .map_err(|_| "the update's sha512 is not hex".to_string())?;
    if claimed.as_slice() != artifact_sha512.as_slice() {
        return Err("the downloaded artifact does not match the signed digest".into());
    }
    let ed: [u8; 64] = b64(&entry.ed25519, "Ed25519 signature")?
        .try_into()
        .map_err(|_| "the update's Ed25519 signature is not 64 bytes".to_string())?;
    let sig = DualSignature {
        classical_ed25519: ed,
        pq_alg: PqSigAlg::MlDsa65,
        pq: b64(&entry.sig, "pq signature")?,
    };
    let msg = signed_message(version, target, artifact_sha512);
    verify_dual(
        DualPolicy::RequireBoth,
        &msg,
        &sig,
        &keys.ed25519,
        Some(&keys.ml_dsa_65),
    )
    .map(|()| PqCheck::Verified)
    .map_err(|_| "the update's post-quantum signature does not verify".to_string())
}
