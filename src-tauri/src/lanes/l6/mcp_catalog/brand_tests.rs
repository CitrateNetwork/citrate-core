//! L6-WP07: the verified brand servers pinned in the binary. Each row comes from the provider
//! matrix (citrate-federation `.agentile/planset/2026-11-07-v060/evidence/
//! L6-WP07_MCP_PROVIDER_MATRIX_2026-11-28.md`), status `supported`, plus the two
//! approval-dependent rows whose owner registration is done (Asana, HubSpot: `Client::Relay`).
use super::brand::{Auth, Client, BRAND_SERVERS};
use std::collections::BTreeSet;

/// The domains each brand publishes its server and docs on, written apart from the table so a
/// URL typo or a look-alike host in the table fails here.
fn brand_domains(id: &str) -> &'static [&'static str] {
    match id {
        "notion" => &["notion.com"],
        "linear" => &["linear.app"],
        "vercel" => &["vercel.com"],
        "atlassian" => &["atlassian.com"],
        "huggingface" => &["huggingface.co"],
        "stripe" => &["stripe.com"],
        "cloudflare"
        | "cloudflare-bindings"
        | "cloudflare-observability"
        | "cloudflare-docs"
        | "cloudflare-containers"
        | "cloudflare-browser"
        | "cloudflare-dex"
        | "cloudflare-casb"
        | "cloudflare-agents-docs" => &["cloudflare.com"],
        "sentry" => &["sentry.dev", "sentry.io"],
        "supabase" => &["supabase.com"],
        "neon" => &["neon.tech", "neon.com"],
        "asana" => &["asana.com"],
        "hubspot" => &["hubspot.com"],
        _ => &[],
    }
}

fn host(url: &str) -> &str {
    url.strip_prefix("https://")
        .and_then(|r| r.split(['/', '?', '#']).next())
        .unwrap_or("")
}

fn on_domain(h: &str, domains: &[&str]) -> bool {
    domains
        .iter()
        .any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

#[test]
fn every_entry_is_https_on_the_brands_domain() {
    for s in BRAND_SERVERS {
        let domains = brand_domains(s.id);
        assert!(!domains.is_empty(), "{}: no brand domain recorded", s.id);
        assert!(s.url.starts_with("https://"), "{}: {}", s.id, s.url);
        let h = host(s.url);
        assert!(
            !h.is_empty() && !h.contains('@') && !h.contains(':'),
            "{}: host {h:?}",
            s.id
        );
        assert!(on_domain(h, domains), "{}: {h} is not on {domains:?}", s.id);
        assert!(
            s.url.bytes().all(|c| c.is_ascii_graphic()),
            "{}: url has spaces or non-ASCII",
            s.id
        );
    }
}

#[test]
fn every_entry_has_source_and_checked_date() {
    for s in BRAND_SERVERS {
        assert!(
            s.source.starts_with("https://"),
            "{}: source {}",
            s.id,
            s.source
        );
        assert!(
            on_domain(host(s.source), brand_domains(s.id)),
            "{}: the source {} is not the publisher's own page",
            s.id,
            s.source
        );
        let b = s.checked.as_bytes();
        assert!(
            b.len() == 10
                && b[4] == b'-'
                && b[7] == b'-'
                && b.iter()
                    .enumerate()
                    .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit()),
            "{}: checked {:?} is not YYYY-MM-DD",
            s.id,
            s.checked
        );
        // The matrix probes ran 2026-11-28; an older date means a row was not re-checked.
        assert!(s.checked >= "2026-11-28", "{}: checked {}", s.id, s.checked);
        for text in [s.name, s.publisher, s.summary] {
            assert!(
                !text.trim().is_empty() && text.chars().count() <= 200,
                "{}: {text:?}",
                s.id
            );
            assert!(!text.contains('\u{2014}'), "{}: no em-dashes in copy", s.id);
        }
    }
}

#[test]
fn no_duplicate_ids_or_urls() {
    let mut ids = BTreeSet::new();
    let mut urls = BTreeSet::new();
    for s in BRAND_SERVERS {
        assert!(ids.insert(s.id), "duplicate id {}", s.id);
        assert!(
            urls.insert(s.url.trim_end_matches('/')),
            "duplicate url {}",
            s.url
        );
    }
}

#[test]
fn auth_mode_declared() {
    for s in BRAND_SERVERS {
        match (s.auth, s.client) {
            (Auth::None, Client::NotNeeded) => {}
            (Auth::Oauth, Client::Cimd | Client::CimdThenDcr | Client::Dcr | Client::Relay) => {}
            (a, c) => panic!("{}: auth {a:?} with client {c:?}", s.id),
        }
    }
    // Only the two Cloudflare documentation servers answer without sign-in (matrix: "docs. (no
    // auth)"; L7-WP16 probe 2026-11-29: agents.cloudflare.com/mcp answers initialize with 200).
    let open: Vec<&str> = BRAND_SERVERS
        .iter()
        .filter(|s| s.auth == Auth::None)
        .map(|s| s.id)
        .collect();
    assert_eq!(open, ["cloudflare-docs", "cloudflare-agents-docs"]);
}

#[test]
fn write_tools_are_off_by_default() {
    for s in BRAND_SERVERS {
        assert!(
            !s.write_tools_default,
            "{}: write tools on by default",
            s.id
        );
    }
}

#[test]
fn count_is_the_supported_rows_of_the_matrix() {
    // The lane file asked for 20 to 30 entries. The matrix verified 13 rows as `supported` (18 with the five L7-WP16 Cloudflare rows)
    // without a pending registration; WP07 says an entry that cannot be verified is left out,
    // never guessed. The floor rises as rows clear (matrix "Counts for WP07"): Asana and HubSpot
    // cleared with their owner registrations and relay rows (`Client::Relay`, 2026-12-12).
    let ids: BTreeSet<&str> = BRAND_SERVERS.iter().map(|s| s.id).collect();
    let want: BTreeSet<&str> = [
        "notion",
        "linear",
        "vercel",
        "atlassian",
        "huggingface",
        "stripe",
        "cloudflare",
        "cloudflare-bindings",
        "cloudflare-observability",
        "cloudflare-docs",
        "cloudflare-containers",
        "cloudflare-browser",
        "cloudflare-dex",
        "cloudflare-casb",
        "cloudflare-agents-docs",
        "sentry",
        "supabase",
        "neon",
        "asana",
        "hubspot",
    ]
    .into_iter()
    .collect();
    assert_eq!(ids, want);
    assert!((10..=30).contains(&BRAND_SERVERS.len()));
}

#[test]
fn rows_that_are_not_supported_are_left_out() {
    // approval-dependent (Slack, Gmail, Drive, Figma), supported only after an owner
    // registration (GitHub after WP13, X after its redirect), unverified (PayPal, Discord),
    // unsupported (LinkedIn) and deferred (Microsoft Work IQ). Asana and HubSpot left this list
    // when their registrations were done (`relay_rows_have_a_fixed_client_serving_their_url`).
    let banned = [
        "slack.com",
        "githubcopilot.com",
        "googleapis.com",
        "figma.com",
        "x.com",
        "paypal.com",
        "discord.com",
        "linkedin.com",
        "cloud.microsoft",
    ];
    for s in BRAND_SERVERS {
        assert!(!on_domain(host(s.url), &banned), "{}: {}", s.id, s.url);
    }
}

#[test]
fn ids_do_not_collide_with_reserved_names() {
    // Each id becomes the name of a user-added server on install, so it must pass the same form
    // check a member's entry does: a valid name, not a reserved one (mcp_servers.rs
    // RESERVED_SERVER_NAMES), and a URL the http transport accepts.
    for s in BRAND_SERVERS {
        let input = crate::mcp_servers::ServerInput {
            name: s.id.to_string(),
            transport: "http".to_string(),
            command: None,
            args: Vec::new(),
            cwd: None,
            url: Some(s.url.to_string()),
            env: Vec::new(),
            allow_write_tools: false,
            previous_name: None,
            auth: None,
        };
        let res = crate::mcp_servers::validate_input(&input);
        assert!(res.is_ok(), "{}: {:?}", s.id, res.err());
    }
    // Negative control: the check does refuse a reserved name.
    let reserved = crate::mcp_servers::ServerInput {
        name: "citrate".to_string(),
        transport: "http".to_string(),
        command: None,
        args: Vec::new(),
        cwd: None,
        url: Some("https://mcp.notion.com/mcp".to_string()),
        env: Vec::new(),
        allow_write_tools: false,
        previous_name: None,
        auth: None,
    };
    assert!(crate::mcp_servers::validate_input(&reserved).is_err());
}

// ---------------------------------------------------------------------------
// L7-WP16: Cloudflare's remote MCP servers. Source: Cloudflare's published list
// (developers.cloudflare.com .../mcp-servers-for-cloudflare/ and the cloudflare/mcp-server-cloudflare
// README, checked 2026-11-29), each endpoint probed unauthenticated the same day.
// ---------------------------------------------------------------------------

/// The Cloudflare rows the catalog must carry: the four pinned by L6-WP07 and the five added by
/// L7-WP16. Written apart from the table so a dropped or renamed row fails here.
const CLOUDFLARE_IDS: &[&str] = &[
    "cloudflare",
    "cloudflare-bindings",
    "cloudflare-observability",
    "cloudflare-docs",
    "cloudflare-containers",
    "cloudflare-browser",
    "cloudflare-dex",
    "cloudflare-casb",
    "cloudflare-agents-docs",
];

/// The documentation servers, the only Cloudflare rows that may need no sign-in.
const CLOUDFLARE_OPEN_IDS: &[&str] = &["cloudflare-docs", "cloudflare-agents-docs"];

fn cloudflare_rows() -> Vec<&'static super::brand::BrandServer> {
    let rows: Vec<_> = BRAND_SERVERS
        .iter()
        .filter(|s| s.publisher == "Cloudflare")
        .collect();
    let got: BTreeSet<&str> = rows.iter().map(|s| s.id).collect();
    let want: BTreeSet<&str> = CLOUDFLARE_IDS.iter().copied().collect();
    assert_eq!(got, want, "the Cloudflare rows differ from L7-WP16's list");
    rows
}

/// A Cloudflare MCP endpoint host: the API server, one label under `mcp.cloudflare.com`, or the
/// Agents SDK docs host. A suffix match on `cloudflare.com` alone is not enough: other
/// `cloudflare.com` hosts are not MCP servers, and look-alikes (`trycloudflare.com` quick
/// tunnels, `*.workers.dev`) are run by anyone.
fn is_cloudflare_mcp_host(h: &str) -> bool {
    if h == "mcp.cloudflare.com" || h == "agents.cloudflare.com" {
        return true;
    }
    h.strip_suffix(".mcp.cloudflare.com").is_some_and(|label| {
        !label.is_empty()
            && label
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    })
}

#[test]
fn cloudflare_entries_validate_against_catalog_schema() {
    let rows = cloudflare_rows();
    let view = super::catalog_view(
        &Err(citrate_components::catalog::CatalogError::KeyNotIssued),
        &Ok(BTreeSet::new()),
    );
    let json = serde_json::to_value(&view).expect("serializes");
    let entries = json["entries"].as_array().expect("entries");
    for s in rows {
        // The install form accepts the row as a user server (name, transport, URL).
        let input = crate::mcp_servers::ServerInput {
            name: s.id.to_string(),
            transport: "http".to_string(),
            command: None,
            args: Vec::new(),
            cwd: None,
            url: Some(s.url.to_string()),
            env: Vec::new(),
            allow_write_tools: false,
            previous_name: None,
            auth: None,
        };
        let res = crate::mcp_servers::validate_input(&input);
        assert!(res.is_ok(), "{}: {:?}", s.id, res.err());
        // The row appears in the catalog view in the frozen entry shape.
        let e = entries
            .iter()
            .find(|e| e["entryId"] == format!("brand:{}", s.id))
            .unwrap_or_else(|| panic!("{} is not in the catalog view", s.id));
        assert_eq!(e["trust"], "verified_brand", "{}", s.id);
        assert_eq!(e["publisher"], "Cloudflare", "{}", s.id);
        assert_eq!(e["remoteUrl"], s.url, "{}", s.id);
        assert_eq!(e["reviewedAt"], s.checked, "{}", s.id);
        assert!(e["packages"].as_array().is_some_and(|p| p.is_empty()));
        assert!(
            ["oauth", "none"].contains(&e["auth"].as_str().unwrap_or("")),
            "{}: auth {}",
            s.id,
            e["auth"]
        );
        assert!(
            ["cimd", "cimd_then_dcr", "dcr", "none"]
                .contains(&e["registration"].as_str().unwrap_or("")),
            "{}: registration {}",
            s.id,
            e["registration"]
        );
        // Streamable HTTP at /mcp: the retired /sse URLs answer 410 (Cloudflare README).
        assert!(s.url.ends_with("/mcp"), "{}: {}", s.id, s.url);
        assert!(s.checked >= "2026-11-28", "{}: checked {}", s.id, s.checked);
    }
}

#[test]
fn cloudflare_entries_use_oauth_not_pasted_secrets() {
    for s in cloudflare_rows() {
        if CLOUDFLARE_OPEN_IDS.contains(&s.id) {
            assert_eq!(
                (s.auth, s.client),
                (Auth::None, Client::NotNeeded),
                "{}: a docs row needs no sign-in",
                s.id
            );
        } else {
            // Signed in through the browser (CIMD or DCR, PKCE): never a pasted API token.
            assert_eq!(s.auth, Auth::Oauth, "{}: not OAuth", s.id);
            assert!(
                matches!(s.client, Client::Cimd | Client::Dcr),
                "{}: client {:?}",
                s.id,
                s.client
            );
        }
        // Nothing secret rides in the URL: no query, fragment or user info.
        let after_scheme = s.url.strip_prefix("https://").unwrap_or("");
        assert!(
            !s.url.contains(['?', '#']) && !host(s.url).contains('@'),
            "{}: {}",
            s.id,
            s.url
        );
        let lower = after_scheme.to_ascii_lowercase();
        for bad in ["token", "key", "secret", "auth="] {
            assert!(!lower.contains(bad), "{}: url mentions {bad}", s.id);
        }
        assert!(!s.write_tools_default, "{}: write tools on", s.id);
    }
}

#[test]
fn entries_point_only_at_cloudflare_hosts() {
    // Negative controls: the host rule refuses look-alikes and nested names.
    for bad in [
        "x.trycloudflare.com",
        "trycloudflare.com",
        "mcp.cloudflare.com.evil.example",
        "evilcloudflare.com",
        "a.b.mcp.cloudflare.com",
        ".mcp.cloudflare.com",
        "dash.cloudflare.com",
        "mcp.workers.dev",
        "MCP.CLOUDFLARE.COM",
    ] {
        assert!(!is_cloudflare_mcp_host(bad), "{bad} accepted");
    }
    for s in cloudflare_rows() {
        assert!(s.url.starts_with("https://"), "{}: {}", s.id, s.url);
        let h = host(s.url);
        assert!(
            is_cloudflare_mcp_host(h),
            "{}: {h} is not a Cloudflare MCP host",
            s.id
        );
        assert_eq!(
            host(s.source),
            "developers.cloudflare.com",
            "{}: source {}",
            s.id,
            s.source
        );
    }
    // And no other publisher's row points at a Cloudflare MCP host.
    for s in BRAND_SERVERS.iter().filter(|s| s.publisher != "Cloudflare") {
        assert!(!is_cloudflare_mcp_host(host(s.url)), "{}: {}", s.id, s.url);
    }
}

/// A `Relay` row signs in only through a fixed row for its issuer that serves the row's URL
/// (`mcp_auth::registration::fixed_for`); without one the member would reach a sign-in with no
/// registration path. Only Asana and HubSpot are relay rows, and both use the hosted bounce
/// that their Core apps and the relay's `asana` and `hubspot` rows are registered with.
#[test]
fn relay_rows_have_a_fixed_client_serving_their_url() {
    use crate::connections::mcp_auth::registration::FIXED_CLIENTS;
    let relay: Vec<&str> = BRAND_SERVERS
        .iter()
        .filter(|s| s.client == Client::Relay)
        .map(|s| s.id)
        .collect();
    assert_eq!(relay, ["asana", "hubspot"]);
    for s in BRAND_SERVERS.iter().filter(|s| s.client == Client::Relay) {
        let url = url::Url::parse(s.url).unwrap_or_else(|e| panic!("{}: {e}", s.id));
        let rows: Vec<_> = FIXED_CLIENTS.iter().filter(|r| r.serves(&url)).collect();
        assert_eq!(
            rows.len(),
            1,
            "{}: exactly one fixed row serves {}",
            s.id,
            s.url
        );
        let row = rows[0];
        assert_eq!(
            row.provider, s.id,
            "{}: the relay provider is the row id",
            s.id
        );
        assert_eq!(
            row.redirect_uri,
            crate::connections::HOSTED_REDIRECT_URI,
            "{}: the Core app is registered with the hosted bounce",
            s.id
        );
        // The public client id is compiled in, so the row is chosen, never skipped.
        assert!(
            row.client_id.is_some() && row.reason.is_none(),
            "{}: a relay brand row needs its compiled client id",
            s.id
        );
    }
}
