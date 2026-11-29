//! CX-S1 (lane s1) — model catalog resolver & switcher host commands (C-16).
//!
//! S1.4 wires the **resolver**: search Hugging Face Hub / GitHub Releases and turn the results
//! into verifiable [`ModelDescriptor`]s (pinned `size_bytes` + `sha256`) the download path can
//! trust. The resolver functions are PURE over an injected [`HttpClient`] so fixture tests drive
//! the parsers offline; the `#[tauri::command]` surface builds the production `ureq` client.
//!
//! Verifiability (Rule 1): a descriptor is only emitted when the source yields a real sha256 —
//! HF via the LFS `oid`, GitHub via a `<asset>.sha256` sidecar in the same release. Files without
//! one are SKIPPED, never surfaced as an unverifiable "download". `download`/`select`/`local`
//! stay honest `not wired` stubs until S1.5/S1.6 (download+runtime `-m` switch, local registry).
//!
//! Command NAMES are frozen in `lib.rs`; bodies + signatures are filled in HERE (never `lib.rs`).

use crate::model::{ModelDescriptor, ModelKind, ModelSource};
use crate::oidc::HttpClient;
use serde::Deserialize;

/// Hugging Face Hub API root.
const HF_API: &str = "https://huggingface.co/api";
/// GitHub REST API root.
const GH_API: &str = "https://api.github.com";
/// How many search hits (repos / releases) to resolve. Bounds the fan-out per query.
const SEARCH_LIMIT: usize = 15;

// ---------------------------------------------------------------------------
// Resolver — pure over an injected HttpClient (fixture-tested; no network in tests).
// ---------------------------------------------------------------------------

/// Search a connected source for downloadable GGUF models matching `query`. `token` is an
/// optional read token (HF read scope / GitHub token) for gated/private repos; public repos
/// resolve without one. `Bundled` is not a searchable source (the app's built-in default).
pub fn search(
    http: &dyn HttpClient,
    source: ModelSource,
    query: &str,
    token: Option<&str>,
) -> Result<Vec<ModelDescriptor>, String> {
    match source {
        ModelSource::Hf => hf_search(http, query, token),
        // A GitHub query is a `owner/name` repo slug (its releases carry the GGUF assets).
        ModelSource::Github => github_releases(http, query.trim(), token),
        ModelSource::Bundled => Ok(Vec::new()),
    }
}

// ---- Hugging Face Hub ----

#[derive(Deserialize)]
struct HfModel {
    /// The repo slug, e.g. "ggml-org/gemma-4-E4B-it-GGUF".
    id: String,
}

#[derive(Deserialize)]
struct HfTreeEntry {
    path: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    lfs: Option<HfLfs>,
}

#[derive(Deserialize)]
struct HfLfs {
    /// The git-lfs object id — the file's sha256 (sometimes "sha256:"-prefixed).
    oid: String,
    /// The real (large) file size; the entry's top-level `size` is only the pointer size.
    size: u64,
}

/// Search HF Hub for GGUF repos matching `query`, then resolve each repo's GGUF files into
/// verifiable descriptors. A repo whose file tree fails to resolve is skipped (best-effort),
/// not fatal — one bad repo never sinks the whole search.
pub fn hf_search(
    http: &dyn HttpClient,
    query: &str,
    token: Option<&str>,
) -> Result<Vec<ModelDescriptor>, String> {
    let url = format!(
        "{HF_API}/models?search={}&filter=gguf&limit={SEARCH_LIMIT}",
        pct(query)
    );
    let body = http.get(&url, token).map_err(|e| e.to_string())?;
    let repos: Vec<HfModel> =
        serde_json::from_str(&body).map_err(|e| format!("HF search parse error: {e}"))?;
    let mut out = Vec::new();
    for r in repos {
        if let Ok(mut files) = hf_files(http, &r.id, "main", token) {
            out.append(&mut files);
        }
    }
    Ok(out)
}

/// Resolve a single HF repo's GGUF files at `revision` into descriptors. A `.gguf` entry with no
/// LFS oid carries no sha256 and is SKIPPED (unverifiable — Rule 1).
pub fn hf_files(
    http: &dyn HttpClient,
    repo: &str,
    revision: &str,
    token: Option<&str>,
) -> Result<Vec<ModelDescriptor>, String> {
    let url = format!("{HF_API}/models/{repo}/tree/{revision}");
    let body = http.get(&url, token).map_err(|e| e.to_string())?;
    let entries: Vec<HfTreeEntry> =
        serde_json::from_str(&body).map_err(|e| format!("HF tree parse error: {e}"))?;
    Ok(entries
        .into_iter()
        .filter_map(|e| {
            if !e.path.ends_with(".gguf") {
                return None;
            }
            let lfs = e.lfs?; // no LFS oid → no verifiable sha256 → skip.
            let sha = normalize_sha256(&lfs.oid)?;
            // Prefer the LFS size (the real bytes); fall back to the entry size if 0.
            let size = if lfs.size > 0 { lfs.size } else { e.size };
            Some(ModelDescriptor {
                id: format!("hf:{repo}/{}", e.path),
                source: ModelSource::Hf,
                repo: repo.to_string(),
                file: e.path,
                revision: Some(revision.to_string()),
                size_bytes: size,
                sha256: sha,
                kind: ModelKind::Gguf,
            })
        })
        .collect())
}

// ---- GitHub Releases ----

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    #[serde(default)]
    size: u64,
}

/// Resolve GGUF assets from a GitHub repo's releases into descriptors. GitHub publishes no
/// per-asset sha256, so an asset is catalog-addable ONLY when the same release ships a
/// `<asset>.sha256` sidecar (whose text is the hex digest). Assets without one are SKIPPED —
/// no unverifiable download (Rule 1). `repo` is `owner/name`.
pub fn github_releases(
    http: &dyn HttpClient,
    repo: &str,
    token: Option<&str>,
) -> Result<Vec<ModelDescriptor>, String> {
    if repo.is_empty() || !repo.contains('/') {
        return Err("GitHub source expects an `owner/name` repo".to_string());
    }
    let url = format!("{GH_API}/repos/{repo}/releases?per_page={SEARCH_LIMIT}");
    let body = http.get(&url, token).map_err(|e| e.to_string())?;
    let releases: Vec<GhRelease> =
        serde_json::from_str(&body).map_err(|e| format!("GitHub releases parse error: {e}"))?;
    let mut out = Vec::new();
    for rel in releases {
        let has_sidecar = |name: &str| {
            let sidecar = format!("{name}.sha256");
            rel.assets.iter().any(|a| a.name == sidecar)
        };
        for a in &rel.assets {
            if !a.name.ends_with(".gguf") || !has_sidecar(&a.name) {
                continue;
            }
            let sidecar_url = format!(
                "https://github.com/{repo}/releases/download/{}/{}.sha256",
                rel.tag_name, a.name
            );
            let Ok(text) = http.get(&sidecar_url, token) else {
                continue; // sidecar unreadable → cannot verify → skip.
            };
            let Some(sha) = text.split_whitespace().next().and_then(normalize_sha256) else {
                continue; // sidecar not a hex digest → skip.
            };
            out.push(ModelDescriptor {
                id: format!("github:{repo}/{}@{}", a.name, rel.tag_name),
                source: ModelSource::Github,
                repo: repo.to_string(),
                file: a.name.clone(),
                revision: Some(rel.tag_name.clone()),
                size_bytes: a.size,
                sha256: sha,
                kind: ModelKind::Gguf,
            });
        }
    }
    Ok(out)
}

// ---- id resolution (download/select by stable id) ----

/// Re-resolve a full descriptor from its stable id (as produced by the resolver). STATELESS:
/// parse the id, re-fetch the source's real sha256/size, return the matching descriptor — so a
/// download always verifies against a FRESHLY-fetched pin, never one the webview kept around.
pub fn resolve_by_id(
    http: &dyn HttpClient,
    id: &str,
    token: Option<&str>,
) -> Result<ModelDescriptor, String> {
    if let Some(rest) = id.strip_prefix("hf:") {
        // "<owner>/<name>/<path/in/repo.gguf>" — the repo is ALWAYS the first two segments; the
        // file path may itself contain '/' (GGUFs in HF sub-directories, PBA-L7b-013).
        let (repo, file) = split_hf_id(rest).ok_or_else(|| format!("malformed hf id: {id}"))?;
        hf_files(http, &repo, "main", token)?
            .into_iter()
            .find(|d| d.file == file)
            .ok_or_else(|| format!("model '{file}' not found in {repo}"))
    } else if let Some(rest) = id.strip_prefix("github:") {
        // "<owner>/<name>/<file>@<tag>"
        let (path, _tag) = rest
            .rsplit_once('@')
            .ok_or_else(|| format!("malformed github id: {id}"))?;
        let (repo, _file) = path
            .rsplit_once('/')
            .ok_or_else(|| format!("malformed github id: {id}"))?;
        github_releases(http, repo, token)?
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| format!("release asset not found: {id}"))
    } else {
        Err(format!("unknown model id source: {id}"))
    }
}

/// The on-disk filename a model id maps to — WITHOUT any network (used by select, which only
/// needs the local path). Bundled ids map to the app's default model file.
pub fn model_file_from_id(id: &str) -> Result<String, String> {
    if id.starts_with("bundled:") {
        return Ok(crate::model::MODEL_FILE.to_string());
    }
    if let Some(rest) = id.strip_prefix("hf:") {
        return split_hf_id(rest)
            .map(|(_repo, file)| local_file_name(&file))
            .ok_or_else(|| format!("malformed hf id: {id}"));
    }
    if let Some(rest) = id.strip_prefix("github:") {
        return rest
            .rsplit_once('@')
            .and_then(|(path, _tag)| path.rsplit_once('/'))
            .map(|(_repo, file)| file.to_string())
            .ok_or_else(|| format!("malformed github id: {id}"));
    }
    // `read_local_models` lists on-disk models as `local:<file>`. Accept exactly one plain
    // `.gguf` filename in the models dir — never a path, a hidden file, or a partial download.
    if let Some(file) = id.strip_prefix("local:") {
        let plain = !file.is_empty()
            && file.len() <= 255
            && file.ends_with(".gguf")
            && !file.starts_with('.')
            && !file.contains(['/', '\\', '\0']);
        return if plain {
            Ok(file.to_string())
        } else {
            Err(format!("malformed local model id: {id}"))
        };
    }
    Err(format!("unknown model id source: {id}"))
}

// ---- helpers ----

/// PBA-L7b-013: split `"<owner>/<name>/<path>"` into (`owner/name`, `path`). The repo is the
/// first two segments; `path` is the rest and may contain '/'. Every segment must be non-empty
/// and none may be `.`/`..`.
fn split_hf_id(rest: &str) -> Option<(String, String)> {
    let mut it = rest.splitn(3, '/');
    let (owner, name, path) = (it.next()?, it.next()?, it.next()?);
    let bad = |seg: &str| seg.is_empty() || seg == "." || seg == "..";
    if bad(owner) || bad(name) || path.split('/').any(bad) {
        return None;
    }
    Some((format!("{owner}/{name}"), path.to_string()))
}

/// PBA-L7b-013: the on-disk filename for a catalog file path — its final segment, so a GGUF from
/// an HF sub-directory lands as a single file in the models dir (never a nested/traversing path).
pub fn local_file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// Percent-encode a query for a URL query value (RFC 3986 unreserved set stays literal).
fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Accept a `sha256:`-prefixed or bare hex oid and return a validated lowercase 64-hex digest,
/// or `None` if it isn't one (so a malformed oid can never become a fake pin).
fn normalize_sha256(raw: &str) -> Option<String> {
    let hex = raw.trim().strip_prefix("sha256:").unwrap_or(raw.trim());
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Tauri command surface. Frozen NAMES (lib.rs); bodies here.
// ---------------------------------------------------------------------------

/// HUP-S0.3 — an interrupted catalog download that can be resumed. Serialized camelCase for the
/// Models surface's "Resume" rows.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartialDownload {
    /// The catalog id to pass back to `model_catalog_download` (which resumes the `.part`).
    pub id: String,
    /// The local model filename (the `.part` is `<file>.part`).
    pub file: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    /// Whole percent, 0–100.
    pub pct: u8,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadMarker {
    id: String,
    size_bytes: u64,
}

pub(crate) fn marker_path(dir: &std::path::Path, file: &str) -> std::path::PathBuf {
    dir.join(format!("{file}.download.json"))
}

/// HUP-S0.3 — record which catalog id a `<file>.part` belongs to, so the download survives an app
/// restart (the in-memory UI state does not).
pub fn write_download_marker(
    dir: &std::path::Path,
    file: &str,
    id: &str,
    size_bytes: u64,
) -> Result<(), String> {
    let blob = serde_json::to_vec(&DownloadMarker {
        id: id.to_string(),
        size_bytes,
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(marker_path(dir, file), blob).map_err(|e| format!("write download marker: {e}"))
}

/// HUP-S0.3 — forget a download marker once its model is downloaded + verified.
pub fn clear_download_marker(dir: &std::path::Path, file: &str) {
    let _ = std::fs::remove_file(marker_path(dir, file));
}

/// HUP-S0.3 — every tracked, unfinished catalog download in `dir`. A `.part` without a marker has
/// no known origin and is not offered; a missing dir is an honest empty list.
pub fn read_partial_downloads(dir: &std::path::Path) -> Vec<PartialDownload> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(file) = name.strip_suffix(".download.json") else {
            continue;
        };
        let Some(marker) = std::fs::read(entry.path())
            .ok()
            .and_then(|b| serde_json::from_slice::<DownloadMarker>(&b).ok())
        else {
            continue;
        };
        if dir.join(file).exists() {
            continue; // finished (verify pending/complete) — not a resume
        }
        let downloaded = std::fs::metadata(dir.join(format!("{file}.part")))
            .map(|m| m.len())
            .unwrap_or(0)
            .min(marker.size_bytes);
        let pct = if marker.size_bytes == 0 {
            0
        } else {
            ((downloaded as u128 * 100) / marker.size_bytes as u128) as u8
        };
        out.push(PartialDownload {
            id: marker.id,
            file: file.to_string(),
            downloaded_bytes: downloaded,
            total_bytes: marker.size_bytes,
            pct,
        });
    }
    out
}

/// HUP-S0.3 — list interrupted catalog downloads for the Models surface's "Resume" rows.
#[tauri::command]
pub async fn model_catalog_partials(app: tauri::AppHandle) -> Result<Vec<PartialDownload>, String> {
    crate::blocking::off_main(move || {
        use tauri::Manager;
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("models");
        Ok(read_partial_downloads(&dir))
    })
    .await
}

/// Scan the models dir and return every VERIFIED, on-disk GGUF as a `ModelDescriptor`, so the
/// router + Models list represent the models actually on this machine (#63). Pure over a dir so
/// it is unit-tested without an app handle.
///
/// Only VERIFIED files are listed (`is_file_ready`: present + `<file>.status.json` records the
/// earned verify) — the router treats `local` as ready-to-serve, so offering an unverified /
/// half-downloaded / hand-placed file would be a choice `model_catalog_select` then refuses. A
/// missing dir is an honest empty list (no models yet), never an error. Importing + verifying a
/// hand-placed GGUF is a separate follow-on.
pub fn read_local_models(dir: &std::path::Path) -> Result<Vec<ModelDescriptor>, String> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)
        .map_err(|e| format!("read models dir: {e}"))?
        .flatten()
    {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("gguf") {
            continue; // skip .part / .status.json / non-model files
        }
        let Some(file) = path.file_name().and_then(|f| f.to_str()).map(String::from) else {
            continue;
        };
        if !crate::model::is_file_ready(dir, &file) {
            continue; // present but not verified-Ready → not a selectable choice
        }
        let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        out.push(ModelDescriptor {
            id: format!("local:{file}"),
            source: ModelSource::Bundled,
            repo: String::new(),
            file,
            revision: None,
            size_bytes,
            // The pinned sha isn't retained on disk (status.json records only the earned verify);
            // the router doesn't need it for a local, already-verified file.
            sha256: String::new(),
            kind: ModelKind::Gguf,
        });
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(out)
}

/// **Command — model_catalog_local.** The verified models on this machine (the models dir under
/// the app data dir). `AppHandle` is injected by Tauri (the JS call passes no args).
#[tauri::command]
pub async fn model_catalog_local(app_h: tauri::AppHandle) -> Result<Vec<ModelDescriptor>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || model_catalog_local_sync(app_h.clone())).await
}

/// Blocking body of [`model_catalog_local`]; reached only through [`crate::blocking::off_main`].
pub fn model_catalog_local_sync(app: tauri::AppHandle) -> Result<Vec<ModelDescriptor>, String> {
    use tauri::Manager;
    let models_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("models");
    read_local_models(&models_dir)
}

/// Search a connected source (`"hf"` | `"github"`) for downloadable GGUF models. Search runs
/// without a token (public listings); the HUP-S0.3b download path attaches the member's
/// connected Hugging Face token to Hugging Face origins only (see `hf_auth.rs`). Blocking `ureq` — Tauri runs commands off the UI thread.
#[tauri::command]
pub async fn model_catalog_search(
    source: String,
    query: String,
) -> Result<Vec<ModelDescriptor>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || model_catalog_search_sync(source, query)).await
}

/// Blocking body of [`model_catalog_search`]; reached only through [`crate::blocking::off_main`].
pub fn model_catalog_search_sync(
    source: String,
    query: String,
) -> Result<Vec<ModelDescriptor>, String> {
    let src = match source.as_str() {
        "hf" => ModelSource::Hf,
        "github" => ModelSource::Github,
        other => {
            return Err(format!(
                "unknown model source '{other}' (expected hf|github)"
            ))
        }
    };
    search(&crate::oidc::UreqClient, src, &query, None)
}

/// Download + verify a catalog model by id. Re-resolves the id to a fresh descriptor (its real
/// sha256/size), builds the transport from `descriptor.download_url()`, and runs the streamed
/// resumable download + verify into `models/<file>`. Resolves only once the file is verified-Ready
/// (the download path quarantines on hash/size mismatch — no unverified model lands).
/// ASYNC + `spawn_blocking` — a multi-GB catalog download + SHA-256 verify MUST NOT run
/// on the main thread. As a synchronous `#[tauri::command]` Tauri ran the whole download
/// on the UI thread, beach-balling the window (observed 2026-09-10; same class as
/// `membership_grant_status`). Progress is still emitted (throttled to whole-percent
/// changes) FROM the blocking thread — `AppHandle::emit` is thread-safe — so the bar
/// updates while the UI stays responsive.
#[tauri::command]
pub async fn model_catalog_download(app: tauri::AppHandle, id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        use tauri::{Emitter, Manager};
        let desc = resolve_by_id(&crate::oidc::UreqClient, &id, None)?;
        let url = desc
            .download_url()
            .ok_or_else(|| format!("model '{id}' is bundled and has no catalog download URL"))?;
        let models_dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("models");
        std::fs::create_dir_all(&models_dir).map_err(|e| e.to_string())?;
        // HUP-S0.3b: a Hugging Face model downloads with the member's connected HF token (gated
        // and private repos). `hf_auth` attaches it to huggingface.co / hf.co hops ONLY, never to
        // the CDN a resolve redirects to. Other sources never get it.
        let hf_token = match desc.source {
            ModelSource::Hf => crate::hf_auth::connected_token(&app),
            _ => None,
        };
        let transport =
            Box::new(crate::model::UreqModelTransport::new(url).with_hf_token(hf_token));
        // Stream progress to the UI (a multi-GB GGUF is otherwise a silent minutes-long block that
        // reads as a stuck download). Emit only on a whole-percent change to avoid flooding.
        let emit_id = id.clone();
        let mut last_pct: i64 = -1;
        download_tracked(&models_dir, &id, &desc, transport, |downloaded, total| {
            let pct = if total > 0 { ((downloaded as u128 * 100) / total as u128) as i64 } else { 0 };
            if pct != last_pct {
                last_pct = pct;
                let _ = app.emit(
                    "model://download-progress",
                    serde_json::json!({ "id": emit_id, "downloaded": downloaded, "total": total, "pct": pct }),
                );
            }
        })?;
        let _ = app.emit(
            "model://download-progress",
            serde_json::json!({ "id": id, "pct": 100, "done": true }),
        );
        Ok(())
    })
    .await
    .map_err(|e| format!("model download: background task failed: {e}"))?
}

/// Download + verify the catalog model `desc` (catalog id `id`) into `models_dir` as the Models
/// screen does. Its resume marker records which catalog id owns the `.part` (so a restart can
/// resume it): it is written only by the download that holds the file's download lock, and is
/// forgotten once the model is verified.
pub(crate) fn download_tracked(
    models_dir: &std::path::Path,
    id: &str,
    desc: &ModelDescriptor,
    transport: Box<dyn crate::model::ModelTransport>,
    on_progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let local_file = local_file_name(&desc.file);
    let mgr =
        crate::model::ModelManager::from_descriptor(models_dir.to_path_buf(), transport, desc);
    // Download and verify as one operation under the file's download lock (shared with the
    // Store): a different verified model already saved under this name is never replaced. The
    // marker is written once that lock is held, so a request the lock refuses leaves none (#489).
    mgr.download_and_verify(
        crate::model::ExistingFile::ResumeUnverified,
        || {
            write_download_marker(models_dir, &local_file, id, desc.size_bytes)
                .map_err(crate::model::ModelError::Io)
        },
        on_progress,
    )
    .map_err(|e| e.to_string())?;
    clear_download_marker(models_dir, &local_file);
    Ok(())
}

/// Switch the active local model (restart `llama-server -m`). Gates on the TARGET file being
/// downloaded+verified ([`crate::model::is_file_ready`]) — fails closed with an honest error if
/// not, leaving the current model serving — then hands the path to `serve::select_model`.
#[tauri::command]
pub async fn model_catalog_select(app_h: tauri::AppHandle, id: String) -> Result<(), String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st1 = tauri::Manager::try_state::<crate::serve::ServeState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        model_catalog_select_sync(app_h.clone(), st1, id)
    })
    .await
}

/// Blocking body of [`model_catalog_select`]; reached only through [`crate::blocking::off_main`].
pub fn model_catalog_select_sync(
    app: tauri::AppHandle,
    serve: tauri::State<'_, crate::serve::ServeState>,
    id: String,
) -> Result<(), String> {
    use tauri::Manager;
    let file = model_file_from_id(&id)?;
    let models_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("models");
    if !crate::model::is_file_ready(&models_dir, &file) {
        return Err(format!(
            "model '{file}' is not downloaded and verified yet — download it first"
        ));
    }
    // HUP-S1.6: size the context + GPU offload for the effective tier and the TARGET model.
    let path = models_dir.join(&file);
    let plan = crate::serve_plan::plan_or_unsized(crate::serve_plan::plan_for_model(&app, &path));
    // HUP-S9.4: switching the base while an adapter is loaded drops it (serve.rs), and it is then
    // no longer remembered for a restart either.
    let drops_adapter = crate::fl_rounds::base_switch_drops_adapter(
        serve.0.lora().as_deref(),
        &serve.0.current_model_path(),
        &path,
    );
    serve
        .0
        .select_model_planned(path, true, plan)
        .map_err(|e| e.to_string())?;
    if drops_adapter {
        crate::fl_rounds::forget_after_base_switch(&app);
    }
    // L5-WP06: what is served changed, so every capability record may have changed.
    let _ = tauri::Emitter::emit(
        &app,
        crate::lanes::l5::model_caps_ipc::CAPS_CHANGED_EVENT,
        serde_json::json!({ "id": id }),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    include!("model_catalog_tests.rs");
}
