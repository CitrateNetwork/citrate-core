// L1-WP16a part 1 (planset v060, lanes/L1_AGENT_RUNTIME.md WP16a): the Core MCP gateway.
// Included as `crate::lanes::l1::mcp_gateway::tests`.
//
// Test doubles live only here: `Probe` is a `NodeBackend` that answers the read tools and records
// every call that would propose, deploy or spend, so a refusal can be shown to have done nothing.

use super::*;
use crate::node_mcp_approvals::ApprovalInbox;
use crate::node_mcp_http::HttpRequest;
use crate::node_mcp_protocol::{McpCore, NodeBackend, ProposedSignature, RpcRead};
use crate::node_mcp_tools::{all_tools, ToolKind};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const PORT: u16 = 47_311;

#[derive(Default)]
struct Probe {
    effects: AtomicUsize,
}

impl Probe {
    fn effect<T>(&self) -> Result<T, String> {
        self.effects.fetch_add(1, Ordering::SeqCst);
        Err("probe: an effect was attempted".into())
    }
}

impl NodeBackend for Probe {
    fn node_status(&self) -> Result<Value, String> {
        Ok(json!({"state": "running", "peers": 2, "height": 7, "syncPct": 100.0}))
    }
    fn rpc_read(&self, _method: &str, _params: Value) -> Result<RpcRead, String> {
        Ok(RpcRead {
            value: json!("0x7"),
            source: "local-node".into(),
        })
    }
    fn wallet_address(&self) -> Result<String, String> {
        Ok("0x00000000000000000000000000000000000000aa".into())
    }
    fn memory_search(&self, _t: &str, _q: &str, _l: usize) -> Result<Value, String> {
        Ok(json!({"hits": []}))
    }
    fn groups(&self) -> Result<Value, String> {
        Ok(json!({"groups": []}))
    }
    fn cluster_status(&self, _g: &str) -> Result<Value, String> {
        Ok(json!({}))
    }
    fn cluster_peers(&self, _g: &str) -> Result<Value, String> {
        Ok(json!({"peers": []}))
    }
    fn invites(&self, _g: &str) -> Result<Value, String> {
        Ok(json!({"invites": []}))
    }
    fn propose_transaction(
        &self,
        _o: &str,
        _to: &str,
        _v: u128,
        _d: &str,
    ) -> Result<ProposedSignature, String> {
        self.effect()
    }
    fn close_ceremony(&self, _id: &str) {}
    fn faucet_request(&self, _o: &str, _h: &str) -> Result<Value, String> {
        self.effect()
    }
    fn devices(&self) -> Result<Value, String> {
        Ok(json!({"devices": []}))
    }
    fn pins(&self) -> Result<Value, String> {
        Ok(json!({"pins": []}))
    }
    fn propose_deploy(
        &self,
        _o: &str,
        _b: &str,
        _c: &str,
        _v: u128,
        _g: Option<u64>,
    ) -> Result<ProposedSignature, String> {
        self.effect()
    }
    fn anchor_ready(&self) -> Result<(), String> {
        self.effect()
    }
    fn contract_abi(&self, _a: &str) -> Result<Value, String> {
        Ok(json!({}))
    }
}

fn gateway() -> (Arc<McpGateway>, Arc<Probe>) {
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe.clone(), Arc::new(ApprovalInbox::new())));
    (Arc::new(McpGateway::new(core)), probe)
}

fn post(bearer: Option<&str>, body: &Value, extra: &[(&str, &str)]) -> HttpRequest {
    let mut headers = HashMap::new();
    headers.insert("host".to_string(), format!("127.0.0.1:{PORT}"));
    headers.insert("content-type".to_string(), "application/json".to_string());
    if let Some(b) = bearer {
        headers.insert("authorization".to_string(), format!("Bearer {b}"));
    }
    for (k, v) in extra {
        headers.insert(k.to_string(), v.to_string());
    }
    HttpRequest {
        method: "POST".into(),
        path: "/mcp".into(),
        headers,
        body: body.to_string().into_bytes(),
    }
}

fn rpc(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
}

fn call(name: &str) -> Value {
    rpc("tools/call", json!({"name": name, "arguments": {}}))
}

fn body(r: &crate::node_mcp_http::HttpResponse) -> Value {
    serde_json::from_slice(&r.body).unwrap_or(Value::Null)
}

fn listed(gw: &McpGateway, bearer: &str) -> Vec<String> {
    let r = gw.handle(
        PORT,
        &post(Some(bearer), &rpc("tools/list", json!({})), &[]),
    );
    assert_eq!(r.status, 200);
    body(&r)["result"]["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn session_bearer_scoped_to_session() {
    let (gw, _) = gateway();
    let a = gw.open_session("sess-a").expect("mint a");
    let b = gw.open_session("sess-b").expect("mint b");
    assert_ne!(a.expose(), b.expose());
    for (bearer, who) in [(&a, "gw:sess-a"), (&b, "gw:sess-b")] {
        let r = gw.handle(
            PORT,
            &post(Some(bearer.expose()), &call("node__node_status"), &[]),
        );
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        assert_eq!(body(&r)["result"]["isError"], json!(false));
        // The node core records the caller the gateway resolved from the bearer.
        let newest = gw.core().recent_calls().into_iter().next().expect("logged");
        assert_eq!(newest.token_id, who);
    }
    // Re-minting a session rotates its bearer: the old one stops at once, the other session's
    // bearer is untouched.
    let a2 = gw.open_session("sess-a").expect("re-mint a");
    let r = gw.handle(
        PORT,
        &post(Some(a.expose()), &call("node__node_status"), &[]),
    );
    assert_eq!(r.status, 401);
    for bearer in [&a2, &b] {
        let r = gw.handle(
            PORT,
            &post(Some(bearer.expose()), &call("node__node_status"), &[]),
        );
        assert_eq!(r.status, 200);
    }
    // A bearer is the whole credential: a prefix, a suffix, a case change or another scheme is not.
    let s = b.expose();
    let (longer, upper) = (format!("{s}0"), s.to_ascii_uppercase());
    for wrong in [
        &s[..s.len() - 1],
        longer.as_str(),
        upper.as_str(),
        "",
        BEARER_PREFIX,
    ] {
        let r = gw.handle(PORT, &post(Some(wrong), &call("node__node_status"), &[]));
        assert_eq!(r.status, 401, "{wrong:?}");
    }
    let basic = format!("Basic {s}");
    let r = gw.handle(
        PORT,
        &post(
            None,
            &call("node__node_status"),
            &[("authorization", basic.as_str())],
        ),
    );
    assert_eq!(r.status, 401);
    let r = gw.handle(PORT, &post(None, &call("node__node_status"), &[]));
    assert_eq!(r.status, 401);
    assert!(r
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("www-authenticate")));
    // Session keys are Core's own ids: anything outside their charset is refused at mint.
    let long = "k".repeat(129);
    for bad in ["", "a b", "x\n", "gw/../y", long.as_str()] {
        assert!(gw.open_session(bad).is_err(), "{bad:?}");
    }
}

/// A small deterministic generator (no new crate): xorshift64*.
struct Gen(u64);
impl Gen {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn word(&mut self, alphabet: &[u8], max: usize) -> String {
        let len = 1 + (self.next() as usize) % max;
        (0..len)
            .map(|_| alphabet[(self.next() as usize) % alphabet.len()] as char)
            .collect()
    }
}

#[test]
fn namespacing_is_injective() {
    // Edge-heavy alphabets: '_' and '-' are over-represented so "__" runs, leading and trailing
    // separators are common.
    let servers: &[u8] = b"ab0-z9--";
    let tools: &[u8] = b"a_B_._-_9__z";
    let mut g = Gen(0x9E37_79B9_7F4A_7C15);
    let mut seen: HashMap<String, (String, String)> = HashMap::new();
    let mut accepted = 0usize;
    for _ in 0..20_000 {
        let s = g.word(servers, 6);
        let t = g.word(tools, 10);
        match namespaced(&s, &t) {
            Some(name) => {
                accepted += 1;
                assert_eq!(
                    split_namespaced(&name),
                    Some((s.as_str(), t.as_str())),
                    "round trip {s:?} {t:?} -> {name:?}"
                );
                if let Some(prev) = seen.insert(name.clone(), (s.clone(), t.clone())) {
                    assert_eq!(prev, (s, t), "two pairs share {name:?}");
                }
            }
            None => assert!(
                !valid_server_name(&s) || !valid_tool_name(&t),
                "a valid pair was refused: {s:?} {t:?}"
            ),
        }
    }
    assert!(
        accepted > 5_000,
        "the property ran on real inputs ({accepted})"
    );
    // Names the gateway could never have produced do not split.
    for bad in [
        "node",
        "__node_status",
        "node__",
        "Node__node_status",
        "no_de__x",
        "node__x\u{200b}",
        "node__../x",
        "node__x y",
        "\u{ff4e}ode__x",
    ] {
        assert_eq!(split_namespaced(bad), None, "{bad:?}");
    }
    // Every node tool name maps under the node server.
    for t in all_tools() {
        let n = namespaced(NODE_SERVER, t.name).expect("node tool name is valid");
        assert_eq!(n, format!("node__{}", t.name));
    }
}

#[test]
fn origin_header_refused() {
    let (gw, probe) = gateway();
    let b = gw.open_session("s").expect("mint");
    // Agents are not browsers: any Origin, including this endpoint's own and "null", is refused.
    for origin in [
        "https://evil.example".to_string(),
        "null".to_string(),
        format!("http://127.0.0.1:{PORT}"),
        format!("http://localhost:{PORT}"),
        String::new(),
    ] {
        let r = gw.handle(
            PORT,
            &post(
                Some(b.expose()),
                &call("node__node_status"),
                &[("origin", origin.as_str())],
            ),
        );
        assert_eq!(r.status, 403, "{origin:?}");
        assert!(!r
            .headers
            .iter()
            .any(|(k, _)| k.to_ascii_lowercase().starts_with("access-control-")));
    }
    assert!(
        gw.core().recent_calls().is_empty(),
        "nothing reached the node core"
    );
    assert_eq!(probe.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn host_header_must_be_loopback() {
    let (gw, _) = gateway();
    let b = gw.open_session("s").expect("mint");
    for host in [
        format!("evil.example:{PORT}"),
        format!("127.0.0.1.evil.example:{PORT}"),
        format!("127.0.0.1:{}", PORT + 1),
        "127.0.0.1".to_string(),
        "localhost".to_string(),
        format!("0.0.0.0:{PORT}"),
        format!("192.168.1.2:{PORT}"),
        format!("[::ffff:127.0.0.1]:{PORT}"),
        String::new(),
    ] {
        let r = gw.handle(
            PORT,
            &post(
                Some(b.expose()),
                &call("node__node_status"),
                &[("host", host.as_str())],
            ),
        );
        assert_eq!(r.status, 421, "{host:?}");
    }
    let mut missing = post(Some(b.expose()), &call("node__node_status"), &[]);
    missing.headers.remove("host");
    assert_eq!(gw.handle(PORT, &missing).status, 421);
    for host in [
        format!("127.0.0.1:{PORT}"),
        format!("LOCALHOST:{PORT}"),
        format!("[::1]:{PORT}"),
    ] {
        let r = gw.handle(
            PORT,
            &post(
                Some(b.expose()),
                &call("node__node_status"),
                &[("host", host.as_str())],
            ),
        );
        assert_eq!(r.status, 200, "{host:?}");
    }
    // Only POST /mcp is served.
    let mut get = post(Some(b.expose()), &call("node__node_status"), &[]);
    get.method = "GET".into();
    assert_eq!(gw.handle(PORT, &get).status, 405);
    let mut other = post(Some(b.expose()), &call("node__node_status"), &[]);
    other.path = "/mcp/".into();
    assert_eq!(gw.handle(PORT, &other).status, 404);
}

#[test]
fn bearer_revoked_on_session_close() {
    let (gw, _) = gateway();
    let a = gw.open_session("sess-a").expect("mint a");
    let b = gw.open_session("sess-b").expect("mint b");
    assert_eq!(
        gw.handle(
            PORT,
            &post(Some(a.expose()), &call("node__node_status"), &[])
        )
        .status,
        200
    );
    assert!(gw.close_session("sess-a"));
    assert!(!gw.close_session("sess-a"), "closing twice is a no-op");
    for req in [call("node__node_status"), rpc("tools/list", json!({}))] {
        assert_eq!(
            gw.handle(PORT, &post(Some(a.expose()), &req, &[])).status,
            401
        );
    }
    assert_eq!(
        gw.handle(
            PORT,
            &post(Some(b.expose()), &call("node__node_status"), &[])
        )
        .status,
        200,
        "the other session keeps its bearer"
    );
    assert!(gw.close_session("sess-b"));
    assert_eq!(gw.live_sessions(), 0);
}

#[test]
fn write_tools_absent_and_refused() {
    // CH-8 parity: the gateway offers exactly the read tools Hermes's read-only token is offered,
    // in the same order, under `node__`.
    const { assert!(!crate::hermes_mcp::HERMES_NODE_WRITE_TOOLS) };
    let (gw, probe) = gateway();
    let b = gw.open_session("s").expect("mint");
    let reads: Vec<String> = all_tools()
        .filter(|t| t.kind == ToolKind::Read)
        .map(|t| format!("node__{}", t.name))
        .collect();
    assert!(!reads.is_empty());
    assert_eq!(listed(&gw, b.expose()), reads);
    let writes: Vec<&str> = all_tools()
        .filter(|t| t.kind != ToolKind::Read)
        .map(|t| t.name)
        .collect();
    for kind in [ToolKind::Signature, ToolKind::Action, ToolKind::Budgeted] {
        assert!(
            all_tools().any(|t| t.kind == kind),
            "{kind:?} not in catalog"
        );
    }
    for w in &writes {
        let upper = w.to_ascii_uppercase();
        for name in [
            format!("node__{w}"),
            w.to_string(),
            format!("NODE__{w}"),
            format!("node__{upper}"),
            format!("node__../{w}"),
            format!("node____{w}"),
            format!("node__{w}\u{200b}"),
            format!("node__{w} "),
            format!("\u{ff4e}ode__{w}"),
            format!("citrate__{w}"),
        ] {
            for args in [
                json!({}),
                json!({"to": "0x01", "bytecode": "0x00"}),
                json!(null),
            ] {
                let req = rpc("tools/call", json!({"name": name, "arguments": args}));
                let r = gw.handle(PORT, &post(Some(b.expose()), &req, &[]));
                let v = body(&r);
                let refused = v.get("error").is_some() || v["result"]["isError"] == json!(true);
                assert!(refused, "{name:?} was not refused: {v}");
            }
        }
    }
    // Nothing was proposed, queued, deployed or spent.
    assert_eq!(probe.effects.load(Ordering::SeqCst), 0);
    let (pending, _) = gw.core().inbox().list(u64::MAX / 2);
    assert!(pending.is_empty(), "no approval request was queued");
    // A read tool's bare name (without the server) is not a gateway name either.
    let r = gw.handle(PORT, &post(Some(b.expose()), &call("node_status"), &[]));
    assert!(body(&r).get("error").is_some());
}

#[test]
fn hermes_http_sidecar_keeps_env_allowlist() {
    // The Hermes HTTP sidecar keeps its own allowlist path (CITRATE_HERMES_MCP): its node entry is
    // still Core's stdio shim on the node MCP port, read tools only, and the gateway is not in it.
    use crate::hermes_mcp::{render_config, McpSettings, NodeTarget, MCP_CONFIG_ENV};
    assert_eq!(MCP_CONFIG_ENV, "CITRATE_HERMES_MCP");
    let exe = std::env::temp_dir().join("core-app");
    let node = NodeTarget {
        exe: exe.clone(),
        port: crate::node_mcp_http::DEFAULT_PORT,
        token: crate::secret::SecretString::new("cnmcp_test".into()),
    };
    let settings = McpSettings {
        node: true,
        ..Default::default()
    };
    let v = render_config(&settings, None, Some(&node)).expect("node entry");
    assert!(crate::hermes_mcp::node_entry_is_core(&v, &exe));
    let servers = v["servers"].as_array().cloned().unwrap_or_default();
    assert_eq!(servers.len(), 1);
    let e = &servers[0];
    assert_eq!(e["name"], json!("node"));
    assert_eq!(e["transport"], json!("stdio"));
    assert_eq!(e["args"], json!([crate::node_mcp_http::STDIO_FLAG]));
    assert_eq!(e["env"]["CITRATE_NODE_MCP_PORT"], json!("47204"));
    assert_eq!(e["allow_write_tools"], json!(false));
    let text = v.to_string();
    assert!(
        !text.contains(SERVER_NAME),
        "the gateway is not in Hermes's allowlist"
    );
    assert!(!text.contains(BEARER_PREFIX));
}

#[test]
fn gateway_bearer_passes_the_vendor_key_scan_and_is_not_a_route_token() {
    // The bearer goes into session/new headers (L1-WP16a part 2), whose frame the ACP host scans
    // with Core's vendor-key check: it must not look like a vendor key or a model route token.
    let (gw, _) = gateway();
    for i in 0..64 {
        let b = gw.open_session(&format!("s{i}")).expect("mint");
        let s = b.expose();
        assert!(s.starts_with(BEARER_PREFIX));
        assert_eq!(s.len(), BEARER_PREFIX.len() + 64);
        assert!(!crate::telemetry::has_vendor_key_shape(s), "{i}");
        assert!(!crate::telemetry::has_vendor_key_shape(&format!(
            "{{\"name\":\"Authorization\",\"value\":\"Bearer {s}\"}}"
        )));
        assert!(!s.starts_with("cmp_"));
    }
    // The registry is bounded: a 65th live session is refused, never another one evicted.
    assert!(gw.open_session("one-too-many").is_err());
    assert_eq!(gw.live_sessions(), MAX_SESSIONS);
    // Debug never shows a bearer.
    let b = gw.open_session("s0").expect("re-mint");
    assert!(!format!("{b:?}").contains(b.expose()));
}

#[test]
fn json_rpc_framing_is_bounded_and_strict() {
    let (gw, probe) = gateway();
    let b = gw.open_session("s").expect("mint");
    let send = |raw: &[u8], ct: &str| {
        let mut r = post(Some(b.expose()), &json!({}), &[("content-type", ct)]);
        r.body = raw.to_vec();
        gw.handle(PORT, &r)
    };
    assert_eq!(send(b"{not json", "application/json").status, 400);
    assert_eq!(
        send(
            b"[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}]",
            "application/json"
        )
        .status,
        400
    );
    assert_eq!(
        send(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}",
            "text/plain"
        )
        .status,
        415
    );
    let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
    assert_eq!(send(deep.as_bytes(), "application/json").status, 400);
    // A notification gets 202 and no body; an unknown method is METHOD_NOT_FOUND.
    let r = send(
        b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}",
        "application/json",
    );
    assert_eq!(r.status, 202);
    let r = gw.handle(
        PORT,
        &post(Some(b.expose()), &rpc("resources/list", json!({})), &[]),
    );
    assert_eq!(body(&r)["error"]["code"], json!(-32601));
    let r = gw.handle(
        PORT,
        &post(
            Some(b.expose()),
            &rpc("tasks/get", json!({"taskId": "x"})),
            &[],
        ),
    );
    assert_eq!(body(&r)["error"]["code"], json!(-32601));
    // initialize names the gateway, not the node server.
    let r = gw.handle(
        PORT,
        &post(
            Some(b.expose()),
            &rpc("initialize", json!({"protocolVersion": "2025-06-18"})),
            &[],
        ),
    );
    let v = body(&r);
    assert_eq!(v["result"]["serverInfo"]["name"], json!(SERVER_NAME));
    assert_eq!(v["result"]["protocolVersion"], json!("2025-06-18"));
    assert_eq!(probe.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn live_gateway_serves_on_its_own_loopback_port() {
    use std::io::{Read, Write};
    let (gw, _) = gateway();
    let b = gw.open_session("live").expect("mint");
    let server = start(gw.clone()).expect("start");
    let port = server.addr.port();
    assert!(server.addr.ip().is_loopback());
    assert_ne!(port, crate::node_mcp_http::DEFAULT_PORT);
    let msg = rpc("tools/list", json!({})).to_string();
    let mut s = std::net::TcpStream::connect(server.addr).expect("connect");
    let req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{msg}",
        b.expose(),
        msg.len()
    );
    s.write_all(req.as_bytes()).expect("write");
    let mut out = String::new();
    s.read_to_string(&mut out).expect("read");
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(out.contains("node__node_status"));
    assert!(!out.contains(b.expose()), "the bearer is never echoed");
    server.stop();
}
