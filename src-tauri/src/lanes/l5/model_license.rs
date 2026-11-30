//! L5-WP04 (planset v060, AR-E7.2, F-16): the licence gate and the download preflight.
//!
//! Data sources (Rule 7): the licence is WP02's derivation (`model_caps::derive`) over the Hugging
//! Face card facts `cardData.license`, `license_name`, `license_link` and `gated`, read at the
//! download's commit; the member's acceptances are `<app data>/models/licenses.json`; free space
//! is `model::disk_free`.
//!
//! A licence outside the open SPDX set (and any gated repo) needs the member's acceptance before
//! a byte is requested. The acceptance is bound to the repo, the commit and the licence: a new
//! commit or another licence asks again. It is recorded only through [`accept`], which needs the
//! single-use sheet id [`offer`] minted for the sheet the member saw (the Store install pattern,
//! `store_catalog.rs`); it is reachable from the webview only, and no agent or MCP tool maps to it.

use super::model_caps::{self, Acceptance, CapInputs, HfModelInfo, ModelLicense, ModelOrigin};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;

/// The acceptance record in the models dir.
pub const LICENSES_FILE: &str = "licenses.json";
/// How long a sheet id stays usable.
pub const ACCEPT_TTL_MS: u64 = 15 * 60 * 1000;
/// Free space a download needs beyond its own bytes.
pub const DISK_MARGIN_BYTES: u64 = 256 * 1024 * 1024;
/// The record is read only up to this size; a larger file accepts nothing (fail closed).
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// At most this many acceptances are kept (the oldest go first).
const MAX_ROWS: usize = 1024;
/// At most this many sheets are open at once (the oldest id goes first).
const MAX_PENDING: usize = 64;

/// One recorded acceptance: this licence, for this repo, at this commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseAcceptance {
    pub repo: String,
    pub commit: String,
    pub license_key: String,
    pub accepted_at_ms: u64,
}

/// The licence of a catalog model from its Hugging Face card facts (`None`: no card, as for a
/// GitHub release), as WP02 derives it, before any acceptance.
pub fn license_of(hf: Option<&HfModelInfo>) -> ModelLicense {
    model_caps::derive(&CapInputs {
        id: String::new(),
        origin: ModelOrigin::Catalog,
        hf: hf.cloned(),
        ..CapInputs::default()
    })
    .license
}

/// The key an acceptance is bound to: the SPDX id, else the licence name, else `unknown`.
pub fn license_key(l: &ModelLicense) -> String {
    l.spdx
        .clone()
        .or_else(|| l.name.clone())
        .unwrap_or_else(|| "unknown".to_string())
}

/// Every recorded acceptance. A missing, unreadable, oversized or malformed file is none.
pub fn read_acceptances(dir: &Path) -> Vec<LicenseAcceptance> {
    let path = dir.join(LICENSES_FILE);
    let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_FILE_BYTES);
    if !small {
        return Vec::new();
    }
    std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<LicenseAcceptance>>(&b).ok())
        .unwrap_or_default()
}

/// Whether the member accepted `license_key` for `repo` at `commit`.
pub fn is_accepted(dir: &Path, repo: &str, commit: &str, license_key: &str) -> bool {
    read_acceptances(dir)
        .iter()
        .any(|a| a.repo == repo && a.commit == commit && a.license_key == license_key)
}

/// The gate: `Ok` when the licence needs no acceptance or the member accepted it for this repo
/// and commit; otherwise a `LicenseNotAccepted:` refusal naming the licence and the commit.
pub fn require_accepted(
    dir: &Path,
    repo: &str,
    commit: &str,
    l: &ModelLicense,
) -> Result<(), String> {
    let key = license_key(l);
    if l.acceptance == Acceptance::NotNeeded || is_accepted(dir, repo, commit, &key) {
        return Ok(());
    }
    let short = commit.get(..7).unwrap_or(commit);
    Err(format!(
        "LicenseNotAccepted: {repo} at {short} is under the licence \"{key}\", which needs your acceptance before it downloads. Open it from the Models screen to read and accept it."
    ))
}

/// The gated-repo note for the sheet: where the Hugging Face token comes from.
pub fn gated_note(l: &ModelLicense, hf_connected: bool) -> Option<String> {
    (l.gated == Some(true)).then(|| {
        if hf_connected {
            "This repo is gated: the download uses your connected Hugging Face token. Accept the model's terms on its Hugging Face page first.".to_string()
        } else {
            crate::hf_auth::FetchError::Gated { token_sent: false }.to_string()
        }
    })
}

/// The disk preflight: `remaining` bytes still to download need that much free space plus
/// [`DISK_MARGIN_BYTES`]. An unknown free space is not a refusal.
pub fn disk_preflight(free: Option<u64>, remaining: u64) -> Result<(), String> {
    let need = remaining.saturating_add(DISK_MARGIN_BYTES);
    match free {
        Some(f) if f < need => Err(format!(
            "DiskFull: this download needs {} free ({} for the file and 256 MB to spare); the disk has {} free.",
            gb(need),
            gb(remaining),
            gb(f)
        )),
        _ => Ok(()),
    }
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

struct Pending {
    sheet_id: String,
    repo: String,
    commit: String,
    license_key: String,
    offered_at_ms: u64,
}

static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());

/// Mint the single-use sheet id (a random nonce, not a credential) for the licence sheet of `repo` at `commit` under `license_key`.
pub fn offer(repo: &str, commit: &str, license_key: &str, now_ms: u64) -> String {
    let sheet_id = hex::encode(rand::random::<[u8; 16]>());
    let mut p = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    p.retain(|x| now_ms < x.offered_at_ms.saturating_add(ACCEPT_TTL_MS));
    if p.len() >= MAX_PENDING {
        p.remove(0);
    }
    p.push(Pending {
        sheet_id: sheet_id.clone(),
        repo: repo.to_string(),
        commit: commit.to_string(),
        license_key: license_key.to_string(),
        offered_at_ms: now_ms,
    });
    sheet_id
}

/// The member pressed Accept on the sheet `sheet_id`: record the acceptance. The id is spent
/// whatever happens next; it must be unexpired and minted for exactly this repo, commit and
/// licence.
pub fn accept(
    dir: &Path,
    sheet_id: &str,
    repo: &str,
    commit: &str,
    license_key: &str,
    now_ms: u64,
) -> Result<LicenseAcceptance, String> {
    let taken = {
        let mut p = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        let i = p
            .iter()
            .position(|x| !sheet_id.is_empty() && x.sheet_id == sheet_id);
        i.map(|i| p.remove(i))
    };
    let ok = taken.is_some_and(|x| {
        now_ms < x.offered_at_ms.saturating_add(ACCEPT_TTL_MS)
            && x.repo == repo
            && x.commit == commit
            && x.license_key == license_key
    });
    if !ok {
        return Err(
            "This licence sheet is no longer valid. Open the download again to see the licence."
                .to_string(),
        );
    }
    let acc = LicenseAcceptance {
        repo: repo.to_string(),
        commit: commit.to_string(),
        license_key: license_key.to_string(),
        accepted_at_ms: now_ms,
    };
    let mut rows = read_acceptances(dir);
    rows.retain(|a| !(a.repo == repo && a.commit == commit && a.license_key == license_key));
    rows.push(acc.clone());
    if rows.len() > MAX_ROWS {
        rows.drain(..rows.len() - MAX_ROWS);
    }
    let blob = serde_json::to_vec(&rows).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| format!("record the licence acceptance: {e}"))?;
    crate::atomic_file::replace(&dir.join(LICENSES_FILE), &blob)
        .map_err(|e| format!("record the licence acceptance: {e}"))?;
    Ok(acc)
}

/// **Command, model_license_accept.** The member accepted the licence sheet `sheet_id`. Webview
/// only (the id comes from `model_catalog_preflight`); no agent or MCP tool maps here.
/// Data source: the pending sheet ids in memory and `models/licenses.json`.
#[tauri::command]
pub async fn model_license_accept(
    app: tauri::AppHandle,
    repo: String,
    commit: String,
    license_key: String,
    sheet_id: String,
) -> Result<LicenseAcceptance, String> {
    crate::blocking::off_main(move || {
        use tauri::Manager;
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("models");
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        accept(&dir, &sheet_id, &repo, &commit, &license_key, now_ms)
    })
    .await
}
