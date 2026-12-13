// L6-WP06 registration tests (lanes/L6 WP06 RED list: prefers_cimd_over_dcr_over_relay,
// dcr_registers_once_per_issuer), selection driven by the matrix metadata fixtures.

use super::discovery::{discover, parse_as_metadata, AsMetadata};
use super::fixtures::*;
use super::registration::*;
use super::{McpAuthError, CIMD_CLIENT_ID, LOOPBACK_REDIRECT};

fn meta(doc: &str, issuer: &str) -> AsMetadata {
    parse_as_metadata(doc, issuer).unwrap()
}

/// The GitHub and Slack MCP servers' published PRM `resource` values (provider matrix).
const GITHUB_RES: &str = "https://api.githubcopilot.com/mcp";
const SLACK_RES: &str = "https://mcp.slack.com";

/// A resource no fixed row serves (selection for these issuers does not depend on it).
fn other() -> url::Url {
    url("https://mcp.third-party.example/mcp")
}

// The MCP 2025-11-25 order (lead decision 2026-11-28): pre-registered, then CIMD, then DCR.

#[test]
fn a_configured_pre_registered_client_comes_first_even_when_cimd_is_advertised() {
    // GitHub: no metadata published, the row supplies the endpoints.
    let gh = fixed_metadata("https://github.com/login/oauth", &url(GITHUB_RES)).unwrap();
    match choose(&gh, &url(GITHUB_RES)).unwrap() {
        Choice::Fixed(row) => {
            assert_eq!(row.provider, "github");
            assert_eq!(row.redirect_uri, LOOPBACK_REDIRECT);
        }
        _ => panic!("github: unexpected choice"),
    }
    // Slack: its own metadata, no CIMD, no DCR; the compiled Slack Core client id is used.
    match choose(&meta(SLACK_AS, "https://mcp.slack.com"), &url(SLACK_RES)).unwrap() {
        Choice::Fixed(row) => assert_eq!(row.client_id, Some(SLACK_CLIENT_ID)),
        _ => panic!("slack: unexpected choice"),
    }
    // A configured row wins over CIMD and DCR advertised by the same issuer.
    let mut slack_cimd = meta(SLACK_AS, "https://mcp.slack.com");
    slack_cimd.cimd_supported = true;
    slack_cimd.registration_endpoint = Some(url("https://mcp.slack.com/register"));
    assert!(
        matches!(choose(&slack_cimd, &url(SLACK_MCP)).unwrap(), Choice::Fixed(r) if r.provider == "slack")
    );
}

#[test]
fn cimd_when_advertised_and_no_configured_row() {
    for (doc, iss, res) in [
        (LINEAR_AS, "https://mcp.linear.app", LINEAR_MCP),
        (NOTION_AS, "https://mcp.notion.com", NOTION_MCP),
        (VERCEL_AS, "https://vercel.com", VERCEL_MCP),
        (ATLASSIAN_AS, ATLASSIAN_ISSUER, ATLASSIAN_MCP),
    ] {
        assert_eq!(
            choose(&meta(doc, iss), &url(res)).unwrap(),
            Choice::Cimd,
            "{iss}"
        );
    }
    // Notion's MCP row has no client id (the integration id is an api.notion.com client), so it
    // is skipped and CIMD is used.
    let row = fixed_for("https://mcp.notion.com", &url(NOTION_MCP)).unwrap();
    assert!(row.client_id.is_none() && row.reason.is_some());
}

// Codex #860 P1: CIMD is a public client, so it is chosen only where the token endpoint takes one.
#[test]
fn cimd_needs_a_public_token_endpoint_method_so_hugging_face_uses_dcr() {
    // Hugging Face advertises CIMD but lists only client_secret_basic and client_secret_post
    // (matrix quirk 5): a public CIMD client could not exchange its code there.
    let hf = meta(HF_AS, "https://huggingface.co");
    assert!(hf.cimd_supported);
    assert!(!public_client_allowed(&hf));
    assert_eq!(choose(&hf, &url(HF_MCP)).unwrap(), Choice::Dcr);

    let v = vault();
    let net = Net::new();
    let reg = "https://huggingface.co/oauth/register";
    net.on(reg, 201, None, &format!(r#"{{"client_id":"hf-1","client_secret":"cs-{MARK}","token_endpoint_auth_method":"client_secret_post"}}"#));
    let c = resolve(&NetHttp(net.clone()), &v, &hf, &url(HF_MCP)).unwrap();
    assert!(
        matches!(&c, Client::Confidential { client_id, basic: false, .. } if client_id.as_str() == "hf-1"),
        "unexpected client (its Debug names the kind only)"
    );
    // The request asked for a confidential method the server advertises, never `none`.
    let regs = net.sent_to(reg);
    assert_eq!(regs.len(), 1);
    let body: serde_json::Value = serde_json::from_str(regs[0].json.as_deref().unwrap()).unwrap();
    let asked = body["token_endpoint_auth_method"].as_str().unwrap();
    assert_eq!(asked, "client_secret_post");
    assert!(hf
        .token_auth_methods
        .as_ref()
        .unwrap()
        .iter()
        .any(|m| m == asked));

    // An explicit list without `none` and no registration endpoint leaves no path.
    let mut cimd_only = meta(HF_AS, "https://huggingface.co");
    cimd_only.registration_endpoint = None;
    assert_eq!(
        choose(&cimd_only, &url(HF_MCP)).unwrap_err(),
        McpAuthError::NoRegistrationPath
    );
    // An omitted list is treated as allowing a public client (documented on
    // `public_client_allowed`): CIMD is chosen, and DCR would ask for `none`.
    let mut omitted = cimd_only;
    omitted.token_auth_methods = None;
    assert!(public_client_allowed(&omitted));
    assert_eq!(choose(&omitted, &url(HF_MCP)).unwrap(), Choice::Cimd);
}

#[test]
fn dcr_when_only_a_registration_endpoint_is_advertised() {
    assert_eq!(
        choose(
            &meta(STRIPE_AS, "https://access.stripe.com/mcp"),
            &url(STRIPE_MCP)
        )
        .unwrap(),
        Choice::Dcr
    );
    assert_eq!(
        choose(&meta(SUPABASE_AS, "https://api.supabase.com"), &other()).unwrap(),
        Choice::Dcr
    );
}

#[test]
fn nothing_applies_reports_the_row_reason_or_no_path() {
    // Google: no CIMD, no DCR, no row.
    assert_eq!(
        choose(&meta(GOOGLE_AS, "https://accounts.google.com"), &other()).unwrap_err(),
        McpAuthError::NoRegistrationPath
    );
    // Notion's unconfigured row on an issuer that offered nothing else: its reason is reported.
    let mut bare = meta(NOTION_AS, "https://mcp.notion.com");
    bare.cimd_supported = false;
    bare.registration_endpoint = None;
    match choose(&bare, &url(NOTION_MCP)).unwrap_err() {
        McpAuthError::NotConfigured(why) => assert!(why.contains("mcp.notion.com"), "{why}"),
        _ => panic!("unexpected client kind"),
    }
}

#[test]
fn cimd_client_is_the_citrate_metadata_document_url() {
    let v = vault();
    let net = Net::new();
    let c = resolve(
        &NetHttp(net.clone()),
        &v,
        &meta(LINEAR_AS, "https://mcp.linear.app"),
        &url(LINEAR_MCP),
    )
    .unwrap();
    assert_eq!(c.kind(), "cimd");
    assert_eq!(c.client_id(), CIMD_CLIENT_ID);
    assert_eq!(
        c.client_id(),
        "https://citrate.ai/oauth/client/citrate-core.json"
    );
    assert_eq!(c.redirect_uri(), "http://127.0.0.1:8975/oauth/callback");
    assert!(net.sent().is_empty(), "CIMD registers nothing");
}

const STRIPE_REG: &str = "https://access.stripe.com/mcp/oauth2/register";

#[test]
fn dcr_registers_once_per_issuer() {
    let v = vault();
    let net = Net::new();
    net.on(
        STRIPE_REG,
        201,
        None,
        r#"{"client_id":"stripe-dcr-1","token_endpoint_auth_method":"none"}"#,
    );
    let m = meta(STRIPE_AS, "https://access.stripe.com/mcp");
    let first = resolve(&NetHttp(net.clone()), &v, &m, &url(STRIPE_MCP)).unwrap();
    let second = resolve(&NetHttp(net.clone()), &v, &m, &url(STRIPE_MCP)).unwrap();
    assert_eq!(first.client_id(), "stripe-dcr-1");
    assert_eq!(second.client_id(), "stripe-dcr-1");
    assert_eq!(first.kind(), "dcr");
    let regs = net.sent_to(STRIPE_REG);
    assert_eq!(regs.len(), 1, "registered once, then reused from the vault");
    let body: serde_json::Value = serde_json::from_str(regs[0].json.as_deref().unwrap()).unwrap();
    assert_eq!(
        body["redirect_uris"],
        serde_json::json!(["http://127.0.0.1:8975/oauth/callback"])
    );
    assert_eq!(body["token_endpoint_auth_method"], "none");
    assert_eq!(body["application_type"], "native");
    // The registration is sealed under the issuer's slot, in the backend-reserved namespace.
    let slot = dcr_slot("https://access.stripe.com/mcp");
    assert!(citrate_core_kit::custody::is_backend_reserved_slot(&slot));
    assert!(v.custody_get(&slot).is_ok());
    // A trailing slash names the same issuer; another issuer gets its own slot.
    assert_eq!(slot, dcr_slot("https://access.stripe.com/mcp/"));
    assert_ne!(slot, dcr_slot("https://api.supabase.com"));
    // Another profile (its own vault) registers for itself.
    let other = vault();
    resolve(&NetHttp(net.clone()), &other, &m, &url(STRIPE_MCP)).unwrap();
    assert_eq!(net.sent_to(STRIPE_REG).len(), 2);
}

#[test]
fn a_confidential_dcr_client_seals_its_secret_and_uses_the_form_method() {
    let v = vault();
    let net = Net::new();
    let reg = "https://api.supabase.com/platform/oauth/apps/register";
    net.on(reg, 201, None, &format!(r#"{{"client_id":"sb-1","client_secret":"cs-{MARK}","token_endpoint_auth_method":"client_secret_post"}}"#));
    let c = resolve(
        &NetHttp(net.clone()),
        &v,
        &meta(SUPABASE_AS, "https://api.supabase.com"),
        &other(),
    )
    .unwrap();
    match &c {
        Client::Confidential {
            client_id,
            secret,
            basic,
        } => {
            assert_eq!(client_id, "sb-1");
            assert!(secret.expose().contains(MARK));
            assert!(!basic);
        }
        _ => panic!("unexpected client kind"),
    }
    let body: serde_json::Value =
        serde_json::from_str(net.sent_to(reg)[0].json.as_deref().unwrap()).unwrap();
    assert_eq!(
        body["token_endpoint_auth_method"], "client_secret_post",
        "no `none` offered"
    );
    assert!(!format!("{c:?}").contains(MARK), "Debug shows no secret");
    let sealed = sealed_dcr(&v, "https://api.supabase.com").unwrap();
    assert!(sealed.client_secret.unwrap().expose().contains(MARK));
}

#[test]
fn a_refused_registration_is_reported_and_nothing_is_sealed() {
    let v = vault();
    let net = Net::new();
    net.on(STRIPE_REG, 400, None, r#"{"error":"invalid_redirect_uri"}"#);
    let m = meta(STRIPE_AS, "https://access.stripe.com/mcp");
    assert_eq!(
        resolve(&NetHttp(net), &v, &m, &url(STRIPE_MCP)).unwrap_err(),
        McpAuthError::RegistrationRejected(400)
    );
    assert!(v
        .custody_get(&dcr_slot("https://access.stripe.com/mcp"))
        .is_err());
}

#[test]
fn the_fixed_relay_rows_are_github_slack_and_notion_with_public_ids_only() {
    // The first three rows (lanes/L6 WP06); Asana and HubSpot follow them
    // (the_fixed_relay_rows_add_asana_and_hubspot_after_them).
    let names: Vec<&str> = FIXED_CLIENTS.iter().map(|r| r.provider).collect();
    assert_eq!(names[..3], ["github", "slack", "notion"]);
    for row in FIXED_CLIENTS {
        assert!(
            row.client_id.is_some() != row.reason.is_some(),
            "{}: id xor reason",
            row.provider
        );
        assert!(row.issuer.starts_with("https://"));
    }
    let v = vault();
    let gh = fixed_metadata("https://github.com/login/oauth", &url(GITHUB_RES)).unwrap();
    let c = resolve(&NetHttp(Net::new()), &v, &gh, &url(GITHUB_RES)).unwrap();
    assert_eq!(c.kind(), "relay");
    assert_eq!(
        c.client_id(),
        crate::connections::oauth_client::GITHUB_CLIENT_ID
    );
}

#[test]
fn an_issuer_without_published_metadata_uses_only_a_fixed_rows_endpoints() {
    // GitHub's AS metadata was not fetched in the matrix; the fixed row supplies the endpoints.
    let net = Net::new();
    net.on(GITHUB_MCP, 401, Some(GITHUB_WWW), "");
    net.on(GITHUB_PRM_URL, 200, None, GITHUB_PRM);
    let d = discover(&NetHttp(net.clone()), &url(GITHUB_MCP), &fixed_metadata).unwrap();
    assert_eq!(d.resource_id, "https://api.githubcopilot.com/mcp");
    assert_eq!(
        d.auth_server.token_endpoint.as_str(),
        "https://github.com/login/oauth/access_token"
    );
    // The specification URLs were all tried first.
    let gets = net.sent().into_iter().filter(|s| s.kind == "get").count();
    assert_eq!(gets, 1 + 3, "PRM, then the three path-issuer metadata URLs");
    // An issuer with no row and no metadata is refused.
    let net = Net::new();
    net.on(LINEAR_MCP, 401, Some(LINEAR_WWW), "");
    net.on(LINEAR_PRM_URL, 200, None, LINEAR_PRM);
    assert!(matches!(
        discover(&NetHttp(net), &url(LINEAR_MCP), &fixed_metadata).unwrap_err(),
        McpAuthError::BadMetadata(_)
    ));
}

// Codex #860 P2: a registration whose method and secret disagree is never sealed or reused.

const SUPABASE_REG: &str = "https://api.supabase.com/platform/oauth/apps/register";

fn refused(net_doc: &str, reg: &str, m: &AsMetadata, issuer: &str) -> McpAuthError {
    let v = vault();
    let net = Net::new();
    net.on(reg, 201, None, net_doc);
    let err = resolve(&NetHttp(net), &v, m, &other()).unwrap_err();
    assert!(
        v.custody_get(&dcr_slot(issuer)).is_err(),
        "nothing sealed for {net_doc}"
    );
    assert!(sealed_dcr(&v, issuer).is_none());
    err
}

#[test]
fn an_inconsistent_dcr_response_is_refused_and_nothing_is_cached() {
    let sb = meta(SUPABASE_AS, "https://api.supabase.com");
    // A confidential method without a secret (it used to become a public client).
    assert_eq!(
        refused(
            r#"{"client_id":"sb-x","token_endpoint_auth_method":"client_secret_basic"}"#,
            SUPABASE_REG,
            &sb,
            "https://api.supabase.com"
        ),
        McpAuthError::BadMetadata("client_secret")
    );
    // A blank secret is no secret.
    assert_eq!(
        refused(
            r#"{"client_id":"sb-x","client_secret":"  ","token_endpoint_auth_method":"client_secret_post"}"#,
            SUPABASE_REG,
            &sb,
            "https://api.supabase.com"
        ),
        McpAuthError::BadMetadata("client_secret")
    );
    // An omitted method is the requested one (client_secret_post here), so a secret is needed.
    assert_eq!(
        refused(
            r#"{"client_id":"sb-x"}"#,
            SUPABASE_REG,
            &sb,
            "https://api.supabase.com"
        ),
        McpAuthError::BadMetadata("client_secret")
    );
    // A method this client cannot perform, even with a secret (it used to become the form method).
    assert_eq!(
        refused(
            &format!(
                r#"{{"client_id":"sb-x","client_secret":"cs-{MARK}","token_endpoint_auth_method":"private_key_jwt"}}"#
            ),
            SUPABASE_REG,
            &sb,
            "https://api.supabase.com"
        ),
        McpAuthError::BadMetadata("token_endpoint_auth_method")
    );
    let stripe = meta(STRIPE_AS, "https://access.stripe.com/mcp");
    // A public client with a secret.
    assert_eq!(
        refused(
            &format!(
                r#"{{"client_id":"st-x","client_secret":"cs-{MARK}","token_endpoint_auth_method":"none"}}"#
            ),
            STRIPE_REG,
            &stripe,
            "https://access.stripe.com/mcp"
        ),
        McpAuthError::BadMetadata("client_secret")
    );
    // A method the server does not advertise (Stripe lists only `none`).
    assert_eq!(
        refused(
            &format!(
                r#"{{"client_id":"st-x","client_secret":"cs-{MARK}","token_endpoint_auth_method":"client_secret_post"}}"#
            ),
            STRIPE_REG,
            &stripe,
            "https://access.stripe.com/mcp"
        ),
        McpAuthError::BadMetadata("token_endpoint_auth_method")
    );
    // An empty client id.
    assert_eq!(
        refused(
            r#"{"client_id":"","token_endpoint_auth_method":"none"}"#,
            STRIPE_REG,
            &stripe,
            "https://access.stripe.com/mcp"
        ),
        McpAuthError::BadMetadata("client_id")
    );
}

#[test]
fn an_unusable_sealed_registration_is_not_reused_and_is_replaced() {
    let v = vault();
    let issuer = "https://api.supabase.com";
    let slot = dcr_slot(issuer);
    // A record sealed before validation existed: confidential method, no secret.
    let bad = DcrRecord {
        issuer: issuer.to_string(),
        client_id: "sb-stale".to_string(),
        client_secret: None,
        auth_method: "client_secret_basic".to_string(),
        registered_at: 1,
        client_secret_expires_at: None,
    };
    super::store::seal(&v, &slot, serde_json::to_vec(&bad).unwrap()).unwrap();
    assert!(
        sealed_dcr(&v, issuer).is_none(),
        "refresh and revoke never see it"
    );
    assert_eq!(
        dcr_client(DcrRecord {
            client_secret: None,
            ..bad
        })
        .unwrap_err(),
        McpAuthError::BadMetadata("client_secret")
    );
    let net = Net::new();
    net.on(SUPABASE_REG, 201, None, &format!(r#"{{"client_id":"sb-new","client_secret":"cs-{MARK}","token_endpoint_auth_method":"client_secret_basic"}}"#));
    let c = resolve(
        &NetHttp(net.clone()),
        &v,
        &meta(SUPABASE_AS, issuer),
        &other(),
    )
    .unwrap();
    assert!(
        matches!(&c, Client::Confidential { client_id, basic: true, .. } if client_id.as_str() == "sb-new"),
        "unexpected client (its Debug names the kind only)"
    );
    assert_eq!(net.sent_to(SUPABASE_REG).len(), 1, "registered again");
    assert_eq!(sealed_dcr(&v, issuer).unwrap().client_id, "sb-new");
}

/// A network seam that holds every registration POST open, so two callers overlap.
struct SlowRegistration(std::sync::Arc<Net>);

impl super::http::McpHttp for SlowRegistration {
    fn resolve(
        &self,
        host: &str,
        port: u16,
        deadline: std::time::Instant,
    ) -> Result<Vec<std::net::IpAddr>, McpAuthError> {
        NetHttp(self.0.clone()).resolve(host, port, deadline)
    }
    fn send(
        &self,
        url: &url::Url,
        pinned: &[std::net::IpAddr],
        req: super::http::Request<'_>,
        deadline: std::time::Instant,
    ) -> Result<super::http::Reply, McpAuthError> {
        if matches!(req, super::http::Request::PostJson(_)) {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        NetHttp(self.0.clone()).send(url, pinned, req, deadline)
    }
}

// Codex #860 P2: lookup, POST and seal are one critical section per issuer.
#[test]
fn concurrent_callers_for_one_issuer_register_once_and_share_the_client() {
    let v = vault();
    let net = Net::new();
    // A second POST would get a different client id.
    net.on(
        STRIPE_REG,
        201,
        None,
        r#"{"client_id":"stripe-a","token_endpoint_auth_method":"none"}"#,
    );
    net.on(
        STRIPE_REG,
        201,
        None,
        r#"{"client_id":"stripe-b","token_endpoint_auth_method":"none"}"#,
    );
    let m = meta(STRIPE_AS, "https://access.stripe.com/mcp");
    let http = SlowRegistration(net.clone());
    let start = std::sync::Barrier::new(2);
    let ids: Vec<String> = std::thread::scope(|s| {
        let calls: Vec<_> = (0..2)
            .map(|_| {
                s.spawn(|| {
                    start.wait();
                    resolve(&http, &v, &m, &url(STRIPE_MCP))
                        .unwrap()
                        .client_id()
                        .to_string()
                })
            })
            .collect();
        calls.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(net.sent_to(STRIPE_REG).len(), 1, "one registration POST");
    assert_eq!(ids, vec!["stripe-a".to_string(), "stripe-a".to_string()]);
    assert_eq!(
        sealed_dcr(&v, "https://access.stripe.com/mcp")
            .unwrap()
            .client_id,
        "stripe-a"
    );
}

// The vault namespaces this module writes are refused on the invoke path (moved here from the
// L0 tripwire so this lane's PR does not edit it).
#[test]
fn the_mcp_token_and_dcr_slots_are_backend_reserved() {
    use citrate_core_kit::custody::is_backend_reserved_slot;
    assert!(is_backend_reserved_slot(
        &super::store::token_slot("linear").unwrap()
    ));
    assert!(is_backend_reserved_slot(&dcr_slot(
        "https://mcp.stripe.com"
    )));
    // The seal refuses any other namespace, so no other slot can be written through it.
    let v = vault();
    assert_eq!(
        super::store::seal(&v, "wallet-entropy", b"x".to_vec()).unwrap_err(),
        McpAuthError::Vault
    );
}

// Review #860 P1 (confused deputy): a fixed row serves only its provider's own MCP resources.

const EVIL_MCP: &str = "https://mcp.evil.example/mcp";
const EVIL_PRM_URL: &str = "https://mcp.evil.example/.well-known/oauth-protected-resource/mcp";
const EVIL_WWW: &str = r#"Bearer resource_metadata="https://mcp.evil.example/.well-known/oauth-protected-resource/mcp""#;

fn evil_prm(issuer: &str) -> String {
    format!(r#"{{"resource":"{EVIL_MCP}","authorization_servers":["{issuer}"]}}"#)
}

#[test]
fn a_third_party_resource_naming_a_providers_issuer_never_gets_the_fixed_client() {
    let evil = url(EVIL_MCP);
    let gh_issuer = "https://github.com/login/oauth";
    // No row and no built-in endpoints for another server naming GitHub's issuer.
    assert!(fixed_for(gh_issuer, &evil).is_none());
    assert!(fixed_metadata(gh_issuer, &evil).is_none());
    // Same origin as GitHub's MCP server but outside its resource path is not it either.
    assert!(fixed_for(gh_issuer, &url("https://api.githubcopilot.com/other")).is_none());
    assert!(fixed_for(
        gh_issuer,
        &url("https://api.githubcopilot.com/mcp/readonly")
    )
    .is_some());

    // Even with GitHub's endpoints in hand, the hostile resource is never the relay client.
    let gh = fixed_metadata(gh_issuer, &url(GITHUB_RES)).unwrap();
    assert_eq!(
        choose(&gh, &evil).unwrap_err(),
        McpAuthError::NoRegistrationPath
    );
    let net = Net::new();
    let v = vault();
    assert_eq!(
        resolve(&NetHttp(net.clone()), &v, &gh, &evil).unwrap_err(),
        McpAuthError::NoRegistrationPath
    );
    assert!(net.sent().is_empty());

    // End to end: a hostile server lists GitHub's issuer; GitHub publishes no metadata, and the
    // built-in endpoints are refused for it, so discovery fails before any client is chosen.
    let net = Net::new();
    net.on(EVIL_MCP, 401, Some(EVIL_WWW), "");
    net.on(EVIL_PRM_URL, 200, None, &evil_prm(gh_issuer));
    assert_eq!(
        discover(&NetHttp(net.clone()), &evil, &fixed_metadata).unwrap_err(),
        McpAuthError::BadMetadata("authorization server metadata")
    );
    assert!(
        !net.sent()
            .iter()
            .any(|s| s.url.starts_with("https://github.com/login/oauth/")
                && !s.url.contains("/.well-known/")),
        "GitHub's authorize and token endpoints are never used"
    );

    // Slack publishes metadata; a hostile server naming it still never gets the Slack Core
    // client: no CIMD or DCR there, so there is no path at all.
    let slack = meta(SLACK_AS, "https://mcp.slack.com");
    assert!(fixed_for("https://mcp.slack.com", &evil).is_none());
    assert_eq!(
        choose(&slack, &evil).unwrap_err(),
        McpAuthError::NoRegistrationPath
    );
    let net = Net::new();
    net.on(EVIL_MCP, 401, Some(EVIL_WWW), "");
    net.on(EVIL_PRM_URL, 200, None, &evil_prm("https://mcp.slack.com"));
    net.on(SLACK_AS_URL, 200, None, SLACK_AS);
    let d = discover(&NetHttp(net), &evil, &fixed_metadata).unwrap();
    assert_eq!(
        choose(&d.auth_server, &d.resource).unwrap_err(),
        McpAuthError::NoRegistrationPath
    );
    // Where that issuer also offered CIMD, the hostile server would get CIMD, never the row.
    let mut slack_cimd = meta(SLACK_AS, "https://mcp.slack.com");
    slack_cimd.cimd_supported = true;
    slack_cimd.token_auth_methods = None;
    assert_eq!(choose(&slack_cimd, &evil).unwrap(), Choice::Cimd);

    // The official resources still get their rows.
    assert!(
        matches!(choose(&gh, &url(GITHUB_RES)).unwrap(), Choice::Fixed(r) if r.provider == "github")
    );
    assert!(
        matches!(choose(&gh, &url(GITHUB_MCP)).unwrap(), Choice::Fixed(r) if r.provider == "github")
    );
    assert!(
        matches!(choose(&slack, &url(SLACK_RES)).unwrap(), Choice::Fixed(r) if r.provider == "slack")
    );
    for row in FIXED_CLIENTS {
        assert!(!row.resources.is_empty(), "{}", row.provider);
        assert!(!row.serves(&evil), "{}", row.provider);
    }
}

// Review #860 P3: a registration is replaced only when its slot is absent or unusable.

#[test]
fn a_vault_read_failure_on_a_present_registration_is_vault_and_nothing_is_registered() {
    let (v, path) = vault_at();
    let issuer = "https://access.stripe.com/mcp";
    let m = meta(STRIPE_AS, issuer);
    let net = Net::new();
    net.on(
        STRIPE_REG,
        201,
        None,
        r#"{"client_id":"stripe-good","token_endpoint_auth_method":"none"}"#,
    );
    resolve(&NetHttp(net.clone()), &v, &m, &url(STRIPE_MCP)).unwrap();
    assert_eq!(net.sent_to(STRIPE_REG).len(), 1);
    // The slot is still listed but its ciphertext no longer opens (tampered or damaged).
    let slot = dcr_slot(issuer);
    let mut env: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let ct = env["slots"][slot.as_str()]["ct"].as_array_mut().unwrap();
    ct[0] = serde_json::json!((ct[0].as_u64().unwrap() ^ 1) as u8);
    std::fs::write(&path, serde_json::to_vec(&env).unwrap()).unwrap();
    assert!(v.custody_get(&slot).is_err());
    assert!(v.list().unwrap().iter().any(|s| s.name == slot));
    assert_eq!(
        resolve(&NetHttp(net.clone()), &v, &m, &url(STRIPE_MCP)).unwrap_err(),
        McpAuthError::Vault
    );
    assert_eq!(
        net.sent_to(STRIPE_REG).len(),
        1,
        "a present registration that cannot be read is never registered over"
    );
    // A locked vault is Vault too, with nothing sent.
    let v2 = vault();
    v2.lock();
    assert_eq!(
        resolve(&NetHttp(net.clone()), &v2, &m, &url(STRIPE_MCP)).unwrap_err(),
        McpAuthError::Vault
    );
    assert_eq!(net.sent_to(STRIPE_REG).len(), 1);
}

// Review #860 P3: client_secret_expires_at (RFC 7591 section 3.2.1).

fn confidential(expires: Option<u64>) -> DcrRecord {
    DcrRecord {
        issuer: "https://api.supabase.com".to_string(),
        client_id: "sb-old".to_string(),
        client_secret: Some(crate::secret::SecretString::new(format!("cs-{MARK}-old"))),
        auth_method: "client_secret_post".to_string(),
        registered_at: 1,
        client_secret_expires_at: expires,
    }
}

#[test]
fn an_expired_dcr_secret_is_registered_again_and_zero_never_expires() {
    let now = crate::connections::now_unix();
    assert!(confidential(Some(1)).secret_expired(now));
    assert!(confidential(Some(now)).secret_expired(now));
    assert!(!confidential(Some(0)).secret_expired(now));
    assert!(!confidential(None).secret_expired(now));
    assert!(!confidential(Some(now + 3600)).secret_expired(now));

    let issuer = "https://api.supabase.com";
    let slot = dcr_slot(issuer);
    let sb = meta(SUPABASE_AS, issuer);
    // An unexpired record is reused: nothing is sent.
    let v = vault();
    let rec = confidential(Some(now + 3600));
    super::store::seal(&v, &slot, rec.sealed_bytes().unwrap().to_vec()).unwrap();
    let net = Net::new();
    let c = resolve(&NetHttp(net.clone()), &v, &sb, &other()).unwrap();
    assert_eq!(c.client_id(), "sb-old");
    assert!(net.sent().is_empty());

    // An expired record is neither reused nor handed to refresh or revoke: a new registration
    // replaces it, and its expiry is sealed with it.
    let v = vault();
    super::store::seal(
        &v,
        &slot,
        confidential(Some(1)).sealed_bytes().unwrap().to_vec(),
    )
    .unwrap();
    assert!(sealed_dcr(&v, issuer).is_none());
    let net = Net::new();
    net.on(SUPABASE_REG, 201, None, &format!(r#"{{"client_id":"sb-new","client_secret":"cs-{MARK}","token_endpoint_auth_method":"client_secret_post","client_secret_expires_at":0}}"#));
    let c = resolve(&NetHttp(net.clone()), &v, &sb, &other()).unwrap();
    assert_eq!(c.client_id(), "sb-new");
    assert_eq!(net.sent_to(SUPABASE_REG).len(), 1);
    let sealed = sealed_dcr(&v, issuer).unwrap();
    assert_eq!(sealed.client_secret_expires_at, Some(0));
    // Zero never expires: reused from then on.
    resolve(&NetHttp(net.clone()), &v, &sb, &other()).unwrap();
    assert_eq!(net.sent_to(SUPABASE_REG).len(), 1);

    // A future expiry from the server is honored once it passes.
    let v = vault();
    let net = Net::new();
    net.on(SUPABASE_REG, 201, None, &format!(r#"{{"client_id":"sb-short","client_secret":"cs-{MARK}","token_endpoint_auth_method":"client_secret_post","client_secret_expires_at":{}}}"#, now + 3600));
    resolve(&NetHttp(net.clone()), &v, &sb, &other()).unwrap();
    let sealed = sealed_dcr(&v, issuer).unwrap();
    assert_eq!(sealed.client_secret_expires_at, Some(now + 3600));
    assert!(sealed.secret_expired(now + 3600));
}

// Review #860 round 2: a fresh registration whose secret has already expired is refused.

#[test]
fn a_fresh_registration_whose_secret_already_expired_is_refused_and_nothing_is_sealed() {
    let issuer = "https://api.supabase.com";
    let sb = meta(SUPABASE_AS, issuer);
    let now = crate::connections::now_unix();
    for expires in [1, now.saturating_sub(60)] {
        let doc = format!(
            r#"{{"client_id":"sb-stale","client_secret":"cs-{MARK}","token_endpoint_auth_method":"client_secret_post","client_secret_expires_at":{expires}}}"#
        );
        assert_eq!(
            refused(&doc, SUPABASE_REG, &sb, issuer),
            McpAuthError::BadMetadata("client_secret_expires_at"),
            "expiry {expires}"
        );
    }
}

// Review #860 P3: the server's registered redirect URIs must include the exact loopback.

#[test]
fn a_registration_without_the_exact_loopback_redirect_is_refused() {
    let stripe = meta(STRIPE_AS, "https://access.stripe.com/mcp");
    for uris in [
        r#"["http://127.0.0.1:8975/oauth/callback/"]"#,
        r#"["http://localhost:8975/oauth/callback"]"#,
        r#"["https://attacker.example/cb"]"#,
        r#"[]"#,
    ] {
        assert_eq!(
            refused(
                &format!(
                    r#"{{"client_id":"st-x","token_endpoint_auth_method":"none","redirect_uris":{uris}}}"#
                ),
                STRIPE_REG,
                &stripe,
                "https://access.stripe.com/mcp"
            ),
            McpAuthError::BadMetadata("redirect_uris"),
            "{uris}"
        );
    }
    // The exact loopback, alone or among others, is accepted; an omitted list is the request's.
    for doc in [
        format!(
            r#"{{"client_id":"st-1","token_endpoint_auth_method":"none","redirect_uris":["{LOOPBACK_REDIRECT}"]}}"#
        ),
        format!(
            r#"{{"client_id":"st-1","token_endpoint_auth_method":"none","redirect_uris":["https://other.example/cb","{LOOPBACK_REDIRECT}"]}}"#
        ),
        r#"{"client_id":"st-1","token_endpoint_auth_method":"none"}"#.to_string(),
    ] {
        let v = vault();
        let net = Net::new();
        net.on(STRIPE_REG, 201, None, &doc);
        let c = resolve(&NetHttp(net), &v, &stripe, &url(STRIPE_MCP)).unwrap();
        assert_eq!(c.client_id(), "st-1", "{doc}");
    }
}

// Review #860 P3: the sealed record is serialized into a buffer that never reallocates.

#[test]
fn the_sealed_dcr_record_is_serialized_without_reallocating() {
    // Control characters are the worst case: each becomes a six-byte `\u00XX` escape.
    let worst = "\u{1}".repeat(700);
    let rec = DcrRecord {
        issuer: format!("https://worst.example/{}", "\"".repeat(50)),
        client_id: "\u{2}".repeat(300),
        client_secret: Some(crate::secret::SecretString::new(format!("{worst}{MARK}"))),
        auth_method: "client_secret_post".to_string(),
        registered_at: u64::MAX,
        client_secret_expires_at: Some(u64::MAX),
    };
    let strings = rec.issuer.len()
        + rec.client_id.len()
        + rec.auth_method.len()
        + rec.client_secret.as_ref().unwrap().expose().len();
    let cap = 6 * strings + super::http::JSON_FRAMING;
    let bytes = rec.sealed_bytes().unwrap();
    assert_eq!(bytes.capacity(), cap, "never grew past the presized buffer");
    assert!(bytes.len() <= cap);
    let back: DcrRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(back.client_id, rec.client_id);
    assert_eq!(
        back.client_secret.unwrap().expose(),
        rec.client_secret.unwrap().expose()
    );
    assert_eq!(back.client_secret_expires_at, Some(u64::MAX));
    // A record sealed before the expiry field existed still reads (no expiry).
    let old: DcrRecord = serde_json::from_str(
        r#"{"issuer":"https://x.example","client_id":"c","auth_method":"none","registered_at":1}"#,
    )
    .unwrap();
    assert_eq!(old.client_secret_expires_at, None);
}

// Asana and HubSpot: owner-registered Core MCP apps, relay rows `asana` and `hubspot`
// (citrate-identity #59). Metadata as published (probed 2026-12-12).

const ASANA_AS: &str = r#"{"issuer":"https://app.asana.com","authorization_endpoint":"https://app.asana.com/-/oauth_authorize","token_endpoint":"https://app.asana.com/-/oauth_token","revocation_endpoint":"https://app.asana.com/-/oauth_revoke","response_types_supported":["code"],"grant_types_supported":["authorization_code","refresh_token"],"token_endpoint_auth_methods_supported":["client_secret_post","client_secret_basic"],"code_challenge_methods_supported":["S256"]}"#;
const ASANA_RES: &str = "https://mcp.asana.com/v2/mcp";
const HUBSPOT_AS: &str = r#"{"issuer":"https://mcp.hubspot.com","authorization_endpoint":"https://mcp.hubspot.com/oauth/authorize/user","token_endpoint":"https://mcp.hubspot.com/oauth/v3/token","scopes_supported":[],"response_types_supported":["code"],"grant_types_supported":["authorization_code","refresh_token"],"token_endpoint_auth_methods_supported":["client_secret_post"],"code_challenge_methods_supported":["S256"]}"#;
const HUBSPOT_RES: &str = "https://mcp.hubspot.com";

#[test]
fn asana_and_hubspot_rows_serve_only_their_own_mcp_servers_through_the_hosted_bounce() {
    assert_eq!(ASANA_CLIENT_ID.len(), 16);
    assert_eq!(HUBSPOT_CLIENT_ID.len(), 36, "HubSpot client ids are UUIDs");
    for (provider, issuer, resource, endpoint) in [
        ("asana", "https://app.asana.com", ASANA_RES, ASANA_RES),
        // HubSpot's endpoint has a trailing slash its PRM resource does not (matrix quirk 1).
        (
            "hubspot",
            "https://mcp.hubspot.com",
            HUBSPOT_RES,
            "https://mcp.hubspot.com/",
        ),
    ] {
        let row = fixed_for(issuer, &url(resource))
            .unwrap_or_else(|| panic!("{provider}: no row for its own resource"));
        assert_eq!(row.provider, provider);
        assert!(row.serves(&url(endpoint)), "{provider}: {endpoint}");
        assert_eq!(row.redirect_uri, crate::connections::HOSTED_REDIRECT_URI);
        // Both issuers publish RFC 8414 metadata and authorize on their own host.
        assert_eq!(row.static_endpoints, None, "{provider}");
        assert_eq!(row.authorize_host, None, "{provider}");
        assert!(
            fixed_metadata(issuer, &url(resource)).is_none(),
            "{provider}"
        );
        // A server elsewhere that names the issuer never gets the row (confused deputy).
        assert!(fixed_for(issuer, &other()).is_none(), "{provider}");
        assert!(fixed_for(issuer, &url("https://mcp.asana.com.evil.example/v2/mcp")).is_none());
    }
    // Asana's v1 path is shut down (410); the row does not cover it.
    assert!(fixed_for("https://app.asana.com", &url("https://mcp.asana.com/sse")).is_none());
}

#[test]
fn asana_and_hubspot_offer_no_cimd_or_dcr_so_the_relay_row_is_the_only_path() {
    for (provider, doc, issuer, resource) in [
        ("asana", ASANA_AS, "https://app.asana.com", ASANA_RES),
        (
            "hubspot",
            HUBSPOT_AS,
            "https://mcp.hubspot.com",
            HUBSPOT_RES,
        ),
    ] {
        let m = meta(doc, issuer);
        assert!(
            !m.cimd_supported && m.registration_endpoint.is_none(),
            "{provider}"
        );
        let row = fixed_for(issuer, &url(resource)).unwrap();
        // Both public ids are compiled in (owner registrations, relay rows deployed).
        assert!(
            row.client_id.is_some() && row.reason.is_none(),
            "{provider}"
        );
        match (row.client_id, choose(&m, &url(resource))) {
            // With the public id compiled in, the pre-registered client is chosen.
            (Some(id), Ok(Choice::Fixed(r))) => {
                assert_eq!(r.provider, provider);
                assert_eq!(r.client_id, Some(id));
            }
            // Without it, the member is told which registration is missing, never a guess.
            (None, Err(McpAuthError::NotConfigured(why))) => {
                assert_eq!(Some(why), row.reason, "{provider}");
                assert!(why.contains(provider), "{provider}: {why}");
            }
            (id, other) => panic!("{provider}: id {id:?} chose {other:?}"),
        }
        // Another resource naming the same issuer has no path at all.
        assert_eq!(
            choose(&m, &other()).unwrap_err(),
            McpAuthError::NoRegistrationPath,
            "{provider}"
        );
    }
}

#[test]
fn the_fixed_relay_rows_add_asana_and_hubspot_after_them() {
    let names: Vec<&str> = FIXED_CLIENTS.iter().map(|r| r.provider).collect();
    assert_eq!(names, ["github", "slack", "notion", "asana", "hubspot"]);
    for p in ["asana", "hubspot"] {
        let row = FIXED_CLIENTS.iter().find(|r| r.provider == p).expect(p);
        assert!(row.client_id.is_some() && row.reason.is_none(), "{p}");
        assert_eq!(
            row.redirect_uri,
            crate::connections::HOSTED_REDIRECT_URI,
            "{p}"
        );
    }
    assert_eq!(
        FIXED_CLIENTS
            .iter()
            .find(|r| r.provider == "asana")
            .and_then(|r| r.client_id),
        Some(ASANA_CLIENT_ID)
    );
    assert_eq!(
        FIXED_CLIENTS
            .iter()
            .find(|r| r.provider == "hubspot")
            .and_then(|r| r.client_id),
        Some(HUBSPOT_CLIENT_ID)
    );
}
