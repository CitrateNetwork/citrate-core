//! L6-WP08c: the app client for the signed MCP subregistry (the Citrate curated mirror of the
//! official MCP Registry).
//!
//! Data source (Rule 7): the document at [`SUBREGISTRY_URL`] and its detached minisign signature
//! at [`SUBREGISTRY_SIG_URL`] on the Citrate CDN, verified by
//! `citrate_components::mcp_subregistry` against the catalog key slot
//! (`PRODUCTION_CATALOG_PUBKEY`), with the anti-rollback record and the last good copy kept under
//! the Store root (`<app data>/store`).
//!
//! Order: the key first (an empty slot refuses before any network or disk access, with "Signed
//! catalog not available yet: signing key not issued"); then the document, read through a fetcher
//! capped at `MAX_SUBREGISTRY_BYTES` (at most one byte past the cap is read before the fetch
//! fails, and nothing reaches the verifier), and the signature, capped at [`MAX_SIG_BYTES`]; then
//! `verify_and_record` (size, signature under `citrate-mcp-subregistry-v1`, fields, freshness and
//! sequence, recorded on acceptance). The accepted bytes and signature are saved together as the
//! last good copy. When the fetch or the check fails, the saved copy is verified again from disk
//! against the same key and record, and shown with a notice that says why; with no good copy the
//! view is the pinned brand list and the refusal.
//!
//! Merge with the pinned list ([`BRAND_SERVERS`]): a pinned row is replaced only by a signed
//! `verified_brand` record for the same registry name ([`PINNED_REGISTRY_NAMES`]) whose review date
//! is newer than the row's check date, and that names no endpoint of another pinned row. A signed
//! entry that is not newer is dropped, and so is an entry with no pinned name that points at an
//! endpoint the list already names (a pinned row, an override or an earlier entry): nothing can
//! shadow a pinned row.
//!
//! Rule 3: nothing here holds a private key or signs.
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read as _, Write as _};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use citrate_components::error::ComponentError;
use citrate_components::fetch::{Fetcher, HttpsFetcher};
use citrate_components::key::TrustRoot;
use citrate_components::mcp_subregistry::{
    load_seen, verify_and_record, verify_subregistry, ServerEntry, SubregistryError, Trust,
    VerifiedSubregistry, MAX_SUBREGISTRY_BYTES,
};
use serde::{Deserialize, Serialize};

use super::brand::{BrandServer, BRAND_SERVERS};
use super::{normalize_url, CatalogRefusal, McpCatalogEntry, TrustBadge};

/// Where the owner publishes the signed subregistry (CDN, beside the Store catalog).
pub(crate) const SUBREGISTRY_URL: &str =
    "https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/store/v1/mcp-subregistry.json";
pub(crate) const SUBREGISTRY_SIG_URL: &str =
    "https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/store/v1/mcp-subregistry.json.minisig";
/// A minisign signature is a few hundred bytes.
pub(crate) const MAX_SIG_BYTES: u64 = 4096;
/// The last good copy: the document and its signature in one file, so they never mismatch.
pub(crate) const CACHE_FILE: &str = "mcp-subregistry.cache.json";
/// The anti-rollback record (`citrate_components::mcp_subregistry::record_seen`).
pub(crate) const SEEN_FILE: &str = "mcp-subregistry.seen.json";
/// The saved copy holds the document as a JSON string, which can at most double its size here
/// (the verifier refuses control characters in text), plus the signature.
const MAX_CACHE_BYTES: u64 = 2 * MAX_SUBREGISTRY_BYTES as u64 + 2 * MAX_SIG_BYTES;

/// The official registry, for the source link of an entry that has no pinned row.
const REGISTRY_SEARCH: &str = "https://registry.modelcontextprotocol.io/v0.1/servers?search=";

/// The official registry name of each pinned brand row that is listed there (the same names as
/// `tools/mcp-mirror/curation.json`). Rows absent here (Cloudflare API, Cloudflare Agents SDK docs, Sentry) are not in the
/// official registry, so no signed record can replace them.
pub(crate) const PINNED_REGISTRY_NAMES: &[(&str, &str)] = &[
    ("notion", "com.notion/mcp"),
    ("linear", "app.linear/linear"),
    ("vercel", "com.vercel/vercel-mcp"),
    ("atlassian", "com.atlassian/atlassian-mcp-server"),
    ("huggingface", "co.huggingface/hf-mcp-server"),
    ("stripe", "com.stripe/mcp"),
    ("cloudflare-bindings", "com.cloudflare.mcp/mcp"),
    ("cloudflare-observability", "com.cloudflare.mcp/mcp"),
    ("cloudflare-docs", "com.cloudflare.mcp/mcp"),
    ("cloudflare-containers", "com.cloudflare.mcp/mcp"),
    ("cloudflare-browser", "com.cloudflare.mcp/mcp"),
    ("cloudflare-dex", "com.cloudflare.mcp/mcp"),
    ("cloudflare-casb", "com.cloudflare.mcp/mcp"),
    ("supabase", "com.supabase/mcp"),
    ("neon", "com.neon/mcp"),
];

/// The production fetcher: https only, and bounds sized for a 2 MiB document rather than the
/// component default of 30 minutes.
pub(crate) fn catalog_fetcher() -> HttpsFetcher {
    HttpsFetcher {
        connect_timeout: Duration::from_secs(15),
        response_timeout: Duration::from_secs(30),
        body_timeout: Duration::from_secs(60),
    }
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// One fetch, check and save at a time in this process (the app runs a single instance).
static SUBREGISTRY_LOCK: Mutex<()> = Mutex::new(());

/// The signed section of the catalog.
#[derive(Debug)]
pub(crate) enum Signed {
    /// No verified document: the view is the pinned list and this refusal.
    Refused(CatalogRefusal),
    /// A verified document. `notice` says when it is the saved copy, or could not be saved.
    Verified {
        doc: VerifiedSubregistry,
        notice: Option<String>,
    },
}

/// The refusal the view shows for a verifier error. `code` is `no_key`, `bad_key`,
/// `signature_failed`, `too_large`, `invalid`, `expired`, `rollback` or `state`.
pub(crate) fn refusal_of(e: &SubregistryError) -> CatalogRefusal {
    use SubregistryError::*;
    let code = match e {
        KeyNotIssued => "no_key",
        BadKey(_) => "bad_key",
        SignatureInvalid(_) | WrongPurpose => "signature_failed",
        TooLarge { .. } => "too_large",
        Malformed(_) => "invalid",
        Expired | NotYetValid => "expired",
        Rollback { .. } => "rollback",
        State(_) => "state",
    };
    let message = match e {
        // The exact text the Marketplace shows before the key ceremony.
        KeyNotIssued => super::NO_KEY_MESSAGE.to_string(),
        other => format!("Signed catalog not available: {other}"),
    };
    CatalogRefusal {
        code: code.to_string(),
        message,
    }
}

fn fetch_refusal(what: &str, e: &ComponentError) -> CatalogRefusal {
    let code = match e {
        ComponentError::ArtifactTooLarge { .. } => "too_large",
        _ => "fetch_failed",
    };
    CatalogRefusal {
        code: code.to_string(),
        message: format!("Signed catalog not fetched: the {what} could not be downloaded ({e})"),
    }
}

pub(crate) fn state_refusal(e: impl std::fmt::Display) -> CatalogRefusal {
    CatalogRefusal {
        code: "state".to_string(),
        message: format!("Signed catalog not available: {e}"),
    }
}

fn fetch_capped(
    f: &dyn Fetcher,
    url: &str,
    max: u64,
    what: &str,
) -> Result<Vec<u8>, CatalogRefusal> {
    let mut buf = Vec::new();
    f.fetch(url, max, &mut buf)
        .map_err(|e| fetch_refusal(what, &e))?;
    // A fetcher must stop at the cap; one that does not is refused here, before the verifier.
    if buf.len() as u64 > max {
        return Err(fetch_refusal(
            what,
            &ComponentError::ArtifactTooLarge { limit: max },
        ));
    }
    Ok(buf)
}

/// The saved copy: the exact signed bytes (valid UTF-8, since they parsed as JSON) and the
/// signature text.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedCopy {
    document: String,
    signature: String,
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

fn save_copy(dir: &Path, bytes: &[u8], sig: &str) -> Result<(), String> {
    let document = String::from_utf8(bytes.to_vec()).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec(&SavedCopy {
        document,
        signature: sig.to_string(),
    })
    .map_err(|e| e.to_string())?;
    write_synced(&dir.join(CACHE_FILE), &json).map_err(|e| e.to_string())
}

/// Fetch, verify, record, then save the copy.
fn fetch_verified(
    dir: &Path,
    key: &TrustRoot,
    fetcher: &dyn Fetcher,
    now: u64,
) -> Result<(VerifiedSubregistry, Option<String>), CatalogRefusal> {
    let bytes = fetch_capped(
        fetcher,
        SUBREGISTRY_URL,
        MAX_SUBREGISTRY_BYTES as u64,
        "document",
    )?;
    let sig_bytes = fetch_capped(fetcher, SUBREGISTRY_SIG_URL, MAX_SIG_BYTES, "signature")?;
    let sig = String::from_utf8(sig_bytes).map_err(|_| CatalogRefusal {
        code: "signature_failed".to_string(),
        message: "Signed catalog not available: the signature is not text".to_string(),
    })?;
    std::fs::create_dir_all(dir).map_err(state_refusal)?;
    let doc = verify_and_record(&bytes, &sig, key, &dir.join(SEEN_FILE), now)
        .map_err(|e| refusal_of(&e))?;
    let notice = save_copy(dir, &bytes, &sig)
        .err()
        .map(|e| format!("The signed catalog could not be saved for offline use: {e}"));
    Ok((doc, notice))
}

/// The saved copy, verified again (key, signature, fields, freshness, and the record). `Ok(None)`
/// when there is no copy.
fn saved_verified(
    dir: &Path,
    key: &TrustRoot,
    now: u64,
) -> Result<Option<VerifiedSubregistry>, CatalogRefusal> {
    let path = dir.join(CACHE_FILE);
    let file = match std::fs::File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(state_refusal(format!("the saved copy: {e}"))),
    };
    let mut raw = Vec::new();
    file.take(MAX_CACHE_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|e| state_refusal(format!("the saved copy: {e}")))?;
    if raw.len() as u64 > MAX_CACHE_BYTES {
        return Err(state_refusal("the saved copy is too large"));
    }
    let copy: SavedCopy =
        serde_json::from_slice(&raw).map_err(|_| state_refusal("the saved copy is damaged"))?;
    // The record is written before the copy, so a copy without a record means the record was
    // removed: without it there is no rollback check, so the copy is not shown.
    let seen = load_seen(&dir.join(SEEN_FILE))
        .map_err(|e| refusal_of(&e))?
        .ok_or_else(|| state_refusal("the record of the last accepted catalog is missing"))?;
    verify_subregistry(
        copy.document.as_bytes(),
        &copy.signature,
        key,
        Some(&seen),
        now,
    )
    .map(Some)
    .map_err(|e| refusal_of(&e))
}

/// The signed section for the Store root `dir`. With the key slot empty it refuses before any
/// network or disk access.
pub(crate) fn load(
    dir: &Path,
    key: &Result<TrustRoot, SubregistryError>,
    fetcher: &dyn Fetcher,
    now: u64,
) -> Signed {
    let key = match key {
        Ok(k) => k,
        Err(e) => return Signed::Refused(refusal_of(e)),
    };
    let _guard = SUBREGISTRY_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let fresh = match fetch_verified(dir, key, fetcher, now) {
        Ok((doc, notice)) => return Signed::Verified { doc, notice },
        Err(r) => r,
    };
    match saved_verified(dir, key, now) {
        Ok(Some(doc)) => {
            let notice = format!(
                "Showing the signed catalog saved on this computer (sequence {}). {}",
                doc.document().sequence,
                fresh.message
            );
            Signed::Verified {
                doc,
                notice: Some(notice),
            }
        }
        // No good copy: the refusal of the fresh document is the honest reason.
        Ok(None) => Signed::Refused(fresh),
        Err(saved) => Signed::Refused(CatalogRefusal {
            code: fresh.code,
            message: format!(
                "{} The saved copy was not used: {}",
                fresh.message, saved.message
            ),
        }),
    }
}

// ---------------------------------------------------------------------------
// Merge with the pinned brand list
// ---------------------------------------------------------------------------

fn registry_name_of(brand_id: &str) -> Option<&'static str> {
    PINNED_REGISTRY_NAMES
        .iter()
        .find(|(id, _)| *id == brand_id)
        .map(|(_, name)| *name)
}

fn pinned_entry(s: &BrandServer, installed: &Result<BTreeSet<String>, String>) -> McpCatalogEntry {
    McpCatalogEntry {
        entry_id: format!("brand:{}", s.id),
        name: s.name.to_string(),
        summary: s.summary.to_string(),
        publisher: s.publisher.to_string(),
        trust: TrustBadge::VerifiedBrand,
        remote_url: Some(s.url.to_string()),
        packages: Vec::new(),
        auth: s.auth.as_str().to_string(),
        installed: installed
            .as_ref()
            .ok()
            .map(|urls| urls.contains(&normalize_url(s.url))),
        reviewed_at: Some(s.checked.to_string()),
        source_url: s.source.to_string(),
        registration: s.client.as_str().to_string(),
        write_tools_default: s.write_tools_default,
    }
}

/// The pinned rows, each as the view shows it.
pub(crate) fn pinned_entries(installed: &Result<BTreeSet<String>, String>) -> Vec<McpCatalogEntry> {
    BRAND_SERVERS
        .iter()
        .map(|s| pinned_entry(s, installed))
        .collect()
}

/// The rows of one signed entry: one per remote, and one for its packages. A row whose endpoint a
/// pinned row of `group` also names keeps that row's sign-in facts; any other row says `unknown`
/// (the signed record does not carry them; L6-WP06 discovers them).
fn signed_rows(
    e: &ServerEntry,
    group: &[&BrandServer],
    installed: &Result<BTreeSet<String>, String>,
) -> Vec<McpCatalogEntry> {
    let curation = &e.meta.curation;
    let trust = match curation.trust {
        Trust::VerifiedBrand => TrustBadge::VerifiedBrand,
        Trust::Curated => TrustBadge::Curated,
    };
    let publisher = group
        .first()
        .map(|b| b.publisher.to_string())
        .unwrap_or_else(|| e.name.split('/').next().unwrap_or(&e.name).to_string());
    let source = group
        .first()
        .map(|b| b.source.to_string())
        .unwrap_or_else(|| format!("{REGISTRY_SEARCH}{}", e.name));
    // One row per endpoint: two spellings of one URL (a trailing `/`, a default port) are one row.
    let mut seen_urls = BTreeSet::new();
    let remotes: Vec<_> = e
        .remotes
        .iter()
        .filter(|r| seen_urls.insert(normalize_url(&r.url)))
        .collect();
    let several = remotes.len() + usize::from(!e.packages.is_empty()) > 1;
    let row = |id: String, url: Option<String>, packages, auth: String, reg: String| {
        McpCatalogEntry {
            entry_id: id,
            name: e.title.clone(),
            summary: e.description.clone(),
            publisher: publisher.clone(),
            trust,
            installed: match &url {
                Some(u) => installed
                    .as_ref()
                    .ok()
                    .map(|s| s.contains(&normalize_url(u))),
                // A package server is not matched by URL, so whether it is saved is unknown.
                None => None,
            },
            remote_url: url,
            packages,
            auth,
            reviewed_at: Some(curation.reviewed_at.clone()),
            source_url: source.clone(),
            registration: reg,
            write_tools_default: false,
        }
    };
    let mut rows = Vec::new();
    for r in remotes {
        let url = normalize_url(&r.url);
        let pinned = group.iter().find(|b| normalize_url(b.url) == url);
        let (auth, reg) = match pinned {
            Some(b) => (b.auth.as_str().to_string(), b.client.as_str().to_string()),
            None => ("unknown".to_string(), "unknown".to_string()),
        };
        let id = if several {
            format!("registry:{}@{url}", e.name)
        } else {
            format!("registry:{}", e.name)
        };
        rows.push(row(id, Some(r.url.clone()), Vec::new(), auth, reg));
    }
    if !e.packages.is_empty() {
        let packages = e
            .packages
            .iter()
            .filter_map(|p| serde_json::to_value(p).ok())
            .collect();
        let id = if several {
            format!("registry:{}#packages", e.name)
        } else {
            format!("registry:{}", e.name)
        };
        rows.push(row(
            id,
            None,
            packages,
            "none".to_string(),
            "none".to_string(),
        ));
    }
    rows
}

/// The catalog rows for a verified document merged with the pinned list (rules in the module
/// docs). Pinned rows keep their order; added entries follow in document order.
pub(crate) fn merged_entries(
    doc: &VerifiedSubregistry,
    installed: &Result<BTreeSet<String>, String>,
) -> Vec<McpCatalogEntry> {
    let mut groups: BTreeMap<&str, Vec<&BrandServer>> = BTreeMap::new();
    for b in BRAND_SERVERS {
        if let Some(name) = registry_name_of(b.id) {
            groups.entry(name).or_default().push(b);
        }
    }
    let urls_of = |e: &ServerEntry| -> Vec<String> {
        e.remotes.iter().map(|r| normalize_url(&r.url)).collect()
    };
    // Registry name -> the signed entry that replaces its pinned rows. An override may move its
    // own brand's endpoints, never onto an endpoint another pinned row names.
    let mut overrides: BTreeMap<&str, &ServerEntry> = BTreeMap::new();
    let mut override_urls: BTreeSet<String> = BTreeSet::new();
    let mut unnamed: Vec<&ServerEntry> = Vec::new();
    for e in &doc.document().servers {
        match groups.get_key_value(e.name.as_str()) {
            Some((name, group)) => {
                let c = &e.meta.curation;
                // Dates are YYYY-MM-DD (checked by the verifier), so text order is date order.
                let newer = group.iter().all(|b| c.reviewed_at.as_str() > b.checked);
                let others: BTreeSet<String> = BRAND_SERVERS
                    .iter()
                    .filter(|b| !group.iter().any(|g| g.id == b.id))
                    .map(|b| normalize_url(b.url))
                    .collect();
                let urls = urls_of(e);
                let foreign = urls
                    .iter()
                    .any(|u| others.contains(u) || override_urls.contains(u));
                if c.trust == Trust::VerifiedBrand && newer && !foreign {
                    override_urls.extend(urls);
                    overrides.insert(name, e);
                }
            }
            None => unnamed.push(e),
        }
    }
    // The endpoints the merged list already names: every pinned row, every override, and each
    // entry added before. An entry with no pinned name at one of them is dropped, so it never
    // shadows a brand row or an earlier entry.
    let mut taken: BTreeSet<String> = BRAND_SERVERS.iter().map(|b| normalize_url(b.url)).collect();
    taken.extend(override_urls);
    let mut added: Vec<&ServerEntry> = Vec::new();
    for e in unnamed {
        let urls = urls_of(e);
        if !urls.iter().any(|u| taken.contains(u)) {
            taken.extend(urls);
            added.push(e);
        }
    }
    let mut out = Vec::new();
    let mut emitted: BTreeSet<&str> = BTreeSet::new();
    for b in BRAND_SERVERS {
        let replaced = registry_name_of(b.id).and_then(|n| overrides.get_key_value(n));
        match replaced {
            Some((name, e)) => {
                // The whole group is replaced once, where its first pinned row stood.
                if emitted.insert(name) {
                    let group = groups.get(name).map(Vec::as_slice).unwrap_or(&[]);
                    out.extend(signed_rows(e, group, installed));
                }
            }
            None => out.push(pinned_entry(b, installed)),
        }
    }
    for e in added {
        out.extend(signed_rows(e, &[], installed));
    }
    out
}
