// L6-WP06 flow tests (lanes/L6 WP06 RED list: authorize_carries_resource_and_s256,
// callback_iss_checked_when_advertised, token_bound_to_resource; owner brief: state, exact
// redirect, cross-provider callback, denied consent, expired or replayed code, missing scopes,
// long tokens, redaction).

use super::discovery::{discover, Discovered};
use super::fixtures::*;
use super::flow::*;
use super::registration::{fixed_metadata, resolve, Client};
use super::{store, McpAuthError};
use base64::Engine as _;
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::sync::Arc;

const LINEAR_TOKEN: &str = "https://mcp.linear.app/token";

fn linear() -> (Arc<Net>, Discovered) {
    let net = Net::new();
    serve_linear(&net);
    let d = discover(&NetHttp(net.clone()), &url(LINEAR_MCP), &fixed_metadata).unwrap();
    (net, d)
}

fn cimd() -> Client {
    Client::Public {
        kind: "cimd",
        client_id: super::CIMD_CLIENT_ID.to_string(),
    }
}

fn query(u: &str) -> HashMap<String, String> {
    url(u)
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn cb(req: &AuthRequest, extra: &str) -> Callback {
    parse_callback(&format!(
        "/oauth/callback?code=code-{MARK}&state={}{extra}",
        req.state
    ))
}

#[test]
fn authorize_carries_resource_and_s256() {
    let (_, d) = linear();
    let req = begin(d, cimd());
    assert!(req.url.starts_with("https://mcp.linear.app/authorize?"));
    let q = query(&req.url);
    assert_eq!(q["response_type"], "code");
    assert_eq!(
        q["client_id"],
        "https://citrate.ai/oauth/client/citrate-core.json"
    );
    assert_eq!(q["redirect_uri"], "http://127.0.0.1:8975/oauth/callback");
    assert_eq!(q["resource"], "https://mcp.linear.app/mcp");
    assert_eq!(q["scope"], "read write");
    assert_eq!(q["code_challenge_method"], "S256");
    let want = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(Sha256::digest(req.verifier().as_bytes()));
    assert_eq!(
        q["code_challenge"], want,
        "challenge = BASE64URL(SHA256(verifier))"
    );
    assert!(
        req.verifier().len() >= 43,
        "RFC 7636 minimum verifier length"
    );
    assert!(
        !req.url.contains(req.verifier()),
        "the verifier never leaves the device"
    );
}

#[test]
fn every_authorization_has_a_fresh_high_entropy_state() {
    let (_, d) = linear();
    let a = begin(d.clone(), cimd());
    let b = begin(d, cimd());
    assert_ne!(a.state, b.state);
    assert!(a.state.len() >= 43);
    assert_eq!(query(&a.url)["state"], a.state);
}

#[test]
fn a_wrong_or_missing_state_fails_closed() {
    let (_, d) = linear();
    let req = begin(d, cimd());
    let bad = parse_callback(&format!("/oauth/callback?code=c&state=x{}", req.state));
    assert_eq!(
        check_callback(&req, bad).unwrap_err(),
        McpAuthError::StateMismatch
    );
    let none = parse_callback("/oauth/callback?code=c");
    assert_eq!(
        check_callback(&req, none).unwrap_err(),
        McpAuthError::StateMismatch
    );
}

#[test]
fn callback_iss_checked_when_advertised() {
    let (_, d) = linear();
    let req = begin(d, cimd());
    // Linear advertises RFC 9207: a callback without `iss` is refused.
    assert_eq!(
        check_callback(&req, cb(&req, "")).unwrap_err(),
        McpAuthError::IssMismatch
    );
    let ok = cb(&req, "&iss=https%3A%2F%2Fmcp.linear.app");
    assert!(check_callback(&req, ok).unwrap().contains(MARK));
}

#[test]
fn a_callback_from_another_provider_is_rejected() {
    let (_, d) = linear();
    let req = begin(d, cimd());
    let notion = cb(&req, "&iss=https%3A%2F%2Fmcp.notion.com");
    assert_eq!(
        check_callback(&req, notion).unwrap_err(),
        McpAuthError::IssMismatch
    );
    // A server without RFC 9207 support (Atlassian) still has a present `iss` checked.
    let (_, d) = atlassian();
    assert!(!d.auth_server.iss_parameter_supported);
    let req = begin(d, cimd());
    assert!(check_callback(&req, cb(&req, &format!("&iss={ATLASSIAN_ISSUER}"))).is_ok());
    let foreign = cb(&req, "&iss=https%3A%2F%2Fmcp.linear.app");
    assert_eq!(
        check_callback(&req, foreign).unwrap_err(),
        McpAuthError::IssMismatch
    );
}

#[test]
fn denied_consent_ends_the_flow_and_stores_nothing() {
    let (net, d) = linear();
    let v = vault();
    let req = begin(d, cimd());
    let denied = parse_callback(&format!(
        "/oauth/callback?error=access_denied&state={}&iss=https://mcp.linear.app",
        req.state
    ));
    assert_eq!(
        complete(&NetHttp(net.clone()), &v, None, "linear", &req, denied).unwrap_err(),
        McpAuthError::Declined
    );
    assert!(net.sent_to(LINEAR_TOKEN).is_empty(), "nothing exchanged");
    assert_eq!(
        store::read(&v, "linear").unwrap_err(),
        McpAuthError::NotConnected
    );
    // A denial that does not carry the flow's state is a drive-by: it cannot end the flow.
    let driveby = parse_callback("/oauth/callback?error=access_denied&state=other");
    assert_eq!(
        check_callback(&req, driveby).unwrap_err(),
        McpAuthError::StateMismatch
    );
}

#[test]
fn an_expired_or_replayed_code_passes_the_servers_error_through() {
    let (net, d) = linear();
    let v = vault();
    net.on(
        LINEAR_TOKEN,
        400,
        None,
        &format!(
            r#"{{"error":"invalid_grant","error_description":"code code-{MARK} already used"}}"#
        ),
    );
    let req = begin(d, cimd());
    let err = complete(
        &NetHttp(net.clone()),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::TokenRejected("invalid_grant"));
    assert!(
        !err.to_string().contains(MARK),
        "the description (which echoes the code) is dropped"
    );
    assert_eq!(
        store::read(&v, "linear").unwrap_err(),
        McpAuthError::NotConnected
    );
    // A code that is not a plain OAuth error code is not passed through.
    assert_eq!(
        parse_grant(400, r#"{"error":"<script>"}"#).unwrap_err(),
        McpAuthError::TokenRejected(super::UNKNOWN_OAUTH_ERROR)
    );
    assert_eq!(
        parse_grant(500, "oops").unwrap_err(),
        McpAuthError::TokenRejected(super::UNKNOWN_OAUTH_ERROR)
    );
}

#[test]
fn the_token_request_carries_verifier_same_redirect_and_resource_and_no_secret() {
    let (net, d) = linear();
    let v = vault();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("1", true, Some(3600), Some("read write")),
    );
    let req = begin(d, cimd());
    let done = complete(
        &NetHttp(net.clone()),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    assert_eq!(done.client_kind, "cimd");
    assert!(done.missing_scopes.is_empty());
    let post = &net.sent_to(LINEAR_TOKEN)[0];
    assert_eq!(post.field("grant_type"), Some("authorization_code"));
    assert_eq!(post.field("code_verifier"), Some(req.verifier()));
    assert_eq!(
        post.field("redirect_uri"),
        Some(query(&req.url)["redirect_uri"].as_str())
    );
    assert_eq!(post.field("resource"), Some("https://mcp.linear.app/mcp"));
    assert_eq!(post.field("client_id"), Some(super::CIMD_CLIENT_ID));
    assert_eq!(post.field("client_secret"), None);
    assert!(post.basic.is_none());
}

#[test]
fn token_bound_to_resource() {
    let (net, d) = linear();
    let v = vault();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("1", true, Some(3600), None),
    );
    let req = begin(d, cimd());
    complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.resource, "https://mcp.linear.app/mcp");
    assert_eq!(rec.issuer, "https://mcp.linear.app");
    assert!(rec.serves(&url("https://mcp.linear.app/mcp")));
    assert!(!rec.serves(&url("https://mcp.notion.com/mcp")));
    assert!(rec.expires_at.is_some());
}

#[test]
fn missing_scopes_are_reported_without_failing_the_connect() {
    let (net, d) = linear();
    let v = vault();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("1", false, None, Some("read")),
    );
    let req = begin(d, cimd());
    let done = complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    assert_eq!(done.missing_scopes, vec!["write".to_string()]);
    assert_eq!(done.scope.as_deref(), Some("read"));
}

#[test]
fn a_non_bearer_or_empty_token_is_refused() {
    assert!(parse_grant(200, r#"{"access_token":"x","token_type":"mac"}"#).is_err());
    assert!(parse_grant(200, r#"{"access_token":"  ","token_type":"bearer"}"#).is_err());
    assert!(parse_grant(200, r#"{"token_type":"bearer"}"#).is_err());
    assert!(parse_grant(200, r#"{"access_token":"x","token_type":"bearer"}"#).is_ok());
}

// Codex #861 P2: a successful token reply must name its type, and it must be Bearer (ASCII
// case-insensitive); a missing, null or other type is refused with a fixed code.
#[test]
fn a_token_reply_without_an_explicit_bearer_type_is_refused() {
    for body in [
        r#"{"access_token":"FIXTURE-WP06-AT"}"#,
        r#"{"access_token":"FIXTURE-WP06-AT","token_type":null}"#,
        r#"{"access_token":"FIXTURE-WP06-AT","token_type":"mac"}"#,
        r#"{"access_token":"FIXTURE-WP06-AT","token_type":"DPoP"}"#,
        r#"{"access_token":"FIXTURE-WP06-AT","token_type":""}"#,
    ] {
        assert_eq!(
            parse_grant(200, body).unwrap_err(),
            McpAuthError::TokenRejected(NOT_BEARER),
            "{body}"
        );
    }
    for t in ["Bearer", "bearer", "BEARER"] {
        let body = format!(r#"{{"access_token":"FIXTURE-WP06-AT","token_type":"{t}"}}"#);
        assert!(parse_grant(200, &body).is_ok(), "{t}");
    }
    // Through a whole exchange: nothing is stored.
    let (net, d) = linear();
    let v = vault();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        r#"{"access_token":"FIXTURE-WP06-AT","refresh_token":"FIXTURE-WP06-RT"}"#,
    );
    let req = begin(d, cimd());
    let err = complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::TokenRejected(NOT_BEARER));
    assert_eq!(
        store::read(&v, "linear").unwrap_err(),
        McpAuthError::NotConnected
    );
}

// The relay passes GitHub's answer through unchanged, and GitHub sends a lowercase `bearer`.
#[test]
fn githubs_lowercase_bearer_type_is_accepted() {
    let body = r#"{"access_token":"FIXTURE-WP06-GH","token_type":"bearer","scope":"repo"}"#;
    let g = parse_grant(200, body).unwrap();
    assert_eq!(g.token_type.as_deref(), Some("bearer"));
}

// RFC 6749 section 5.1: an omitted `scope` means the requested scope was granted, so the record
// seals the requested scopes as granted (a later refresh answering with less is then a
// narrowing that can be computed against it).
#[test]
fn an_omitted_scope_seals_the_requested_scopes_as_granted() {
    let (net, d) = linear();
    let v = vault();
    net.on(LINEAR_TOKEN, 200, None, &token_json("1", true, None, None));
    let req = begin(d, cimd());
    assert_eq!(req.discovered.scopes, vec!["read", "write"]);
    let done = complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    assert_eq!(done.scope.as_deref(), Some("read write"));
    assert!(done.missing_scopes.is_empty() && !done.limited);
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.scope.as_deref(), Some("read write"));
    assert!(rec.missing_scopes.is_empty() && !rec.limited());
    // A server that names its scope still has its own answer sealed.
    let (net, d) = linear();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", false, None, Some("read")),
    );
    let req = begin(d, cimd());
    complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    assert_eq!(
        store::read(&v, "linear").unwrap().scope.as_deref(),
        Some("read")
    );
}

// An omitted scope on a provider with its own separator (Slack, comma) is sealed in that format.
#[test]
fn an_omitted_scope_is_sealed_with_the_providers_separator() {
    let (_, d) = linear();
    let mut req = begin(d, cimd());
    req.scope_sep = ",";
    let g = parse_grant(
        200,
        r#"{"access_token":"FIXTURE-WP06-AT","token_type":"Bearer"}"#,
    )
    .unwrap();
    assert_eq!(granted_scope(&req, &g).as_deref(), Some("read,write"));
    req.discovered.scopes.clear();
    assert_eq!(
        granted_scope(&req, &g),
        None,
        "nothing asked, nothing named"
    );
}

#[test]
fn a_fixed_client_exchanges_through_the_relay_with_resource_and_no_secret() {
    let net = Net::new();
    net.on(GITHUB_MCP, 401, Some(GITHUB_WWW), "");
    net.on(GITHUB_PRM_URL, 200, None, GITHUB_PRM);
    let v = vault();
    let d = discover(&NetHttp(net.clone()), &url(GITHUB_MCP), &fixed_metadata).unwrap();
    let client = resolve(&NetHttp(net.clone()), &v, &d.auth_server, &d.resource).unwrap();
    let req = begin(d, client);
    let q = query(&req.url);
    assert_eq!(
        q["client_id"],
        crate::connections::oauth_client::GITHUB_CLIENT_ID
    );
    assert_eq!(q["redirect_uri"], "http://127.0.0.1:8975/oauth/callback");
    assert_eq!(q["resource"], "https://api.githubcopilot.com/mcp");
    let relay = Relay::answering(vec![Ok(token_json("gh", false, None, Some("repo")))]);
    let done = complete(
        &NetHttp(net.clone()),
        &v,
        Some(&relay),
        "github",
        &req,
        cb(&req, ""),
    )
    .unwrap();
    assert_eq!(done.client_kind, "relay");
    let calls = relay.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "github");
    let body: serde_json::Value = serde_json::from_str(&calls[0].2).unwrap();
    assert_eq!(body["resource"], "https://api.githubcopilot.com/mcp");
    assert_eq!(body["redirect_uri"], "http://127.0.0.1:8975/oauth/callback");
    assert_eq!(body["code_verifier"], req.verifier());
    assert!(body.get("client_secret").is_none());
    assert!(
        net.sent().iter().all(|s| s.kind != "form"),
        "nothing posted to GitHub from the device"
    );
    // Without a Citrate session the relay cannot be used.
    let req2 = begin(
        discover(&NetHttp(net.clone()), &url(GITHUB_MCP), &fixed_metadata).unwrap(),
        resolve(
            &NetHttp(net.clone()),
            &v,
            &fixed_metadata("https://github.com/login/oauth", &url(GITHUB_MCP)).unwrap(),
            &url(GITHUB_MCP),
        )
        .unwrap(),
    );
    assert_eq!(
        complete(&NetHttp(net), &v, None, "github2", &req2, cb(&req2, "")).unwrap_err(),
        McpAuthError::NotSignedIn
    );
}

#[test]
fn long_tokens_seal_and_read_back_unchanged() {
    let (net, d) = linear();
    let v = vault();
    let at = format!("at-{MARK}-{}", "a".repeat(2500));
    let rt = format!("rt-{MARK}-{}", "r".repeat(4000));
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &serde_json::json!({"access_token": at, "refresh_token": rt, "token_type": "bearer"})
            .to_string(),
    );
    let req = begin(d, cimd());
    complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.access_token.expose(), at);
    assert_eq!(rec.refresh_token.as_ref().unwrap().expose(), rt);
}

#[test]
fn nothing_secret_appears_in_debug_output_or_errors() {
    let (net, d) = linear();
    let v = vault();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("1", true, Some(3600), None),
    );
    let req = begin(d, cimd());
    let dbg_req = format!("{req:?}");
    assert!(!dbg_req.contains(req.verifier()) && !dbg_req.contains(&req.state));
    let done = complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    assert!(!format!("{done:?}").contains(MARK));
    let rec = store::read(&v, "linear").unwrap();
    assert!(!format!("{rec:?}").contains(MARK));
    let reply = super::http::Reply {
        status: 200,
        www_authenticate: None,
        body: zeroize::Zeroizing::new(MARK.into()),
    };
    assert!(!format!("{reply:?}").contains(MARK));
}

/// L0-WP09j: remote MCP sign-in is on in this build. Turning it back off fails at compile time,
/// and the run-time switch is true whatever the environment.
#[test]
fn remote_mcp_sign_in_is_on_in_this_build() {
    const { assert!(super::MCP_REMOTE_AUTH) };
    assert!(super::mcp_remote_auth_enabled());
}

/// With sign-in on, a connect still stops before any network call or browser when the vault is
/// locked: nothing could be sealed.
#[test]
fn connect_with_a_locked_vault_stops_before_any_network_call() {
    let net = Net::new();
    serve_linear(&net);
    let v = vault();
    v.lock();
    let err = connect(
        &NetHttp(net.clone()),
        &v,
        None,
        "linear",
        &url(LINEAR_MCP),
        |_| panic!("no browser"),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::Vault);
    assert!(net.sent().is_empty(), "no network call with a locked vault");
}

/// With sign-in on, a connector id that is not a valid slot name is refused the same way.
#[test]
fn connect_with_a_bad_connector_id_stops_before_any_network_call() {
    let net = Net::new();
    serve_linear(&net);
    let v = vault();
    for bad in ["", "Linear", "../x", "-x"] {
        let out = connect(
            &NetHttp(net.clone()),
            &v,
            None,
            bad,
            &url(LINEAR_MCP),
            |_| panic!("no browser"),
        );
        assert!(out.is_err(), "{bad}");
    }
    assert!(
        net.sent().is_empty(),
        "no network call for a bad connector id"
    );
}

#[test]
fn the_mcp_callback_parser_keeps_iss_and_callbacks_without_it_still_parse() {
    let p = parse_callback("/oauth/callback?code=c&state=s&iss=https%3A%2F%2Fmcp.linear.app");
    assert_eq!(p.iss.as_deref(), Some("https://mcp.linear.app"));
    assert!(p.is_for("s"));
    let old = parse_callback("/oauth/callback?code=c&state=s");
    assert_eq!(old.iss, None);
    assert_eq!(old.code.as_deref().map(String::as_str), Some("c"));
}

#[test]
fn slack_v2_user_takes_the_user_scopes_in_scope_comma_joined() {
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
    let d = discover(&NetHttp(net.clone()), &url(SLACK_MCP), &fixed_metadata).unwrap();
    let client = resolve(&NetHttp(net), &vault(), &d.auth_server, &d.resource).unwrap();
    assert_eq!(client.kind(), "relay");
    assert_eq!(client.client_id(), "12717982880023.12719622703127");
    let req = begin(d, client);
    assert!(req
        .url
        .starts_with("https://slack.com/oauth/v2_user/authorize?"));
    let q = query(&req.url);
    assert_eq!(
        q["scope"],
        "search:read.public,channels:read,channels:history,users:read"
    );
    assert!(!q.contains_key("user_scope"), "v2_user rejects user_scope");
    assert_eq!(q["redirect_uri"], "https://auth.citrate.ai/oauth/callback");
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["resource"], "https://mcp.slack.com");
    assert_eq!(
        req.discovered.scopes.len(),
        4,
        "the row's scopes are the requested set"
    );
}

fn slack_request() -> (Arc<Net>, AuthRequest) {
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
    let d = discover(&NetHttp(net.clone()), &url(SLACK_MCP), &fixed_metadata).unwrap();
    let client = resolve(&NetHttp(net.clone()), &vault(), &d.auth_server, &d.resource).unwrap();
    (net, begin(d, client))
}

#[test]
fn a_slack_relay_user_token_connects() {
    let (net, req) = slack_request();
    let v = vault();
    let relay = Relay::answering(vec![Ok(slack_token_json(
        "s",
        Some("search:read.public,channels:read,channels:history,users:read"),
    ))]);
    let done = complete(
        &NetHttp(net.clone()),
        &v,
        Some(&relay),
        "slack",
        &req,
        cb(&req, ""),
    )
    .unwrap();
    assert_eq!(done.client_kind, "relay");
    assert!(!done.limited);
    let rec = store::read(&v, "slack").unwrap();
    assert_eq!(rec.access_token.expose(), format!("at-{MARK}-s"));
    assert_eq!(relay.calls().len(), 1, "no revoke for a stored grant");
    // The same answer is not a usable type for any other client.
    assert!(parse_grant(200, &slack_token_json("s", None)).is_err());
    assert!(parse_grant_for(&cimd(), 200, &slack_token_json("s", None)).is_err());
    assert!(parse_grant_for(&req.client, 200, &slack_token_json("s", None)).is_ok());
}

#[test]
fn a_slack_relay_token_under_authed_user_connects() {
    let (net, req) = slack_request();
    let v = vault();
    let relay = Relay::answering(vec![Ok(slack_authed_user_json(
        "u",
        Some("search:read.public,channels:read,channels:history,users:read"),
    ))]);
    let done = complete(
        &NetHttp(net.clone()),
        &v,
        Some(&relay),
        "slack",
        &req,
        cb(&req, ""),
    )
    .unwrap();
    assert_eq!(done.client_kind, "relay");
    assert!(!done.limited, "authed_user.scope is the granted scope");
    let rec = store::read(&v, "slack").unwrap();
    assert_eq!(rec.access_token.expose(), format!("at-{MARK}-u"));
    assert_eq!(
        rec.refresh_token.unwrap().expose(),
        format!("rt-{MARK}-u"),
        "the authed_user refresh token is kept"
    );
    assert!(rec.expires_at.is_some(), "authed_user.expires_in is read");
    assert_eq!(relay.calls().len(), 1, "no revoke for a stored grant");
    // Only the Slack relay row reads authed_user: the shape is no grant for any other client.
    let body = slack_authed_user_json("u", Some("users:read"));
    assert!(parse_grant(200, &body).is_err());
    assert!(parse_grant_for(&cimd(), 200, &body).is_err());
    assert!(parse_grant_for(&req.client, 200, &body).is_ok());
    // authed_user without a usable token is still no grant.
    assert!(parse_grant_for(
        &req.client,
        200,
        r#"{"ok":true,"authed_user":{"id":"U1","scope":"users:read","access_token":"  "}}"#
    )
    .is_err());
}

#[test]
fn a_slack_answer_with_tokens_in_two_places_is_refused_and_revoked() {
    let (net, req) = slack_request();
    let v = vault();
    let mut both: serde_json::Value =
        serde_json::from_str(&slack_token_json("top", Some("users:read"))).unwrap();
    both["authed_user"] = serde_json::json!({
        "id": "U1",
        "token_type": "user",
        "access_token": format!("at-{MARK}-nested"),
        "scope": "users:read",
    });
    let relay = Relay::answering(vec![
        Ok(both.to_string()),
        Ok("{\"revoked\":true}".into()),
        Ok("{\"revoked\":true}".into()),
        Ok("{\"revoked\":true}".into()),
    ]);
    let err = complete(
        &NetHttp(net.clone()),
        &v,
        Some(&relay),
        "slack",
        &req,
        cb(&req, ""),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::TokenRejected("ambiguous_grant"));
    assert!(store::read(&v, "slack").is_err(), "nothing stored");
    let revoked: Vec<String> = relay.calls()[1..]
        .iter()
        .map(|c| {
            assert_eq!(
                c.1,
                crate::connections::oauth_client::relay::RelayOp::Revoke
            );
            let b: serde_json::Value = serde_json::from_str(&c.2).unwrap();
            b["token"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(
        revoked,
        vec![
            format!("rt-{MARK}-top"),
            format!("at-{MARK}-top"),
            format!("at-{MARK}-nested"),
        ],
        "every token in the answer is revoked"
    );
    assert_eq!(
        parse_grant_for(&req.client, 200, &both.to_string()).unwrap_err(),
        McpAuthError::TokenRejected("ambiguous_grant")
    );
    // A top-level refresh token beside an authed_user access token is not that grant's either.
    let mut split: serde_json::Value =
        serde_json::from_str(&slack_authed_user_json("split", Some("users:read"))).unwrap();
    split["refresh_token"] = format!("rt-{MARK}-other").into();
    assert_eq!(
        parse_grant_for(&req.client, 200, &split.to_string()).unwrap_err(),
        McpAuthError::TokenRejected("ambiguous_grant")
    );
}

#[test]
fn a_user_token_type_for_another_client_is_refused_and_revoked() {
    // GitHub's fixed relay row: a "user" answer is not a Bearer token for it.
    let net = Net::new();
    net.on(GITHUB_MCP, 401, Some(GITHUB_WWW), "");
    net.on(GITHUB_PRM_URL, 200, None, GITHUB_PRM);
    let v = vault();
    let d = discover(&NetHttp(net.clone()), &url(GITHUB_MCP), &fixed_metadata).unwrap();
    let client = resolve(&NetHttp(net.clone()), &v, &d.auth_server, &d.resource).unwrap();
    let req = begin(d, client);
    let relay = Relay::answering(vec![
        Ok(slack_token_json("gh", Some("repo"))),
        Ok("{\"revoked\":true}".into()),
        Ok("{\"revoked\":true}".into()),
    ]);
    let err = complete(
        &NetHttp(net.clone()),
        &v,
        Some(&relay),
        "github",
        &req,
        cb(&req, ""),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::TokenRejected(NOT_BEARER));
    assert!(store::read(&v, "github").is_err(), "nothing stored");
    let calls = relay.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[1].1,
        crate::connections::oauth_client::relay::RelayOp::Revoke
    );
    let first: serde_json::Value = serde_json::from_str(&calls[1].2).unwrap();
    let second: serde_json::Value = serde_json::from_str(&calls[2].2).unwrap();
    assert_eq!(first["token"], format!("rt-{MARK}-gh"), "refresh first");
    assert_eq!(second["token"], format!("at-{MARK}-gh"), "then access");
    // A direct client's non-Bearer 2xx is revoked at its revocation endpoint the same way.
    let net = Net::new();
    serve(
        &net,
        NOTION_MCP,
        NOTION_WWW,
        NOTION_PRM_URL,
        NOTION_PRM,
        NOTION_AS_URL,
        NOTION_AS,
    );
    let notion_token = "https://mcp.notion.com/token";
    net.on(
        notion_token,
        200,
        None,
        &format!(
            r#"{{"access_token":"at-{MARK}-m","refresh_token":"rt-{MARK}-m","token_type":"mac"}}"#
        ),
    );
    let d = discover(&NetHttp(net.clone()), &url(NOTION_MCP), &fixed_metadata).unwrap();
    let req = begin(d, cimd());
    let err = complete(
        &NetHttp(net.clone()),
        &v,
        None,
        "notion",
        &req,
        cb(&req, "&iss=https://mcp.notion.com"),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::TokenRejected(NOT_BEARER));
    assert!(store::read(&v, "notion").is_err());
    let posts = net.sent_to(notion_token);
    assert_eq!(posts.len(), 3, "exchange, then two revokes");
    assert_eq!(posts[1].field("token_type_hint"), Some("refresh_token"));
    assert_eq!(
        posts[2].field("token"),
        Some(format!("at-{MARK}-m").as_str())
    );
}

#[test]
fn a_granted_subset_is_stored_as_limited_with_the_missing_scopes() {
    let (net, d) = linear();
    let v = vault();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("1", false, None, Some("read")),
    );
    let req = begin(d, cimd());
    let done = complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    assert!(done.limited);
    let rec = store::read(&v, "linear").unwrap();
    assert!(rec.limited());
    assert_eq!(rec.missing_scopes, vec!["write".to_string()]);
}

#[test]
fn a_full_grant_or_an_unstated_scope_is_not_limited_and_slack_commas_are_understood() {
    let (net, d) = linear();
    let v = vault();
    net.on(LINEAR_TOKEN, 200, None, &token_json("1", false, None, None));
    let req = begin(d, cimd());
    let done = complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    assert!(
        !done.limited && done.missing_scopes.is_empty(),
        "absent scope = as requested"
    );
    assert_eq!(split_scopes("a b\td", " "), vec!["a", "b", "d"]);
    assert_eq!(split_scopes("a,b, c", ","), vec!["a", "b", "c"]);
}

#[test]
fn none_of_the_requested_scopes_granted_is_refused_and_the_token_revoked() {
    let net = Net::new();
    serve(
        &net,
        NOTION_MCP,
        NOTION_WWW,
        NOTION_PRM_URL,
        NOTION_PRM,
        NOTION_AS_URL,
        NOTION_AS,
    );
    let notion_token = "https://mcp.notion.com/token";
    net.on(
        notion_token,
        200,
        None,
        &token_json("n", true, Some(3600), Some("something_else")),
    );
    let v = vault();
    let d = discover(&NetHttp(net.clone()), &url(NOTION_MCP), &fixed_metadata).unwrap();
    let req = begin(d, cimd());
    let err = complete(
        &NetHttp(net.clone()),
        &v,
        None,
        "notion",
        &req,
        cb(&req, "&iss=https://mcp.notion.com"),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::ScopesDenied);
    assert_eq!(
        store::read(&v, "notion").unwrap_err(),
        McpAuthError::NotConnected,
        "nothing stored"
    );
    // Notion's revocation endpoint is its token URL: the POSTs after the exchange are the
    // revokes (refresh token, then access token).
    let posts = net.sent_to(notion_token);
    assert_eq!(posts.len(), 3);
    assert_eq!(
        posts[2].field("token"),
        Some(format!("at-{MARK}-n").as_str())
    );
    assert_eq!(posts[2].field("token_type_hint"), Some("access_token"));
    assert!(!err.to_string().contains(MARK));
}

fn atlassian() -> (Arc<Net>, Discovered) {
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
    let d = discover(&NetHttp(net.clone()), &url(ATLASSIAN_MCP), &fixed_metadata).unwrap();
    (net, d)
}

// Codex #861 P1: a CIMD or DCR client shares the loopback redirect across issuers, so a
// matching `state` alone never lets a code be exchanged; `iss` is required even when the server
// does not advertise RFC 9207.
#[test]
fn an_issuer_less_callback_is_never_exchanged_for_a_shared_redirect_client() {
    let atlassian_token = "https://auth.atlassian.com/VCeDsk8ZHncYF1g234fKtc4lNipbBhu3/token";
    let dcr = Client::Public {
        kind: "dcr",
        client_id: "dcr-FIXTURE-WP06".into(),
    };
    for client in [cimd(), dcr] {
        let (net, d) = atlassian();
        net.on(
            atlassian_token,
            200,
            None,
            &token_json("x", true, Some(3600), None),
        );
        assert!(!d.auth_server.iss_parameter_supported, "not advertised");
        let v = vault();
        let req = begin(d, client);
        assert!(iss_required(&req));
        // Another authorization server (one the member also uses, sending no `iss`) answers on
        // the shared loopback with this request's `state`: its code must not reach Atlassian's
        // token endpoint with this request's verifier.
        let err = complete(
            &NetHttp(net.clone()),
            &v,
            None,
            "atlassian",
            &req,
            cb(&req, ""),
        )
        .unwrap_err();
        assert_eq!(err, McpAuthError::IssMismatch);
        assert!(net.sent_to(atlassian_token).is_empty(), "nothing exchanged");
        assert_eq!(
            store::read(&v, "atlassian").unwrap_err(),
            McpAuthError::NotConnected
        );
        // The same callback naming Atlassian as its issuer is exchanged.
        let ok = complete(
            &NetHttp(net.clone()),
            &v,
            None,
            "atlassian",
            &req,
            cb(&req, &format!("&iss={ATLASSIAN_ISSUER}")),
        );
        assert!(ok.is_ok(), "{ok:?}");
        assert_eq!(net.sent_to(atlassian_token).len(), 1);
    }
    // A fixed relay client (GitHub, no RFC 9207) is exempt: its code goes only to the relay's
    // GitHub row, never to a token endpoint a metadata document named.
    let net = Net::new();
    net.on(GITHUB_MCP, 401, Some(GITHUB_WWW), "");
    net.on(GITHUB_PRM_URL, 200, None, GITHUB_PRM);
    let d = discover(&NetHttp(net.clone()), &url(GITHUB_MCP), &fixed_metadata).unwrap();
    let client = resolve(&NetHttp(net), &vault(), &d.auth_server, &d.resource).unwrap();
    let req = begin(d, client);
    assert!(!iss_required(&req));
    assert!(check_callback(&req, cb(&req, "")).is_ok());
}

// Codex #861 P2: the browser is pointed only at the validated issuer's host (or the provider
// matrix's authorize host), over https, never at a local or non-global address literal.
#[test]
fn the_browser_is_opened_only_on_the_issuers_origin() {
    let (_, d) = linear();
    assert_eq!(check_browser_url(&begin(d.clone(), cimd())), Ok(()));
    // Slack's authorize page is on slack.com, listed for issuer mcp.slack.com in the matrix.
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
    let sd = discover(&NetHttp(net.clone()), &url(SLACK_MCP), &fixed_metadata).unwrap();
    let slack = resolve(&NetHttp(net), &vault(), &sd.auth_server, &sd.resource).unwrap();
    assert_eq!(check_browser_url(&begin(sd, slack)), Ok(()));
    for (endpoint, want) in [
        (
            "https://login.example.net/authorize",
            McpAuthError::BadMetadata("authorization_endpoint"),
        ),
        (
            "https://mcp.linear.app.example.net/authorize",
            McpAuthError::BadMetadata("authorization_endpoint"),
        ),
        // slack.com is listed for Slack's issuer only, not for Linear's.
        (
            "https://slack.com/oauth/v2_user/authorize",
            McpAuthError::BadMetadata("authorization_endpoint"),
        ),
        ("http://mcp.linear.app/authorize", McpAuthError::InsecureUrl),
        (
            "https://user@mcp.linear.app/authorize",
            McpAuthError::InsecureUrl,
        ),
        ("https://10.0.0.5/authorize", McpAuthError::PrivateAddress),
        (
            "https://169.254.169.254/authorize",
            McpAuthError::PrivateAddress,
        ),
        ("https://[::1]/authorize", McpAuthError::PrivateAddress),
        ("https://[fd00::1]/authorize", McpAuthError::PrivateAddress),
        ("https://localhost/authorize", McpAuthError::PrivateAddress),
    ] {
        let mut bad = d.clone();
        bad.auth_server.authorization_endpoint = url::Url::parse(endpoint).unwrap();
        assert_eq!(
            check_browser_url(&begin(bad, cimd())),
            Err(want),
            "{endpoint}"
        );
    }
}

// Codex #861 P2: an error field is mapped to a fixed identifier; an opaque lowercase credential
// echoed there never reaches an error, a Display string or a Debug string.
#[test]
fn an_opaque_lowercase_credential_in_an_error_field_is_discarded() {
    let echoed = "fixturewp06credential7c1d9e";
    let (net, d) = linear();
    let req = begin(d, cimd());
    let err = check_callback(
        &req,
        parse_callback(&format!(
            "/oauth/callback?error={echoed}&state={}&iss=https://mcp.linear.app",
            req.state
        )),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::TokenRejected(super::UNKNOWN_OAUTH_ERROR));
    assert!(!format!("{err} {err:?}").contains(echoed));
    net.on(
        LINEAR_TOKEN,
        400,
        None,
        &format!(r#"{{"error":"{echoed}"}}"#),
    );
    let err = complete(
        &NetHttp(net),
        &vault(),
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::TokenRejected(super::UNKNOWN_OAUTH_ERROR));
    assert!(!format!("{err} {err:?}").contains(echoed));
}

/// Send one raw request line to the loopback on `port`; the status line answered.
fn hit_loopback(port: u16, target: &str) -> String {
    use std::io::{Read as _, Write as _};
    let mut s = std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
    s.write_all(format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
        .unwrap();
    let mut resp = String::new();
    let _ = s.read_to_string(&mut resp);
    resp.lines().next().unwrap_or("").to_string()
}

/// Run one flow over a real loopback listener: `targets` are sent in order (the flow's `state`
/// substituted for `{state}`), and the callback the listener hands over is completed.
fn over_listener(
    v: &crate::custody::CustodyVault,
    targets: &[&str],
) -> (Result<Connected, McpAuthError>, Vec<String>, Arc<Net>) {
    over_listener_within(v, targets, std::time::Duration::from_secs(10))
}

/// [`over_listener`] with the listener's `timeout`.
fn over_listener_within(
    v: &crate::custody::CustodyVault,
    targets: &[&str],
    timeout: std::time::Duration,
) -> (Result<Connected, McpAuthError>, Vec<String>, Arc<Net>) {
    let (net, d) = linear();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("1", true, Some(3600), None),
    );
    let req = begin(d, cimd());
    let listener = crate::connections::ConnectionListener::bind_on(0).unwrap();
    let port = listener.port();
    let targets: Vec<String> = targets
        .iter()
        .map(|t| t.replace("{state}", &req.state))
        .collect();
    let h = std::thread::spawn(move || {
        targets
            .iter()
            .map(|t| hit_loopback(port, t))
            .collect::<Vec<_>>()
    });
    let out = await_callback(listener, timeout, &req.state)
        .and_then(|cb| complete(&NetHttp(net.clone()), v, None, "linear", &req, cb));
    (out, h.join().unwrap(), net)
}

// Codex #861 P2: the listener keeps the error identifier and `iss`; state and `iss` are checked
// on both outcomes; only `access_denied` is Declined.
#[test]
fn the_loopback_listener_keeps_error_and_iss_for_the_flow() {
    let linear_iss = "iss=https%3A%2F%2Fmcp.linear.app";
    let v = vault();
    // A provider failure is not the member declining.
    let (out, statuses, net) = over_listener(
        &v,
        &[&format!(
            "/oauth/callback?error=server_error&state={{state}}&{linear_iss}"
        )],
    );
    assert_eq!(
        out.unwrap_err(),
        McpAuthError::TokenRejected("server_error")
    );
    assert!(statuses[0].contains("200"), "{statuses:?}");
    assert!(net.sent_to(LINEAR_TOKEN).is_empty());
    let (out, _, _) = over_listener(
        &v,
        &[&format!(
            "/oauth/callback?error=temporarily_unavailable&state={{state}}&{linear_iss}"
        )],
    );
    assert_eq!(
        out.unwrap_err(),
        McpAuthError::TokenRejected("temporarily_unavailable")
    );
    // An error from another issuer is not accepted as a decline.
    let (out, _, _) = over_listener(
        &v,
        &["/oauth/callback?error=access_denied&state={state}&iss=https%3A%2F%2Fmcp.notion.com"],
    );
    assert_eq!(out.unwrap_err(), McpAuthError::IssMismatch);
    // Linear advertises RFC 9207: an error without `iss` is refused too.
    let (out, _, _) = over_listener(&v, &["/oauth/callback?error=access_denied&state={state}"]);
    assert_eq!(out.unwrap_err(), McpAuthError::IssMismatch);
    // A wrong-state error is a drive-by (400, ignored); the real decline then ends the flow.
    let (out, statuses, _) = over_listener(
        &v,
        &[
            &format!("/oauth/callback?error=access_denied&state=guess&{linear_iss}"),
            &format!("/oauth/callback?error=access_denied&state={{state}}&{linear_iss}"),
        ],
    );
    assert_eq!(out.unwrap_err(), McpAuthError::Declined);
    assert!(statuses[0].contains("400"), "{statuses:?}");
    assert!(statuses[1].contains("200"), "{statuses:?}");
    // The code path keeps `iss` too and completes.
    let (out, _, net) = over_listener(
        &v,
        &[&format!(
            "/oauth/callback?code=code-{MARK}&state={{state}}&{linear_iss}"
        )],
    );
    assert!(out.is_ok(), "{out:?}");
    assert_eq!(net.sent_to(LINEAR_TOKEN).len(), 1, "exchanged once");
}

// Codex #861 round 2 P2: one parser serves the listener and the tests. A callback for this flow
// that carries both outcomes, or repeats `iss`, `code` or `error`, is refused before any token
// request; a repeated `state` is for no request.
#[test]
fn an_ambiguous_callback_is_refused_before_any_token_request() {
    let iss = "iss=https%3A%2F%2Fmcp.linear.app";
    let other = "iss=https%3A%2F%2Fmcp.notion.com";
    let v = vault();
    for target in [
        format!("/oauth/callback?code=code-{MARK}&error=access_denied&state={{state}}&{iss}"),
        format!("/oauth/callback?error=access_denied&code=code-{MARK}&state={{state}}&{iss}"),
        format!("/oauth/callback?code=&error=server_error&state={{state}}&{iss}"),
        format!("/oauth/callback?code=code-{MARK}&state={{state}}&{iss}&{other}"),
        format!("/oauth/callback?code=code-{MARK}&state={{state}}&{other}&{iss}"),
        format!("/oauth/callback?code=code-{MARK}&state={{state}}&{iss}&{iss}"),
        format!("/oauth/callback?code=code-{MARK}-a&code=code-{MARK}-b&state={{state}}&{iss}"),
        format!("/oauth/callback?error=access_denied&error=server_error&state={{state}}&{iss}"),
    ] {
        let (out, statuses, net) = over_listener(&v, &[&target]);
        assert_eq!(
            out.unwrap_err(),
            McpAuthError::AmbiguousCallback,
            "{target}"
        );
        assert!(statuses[0].contains("200"), "{target}: {statuses:?}");
        assert!(
            net.sent_to(LINEAR_TOKEN).is_empty(),
            "{target}: no token request"
        );
        assert!(
            net.sent().iter().all(|r| !r.url.contains("/token")),
            "{target}: nothing sent to any token endpoint"
        );
    }
    assert_eq!(
        store::read(&v, "linear").unwrap_err(),
        McpAuthError::NotConnected
    );
    // A repeated `state` binds the callback to no request: 400, the listener keeps waiting, and
    // the flow times out with nothing exchanged.
    let (out, statuses, net) = over_listener_within(
        &v,
        &[&format!(
            "/oauth/callback?code=code-{MARK}&state={{state}}&state={{state}}&{iss}"
        )],
        std::time::Duration::from_millis(1500),
    );
    assert_eq!(out.unwrap_err(), McpAuthError::Timeout);
    assert!(statuses[0].contains("400"), "{statuses:?}");
    assert!(net.sent_to(LINEAR_TOKEN).is_empty());
    // A drive-by that does not know `state` cannot end the flow by being ambiguous; the real
    // callback after it completes, and is exchanged once.
    let (out, statuses, net) = over_listener(
        &v,
        &[
            &format!("/oauth/callback?code=x&error=access_denied&state=guess&{iss}"),
            &format!("/oauth/callback?code=code-{MARK}&state={{state}}&{iss}"),
        ],
    );
    assert!(out.is_ok(), "{out:?}");
    assert!(statuses[0].contains("400"), "{statuses:?}");
    assert_eq!(net.sent_to(LINEAR_TOKEN).len(), 1);
}

#[test]
fn check_callback_refuses_ambiguity_after_state_and_before_iss() {
    let (_, d) = linear();
    let req = begin(d, cimd());
    let both = parse_callback(&format!(
        "/oauth/callback?code=c&error=access_denied&state={}&iss=https://mcp.linear.app",
        req.state
    ));
    assert_eq!(
        check_callback(&req, both).unwrap_err(),
        McpAuthError::AmbiguousCallback
    );
    // Ambiguity is not reported to a callback that is not for this flow.
    let foreign = parse_callback("/oauth/callback?code=c&error=access_denied&state=other");
    assert_eq!(
        check_callback(&req, foreign).unwrap_err(),
        McpAuthError::StateMismatch
    );
    let twice = parse_callback(&format!(
        "/oauth/callback?code=c&state={0}&state={0}&iss=https://mcp.linear.app",
        req.state
    ));
    assert!(!twice.is_for(&req.state));
    assert_eq!(
        check_callback(&req, twice).unwrap_err(),
        McpAuthError::StateMismatch
    );
    // One of each is fine, in any order.
    let ok = parse_callback(&format!(
        "/oauth/callback?iss=https://mcp.linear.app&state={}&code=c",
        req.state
    ));
    assert_eq!(check_callback(&req, ok).unwrap().as_str(), "c");
}

// Codex #861 P2: when none of the scopes are granted, the refresh token is revoked too.
#[test]
fn none_granted_revokes_the_refresh_token_then_the_access_token() {
    let net = Net::new();
    serve(
        &net,
        NOTION_MCP,
        NOTION_WWW,
        NOTION_PRM_URL,
        NOTION_PRM,
        NOTION_AS_URL,
        NOTION_AS,
    );
    let notion_token = "https://mcp.notion.com/token";
    // token_json(.., true, ..) includes a refresh token.
    net.on(
        notion_token,
        200,
        None,
        &token_json("n", true, Some(3600), Some("something_else")),
    );
    let d = discover(&NetHttp(net.clone()), &url(NOTION_MCP), &fixed_metadata).unwrap();
    let req = begin(d.clone(), cimd());
    let err = complete(
        &NetHttp(net.clone()),
        &vault(),
        None,
        "notion",
        &req,
        cb(&req, "&iss=https://mcp.notion.com"),
    )
    .unwrap_err();
    assert_eq!(err, McpAuthError::ScopesDenied);
    let posts = net.sent_to(notion_token);
    assert_eq!(posts.len(), 3, "exchange, refresh revoke, access revoke");
    assert_eq!(posts[1].field("token_type_hint"), Some("refresh_token"));
    assert_eq!(
        posts[1].field("token"),
        Some(format!("rt-{MARK}-n").as_str())
    );
    assert_eq!(posts[2].field("token_type_hint"), Some("access_token"));
    assert_eq!(
        posts[2].field("token"),
        Some(format!("at-{MARK}-n").as_str())
    );
    assert!(posts[1..]
        .iter()
        .all(|p| p.field("client_id") == Some(super::CIMD_CLIENT_ID)));
    // Without a refresh token only the access token is revoked.
    let net2 = Net::new();
    net2.on(
        notion_token,
        200,
        None,
        &token_json("m", false, None, Some("something_else")),
    );
    let req = begin(d, cimd());
    assert_eq!(
        complete(
            &NetHttp(net2.clone()),
            &vault(),
            None,
            "notion",
            &req,
            cb(&req, "&iss=https://mcp.notion.com"),
        )
        .unwrap_err(),
        McpAuthError::ScopesDenied
    );
    let posts = net2.sent_to(notion_token);
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[1].field("token_type_hint"), Some("access_token"));
    // A fixed client revokes both through the relay.
    let net3 = Net::new();
    net3.on(GITHUB_MCP, 401, Some(GITHUB_WWW), "");
    net3.on(GITHUB_PRM_URL, 200, None, GITHUB_PRM);
    let gd = discover(&NetHttp(net3.clone()), &url(GITHUB_MCP), &fixed_metadata).unwrap();
    let gh = resolve(
        &NetHttp(net3.clone()),
        &vault(),
        &gd.auth_server,
        &gd.resource,
    )
    .unwrap();
    let mut gd = gd;
    gd.scopes = vec!["repo".into()];
    let req = begin(gd, gh);
    let relay = Relay::answering(vec![
        Ok(token_json("g", true, None, Some("gist"))),
        Ok(r#"{"revoked":true}"#.into()),
        Ok(r#"{"revoked":true}"#.into()),
    ]);
    assert_eq!(
        complete(
            &NetHttp(net3),
            &vault(),
            Some(&relay),
            "github",
            &req,
            cb(&req, "")
        )
        .unwrap_err(),
        McpAuthError::ScopesDenied
    );
    let calls = relay.calls();
    assert_eq!(calls.len(), 3);
    assert!(calls[1..]
        .iter()
        .all(|c| c.1 == crate::connections::oauth_client::relay::RelayOp::Revoke));
    assert!(calls[1].2.contains(&format!("rt-{MARK}-g")));
    assert!(calls[2].2.contains(&format!("at-{MARK}-g")));
}

// Codex #861 P2: the relay contract carries no OAuth error identifier, so a rejected
// fixed-client exchange (an expired or replayed code included) is the fixed `relay_rejected`;
// nothing is stored and no relay text is kept.
#[test]
fn a_fixed_client_rejection_is_relay_rejected_and_stores_nothing() {
    use crate::connections::oauth_client::relay::RelayError;
    let net = Net::new();
    net.on(GITHUB_MCP, 401, Some(GITHUB_WWW), "");
    net.on(GITHUB_PRM_URL, 200, None, GITHUB_PRM);
    let v = vault();
    let d = discover(&NetHttp(net.clone()), &url(GITHUB_MCP), &fixed_metadata).unwrap();
    let client = resolve(&NetHttp(net.clone()), &v, &d.auth_server, &d.resource).unwrap();
    for (relay_answer, want) in [
        (
            RelayError::Rejected(502),
            McpAuthError::TokenRejected("relay_rejected"),
        ),
        (
            RelayError::Rejected(400),
            McpAuthError::TokenRejected("relay_rejected"),
        ),
        (RelayError::NotSignedIn, McpAuthError::NotSignedIn),
        (RelayError::RateLimited, McpAuthError::RateLimited),
        (RelayError::Network, McpAuthError::Network),
    ] {
        let req = begin(d.clone(), client.clone());
        let relay = Relay::answering(vec![Err(relay_answer)]);
        let err = complete(
            &NetHttp(net.clone()),
            &v,
            Some(&relay),
            "github",
            &req,
            cb(&req, ""),
        )
        .unwrap_err();
        assert_eq!(err, want, "{relay_answer:?}");
        assert_eq!(
            store::read(&v, "github").unwrap_err(),
            McpAuthError::NotConnected
        );
    }
}

// Codex #861 P2: a space-delimited provider's scope token may contain a comma; it is one scope.
#[test]
fn a_comma_bearing_scope_is_one_token_for_a_space_delimited_provider() {
    let (net, d) = linear();
    assert_eq!(d.scopes, vec!["read".to_string(), "write".to_string()]);
    let req = begin(d.clone(), cimd());
    assert_eq!(req.scope_sep, " ");
    // `read,write` is one scope that is neither `read` nor `write`: nothing requested was
    // granted, so the connect is refused rather than marked fully authorized.
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("1", false, None, Some("read,write")),
    );
    let v = vault();
    assert_eq!(
        complete(
            &NetHttp(net.clone()),
            &v,
            None,
            "linear",
            &req,
            cb(&req, "&iss=https://mcp.linear.app"),
        )
        .unwrap_err(),
        McpAuthError::ScopesDenied
    );
    // `read write,archive` grants `read` and a scope named `write,archive`: `write` is missing.
    let net = Net::new();
    serve_linear(&net);
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", false, None, Some("read write,archive")),
    );
    let req = begin(d, cimd());
    let done = complete(
        &NetHttp(net),
        &v,
        None,
        "linear",
        &req,
        cb(&req, "&iss=https://mcp.linear.app"),
    )
    .unwrap();
    assert!(done.limited);
    assert_eq!(done.missing_scopes, vec!["write".to_string()]);
    assert_eq!(split_scopes("read,archive", " "), vec!["read,archive"]);
}

// Review #861 P3: the relay bodies carry the code, verifier and tokens; they are serialized from
// borrowed fields into a buffer presized for the worst case, never through a plain String.
#[test]
fn the_relay_bodies_are_built_in_presized_buffers() {
    // Control characters are the worst case for JSON escaping (six bytes each).
    let code = format!("{}{MARK}", "\u{1}".repeat(500));
    let verifier = "\u{2}".repeat(128);
    let redirect = "https://auth.citrate.ai/oauth/callback";
    let resource = "https://api.githubcopilot.com/mcp";
    let body = relay_token_body(&code, &verifier, redirect, resource).unwrap();
    let strings = code.len() + verifier.len() + redirect.len() + resource.len();
    assert_eq!(
        body.capacity(),
        6 * strings + super::http::JSON_FRAMING,
        "never grew past the presized buffer"
    );
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["code"], code.as_str());
    assert_eq!(v["code_verifier"], verifier.as_str());
    assert_eq!(v["redirect_uri"], redirect);
    assert_eq!(v["resource"], resource);
    assert_eq!(v.as_object().unwrap().len(), 4, "no client id or secret");

    let token = format!("{}{MARK}", "\"".repeat(300));
    let body = relay_revoke_body(&token).unwrap();
    assert_eq!(body.capacity(), 6 * token.len() + super::http::JSON_FRAMING);
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["token"], token.as_str());
    assert_eq!(v.as_object().unwrap().len(), 1);
}

// Review #861 P3: the browser origin is the issuer's scheme, host and effective port.
#[test]
fn the_browser_url_must_match_the_issuers_port_too() {
    let (_, d) = linear();
    for (endpoint, ok) in [
        ("https://mcp.linear.app/authorize", true),
        // An explicit default port is the same origin.
        ("https://mcp.linear.app:443/authorize", true),
        ("https://mcp.linear.app:8443/authorize", false),
        ("https://mcp.linear.app:444/authorize", false),
    ] {
        let mut x = d.clone();
        x.auth_server.authorization_endpoint = url::Url::parse(endpoint).unwrap();
        let got = check_browser_url(&begin(x, cimd()));
        if ok {
            assert_eq!(got, Ok(()), "{endpoint}");
        } else {
            assert_eq!(
                got,
                Err(McpAuthError::BadMetadata("authorization_endpoint")),
                "{endpoint}"
            );
        }
    }
    // An issuer on a non-default port: only that port matches.
    let mut on_port = d.clone();
    on_port.auth_server.issuer = "https://mcp.linear.app:8443".to_string();
    for (endpoint, ok) in [
        ("https://mcp.linear.app:8443/authorize", true),
        ("https://mcp.linear.app/authorize", false),
    ] {
        let mut x = on_port.clone();
        x.auth_server.authorization_endpoint = url::Url::parse(endpoint).unwrap();
        assert_eq!(
            check_browser_url(&begin(x, cimd())).is_ok(),
            ok,
            "{endpoint}"
        );
    }
    // The listed authorize host (slack.com for Slack's issuer) follows the same port rule.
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
    let sd = discover(&NetHttp(net.clone()), &url(SLACK_MCP), &fixed_metadata).unwrap();
    let slack = resolve(&NetHttp(net), &vault(), &sd.auth_server, &sd.resource).unwrap();
    assert_eq!(check_browser_url(&begin(sd.clone(), slack.clone())), Ok(()));
    let mut bad = sd;
    bad.auth_server.authorization_endpoint =
        url::Url::parse("https://slack.com:8443/oauth/v2_user/authorize").unwrap();
    assert_eq!(
        check_browser_url(&begin(bad, slack)),
        Err(McpAuthError::BadMetadata("authorization_endpoint"))
    );
}

// Review #861 P3: a CIMD or DCR client always needs `iss`, so a server that does not advertise
// RFC 9207 is refused before any registration, listener or browser, not after consent.
#[test]
fn a_server_without_rfc_9207_is_refused_before_registration_or_browser() {
    // Atlassian: CIMD, no RFC 9207.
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
    let err = prepare(&NetHttp(net.clone()), &vault(), &url(ATLASSIAN_MCP)).unwrap_err();
    assert_eq!(err, McpAuthError::IssUnsupported);
    assert!(err
        .to_string()
        .contains("does not support RFC 9207 issuer identification"));
    // Stripe: DCR only, no RFC 9207. Nothing is registered.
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
    let v = vault();
    assert_eq!(
        prepare(&NetHttp(net.clone()), &v, &url(STRIPE_MCP)).unwrap_err(),
        McpAuthError::IssUnsupported
    );
    assert!(
        net.sent()
            .iter()
            .all(|s| s.kind == "get" || s.kind == "probe"),
        "no registration POST: {:?}",
        net.sent().iter().map(|s| s.kind).collect::<Vec<_>>()
    );
    assert!(super::registration::sealed_dcr(&v, "https://access.stripe.com/mcp").is_none());
    // A server that advertises it proceeds (Linear, CIMD).
    let net = Net::new();
    serve_linear(&net);
    let (d, c) = prepare(&NetHttp(net), &vault(), &url(LINEAR_MCP)).unwrap();
    assert!(d.auth_server.iss_parameter_supported);
    assert_eq!(c.kind(), "cimd");
    // A fixed relay client is exempt (GitHub, no RFC 9207).
    let net = Net::new();
    net.on(GITHUB_MCP, 401, Some(GITHUB_WWW), "");
    net.on(GITHUB_PRM_URL, 200, None, GITHUB_PRM);
    let (d, c) = prepare(&NetHttp(net), &vault(), &url(GITHUB_MCP)).unwrap();
    assert!(!d.auth_server.iss_parameter_supported);
    assert_eq!(c.kind(), "relay");
}
