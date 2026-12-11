// L1-WP16a part 2 (planset v060, lanes/L1_AGENT_RUNTIME.md WP16a): the gateway in every ACP
// session. Included as `crate::lanes::l1::gateway_sessions::tests`. Each test builds its own
// `GatewaySessions`; the app's one instance (`install`) is exercised by the session tests in
// `agent_runtime_ipc_tests.rs`.

use super::*;
use crate::lanes::l1::mcp_gateway::tests::Probe;
use crate::node_mcp::NodeMcpState;
use crate::node_mcp_approvals::ApprovalInbox;
use crate::node_mcp_http::HttpRequest;
use crate::node_mcp_protocol::McpCore;
use crate::node_mcp_token::TokenStore;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

fn core() -> Arc<McpCore> {
    Arc::new(McpCore::new(
        Arc::new(Probe::default()),
        Arc::new(ApprovalInbox::new()),
    ))
}

fn sessions() -> GatewaySessions {
    GatewaySessions::new(core(), Arc::new(|| true))
}

fn bearer_of(entry: &Value) -> String {
    entry["headers"][0]["value"]
        .as_str()
        .and_then(|v| v.strip_prefix("Bearer "))
        .expect("a bearer header")
        .to_string()
}

/// The status the gateway answers `tools/list` with for `bearer` (in process, the same rules as
/// over the socket).
fn status(s: &GatewaySessions, port: u16, bearer: &str) -> u16 {
    let mut headers = HashMap::new();
    headers.insert("host".to_string(), format!("127.0.0.1:{port}"));
    headers.insert("content-type".to_string(), "application/json".to_string());
    headers.insert("authorization".to_string(), format!("Bearer {bearer}"));
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    s.gateway()
        .handle(
            port,
            &HttpRequest {
                method: "POST".into(),
                path: "/mcp".into(),
                headers,
                body: body.to_string().into_bytes(),
            },
        )
        .status
}

#[test]
fn the_entry_is_one_citrate_server_on_the_loopback_listener() {
    let s = sessions();
    assert_eq!(s.port(), None, "nothing listens before the first session");
    let (lease, entry) = s.lease("codex").expect("lease");
    let port = s.port().expect("the first session starts the listener");
    assert_ne!(port, crate::node_mcp_http::DEFAULT_PORT);
    assert_eq!(entry["type"], "http");
    assert_eq!(entry["name"], crate::lanes::l1::mcp_gateway::SERVER_NAME);
    assert_eq!(entry["url"], format!("http://127.0.0.1:{port}/mcp"));
    let headers = entry["headers"].as_array().expect("headers");
    assert_eq!(headers.len(), 1);
    assert_eq!(headers[0]["name"], "Authorization");
    let bearer = bearer_of(&entry);
    assert!(bearer.starts_with(crate::lanes::l1::mcp_gateway::BEARER_PREFIX));
    assert_eq!(bearer.len(), 4 + 64);
    assert_eq!(
        entry.as_object().map(|m| m.len()),
        Some(4),
        "type, name, url, headers"
    );
    assert_eq!(status(&s, port, &bearer), 200);
    // A second session shares the listener and gets its own bearer.
    let (lease2, entry2) = s.lease("codex").expect("lease");
    assert_eq!(s.port(), Some(port));
    assert_ne!(bearer_of(&entry2), bearer);
    assert_ne!(lease.key(), lease2.key());
    // The acp-host redacts exactly this shape: keep the two prefixes the same.
    assert_eq!(
        crate::lanes::l1::mcp_gateway::BEARER_PREFIX,
        citrate_acp_host::GATEWAY_BEARER_PREFIX
    );
    drop((lease, lease2));
    s.shutdown();
}

#[test]
fn a_dropped_or_released_lease_revokes_its_bearer() {
    let s = sessions();
    // Dropped (a start that failed): revoked at once.
    let (lease, entry) = s.lease("goose").expect("lease");
    let port = s.port().expect("port");
    let dropped = bearer_of(&entry);
    assert_eq!(status(&s, port, &dropped), 200);
    drop(lease);
    assert_eq!(status(&s, port, &dropped), 401);
    // Kept for a session, then released by its key (end_session).
    let (lease, entry) = s.lease("goose").expect("lease");
    let kept = bearer_of(&entry);
    s.keep("goose:sess-1", lease);
    assert_eq!(status(&s, port, &kept), 200);
    assert!(s.release("goose:sess-1"));
    assert!(!s.release("goose:sess-1"), "released once");
    assert_eq!(status(&s, port, &kept), 401);
    // Every session of one agent (sign-out, removal), and no other agent's.
    let mut bearers = vec![];
    for (i, agent) in ["goose", "goose", "codex"].iter().enumerate() {
        let (lease, entry) = s.lease(agent).expect("lease");
        bearers.push(bearer_of(&entry));
        s.keep(&format!("{agent}:s{i}"), lease);
    }
    assert_eq!(s.release_agent("goose"), 2);
    assert_eq!(status(&s, port, &bearers[0]), 401);
    assert_eq!(status(&s, port, &bearers[1]), 401);
    assert_eq!(
        status(&s, port, &bearers[2]),
        200,
        "another agent's session is untouched"
    );
    // A prefix of another agent's id is not that agent.
    let (lease, entry) = s.lease("goose-2").expect("lease");
    s.keep("goose-2:s9", lease);
    assert_eq!(s.release_agent("goose"), 0);
    assert_eq!(status(&s, port, &bearer_of(&entry)), 200);
    s.shutdown();
}

#[test]
fn quitting_stops_the_listener_for_good_and_revokes_every_bearer() {
    let s = sessions();
    let (lease, entry) = s.lease("codex").expect("lease");
    let port = s.port().expect("port");
    s.keep("codex:s1", lease);
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    assert!(std::net::TcpStream::connect(addr).is_ok());
    s.shutdown();
    s.shutdown();
    assert_eq!(s.port(), None);
    assert_eq!(status(&s, port, &bearer_of(&entry)), 401, "revoked at quit");
    assert!(
        s.lease("codex").is_err(),
        "no session gets a gateway after quit"
    );
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::net::TcpStream::connect(addr).is_ok() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        std::net::TcpStream::connect(addr).is_err(),
        "nothing listens after quit"
    );
}

#[test]
fn the_node_toggle_is_the_node_mcp_switch_and_fails_closed() {
    // Data source (Rule 7): `<app data>/node-mcp/config.json` `enabled`, read through
    // `NodeMcpState::enabled`, the same switch Settings writes and the 47204 listener follows.
    let dir = std::env::temp_dir().join(format!("core-gw-toggle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let state = NodeMcpState::new(
        Arc::new(Probe::default()),
        TokenStore::in_memory(),
        Some(dir.clone()),
    );
    let cfg = dir.join("config.json");
    assert!(!node_toggle_of(&state), "no config: off");
    std::fs::write(&cfg, r#"{"enabled": true}"#).expect("write");
    assert!(node_toggle_of(&state), "on");
    std::fs::write(&cfg, r#"{"enabled": false}"#).expect("write");
    assert!(!node_toggle_of(&state));
    // The same parse the 47204 listener uses (serde also reads `[true]` as the struct's tuple
    // form, so that counts as on for both).
    for unreadable in ["", "not json", r#"{"enabled": "yes"}"#, r#"{"enabled": 1}"#] {
        std::fs::write(&cfg, unreadable).expect("write");
        assert!(!node_toggle_of(&state), "unreadable {unreadable:?}: off");
    }
    std::fs::remove_file(&cfg).expect("rm");
    std::fs::create_dir_all(&cfg).expect("a folder where the file should be");
    assert!(!node_toggle_of(&state), "unreadable (a folder): off");
    let no_dir = NodeMcpState::new(Arc::new(Probe::default()), TokenStore::in_memory(), None);
    assert!(!node_toggle_of(&no_dir), "no app data folder: off");
    let _ = std::fs::remove_dir_all(&dir);
}

// Review of 2c8523d0 (P2): setup installs no gateway under a mock runtime, so quit under one must
// not stop the process-wide gateway either (a test that runs the lane hooks would otherwise stop
// the gateway another test installed).
#[cfg(not(windows))] // tauri's mock runtime (`test` feature) is a non-Windows dev-dependency
#[test]
fn quit_under_a_mock_runtime_leaves_the_apps_gateway_running() {
    install(core(), Arc::new(|| true));
    let app = tauri::test::mock_app();
    crate::lanes::l1::hooks::on_exit(app.handle());
    let (lease, _) = super::lease("mockquit").expect("the gateway still serves after a mock quit");
    drop(lease);
}

// L1-WP16c: L3's agent tools are the gateway's `member` lane tools, with L3's own frozen schema.
#[test]
fn l3_agent_tools_mount_as_member_lane_tools() {
    let tools = l3_lane_tools();
    let names: Vec<_> = tools.iter().map(|t| (t.server, t.name)).collect();
    assert_eq!(names, vec![(MEMBER_SERVER, "notify_member")]);
    let spec = &crate::lanes::l3::agent_tools::L3_AGENT_TOOLS[0];
    assert_eq!((tools[0].input_schema)(), (spec.input_schema)());
    assert_eq!(tools[0].description, spec.description);
    // They mount on a gateway (no clash with `node`, valid names).
    let gw = McpGateway::new(core(), Arc::new(|| true));
    let handler: LaneHandler = Arc::new(|_: &LaneCall<'_>, _: &str, _: &Value| None);
    assert!(gw.with_lane_tools(tools, handler).is_ok());
}

// L1-WP16b: publishing a session (`keep`) binds its key for lane tools; release ends it.
#[test]
fn keep_binds_the_published_session_for_lane_tools() {
    let seen: Arc<std::sync::Mutex<Vec<Option<String>>>> = Arc::default();
    let rec = seen.clone();
    let handler: LaneHandler = Arc::new(move |call: &LaneCall<'_>, _: &str, _: &Value| {
        rec.lock().unwrap().push(call.session.map(str::to_string));
        Some(Ok(json!({"outcome": "shown"})))
    });
    let gw = McpGateway::new(core(), Arc::new(|| true))
        .with_lane_tools(l3_lane_tools(), handler)
        .unwrap();
    let s = GatewaySessions::from_gateway(gw);
    let (lease, entry) = s.lease("codex").unwrap();
    let bearer = bearer_of(&entry);
    let port = s.port().expect("listening");
    let notify = |s: &GatewaySessions| {
        let mut headers = HashMap::new();
        headers.insert("host".to_string(), format!("127.0.0.1:{port}"));
        headers.insert("content-type".to_string(), "application/json".to_string());
        headers.insert("authorization".to_string(), format!("Bearer {bearer}"));
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "member__notify_member", "arguments": {"title": "t", "body": "b"}}});
        s.gateway()
            .handle(
                port,
                &HttpRequest {
                    method: "POST".into(),
                    path: "/mcp".into(),
                    headers,
                    body: body.to_string().into_bytes(),
                },
            )
            .status
    };
    assert_eq!(notify(&s), 200);
    s.keep("codex-rt:acp-1", lease);
    assert_eq!(notify(&s), 200);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![None, Some("codex-rt:acp-1".to_string())]
    );
    assert!(s.release("codex-rt:acp-1"));
    assert_eq!(
        notify(&s),
        401,
        "released: the bearer and its binding are gone"
    );
    s.shutdown();
}
