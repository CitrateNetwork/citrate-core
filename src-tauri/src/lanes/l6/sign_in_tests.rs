// L6-WP20b: signing in to a connection from the app. What is offered, where a row signs in, what
// is saved after, and the one decision that names a row's state. The flow itself (discovery,
// PKCE, state, issuer, exchange, seal) is covered where it lives (mcp_auth/flow_tests.rs).

use super::connectors::{build, build_with, GatewayReport, NativeRow, RecordMeta, MCP_SIGN_IN_OFF};
use super::mcp_catalog::brand::{Auth, Client, BRAND_SERVERS};
use super::sign_in::{
    attempts, endpoint, offers, pinned_at, save_input, state_of, unsaved_offers, Attempts, Phase,
    State, ALL_STATES, ATTEMPT_STALE_SECS, IN_PROGRESS, NOT_LISTED, OFFERED_BRANDS, PINNED,
    RECONSENT_REASON,
};
use crate::connections::mcp_auth::registration::{fixed_for, FIXED_CLIENTS};
use crate::connections::{ConnectionStatus, Service};
use crate::mcp_servers::{apply_save, sign_in_for, AuthRef, MemSecrets, Registry, ServerInput};

const LINEAR: &str = "https://mcp.linear.app/mcp/readonly";

fn server(reg: &mut Registry, name: &str, url: &str, auth: Option<AuthRef>) {
    let input: ServerInput = serde_json::from_value(serde_json::json!({
        "name": name, "transport": "http", "url": url
    }))
    .expect("input");
    apply_save(reg, ServerInput { auth, ..input }, &MemSecrets::default()).expect("save");
}

fn none(_: &str, _: &str) -> Option<RecordMeta> {
    None
}

fn sealed(_: &str, _: &str) -> Option<RecordMeta> {
    Some(RecordMeta {
        serves: true,
        scope: Some("read".into()),
        connected_at: 42,
        client_kind: "relay".into(),
        auth_required: false,
    })
}

fn no_phase(_: &str) -> Option<Phase> {
    None
}

fn rows_with(
    reg: &Registry,
    on: bool,
    record: &dyn Fn(&str, &str) -> Option<RecordMeta>,
    phase: &dyn Fn(&str) -> Option<Phase>,
) -> Vec<super::connectors::ConnectorView> {
    build_with(
        &[],
        true,
        reg,
        on,
        record,
        &GatewayReport::not_in_build(),
        &unsaved_offers(reg),
        phase,
        &|_| Ok(()),
    )
}

// ------------------------------------------------------------------ what is offered

/// The working set has a row to sign in from before anything is saved: the four brand rows and
/// the two servers pinned for sign-in, each once.
#[test]
fn the_working_set_is_offered_before_it_is_saved() {
    let ids: Vec<&str> = offers().iter().map(|b| b.id).collect();
    assert_eq!(
        ids,
        vec!["notion", "linear", "asana", "hubspot", "slack", "github"]
    );
    let rows = rows_with(&Registry::default(), true, &none, &no_phase);
    let listed: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        listed,
        vec![
            "mcp:notion",
            "mcp:linear",
            "mcp:asana",
            "mcp:hubspot",
            "mcp:slack",
            "mcp:github"
        ]
    );
    for r in &rows {
        assert_eq!(r.kind, "remote_mcp");
        assert!(!r.connected, "{}: nothing is sealed", r.id);
        assert_eq!(r.state, "not_connected");
        assert!(r.configured && r.not_configured_reason.is_none());
        assert!(!r.agent_tools.live, "{}: no row claims an agent tool", r.id);
    }
}

/// Every offered brand id is a real brand row, and no pinned row repeats a brand row.
#[test]
fn offered_rows_are_pinned_rows() {
    for id in OFFERED_BRANDS {
        assert!(BRAND_SERVERS.iter().any(|b| b.id == *id), "{id}");
    }
    for p in PINNED {
        assert!(BRAND_SERVERS.iter().all(|b| b.id != p.id), "{}", p.id);
        assert!(
            BRAND_SERVERS.iter().all(|b| b.url != p.url),
            "{}: a brand row already pins this URL",
            p.url
        );
    }
    for b in offers() {
        assert_eq!(b.auth, Auth::Oauth, "{}", b.id);
        assert!(!b.write_tools_default, "{}", b.id);
        assert!(b.url.starts_with("https://"), "{}", b.url);
        assert!(
            crate::connections::mcp_auth::store::valid_connector_id(b.id),
            "{}",
            b.id
        );
        assert_eq!(pinned_at(b.url).map(|p| p.id), Some(b.id));
    }
}

/// A row that signs in through the relay is one of the provider's own resources: its fixed
/// client serves the pinned URL, so the pinned row and the client cannot drift apart.
#[test]
fn a_relay_row_is_served_by_its_fixed_client() {
    for b in offers().into_iter().filter(|b| b.client == Client::Relay) {
        let url = url::Url::parse(b.url).expect("url");
        let row = FIXED_CLIENTS
            .iter()
            .find(|f| f.provider == b.id)
            .unwrap_or_else(|| panic!("{}: no fixed client", b.id));
        assert!(row.client_id.is_some(), "{}: client id compiled in", b.id);
        assert!(row.serves(&url), "{}: {} is not its resource", b.id, b.url);
        assert!(fixed_for(row.issuer, &url).is_some(), "{}", b.id);
    }
    // The GitHub row is the endpoint the 0.5.x migration names.
    let gh = PINNED.iter().find(|p| p.id == "github").expect("github");
    assert_eq!(
        gh.url,
        crate::connections::mcp_auth::migration::GITHUB_MCP_READONLY
    );
    assert_eq!(
        gh.id,
        crate::connections::mcp_auth::migration::GITHUB_CONNECTOR
    );
}

/// With MCP sign-in off, an offered row says so and cannot start.
#[test]
fn an_offered_row_says_when_sign_in_is_off() {
    for r in rows_with(&Registry::default(), false, &none, &no_phase) {
        assert!(!r.configured, "{}", r.id);
        assert_eq!(r.not_configured_reason.as_deref(), Some(MCP_SIGN_IN_OFF));
        assert_eq!(r.state, "not_connected");
    }
}

/// A saved server takes over its offer: one row per connection, never two.
#[test]
fn a_saved_server_replaces_its_offer() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    let rows = rows_with(&reg, true, &none, &no_phase);
    let linear: Vec<_> = rows.iter().filter(|r| r.id == "mcp:linear").collect();
    assert_eq!(linear.len(), 1);
    assert_eq!(
        rows[0].id, "mcp:linear",
        "the saved server's row comes first"
    );
    // Saved by hand at the same URL with no sign-in reference: the offer is withdrawn (the
    // member's own entry is not rewritten), so nothing signs in under that id.
    let mut reg = Registry::default();
    server(&mut reg, "my-linear", LINEAR, None);
    assert!(unsaved_offers(&reg).iter().all(|b| b.id != "linear"));
    assert_eq!(endpoint(&reg, "linear").err(), Some(NOT_LISTED));
    // Another server already signs in under the id: the offer is withdrawn too.
    let mut reg = Registry::default();
    let other = "https://acme.example/mcp";
    server(&mut reg, "acme", other, AuthRef::for_url("slack", other));
    assert!(unsaved_offers(&reg).iter().all(|b| b.id != "slack"));
    let at = endpoint(&reg, "slack").expect("the saved server's endpoint");
    assert_eq!(at.url.as_str(), other);
    assert!(at.save.is_none());
}

// ------------------------------------------------------------------ where a row signs in

/// The endpoint comes from the saved server or the pinned row, and from nowhere else.
#[test]
fn a_row_signs_in_only_at_its_saved_or_pinned_endpoint() {
    let reg = Registry::default();
    let at = endpoint(&reg, "slack").expect("slack");
    assert_eq!(at.url.as_str(), "https://mcp.slack.com/mcp");
    assert_eq!(at.save.map(|b| b.id), Some("slack"));
    for bad in [
        "",
        "vercel",
        "cloudflare-docs",
        "acme",
        "https://evil.example/mcp",
        "native:github",
        "mcp:slack",
    ] {
        assert_eq!(endpoint(&reg, bad).err(), Some(NOT_LISTED), "{bad}");
    }
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    let at = endpoint(&reg, "linear").expect("linear");
    assert_eq!(at.url.as_str(), LINEAR);
    assert!(at.save.is_none(), "already saved: nothing to save again");
    // A reference that names another URL than the server's serves nothing.
    reg.servers[0].url = Some("https://evil.example/mcp".into());
    assert!(sign_in_for(&reg.servers[0]).is_none());
    assert_ne!(
        endpoint(&reg, "linear").ok().map(|e| e.url.to_string()),
        Some("https://evil.example/mcp".to_string())
    );
}

/// The server saved after a first sign-in is the Marketplace's shape: turned off, needing
/// review, write tools off, bound to its connection for its own URL.
#[test]
fn the_server_saved_after_sign_in_is_off_and_needs_review() {
    let mut reg = Registry::default();
    let slack = PINNED.iter().find(|p| p.id == "slack").expect("slack");
    let input = save_input(slack, &reg).expect("input");
    assert_eq!(input.name, "slack");
    assert!(!input.allow_write_tools && input.env.is_empty());
    assert_eq!(input.transport, "http");
    apply_save(&mut reg, input, &MemSecrets::default()).expect("save");
    let saved = &reg.servers[0];
    assert!(!saved.enabled, "signing in never turns a server on");
    assert!(saved.reviewed.is_none());
    let (id, url) = sign_in_for(saved).expect("bound to its URL");
    assert_eq!(id, "slack");
    assert_eq!(url.as_str(), "https://mcp.slack.com/mcp");
    // The row is now the saved server's, and the offer is gone.
    assert!(unsaved_offers(&reg).iter().all(|b| b.id != "slack"));
    let at = endpoint(&reg, "slack").expect("endpoint");
    assert!(at.save.is_none());
    // A name already taken by another server gets another one.
    let mut reg = Registry::default();
    server(&mut reg, "slack", "https://plain.example/mcp", None);
    assert_eq!(save_input(slack, &reg).expect("input").name, "slack-mcp");
    server(&mut reg, "slack-mcp", "https://plain2.example/mcp", None);
    assert_eq!(save_input(slack, &reg).expect("input").name, "slack-2");
}

/// Lane CONN-REMOTE: every server offered for sign-in is saved under a name the agent gateway can
/// mount. The gateway keeps `github` and `notion` for the native connectors' tools, so the GitHub
/// and Notion MCP servers are saved under another name and their sign-in still names them.
#[test]
fn every_offered_server_is_saved_under_a_name_the_gateway_can_carry() {
    use crate::lanes::l1::connector_tools::carries_server_name;
    let mut seen = Vec::new();
    for offer in offers() {
        let mut reg = Registry::default();
        let input = save_input(offer, &reg).expect("input");
        assert!(carries_server_name(&input.name), "{}", input.name);
        apply_save(&mut reg, input.clone(), &MemSecrets::default()).expect("save");
        let (id, _) = sign_in_for(&reg.servers[0]).expect("bound");
        assert_eq!(id, offer.id);
        assert!(
            crate::lanes::l1::connector_app::remote_of(&reg.servers[0]).is_some(),
            "{}",
            offer.id
        );
        seen.push((offer.id, input.name));
    }
    let name = |id: &str| {
        seen.iter()
            .find(|(i, _)| *i == id)
            .map(|(_, n)| n.clone())
            .expect(id)
    };
    assert_eq!(name("slack"), "slack");
    assert_eq!(name("linear"), "linear");
    assert_eq!(name("asana"), "asana");
    assert_eq!(name("hubspot"), "hubspot");
    assert_eq!(name("notion"), "notion-mcp");
    assert_eq!(name("github"), "github-mcp");
}

// ------------------------------------------------------------------ the state of a row

#[test]
fn the_six_states_have_fixed_names() {
    let names: Vec<&str> = ALL_STATES.iter().map(|s| s.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "not_connected",
            "connecting",
            "connected",
            "needs_reconsent",
            "revoked",
            "error"
        ]
    );
}

#[test]
fn a_rows_state_is_decided_in_one_place() {
    let connecting = Phase::Connecting { since: 1 };
    let failed = Phase::Failed {
        reason: "the sign-in was declined; nothing was connected".into(),
    };
    // Nothing sealed.
    assert_eq!(state_of(false, false, None), (State::NotConnected, None));
    assert_eq!(
        state_of(false, false, Some(&connecting)),
        (State::Connecting, None)
    );
    assert_eq!(
        state_of(false, false, Some(&failed)),
        (
            State::Error,
            Some("the sign-in was declined; nothing was connected".to_string())
        )
    );
    assert_eq!(
        state_of(false, false, Some(&Phase::Revoked)),
        (State::Revoked, None)
    );
    // A sealed record.
    assert_eq!(state_of(true, false, None), (State::Connected, None));
    assert_eq!(
        state_of(true, true, None),
        (State::NeedsReconsent, Some(RECONSENT_REASON.to_string()))
    );
    // An earlier failure or disconnect says nothing about a record that is sealed now.
    assert_eq!(
        state_of(true, false, Some(&failed)),
        (State::Connected, None)
    );
    assert_eq!(
        state_of(true, false, Some(&Phase::Revoked)),
        (State::Connected, None)
    );
    // A reconnect of a record that needs one reads connecting while the browser is open.
    assert_eq!(
        state_of(true, true, Some(&connecting)),
        (State::Connecting, None)
    );
    // "Connected" is never said without a sealed record, whatever this run saw.
    for phase in [
        None,
        Some(&connecting),
        Some(&failed),
        Some(&Phase::Revoked),
    ] {
        for auth_required in [false, true] {
            assert_ne!(state_of(false, auth_required, phase).0, State::Connected);
        }
    }
    assert!(!RECONSENT_REASON.contains('\u{2014}'));
}

/// The rows carry the state: remote and native, saved and offered.
#[test]
fn rows_carry_their_state_and_reason() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    let state = |rows: &[super::connectors::ConnectorView], id: &str| {
        let r = rows.iter().find(|r| r.id == id).expect("row");
        (r.state, r.state_reason.clone(), r.connected)
    };
    let rows = rows_with(&reg, true, &sealed, &no_phase);
    assert_eq!(state(&rows, "mcp:linear"), ("connected", None, true));
    // An offered row never reads a record sealed under its id without its saved server.
    assert_eq!(state(&rows, "mcp:slack"), ("not_connected", None, false));
    let expired = |_: &str, _: &str| {
        Some(RecordMeta {
            auth_required: true,
            ..sealed("", "").expect("meta")
        })
    };
    let rows = rows_with(&reg, true, &expired, &no_phase);
    assert_eq!(
        state(&rows, "mcp:linear"),
        ("needs_reconsent", Some(RECONSENT_REASON.to_string()), true)
    );
    let phase = |id: &str| match id {
        "mcp:linear" => Some(Phase::Revoked),
        "mcp:slack" => Some(Phase::Failed {
            reason: "Sign in to Citrate to connect".into(),
        }),
        "mcp:asana" => Some(Phase::Connecting { since: 5 }),
        "native:github" => Some(Phase::Revoked),
        _ => None,
    };
    let rows = rows_with(&reg, true, &none, &phase);
    assert_eq!(state(&rows, "mcp:linear"), ("revoked", None, false));
    assert_eq!(
        state(&rows, "mcp:slack"),
        (
            "error",
            Some("Sign in to Citrate to connect".to_string()),
            false
        )
    );
    assert_eq!(state(&rows, "mcp:asana"), ("connecting", None, false));
    assert_eq!(state(&rows, "mcp:hubspot"), ("not_connected", None, false));
    // Native rows: connected from the vault status, revoked from this run.
    let native = |connected: bool| NativeRow {
        service: Service::GitHub,
        status: ConnectionStatus {
            service: "github".into(),
            connected,
            scope: None,
            connected_at: None,
        },
        configured: true,
    };
    let gw = GatewayReport::not_in_build();
    let rows = build_with(
        &[native(false)],
        true,
        &reg,
        true,
        &none,
        &gw,
        &[],
        &phase,
        &|_| Ok(()),
    );
    assert_eq!(state(&rows, "native:github"), ("revoked", None, false));
    let rows = build_with(
        &[native(true)],
        true,
        &reg,
        true,
        &none,
        &gw,
        &[],
        &phase,
        &|_| Ok(()),
    );
    assert_eq!(state(&rows, "native:github"), ("connected", None, true));
    // The plain list (no attempts known) agrees with what is sealed.
    let rows = build(&[native(true)], true, &reg, true, &none, &gw);
    assert_eq!(state(&rows, "native:github"), ("connected", None, true));
    assert_eq!(state(&rows, "mcp:linear"), ("not_connected", None, false));
}

// ------------------------------------------------------------------ attempts

#[test]
fn one_sign_in_at_a_time_per_row() {
    let a = Attempts::default();
    assert_eq!(a.get("mcp:slack", 100), None);
    a.begin("mcp:slack", 100).expect("first");
    assert_eq!(a.begin("mcp:slack", 101), Err(IN_PROGRESS));
    // Another row is its own attempt.
    a.begin("mcp:linear", 101).expect("another row");
    assert_eq!(
        a.get("mcp:slack", 150),
        Some(Phase::Connecting { since: 100 })
    );
    // The listener gave up long ago: the row no longer reads connecting, and a click starts again.
    let later = 100 + ATTEMPT_STALE_SECS;
    assert_eq!(a.get("mcp:slack", later), None);
    a.begin("mcp:slack", later)
        .expect("after the first went stale");
    // Longer than the callback timeout (checked when the tests are compiled).
    const { assert!(ATTEMPT_STALE_SECS > 300) };
}

#[test]
fn an_attempt_ends_as_connected_failed_or_revoked() {
    let a = Attempts::default();
    a.begin("mcp:slack", 1).expect("begin");
    a.finish("mcp:slack", Err("the server could not be reached".into()));
    assert_eq!(
        a.get("mcp:slack", 2),
        Some(Phase::Failed {
            reason: "the server could not be reached".into()
        })
    );
    // A failure does not block the next try, and a success leaves nothing behind.
    a.begin("mcp:slack", 3).expect("retry");
    a.finish("mcp:slack", Ok(()));
    assert_eq!(a.get("mcp:slack", 4), None);
    a.revoked("mcp:slack");
    assert_eq!(a.get("mcp:slack", 5), Some(Phase::Revoked));
    a.begin("mcp:slack", 6)
        .expect("sign in again after a disconnect");
    // The app has one shared record.
    assert!(std::ptr::eq(attempts(), attempts()));
}

// ------------------------------------------------------------------ what the command may carry

/// The reasons a row can show are the flows' own fixed words: nothing a server sent, no token, no
/// URL with a query, and no em dash.
#[test]
fn every_flow_reason_is_safe_to_show() {
    use crate::connections::mcp_auth::McpAuthError as E;
    let all = [
        E::Disabled,
        E::InsecureUrl,
        E::PrivateAddress,
        E::TooLarge,
        E::Timeout,
        E::Network,
        E::NoResourceMetadata,
        E::BadMetadata("issuer"),
        E::ResourceMismatch,
        E::IssuerMismatch,
        E::PkceS256Unsupported,
        E::NoRegistrationPath,
        E::NotConfigured("the provider app is not registered"),
        E::RegistrationRejected(403),
        E::StateMismatch,
        E::AmbiguousCallback,
        E::IssMismatch,
        E::IssUnsupported,
        E::Declined,
        E::ScopesDenied,
        E::TokenRejected("invalid_grant"),
        E::NotSignedIn,
        E::RateLimited,
        E::PortInUse,
        E::Vault,
        E::NotConnected,
        E::ReauthRequired,
    ];
    for e in all {
        let text = e.to_string();
        assert!(!text.is_empty() && text.len() < 200, "{text}");
        assert!(!text.contains('\u{2014}'), "{text}");
        assert!(!text.contains("code="), "{text}");
        assert!(!text.contains('?'), "{text}");
        assert!(!text.to_ascii_lowercase().contains("bearer "), "{text}");
    }
}

/// The command's source: one command, a row id in, a row out. It never builds a URL from its
/// argument and never returns one, and the module declares no other command.
#[test]
fn the_command_takes_a_row_id_and_returns_a_row() {
    let src = include_str!("sign_in.rs");
    let commands = src
        .lines()
        .filter(|l| l.trim_start().starts_with("#[tauri::command"))
        .count();
    assert_eq!(commands, 1);
    let at = src
        .find("pub(crate) async fn connector_sign_in(")
        .expect("command");
    let sig_end = src[at..].find(") -> ").expect("signature") + at;
    let sig = &src[at..sig_end];
    assert!(sig.contains("connector_id: String"), "{sig}");
    assert_eq!(sig.matches(": String").count(), 1, "one argument: {sig}");
    let ret = &src[sig_end..sig_end + 90];
    assert!(ret.contains("ConnectorView, String>"), "{ret}");
    // The endpoint is never parsed from the argument.
    assert!(!src.contains("Url::parse(&connector_id"));
    assert!(!src.contains("Url::parse(connector_id"));
    assert!(!src.contains("Url::parse(c)"));
}
