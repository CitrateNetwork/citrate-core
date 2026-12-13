//! L6-WP07: the Marketplace MCP catalog view (`mcp_catalog_list`).
//!
//! Data source (Rule 7): the verified brand servers compiled into the app ([`brand`]), the
//! catalog key slot (`citrate_components::catalog::PRODUCTION_CATALOG_PUBKEY`, shared with the
//! signed subregistry), the signed subregistry on the Citrate CDN ([`subregistry`], L6-WP08c,
//! with its last good copy and anti-rollback record under the Store root), and the member's saved
//! MCP servers (the `mcp-servers.json` registry, read only by [`saved_endpoint_urls`]) for the
//! installed flag.
//!
//! The key slot is empty until the owner's key ceremony, so the view is the pinned list with
//! `signed: false` and the refusal "Signed catalog not available yet: signing key not issued",
//! reached before any network or disk access. With a key, `signed` is true only for a document
//! that verified ([`subregistry::load`]).

pub(crate) mod brand;
#[cfg(test)]
mod brand_tests;
#[cfg(test)]
mod catalog_tests;
// L6-WP10: install from the Marketplace (saved turned off; the MCP review then applies).
pub(crate) mod install;
#[cfg(test)]
mod install_tests;
// L6-WP09: "Search all" over the official MCP Registry, badged against this catalog.
pub(crate) mod search;
#[cfg(test)]
mod search_tests;
pub(crate) mod subregistry;
#[cfg(test)]
mod subregistry_tests;

use std::collections::BTreeSet;
use std::path::Path;

#[cfg(test)]
use citrate_components::catalog::CatalogError;
#[cfg(test)]
use citrate_components::key::TrustRoot;
use citrate_components::mcp_subregistry::subregistry_trust_root;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use subregistry::Signed;

/// What the signed section says while the catalog key slot is empty.
pub(crate) const NO_KEY_MESSAGE: &str = "Signed catalog not available yet: signing key not issued";

/// The trust badge on an entry: the pinned brand list and signed `verified_brand` records are
/// `verified_brand`; signed `curated` records are `curated`; a registry search result that is in
/// neither is `registry_unreviewed` ([`search`]); a saved server no pinned row names is
/// `member_added` (`connectors_list`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TrustBadge {
    VerifiedBrand,
    Curated,
    RegistryUnreviewed,
    /// A server the member saved whose URL no pinned row names (`connectors_list`).
    MemberAdded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpCatalogEntry {
    pub(crate) entry_id: String,
    pub(crate) name: String,
    pub(crate) summary: String,
    pub(crate) publisher: String,
    pub(crate) trust: TrustBadge,
    pub(crate) remote_url: Option<String>,
    /// `{ registryType, identifier, version }` records: empty for remote rows, set on the one
    /// package row of a signed entry that lists packages.
    pub(crate) packages: Vec<serde_json::Value>,
    /// `oauth` or `none`; `unknown` on a signed row whose endpoint no pinned row names (the signed
    /// record does not say; L6-WP06 discovers it).
    pub(crate) auth: String,
    /// A saved user server points at this entry's URL. `None` when it cannot be told: the saved
    /// servers could not be read ([`McpCatalogView::installed_unavailable`] says why), or the row
    /// is a package row (saved servers are matched by URL).
    pub(crate) installed: Option<bool>,
    /// The date a person checked the entry.
    pub(crate) reviewed_at: Option<String>,
    /// The publisher's own page for the server.
    pub(crate) source_url: String,
    /// `cimd`, `cimd_then_dcr`, `dcr`, `relay` or `none`; `unknown` as for `auth`.
    pub(crate) registration: String,
    pub(crate) write_tools_default: bool,
}

/// Why the signed section is not shown. `code` is one of [`subregistry::refusal_of`]'s, or
/// `fetch_failed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CatalogRefusal {
    pub(crate) code: String,
    pub(crate) message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpCatalogView {
    /// `pinned` (the brand list compiled in) or `subregistry` (a verified signed document merged
    /// with the pinned list).
    pub(crate) source: String,
    pub(crate) signed: bool,
    pub(crate) refused: Option<CatalogRefusal>,
    /// The sequence of the verified document; `None` when nothing is signed.
    pub(crate) sequence: Option<u64>,
    /// Shown beside a signed view: it is the copy saved on this computer, and why.
    pub(crate) notice: Option<String>,
    /// Why the installed flags are unknown (the saved servers could not be read); `None` when
    /// they were read.
    pub(crate) installed_unavailable: Option<String>,
    pub(crate) entries: Vec<McpCatalogEntry>,
}

/// The URL form used to match a saved server against a pinned entry. An `https` URL is parsed:
/// the host is lowercased, the default port (443) and any user info are dropped, one trailing `/`
/// of the path is dropped, and the path (its case kept) and query stay, so a different port, path
/// or query is a different endpoint. Anything else (not `https`, or unparsable) is kept as given,
/// trimmed, and so never equals a pinned entry.
pub(crate) fn normalize_url(raw: &str) -> String {
    let raw = raw.trim();
    let parsed = match url::Url::parse(raw) {
        Ok(u) if u.scheme() == "https" => u,
        _ => return raw.to_string(),
    };
    let Some(host) = parsed.host_str() else {
        return raw.to_string();
    };
    // `Url` already drops a port equal to the scheme's default.
    let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    let path = parsed.path();
    let path = path.strip_suffix('/').unwrap_or(path);
    let query = parsed.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("https://{host}{port}{path}{query}")
}

/// Only the field the installed flag needs; every other field of a saved entry (including the
/// plain-text `env` an older version stored) is skipped, not kept in memory.
#[derive(Deserialize)]
struct SavedUrls {
    #[serde(default)]
    servers: Vec<SavedUrl>,
}

#[derive(Deserialize)]
struct SavedUrl {
    #[serde(default)]
    url: Option<String>,
}

/// The normalized URLs of the member's saved servers, read from `<dir>/mcp-servers.json` without
/// changing anything: no migration, no keychain, no rewrite, no removal of the old allowlist
/// (those stay with `McpStore::load`). A missing file is an empty set; an unreadable or damaged
/// file is an error, never silently empty.
pub(crate) fn saved_endpoint_urls(dir: &Path) -> Result<BTreeSet<String>, String> {
    let text = match std::fs::read_to_string(dir.join(crate::mcp_servers::REGISTRY_FILE)) {
        Ok(t) => Zeroizing::new(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(e) => {
            return Err(format!(
                "Installed status unknown: the MCP server list could not be read ({})",
                e.kind()
            ))
        }
    };
    let saved: SavedUrls = serde_json::from_str(&text).map_err(|_| {
        "Installed status unknown: the MCP server list could not be read (file is damaged)"
            .to_string()
    })?;
    Ok(saved
        .servers
        .iter()
        .filter_map(|s| s.url.as_deref())
        .map(normalize_url)
        .collect())
}

/// The refusal for a key slot result alone (no document): the views the pinned tests pin.
#[cfg(test)]
fn refusal(key: &Result<TrustRoot, CatalogError>) -> CatalogRefusal {
    let (code, message) = match key {
        Err(CatalogError::KeyNotIssued) => ("no_key", NO_KEY_MESSAGE.to_string()),
        Err(e) => ("bad_key", format!("Signed catalog not available: {e}")),
        Ok(_) => (
            "not_fetched",
            "Signed catalog not fetched: this version lists the verified brand servers only"
                .to_string(),
        ),
    };
    CatalogRefusal {
        code: code.to_string(),
        message,
    }
}

/// The view for a key slot result with no document fetched: the pinned list and the refusal.
#[cfg(test)]
pub(crate) fn catalog_view(
    key: &Result<TrustRoot, CatalogError>,
    installed_urls: &Result<BTreeSet<String>, String>,
) -> McpCatalogView {
    view_of(Signed::Refused(refusal(key)), installed_urls)
}

/// The catalog view for the signed section and the saved servers' normalized URLs. A refused
/// section is the pinned list and the refusal; a verified one is merged with the pinned list. A
/// failed saved-server lookup leaves the entries and the key status as they are and marks every
/// installed flag unknown.
pub(crate) fn view_of(
    signed: Signed,
    installed_urls: &Result<BTreeSet<String>, String>,
) -> McpCatalogView {
    let installed_unavailable = installed_urls.as_ref().err().cloned();
    match signed {
        Signed::Refused(r) => McpCatalogView {
            source: "pinned".to_string(),
            signed: false,
            refused: Some(r),
            sequence: None,
            notice: None,
            installed_unavailable,
            entries: subregistry::pinned_entries(installed_urls),
        },
        Signed::Verified { doc, notice } => McpCatalogView {
            source: "subregistry".to_string(),
            signed: true,
            refused: None,
            sequence: Some(doc.document().sequence),
            notice,
            installed_unavailable,
            entries: subregistry::merged_entries(&doc, installed_urls),
        },
    }
}

/// **mcp_catalog_list**: the Marketplace MCP catalog. With the key slot empty it reads no
/// network and writes nothing: the pinned brand list and the "signing key not issued" refusal.
/// With a key it fetches and verifies the signed subregistry (falling back to the verified copy
/// saved under the Store root), and records an accepted document. It always returns at least the
/// pinned list: a saved-server lookup that fails only makes `installed` unknown.
#[tauri::command]
pub(crate) async fn mcp_catalog_list(app: tauri::AppHandle) -> Result<McpCatalogView, String> {
    let installed = saved_urls_for(&app).await;
    Ok(catalog_view_for(&app, &installed).await)
}

/// The saved servers' normalized URLs for the app ([`saved_endpoint_urls`] off the main thread).
pub(crate) async fn saved_urls_for(app: &tauri::AppHandle) -> Result<BTreeSet<String>, String> {
    match crate::mcp_servers::hermes_dir(app) {
        Ok(dir) => match crate::blocking::off_main(move || Ok(saved_endpoint_urls(&dir))).await {
            Ok(lookup) => lookup,
            Err(e) => Err(format!("Installed status unknown: {e}")),
        },
        Err(e) => Err(format!("Installed status unknown: {e}")),
    }
}

/// The catalog view `mcp_catalog_list` answers, for `installed` (shared with the registry search,
/// which badges its results against it).
pub(crate) async fn catalog_view_for(
    app: &tauri::AppHandle,
    installed: &Result<BTreeSet<String>, String>,
) -> McpCatalogView {
    let signed = match subregistry_trust_root() {
        // Refused before the Store root is resolved or anything is fetched.
        Err(e) => Signed::Refused(subregistry::refusal_of(&e)),
        Ok(root_key) => {
            let key = Ok(root_key);
            let fetched = match crate::store_catalog::store_root(app) {
                Ok(dir) => {
                    crate::blocking::off_main(move || {
                        Ok(subregistry::load(
                            &dir,
                            &key,
                            &subregistry::catalog_fetcher(),
                            subregistry::now_secs(),
                        ))
                    })
                    .await
                }
                Err(e) => Err(e),
            };
            fetched.unwrap_or_else(|e| Signed::Refused(subregistry::state_refusal(e)))
        }
    };
    view_of(signed, installed)
}
