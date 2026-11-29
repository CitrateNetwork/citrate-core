// L6-WP06 discovery tests (lanes/L6 WP06 RED list: discovery_follows_resource_metadata_then_
// as_metadata, discovery_refuses_http_and_private_addresses, discovery_caps_size_and_time,
// as_issuer_must_match_metadata), plus the matrix normalizations (quirks 1 to 4 and 8).

use super::discovery::*;
use super::fixtures::*;
use super::http::{self, McpHttp, Request};
use super::McpAuthError;
use std::cell::Cell;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn no_fallback(_: &str, _: &url::Url) -> Option<AsMetadata> {
    None
}

fn discover_on(net: &std::sync::Arc<Net>, endpoint: &str) -> Result<Discovered, McpAuthError> {
    discover(&NetHttp(net.clone()), &url(endpoint), &no_fallback)
}

#[test]
fn parses_bearer_challenges_from_the_matrix() {
    let c = parse_www_authenticate(LINEAR_WWW).unwrap();
    assert_eq!(c.resource_metadata.as_deref(), Some(LINEAR_PRM_URL));
    assert_eq!(c.scope.as_deref(), Some("read write"));
    let g = parse_www_authenticate(GITHUB_WWW).unwrap();
    assert_eq!(g.error.as_deref(), Some("invalid_request"));
    assert_eq!(g.resource_metadata.as_deref(), Some(GITHUB_PRM_URL));
    // Figma: no space after a comma, and an extra `authorization_uri` that is ignored (quirk 7).
    let f = parse_www_authenticate(
        r#"Bearer resource_metadata="https://mcp.figma.com/.well-known/oauth-protected-resource",scope="mcp:connect",authorization_uri="https://api.figma.com/.well-known/oauth-authorization-server""#,
    )
    .unwrap();
    assert_eq!(f.scope.as_deref(), Some("mcp:connect"));
    assert_eq!(
        f.resource_metadata.as_deref(),
        Some("https://mcp.figma.com/.well-known/oauth-protected-resource")
    );
    // Another scheme first, then Bearer; an escaped quote inside a value.
    let m =
        parse_www_authenticate(r#"Basic realm="x", Bearer error="invalid_token", scope="a \"b\"""#)
            .unwrap();
    assert_eq!(m.error.as_deref(), Some("invalid_token"));
    assert_eq!(m.scope.as_deref(), Some(r#"a "b""#));
    assert_eq!(parse_www_authenticate(r#"Basic realm="x""#), None);
    assert_eq!(parse_www_authenticate(""), None);
}

#[test]
fn discovery_follows_resource_metadata_then_as_metadata() {
    let net = Net::new();
    serve_linear(&net);
    let d = discover_on(&net, LINEAR_MCP).unwrap();
    assert_eq!(d.resource.as_str(), "https://mcp.linear.app/mcp");
    assert_eq!(
        d.scopes,
        vec!["read", "write"],
        "the challenge scope is authoritative"
    );
    assert_eq!(d.auth_server.issuer, "https://mcp.linear.app");
    assert!(d.auth_server.cimd_supported && d.auth_server.iss_parameter_supported);
    let order: Vec<(String, &str)> = net.sent().into_iter().map(|s| (s.url, s.kind)).collect();
    assert_eq!(
        order,
        vec![
            (LINEAR_MCP.to_string(), "probe"),
            (LINEAR_PRM_URL.to_string(), "get"),
            (LINEAR_AS_URL.to_string(), "get"),
        ]
    );
}

#[test]
fn a_server_that_answers_without_a_token_is_discovered_through_well_known_path_then_root() {
    // Hugging Face answers an anonymous initialize with 200 (matrix quirk 8).
    let net = Net::new();
    net.on(HF_MCP, 200, None, r#"{"result":{}}"#);
    net.on(HF_PRM_URL, 200, None, HF_PRM);
    net.on(HF_AS_URL, 200, None, HF_AS);
    let d = discover_on(&net, HF_MCP).unwrap();
    assert_eq!(d.resource.as_str(), HF_MCP);
    assert!(
        d.scopes.contains(&"read-mcp".to_string()),
        "no challenge: scopes_supported"
    );
    // No PRM at the path: the root is tried next, in that order.
    let net = Net::new();
    net.on("https://x.example.com/srv/mcp", 401, Some("Bearer"), "");
    let err = discover_on(&net, "https://x.example.com/srv/mcp").unwrap_err();
    assert_eq!(err, McpAuthError::NoResourceMetadata);
    let gets: Vec<String> = net
        .sent()
        .into_iter()
        .filter(|s| s.kind == "get")
        .map(|s| s.url)
        .collect();
    assert_eq!(
        gets,
        vec![
            "https://x.example.com/.well-known/oauth-protected-resource/srv/mcp",
            "https://x.example.com/.well-known/oauth-protected-resource",
        ]
    );
}

#[test]
fn resource_identifiers_that_differ_by_a_trailing_slash_or_are_a_prefix_are_accepted() {
    // Vercel: endpoint without slash, resource with one.
    let net = Net::new();
    serve(
        &net,
        VERCEL_MCP,
        VERCEL_WWW,
        VERCEL_PRM_URL,
        VERCEL_PRM,
        VERCEL_AS_URL,
        VERCEL_AS,
    );
    assert_eq!(
        discover_on(&net, VERCEL_MCP).unwrap().resource_id,
        "https://mcp.vercel.com/"
    );
    // Slack: endpoint /mcp, resource is the origin.
    let net = Net::new();
    serve(
        &net,
        SLACK_MCP,
        SLACK_WWW,
        SLACK_PRM_URL,
        SLACK_PRM,
        SLACK_AS_URL,
        SLACK_AS,
    );
    assert_eq!(
        discover_on(&net, SLACK_MCP).unwrap().resource_id,
        "https://mcp.slack.com"
    );
    // The covers rule itself.
    let cases = [
        (
            "https://api.githubcopilot.com/mcp",
            "https://api.githubcopilot.com/mcp/",
            true,
        ),
        (
            "https://api.githubcopilot.com/mcp",
            "https://api.githubcopilot.com/mcp/readonly",
            true,
        ),
        ("https://mcp.hubspot.com", "https://mcp.hubspot.com/", true),
        (
            "https://mcp.linear.app/mcp",
            "https://mcp.linear.app/mcpx",
            false,
        ),
        (
            "https://mcp.linear.app/mcp",
            "https://mcp.linear.app/",
            false,
        ),
        (
            "https://mcp.linear.app/mcp",
            "https://mcp.notion.com/mcp",
            false,
        ),
        (
            "https://mcp.linear.app/mcp",
            "https://mcp.linear.app:8443/mcp",
            false,
        ),
        (
            "https://MCP.Linear.app/mcp",
            "https://mcp.linear.app/mcp",
            true,
        ),
    ];
    for (r, e, want) in cases {
        assert_eq!(resource_covers(&url(r), &url(e)), want, "{r} covers {e}");
    }
}

#[test]
fn prm_naming_another_server_is_a_resource_mismatch() {
    let net = Net::new();
    net.on(LINEAR_MCP, 401, Some(LINEAR_WWW), "");
    net.on(LINEAR_PRM_URL, 200, None, NOTION_PRM);
    assert_eq!(
        discover_on(&net, LINEAR_MCP).unwrap_err(),
        McpAuthError::ResourceMismatch
    );
}

#[test]
fn path_issuers_use_path_inserted_metadata_in_the_spec_order() {
    let got: Vec<String> = as_metadata_candidates(&url(ATLASSIAN_ISSUER))
        .unwrap()
        .into_iter()
        .map(|u| u.to_string())
        .collect();
    assert_eq!(
        got,
        vec![
            ATLASSIAN_AS_URL.to_string(),
            "https://auth.atlassian.com/.well-known/openid-configuration/VCeDsk8ZHncYF1g234fKtc4lNipbBhu3".into(),
            "https://auth.atlassian.com/VCeDsk8ZHncYF1g234fKtc4lNipbBhu3/.well-known/openid-configuration".into(),
        ]
    );
    let root: Vec<String> = as_metadata_candidates(&url("https://mcp.linear.app"))
        .unwrap()
        .into_iter()
        .map(|u| u.to_string())
        .collect();
    assert_eq!(
        root,
        vec![
            LINEAR_AS_URL.to_string(),
            "https://mcp.linear.app/.well-known/openid-configuration".into()
        ]
    );
    // Atlassian and Stripe discover end to end through the path-inserted URL.
    let net = Net::new();
    serve(
        &net,
        ATLASSIAN_MCP,
        ATLASSIAN_WWW,
        ATLASSIAN_PRM_URL,
        ATLASSIAN_PRM,
        ATLASSIAN_AS_URL,
        ATLASSIAN_AS,
    );
    assert_eq!(
        discover_on(&net, ATLASSIAN_MCP).unwrap().auth_server.issuer,
        ATLASSIAN_ISSUER
    );
    let net = Net::new();
    serve(
        &net,
        STRIPE_MCP,
        STRIPE_WWW,
        STRIPE_PRM_URL,
        STRIPE_PRM,
        STRIPE_AS_URL,
        STRIPE_AS,
    );
    let d = discover_on(&net, STRIPE_MCP).unwrap();
    assert_eq!(d.auth_server.issuer, "https://access.stripe.com/mcp");
    assert!(d.auth_server.registration_endpoint.is_some() && !d.auth_server.cimd_supported);
}

#[test]
fn as_issuer_must_match_metadata_with_one_trailing_slash_normalization() {
    // Google: the PRM lists `https://accounts.google.com/`, the metadata says no slash (quirk 3).
    assert!(issuers_match(
        "https://accounts.google.com/",
        "https://accounts.google.com"
    ));
    let m = parse_as_metadata(GOOGLE_AS, "https://accounts.google.com/").unwrap();
    assert_eq!(m.issuer, "https://accounts.google.com");
    // Any other difference is refused.
    assert!(!issuers_match(
        "https://accounts.google.com//",
        "https://accounts.google.com"
    ));
    assert_eq!(
        parse_as_metadata(LINEAR_AS, "https://mcp.notion.com").unwrap_err(),
        McpAuthError::IssuerMismatch
    );
    let net = Net::new();
    net.on(LINEAR_MCP, 401, Some(LINEAR_WWW), "");
    net.on(LINEAR_PRM_URL, 200, None, LINEAR_PRM);
    net.on(LINEAR_AS_URL, 200, None, NOTION_AS);
    assert_eq!(
        discover_on(&net, LINEAR_MCP).unwrap_err(),
        McpAuthError::IssuerMismatch
    );
}

#[test]
fn a_server_that_does_not_advertise_s256_is_refused() {
    let no_field = LINEAR_AS.replace(r#""code_challenge_methods_supported":["S256"],"#, "");
    assert_eq!(
        parse_as_metadata(&no_field, "https://mcp.linear.app").unwrap_err(),
        McpAuthError::PkceS256Unsupported
    );
    let plain = LINEAR_AS.replace(r#"["S256"]"#, r#"["plain"]"#);
    assert_eq!(
        parse_as_metadata(&plain, "https://mcp.linear.app").unwrap_err(),
        McpAuthError::PkceS256Unsupported
    );
}

#[test]
fn discovery_refuses_http_and_private_addresses() {
    let net = Net::new();
    for (u, want) in [
        ("http://mcp.linear.app/mcp", McpAuthError::InsecureUrl),
        (
            "https://user:pw@mcp.linear.app/mcp",
            McpAuthError::InsecureUrl,
        ),
        ("https://mcp.linear.app/mcp#frag", McpAuthError::InsecureUrl),
        ("https://127.0.0.1/mcp", McpAuthError::PrivateAddress),
        ("https://10.0.0.8/mcp", McpAuthError::PrivateAddress),
        ("https://192.168.1.4/mcp", McpAuthError::PrivateAddress),
        (
            "https://169.254.169.254/latest/meta-data",
            McpAuthError::PrivateAddress,
        ),
        ("https://[::1]/mcp", McpAuthError::PrivateAddress),
        ("https://[fe80::1]/mcp", McpAuthError::PrivateAddress),
        ("https://localhost/mcp", McpAuthError::PrivateAddress),
        ("https://api.localhost/mcp", McpAuthError::PrivateAddress),
    ] {
        assert_eq!(discover_on(&net, u).unwrap_err(), want, "{u}");
    }
    // A public name that resolves to a private or metadata address (DNS rebinding) is refused
    // before anything is sent.
    net.dns(
        "rebind.example.com",
        vec![IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))],
    );
    assert_eq!(
        discover_on(&net, "https://rebind.example.com/mcp").unwrap_err(),
        McpAuthError::PrivateAddress
    );
    net.dns(
        "mixed.example.com",
        vec![PUBLIC_IP, IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3))],
    );
    assert_eq!(
        discover_on(&net, "https://mixed.example.com/mcp").unwrap_err(),
        McpAuthError::PrivateAddress
    );
    assert!(
        net.sent().is_empty(),
        "nothing was sent to a refused address"
    );
    // A PRM or AS URL taken from a server document gets the same checks.
    let net = Net::new();
    net.on(
        LINEAR_MCP,
        401,
        Some(r#"Bearer resource_metadata="http://mcp.linear.app/prm""#),
        "",
    );
    assert_eq!(
        discover_on(&net, LINEAR_MCP).unwrap_err(),
        McpAuthError::InsecureUrl
    );
    let net = Net::new();
    net.on(LINEAR_MCP, 401, Some(LINEAR_WWW), "");
    net.on(
        LINEAR_PRM_URL,
        200,
        None,
        &LINEAR_PRM.replace("https://mcp.linear.app\"]", "https://10.0.0.1\"]"),
    );
    assert_eq!(
        discover_on(&net, LINEAR_MCP).unwrap_err(),
        McpAuthError::PrivateAddress
    );
    let net = Net::new();
    serve(
        &net,
        LINEAR_MCP,
        LINEAR_WWW,
        LINEAR_PRM_URL,
        LINEAR_PRM,
        LINEAR_AS_URL,
        &LINEAR_AS.replace(
            "https://mcp.linear.app/token",
            "http://mcp.linear.app/token",
        ),
    );
    assert_eq!(
        discover_on(&net, LINEAR_MCP).unwrap_err(),
        McpAuthError::InsecureUrl
    );
}

/// A seam that fails every request with one error (size cap or deadline hit in the transport).
struct Failing(McpAuthError);
impl McpHttp for Failing {
    fn resolve(&self, _: &str, _: u16, _: Instant) -> Result<Vec<IpAddr>, McpAuthError> {
        Ok(vec![PUBLIC_IP])
    }
    fn send(
        &self,
        _: &url::Url,
        _: &[IpAddr],
        _: Request<'_>,
        _: Instant,
    ) -> Result<http::Reply, McpAuthError> {
        Err(self.0.clone())
    }
}

#[test]
fn discovery_caps_size_and_time() {
    // The production transport reads at most 64 KiB and gives up after 10 s (LiveHttp config).
    assert_eq!(http::MAX_BODY, 64 * 1024);
    assert_eq!(http::TIMEOUT, std::time::Duration::from_secs(10));
    // Hitting either aborts discovery with that reason, never a partial result.
    for e in [McpAuthError::TooLarge, McpAuthError::Timeout] {
        let got = discover(&Failing(e.clone()), &url(LINEAR_MCP), &no_fallback).unwrap_err();
        assert_eq!(got, e);
    }
}

// Codex #859 P2 (1): an identifier with a query is compared whole, before the prefix rule.

#[test]
fn a_resource_with_a_query_is_covered_by_the_identical_query_only() {
    let cases = [
        // Identical identifiers, query included: covered.
        (
            "https://mcp.example.com/mcp?tenant=a",
            "https://mcp.example.com/mcp?tenant=a",
            true,
        ),
        (
            "https://MCP.example.com/mcp/?tenant=a",
            "https://mcp.example.com/mcp?tenant=a",
            true,
        ),
        // A different query, a missing one, or a path below: not covered.
        (
            "https://mcp.example.com/mcp?tenant=a",
            "https://mcp.example.com/mcp?tenant=b",
            false,
        ),
        (
            "https://mcp.example.com/mcp?tenant=a",
            "https://mcp.example.com/mcp",
            false,
        ),
        (
            "https://mcp.example.com/mcp?tenant=a",
            "https://mcp.example.com/mcp/sub?tenant=a",
            false,
        ),
        // A resource without a query still covers an endpoint that has one (prefix rule).
        (
            "https://mcp.example.com/mcp",
            "https://mcp.example.com/mcp?tenant=a",
            true,
        ),
    ];
    for (r, e, want) in cases {
        assert_eq!(resource_covers(&url(r), &url(e)), want, "{r} covers {e}");
    }
    // End to end: a PRM that repeats the endpoint with its query is accepted; another query is a
    // mismatch.
    let endpoint = "https://mcp.example.com/mcp?tenant=a";
    let prm_url = "https://mcp.example.com/.well-known/oauth-protected-resource";
    let as_url = "https://mcp.example.com/.well-known/oauth-authorization-server";
    let as_doc = LINEAR_AS.replace("mcp.linear.app", "mcp.example.com");
    for (resource, ok) in [
        ("https://mcp.example.com/mcp?tenant=a", true),
        ("https://mcp.example.com/mcp?tenant=b", false),
    ] {
        let net = Net::new();
        net.on(
            endpoint,
            401,
            Some(&format!(r#"Bearer resource_metadata="{prm_url}""#)),
            "",
        );
        net.on(
            prm_url,
            200,
            None,
            &format!(
                r#"{{"resource":"{resource}","authorization_servers":["https://mcp.example.com"]}}"#
            ),
        );
        net.on(as_url, 200, None, &as_doc);
        let got = discover_on(&net, endpoint);
        if ok {
            assert_eq!(got.unwrap().resource_id, resource);
        } else {
            assert_eq!(got.unwrap_err(), McpAuthError::ResourceMismatch);
        }
    }
}

// Codex #859 P2 (2): the path-specific PRM URL keeps the endpoint path exactly.

#[test]
fn the_path_specific_prm_url_keeps_the_endpoint_path_and_its_trailing_slash() {
    let strs = |v: Vec<url::Url>| v.into_iter().map(|u| u.to_string()).collect::<Vec<_>>();
    let wk = "https://x.example.com/.well-known/oauth-protected-resource";
    assert_eq!(
        strs(prm_candidates(&url("https://x.example.com/tenant/mcp/"), None).unwrap()),
        vec![format!("{wk}/tenant/mcp/"), wk.to_string()]
    );
    assert_eq!(
        strs(prm_candidates(&url("https://x.example.com/tenant/mcp"), None).unwrap()),
        vec![format!("{wk}/tenant/mcp"), wk.to_string()]
    );
    // The slash after the host alone is dropped; a query is kept (RFC 9728 section 3.1).
    assert_eq!(
        strs(prm_candidates(&url("https://x.example.com/"), None).unwrap()),
        vec![wk.to_string()]
    );
    assert_eq!(
        strs(prm_candidates(&url("https://x.example.com/mcp?t=1"), None).unwrap()),
        vec![format!("{wk}/mcp?t=1"), wk.to_string()]
    );
    // A server that publishes its PRM only at the slash-terminated URL is discovered there.
    let endpoint = "https://x.example.com/tenant/mcp/";
    let net = Net::new();
    net.on(endpoint, 401, Some(r#"Bearer scope="read""#), "");
    net.on(
        &format!("{wk}/tenant/mcp/"),
        200,
        None,
        r#"{"resource":"https://x.example.com/tenant/mcp/","authorization_servers":["https://x.example.com"]}"#,
    );
    net.on(
        "https://x.example.com/.well-known/oauth-authorization-server",
        200,
        None,
        &LINEAR_AS.replace("mcp.linear.app", "x.example.com"),
    );
    let d = discover_on(&net, endpoint).unwrap();
    assert_eq!(d.resource_id, endpoint);
    let gets: Vec<String> = net
        .sent()
        .into_iter()
        .filter(|s| s.kind == "get")
        .map(|s| s.url)
        .collect();
    assert_eq!(
        gets,
        vec![
            format!("{wk}/tenant/mcp/"),
            "https://x.example.com/.well-known/oauth-authorization-server".to_string(),
        ]
    );
}

// Codex #859 P2 (3): discovery uses the probe's status and headers only.

/// An MCP event stream that never ends: every read reports it is still waiting.
struct OpenStream(Arc<Mutex<bool>>);
impl std::io::Read for OpenStream {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        *self.0.lock().unwrap() = true;
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "open stream",
        ))
    }
}

/// [`NetHttp`], except the probe is answered `200 text/event-stream` with a body that never
/// reaches EOF, turned into a [`http::Reply`] the way the production transport does.
struct StreamingProbe {
    net: NetHttp,
    touched: Arc<Mutex<bool>>,
}
impl McpHttp for StreamingProbe {
    fn resolve(&self, h: &str, p: u16, d: Instant) -> Result<Vec<IpAddr>, McpAuthError> {
        self.net.resolve(h, p, d)
    }
    fn send(
        &self,
        u: &url::Url,
        pinned: &[IpAddr],
        req: Request<'_>,
        d: Instant,
    ) -> Result<http::Reply, McpAuthError> {
        if !matches!(req, Request::Probe) {
            return self.net.send(u, pinned, req, d);
        }
        let body = ureq::Body::builder()
            .mime_type("text/event-stream")
            .reader(OpenStream(self.touched.clone()));
        let resp = ureq::http::Response::builder()
            .status(200)
            .header("Content-Type", "text/event-stream")
            .body(body)
            .map_err(|_| McpAuthError::Network)?;
        http::read_reply(resp, false)
    }
}

#[test]
fn a_200_probe_whose_body_never_ends_still_reaches_the_well_known_urls() {
    let net = Net::new();
    net.on(HF_PRM_URL, 200, None, HF_PRM);
    net.on(HF_AS_URL, 200, None, HF_AS);
    let touched = Arc::new(Mutex::new(false));
    let seam = StreamingProbe {
        net: NetHttp(net.clone()),
        touched: touched.clone(),
    };
    let d = discover(&seam, &url(HF_MCP), &no_fallback).unwrap();
    assert_eq!(d.resource.as_str(), HF_MCP);
    assert!(!*touched.lock().unwrap(), "the probe body was read");
    // A probe answer carrying a body (any seam) is never parsed: garbage changes nothing.
    let net = Net::new();
    net.on(HF_MCP, 200, None, "data: {not json, never ends");
    net.on(HF_PRM_URL, 200, None, HF_PRM);
    net.on(HF_AS_URL, 200, None, HF_AS);
    assert_eq!(discover_on(&net, HF_MCP).unwrap().resource.as_str(), HF_MCP);
}

// Codex #859 P2 (4): the fixed-metadata fallback only on confirmed absence.

fn fixed_linear() -> AsMetadata {
    let mut m = parse_as_metadata(LINEAR_AS, "https://mcp.linear.app").unwrap();
    m.token_endpoint = url("https://mcp.linear.app/fixed-token");
    m
}

const LINEAR_OIDC_URL: &str = "https://mcp.linear.app/.well-known/openid-configuration";

/// A Linear PRM whose issuer metadata URLs answer as scripted.
fn linear_with_as(net: &Net, well_known_status: Option<u16>, oidc_status: Option<u16>) {
    net.on(LINEAR_MCP, 401, Some(LINEAR_WWW), "");
    net.on(LINEAR_PRM_URL, 200, None, LINEAR_PRM);
    if let Some(s) = well_known_status {
        let body = if s == 200 { LINEAR_AS } else { "" };
        net.on(LINEAR_AS_URL, s, None, body);
    }
    if let Some(s) = oidc_status {
        let body = if s == 200 { LINEAR_AS } else { "" };
        net.on(LINEAR_OIDC_URL, s, None, body);
    }
}

#[test]
fn absent_issuer_metadata_uses_the_fixed_fallback() {
    // 404 (the scripted network's default for an unknown URL) and 410 confirm absence.
    for (well_known_status, oidc_status) in
        [(None, None), (Some(410), Some(404)), (Some(404), Some(410))]
    {
        let net = Net::new();
        linear_with_as(&net, well_known_status, oidc_status);
        let asked = Cell::new(0);
        let fallback = |issuer: &str, resource: &url::Url| {
            asked.set(asked.get() + 1);
            assert_eq!(issuer, "https://mcp.linear.app");
            assert_eq!(
                resource.as_str(),
                LINEAR_MCP,
                "the discovered resource is passed"
            );
            Some(fixed_linear())
        };
        let d = discover(&NetHttp(net.clone()), &url(LINEAR_MCP), &fallback).unwrap();
        assert_eq!(
            d.auth_server,
            fixed_linear(),
            "{well_known_status:?} {oidc_status:?}"
        );
        assert_eq!(asked.get(), 1);
        // Both specification URLs were tried first.
        assert_eq!(net.sent_to(LINEAR_AS_URL).len(), 1);
        assert_eq!(net.sent_to(LINEAR_OIDC_URL).len(), 1);
    }
}

/// [`NetHttp`], except the issuer's metadata URLs fail in the transport with `err`.
struct IssuerDown {
    net: NetHttp,
    err: McpAuthError,
}
impl McpHttp for IssuerDown {
    fn resolve(&self, h: &str, p: u16, d: Instant) -> Result<Vec<IpAddr>, McpAuthError> {
        self.net.resolve(h, p, d)
    }
    fn send(
        &self,
        u: &url::Url,
        pinned: &[IpAddr],
        req: Request<'_>,
        d: Instant,
    ) -> Result<http::Reply, McpAuthError> {
        if u.as_str() == LINEAR_AS_URL || u.as_str() == LINEAR_OIDC_URL {
            return Err(self.err.clone());
        }
        self.net.send(u, pinned, req, d)
    }
}

#[test]
fn an_unavailable_issuer_never_gets_the_fixed_fallback() {
    let never = |_: &str, _: &url::Url| -> Option<AsMetadata> {
        panic!("fallback asked for an unavailable issuer")
    };
    // A 5xx, an unfollowed redirect, a 401 or 429 at either URL: unavailable, not absent.
    for (well_known_status, oidc_status) in [
        (Some(503), Some(503)),
        (Some(500), None),
        (None, Some(502)),
        (Some(302), None),
        (Some(401), Some(404)),
        (Some(404), Some(429)),
    ] {
        let net = Net::new();
        linear_with_as(&net, well_known_status, oidc_status);
        assert_eq!(
            discover(&NetHttp(net), &url(LINEAR_MCP), &never).unwrap_err(),
            McpAuthError::Network,
            "{well_known_status:?} {oidc_status:?}"
        );
    }
    // A network error or timeout at the issuer is that error.
    for err in [McpAuthError::Network, McpAuthError::Timeout] {
        let net = Net::new();
        linear_with_as(&net, None, None);
        let seam = IssuerDown {
            net: NetHttp(net),
            err: err.clone(),
        };
        assert_eq!(discover(&seam, &url(LINEAR_MCP), &never).unwrap_err(), err);
    }
    // A later URL that publishes a valid document still wins over an earlier outage, and the
    // document is validated as usual (not replaced by fixed endpoints).
    let net = Net::new();
    linear_with_as(&net, Some(503), Some(200));
    let d = discover(&NetHttp(net), &url(LINEAR_MCP), &never).unwrap();
    assert_eq!(
        d.auth_server.token_endpoint.as_str(),
        "https://mcp.linear.app/token"
    );
}

// Codex #859 round 2 P2 (1): an issuer identifier with a query is refused (RFC 8414 section 2).

#[test]
fn an_issuer_with_a_query_is_refused_before_any_authorization_server_request() {
    for issuer in [
        "https://mcp.linear.app?tenant=a",
        "https://mcp.linear.app/?",
    ] {
        let net = Net::new();
        net.on(LINEAR_MCP, 401, Some(LINEAR_WWW), "");
        net.on(
            LINEAR_PRM_URL,
            200,
            None,
            &format!(
                r#"{{"resource":"https://mcp.linear.app/mcp","authorization_servers":["{issuer}"]}}"#
            ),
        );
        // The queryless issuer's documents are served: they must never be fetched for it.
        net.on(LINEAR_AS_URL, 200, None, LINEAR_AS);
        net.on(LINEAR_OIDC_URL, 200, None, LINEAR_AS);
        let never = |_: &str, _: &url::Url| -> Option<AsMetadata> {
            panic!("fixed metadata looked up for a query-bearing issuer")
        };
        assert_eq!(
            discover(&NetHttp(net.clone()), &url(LINEAR_MCP), &never).unwrap_err(),
            McpAuthError::BadMetadata("authorization_servers"),
            "{issuer}"
        );
        let urls: Vec<String> = net.sent().into_iter().map(|s| s.url).collect();
        assert_eq!(
            urls,
            vec![LINEAR_MCP.to_string(), LINEAR_PRM_URL.to_string()],
            "no authorization server request for {issuer}"
        );
    }
}

// Codex #859 round 2 P2 (2): one complete Bearer challenge, never parameters of two mixed.

const REALM_A_PRM: &str = "https://mcp.linear.app/.well-known/oauth-protected-resource/mcp";
const REALM_B_PRM: &str = "https://other.example.com/.well-known/oauth-protected-resource";

#[test]
fn two_bearer_challenges_are_parsed_apart_and_one_is_selected_whole() {
    // Both carry metadata: the first wins, with its own scope (not the second's).
    let two = format!(
        r#"Bearer realm="a", resource_metadata="{REALM_A_PRM}", scope="read write", Bearer realm="b", resource_metadata="{REALM_B_PRM}", scope="admin""#
    );
    let c = parse_www_authenticate(&two).unwrap();
    assert_eq!(c.resource_metadata.as_deref(), Some(REALM_A_PRM));
    assert_eq!(c.scope.as_deref(), Some("read write"));
    // The first Bearer has no metadata URL: the first one that does is selected whole, so the
    // first challenge's scope is not carried over.
    let first_bare = format!(
        r#"Bearer realm="a", scope="admin", Bearer realm="b", resource_metadata="{REALM_A_PRM}", scope="read write""#
    );
    let c = parse_www_authenticate(&first_bare).unwrap();
    assert_eq!(c.resource_metadata.as_deref(), Some(REALM_A_PRM));
    assert_eq!(c.scope.as_deref(), Some("read write"));
    // A second challenge's scope never fills a gap in the selected one.
    let gap = format!(
        r#"Bearer resource_metadata="{REALM_A_PRM}", Bearer resource_metadata="{REALM_B_PRM}", scope="admin""#
    );
    let c = parse_www_authenticate(&gap).unwrap();
    assert_eq!(c.resource_metadata.as_deref(), Some(REALM_A_PRM));
    assert_eq!(c.scope, None);
    // No Bearer carries metadata: the first Bearer, whole.
    let c = parse_www_authenticate(
        r#"Basic realm="x", Bearer scope="one", error="invalid_token", Bearer scope="two""#,
    )
    .unwrap();
    assert_eq!(c.scope.as_deref(), Some("one"));
    assert_eq!(c.error.as_deref(), Some("invalid_token"));
    assert_eq!(c.resource_metadata, None);
    // Another scheme between two Bearers keeps its parameters to itself.
    let c = parse_www_authenticate(&format!(
        r#"Bearer scope="one", DPoP resource_metadata="{REALM_B_PRM}", scope="dpop""#
    ))
    .unwrap();
    assert_eq!(c.scope.as_deref(), Some("one"));
    assert_eq!(c.resource_metadata, None);
}

#[test]
fn discovery_uses_the_selected_challenge_for_both_metadata_url_and_scope() {
    // Two Bearer challenges (as two joined fields) with distinct metadata URLs and scopes: the
    // first carries metadata, so its PRM is fetched and its scope is requested.
    let www = format!(
        r#"Bearer realm="a", resource_metadata="{REALM_A_PRM}", scope="read write", Bearer realm="b", resource_metadata="{REALM_B_PRM}", scope="admin""#
    );
    let net = Net::new();
    net.on(LINEAR_MCP, 401, Some(&www), "");
    net.on(LINEAR_PRM_URL, 200, None, LINEAR_PRM);
    net.on(LINEAR_AS_URL, 200, None, LINEAR_AS);
    let d = discover_on(&net, LINEAR_MCP).unwrap();
    assert_eq!(d.scopes, vec!["read", "write"]);
    assert!(
        net.sent_to(REALM_B_PRM).is_empty(),
        "realm b's metadata fetched"
    );
    // The first Bearer lacks a metadata URL: the second is selected whole (its URL and its
    // scope), and the first challenge's scope is not applied to the second's server.
    let www = format!(
        r#"Bearer realm="b", scope="admin", Bearer realm="a", resource_metadata="{REALM_A_PRM}", scope="read write""#
    );
    let net = Net::new();
    net.on(LINEAR_MCP, 401, Some(&www), "");
    net.on(LINEAR_PRM_URL, 200, None, LINEAR_PRM);
    net.on(LINEAR_AS_URL, 200, None, LINEAR_AS);
    let d = discover_on(&net, LINEAR_MCP).unwrap();
    assert_eq!(d.scopes, vec!["read", "write"]);
    assert_eq!(net.sent_to(REALM_A_PRM).len(), 1);
}
