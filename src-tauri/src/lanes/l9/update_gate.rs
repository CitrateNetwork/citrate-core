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
//! `updater.ts` change come through L0's seam (WP18 part 2b). Not wired yet.

// Not wired yet (part 2b calls it from the update commands); tests use every item.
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

/// The feed keys whose entry names `download_url` (the artifact the plugin is downloading), in
/// key order. tauri-plugin-updater's `Update::target` is the OS name, not the key it chose, and a
/// feed may list one artifact under two keys (`<os>-<arch>-<installer>` and `<os>-<arch>`), so the
/// gate checks every key that names this artifact. None is an error.
pub fn platform_keys_for_url(raw: &Value, download_url: &str) -> Result<Vec<String>, String> {
    let keys: Vec<String> = raw
        .get("platforms")
        .and_then(Value::as_object)
        .map(|p| {
            p.iter()
                .filter(|(_, e)| e.get("url").and_then(Value::as_str) == Some(download_url))
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default();
    if keys.is_empty() {
        return Err("the update feed has no entry for the artifact being downloaded".into());
    }
    Ok(keys)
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

    /// Gate `bytes` downloaded from `download_url` (the plugin's `Update::download_url`). Before
    /// keys are pinned nothing about the feed is read. Once pinned, every feed key that names this
    /// artifact must carry a PQ half that verifies for that key; the first key is recorded.
    pub fn verify_for_url(
        pinned: Option<&ReleaseKeys>,
        raw: &Value,
        version: &str,
        download_url: &str,
        bytes: Vec<u8>,
    ) -> Result<Self, String> {
        let Some(keys) = pinned else {
            return Self::verify(None, raw, version, download_url, bytes);
        };
        let targets = platform_keys_for_url(raw, download_url)?;
        let (first, rest) = targets.split_first().ok_or("no feed entry")?;
        for t in rest {
            let pq = feed_pq(raw, t)?;
            check(
                Some(keys),
                version,
                t,
                pq.as_ref(),
                &artifact_sha512(&bytes),
            )?;
        }
        Self::verify(Some(keys), raw, version, first, bytes)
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
