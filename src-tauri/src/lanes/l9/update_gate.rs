//! L9-WP18 part 2a: the pure core of the update gate (the plan on core#1445: Rust owns the bytes).
//!
//! tauri-plugin-updater's Rust API downloads an update into memory (`Update::download`) and
//! installs given bytes (`Update::install`). The gate checks the PQ half over exactly those bytes,
//! and [`StagedUpdate`] is the only thing the install step takes, so there is no second download
//! and no time-of-check/time-of-use gap: the bytes that were verified are the bytes installed.
//!
//! - `raw` is the feed response the plugin parsed (`Update::raw_json`); `target` is the platform
//!   key the plugin chose (for example `darwin-aarch64-app`), the same string the signature binds.
//! - Before release keys are pinned (the E3.2 ceremony), the gate returns `NotPinned` without
//!   reading the feed's `pq` object, so behaviour is exactly today's (minisign alone decides).
//! - Once pinned: the feed must name the same version the plugin is installing, the target's entry
//!   must carry a well-formed `pq` object, and `update_pq_sig::check` must verify it over the
//!   SHA-512 of the staged bytes.
//!
//! The Tauri commands that call this (`update_download_verified`, `update_install_staged`) and the
//! `updater.ts` change are WP18 part 2b (`update_commands`, through L0's seam).

// Wired by `update_commands` (part 2b); a few accessors are read only by tests.
#![cfg_attr(not(test), allow(dead_code))]

use serde_json::Value;

use super::update_pq_sig::{artifact_sha512, check, FeedPq, PqCheck, ReleaseKeys};

/// The `pq` object of `platforms[target]` in the feed response, or `None` when the entry has
/// none. A missing target entry, or a `pq` value that is not a well-formed object, is an error.
pub fn feed_pq(raw: &Value, target: &str) -> Result<Option<FeedPq>, String> {
    let entry = raw
        .get("platforms")
        .and_then(|p| p.get(target))
        .ok_or_else(|| format!("the update feed has no {target:?} entry"))?;
    match entry.get("pq") {
        None => Ok(None),
        Some(v) => serde_json::from_value::<FeedPq>(v.clone())
            .map(Some)
            .map_err(|_| "the update's pq object is malformed".to_string()),
    }
}

/// Update bytes that passed the gate. The install step takes only these.
#[derive(Debug)]
pub struct StagedUpdate {
    version: String,
    target: String,
    bytes: Vec<u8>,
    outcome: PqCheck,
}

impl StagedUpdate {
    /// Gate `bytes` (the plugin's download, in memory) for `version` on `target`.
    pub fn verify(
        pinned: Option<&ReleaseKeys>,
        raw: &Value,
        version: &str,
        target: &str,
        bytes: Vec<u8>,
    ) -> Result<Self, String> {
        let outcome = match pinned {
            None => PqCheck::NotPinned,
            Some(keys) => {
                let feed_version = raw.get("version").and_then(Value::as_str);
                if feed_version != Some(version) {
                    return Err(
                        "the update feed names another version than the one being installed".into(),
                    );
                }
                let pq = feed_pq(raw, target)?;
                check(
                    Some(keys),
                    version,
                    target,
                    pq.as_ref(),
                    &artifact_sha512(&bytes),
                )?
            }
        };
        Ok(Self {
            version: version.to_string(),
            target: target.to_string(),
            bytes,
            outcome,
        })
    }

    /// The verified bytes, exactly as downloaded.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// `Verified` once keys are pinned, `NotPinned` before.
    pub fn outcome(&self) -> PqCheck {
        self.outcome
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn target(&self) -> &str {
        &self.target
    }
}
