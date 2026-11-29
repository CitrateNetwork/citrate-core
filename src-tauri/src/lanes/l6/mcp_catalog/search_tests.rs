//! L6-WP09 red tests: "Search all" over the official MCP Registry (lanes/L6 WP09).
//!
//! The network is a scripted [`McpHttp`]; nothing here reaches the registry.

use super::search::*;
use super::{McpCatalogEntry, TrustBadge};
use crate::connections::mcp_auth::http::{McpHttp, Reply, Request};
use crate::connections::mcp_auth::McpAuthError;
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Instant;
use zeroize::Zeroizing;

/// Answers every GET with one scripted result and records the URLs asked for.
struct Script {
    answer: Mutex<Option<Result<(u16, String), McpAuthError>>>,
    asked: Mutex<Vec<String>>,
}

impl Script {
    fn ok(body: &str) -> Script {
        Script::with(Ok((200, body.to_string())))
    }
    fn with(a: Result<(u16, String), McpAuthError>) -> Script {
        Script {
            answer: Mutex::new(Some(a)),
            asked: Mutex::new(Vec::new()),
        }
    }
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl McpHttp for Script {
    fn resolve(&self, _: &str, _: u16, _: Instant) -> Result<Vec<IpAddr>, McpAuthError> {
        Ok(vec!["93.184.216.34".parse().unwrap()])
    }
    fn send(
        &self,
        url: &url::Url,
        _: &[IpAddr],
        req: Request<'_>,
        _: Instant,
    ) -> Result<Reply, McpAuthError> {
        assert!(matches!(req, Request::Get), "search only ever GETs");
        self.asked.lock().unwrap().push(url.to_string());
        let (status, body) = self.answer.lock().unwrap().take().expect("one request")?;
        Ok(Reply {
            status,
            www_authenticate: None,
            body: Zeroizing::new(body),
        })
    }
}

fn page(items: &[serde_json::Value], next: Option<&str>) -> String {
    serde_json::json!({ "servers": items, "metadata": { "nextCursor": next, "count": items.len() } })
        .to_string()
}

fn item(name: &str, remote: Option<&str>, package: Option<(&str, &str)>) -> serde_json::Value {
    let mut s = serde_json::json!({
        "name": name,
        "description": format!("{name} server"),
        "version": "1.0.0",
        "repository": { "url": "https://github.com/example/server", "source": "github" },
    });
    if let Some(u) = remote {
        s["remotes"] = serde_json::json!([{ "type": "streamable-http", "url": u }]);
    }
    if let Some((id, v)) = package {
        s["packages"] =
            serde_json::json!([{ "registryType": "npm", "identifier": id, "version": v }]);
    }
    serde_json::json!({
        "server": s,
        "_meta": { "io.modelcontextprotocol.registry/official": { "status": "active", "isLatest": true } },
    })
}

fn known(
    id: &str,
    trust: TrustBadge,
    url: Option<&str>,
    packages: Vec<serde_json::Value>,
) -> McpCatalogEntry {
    McpCatalogEntry {
        entry_id: id.to_string(),
        name: id.to_string(),
        summary: String::new(),
        publisher: String::new(),
        trust,
        remote_url: url.map(str::to_string),
        packages,
        auth: "oauth".to_string(),
        installed: Some(false),
        reviewed_at: Some("2026-11-20".to_string()),
        source_url: String::new(),
        registration: "cimd".to_string(),
        write_tools_default: false,
    }
}

fn installed() -> Result<BTreeSet<String>, String> {
    Ok(BTreeSet::new())
}

#[test]
fn query_is_encoded_and_bounded() {
    let net = Script::ok(&page(&[], None));
    search(&net, "  post gres&x=1#y  ", None, &[], &installed()).expect("a search");
    let asked = net.asked();
    assert_eq!(asked.len(), 1);
    let u = url::Url::parse(&asked[0]).unwrap();
    assert_eq!(u.host_str(), Some("registry.modelcontextprotocol.io"));
    assert_eq!(u.path(), "/v0.1/servers");
    assert!(u.fragment().is_none());
    let q: Vec<(String, String)> = u.query_pairs().into_owned().collect();
    assert!(
        q.contains(&("search".into(), "post gres&x=1#y".into())),
        "{q:?}"
    );
    assert!(
        q.contains(&("limit".into(), PAGE_LIMIT.to_string())),
        "{q:?}"
    );
    assert_eq!(q.iter().filter(|(k, _)| k == "search").count(), 1);

    // Over 128 characters, empty, or with control characters: refused before any request.
    for bad in [
        "x".repeat(MAX_QUERY_CHARS + 1),
        "   ".to_string(),
        "a\u{0}b".to_string(),
    ] {
        let net = Script::ok(&page(&[], None));
        assert!(
            search(&net, &bad, None, &[], &installed()).is_err(),
            "{bad:?}"
        );
        assert!(net.asked().is_empty(), "nothing sent for {bad:?}");
    }
    let net = Script::ok(&page(&[], None));
    assert!(
        search(&net, &"é".repeat(MAX_QUERY_CHARS), None, &[], &installed()).is_ok(),
        "chars, not bytes"
    );
    // The cursor is passed through encoded and bounded the same way.
    let net = Script::ok(&page(&[], None));
    search(&net, "a", Some("c1&search=evil"), &[], &installed()).unwrap();
    let u = url::Url::parse(&net.asked()[0]).unwrap();
    let q: Vec<(String, String)> = u.query_pairs().into_owned().collect();
    assert!(q.contains(&("cursor".into(), "c1&search=evil".into())));
    assert_eq!(q.iter().filter(|(k, _)| k == "search").count(), 1);
    let net = Script::ok(&page(&[], None));
    assert!(search(
        &net,
        "a",
        Some(&"c".repeat(MAX_CURSOR_CHARS + 1)),
        &[],
        &installed()
    )
    .is_err());
    assert!(net.asked().is_empty());
}

#[test]
fn results_badged_registry_unreviewed_unless_in_subregistry() {
    let body = page(
        &[
            item("com.linear/mcp", Some("https://mcp.linear.app/mcp/"), None),
            item(
                "io.example/curated",
                Some("https://curated.example.com/mcp"),
                None,
            ),
            item("io.example/pkg", None, Some(("@example/pkg", "2.0.0"))),
            item(
                "io.example/pkg-other",
                None,
                Some(("@example/pkg", "2.0.1")),
            ),
            // Same registry name as a pinned brand, another URL: not verified.
            item(
                "com.linear/mcp-impostor",
                Some("https://linear.example.net/mcp"),
                None,
            ),
        ],
        Some("next-1"),
    );
    let catalog = vec![
        known(
            "brand:linear",
            TrustBadge::VerifiedBrand,
            Some("https://mcp.linear.app/mcp"),
            vec![],
        ),
        known(
            "registry:io.example/curated",
            TrustBadge::Curated,
            Some("https://curated.example.com/mcp"),
            vec![],
        ),
        known(
            "registry:io.example/pkg",
            TrustBadge::Curated,
            None,
            vec![
                serde_json::json!({ "registryType": "npm", "identifier": "@example/pkg", "version": "2.0.0" }),
            ],
        ),
    ];
    let net = Script::ok(&body);
    let v = search(&net, "example", None, &catalog, &installed()).unwrap();
    assert_eq!(v.source, "registry.modelcontextprotocol.io");
    assert_eq!(v.next_cursor.as_deref(), Some("next-1"));
    let badge = |name: &str| {
        v.entries
            .iter()
            .find(|e| e.entry_id == format!("search:{name}"))
            .unwrap_or_else(|| {
                panic!(
                    "{name} missing: {:?}",
                    v.entries.iter().map(|e| &e.entry_id).collect::<Vec<_>>()
                )
            })
            .trust
    };
    assert_eq!(
        badge("com.linear/mcp"),
        TrustBadge::VerifiedBrand,
        "pinned URL (trailing slash ignored)"
    );
    assert_eq!(badge("io.example/curated"), TrustBadge::Curated);
    assert_eq!(
        badge("io.example/pkg"),
        TrustBadge::Curated,
        "same reviewed package pin"
    );
    assert_eq!(
        badge("io.example/pkg-other"),
        TrustBadge::RegistryUnreviewed,
        "another version is not reviewed"
    );
    assert_eq!(
        badge("com.linear/mcp-impostor"),
        TrustBadge::RegistryUnreviewed
    );
    let unreviewed = v
        .entries
        .iter()
        .find(|e| e.trust == TrustBadge::RegistryUnreviewed)
        .unwrap();
    assert_eq!(unreviewed.reviewed_at, None, "nobody reviewed it");
    assert_eq!(unreviewed.auth, "unknown");
    // Deleted or superseded registry records are not listed.
    let mut gone = item(
        "io.example/gone",
        Some("https://gone.example.com/mcp"),
        None,
    );
    gone["_meta"]["io.modelcontextprotocol.registry/official"]["status"] = "deleted".into();
    let mut old = item("io.example/old", Some("https://old.example.com/mcp"), None);
    old["_meta"]["io.modelcontextprotocol.registry/official"]["isLatest"] = false.into();
    let net = Script::ok(&page(&[gone, old], None));
    assert!(search(&net, "example", None, &catalog, &installed())
        .unwrap()
        .entries
        .is_empty());
    // A plain-http remote is never offered.
    let net = Script::ok(&page(
        &[item(
            "io.example/http",
            Some("http://insecure.example.com/mcp"),
            None,
        )],
        None,
    ));
    assert!(search(&net, "example", None, &catalog, &installed())
        .unwrap()
        .entries
        .is_empty());
}

#[test]
fn response_size_capped() {
    let net = Script::with(Err(McpAuthError::TooLarge));
    let err = search(&net, "big", None, &[], &installed()).unwrap_err();
    assert!(err.contains("larger than"), "{err}");
    // Every text field from the registry is bounded before it reaches the view.
    let mut long = item(
        "io.example/long",
        Some("https://long.example.com/mcp"),
        None,
    );
    long["server"]["description"] = "d".repeat(10_000).into();
    long["server"]["title"] = "t".repeat(10_000).into();
    let net = Script::ok(&page(&[long], None));
    let v = search(&net, "long", None, &[], &installed()).unwrap();
    assert!(v.entries[0].summary.chars().count() <= MAX_TEXT_CHARS);
    assert!(v.entries[0].name.chars().count() <= MAX_TEXT_CHARS);
    // At most one page of rows, whatever the registry sends.
    let many: Vec<_> = (0..200)
        .map(|i| {
            item(
                &format!("io.example/s{i}"),
                Some(&format!("https://s{i}.example.com/mcp")),
                None,
            )
        })
        .collect();
    let net = Script::ok(&page(&many, None));
    assert!(
        search(&net, "s", None, &[], &installed())
            .unwrap()
            .entries
            .len()
            <= MAX_ROWS
    );
}

#[test]
fn offline_returns_honest_error() {
    for (e, want) in [
        (McpAuthError::Network, "could not be reached"),
        (McpAuthError::Timeout, "did not answer in time"),
    ] {
        let net = Script::with(Err(e));
        let err = search(&net, "x", None, &[], &installed()).unwrap_err();
        assert!(err.contains(want), "{err}");
        assert!(err.contains("official MCP Registry"), "{err}");
    }
    let net = Script::with(Ok((503, "busy".into())));
    let err = search(&net, "x", None, &[], &installed()).unwrap_err();
    assert!(err.contains("503"), "{err}");
    assert!(
        !err.contains("busy"),
        "the server's text is not echoed: {err}"
    );
    let net = Script::ok("<html>not json</html>");
    let err = search(&net, "x", None, &[], &installed()).unwrap_err();
    assert!(err.contains("not understood"), "{err}");
}

#[test]
fn no_package_command_executed_during_search() {
    // A package result is listed with its pin and nothing else: no install, no command line.
    let net = Script::ok(&page(
        &[item(
            "io.example/pkg",
            None,
            Some(("@example/pkg", "2.0.0")),
        )],
        None,
    ));
    let v = search(&net, "pkg", None, &[], &installed()).unwrap();
    assert_eq!(v.entries.len(), 1);
    assert_eq!(v.entries[0].remote_url, None);
    assert_eq!(v.entries[0].packages[0]["identifier"], "@example/pkg");
    assert_eq!(v.entries[0].installed, None);
    assert_eq!(net.asked().len(), 1, "one registry GET and nothing else");
    // The module cannot start a process: no process API in its source (tests cut).
    let src = include_str!("search.rs");
    let prod = src.split("#[cfg(test)]").next().unwrap();
    for banned in ["std::process", "Command::new", "tokio::process", "spawn("] {
        assert!(!prod.contains(banned), "search.rs uses {banned}");
    }
}
