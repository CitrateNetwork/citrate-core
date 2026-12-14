// L6 connectors_list (needed by L6-WP11b, WP14 and WP19): one honest row per connection the member
// can make. Native rows mirror the vault status and the compiled provider registry; a remote MCP
// row exists only for a saved server whose sign-in is bound to its URL, and is connected only when
// the sealed record serves that URL; the agent column mirrors L1's gateway report.

use super::connectors::{
    build, GatewayReport, GatewayServer, NativeRow, RecordMeta, GATEWAY_NO_CONNECTIONS,
    MCP_SIGN_IN_OFF, V2_OFF,
};
use crate::connections::{ConnectionStatus, Service, ALL_SERVICES};
use crate::lanes::l6::mcp_catalog::TrustBadge;
use crate::mcp_servers::{apply_save, AuthRef, MemSecrets, Registry, ServerInput};

const LINEAR: &str = "https://mcp.linear.app/mcp/readonly";
const ACME: &str = "https://acme.example/mcp";

fn native(connected: &[Service], configured: &[Service]) -> Vec<NativeRow> {
    ALL_SERVICES
        .iter()
        .map(|&s| NativeRow {
            service: s,
            status: ConnectionStatus {
                service: s.id().to_string(),
                connected: connected.contains(&s),
                scope: connected.contains(&s).then(|| "repo".to_string()),
                connected_at: connected.contains(&s).then_some(7),
            },
            configured: configured.contains(&s),
        })
        .collect()
}

fn server(reg: &mut Registry, name: &str, url: &str, auth: Option<AuthRef>) {
    let input: ServerInput = serde_json::from_value(serde_json::json!({
        "name": name, "transport": "http", "url": url
    }))
    .expect("input");
    apply_save(reg, ServerInput { auth, ..input }, &MemSecrets::default()).expect("save");
}

fn off() -> GatewayReport {
    GatewayReport::not_in_build()
}

fn none(_: &str, _: &str) -> Option<RecordMeta> {
    None
}

#[test]
fn native_rows_mirror_the_vault_and_the_provider_registry() {
    let rows = build(
        &native(&[Service::GitHub], &[Service::GitHub, Service::Notion]),
        true,
        &Registry::default(),
        true,
        &none,
        &off(),
    );
    assert_eq!(rows.len(), ALL_SERVICES.len());
    let gh = rows
        .iter()
        .find(|r| r.id == "native:github")
        .expect("github");
    assert_eq!(gh.kind, "native");
    assert!(gh.connected && gh.configured);
    assert_eq!(gh.scope.as_deref(), Some("repo"));
    assert_eq!(gh.connected_at, Some(7));
    assert_eq!(gh.client_mode, Some("relay"));
    assert_eq!(gh.trust, TrustBadge::VerifiedBrand);
    let hf = rows.iter().find(|r| r.id == "native:hf").expect("hf");
    assert!(!hf.connected && !hf.configured);
    // The reason names the missing registration (the compiled registry's own text).
    let why = hf.not_configured_reason.as_deref().expect("reason");
    assert!(why.contains("Hugging Face"), "{why}");
    // With connections v2 off, the reason says so instead.
    let rows = build(
        &native(&[], &[]),
        false,
        &Registry::default(),
        true,
        &none,
        &off(),
    );
    assert!(rows
        .iter()
        .all(|r| r.not_configured_reason.as_deref() == Some(V2_OFF)));
}

#[test]
fn a_remote_row_only_for_a_server_whose_sign_in_names_its_url() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    server(&mut reg, "plain", "https://plain.example/mcp", None);
    server(
        &mut reg,
        "acme",
        ACME,
        AuthRef::for_url("acme-1a2b3c4d", ACME),
    );
    // A hand-edited file: the URL moved under a kept reference.
    let mut moved = reg.servers[2].clone();
    moved.name = "moved".into();
    moved.url = Some("https://evil.example/mcp".into());
    reg.servers.push(moved);
    let rows = build(&[], true, &reg, true, &none, &off());
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, vec!["mcp:linear", "mcp:acme-1a2b3c4d"]);
    assert!(rows.iter().all(|r| r.kind == "remote_mcp"));
}

#[test]
fn a_remote_row_is_connected_only_when_its_record_serves_the_server_url() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    let meta = RecordMeta {
        serves: true,
        scope: Some("read".into()),
        connected_at: 42,
        client_kind: "cimd".into(),
        auth_required: false,
    };
    let record = |id: &str, url: &str| {
        assert_eq!(
            (id, url),
            ("linear", LINEAR),
            "asked for this server's own URL"
        );
        Some(meta.clone())
    };
    let row = &build(&[], true, &reg, true, &record, &off())[0];
    assert!(row.connected);
    assert_eq!(row.scope.as_deref(), Some("read"));
    assert_eq!(row.connected_at, Some(42));
    assert_eq!(row.client_mode, Some("cimd"));
    // A record bound to another resource is not this server's connection.
    let elsewhere = |_: &str, _: &str| {
        Some(RecordMeta {
            serves: false,
            ..meta.clone()
        })
    };
    let row = &build(&[], true, &reg, true, &elsewhere, &off())[0];
    assert!(!row.connected && row.scope.is_none() && row.connected_at.is_none());
    // Not connected: the client mode is the brand row's, and sign-in off is the reason.
    let row = &build(&[], true, &reg, false, &none, &off())[0];
    assert_eq!(row.client_mode, Some("cimd"));
    assert!(!row.configured);
    assert_eq!(row.not_configured_reason.as_deref(), Some(MCP_SIGN_IN_OFF));
}

#[test]
fn the_verified_badge_only_for_a_pinned_brand_url() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    server(
        &mut reg,
        "acme",
        ACME,
        AuthRef::for_url("acme-1a2b3c4d", ACME),
    );
    let rows = build(&[], true, &reg, true, &none, &off());
    assert_eq!(rows[0].trust, TrustBadge::VerifiedBrand);
    assert_eq!(rows[0].name, "Linear");
    assert_eq!(rows[1].trust, TrustBadge::MemberAdded);
    assert_eq!(rows[1].name, "acme");
    assert_eq!(
        rows[1].client_mode, None,
        "no pinned row, no record: unknown"
    );
}

#[test]
fn the_agent_column_mirrors_the_gateway_report() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    let both = native(&[Service::GitHub], &[Service::GitHub]);
    // The gateway carries no connection in this version: none is an agent tool through it, and
    // the row says why.
    for r in build(&both, true, &reg, true, &none, &off()) {
        assert!(!r.agent_tools.live && r.agent_tools.count == 0);
        assert_eq!(
            r.agent_tools.reason.as_deref(),
            Some(GATEWAY_NO_CONNECTIONS)
        );
    }
    let report = |live: bool, tools: u32| GatewayReport {
        running: true,
        reason: None,
        servers: vec![GatewayServer {
            connector_id: Some("linear".into()),
            live,
            tool_count: tools,
            error: (!live).then(|| "upstream 401".to_string()),
            held: 0,
        }],
    };
    let rows = build(&both, true, &reg, true, &none, &report(true, 3));
    let linear = rows.iter().find(|r| r.id == "mcp:linear").expect("row");
    assert!(linear.agent_tools.live && linear.agent_tools.count == 3);
    // A native row is never an agent tool through the gateway (the agent uses the MCP server).
    let gh = rows.iter().find(|r| r.id == "native:github").expect("row");
    assert!(!gh.agent_tools.live);
    let rows = build(&[], true, &reg, true, &none, &report(false, 3));
    assert!(!rows[0].agent_tools.live);
    assert_eq!(rows[0].agent_tools.reason.as_deref(), Some("upstream 401"));
    let rows = build(&[], true, &reg, true, &none, &report(true, 0));
    assert!(!rows[0].agent_tools.live, "no tools is not live");
}

/// The view is the bridge type `ConnectorView` (lanes/L6 section 3.4) and carries no secret: the
/// record metadata it is built from has no token field at all.
#[test]
fn the_view_matches_the_bridge_type() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    let rows = build(&native(&[], &[]), true, &reg, true, &none, &off());
    let v = serde_json::to_value(&rows[rows.len() - 1]).expect("json");
    let mut keys: Vec<&str> = v
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "agentTools",
            "authRequired",
            "clientMode",
            "configured",
            "connected",
            "connectedAt",
            "id",
            "kind",
            "name",
            "notConfiguredReason",
            "scope",
            "server",
            "state",
            "stateReason",
            "trust",
        ]
    );
    assert_eq!(v["trust"], "verified_brand");
    // L6-WP20b: the row's state, and no reason while there is nothing to explain.
    assert_eq!(v["state"], "not_connected");
    assert_eq!(v["stateReason"], serde_json::Value::Null);
    assert_eq!(
        v["agentTools"],
        serde_json::json!({ "live": false, "count": 0, "reason": GATEWAY_NO_CONNECTIONS })
    );
    let member = serde_json::to_value(TrustBadge::MemberAdded).expect("json");
    assert_eq!(member, "member_added");
}

// ------------------------------------------------ L6-WP11b part 2a: connector_revoke

use super::connectors::{revoke_message, target, Target};
use crate::connections::mcp_auth::token_source::Revoked;

/// connector_revoke takes exactly the ids connectors_list writes, nothing else.
#[test]
fn revoke_takes_only_the_ids_the_list_writes() {
    assert_eq!(
        target("native:github"),
        Some(Target::Native(Service::GitHub))
    );
    assert_eq!(
        target("native:gcal"),
        Some(Target::Native(Service::GoogleCalendar))
    );
    assert_eq!(target("mcp:linear"), Some(Target::Mcp("linear")));
    assert_eq!(
        target("mcp:acme-1a2b3c4d"),
        Some(Target::Mcp("acme-1a2b3c4d"))
    );
    for bad in [
        "github",
        "native:",
        "native:slack",
        "mcp:",
        "mcp:Linear",
        "mcp:../x",
        "mcp:-x",
        "dcr:linear",
        "",
    ] {
        assert_eq!(target(bad), None, "{bad}");
    }
}

/// The member is told the truth after a remote revoke: nothing to say when the server confirmed it
/// (or nothing was stored); the grant may still be listed at the provider otherwise.
#[test]
fn a_remote_revoke_says_what_happened() {
    assert_eq!(revoke_message(&Revoked::Confirmed, "Linear"), None);
    assert_eq!(revoke_message(&Revoked::NothingStored, "Linear"), None);
    let none = revoke_message(&Revoked::NotSupported, "Linear").expect("message");
    assert!(none.starts_with("Disconnected on this device"), "{none}");
    assert!(none.contains("Linear account settings"), "{none}");
    let failed = revoke_message(&Revoked::Failed(503), "Linear").expect("message");
    assert!(failed.contains("did not confirm"), "{failed}");
    for m in [none, failed] {
        assert!(!m.contains('\u{2014}'), "no em dash: {m}");
    }
}

/// L6-WP11e: a remote row says the member must sign in again only for its own live record's
/// notice; a native row and a row with no serving record never do.
#[test]
fn auth_required_follows_the_records_notice() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    let expired = |_: &str, _: &str| {
        Some(RecordMeta {
            serves: true,
            scope: None,
            connected_at: 42,
            client_kind: "cimd".into(),
            auth_required: true,
        })
    };
    let row = &build(&[], true, &reg, true, &expired, &off())[0];
    assert!(row.connected && row.auth_required);
    let json = serde_json::to_value(row).expect("json");
    assert_eq!(json["authRequired"], serde_json::json!(true));
    // A notice on a record bound elsewhere is not this server's.
    let elsewhere = |_: &str, _: &str| {
        Some(RecordMeta {
            serves: false,
            scope: None,
            connected_at: 42,
            client_kind: "cimd".into(),
            auth_required: true,
        })
    };
    let row = &build(&[], true, &reg, true, &elsewhere, &off())[0];
    assert!(!row.connected && !row.auth_required);
    let row = &build(&[], true, &reg, true, &none, &off())[0];
    assert!(!row.auth_required);
}

// ------------------------------------------------ L6-WP20c: "the agent can use it" is one rule

use super::connectors::{build_with, chat_tools, listed, CHAT_TOOLS_NOTE};

fn ready_all(_: &str) -> Result<(), String> {
    Ok(())
}

fn no_phase(_: &str) -> Option<super::sign_in::Phase> {
    None
}

/// A sealed sign-in the bearer seam would refuse is not an agent tool, whatever carries it, and
/// the row says what is missing in the seam's own words.
#[test]
fn a_row_the_bearer_seam_refuses_is_not_an_agent_tool() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    let sealed = |_: &str, _: &str| {
        Some(RecordMeta {
            serves: true,
            scope: None,
            connected_at: 42,
            client_kind: "cimd".into(),
            auth_required: false,
        })
    };
    let live = GatewayReport {
        running: true,
        reason: None,
        servers: vec![GatewayServer {
            connector_id: Some("linear".into()),
            live: true,
            tool_count: 3,
            error: None,
            held: 0,
        }],
    };
    let natives = native(
        &[Service::GoogleSheets, Service::GitHub],
        &[Service::GoogleSheets, Service::GitHub],
    );
    let refused = |row: &str| -> Result<(), String> {
        assert!(
            row == "mcp:linear" || row == "native:gsheets" || row == "native:github",
            "asked only for sealed rows: {row}"
        );
        Err("The connection expired. Connect it again.".to_string())
    };
    let rows = build_with(
        &natives,
        true,
        &reg,
        true,
        &sealed,
        &live,
        &[],
        &no_phase,
        &refused,
    );
    for id in ["mcp:linear", "native:gsheets", "native:github"] {
        let r = rows.iter().find(|r| r.id == id).expect("row");
        assert!(r.connected, "{id}: the sign-in is sealed");
        assert!(!r.agent_tools.live, "{id}: the seam would refuse it");
        assert_eq!(r.agent_tools.count, 0);
        assert_eq!(
            r.agent_tools.reason.as_deref(),
            Some("The connection expired. Connect it again.")
        );
    }
    // The same rows when the seam would answer: the gateway's server and the chat tools carry them.
    let rows = build_with(
        &natives,
        true,
        &reg,
        true,
        &sealed,
        &live,
        &[],
        &no_phase,
        &ready_all,
    );
    let linear = rows.iter().find(|r| r.id == "mcp:linear").expect("row");
    assert!(linear.agent_tools.live && linear.agent_tools.count == 3);
    assert_eq!(linear.agent_tools.reason, None);
}

/// Google Sheets and Calendar are agent tools today through Hermes's chat tools; the row says
/// through what, and that another harness does not have them. Nothing else is live without the
/// gateway, and nothing is live without a sealed sign-in.
#[test]
fn sheets_and_calendar_are_agent_tools_through_hermes_chat_tools() {
    let all = [
        Service::GitHub,
        Service::GoogleDrive,
        Service::Notion,
        Service::GoogleSheets,
        Service::GoogleCalendar,
    ];
    let rows = build_with(
        &native(&all, &all),
        true,
        &Registry::default(),
        true,
        &none,
        &off(),
        &[],
        &no_phase,
        &ready_all,
    );
    let col = |id: &str| {
        rows.iter()
            .find(|r| r.id == id)
            .map(|r| r.agent_tools.clone())
            .expect("row")
    };
    let sheets = col("native:gsheets");
    assert!(sheets.live);
    assert_eq!(sheets.count, 2);
    assert_eq!(sheets.reason.as_deref(), Some(CHAT_TOOLS_NOTE));
    let cal = col("native:gcal");
    assert!(cal.live);
    assert_eq!(cal.count, 1);
    for id in ["native:github", "native:gdrive", "native:notion"] {
        let c = col(id);
        assert!(!c.live, "{id}: no chat tool and no gateway server");
        assert_eq!(c.reason.as_deref(), Some(GATEWAY_NO_CONNECTIONS));
    }
    // Not sealed: never live.
    let rows = build_with(
        &native(&[], &all),
        true,
        &Registry::default(),
        true,
        &none,
        &off(),
        &[],
        &no_phase,
        &ready_all,
    );
    assert!(rows.iter().all(|r| !r.agent_tools.live));
    assert!(!CHAT_TOOLS_NOTE.contains('\u{2014}') && !GATEWAY_NO_CONNECTIONS.contains('\u{2014}'));
}

/// The chat tools named here are the ones the webview registers for Hermes: the table and
/// `EVERYDAY_TOOL_NAMES` in src/agent/everydayTools.ts cannot drift apart unseen.
#[test]
fn the_chat_tool_table_matches_the_webviews_everyday_tools() {
    let ts = include_str!("../../../../src/agent/everydayTools.ts");
    let at = ts
        .find("export const EVERYDAY_TOOL_NAMES = [")
        .expect("EVERYDAY_TOOL_NAMES");
    let end = ts[at..].find(']').expect("list end") + at;
    let list = &ts[at..end];
    for service in ALL_SERVICES.iter() {
        for tool in chat_tools(*service) {
            assert!(
                list.contains(&format!("\"{tool}\"")),
                "{tool} not in {list}"
            );
        }
    }
    for tool in ["gsheets_read", "gsheets_append", "calendar_list"] {
        assert!(
            ALL_SERVICES.iter().any(|s| chat_tools(*s).contains(&tool)),
            "{tool} is carried by no row"
        );
    }
    // The gateway's words are the webview's words.
    let ts = include_str!("../../../../src/surfaces/marketplace/agentTools.ts");
    assert!(ts.contains(GATEWAY_NO_CONNECTIONS));
}

/// Hugging Face cannot connect in any build today (no client registered, no relay row): it has
/// no row unless a token from an older version is still sealed, which can then be removed.
#[test]
fn hugging_face_has_no_row_unless_a_token_is_sealed() {
    assert!(!listed(Service::HuggingFace, false));
    assert!(listed(Service::HuggingFace, true));
    for s in ALL_SERVICES.iter().filter(|s| **s != Service::HuggingFace) {
        assert!(listed(*s, false) && listed(*s, true), "{}", s.id());
    }
}

// ------------------------------------------------------------------ L6-WP20d: the gateway's report

fn carried(servers: &[(&str, bool, u32, Option<&str>)]) -> GatewayReport {
    GatewayReport {
        running: true,
        reason: None,
        servers: servers
            .iter()
            .map(|(id, live, tools, error)| GatewayServer {
                connector_id: Some((*id).to_string()),
                live: *live,
                tool_count: *tools,
                error: error.map(str::to_string),
                held: 0,
            })
            .collect(),
    }
}

/// L1's gateway reports a native connection under its row id (`native:<service>`). A sealed
/// native row the gateway carries is an agent tool with the gateway's own tool count; one it
/// does not carry is not, and says so.
#[test]
fn a_native_row_is_an_agent_tool_when_the_gateway_reports_its_tools() {
    let natives = native(
        &[Service::GitHub, Service::Notion, Service::GoogleSheets],
        &[Service::GitHub, Service::Notion, Service::GoogleSheets],
    );
    let gw = carried(&[
        ("native:github", true, 5, None),
        ("native:gsheets", true, 2, None),
    ]);
    let rows = build_with(
        &natives,
        true,
        &Registry::default(),
        true,
        &none,
        &gw,
        &[],
        &no_phase,
        &ready_all,
    );
    let at = |id: &str| {
        rows.iter()
            .find(|r| r.id == id)
            .expect("row")
            .agent_tools
            .clone()
    };
    let gh = at("native:github");
    assert!(gh.live && gh.count == 5 && gh.reason.is_none(), "{gh:?}");
    // The gateway's tools win over the chat-tools note: every harness has them.
    let sheets = at("native:gsheets");
    assert!(
        sheets.live && sheets.count == 2 && sheets.reason.is_none(),
        "{sheets:?}"
    );
    // Sealed, the seam would answer, but the gateway carries nothing for it.
    let notion = at("native:notion");
    assert!(!notion.live && notion.count == 0);
    assert_eq!(
        notion.reason.as_deref(),
        Some("The MCP gateway reports no server for this connection.")
    );
    // A row the gateway lists but could not serve says the gateway's reason.
    let gw = carried(&[("native:github", false, 0, Some("GitHub answered HTTP 503"))]);
    let rows = build_with(
        &natives,
        true,
        &Registry::default(),
        true,
        &none,
        &gw,
        &[],
        &no_phase,
        &ready_all,
    );
    let gh = &rows
        .iter()
        .find(|r| r.id == "native:github")
        .expect("row")
        .agent_tools;
    assert!(!gh.live);
    assert_eq!(gh.reason.as_deref(), Some("GitHub answered HTTP 503"));
}

/// The gateway carries a remote server only when it is turned on. A signed-in server that is
/// saved turned off (every first sign-in) is not an agent tool, and the row gives the reason the
/// review step gives, not a sentence about a missing server.
#[test]
fn a_signed_in_server_that_is_turned_off_says_why_it_is_not_carried() {
    let mut reg = Registry::default();
    server(
        &mut reg,
        "linear",
        LINEAR,
        AuthRef::for_url("linear", LINEAR),
    );
    assert!(!reg.servers[0].enabled, "a saved server starts turned off");
    let sealed = |_: &str, _: &str| {
        Some(RecordMeta {
            serves: true,
            scope: None,
            connected_at: 42,
            client_kind: "cimd".into(),
            auth_required: false,
        })
    };
    let rows = build_with(
        &[],
        true,
        &reg,
        true,
        &sealed,
        &carried(&[]),
        &[],
        &no_phase,
        &ready_all,
    );
    let linear = rows.iter().find(|r| r.id == "mcp:linear").expect("row");
    assert!(linear.connected && !linear.agent_tools.live);
    assert_eq!(
        linear.agent_tools.reason.as_deref(),
        Some(super::connectors::SERVER_OFF)
    );
    // The row names its saved server, so it can offer that server's review.
    let saved = linear.server.as_ref().expect("the saved server");
    assert_eq!(saved.name, "linear");
    assert!(!saved.enabled && !saved.allow_write_tools);
}

/// Lane CONN-REMOTE: the row of a remote-only vendor ends at "connected and an agent tool" once
/// its server is reviewed and turned on and the gateway reports its tools; and it never says so
/// on the sign-in alone.
#[test]
fn a_signed_in_server_that_is_turned_on_and_carried_is_an_agent_tool() {
    use crate::mcp_servers::{apply_enable, review_token, signed_in_report, ReviewGate};
    const SLACK: &str = "https://mcp.slack.com/mcp";
    let mut reg = Registry::default();
    server(&mut reg, "slack", SLACK, AuthRef::for_url("slack", SLACK));
    let sealed = |_: &str, _: &str| {
        Some(RecordMeta {
            serves: true,
            scope: Some("search:read".into()),
            connected_at: 42,
            client_kind: "relay".into(),
            auth_required: false,
        })
    };
    let rows = |reg: &Registry, gw: &GatewayReport| {
        build_with(
            &[],
            true,
            reg,
            true,
            &sealed,
            gw,
            &[],
            &no_phase,
            &ready_all,
        )
    };
    // Signed in, saved turned off: not an agent tool, and the gateway lists no server for it.
    let before = rows(&reg, &carried(&[]));
    let row = before.iter().find(|r| r.id == "mcp:slack").expect("row");
    assert!(row.connected && !row.agent_tools.live);
    assert_eq!(row.name, "Slack");
    assert!(!row.server.as_ref().expect("server").enabled);

    // The member checks it (the gateway's check with the sign-in) and turns it on.
    let mut gate = ReviewGate::default();
    let report = signed_in_report(
        &reg.servers[0],
        Ok(crate::lanes::l1::connector_tools::ReviewListing {
            protocol_version: None,
            server_name: None,
            server_version: None,
            tools: Vec::new(),
            truncated: false,
        }),
    );
    gate.record_signed_in(&reg.servers[0], &report, Vec::new());
    let token = review_token(&gate, &reg.servers[0]);
    apply_enable(&mut reg, &gate, "slack", &token).expect("turn on");

    // Turned on and reported live by the gateway: connected, and an agent tool.
    let after = rows(&reg, &carried(&[("slack", true, 4, None)]));
    let row = after.iter().find(|r| r.id == "mcp:slack").expect("row");
    assert!(row.connected && row.agent_tools.live);
    assert_eq!(row.agent_tools.count, 4);
    assert!(row.server.as_ref().expect("server").enabled);
    assert!(!row.server.as_ref().expect("server").tools_changed);

    // Review round 2 (E-1): the gateway holds back a tool that is not one the member reviewed.
    // The row says so while its other tools stay in use, and when none is left the reason is
    // the gateway's own sentence.
    let mut held = carried(&[("slack", true, 3, None)]);
    held.servers[0].held = 1;
    let some = rows(&reg, &held);
    let row = some.iter().find(|r| r.id == "mcp:slack").expect("row");
    assert!(row.agent_tools.live && row.agent_tools.count == 3);
    assert!(row.server.as_ref().expect("server").tools_changed);
    let changed = crate::lanes::l1::connector_tools::TOOLS_CHANGED;
    let mut all = carried(&[("slack", false, 0, Some(changed))]);
    all.servers[0].held = 4;
    let gone = rows(&reg, &all);
    let row = gone.iter().find(|r| r.id == "mcp:slack").expect("row");
    assert!(!row.agent_tools.live && row.server.as_ref().expect("server").tools_changed);
    assert!(row
        .agent_tools
        .reason
        .as_deref()
        .is_some_and(|r| r.starts_with("Tools changed, review again.")));
    let json = serde_json::to_value(row).expect("json");
    assert_eq!(json["server"]["toolsChanged"], true);

    // Turned on, and the gateway offers the agent none of its tools: the row says why, in the
    // gateway's words, and is not an agent tool.
    let none = rows(
        &reg,
        &carried(&[("slack", false, 0, Some("Every tool is off."))]),
    );
    let row = none.iter().find(|r| r.id == "mcp:slack").expect("row");
    assert!(!row.agent_tools.live);
    assert_eq!(
        row.agent_tools.reason.as_deref(),
        Some("Every tool is off.")
    );

    // A native row and an offered row name no saved server.
    let offered = build_with(
        &native(&[], &[Service::GitHub]),
        true,
        &Registry::default(),
        true,
        &none_sealed,
        &carried(&[]),
        &crate::lanes::l6::sign_in::unsaved_offers(&Registry::default()),
        &no_phase,
        &ready_all,
    );
    assert!(!offered.is_empty() && offered.iter().all(|r| r.server.is_none()));
}

fn none_sealed(_: &str, _: &str) -> Option<RecordMeta> {
    None
}

/// `connectors_list` asks L1's gateway for its report (`connector_app::connector_report`); it no
/// longer answers "no connections" on the gateway's behalf.
#[test]
fn connectors_list_reads_the_gateways_own_report() {
    let src = include_str!("connectors.rs");
    let at = src
        .find("pub(crate) async fn connectors_list(")
        .expect("the command");
    let end = src[at..].find("\n}\n").expect("its end") + at;
    let body = &src[at..end];
    assert!(
        body.contains("crate::lanes::l1::connector_app::connector_report(&app)"),
        "connectors_list must read the gateway's report"
    );
    assert!(
        !body.contains("GatewayReport::not_in_build()"),
        "the fixed no-connections report is for tests only"
    );
}
