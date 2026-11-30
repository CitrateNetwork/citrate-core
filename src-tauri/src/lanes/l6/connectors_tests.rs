// L6 connectors_list (needed by L6-WP11b, WP14 and WP19): one honest row per connection the member
// can make. Native rows mirror the vault status and the compiled provider registry; a remote MCP
// row exists only for a saved server whose sign-in is bound to its URL, and is connected only when
// the sealed record serves that URL; the agent column mirrors L1's gateway report.

use super::connectors::{
    build, GatewayReport, GatewayServer, NativeRow, RecordMeta, GATEWAY_NOT_IN_BUILD,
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
    let gdrive = rows
        .iter()
        .find(|r| r.id == "native:gdrive")
        .expect("gdrive");
    assert!(!gdrive.connected && !gdrive.configured);
    // The reason names the missing registration (the compiled registry's own text).
    let why = gdrive.not_configured_reason.as_deref().expect("reason");
    assert!(why.contains("Google"), "{why}");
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
    // This build has no gateway: nothing is an agent tool, and the row says why.
    for r in build(&both, true, &reg, true, &none, &off()) {
        assert!(!r.agent_tools.live && r.agent_tools.count == 0);
        assert_eq!(r.agent_tools.reason.as_deref(), Some(GATEWAY_NOT_IN_BUILD));
    }
    let report = |live: bool, tools: u32| GatewayReport {
        running: true,
        reason: None,
        servers: vec![GatewayServer {
            connector_id: Some("linear".into()),
            live,
            tool_count: tools,
            error: (!live).then(|| "upstream 401".to_string()),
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
            "clientMode",
            "configured",
            "connected",
            "connectedAt",
            "id",
            "kind",
            "name",
            "notConfiguredReason",
            "scope",
            "trust",
        ]
    );
    assert_eq!(v["trust"], "verified_brand");
    assert_eq!(
        v["agentTools"],
        serde_json::json!({ "live": false, "count": 0, "reason": GATEWAY_NOT_IN_BUILD })
    );
    let member = serde_json::to_value(TrustBadge::MemberAdded).expect("json");
    assert_eq!(member, "member_added");
}
