//! L6-WP09: "Search all" over the official MCP Registry (`mcp_registry_search`).
//!
//! Data source (Rule 7): the live registry listing
//! `GET https://registry.modelcontextprotocol.io/v0.1/servers?search=<q>&cursor=<c>&limit=20` (the
//! API version pinned in the path), fetched through the hardened MCP client
//! ([`crate::connections::mcp_auth::http`]: https only, no redirect, public addresses only, one
//! 10 s deadline, 64 KiB body); the badges come from the Marketplace catalog view
//! (`mcp_catalog_list`: the pinned brand list and the verified signed subregistry); the installed
//! flag from the member's saved MCP servers.
//!
//! A result is `verified_brand` or `curated` only when the same endpoint URL (or, for a package
//! row, the same registry name and exact package pin) is in that catalog; everything else is
//! `registry_unreviewed`. Search lists; it never installs, saves or runs anything (install is
//! L6-WP10, through the existing review step).

use std::collections::BTreeSet;

use serde::Serialize;

use super::{normalize_url, McpCatalogEntry, TrustBadge};
use crate::connections::mcp_auth::http::{self, McpHttp, Request};
use crate::connections::mcp_auth::McpAuthError;

/// The registry listing endpoint, API version pinned.
pub(crate) const REGISTRY_SERVERS: &str = "https://registry.modelcontextprotocol.io/v0.1/servers";
/// The `source` every search view names.
pub(crate) const SOURCE: &str = "registry.modelcontextprotocol.io";
/// Longest query accepted, in characters.
pub(crate) const MAX_QUERY_CHARS: usize = 128;
/// Longest cursor accepted (the registry's own opaque value), in characters.
pub(crate) const MAX_CURSOR_CHARS: usize = 512;
/// Servers asked for per page; keeps a page inside the client's 64 KiB body cap.
pub(crate) const PAGE_LIMIT: u32 = 20;
/// Most rows one page can yield (a server can give a row per remote and one for its packages).
pub(crate) const MAX_ROWS: usize = 60;
/// Longest name or summary kept from the registry, in characters.
pub(crate) const MAX_TEXT_CHARS: usize = 300;

const UNREACHABLE: &str = "Search unavailable: the official MCP Registry could not be reached";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RegistrySearchView {
    pub(crate) entries: Vec<McpCatalogEntry>,
    pub(crate) next_cursor: Option<String>,
    pub(crate) source: &'static str,
}

fn bounded(s: &str, what: &str, max: usize) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err(format!("Type something to search for ({what} is empty)"));
    }
    if s.chars().count() > max {
        return Err(format!("The {what} is longer than {max} characters"));
    }
    if s.chars().any(char::is_control) {
        return Err(format!("The {what} has a control character"));
    }
    Ok(s.to_string())
}

/// The listing URL for `q` and `cursor`, every value form-encoded by the URL builder.
pub(crate) fn search_url(q: &str, cursor: Option<&str>) -> Result<url::Url, String> {
    let q = bounded(q, "search", MAX_QUERY_CHARS)?;
    let cursor = cursor
        .map(|c| bounded(c, "cursor", MAX_CURSOR_CHARS))
        .transpose()?;
    let mut u = url::Url::parse(REGISTRY_SERVERS).map_err(|_| UNREACHABLE.to_string())?;
    {
        let mut pairs = u.query_pairs_mut();
        pairs.append_pair("search", &q);
        pairs.append_pair("limit", &PAGE_LIMIT.to_string());
        if let Some(c) = &cursor {
            pairs.append_pair("cursor", c);
        }
    }
    Ok(u)
}

fn error_text(e: &McpAuthError) -> String {
    match e {
        McpAuthError::TooLarge => {
            "Search unavailable: the registry's answer was larger than Core accepts".to_string()
        }
        McpAuthError::Timeout => {
            "Search unavailable: the official MCP Registry did not answer in time".to_string()
        }
        _ => UNREACHABLE.to_string(),
    }
}

fn cut(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT_CHARS)
        .collect()
}

fn str_at<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(serde_json::Value::as_str)
}

/// The badge, review date and auth of a remote row: those of the catalog entry with the same
/// endpoint.
fn remote_match<'a>(catalog: &'a [McpCatalogEntry], url: &str) -> Option<&'a McpCatalogEntry> {
    let url = normalize_url(url);
    catalog
        .iter()
        .find(|e| e.remote_url.as_deref().map(normalize_url).as_deref() == Some(url.as_str()))
}

fn pin(p: &serde_json::Value) -> Option<(String, String, String)> {
    Some((
        str_at(p, "registryType")?.to_string(),
        str_at(p, "identifier")?.to_string(),
        str_at(p, "version")?.to_string(),
    ))
}

/// The catalog entry that reviewed this server's packages: the same registry name and every
/// package pin the same.
fn package_match<'a>(
    catalog: &'a [McpCatalogEntry],
    name: &str,
    packages: &[serde_json::Value],
) -> Option<&'a McpCatalogEntry> {
    let want: BTreeSet<_> = packages.iter().filter_map(pin).collect();
    catalog.iter().find(|e| {
        let id = e.entry_id.strip_prefix("registry:").unwrap_or("");
        let id = id.strip_suffix("#packages").unwrap_or(id);
        id == name
            && !e.packages.is_empty()
            && e.packages.iter().filter_map(pin).collect::<BTreeSet<_>>() == want
    })
}

/// The rows of one registry page, badged against `catalog`, and its next cursor.
pub(crate) fn rows_of(
    body: &str,
    catalog: &[McpCatalogEntry],
    installed: &Result<BTreeSet<String>, String>,
) -> Result<(Vec<McpCatalogEntry>, Option<String>), String> {
    let not_understood =
        || "Search unavailable: the registry's answer was not understood".to_string();
    let page: serde_json::Value = serde_json::from_str(body).map_err(|_| not_understood())?;
    let items = page
        .get("servers")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(not_understood)?;
    let next = page
        .pointer("/metadata/nextCursor")
        .and_then(serde_json::Value::as_str)
        .filter(|c| !c.is_empty() && c.chars().count() <= MAX_CURSOR_CHARS)
        .map(str::to_string);
    let mut rows = Vec::new();
    for it in items {
        let official = it.pointer("/_meta/io.modelcontextprotocol.registry~1official");
        let status = official
            .and_then(|o| str_at(o, "status"))
            .unwrap_or("active");
        let latest = official
            .and_then(|o| o.get("isLatest"))
            .and_then(serde_json::Value::as_bool);
        if status != "active" || latest == Some(false) {
            continue;
        }
        let Some(s) = it.get("server") else { continue };
        let Some(name) = str_at(s, "name").filter(|n| !n.is_empty() && n.len() <= 200) else {
            continue;
        };
        let title = cut(str_at(s, "title").unwrap_or(name));
        let summary = cut(str_at(s, "description").unwrap_or(""));
        let publisher = cut(name.split('/').next().unwrap_or(name));
        let source_url = s
            .pointer("/repository/url")
            .and_then(serde_json::Value::as_str)
            .filter(|u| u.starts_with("https://") && u.len() <= 2048)
            .map_or_else(
                || {
                    let q: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
                    format!("{REGISTRY_SERVERS}?search={q}")
                },
                str::to_string,
            );
        let mut seen = BTreeSet::new();
        let remotes: Vec<&str> = s
            .get("remotes")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter(|r| matches!(str_at(r, "type"), Some("streamable-http" | "sse")))
            .filter_map(|r| str_at(r, "url"))
            .filter(|u| u.starts_with("https://") && u.len() <= 2048 && url::Url::parse(u).is_ok())
            .filter(|u| seen.insert(normalize_url(u)))
            .collect();
        let packages: Vec<serde_json::Value> = s
            .get("packages")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let (t, id, v) = pin(p)?;
                matches!(t.as_str(), "npm" | "pypi" | "oci")
                    .then(|| serde_json::json!({ "registryType": t, "identifier": cut(&id), "version": cut(&v) }))
            })
            .collect();
        let several = remotes.len() + usize::from(!packages.is_empty()) > 1;
        let row = |id: String,
                   url: Option<&str>,
                   pkgs: Vec<serde_json::Value>,
                   known: Option<&McpCatalogEntry>| {
            McpCatalogEntry {
                entry_id: id,
                name: title.clone(),
                summary: summary.clone(),
                publisher: publisher.clone(),
                trust: known.map_or(TrustBadge::RegistryUnreviewed, |k| k.trust),
                installed: url.and_then(|u| {
                    installed
                        .as_ref()
                        .ok()
                        .map(|s| s.contains(&normalize_url(u)))
                }),
                remote_url: url.map(str::to_string),
                packages: pkgs,
                auth: known.map_or_else(|| "unknown".to_string(), |k| k.auth.clone()),
                reviewed_at: known.and_then(|k| k.reviewed_at.clone()),
                source_url: source_url.clone(),
                registration: known
                    .map_or_else(|| "unknown".to_string(), |k| k.registration.clone()),
                write_tools_default: false,
            }
        };
        for u in &remotes {
            let id = if several {
                format!("search:{name}@{}", normalize_url(u))
            } else {
                format!("search:{name}")
            };
            rows.push(row(id, Some(u), Vec::new(), remote_match(catalog, u)));
        }
        if !packages.is_empty() {
            let id = if several {
                format!("search:{name}#packages")
            } else {
                format!("search:{name}")
            };
            let known = package_match(catalog, name, &packages);
            rows.push(row(id, None, packages, known));
        }
        if rows.len() >= MAX_ROWS {
            rows.truncate(MAX_ROWS);
            break;
        }
    }
    Ok((rows, next))
}

/// One page of registry results for `q`, badged against `catalog` (the `mcp_catalog_list`
/// entries). Errors are member copy that never echoes the registry's own text.
pub(crate) fn search(
    net: &dyn McpHttp,
    q: &str,
    cursor: Option<&str>,
    catalog: &[McpCatalogEntry],
    installed: &Result<BTreeSet<String>, String>,
) -> Result<RegistrySearchView, String> {
    let url = search_url(q, cursor)?;
    let reply = http::send(net, &url, Request::Get).map_err(|e| error_text(&e))?;
    if reply.status != 200 {
        return Err(format!(
            "Search unavailable: the official MCP Registry answered HTTP {}",
            reply.status
        ));
    }
    let (entries, next_cursor) = rows_of(&reply.body, catalog, installed)?;
    Ok(RegistrySearchView {
        entries,
        next_cursor,
        source: SOURCE,
    })
}

/// **mcp_registry_search** `{ q, cursor? }`: one page of the official MCP Registry with a trust
/// badge on every row. Lists only: nothing is saved, installed or run.
/// Data source: the live registry listing (`REGISTRY_SERVERS`, through the hardened MCP client),
/// the `mcp_catalog_list` view for the badges, and the saved MCP servers for the installed flag.
#[tauri::command]
pub(crate) async fn mcp_registry_search(
    app: tauri::AppHandle,
    q: String,
    cursor: Option<String>,
) -> Result<RegistrySearchView, String> {
    // Refused before anything is fetched.
    search_url(&q, cursor.as_deref())?;
    let installed = super::saved_urls_for(&app).await;
    let catalog = super::catalog_view_for(&app, &installed).await;
    crate::blocking::off_main(move || {
        Ok(search(
            &http::LiveHttp,
            &q,
            cursor.as_deref(),
            &catalog.entries,
            &installed,
        ))
    })
    .await?
}
