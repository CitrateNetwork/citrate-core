// L6-WP06 token source tests (lanes/L6 WP06 RED list: bearer_for_other_resource_is_mismatch,
// on_unauthorized_emits_auth_required_once, vault_locked_returns_vault_locked_not_network; owner
// brief: refresh rotation, concurrent refresh single-flight, revoke and reconnect, cross-profile
// isolation, redaction) and the GitHub part of L6-WP13 (migration).

use super::fixtures::*;
use super::flow::Connected;
use super::migration::*;
use super::store::{self, ClientRef, TokenRecord};
use super::token_source::*;
use super::McpAuthError;
use crate::connections::{now_unix, slot, Service};
use crate::custody::CustodyVault;
use crate::secret::SecretString;
use std::sync::{Arc, Mutex};

const LINEAR_TOKEN: &str = "https://mcp.linear.app/token";
const NOTION_TOKEN: &str = "https://mcp.notion.com/token";

type Notices = Arc<Mutex<Vec<(String, String)>>>;

fn tokens(net: &Arc<Net>) -> (McpTokens, Notices) {
    let seen: Notices = Arc::default();
    let s = seen.clone();
    let sink: AuthRequiredSink = Box::new(move |id: &str, why: &str| {
        s.lock().unwrap().push((id.to_string(), why.to_string()));
    });
    (McpTokens::new(Box::new(NetHttp(net.clone())), sink), seen)
}

/// Seal a CIMD record for Linear (or another connector) directly.
fn seed(
    v: &CustodyVault,
    id: &str,
    resource: &str,
    token_endpoint: &str,
    tag: &str,
    expires_at: Option<u64>,
    refresh: bool,
) {
    let rec = TokenRecord {
        v: store::RECORD_V,
        connector_id: id.to_string(),
        resource: resource.to_string(),
        issuer: "https://mcp.linear.app".into(),
        token_endpoint: token_endpoint.into(),
        revocation_endpoint: None,
        client: ClientRef {
            kind: "cimd".into(),
            client_id: super::CIMD_CLIENT_ID.into(),
            provider: None,
            redirect_uri: super::LOOPBACK_REDIRECT.into(),
        },
        access_token: SecretString::new(format!("at-{MARK}-{tag}")),
        refresh_token: refresh.then(|| SecretString::new(format!("rt-{MARK}-{tag}"))),
        scope: Some("read".into()),
        expires_at,
        connected_at: 1,
        needs_refresh: false,
        missing_scopes: vec![],
    };
    store::write(v, &rec).unwrap();
}

fn seed_linear(v: &CustodyVault, expires_at: Option<u64>, refresh: bool) {
    seed(
        v,
        "linear",
        "https://mcp.linear.app/mcp",
        LINEAR_TOKEN,
        "1",
        expires_at,
        refresh,
    );
}

fn linear_url() -> url::Url {
    url(LINEAR_MCP)
}

#[test]
fn bearer_for_the_bound_resource_and_only_it() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, None, false);
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url())
            .unwrap()
            .as_str(),
        format!("at-{MARK}-1")
    );
    assert!(t
        .bearer(
            &v,
            None,
            "linear",
            &url("https://mcp.linear.app/mcp/readonly")
        )
        .is_ok());
    for other in [
        "https://mcp.notion.com/mcp",
        "https://mcp.linear.app/other",
        "https://mcp.linear.app/mcpx",
        "https://evil.example.com/mcp",
    ] {
        assert_eq!(
            t.bearer(&v, None, "linear", &url(other)).unwrap_err(),
            ConnectorAuthError::ResourceMismatch,
            "{other}"
        );
    }
    assert!(
        net.sent().is_empty(),
        "nothing is sent while choosing a bearer"
    );
}

#[test]
fn vault_locked_returns_vault_locked_not_network() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, None, false);
    v.lock();
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
        ConnectorAuthError::VaultLocked
    );
    let fresh = vault();
    assert_eq!(
        t.bearer(&fresh, None, "linear", &linear_url()).unwrap_err(),
        ConnectorAuthError::NotConnected
    );
}

#[test]
fn tokens_are_isolated_per_profile_and_per_connector() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let alice = vault();
    let bob = vault();
    seed_linear(&alice, None, false);
    assert_eq!(
        t.bearer(&bob, None, "linear", &linear_url()).unwrap_err(),
        ConnectorAuthError::NotConnected
    );
    // Another connector id never reads this slot, even asking for the same resource.
    assert_eq!(
        t.bearer(&alice, None, "linear-2", &linear_url())
            .unwrap_err(),
        ConnectorAuthError::NotConnected
    );
    // A record copied into another connector's slot is refused (bound to its connector id).
    let bytes = alice.custody_get("connection-mcp-linear").unwrap();
    store::seal(&alice, "connection-mcp-notion", bytes.to_vec()).unwrap();
    assert_eq!(
        t.bearer(&alice, None, "notion", &linear_url()).unwrap_err(),
        ConnectorAuthError::NotConnected
    );
    // Ids that could escape the namespace are refused; the slots are backend-reserved.
    let long = "a".repeat(65);
    for bad in ["", "../oidc-refresh", "Linear", "-x", long.as_str()] {
        assert!(store::token_slot(bad).is_err(), "{bad}");
    }
    assert!(citrate_core_kit::custody::is_backend_reserved_slot(
        &store::token_slot("linear").unwrap()
    ));
    assert_eq!(
        store::seal(&alice, "oidc-refresh", vec![1]).unwrap_err(),
        McpAuthError::Vault
    );
}

#[test]
fn refresh_rotates_and_never_reuses_the_old_refresh_token() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(now_unix().saturating_sub(5)), true);
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", true, Some(1), None),
    );
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("3", true, Some(3600), None),
    );
    // First use: refresh with rt-1, get at-2 / rt-2 (expiring at once, inside the skew).
    let b = t.bearer(&v, None, "linear", &linear_url());
    assert_eq!(
        b.unwrap_err(),
        ConnectorAuthError::ReauthRequired,
        "refreshed once, still not usable: no loop"
    );
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(
        rec.refresh_token.as_ref().unwrap().expose(),
        format!("rt-{MARK}-2")
    );
    // Next use refreshes with rt-2, never rt-1.
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url())
            .unwrap()
            .as_str(),
        format!("at-{MARK}-3")
    );
    let posts = net.sent_to(LINEAR_TOKEN);
    assert_eq!(posts.len(), 2);
    assert_eq!(
        posts[0].field("refresh_token"),
        Some(format!("rt-{MARK}-1").as_str())
    );
    assert_eq!(
        posts[1].field("refresh_token"),
        Some(format!("rt-{MARK}-2").as_str())
    );
    for p in &posts {
        assert_eq!(p.field("grant_type"), Some("refresh_token"));
        assert_eq!(p.field("resource"), Some("https://mcp.linear.app/mcp"));
        assert_eq!(p.field("client_id"), Some(super::CIMD_CLIENT_ID));
    }
    assert_eq!(
        store::read(&v, "linear").unwrap().connected_at,
        1,
        "first connect time kept"
    );
}

#[test]
fn a_refresh_without_rotation_keeps_the_sealed_refresh_token() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", false, Some(3600), None),
    );
    assert!(t.bearer(&v, None, "linear", &linear_url()).is_ok());
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.refresh_token.unwrap().expose(), format!("rt-{MARK}-1"));
}

#[test]
fn concurrent_refreshes_are_single_flight() {
    let net = Net::new();
    *net.post_delay_ms.lock().unwrap() = 150;
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", true, Some(3600), None),
    );
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    let t = Arc::new(t);
    let v = Arc::new(v);
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (t, v) = (t.clone(), v.clone());
            std::thread::spawn(move || {
                t.bearer(&v, None, "linear", &linear_url())
                    .map(|z| z.to_string())
            })
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().unwrap().unwrap(), format!("at-{MARK}-2"));
    }
    assert_eq!(
        net.sent_to(LINEAR_TOKEN).len(),
        1,
        "one refresh for eight callers"
    );
}

#[test]
fn a_rejected_refresh_asks_the_member_to_reconnect_once() {
    let net = Net::new();
    net.on(LINEAR_TOKEN, 400, None, r#"{"error":"invalid_grant"}"#);
    let (t, seen) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    for _ in 0..3 {
        assert_eq!(
            t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
            ConnectorAuthError::ReauthRequired
        );
    }
    assert_eq!(
        *seen.lock().unwrap(),
        vec![("linear".to_string(), "refresh_rejected".to_string())]
    );
    // An expired token with nothing to refresh with is `Expired`.
    let v2 = vault();
    seed_linear(&v2, Some(0), false);
    assert_eq!(
        t.bearer(&v2, None, "linear", &linear_url()).unwrap_err(),
        ConnectorAuthError::Expired
    );
}

#[test]
fn a_network_failure_during_refresh_is_network_not_reauth() {
    struct Down;
    impl super::http::McpHttp for Down {
        fn resolve(
            &self,
            _: &str,
            _: u16,
            _: std::time::Instant,
        ) -> Result<Vec<std::net::IpAddr>, McpAuthError> {
            Err(McpAuthError::Network)
        }
        fn send(
            &self,
            _: &url::Url,
            _: &[std::net::IpAddr],
            _: super::http::Request<'_>,
            _: std::time::Instant,
        ) -> Result<super::http::Reply, McpAuthError> {
            unreachable!()
        }
    }
    let t = McpTokens::new(
        Box::new(Down),
        Box::new(|_: &str, _: &str| panic!("no notice")),
    );
    let v = vault();
    seed_linear(&v, Some(0), true);
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
        ConnectorAuthError::Network
    );
    assert!(
        store::read(&v, "linear").unwrap().refresh_token.is_some(),
        "nothing lost"
    );
}

#[test]
fn on_unauthorized_emits_auth_required_once() {
    let net = Net::new();
    let (t, seen) = tokens(&net);
    let v = vault();
    seed_linear(&v, None, false);
    let www = Some(r#"Bearer error="invalid_token""#);
    t.unauthorized(&v, "linear", www);
    t.unauthorized(&v, "linear", www);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![("linear".to_string(), "invalid_token".to_string())]
    );
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
        ConnectorAuthError::ReauthRequired
    );
    // insufficient_scope needs consent for more scope (step-up), not a refresh.
    let v2 = vault();
    seed(
        &v2,
        "notion",
        "https://mcp.notion.com/mcp",
        NOTION_TOKEN,
        "n",
        None,
        true,
    );
    t.unauthorized(
        &v2,
        "notion",
        Some(r#"Bearer error="insufficient_scope", scope="default write""#),
    );
    assert_eq!(
        seen.lock().unwrap()[1],
        ("notion".to_string(), "insufficient_scope".to_string())
    );
}

#[test]
fn invalid_token_with_a_refresh_token_reconnects_silently_on_next_use() {
    let net = Net::new();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", true, Some(3600), None),
    );
    let (t, seen) = tokens(&net);
    let v = vault();
    seed_linear(&v, None, true);
    let src = BoundTokenSource {
        tokens: &t,
        vault: &v,
        relay: None,
    };
    src.on_unauthorized("linear", Some(r#"Bearer error="invalid_token""#));
    assert!(
        seen.lock().unwrap().is_empty(),
        "a refresh may still fix it"
    );
    assert_eq!(
        src.bearer_for("linear", &linear_url()).unwrap().as_str(),
        format!("at-{MARK}-2")
    );
    assert_eq!(net.sent_to(LINEAR_TOKEN).len(), 1);
    assert!(!store::read(&v, "linear").unwrap().needs_refresh);
}

#[test]
fn revoke_clears_the_slot_and_a_new_connect_works_again() {
    let net = Net::new();
    let revoke_url = "https://mcp.notion.com/token";
    net.on(revoke_url, 200, None, "{}");
    let (t, seen) = tokens(&net);
    let v = vault();
    seed(
        &v,
        "notion",
        "https://mcp.notion.com/mcp",
        NOTION_TOKEN,
        "n",
        Some(0),
        false,
    );
    let mut rec = store::read(&v, "notion").unwrap();
    rec.revocation_endpoint = Some(revoke_url.into());
    store::write(&v, &rec).unwrap();
    // Expired, no refresh: the member is asked once.
    let notion = url(NOTION_MCP);
    assert!(t.bearer(&v, None, "notion", &notion).is_err());
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(t.revoke(&v, None, "notion").unwrap(), Revoked::Confirmed);
    let post = &net.sent_to(revoke_url)[0];
    assert_eq!(post.field("token"), Some(format!("at-{MARK}-n").as_str()));
    assert_eq!(post.field("token_type_hint"), Some("access_token"));
    assert_eq!(
        t.bearer(&v, None, "notion", &notion).unwrap_err(),
        ConnectorAuthError::NotConnected
    );
    assert_eq!(
        t.revoke(&v, None, "notion").unwrap(),
        Revoked::NothingStored
    );
    // Reconnect: a new record works, and a later failure may notify again.
    seed(
        &v,
        "notion",
        "https://mcp.notion.com/mcp",
        NOTION_TOKEN,
        "n2",
        Some(0),
        false,
    );
    assert!(t.bearer(&v, None, "notion", &notion).is_err());
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[test]
fn a_failed_or_unsupported_revoke_still_clears_the_slot() {
    let net = Net::new();
    net.on("https://mcp.linear.app/revoke", 500, None, "down");
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, None, true);
    assert_eq!(
        t.revoke(&v, None, "linear").unwrap(),
        Revoked::NotSupported,
        "no revocation endpoint"
    );
    assert!(store::read(&v, "linear").is_err());
    seed_linear(&v, None, true);
    let mut rec = store::read(&v, "linear").unwrap();
    rec.revocation_endpoint = Some("https://mcp.linear.app/revoke".into());
    store::write(&v, &rec).unwrap();
    assert_eq!(t.revoke(&v, None, "linear").unwrap(), Revoked::Failed(500));
    assert!(store::read(&v, "linear").is_err());
    assert_eq!(
        net.sent_to("https://mcp.linear.app/revoke")[0].field("token_type_hint"),
        Some("refresh_token")
    );
}

fn seed_github(v: &CustodyVault, expires_at: Option<u64>) {
    let rec = TokenRecord {
        v: store::RECORD_V,
        connector_id: GITHUB_CONNECTOR.into(),
        resource: "https://api.githubcopilot.com/mcp".into(),
        issuer: "https://github.com/login/oauth".into(),
        token_endpoint: "https://github.com/login/oauth/access_token".into(),
        revocation_endpoint: None,
        client: ClientRef {
            kind: "relay".into(),
            client_id: crate::connections::oauth_client::GITHUB_CLIENT_ID.into(),
            provider: Some("github".into()),
            redirect_uri: super::LOOPBACK_REDIRECT.into(),
        },
        access_token: SecretString::new(format!("gho-{MARK}")),
        refresh_token: Some(SecretString::new(format!("ghr-{MARK}"))),
        scope: Some("repo".into()),
        expires_at,
        connected_at: 1,
        needs_refresh: false,
        missing_scopes: vec![],
    };
    store::write(v, &rec).unwrap();
}

#[test]
fn relay_refresh_and_revoke_carry_the_resource_and_no_secret() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    seed_github(&v, Some(0));
    let relay = Relay::answering(vec![
        Ok(token_json("gh2", true, Some(3600), None)),
        Ok("{\"revoked\":true}".into()),
    ]);
    let gh = url(GITHUB_MCP_READONLY);
    assert_eq!(
        t.bearer(&v, Some(&relay), GITHUB_CONNECTOR, &gh)
            .unwrap()
            .as_str(),
        format!("at-{MARK}-gh2")
    );
    assert_eq!(
        t.revoke(&v, Some(&relay), GITHUB_CONNECTOR).unwrap(),
        Revoked::Confirmed
    );
    let calls = relay.calls();
    assert_eq!(
        calls[0].1,
        crate::connections::oauth_client::relay::RelayOp::Refresh
    );
    let body: serde_json::Value = serde_json::from_str(&calls[0].2).unwrap();
    assert_eq!(body["resource"], "https://api.githubcopilot.com/mcp");
    assert_eq!(body["refresh_token"], format!("ghr-{MARK}"));
    assert_eq!(
        calls[1].1,
        crate::connections::oauth_client::relay::RelayOp::Revoke
    );
    let body: serde_json::Value = serde_json::from_str(&calls[1].2).unwrap();
    // The rotated refresh token from the refresh above is the one revoked.
    assert_eq!(
        body,
        serde_json::json!({ "token": format!("rt-{MARK}-gh2") })
    );
    assert!(calls.iter().all(|c| !c.2.contains("client_secret")));
    assert!(
        net.sent().is_empty(),
        "nothing went to GitHub from the device"
    );
}

#[test]
fn a_record_outside_the_fixed_rows_resources_never_uses_the_fixed_client() {
    // A GitHub-issuer relay record bound to a resource that is not the row's official one (or
    // that does not parse) gets no fixed client: refresh and revoke never reach the relay.
    for resource in ["https://mcp.example.com/mcp", "not a url"] {
        let net = Net::new();
        let (t, _) = tokens(&net);
        let v = vault();
        seed_github(&v, Some(0));
        let mut rec = store::read(&v, GITHUB_CONNECTOR).unwrap();
        rec.resource = resource.into();
        store::write(&v, &rec).unwrap();
        let relay = Relay::answering(vec![
            Ok(token_json("gh2", true, Some(3600), None)),
            Ok("{\"revoked\":true}".into()),
        ]);
        if let Ok(u) = url::Url::parse(resource) {
            assert_eq!(
                t.bearer(&v, Some(&relay), GITHUB_CONNECTOR, &u)
                    .unwrap_err(),
                ConnectorAuthError::ReauthRequired,
                "{resource}"
            );
        }
        assert_eq!(
            scope_sep_of(&store::read(&v, GITHUB_CONNECTOR).unwrap()),
            " "
        );
        assert_eq!(
            t.revoke(&v, Some(&relay), GITHUB_CONNECTOR).unwrap(),
            Revoked::Failed(0),
            "{resource}"
        );
        assert!(
            relay.calls().is_empty(),
            "{resource}: the relay was never called"
        );
        assert!(net.sent().is_empty(), "{resource}");
        assert!(store::read(&v, GITHUB_CONNECTOR).is_err(), "slot cleared");
    }
}

#[test]
fn notices_and_errors_carry_no_credential() {
    let net = Net::new();
    net.on(
        LINEAR_TOKEN,
        400,
        None,
        &format!(r#"{{"error":"invalid_grant","error_description":"rt-{MARK}-1"}}"#),
    );
    let (t, seen) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    let e = t.bearer(&v, None, "linear", &linear_url()).unwrap_err();
    assert!(!format!("{e:?}").contains(MARK));
    for (id, why) in seen.lock().unwrap().iter() {
        assert!(!id.contains(MARK) && !why.contains(MARK));
    }
}

/// An HTTP seam that holds the first POST to `url` until the test releases it, so a refresh can
/// be paused after it was sent and before its answer reaches the vault.
struct Gate {
    net: Arc<Net>,
    url: String,
    entered: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl super::http::McpHttp for Gate {
    fn resolve(
        &self,
        host: &str,
        port: u16,
        deadline: std::time::Instant,
    ) -> Result<Vec<std::net::IpAddr>, McpAuthError> {
        NetHttp(self.net.clone()).resolve(host, port, deadline)
    }
    fn send(
        &self,
        u: &url::Url,
        pinned: &[std::net::IpAddr],
        req: super::http::Request<'_>,
        deadline: std::time::Instant,
    ) -> Result<super::http::Reply, McpAuthError> {
        if u.as_str() == self.url {
            if let Some(entered) = self.entered.lock().unwrap().take() {
                entered.send(()).unwrap();
                let release = self.release.lock().unwrap().take().unwrap();
                release.recv().unwrap();
            }
        }
        NetHttp(self.net.clone()).send(u, pinned, req, deadline)
    }
}

/// A token manager whose first POST to `url` pauses: `(tokens, notices, entered, release)`.
fn gated(
    net: &Arc<Net>,
    url: &str,
) -> (
    Arc<McpTokens>,
    Notices,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let gate = Gate {
        net: net.clone(),
        url: url.to_string(),
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
    };
    let seen: Notices = Arc::default();
    let s = seen.clone();
    let sink: AuthRequiredSink = Box::new(move |id: &str, why: &str| {
        s.lock().unwrap().push((id.to_string(), why.to_string()));
    });
    (
        Arc::new(McpTokens::new(Box::new(gate), sink)),
        seen,
        entered_rx,
        release_tx,
    )
}

fn pause() {
    std::thread::sleep(std::time::Duration::from_millis(100));
}

#[test]
fn a_record_replaced_for_another_resource_while_a_caller_waits_is_mismatch() {
    let net = Net::new();
    // The refresh in flight is rejected, so it writes nothing.
    net.on(LINEAR_TOKEN, 400, None, r#"{"error":"invalid_grant"}"#);
    let (t, _, entered, release) = gated(&net, LINEAR_TOKEN);
    let v = Arc::new(vault());
    seed_linear(&v, Some(0), true);
    let first = {
        let (t, v) = (t.clone(), v.clone());
        std::thread::spawn(move || t.bearer(&v, None, "linear", &linear_url()))
    };
    entered.recv().unwrap();
    // A second caller reads the expired record for resource A, then waits on the refresh lock.
    let waiting = {
        let (t, v) = (t.clone(), v.clone());
        std::thread::spawn(move || t.bearer(&v, None, "linear", &linear_url()))
    };
    pause();
    // Meanwhile the connector id is reconnected to another resource with a usable token.
    seed(
        &v,
        "linear",
        "https://mcp.notion.com/mcp",
        NOTION_TOKEN,
        "b",
        None,
        true,
    );
    release.send(()).unwrap();
    assert_eq!(
        first.join().unwrap().unwrap_err(),
        ConnectorAuthError::ReauthRequired
    );
    assert_eq!(
        waiting.join().unwrap().unwrap_err(),
        ConnectorAuthError::ResourceMismatch,
        "B's bearer is never returned for A"
    );
    assert_eq!(
        store::read(&v, "linear").unwrap().access_token.expose(),
        format!("at-{MARK}-b")
    );
}

#[test]
fn revoke_while_a_refresh_is_paused_leaves_the_slot_cleared() {
    let net = Net::new();
    let revoke_url = "https://mcp.linear.app/revoke";
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", true, Some(3600), None),
    );
    net.on(revoke_url, 200, None, "{}");
    let (t, _, entered, release) = gated(&net, LINEAR_TOKEN);
    let v = Arc::new(vault());
    seed_linear(&v, Some(0), true);
    let mut rec = store::read(&v, "linear").unwrap();
    rec.revocation_endpoint = Some(revoke_url.into());
    store::write(&v, &rec).unwrap();
    let refreshing = {
        let (t, v) = (t.clone(), v.clone());
        std::thread::spawn(move || t.bearer(&v, None, "linear", &linear_url()))
    };
    entered.recv().unwrap();
    // The refresh has been sent and holds the rotated credentials' answer back.
    let revoking = {
        let (t, v) = (t.clone(), v.clone());
        std::thread::spawn(move || t.revoke(&v, None, "linear"))
    };
    pause();
    assert!(
        !revoking.is_finished(),
        "revoke waits for the refresh in flight"
    );
    release.send(()).unwrap();
    assert!(refreshing.join().unwrap().is_ok());
    assert_eq!(revoking.join().unwrap().unwrap(), Revoked::Confirmed);
    assert!(
        store::read(&v, "linear").is_err(),
        "nothing written back after revoke"
    );
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
        ConnectorAuthError::NotConnected
    );
    // The rotated refresh token is the one revoked at the server.
    assert_eq!(
        net.sent_to(revoke_url)[0].field("token"),
        Some(format!("rt-{MARK}-2").as_str())
    );
}

#[test]
fn a_reconnect_during_a_refresh_is_not_overwritten() {
    let net = Net::new();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", true, Some(3600), None),
    );
    let (t, _, entered, release) = gated(&net, LINEAR_TOKEN);
    let v = Arc::new(vault());
    seed_linear(&v, Some(0), true);
    let refreshing = {
        let (t, v) = (t.clone(), v.clone());
        std::thread::spawn(move || t.bearer(&v, None, "linear", &linear_url()))
    };
    entered.recv().unwrap();
    // A reconnect seals a new record for the same resource while the refresh is in flight.
    seed(
        &v,
        "linear",
        "https://mcp.linear.app/mcp",
        LINEAR_TOKEN,
        "re",
        None,
        true,
    );
    let mut rec = store::read(&v, "linear").unwrap();
    rec.connected_at = 2;
    store::write(&v, &rec).unwrap();
    release.send(()).unwrap();
    assert_eq!(
        refreshing.join().unwrap().unwrap().as_str(),
        format!("at-{MARK}-re"),
        "the reconnected record is used"
    );
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.access_token.expose(), format!("at-{MARK}-re"));
    assert_eq!(rec.refresh_token.unwrap().expose(), format!("rt-{MARK}-re"));
}

#[test]
fn a_reconnect_sealed_while_a_refresh_is_paused_waits_and_then_wins() {
    let net = Net::new();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", true, Some(3600), None),
    );
    let (t, _, entered, release) = gated(&net, LINEAR_TOKEN);
    let v = Arc::new(vault());
    seed_linear(&v, Some(0), true);
    let refreshing = {
        let (t, v) = (t.clone(), v.clone());
        std::thread::spawn(move || t.bearer(&v, None, "linear", &linear_url()))
    };
    entered.recv().unwrap();
    // The connect flow's seal for the same connector, while the refresh holds its answer back.
    let sealing = {
        let v = v.clone();
        std::thread::spawn(move || {
            let disc = Net::new();
            serve_linear(&disc);
            let d = super::discovery::discover(
                &NetHttp(disc),
                &linear_url(),
                &super::registration::fixed_metadata,
            )
            .unwrap();
            let req = super::flow::begin(
                d,
                super::registration::Client::Public {
                    kind: "cimd",
                    client_id: super::CIMD_CLIENT_ID.to_string(),
                },
            );
            let grant =
                super::flow::parse_grant(200, &token_json("re", true, None, Some("read write")))
                    .unwrap();
            super::flow::seal_grant(&v, "linear", &req, grant)
        })
    };
    pause();
    assert!(
        !sealing.is_finished(),
        "the seal waits for the refresh in flight"
    );
    release.send(()).unwrap();
    assert_eq!(
        refreshing.join().unwrap().unwrap().as_str(),
        format!("at-{MARK}-2")
    );
    assert!(!sealing.join().unwrap().unwrap().limited);
    // The reconnect's record is the one kept: the refresh never wrote over it.
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.access_token.expose(), format!("at-{MARK}-re"));
    assert_eq!(rec.refresh_token.unwrap().expose(), format!("rt-{MARK}-re"));
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url())
            .unwrap()
            .as_str(),
        format!("at-{MARK}-re")
    );
}

#[test]
fn a_refresh_reads_a_comma_joined_scope_for_a_comma_provider() {
    let mut rec = TokenRecord {
        v: store::RECORD_V,
        connector_id: "slack".into(),
        resource: "https://mcp.slack.com/mcp".into(),
        issuer: "https://mcp.slack.com".into(),
        token_endpoint: "https://slack.com/api/oauth.v2.user.access".into(),
        revocation_endpoint: None,
        client: ClientRef {
            kind: "relay".into(),
            client_id: super::registration::SLACK_CLIENT_ID.into(),
            provider: Some("slack".into()),
            redirect_uri: crate::connections::HOSTED_REDIRECT_URI.into(),
        },
        access_token: SecretString::new(format!("at-{MARK}-s")),
        refresh_token: None,
        scope: Some("channels:read,users:read".into()),
        expires_at: None,
        connected_at: 1,
        needs_refresh: false,
        missing_scopes: vec![],
    };
    assert_eq!(scope_sep_of(&rec), ",");
    rec.client.kind = "cimd".into();
    assert_eq!(scope_sep_of(&rec), " ");
}

#[test]
fn a_reconnect_after_a_notice_notifies_again_at_its_own_expiry() {
    let net = Net::new();
    let (t, seen) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), false);
    for _ in 0..2 {
        assert_eq!(
            t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
            ConnectorAuthError::Expired
        );
    }
    assert_eq!(seen.lock().unwrap().len(), 1, "one notice per generation");
    // A reconnect without a refresh token seals a new generation; at its expiry the member is
    // asked again.
    seed_linear(&v, Some(0), false);
    let mut rec = store::read(&v, "linear").unwrap();
    rec.connected_at = 2;
    store::write(&v, &rec).unwrap();
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
        ConnectorAuthError::Expired
    );
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            ("linear".to_string(), "expired".to_string()),
            ("linear".to_string(), "expired".to_string())
        ]
    );
}

#[test]
fn a_blank_refresh_token_revokes_the_access_token_with_its_own_hint() {
    let net = Net::new();
    let revoke_url = "https://mcp.linear.app/revoke";
    net.on(revoke_url, 200, None, "{}");
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, None, false);
    let mut rec = store::read(&v, "linear").unwrap();
    rec.refresh_token = Some(SecretString::new(String::new()));
    rec.revocation_endpoint = Some(revoke_url.into());
    store::write(&v, &rec).unwrap();
    assert_eq!(t.revoke(&v, None, "linear").unwrap(), Revoked::Confirmed);
    let sent = net.sent_to(revoke_url);
    assert_eq!(
        sent[0].field("token"),
        Some(format!("at-{MARK}-1").as_str())
    );
    assert_eq!(sent[0].field("token_type_hint"), Some("access_token"));
}

#[test]
fn a_refresh_token_the_server_rejected_is_dropped_and_never_resent() {
    let net = Net::new();
    net.on(LINEAR_TOKEN, 400, None, r#"{"error":"invalid_grant"}"#);
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    for _ in 0..3 {
        assert_eq!(
            t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
            ConnectorAuthError::ReauthRequired
        );
    }
    assert_eq!(net.sent_to(LINEAR_TOKEN).len(), 1, "sent once, never again");
    let rec = store::read(&v, "linear").unwrap();
    assert!(rec.refresh_token.is_none());
    assert!(rec.needs_refresh);
    // Through the relay, its 400 is the same definite rejection.
    let (t, _) = tokens(&net);
    let v = vault();
    seed_github(&v, Some(0));
    let relay = Relay::answering(vec![Err(
        crate::connections::oauth_client::relay::RelayError::Rejected(400),
    )]);
    let gh = url(GITHUB_MCP_READONLY);
    for _ in 0..2 {
        assert_eq!(
            t.bearer(&v, Some(&relay), GITHUB_CONNECTOR, &gh)
                .unwrap_err(),
            ConnectorAuthError::ReauthRequired
        );
    }
    assert_eq!(relay.calls().len(), 1);
    assert!(store::read(&v, GITHUB_CONNECTOR)
        .unwrap()
        .refresh_token
        .is_none());
}

#[test]
fn an_outage_or_a_non_oauth_failure_keeps_the_refresh_token() {
    let net = Net::new();
    net.on(LINEAR_TOKEN, 503, None, "unavailable");
    net.on(LINEAR_TOKEN, 429, None, r#"{"error":"slow_down"}"#);
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    for _ in 0..2 {
        assert_eq!(
            t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
            ConnectorAuthError::ReauthRequired
        );
        assert_eq!(
            store::read(&v, "linear")
                .unwrap()
                .refresh_token
                .unwrap()
                .expose(),
            format!("rt-{MARK}-1"),
            "kept for the next try"
        );
    }
    assert_eq!(net.sent_to(LINEAR_TOKEN).len(), 2, "each call tries again");
    // A relay outage keeps it too.
    let (t, _) = tokens(&net);
    let v = vault();
    seed_github(&v, Some(0));
    let relay = Relay::answering(vec![
        Err(crate::connections::oauth_client::relay::RelayError::Rejected(502)),
        Err(crate::connections::oauth_client::relay::RelayError::Network),
    ]);
    let gh = url(GITHUB_MCP_READONLY);
    assert_eq!(
        t.bearer(&v, Some(&relay), GITHUB_CONNECTOR, &gh)
            .unwrap_err(),
        ConnectorAuthError::ReauthRequired
    );
    assert_eq!(
        t.bearer(&v, Some(&relay), GITHUB_CONNECTOR, &gh)
            .unwrap_err(),
        ConnectorAuthError::Network
    );
    assert_eq!(relay.calls().len(), 2);
    assert!(store::read(&v, GITHUB_CONNECTOR)
        .unwrap()
        .refresh_token
        .is_some());
}

#[test]
fn a_token_record_serializes_without_reallocating() {
    // Worst case: every byte of every secret escapes to six (`\u00XX`), and many empty scopes.
    let worst = "\u{1}".repeat(16 * 1024);
    let v = vault();
    seed_linear(&v, Some(u64::MAX), true);
    let mut rec = store::read(&v, "linear").unwrap();
    rec.access_token = SecretString::new(worst.clone());
    rec.refresh_token = Some(SecretString::new(worst));
    rec.missing_scopes = vec![String::new(); 200];
    rec.revocation_endpoint = Some("\"".repeat(100));
    rec.connected_at = u64::MAX;
    let cap = store::record_string_bytes(&rec) * 6 + super::http::JSON_FRAMING;
    let bytes = store::record_bytes(&rec).unwrap();
    assert!(bytes.len() <= cap);
    assert_eq!(bytes.capacity(), cap, "the presized buffer never grew");
    let back: TokenRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(back.access_token.expose(), rec.access_token.expose());
    // And the sealed record reads back through the vault.
    store::write(&v, &rec).unwrap();
    assert_eq!(store::read(&v, "linear").unwrap().missing_scopes.len(), 200);
}

#[test]
fn a_2xx_refresh_answer_that_is_not_a_usable_grant_consumes_the_refresh_token() {
    let net = Net::new();
    // The provider answers 200 with a rotated refresh token but a type that is not Bearer.
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &format!(
            r#"{{"access_token":"at-{MARK}-2","refresh_token":"rt-{MARK}-2","token_type":"mac"}}"#
        ),
    );
    let (t, seen) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    for _ in 0..3 {
        assert_eq!(
            t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
            ConnectorAuthError::ReauthRequired
        );
    }
    let sent = net.sent_to(LINEAR_TOKEN);
    assert_eq!(sent.len(), 1, "the old refresh token is never sent again");
    assert_eq!(
        sent[0].field("refresh_token"),
        Some(format!("rt-{MARK}-1").as_str())
    );
    let rec = store::read(&v, "linear").unwrap();
    assert!(rec.refresh_token.is_none());
    assert!(rec.needs_refresh);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![("linear".to_string(), "refresh_unusable".to_string())]
    );
    // The same through the relay: a 200 that is not a usable grant.
    let (t, _) = tokens(&net);
    let v = vault();
    seed_github(&v, Some(0));
    let relay = Relay::answering(vec![Ok(format!(
        r#"{{"access_token":"at-{MARK}-g","token_type":"user"}}"#
    ))]);
    let gh = url(GITHUB_MCP_READONLY);
    for _ in 0..2 {
        assert_eq!(
            t.bearer(&v, Some(&relay), GITHUB_CONNECTOR, &gh)
                .unwrap_err(),
            ConnectorAuthError::ReauthRequired
        );
    }
    // One refresh, then the refused answer's token is revoked through the relay (review P2);
    // the old refresh token is never sent again.
    let calls = relay.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[1].1,
        crate::connections::oauth_client::relay::RelayOp::Revoke
    );
    let b: serde_json::Value = serde_json::from_str(&calls[1].2).unwrap();
    assert_eq!(b["token"], format!("at-{MARK}-g"));
    assert!(store::read(&v, GITHUB_CONNECTOR)
        .unwrap()
        .refresh_token
        .is_none());
}

#[test]
fn a_slack_relay_refresh_with_a_user_token_is_accepted() {
    let rec = TokenRecord {
        v: store::RECORD_V,
        connector_id: "slack".into(),
        resource: "https://mcp.slack.com".into(),
        issuer: "https://mcp.slack.com".into(),
        token_endpoint: "https://slack.com/api/oauth.v2.user.access".into(),
        revocation_endpoint: None,
        client: ClientRef {
            kind: "relay".into(),
            client_id: super::registration::SLACK_CLIENT_ID.into(),
            provider: Some("slack".into()),
            redirect_uri: crate::connections::HOSTED_REDIRECT_URI.into(),
        },
        access_token: SecretString::new(format!("at-{MARK}-s1")),
        refresh_token: Some(SecretString::new(format!("rt-{MARK}-s1"))),
        scope: Some("channels:read,users:read".into()),
        expires_at: Some(0),
        connected_at: 1,
        needs_refresh: false,
        missing_scopes: vec![],
    };
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    store::write(&v, &rec).unwrap();
    let relay = Relay::answering(vec![Ok(slack_token_json(
        "s2",
        Some("channels:read,users:read"),
    ))]);
    assert_eq!(
        t.bearer(&v, Some(&relay), "slack", &url("https://mcp.slack.com"))
            .unwrap()
            .as_str(),
        format!("at-{MARK}-s2")
    );
    let rec = store::read(&v, "slack").unwrap();
    assert_eq!(rec.refresh_token.unwrap().expose(), format!("rt-{MARK}-s2"));
    assert!(
        rec.missing_scopes.is_empty(),
        "comma-joined scope understood"
    );
}

#[test]
fn a_slack_relay_refresh_under_authed_user_is_accepted() {
    let rec = TokenRecord {
        v: store::RECORD_V,
        connector_id: "slack".into(),
        resource: "https://mcp.slack.com".into(),
        issuer: "https://mcp.slack.com".into(),
        token_endpoint: "https://slack.com/api/oauth.v2.user.access".into(),
        revocation_endpoint: None,
        client: ClientRef {
            kind: "relay".into(),
            client_id: super::registration::SLACK_CLIENT_ID.into(),
            provider: Some("slack".into()),
            redirect_uri: crate::connections::HOSTED_REDIRECT_URI.into(),
        },
        access_token: SecretString::new(format!("at-{MARK}-a1")),
        refresh_token: Some(SecretString::new(format!("rt-{MARK}-a1"))),
        scope: Some("channels:read,users:read".into()),
        expires_at: Some(0),
        connected_at: 1,
        needs_refresh: false,
        missing_scopes: vec![],
    };
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    store::write(&v, &rec).unwrap();
    let relay = Relay::answering(vec![Ok(slack_authed_user_json(
        "a2",
        Some("channels:read,users:read"),
    ))]);
    assert_eq!(
        t.bearer(&v, Some(&relay), "slack", &url("https://mcp.slack.com"))
            .unwrap()
            .as_str(),
        format!("at-{MARK}-a2")
    );
    let rec = store::read(&v, "slack").unwrap();
    assert_eq!(rec.refresh_token.unwrap().expose(), format!("rt-{MARK}-a2"));
    assert!(rec.missing_scopes.is_empty());
}

#[test]
fn a_refused_relay_refresh_answer_is_revoked() {
    // Independent review (P2): a refresh answer that is refused (tokens in two places, or a type
    // the client cannot use) is revoked through the relay like a refused exchange, not dropped.
    let rec = TokenRecord {
        v: store::RECORD_V,
        connector_id: "slack".into(),
        resource: "https://mcp.slack.com".into(),
        issuer: "https://mcp.slack.com".into(),
        token_endpoint: "https://slack.com/api/oauth.v2.user.access".into(),
        revocation_endpoint: None,
        client: ClientRef {
            kind: "relay".into(),
            client_id: super::registration::SLACK_CLIENT_ID.into(),
            provider: Some("slack".into()),
            redirect_uri: crate::connections::HOSTED_REDIRECT_URI.into(),
        },
        access_token: SecretString::new(format!("at-{MARK}-r1")),
        refresh_token: Some(SecretString::new(format!("rt-{MARK}-r1"))),
        scope: Some("users:read".into()),
        expires_at: Some(0),
        connected_at: 1,
        needs_refresh: false,
        missing_scopes: vec![],
    };
    let mut both: serde_json::Value =
        serde_json::from_str(&slack_token_json("r2", Some("users:read"))).unwrap();
    both["authed_user"] = serde_json::json!({
        "id": "U1",
        "token_type": "user",
        "access_token": format!("at-{MARK}-r2n"),
    });
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    store::write(&v, &rec).unwrap();
    let ok = || Ok::<String, _>("{\"revoked\":true}".into());
    let relay = Relay::answering(vec![Ok(both.to_string()), ok(), ok(), ok()]);
    assert!(t
        .bearer(&v, Some(&relay), "slack", &url("https://mcp.slack.com"))
        .is_err());
    let revoked: Vec<String> = relay.calls()[1..]
        .iter()
        .map(|c| {
            let b: serde_json::Value = serde_json::from_str(&c.2).unwrap();
            b["token"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(
        revoked,
        vec![
            format!("rt-{MARK}-r2"),
            format!("at-{MARK}-r2"),
            format!("at-{MARK}-r2n"),
        ]
    );
    assert!(
        store::read(&v, "slack").unwrap().refresh_token.is_none(),
        "the refused refresh still asks for a reconnect"
    );
}

#[test]
fn only_an_explicit_invalid_token_challenge_marks_the_record() {
    let net = Net::new();
    let (t, seen) = tokens(&net);
    let v = vault();
    seed_linear(&v, None, false);
    for www in [
        None,
        Some(r#"Basic realm="x", error="invalid_token""#),
        Some(r#"Bearer realm="OAuth""#),
        Some(r#"Bearer error="invalid_request""#),
    ] {
        t.unauthorized(&v, "linear", www);
        let rec = store::read(&v, "linear").unwrap();
        assert!(!rec.needs_refresh, "{www:?} leaves the record as it is");
        assert_eq!(
            t.bearer(&v, None, "linear", &linear_url())
                .unwrap()
                .as_str(),
            format!("at-{MARK}-1"),
            "{www:?}: still usable"
        );
    }
    assert!(net.sent().is_empty(), "no refresh was forced");
    assert_eq!(
        *seen.lock().unwrap(),
        vec![("linear".to_string(), "unauthorized".to_string())],
        "one deduplicated notice"
    );
}

#[test]
fn auth_required_notices_are_deduplicated_per_profile() {
    let net = Net::new();
    let (t, seen) = tokens(&net);
    let alice = vault();
    let bob = vault();
    seed_linear(&alice, Some(0), false);
    seed_linear(&bob, Some(0), false);
    for _ in 0..2 {
        assert!(t.bearer(&alice, None, "linear", &linear_url()).is_err());
    }
    assert!(t.bearer(&bob, None, "linear", &linear_url()).is_err());
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            ("linear".to_string(), "expired".to_string()),
            ("linear".to_string(), "expired".to_string()),
        ],
        "each profile gets its own notice, once"
    );
    // Clearing one profile's notice leaves the other's in place.
    t.clear_notice(&alice, "linear");
    assert!(t.bearer(&bob, None, "linear", &linear_url()).is_err());
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert!(t.bearer(&alice, None, "linear", &linear_url()).is_err());
    assert_eq!(seen.lock().unwrap().len(), 3);
}

#[test]
fn relay_revoke_is_confirmed_only_by_an_explicit_revoked_true() {
    for (answer, expected) in [
        (
            r#"{"revoked":false,"upstream_status":400}"#,
            Revoked::Failed(400),
        ),
        (r#"{"revoked":false}"#, Revoked::Failed(0)),
        ("{}", Revoked::Failed(0)),
        ("revoked", Revoked::Failed(0)),
        (
            r#"{"revoked":true,"upstream_status":200}"#,
            Revoked::Confirmed,
        ),
    ] {
        let net = Net::new();
        let (t, _) = tokens(&net);
        let v = vault();
        seed_github(&v, None);
        let relay = Relay::answering(vec![Ok(answer.into())]);
        assert_eq!(
            t.revoke(&v, Some(&relay), GITHUB_CONNECTOR).unwrap(),
            expected,
            "{answer}"
        );
        assert!(
            store::read(&v, GITHUB_CONNECTOR).is_err(),
            "{answer}: the slot is cleared whatever the answer"
        );
    }
}

#[test]
fn a_refresh_with_a_narrowed_scope_marks_the_connector_limited() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    let mut rec = store::read(&v, "linear").unwrap();
    rec.scope = Some("read write".into());
    store::write(&v, &rec).unwrap();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", true, Some(0), Some("read")),
    );
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("3", true, Some(0), None),
    );
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("4", true, Some(3600), Some("write read")),
    );
    // Narrowed to read: write is missing.
    let _ = t.bearer(&v, None, "linear", &linear_url());
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.scope.as_deref(), Some("read"));
    assert_eq!(rec.missing_scopes, vec!["write".to_string()]);
    assert!(rec.limited());
    // No scope in the answer: the grant is unchanged.
    let _ = t.bearer(&v, None, "linear", &linear_url());
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.missing_scopes, vec!["write".to_string()]);
    // Granted again: no longer limited.
    assert!(t.bearer(&v, None, "linear", &linear_url()).is_ok());
    let rec = store::read(&v, "linear").unwrap();
    assert!(rec.missing_scopes.is_empty() && !rec.limited());
}

#[test]
fn a_rotated_refresh_token_whose_replacement_was_not_sealed_is_never_resent() {
    let net = Net::new();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", true, Some(3600), None),
    );
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("3", true, Some(3600), None),
    );
    let (t, seen, entered, release) = gated(&net, LINEAR_TOKEN);
    let v = Arc::new(vault());
    seed_linear(&v, Some(0), true);
    let refreshing = {
        let (t, v) = (t.clone(), v.clone());
        std::thread::spawn(move || t.bearer(&v, None, "linear", &linear_url()))
    };
    entered.recv().unwrap();
    // The provider has rotated rt-1 into rt-2; the vault locks before the answer is sealed.
    v.lock();
    release.send(()).unwrap();
    assert_eq!(
        refreshing.join().unwrap().unwrap_err(),
        ConnectorAuthError::VaultLocked
    );
    v.unlock(&mut PASS.to_vec()).unwrap();
    assert_eq!(
        store::read(&v, "linear")
            .unwrap()
            .refresh_token
            .unwrap()
            .expose(),
        format!("rt-{MARK}-1"),
        "the replacement was never sealed"
    );
    for _ in 0..2 {
        assert_eq!(
            t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
            ConnectorAuthError::ReauthRequired
        );
    }
    assert_eq!(
        net.sent_to(LINEAR_TOKEN).len(),
        1,
        "the consumed rt-1 is never sent again"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        vec![("linear".to_string(), "refresh_not_saved".to_string())],
        "one deduplicated notice"
    );
    // A reconnect seals a new generation: its own refresh token is used normally.
    seed_linear(&v, Some(0), true);
    let mut rec = store::read(&v, "linear").unwrap();
    rec.connected_at = 2;
    rec.refresh_token = Some(SecretString::new(format!("rt-{MARK}-re")));
    store::write(&v, &rec).unwrap();
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url())
            .unwrap()
            .as_str(),
        format!("at-{MARK}-3")
    );
    let posts = net.sent_to(LINEAR_TOKEN);
    assert_eq!(posts.len(), 2);
    assert_eq!(
        posts[1].field("refresh_token"),
        Some(format!("rt-{MARK}-re").as_str())
    );
}

#[test]
fn a_refresh_without_rotation_lost_to_a_lock_keeps_its_refresh_token_usable() {
    let net = Net::new();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", false, Some(3600), None),
    );
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("3", false, Some(3600), None),
    );
    let (t, seen, entered, release) = gated(&net, LINEAR_TOKEN);
    let v = Arc::new(vault());
    seed_linear(&v, Some(0), true);
    let refreshing = {
        let (t, v) = (t.clone(), v.clone());
        std::thread::spawn(move || t.bearer(&v, None, "linear", &linear_url()))
    };
    entered.recv().unwrap();
    v.lock();
    release.send(()).unwrap();
    assert_eq!(
        refreshing.join().unwrap().unwrap_err(),
        ConnectorAuthError::VaultLocked
    );
    v.unlock(&mut PASS.to_vec()).unwrap();
    // Not rotated: rt-1 is still the grant's refresh token, so it is used again.
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url())
            .unwrap()
            .as_str(),
        format!("at-{MARK}-3")
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_refresh_is_never_sent_while_the_vault_is_locked() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    v.lock();
    assert_eq!(
        t.bearer(&v, None, "linear", &linear_url()).unwrap_err(),
        ConnectorAuthError::VaultLocked
    );
    assert!(net.sent().is_empty());
}

#[test]
fn a_legacy_record_without_scope_takes_the_first_stated_scope_as_its_baseline() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    seed_linear(&v, Some(0), true);
    let mut rec = store::read(&v, "linear").unwrap();
    rec.scope = None;
    store::write(&v, &rec).unwrap();
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("2", true, Some(0), Some("read write")),
    );
    net.on(
        LINEAR_TOKEN,
        200,
        None,
        &token_json("3", true, Some(3600), Some("read")),
    );
    // No stored request: nothing to compare with, so no narrowing is visible yet.
    let _ = t.bearer(&v, None, "linear", &linear_url());
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.scope.as_deref(), Some("read write"));
    assert!(rec.missing_scopes.is_empty());
    // Narrowed against that baseline: write is missing.
    assert!(t.bearer(&v, None, "linear", &linear_url()).is_ok());
    let rec = store::read(&v, "linear").unwrap();
    assert_eq!(rec.missing_scopes, vec!["write".to_string()]);
    assert!(rec.limited());
}

#[test]
fn a_legacy_record_without_scope_is_compared_with_its_fixed_rows_scopes() {
    let net = Net::new();
    let (t, _) = tokens(&net);
    let v = vault();
    let rec = TokenRecord {
        v: store::RECORD_V,
        connector_id: "slack".into(),
        resource: "https://mcp.slack.com".into(),
        issuer: "https://mcp.slack.com".into(),
        token_endpoint: "https://slack.com/api/oauth.v2.user.access".into(),
        revocation_endpoint: None,
        client: ClientRef {
            kind: "relay".into(),
            client_id: super::registration::SLACK_CLIENT_ID.into(),
            provider: Some("slack".into()),
            redirect_uri: crate::connections::HOSTED_REDIRECT_URI.into(),
        },
        access_token: SecretString::new(format!("at-{MARK}-s")),
        refresh_token: Some(SecretString::new(format!("rt-{MARK}-s"))),
        scope: None,
        expires_at: Some(0),
        connected_at: 1,
        needs_refresh: false,
        missing_scopes: vec![],
    };
    store::write(&v, &rec).unwrap();
    let relay = Relay::answering(vec![Ok(token_json(
        "2",
        true,
        Some(3600),
        Some("channels:read,users:read"),
    ))]);
    assert!(t
        .bearer(&v, Some(&relay), "slack", &url("https://mcp.slack.com"))
        .is_ok());
    let rec = store::read(&v, "slack").unwrap();
    assert_eq!(
        rec.missing_scopes,
        vec![
            "search:read.public".to_string(),
            "channels:history".to_string()
        ],
        "the narrowing is visible against the row's request"
    );
}

/// A relay whose first call pauses until released.
struct PausedRelay {
    inner: Relay,
    entered: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl crate::connections::oauth_client::relay::RelayTransport for PausedRelay {
    fn post(
        &self,
        provider: &str,
        op: crate::connections::oauth_client::relay::RelayOp,
        body: &str,
    ) -> Result<zeroize::Zeroizing<String>, crate::connections::oauth_client::relay::RelayError>
    {
        if let Some(entered) = self.entered.lock().unwrap().take() {
            entered.send(()).unwrap();
            let release = self.release.lock().unwrap().take().unwrap();
            release.recv().unwrap();
        }
        self.inner.post(provider, op, body)
    }

    fn ready(&self) -> Result<(), crate::connections::oauth_client::relay::RelayError> {
        self.inner.ready()
    }
}

// ------------------------------------------------------------- L6-WP13 (GitHub part)

fn seed_old_github(v: &CustodyVault) {
    let mut b = serde_json::to_vec(
        &serde_json::json!({"access_token": format!("old-{MARK}"), "connected_at": 1}),
    )
    .unwrap();
    v.put(&slot(Service::GitHub), &mut b).unwrap();
}

fn connected(id: &str) -> Connected {
    Connected {
        connector_id: id.into(),
        resource: "https://api.githubcopilot.com/mcp".into(),
        client_kind: "relay",
        scope: None,
        missing_scopes: vec![],
        limited: false,
    }
}

#[test]
fn old_github_slot_kept_until_new_connection_succeeds() {
    let v = vault();
    seed_old_github(&v);
    assert!(github_needs_migration(&v));
    // A failed or declined sign-in leaves the old token and the prompt in place.
    for failed in [
        Err(McpAuthError::Declined),
        Err(McpAuthError::TokenRejected("invalid_grant")),
    ] {
        assert!(!finish_github_migration(&v, &failed).unwrap());
        assert!(v.custody_get(&slot(Service::GitHub)).is_ok());
        assert!(github_needs_migration(&v));
    }
    // A reported success without a readable new record does not clear it either.
    assert!(finish_github_migration(&v, &Ok(connected(GITHUB_CONNECTOR))).is_err());
    assert!(v.custody_get(&slot(Service::GitHub)).is_ok());
}

#[test]
fn old_github_slot_cleared_after_success() {
    let v = vault();
    seed_old_github(&v);
    seed_github(&v, None);
    assert!(
        !github_needs_migration(&v),
        "already connected to the MCP server"
    );
    assert!(finish_github_migration(&v, &Ok(connected(GITHUB_CONNECTOR))).unwrap());
    assert!(v.custody_get(&slot(Service::GitHub)).is_err());
    assert!(store::read(&v, GITHUB_CONNECTOR).is_ok());
}

#[test]
fn a_github_id_connected_to_another_resource_keeps_the_old_slot() {
    let v = vault();
    seed_old_github(&v);
    // The github id was connected to an unrelated MCP server.
    seed(
        &v,
        GITHUB_CONNECTOR,
        "https://mcp.linear.app/mcp",
        LINEAR_TOKEN,
        "x",
        None,
        true,
    );
    let mut other = connected(GITHUB_CONNECTOR);
    other.resource = "https://mcp.linear.app/mcp".into();
    assert!(!finish_github_migration(&v, &Ok(other)).unwrap());
    assert!(v.custody_get(&slot(Service::GitHub)).is_ok());
    // An outcome that names another resource than the sealed record keeps it too.
    store::clear(&v, GITHUB_CONNECTOR).unwrap();
    seed_github(&v, None);
    let mut mismatched = connected(GITHUB_CONNECTOR);
    mismatched.resource = "https://mcp.linear.app/mcp".into();
    assert!(!finish_github_migration(&v, &Ok(mismatched)).unwrap());
    assert!(v.custody_get(&slot(Service::GitHub)).is_ok());
    // The configured GitHub MCP endpoint: cleared.
    assert!(finish_github_migration(&v, &Ok(connected(GITHUB_CONNECTOR))).unwrap());
    assert!(v.custody_get(&slot(Service::GitHub)).is_err());
}

#[test]
fn hf_and_google_are_not_migrated() {
    let v = vault();
    for svc in [
        Service::HuggingFace,
        Service::GoogleSheets,
        Service::GoogleCalendar,
    ] {
        let mut b = br#"{"access_token":"x","connected_at":1}"#.to_vec();
        v.put(&slot(svc), &mut b).unwrap();
    }
    seed_github(&v, None);
    assert!(!github_needs_migration(&v));
    assert!(!finish_github_migration(&v, &Ok(connected("huggingface"))).unwrap());
    finish_github_migration(&v, &Ok(connected(GITHUB_CONNECTOR))).unwrap();
    for svc in [
        Service::HuggingFace,
        Service::GoogleSheets,
        Service::GoogleCalendar,
    ] {
        assert!(v.custody_get(&slot(svc)).is_ok(), "{svc:?} untouched");
    }
    assert!(
        !github_needs_migration(&vault()),
        "nothing to migrate on a fresh profile"
    );
}

#[test]
fn a_revoke_during_migration_keeps_the_old_github_slot() {
    let v = Arc::new(vault());
    seed_old_github(&v);
    seed_github(&v, None);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let relay = Arc::new(PausedRelay {
        inner: Relay::answering(vec![Ok(r#"{"revoked":true,"upstream_status":200}"#.into())]),
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
    });
    let net = Net::new();
    let (t, _) = tokens(&net);
    let t = Arc::new(t);
    // A disconnect holds the GitHub connector's lifecycle lock while its revoke is in flight.
    let revoking = {
        let (t, v, relay) = (t.clone(), v.clone(), relay.clone());
        std::thread::spawn(move || {
            let relay: &dyn crate::connections::oauth_client::relay::RelayTransport = &*relay;
            t.revoke(&v, Some(relay), GITHUB_CONNECTOR)
        })
    };
    entered_rx.recv().unwrap();
    // The migration's check would see the record still sealed; it waits for the revoke instead.
    let migrating = {
        let v = v.clone();
        std::thread::spawn(move || finish_github_migration(&v, &Ok(connected(GITHUB_CONNECTOR))))
    };
    pause();
    assert!(
        !migrating.is_finished(),
        "the migration waits for the revoke in flight"
    );
    release_tx.send(()).unwrap();
    assert_eq!(revoking.join().unwrap().unwrap(), Revoked::Confirmed);
    assert!(
        migrating.join().unwrap().is_err(),
        "the replacement is gone: no success"
    );
    assert!(
        v.custody_get(&slot(Service::GitHub)).is_ok(),
        "the old token is kept when the new connection was revoked"
    );
    assert!(github_needs_migration(&v));
}

/// L6-WP11e: `auth_required` reports the notice for that vault, connector and record generation,
/// and clears with it.
#[test]
fn auth_required_reports_the_notice_for_that_record() {
    let net = Net::new();
    let (t, _seen) = tokens(&net);
    let alice = vault();
    let bob = vault();
    seed_linear(&alice, Some(0), false);
    let generation = store::read(&alice, "linear").expect("record").connected_at;
    assert!(!t.auth_required(&alice, "linear", generation));
    assert!(t.bearer(&alice, None, "linear", &linear_url()).is_err());
    assert!(t.auth_required(&alice, "linear", generation));
    assert!(
        !t.auth_required(&bob, "linear", generation),
        "another profile"
    );
    assert!(
        !t.auth_required(&alice, "linear", generation + 1),
        "a reconnect seals a new generation"
    );
    t.clear_notice(&alice, "linear");
    assert!(!t.auth_required(&alice, "linear", generation));
}
