// L6-WP06 registration tests (lanes/L6 WP06 RED list: prefers_cimd_over_dcr_over_relay,
// dcr_registers_once_per_issuer), selection driven by the matrix metadata fixtures.

use super::discovery::{discover, parse_as_metadata, AsMetadata};
use super::fixtures::*;
use super::registration::*;
use super::{McpAuthError, CIMD_CLIENT_ID, LOOPBACK_REDIRECT};

fn meta(doc: &str, issuer: &str) -> AsMetadata {
    parse_as_metadata(doc, issuer).unwrap()
}

// The MCP 2025-11-25 order (lead decision 2026-11-28): pre-registered, then CIMD, then DCR.

#[test]
fn a_configured_pre_registered_client_comes_first_even_when_cimd_is_advertised() {
    // GitHub: no metadata published, the row supplies the endpoints.
    let gh = fixed_metadata("https://github.com/login/oauth").unwrap();
    match choose(&gh).unwrap() {
        Choice::Fixed(row) => {
            assert_eq!(row.provider, "github");
            assert_eq!(row.redirect_uri, LOOPBACK_REDIRECT);
        }
        other => panic!("github: {other:?}"),
    }
    // Slack: its own metadata, no CIMD, no DCR; the compiled Slack Core client id is used.
    match choose(&meta(SLACK_AS, "https://mcp.slack.com")).unwrap() {
        Choice::Fixed(row) => assert_eq!(row.client_id, Some(SLACK_CLIENT_ID)),
        other => panic!("slack: {other:?}"),
    }
    // A configured row wins over CIMD and DCR advertised by the same issuer.
    let mut slack_cimd = meta(SLACK_AS, "https://mcp.slack.com");
    slack_cimd.cimd_supported = true;
    slack_cimd.registration_endpoint = Some(url("https://mcp.slack.com/register"));
    assert!(matches!(choose(&slack_cimd).unwrap(), Choice::Fixed(r) if r.provider == "slack"));
}

#[test]
fn cimd_when_advertised_and_no_configured_row() {
    for (doc, iss) in [
        (LINEAR_AS, "https://mcp.linear.app"),
        (NOTION_AS, "https://mcp.notion.com"),
        (VERCEL_AS, "https://vercel.com"),
        (ATLASSIAN_AS, ATLASSIAN_ISSUER),
    ] {
        assert_eq!(choose(&meta(doc, iss)).unwrap(), Choice::Cimd, "{iss}");
    }
    // Notion's MCP row has no client id (the integration id is an api.notion.com client), so it
    // is skipped and CIMD is used.
    let row = fixed_for("https://mcp.notion.com").unwrap();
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
    assert_eq!(choose(&hf).unwrap(), Choice::Dcr);

    let v = vault();
    let net = Net::new();
    let reg = "https://huggingface.co/oauth/register";
    net.on(reg, 201, None, &format!(r#"{{"client_id":"hf-1","client_secret":"cs-{MARK}","token_endpoint_auth_method":"client_secret_post"}}"#));
    let c = resolve(&NetHttp(net.clone()), &v, &hf).unwrap();
    assert!(
        matches!(&c, Client::Confidential { client_id, basic: false, .. } if client_id.as_str() == "hf-1"),
        "{c:?}"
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
        choose(&cimd_only).unwrap_err(),
        McpAuthError::NoRegistrationPath
    );
    // An omitted list is treated as allowing a public client (documented on
    // `public_client_allowed`): CIMD is chosen, and DCR would ask for `none`.
    let mut omitted = cimd_only;
    omitted.token_auth_methods = None;
    assert!(public_client_allowed(&omitted));
    assert_eq!(choose(&omitted).unwrap(), Choice::Cimd);
}

#[test]
fn dcr_when_only_a_registration_endpoint_is_advertised() {
    assert_eq!(
        choose(&meta(STRIPE_AS, "https://access.stripe.com/mcp")).unwrap(),
        Choice::Dcr
    );
    assert_eq!(
        choose(&meta(SUPABASE_AS, "https://api.supabase.com")).unwrap(),
        Choice::Dcr
    );
}

#[test]
fn nothing_applies_reports_the_row_reason_or_no_path() {
    // Google: no CIMD, no DCR, no row.
    assert_eq!(
        choose(&meta(GOOGLE_AS, "https://accounts.google.com")).unwrap_err(),
        McpAuthError::NoRegistrationPath
    );
    // Notion's unconfigured row on an issuer that offered nothing else: its reason is reported.
    let mut bare = meta(NOTION_AS, "https://mcp.notion.com");
    bare.cimd_supported = false;
    bare.registration_endpoint = None;
    match choose(&bare).unwrap_err() {
        McpAuthError::NotConfigured(why) => assert!(why.contains("mcp.notion.com"), "{why}"),
        other => panic!("{other:?}"),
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
    let first = resolve(&NetHttp(net.clone()), &v, &m).unwrap();
    let second = resolve(&NetHttp(net.clone()), &v, &m).unwrap();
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
    resolve(&NetHttp(net.clone()), &other, &m).unwrap();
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
        other => panic!("{other:?}"),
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
        resolve(&NetHttp(net), &v, &m).unwrap_err(),
        McpAuthError::RegistrationRejected(400)
    );
    assert!(v
        .custody_get(&dcr_slot("https://access.stripe.com/mcp"))
        .is_err());
}

#[test]
fn the_fixed_relay_rows_are_github_slack_and_notion_with_public_ids_only() {
    let names: Vec<&str> = FIXED_CLIENTS.iter().map(|r| r.provider).collect();
    assert_eq!(names, vec!["github", "slack", "notion"]);
    for row in FIXED_CLIENTS {
        assert!(
            row.client_id.is_some() != row.reason.is_some(),
            "{}: id xor reason",
            row.provider
        );
        assert!(row.issuer.starts_with("https://"));
    }
    let v = vault();
    let gh = fixed_metadata("https://github.com/login/oauth").unwrap();
    let c = resolve(&NetHttp(Net::new()), &v, &gh).unwrap();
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
    let err = resolve(&NetHttp(net), &v, m).unwrap_err();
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
    let c = resolve(&NetHttp(net.clone()), &v, &meta(SUPABASE_AS, issuer)).unwrap();
    assert!(
        matches!(&c, Client::Confidential { client_id, basic: true, .. } if client_id.as_str() == "sb-new"),
        "{c:?}"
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
                    resolve(&http, &v, &m).unwrap().client_id().to_string()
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
