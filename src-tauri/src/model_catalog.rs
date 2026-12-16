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

//!
//! L5-WP03 (AR-E7.2, F-16): a Hugging Face repo resolves at its **commit sha**, never `main`: the
//! repo facts (`/api/models/{repo}?expand[]=sha&...`) are read first and the tree at that commit
//! gives each file's LFS sha256, so an upstream re-upload cannot turn a download into a checksum
//! mismatch. Each file gets a role ([`FileRole`]); search offers only weights, with projectors and
//! draft models attached as companions. [`inspect`] reports every file, the licence, the
//! capability record and whether the repo ships code; the app never downloads or runs a repo's
//! code or pickle files (only `.gguf` weights are ever descriptors). The facts and tree are read
//! without a token (Hugging Face answers both for gated repos); the token stays on the download
//! path (`hf_auth`).

use crate::lanes::l5::model_caps::{self, CapInputs, HfModelInfo, ModelCapabilities, ModelLicense};
use crate::lanes::l5::model_license;
use crate::model::{ModelDescriptor, ModelKind, ModelSource};
use crate::oidc::{AuthError, HttpClient};
use serde::{Deserialize, Serialize};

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
) -> Result<Vec<CatalogHit>, String> {
    match source {
        ModelSource::Hf => hf_search(http, query, token),
        // A GitHub query is a `owner/name` repo slug (its releases carry the GGUF assets).
        ModelSource::Github => Ok(github_releases(http, query.trim(), token)?
            .into_iter()
            .map(|model| CatalogHit {
                model,
                companions: Vec::new(),
            })
            .collect()),
        ModelSource::Bundled => Ok(Vec::new()),
    }
}

/// A search result: a model (always `role = weights`) and the companion files of its repo
/// directory at the same commit (projectors, draft models), which are never offered on their own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogHit {
    #[serde(flatten)]
    pub model: ModelDescriptor,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub companions: Vec<RepoFile>,
}

/// What a file in a model repo is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileRole {
    Weights,
    Mmproj,
    Draft,
    Adapter,
    Other,
}

/// One file of a repo at a commit. `sha256` is the LFS oid (absent for a file stored in git).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoFile {
    pub path: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub role: FileRole,
    pub quant: Option<String>,
}

/// The role of a repo file from its name and, when a header was read, its `general.type`: a GGUF
/// named `mmproj-*` (or with an `mmproj` name part) is a projector, one with a `lora` or `adapter`
/// name part (or a header `general.type = adapter`) an adapter, `mtp-*` a draft model, any other
/// GGUF weights. A listing has no headers, so an adapter named like weights is caught once its
/// verified bytes are on disk ([`refuse_non_base`]), before it can be served as a base model. A
/// merged model named `*-lora-merged-*` is classified as an adapter too (fail-closed: not offered).
/// Anything that is not a GGUF (code, pickles, safetensors, docs) is `Other` and is never a
/// descriptor.
pub fn classify_role(path: &str, general_type: Option<&str>) -> FileRole {
    let name = local_file_name(path);
    let Some(stem) = name.strip_suffix(".gguf").map(str::to_ascii_lowercase) else {
        return FileRole::Other;
    };
    match general_type {
        Some("mmproj") => return FileRole::Mmproj,
        Some("adapter") => return FileRole::Adapter,
        _ => {}
    }
    let has_part = |w: &str| stem.split(['-', '_', '.']).any(|p| p == w);
    if has_part("mmproj") {
        FileRole::Mmproj
    } else if has_part("lora") || has_part("adapter") {
        FileRole::Adapter
    } else if stem.starts_with("mtp-") {
        FileRole::Draft
    } else {
        FileRole::Weights
    }
}

/// The quantization tag in a GGUF file name (`Q4_0`, `Q5_K_M`, `IQ2_S`, `BF16`, `F16`, `F32`).
pub fn quant_of(path: &str) -> Option<String> {
    let name = local_file_name(path);
    let stem = name.strip_suffix(".gguf").unwrap_or(&name);
    stem.split(['-', '.']).rev().find_map(|part| {
        let up = part.to_ascii_uppercase();
        let float = matches!(up.as_str(), "BF16" | "F16" | "F32");
        let q = up.strip_prefix('I').unwrap_or(&up);
        let quant = q.len() >= 2
            && q.starts_with('Q')
            && q.as_bytes()[1].is_ascii_digit()
            && q.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        (float || quant).then_some(up)
    })
}

// ---- Hugging Face Hub ----

#[derive(Deserialize)]
struct HfModel {
    /// The repo slug, e.g. "ggml-org/gemma-4-E4B-it-GGUF".
    id: String,
}

#[derive(Deserialize)]
struct HfTreeEntry {
    /// `file` or `directory` (a directory is not a file of the repo).
    #[serde(default, rename = "type")]
    kind: String,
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

/// Search HF Hub for GGUF repos matching `query`, then resolve each repo at its commit into
/// weights with their companions. A repo whose facts or tree fail to resolve is skipped
/// (best-effort), not fatal: one bad repo never sinks the whole search. A hit whose id is not an
/// `owner/name` slug is skipped before anything is fetched for it.
pub fn hf_search(
    http: &dyn HttpClient,
    query: &str,
    token: Option<&str>,
) -> Result<Vec<CatalogHit>, String> {
    let url = format!(
        "{HF_API}/models?search={}&filter=gguf&limit={SEARCH_LIMIT}",
        pct(query)
    );
    let body = http.get(&url, token).map_err(|e| e.to_string())?;
    let repos: Vec<HfModel> =
        serde_json::from_str(&body).map_err(|e| format!("HF search parse error: {e}"))?;
    let mut out = Vec::new();
    for r in repos.iter().filter(|r| valid_repo(&r.id)) {
        let Ok(facts) = hf_repo(http, &r.id, None, token) else {
            continue;
        };
        // L5-WP08m: an image or video generation repo is not a chat model; the catalog serves
        // chat models only, so it is not offered.
        if is_media_repo(&facts.info) {
            continue;
        }
        if let Ok(mut hits) = hf_files(http, &r.id, &facts.commit, token) {
            out.append(&mut hits);
        }
    }
    Ok(out)
}

/// L5-WP08m: the repo's pipeline tag (or, with none, any of its tags) names image or video
/// generation.
fn is_media_repo(info: &HfModelInfo) -> bool {
    use crate::lanes::l5::chat_model::is_media_pipeline;
    match info.pipeline_tag.as_deref() {
        Some(p) => is_media_pipeline(p),
        None => info.tags.iter().any(|t| is_media_pipeline(t)),
    }
}

/// The most entries one tree read asks for (Hugging Face's page limit).
const TREE_PAGE: usize = 1000;

/// An HF repo's files at a commit. `complete` is false when the listing filled a whole page: more
/// files may follow it, and they were not checked (the HTTP seam reads no `Link` header, so the
/// next page is never fetched; the inspection and the resolver say so instead of guessing).
struct TreeListing {
    files: Vec<RepoFile>,
    complete: bool,
}

/// The message for a repo whose listing is a full page (`TREE_PAGE` entries).
fn incomplete_listing(repo: &str) -> String {
    format!("Hugging Face lists more than {TREE_PAGE} files for {repo}; only the first {TREE_PAGE} were checked")
}

/// Every file of an HF repo at `commit` (a 40-hex sha, never a branch), with its role, read
/// recursively (files in sub-directories included) in one bounded page. A path that could leave
/// the repo or break a URL is dropped.
fn hf_tree(
    http: &dyn HttpClient,
    repo: &str,
    commit: &str,
    token: Option<&str>,
) -> Result<TreeListing, String> {
    if !valid_repo(repo) || !is_commit(commit) {
        return Err(format!(
            "malformed Hugging Face repo or commit: {repo}@{commit}"
        ));
    }
    let url = format!("{HF_API}/models/{repo}/tree/{commit}?recursive=true&limit={TREE_PAGE}");
    let body = http.get(&url, token).map_err(|e| hf_error(&e, token))?;
    let entries: Vec<HfTreeEntry> =
        serde_json::from_str(&body).map_err(|e| format!("HF tree parse error: {e}"))?;
    let complete = entries.len() < TREE_PAGE;
    let files = entries
        .into_iter()
        .filter(|e| e.kind != "directory" && safe_path(&e.path))
        .map(|e| {
            // Prefer the LFS size (the real bytes); fall back to the entry size if 0.
            let (size_bytes, sha256) = match &e.lfs {
                Some(l) => (
                    if l.size > 0 { l.size } else { e.size },
                    normalize_sha256(&l.oid),
                ),
                None => (e.size, None),
            };
            RepoFile {
                role: classify_role(&e.path, None),
                quant: quant_of(&e.path).filter(|_| e.path.ends_with(".gguf")),
                path: e.path,
                size_bytes,
                sha256,
            }
        })
        .collect();
    Ok(TreeListing { files, complete })
}

/// Resolve an HF repo's GGUF weights at `commit` into descriptors, each with the companions in
/// its directory. A `.gguf` entry with no LFS oid carries no sha256 and is SKIPPED (unverifiable,
/// Rule 1); a projector, draft model or adapter is never a descriptor of its own; anything that is
/// not a GGUF (code, pickles, safetensors) never is either.
pub fn hf_files(
    http: &dyn HttpClient,
    repo: &str,
    commit: &str,
    token: Option<&str>,
) -> Result<Vec<CatalogHit>, String> {
    Ok(weights_of(
        repo,
        commit,
        &hf_tree(http, repo, commit, token)?.files,
    ))
}

/// The weights among `files` (a repo's tree at `commit`) as descriptors with their companions.
fn weights_of(repo: &str, commit: &str, files: &[RepoFile]) -> Vec<CatalogHit> {
    let dir_of = |p: &str| p.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    files
        .iter()
        .filter(|f| f.role == FileRole::Weights && plain_gguf_name(&local_file_name(&f.path)))
        .filter_map(|f| {
            let sha = f.sha256.clone()?; // no LFS oid → no verifiable sha256 → skip.
            let companions = files
                .iter()
                .filter(|c| {
                    !matches!(c.role, FileRole::Weights | FileRole::Other)
                        && c.sha256.is_some()
                        && dir_of(&c.path) == dir_of(&f.path)
                })
                .cloned()
                .collect();
            Some(CatalogHit {
                model: ModelDescriptor {
                    id: format!("hf:{repo}/{}@{commit}", f.path),
                    source: ModelSource::Hf,
                    repo: repo.to_string(),
                    file: f.path.clone(),
                    revision: Some(commit.to_string()),
                    size_bytes: f.size_bytes,
                    sha256: sha,
                    kind: ModelKind::Gguf,
                },
                companions,
            })
        })
        .collect()
}

// ---- Hugging Face repo facts (L5-WP03) ----

/// The `expand[]` set of the repo facts read (data source verified live 2026-11-26, lane E5).
const HF_EXPAND: &str = "expand%5B%5D=sha&expand%5B%5D=gguf&expand%5B%5D=cardData&expand%5B%5D=tags&expand%5B%5D=pipeline_tag&expand%5B%5D=gated&expand%5B%5D=config";
/// Bounds on author-controlled strings (longer values are dropped, not trusted or truncated).
const MAX_SHORT: usize = 128;
const MAX_LINK: usize = 512;
const MAX_TAGS: usize = 64;
const MAX_TEMPLATE: usize = 256 * 1024;

#[derive(Deserialize, Default)]
struct HfRepoApi {
    #[serde(default)]
    sha: Option<String>,
    #[serde(default)]
    gated: serde_json::Value,
    #[serde(default)]
    pipeline_tag: Option<String>,
    #[serde(default)]
    tags: Vec<serde_json::Value>,
    #[serde(default, rename = "cardData")]
    card: Option<HfCard>,
    #[serde(default)]
    config: Option<serde_json::Value>,
    #[serde(default)]
    gguf: Option<HfGguf>,
}

#[derive(Deserialize, Default)]
struct HfCard {
    #[serde(default)]
    license: serde_json::Value,
    #[serde(default)]
    license_name: Option<String>,
    #[serde(default)]
    license_link: Option<String>,
}

#[derive(Deserialize, Default)]
struct HfGguf {
    #[serde(default)]
    context_length: Option<u64>,
    #[serde(default)]
    chat_template: Option<String>,
}

/// An HF repo's facts at one commit: the capability inputs and whether its config maps custom
/// code (`config.auto_map`).
#[derive(Debug, Clone)]
pub struct HfRepo {
    pub commit: String,
    pub info: HfModelInfo,
    pub auto_map: bool,
}

/// Read an HF repo's facts, at `revision` (a 40-hex commit) or at its current commit. The answer
/// must name a 40-hex commit (and the one asked for): anything else fails honestly.
pub fn hf_repo(
    http: &dyn HttpClient,
    repo: &str,
    revision: Option<&str>,
    token: Option<&str>,
) -> Result<HfRepo, String> {
    if !valid_repo(repo) {
        return Err(format!("not a Hugging Face repo id (owner/name): {repo}"));
    }
    let url = match revision {
        Some(rev) if is_commit(rev) => format!("{HF_API}/models/{repo}/revision/{rev}?{HF_EXPAND}"),
        Some(rev) => {
            return Err(format!(
                "a revision must be a 40-hex commit sha, not '{rev}'"
            ))
        }
        None => format!("{HF_API}/models/{repo}?{HF_EXPAND}"),
    };
    let body = http.get(&url, token).map_err(|e| hf_error(&e, token))?;
    let api: HfRepoApi =
        serde_json::from_str(&body).map_err(|e| format!("HF repo parse error: {e}"))?;
    let commit = api
        .sha
        .filter(|c| is_commit(c) && revision.is_none_or(|r| r == c.as_str()))
        .ok_or_else(|| format!("Hugging Face did not report the commit asked for {repo}"))?;
    let short = |v: Option<String>| v.filter(|s| s.len() <= MAX_SHORT);
    let card = api.card.unwrap_or_default();
    let license = match card.license {
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Array(a) => a.into_iter().find_map(|v| v.as_str().map(String::from)),
        _ => None,
    };
    let gated = match api.gated {
        serde_json::Value::Bool(b) => Some(b),
        serde_json::Value::String(s) => Some(!s.is_empty() && s != "false"),
        _ => None,
    };
    let tags: Vec<String> = api
        .tags
        .into_iter()
        .filter_map(|t| t.as_str().map(String::from))
        .filter(|t| t.len() <= MAX_SHORT)
        .take(MAX_TAGS)
        .collect();
    let gguf = api.gguf.unwrap_or_default();
    let auto_map = api
        .config
        .as_ref()
        .and_then(|c| c.get("auto_map"))
        .is_some_and(|m| !m.is_null());
    Ok(HfRepo {
        info: HfModelInfo {
            repo: repo.to_string(),
            commit: Some(commit.clone()),
            pipeline_tag: short(api.pipeline_tag),
            tags,
            license: short(license),
            license_name: short(card.license_name),
            license_link: card
                .license_link
                .filter(|l| l.len() <= MAX_LINK && l.starts_with("https://")),
            gated,
            context_length: gguf.context_length,
            chat_template: gguf.chat_template.filter(|t| t.len() <= MAX_TEMPLATE),
            companion_mmproj_bytes: None,
        },
        commit,
        auto_map,
    })
}

/// A Hugging Face refusal (`401`/`403`: gated, private or missing) says what to do, in the
/// download path's words (`hf_auth::FetchError::Gated`); anything else stays as it was.
fn hf_error(e: &AuthError, token: Option<&str>) -> String {
    match e {
        AuthError::Unauthorized | AuthError::Rejected(401 | 403) => {
            crate::hf_auth::FetchError::Gated {
                token_sent: token.is_some(),
            }
            .to_string()
        }
        other => other.to_string(),
    }
}

/// Pickle-format files: loading one can run code, so they are named in a warning and never fetched.
const PICKLE_EXTS: [&str; 6] = [".bin", ".pt", ".pth", ".ckpt", ".pkl", ".pickle"];

/// An HF repo inspected at one commit (L5 section 3.1, `model_catalog_inspect`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoInspection {
    pub repo: String,
    pub commit: String,
    pub files: Vec<RepoFile>,
    pub license: ModelLicense,
    pub caps: ModelCapabilities,
    pub custom_code: bool,
    pub warnings: Vec<String>,
}

/// Inspect an HF repo at `revision` (or its current commit): every file with its role, size and
/// sha256, the licence, the capability record (WP02's `derive` over the repo facts) and whether
/// it ships code (`config.auto_map`, a `.py` file, or the `custom_code` tag). Reads the facts and
/// the tree only; no file is ever downloaded here. `hf_connected` says whether the member has a
/// Hugging Face token connected (for the gated-repo warning; the token itself is not used).
pub fn inspect(
    http: &dyn HttpClient,
    repo: &str,
    revision: Option<&str>,
    hf_connected: bool,
    as_of_ms: u64,
) -> Result<RepoInspection, String> {
    let mut facts = hf_repo(http, repo, revision, None)?;
    let TreeListing { files, complete } = hf_tree(http, repo, &facts.commit, None)?;
    let code: Vec<&str> = files
        .iter()
        .map(|f| f.path.as_str())
        .filter(|p| p.ends_with(".py"))
        .collect();
    let custom_code =
        facts.auto_map || !code.is_empty() || facts.info.tags.iter().any(|t| t == "custom_code");
    let weights = files
        .iter()
        .find(|f| f.role == FileRole::Weights && f.sha256.is_some());
    facts.info.companion_mmproj_bytes = files
        .iter()
        .find(|f| f.role == FileRole::Mmproj && f.sha256.is_some())
        .map(|f| f.size_bytes);
    let id = match weights {
        Some(w) => format!("hf:{repo}/{}@{}", w.path, facts.commit),
        None => format!("hf:{repo}@{}", facts.commit),
    };
    let caps = model_caps::derive(&CapInputs {
        id,
        origin: model_caps::ModelOrigin::Catalog,
        as_of_ms,
        hf: Some(facts.info.clone()),
        ..CapInputs::default()
    });
    let mut warnings = Vec::new();
    if !complete {
        warnings.push(format!(
            "{}: code or pickle files after them are not counted here, and are never downloaded either.",
            incomplete_listing(repo)
        ));
    }
    if custom_code {
        warnings.push(format!(
            "This repo ships code ({} files, or a config that maps code). Citrate never downloads or runs it; only GGUF weights are offered.",
            code.len()
        ));
    }
    let pickles = files
        .iter()
        .filter(|f| {
            PICKLE_EXTS
                .iter()
                .any(|x| f.path.to_ascii_lowercase().ends_with(x))
        })
        .count();
    if pickles > 0 {
        warnings.push(format!(
            "This repo has {pickles} pickle-format files (.bin, .pt, .ckpt, .pkl), which can run code when loaded. Citrate never downloads them."
        ));
    }
    let unverified = files
        .iter()
        .filter(|f| f.role != FileRole::Other && f.sha256.is_none())
        .count();
    if unverified > 0 {
        warnings.push(format!(
            "{unverified} GGUF files have no published checksum and are not offered."
        ));
    }
    if weights.is_none() {
        warnings.push(
            "No GGUF weights with a published checksum at this commit: nothing here can be downloaded."
                .to_string(),
        );
    }
    if facts.info.gated == Some(true) {
        warnings.push(if hf_connected {
            "This repo is gated: the download uses your connected Hugging Face token. Accept the model's terms on its Hugging Face page first.".to_string()
        } else {
            crate::hf_auth::FetchError::Gated { token_sent: false }.to_string()
        });
    }
    Ok(RepoInspection {
        repo: repo.to_string(),
        commit: facts.commit,
        files,
        license: caps.license.clone(),
        caps,
        custom_code,
        warnings,
    })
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
    if !valid_repo(repo) {
        return Err("GitHub source expects an `owner/name` repo".to_string());
    }
    let url = format!("{GH_API}/repos/{repo}/releases?per_page={SEARCH_LIMIT}");
    let body = http.get(&url, token).map_err(|e| e.to_string())?;
    let releases: Vec<GhRelease> =
        serde_json::from_str(&body).map_err(|e| format!("GitHub releases parse error: {e}"))?;
    let mut out = Vec::new();
    for rel in releases.into_iter().filter(|r| safe_segment(&r.tag_name)) {
        let has_sidecar = |name: &str| {
            let sidecar = format!("{name}.sha256");
            rel.assets.iter().any(|a| a.name == sidecar)
        };
        for a in &rel.assets {
            if !plain_gguf_name(&a.name) || !safe_segment(&a.name) || !has_sidecar(&a.name) {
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
/// The download command uses [`resolve_by_id_expecting`] (with its marker's sha); this form, with
/// no expectation, is what the tests and the Store's fixtures drive.
#[cfg(test)]
pub fn resolve_by_id(
    http: &dyn HttpClient,
    id: &str,
    token: Option<&str>,
) -> Result<ModelDescriptor, String> {
    resolve_by_id_expecting(http, id, None, token)
}

/// [`resolve_by_id`], refusing a file whose sha256 at the id's commit is not `expected` (the sha a
/// resumed download began with, from its marker): bytes already on disk are never continued
/// against a different file.
pub fn resolve_by_id_expecting(
    http: &dyn HttpClient,
    id: &str,
    expected: Option<&str>,
    token: Option<&str>,
) -> Result<ModelDescriptor, String> {
    if let Some(rest) = id.strip_prefix("hf:") {
        // "<owner>/<name>/<path/in/repo.gguf>[@<commit>]": the repo is ALWAYS the first two
        // segments; the file path may itself contain '/' (GGUFs in HF sub-directories,
        // PBA-L7b-013). An id without a commit (from before L5-WP03) resolves at the repo's
        // current commit, and the descriptor it returns carries that commit.
        let (repo, file, commit) =
            split_hf_ref(rest).ok_or_else(|| format!("malformed hf id: {id}"))?;
        let commit = match commit {
            Some(c) => c,
            None => hf_repo(http, &repo, None, token)?.commit,
        };
        let short = &commit[..7];
        let TreeListing { files, complete } = hf_tree(http, &repo, &commit, token)?;
        let hits = weights_of(&repo, &commit, &files);
        let Some(hit) = hits.into_iter().find(|h| h.model.file == file) else {
            let role = files.iter().find(|f| f.path == file).map(|f| f.role);
            return Err(match role {
                Some(FileRole::Mmproj) => format!("'{file}' is a vision and audio projector, not a model: it is a companion of its model's weights"),
                Some(FileRole::Draft) => format!("'{file}' is a draft model, not a chat model: it is a companion of its model's weights"),
                Some(FileRole::Adapter) => format!("'{file}' is an adapter, not a model"),
                None if !complete => format!("'{file}' is not listed: {}", incomplete_listing(&repo)),
                _ => format!("model '{file}' not found in {repo} at commit {short}"),
            });
        };
        match expected {
            Some(e) if !e.eq_ignore_ascii_case(&hit.model.sha256) => Err(format!(
                "Hugging Face now reports a different checksum for '{file}' at commit {short} than this download started with; the download is refused."
            )),
            _ => Ok(hit.model),
        }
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
        return split_hf_ref(rest)
            .map(|(_repo, file, _commit)| local_file_name(&file))
            .ok_or_else(|| format!("malformed hf id: {id}"));
    }
    if let Some(rest) = id.strip_prefix("github:") {
        // "<owner>/<name>/<file>@<tag>": the file is one plain GGUF file name on every OS and the
        // tag one URL path segment, so the id never names a path outside the models dir.
        return rest
            .rsplit_once('@')
            .filter(|(_path, tag)| safe_segment(tag))
            .and_then(|(path, _tag)| path.rsplit_once('/'))
            .filter(|(repo, file)| valid_repo(repo) && plain_gguf_name(file) && safe_segment(file))
            .map(|(_repo, file)| file.to_string())
            .ok_or_else(|| format!("malformed github id: {id}"));
    }
    // `read_local_models` lists on-disk models as `local:<file>`. Accept exactly one plain
    // `.gguf` filename in the models dir — never a path, a hidden file, or a partial download.
    if let Some(file) = id.strip_prefix("local:") {
        return if plain_gguf_name(file) {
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

/// L5-WP03: split `"<owner>/<name>/<path.gguf>[@<commit>]"` into (repo, path, commit). Only a
/// 40-hex suffix is a commit; the path must be a `.gguf` (only weights are ever catalog ids) whose
/// file name is one plain name on every OS ([`plain_gguf_name`]).
fn split_hf_ref(rest: &str) -> Option<(String, String, Option<String>)> {
    let (body, commit) = match rest.rsplit_once('@') {
        Some((b, c)) if is_commit(c) => (b, Some(c.to_string())),
        _ => (rest, None),
    };
    let (repo, path) = split_hf_id(body)?;
    (valid_repo(&repo) && safe_path(&path) && plain_gguf_name(&local_file_name(&path)))
        .then_some((repo, path, commit))
}

/// A 40-hex lowercase git commit sha (what Hugging Face reports as a repo's `sha`).
fn is_commit(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// An `owner/name` Hugging Face repo id: two non-empty segments of `[A-Za-z0-9._-]`, neither `.`
/// nor `..`, so it can be placed in an API path without escaping anything.
fn valid_repo(repo: &str) -> bool {
    let ok = |seg: &str| {
        !seg.is_empty()
            && seg.len() <= 96
            && seg != "."
            && seg != ".."
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    matches!(repo.split_once('/'), Some((o, n)) if ok(o) && ok(n))
}

/// A repo file path that stays inside the repo and inside a URL path: non-empty segments, no
/// `.`/`..`, and no byte that would start a query or fragment or escape a segment.
fn safe_path(path: &str) -> bool {
    path.len() <= 1024
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
        && !path
            .bytes()
            .any(|b| b.is_ascii_control() || matches!(b, b'?' | b'#' | b'\\' | b'%' | b' '))
}

/// One plain `.gguf` file name, safe as a single path component on macOS, Linux and Windows: no
/// separator (`/`, `\`), no drive or stream colon, none of `<>"|*?`, no control byte, not hidden,
/// not a Windows device name (`NUL.gguf`, `CON .gguf`, `COM1.x.gguf`, `CONIN$.gguf` and the like),
/// at most 255 bytes.
fn plain_gguf_name(name: &str) -> bool {
    const DEVICES: [&str; 7] = ["con", "prn", "aux", "nul", "conin$", "conout$", "clock$"];
    // Windows matches a device on the part before the first dot, ignoring trailing spaces.
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end_matches([' ', '.'])
        .to_ascii_lowercase();
    // COM1-COM9 and LPT1-LPT9 (and the superscript forms); COM10 is an ordinary name.
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    };
    let device = DEVICES.contains(&stem.as_str()) || numbered("com") || numbered("lpt");
    !name.is_empty()
        && name.len() <= 255
        && name.ends_with(".gguf")
        && !name.starts_with('.')
        && !device
        && !name.bytes().any(|b| {
            b.is_ascii_control()
                || matches!(
                    b,
                    b'/' | b'\\' | b':' | b'<' | b'>' | b'"' | b'|' | b'*' | b'?'
                )
        })
}

/// One URL path segment (a release tag or asset name): non-empty, not `.`/`..`, and no byte that
/// would add a segment, start a query or fragment, escape, or split a catalog id (`@`).
fn safe_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg.len() <= 255
        && seg != "."
        && seg != ".."
        && !seg.bytes().any(|b| {
            b.is_ascii_control()
                || matches!(b, b'/' | b'\\' | b'?' | b'#' | b'%' | b' ' | b':' | b'@')
        })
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
    /// L5-WP03: the sha256 the download began with (absent in markers from before 0.6.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
}

pub(crate) fn marker_path(dir: &std::path::Path, file: &str) -> std::path::PathBuf {
    dir.join(format!("{file}.download.json"))
}

/// HUP-S0.3 — record which catalog id a `<file>.part` belongs to, so the download survives an app
/// restart (the in-memory UI state does not). The Models download writes the pinned form
/// (with the sha256 it began with); this one, without a sha, is what the tests write.
#[cfg(test)]
pub fn write_download_marker(
    dir: &std::path::Path,
    file: &str,
    id: &str,
    size_bytes: u64,
) -> Result<(), String> {
    save_marker(dir, file, id, size_bytes, None)
}

/// L5-WP03: the resume marker that also records the sha256 the download begins with, so a
/// resume at the same commit is refused if Hugging Face then reports another file
/// ([`expected_sha_for`]).
pub fn write_download_marker_pinned(
    dir: &std::path::Path,
    file: &str,
    id: &str,
    size_bytes: u64,
    sha256: Option<&str>,
) -> Result<(), String> {
    save_marker(dir, file, id, size_bytes, sha256)
}

fn save_marker(
    dir: &std::path::Path,
    file: &str,
    id: &str,
    size_bytes: u64,
    sha256: Option<&str>,
) -> Result<(), String> {
    let blob = serde_json::to_vec(&DownloadMarker {
        id: id.to_string(),
        size_bytes,
        sha256: sha256.map(str::to_string),
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(marker_path(dir, file), blob).map_err(|e| format!("write download marker: {e}"))
}

/// L5-WP03: the sha256 an unfinished download of `file` began with, when its marker is for the
/// same (pinned) catalog id. A resume is then refused if the commit now reports another file.
pub fn expected_sha_for(dir: &std::path::Path, file: &str, id: &str) -> Option<String> {
    let marker = std::fs::read(marker_path(dir, file))
        .ok()
        .and_then(|b| serde_json::from_slice::<DownloadMarker>(&b).ok())?;
    marker.sha256.filter(|_| marker.id == id)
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
) -> Result<Vec<CatalogHit>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || model_catalog_search_sync(source, query)).await
}

/// Blocking body of [`model_catalog_search`]; reached only through [`crate::blocking::off_main`].
pub fn model_catalog_search_sync(source: String, query: String) -> Result<Vec<CatalogHit>, String> {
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
        let models_dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("models");
        // L5-WP03: the id is re-resolved at its commit first; the sha256 a resumed download began
        // with (its marker) is compared under the file's download lock (`download_tracked`).
        let desc = resolve_by_id_expecting(&crate::oidc::UreqClient, &id, None, None)?;
        let url = desc
            .download_url()
            .ok_or_else(|| format!("model '{id}' is bundled and has no catalog download URL"))?;
        std::fs::create_dir_all(&models_dir).map_err(|e| e.to_string())?;
        // L5-WP04: the licence (read at the commit) and the free space are checked before any
        // byte is requested; a licence that needs acceptance refuses until the member accepts.
        let license = license_for(&crate::oidc::UreqClient, &desc)?;
        let commit = pinned_revision(&desc)?;
        model_license::require_accepted(&models_dir, &desc.repo, &commit, &license)?;
        model_license::disk_preflight(
            crate::model::disk_free(&models_dir),
            remaining_bytes(&models_dir, &desc),
        )?;
        crate::model_log::event(&format!(
            "catalog download {} at commit {}",
            desc.file,
            desc.revision.as_deref().unwrap_or("-")
        ));
        // HUP-S0.3b: a Hugging Face model downloads with the member's connected HF token (gated
        // and private repos). `hf_auth` attaches it to huggingface.co / hf.co hops ONLY, never to
        // the CDN a resolve redirects to. Other sources never get it.
        let hf_token = match desc.source {
            ModelSource::Hf => crate::hf_auth::connected_token(&app),
            _ => None,
        };
        // The pinned length: a `Content-Range` naming another total is refused before any byte.
        let transport = Box::new(
            crate::model::UreqModelTransport::new(url)
                .with_hf_token(hf_token)
                .with_expected_total(desc.size_bytes),
        );
        // Stream progress to the UI (a multi-GB GGUF is otherwise a silent minutes-long block that
        // reads as a stuck download). Emit only on a whole-percent change to avoid flooding.
        let emit_id = id.clone();
        let mut last_pct: i64 = -1;
        // The marker records the pinned id (`@<commit>`), so a resume stays at this commit.
        download_tracked(&models_dir, &desc.id, &desc, transport, |downloaded, total| {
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
    // L5-WP03: under the same lock, a partial begun against another sha256 for this id is refused
    // and kept as it is (never rewritten, never discarded).
    let mut refused: Option<String> = None;
    let done = mgr.download_and_verify(
        crate::model::ExistingFile::ResumeUnverified,
        || {
            // The refusal's own message is kept aside (`refused`) so it reaches the member as
            // written, not wrapped as an I/O error.
            refuse_changed_sha(models_dir, &local_file, id, &desc.sha256)
                .map_err(|msg| crate::model::ModelError::Io(refused.insert(msg).clone()))
                .and_then(|()| {
                    write_download_marker_pinned(
                        models_dir,
                        &local_file,
                        id,
                        desc.size_bytes,
                        Some(&desc.sha256)
                            .filter(|s| !s.is_empty())
                            .map(String::as_str),
                    )
                    .map_err(crate::model::ModelError::Io)
                })
        },
        on_progress,
    );
    if let Some(msg) = refused {
        return Err(msg);
    }
    done.map_err(|e| e.to_string())?;
    clear_download_marker(models_dir, &local_file);
    // An adapter or projector named like weights: its verified header says so. Its bytes and
    // status are removed, so it is never listed as a ready model (select refuses one too).
    let path = models_dir.join(&local_file);
    refuse_non_base(&path).map_err(|e| {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(models_dir.join(format!("{local_file}.status.json")));
        format!("{e}. The downloaded file was removed.")
    })
}

/// L5-WP03: refuse to continue `file`'s download for `id` when its marker records another sha256
/// than `sha256` (the source now reports another file). Runs under the file's download lock: the
/// old bytes belong to another file, so the partial, its sidecar and the marker are discarded
/// (never continued, never verified against the new sha) and the next attempt starts fresh.
fn refuse_changed_sha(
    dir: &std::path::Path,
    file: &str,
    id: &str,
    sha256: &str,
) -> Result<(), String> {
    match expected_sha_for(dir, file, id) {
        Some(prev) if !prev.eq_ignore_ascii_case(sha256) => {
            let _ = std::fs::remove_file(dir.join(format!("{file}.part")));
            crate::model::remove_part_meta(dir, file);
            // A stale download that was renamed to its final name but never verified goes too;
            // a verified file is never touched here.
            if !crate::model::is_file_ready(dir, file) {
                let _ = std::fs::remove_file(dir.join(file));
            }
            clear_download_marker(dir, file);
            Err(format!(
                "the source now reports a different checksum for '{file}' than this download started with, so nothing was continued and its partial bytes were discarded. Start the download again to fetch the file the source reports now."
            ))
        }
        _ => Ok(()),
    }
}

/// L5-WP03: a GGUF whose header says it is an adapter or a projector is never a base model. A
/// file whose header cannot be read is left to the serve path (it fails there, honestly).
pub(crate) fn refuse_non_base(path: &std::path::Path) -> Result<(), String> {
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let kind = crate::lanes::l5::gguf_meta::read(path).and_then(|m| m.general_type);
    match kind.as_deref() {
        Some("adapter") => Err(format!(
            "'{name}' is an adapter (its GGUF header says so), not a model: it cannot be the base model"
        )),
        Some("mmproj") => Err(format!(
            "'{name}' is a vision and audio projector (its GGUF header says so), not a model: it cannot be the base model"
        )),
        _ => Ok(()),
    }
}

/// L5-WP08m: an image or video model (or any GGUF with no tokenizer) is never served as the chat
/// model; the refusal names the file, what it is and what to do. The file is never deleted: a
/// verified download stays for an image runtime. A missing file or an unreadable header is left to
/// the readiness gate and the serve path.
pub(crate) fn refuse_non_chat(path: &std::path::Path) -> Result<(), String> {
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    crate::lanes::l5::chat_model::refusal(&name, crate::lanes::l5::gguf_meta::read(path).as_ref())
}

/// L5-WP04: what the download of a catalog id needs before a byte is requested: the licence at
/// its commit (and the sheet's single-use id when it needs acceptance), the gated-repo note
/// and the disk check. Read-only: the repo facts and tree, the acceptance record, free space.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadPreflight {
    pub id: String,
    pub repo: String,
    pub commit: String,
    pub file: String,
    pub size_bytes: u64,
    pub license: ModelLicense,
    pub license_key: String,
    /// The licence sheet's single-use id, present only when the licence needs the member's
    /// acceptance and it is not recorded yet.
    pub sheet_id: Option<String>,
    pub gated_note: Option<String>,
    pub free_bytes: Option<u64>,
    pub need_bytes: u64,
    /// The `DiskFull:` refusal when there is not enough free space.
    pub disk_error: Option<String>,
}

/// The licence of a resolved descriptor: an HF repo's card at the descriptor's commit; a source
/// with no card (a GitHub release) is unknown, so it needs acceptance.
fn license_for(http: &dyn HttpClient, desc: &ModelDescriptor) -> Result<ModelLicense, String> {
    match desc.source {
        ModelSource::Hf => {
            let facts = hf_repo(http, &desc.repo, desc.revision.as_deref(), None)?;
            Ok(model_license::license_of(Some(&facts.info)))
        }
        _ => Ok(model_license::license_of(None)),
    }
}

/// The commit (or release tag) an acceptance is bound to. Every resolved descriptor carries one;
/// one without it is refused, never bound to an empty commit that later revisions would share.
fn pinned_revision(desc: &ModelDescriptor) -> Result<String, String> {
    desc.revision
        .clone()
        .filter(|r| !r.is_empty())
        .ok_or_else(|| {
            format!(
                "'{}' has no pinned revision, so its licence cannot be checked",
                desc.file
            )
        })
}

/// The bytes still to download for `desc` (its size less a partial already on disk).
fn remaining_bytes(dir: &std::path::Path, desc: &ModelDescriptor) -> u64 {
    let part = dir.join(format!("{}.part", local_file_name(&desc.file)));
    let have = std::fs::metadata(part).map_or(0, |m| m.len());
    desc.size_bytes.saturating_sub(have)
}

/// L5-WP04: the preflight of `id` (see [`DownloadPreflight`]).
pub fn preflight(
    http: &dyn HttpClient,
    dir: &std::path::Path,
    id: &str,
    hf_connected: bool,
    free: Option<u64>,
    now_ms: u64,
) -> Result<DownloadPreflight, String> {
    let desc = resolve_by_id_expecting(http, id, None, None)?;
    let license = license_for(http, &desc)?;
    let commit = pinned_revision(&desc)?;
    let license_key = model_license::license_key(&license);
    let sheet_id = model_license::require_accepted(dir, &desc.repo, &commit, &license)
        .is_err()
        .then(|| model_license::offer(&desc.repo, &commit, &license_key, now_ms));
    let remaining = remaining_bytes(dir, &desc);
    Ok(DownloadPreflight {
        id: desc.id.clone(),
        gated_note: model_license::gated_note(&license, hf_connected),
        need_bytes: remaining.saturating_add(model_license::DISK_MARGIN_BYTES),
        disk_error: model_license::disk_preflight(free, remaining).err(),
        free_bytes: free,
        repo: desc.repo,
        commit,
        file: desc.file,
        size_bytes: desc.size_bytes,
        license,
        license_key,
        sheet_id,
    })
}

/// L5-WP04: **Command, model_catalog_preflight.** The Models screen calls it when the member
/// presses Download; the sheet shows the licence, the commit and the disk check from it.
/// Data source: the Hugging Face card at the id's commit, `models/licenses.json`, free disk space.
#[tauri::command]
pub async fn model_catalog_preflight(
    app: tauri::AppHandle,
    id: String,
) -> Result<DownloadPreflight, String> {
    crate::blocking::off_main(move || {
        use tauri::Manager;
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("models");
        let connected = crate::hf_auth::connected_token(&app).is_some();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        // `disk_free` reads the nearest existing ancestor, so a models dir not made yet still counts.
        let free = crate::model::disk_free(&dir);
        preflight(&crate::oidc::UreqClient, &dir, &id, connected, free, now_ms)
    })
    .await
}

/// L5-WP03: **Command, model_catalog_inspect.** Inspect a Hugging Face repo at `revision` (a
/// 40-hex commit) or its current commit: files with roles, the licence, the capability record,
/// custom code and warnings. Reads the repo facts and tree only (no token, no file download).
/// Data source: the Hugging Face API repo facts and tree at the commit (no token).
#[tauri::command]
pub async fn model_catalog_inspect(
    app: tauri::AppHandle,
    repo: String,
    revision: Option<String>,
) -> Result<RepoInspection, String> {
    crate::blocking::off_main(move || {
        let connected = crate::hf_auth::connected_token(&app).is_some();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        inspect(
            &crate::oidc::UreqClient,
            repo.trim(),
            revision.as_deref(),
            connected,
            now_ms,
        )
    })
    .await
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
    // L5-WP03: an adapter or projector is never served as the base model.
    refuse_non_base(&path)?;
    // L5-WP08m: nor is an image or video model (llama-server cannot load one).
    refuse_non_chat(&path)?;
    // L5-WP07: the target's own verified projector (bytes checked against its pin) starts with it.
    let projector = crate::lanes::l5::model_companion::launch_companion(
        &crate::lanes::l5::model_companion::companion_dir(&models_dir),
        &file,
    );
    let plan =
        crate::serve_plan::plan_or_unsized(crate::serve_plan::plan_for_model_with_projector(
            &app,
            &path,
            projector
                .as_deref()
                .and_then(|p| std::fs::metadata(p).ok())
                .map(|m| m.len()),
        ));
    // HUP-S9.4: switching the base while an adapter is loaded drops it (serve.rs), and it is then
    // no longer remembered for a restart either.
    let drops_adapter = crate::fl_rounds::base_switch_drops_adapter(
        serve.0.lora().as_deref(),
        &serve.0.current_model_path(),
        &path,
    );
    serve
        .0
        .select_model_with_projector(path, true, plan, projector)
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
