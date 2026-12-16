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
use std::sync::{Arc, Mutex};

const PORT: u16 = 47_311;

type Hook = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub(crate) struct Probe {
    effects: AtomicUsize,
    /// Calls of the Hermes session reads (which the gateway must never reach).
    hermes_reads: AtomicUsize,
    /// Run inside `node_status`, while the gateway's call is in flight.
    during_status: Mutex<Option<Hook>>,
}

impl Probe {
    fn effect<T>(&self) -> Result<T, String> {
        self.effects.fetch_add(1, Ordering::SeqCst);
        Err("probe: an effect was attempted".into())
    }
}

impl NodeBackend for Probe {
    fn node_status(&self) -> Result<Value, String> {
        if let Some(h) = self.during_status.lock().unwrap().as_ref() {
            h();
        }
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
    fn hermes_sessions(&self) -> Result<Value, String> {
        self.hermes_reads.fetch_add(1, Ordering::SeqCst);
        Ok(json!({"sessions": [{"id": "hs-1", "title": "member's private chat", "busy": false}]}))
    }
    fn hermes_events(&self, _s: &str, _after: u64, _wait: u64) -> Result<Value, String> {
        self.hermes_reads.fetch_add(1, Ordering::SeqCst);
        Ok(json!({"events": [{"seq": 1, "kind": "message", "text": "private"}], "lastSeq": 1}))
    }
}

/// The read tools the gateway offers an ACP agent (catalog order).
fn offered_reads() -> Vec<String> {
    all_tools()
        .filter(|t| t.kind == ToolKind::Read && !t.name.starts_with("hermes_session_"))
        .map(|t| format!("node__{}", t.name))
        .collect()
}

fn gateway() -> (Arc<McpGateway>, Arc<Probe>) {
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe.clone(), Arc::new(ApprovalInbox::new())));
    (Arc::new(McpGateway::new(core, Arc::new(|| true))), probe)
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
    let mut ids = Vec::new();
    for (bearer, who) in [(&a, "gw:sess-a:"), (&b, "gw:sess-b:")] {
        let r = gw.handle(
            PORT,
            &post(Some(bearer.expose()), &call("node__node_status"), &[]),
        );
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        assert_eq!(body(&r)["result"]["isError"], json!(false));
        // The node core records the caller the gateway resolved from the bearer.
        let newest = gw.core().recent_calls().into_iter().next().expect("logged");
        assert!(newest.token_id.starts_with(who), "{}", newest.token_id);
        ids.push(newest.token_id);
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
    // Each mint has its own caller id (a per-mint nonce), so a re-opened session never shares
    // the node core's per-caller state (request ownership, the call log) with its earlier bearer.
    let calls = gw.core().recent_calls();
    let a2_id = &calls[1].token_id;
    assert!(a2_id.starts_with("gw:sess-a:"));
    assert_ne!(a2_id, &ids[0], "a re-mint gets a new caller id");
    assert_eq!(&calls[0].token_id, &ids[1], "sess-b keeps its caller id");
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
    // CH-8 parity: the gateway offers exactly the read tools a read-only node token is offered,
    // in the same order, under `node__`. Its callers are read-only whatever
    // HERMES_NODE_WRITE_TOOLS says: the flag is on (signed off) and the gateway still offers and
    // runs no write tool.
    const { assert!(crate::hermes_mcp::HERMES_NODE_WRITE_TOOLS) };
    let (gw, probe) = gateway();
    let b = gw.open_session("s").expect("mint");
    // Hermes's own session tools are the one exception (P1-1, lead 2026-11-29): below.
    let reads = offered_reads();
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
                assert_eq!(r.status, 200);
                assert_eq!(v["error"]["code"], json!(-32602), "{name:?}: {v}");
                assert_eq!(v["error"]["message"], json!("unknown tool"), "{name:?}");
                assert!(v.get("result").is_none());
            }
        }
    }
    // Nothing was proposed, queued, deployed or spent, and no call reached the node core.
    assert_eq!(probe.effects.load(Ordering::SeqCst), 0);
    assert!(
        !gw.core()
            .recent_calls()
            .iter()
            .any(|c| c.method == "tools/call"),
        "a refused name never reaches the node core"
    );
    let (pending, _) = gw.core().inbox().list(u64::MAX / 2);
    assert!(pending.is_empty(), "no approval request was queued");
    // A read tool's bare name (without the server) is not a gateway name either.
    let r = gw.handle(PORT, &post(Some(b.expose()), &call("node_status"), &[]));
    assert!(body(&r).get("error").is_some());
}

#[test]
fn hermes_http_sidecar_keeps_env_allowlist() {
    // The Hermes HTTP sidecar keeps its own allowlist path (CITRATE_HERMES_MCP): its node entry is
    // still Core's stdio shim on the node MCP port, its write tools following the signed-off
    // HERMES_NODE_WRITE_TOOLS (on), and the gateway is not in it.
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
    assert_eq!(
        e["allow_write_tools"],
        json!(crate::hermes_mcp::HERMES_NODE_WRITE_TOOLS)
    );
    assert_eq!(e["allow_write_tools"], json!(true));
    // The gateway is not in Hermes's allowlist: no gateway bearer, no HTTP entry on loopback
    // (the gateway's only form), and no entry with the gateway's server name.
    let text = v.to_string();
    assert!(!text.contains(BEARER_PREFIX));
    assert!(servers.iter().all(|s| s["name"] != json!(SERVER_NAME)));
    assert!(servers.iter().all(|s| {
        let url = s["url"].as_str().unwrap_or("");
        !(url.contains("127.0.0.1") || url.contains("localhost") || url.contains("[::1]"))
    }));
}

#[test]
fn hermes_session_tools_hidden_from_acp_agents() {
    // P1-1: an ACP agent must not read the member's Hermes sessions. Hidden from tools/list and
    // "unknown tool" on call, with a populated Hermes session behind the backend; they come back
    // only per tool under WP16b HIC policy with an explicit grant.
    let (gw, probe) = gateway();
    let b = gw.open_session("acp").expect("mint");
    let hermes: Vec<&str> = all_tools()
        .filter(|t| t.name.starts_with("hermes_session_"))
        .map(|t| t.name)
        .collect();
    assert!(hermes.contains(&"hermes_session_list"));
    assert!(hermes.contains(&"hermes_session_events"));
    let list = listed(&gw, b.expose());
    assert!(
        list.iter().all(|n| !n.contains("hermes_session")),
        "{list:?}"
    );
    for t in &hermes {
        for args in [
            json!({}),
            json!({"session": "hs-1", "after": 0, "wait_ms": 0}),
        ] {
            let req = rpc(
                "tools/call",
                json!({"name": format!("node__{t}"), "arguments": args}),
            );
            let v = body(&gw.handle(PORT, &post(Some(b.expose()), &req, &[])));
            assert_eq!(v["error"]["code"], json!(-32602), "{t}: {v}");
            assert_eq!(v["error"]["message"], json!("unknown tool"));
        }
    }
    assert_eq!(probe.hermes_reads.load(Ordering::SeqCst), 0);
}

#[test]
fn bearer_revoked_or_rotated_during_the_call_gets_no_result() {
    // P2-2 of the review: the re-check after dispatch suppresses the RESULT; the call itself has
    // already run (a read here). WP18 write tools must check the bearer before any effect.
    for rotate in [false, true] {
        let (gw, probe) = gateway();
        let b = gw.open_session("mid").expect("mint");
        let weak = Arc::downgrade(&gw);
        *probe.during_status.lock().unwrap() = Some(Box::new(move || {
            if let Some(g) = weak.upgrade() {
                if rotate {
                    let _ = g.open_session("mid");
                } else {
                    g.close_session("mid");
                }
            }
        }));
        let r = gw.handle(
            PORT,
            &post(Some(b.expose()), &call("node__node_status"), &[]),
        );
        assert_eq!(r.status, 401, "rotate={rotate}");
        let text = String::from_utf8_lossy(&r.body);
        assert!(
            !text.contains("syncPct") && !text.contains("result"),
            "{text}"
        );
        // The call did run once (the effect is not undone; it is a read).
        assert_eq!(gw.core().recent_calls().len(), 1);
    }
}

#[test]
fn json_rpc_envelope_is_validated() {
    // P3-1: a non-string method or an object/array/bool id is INVALID_REQUEST; 202 is only for a
    // real notification (string method, no id) or a response (id with result or error).
    let (gw, probe) = gateway();
    let b = gw.open_session("env").expect("mint");
    let send = |v: Value| gw.handle(PORT, &post(Some(b.expose()), &v, &[]));
    for bad in [
        json!({"jsonrpc": "2.0", "id": 1, "method": 7}),
        json!({"jsonrpc": "2.0", "id": 1, "method": null}),
        json!({"jsonrpc": "2.0", "id": {"a": 1}, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": [1], "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": true, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": 1}),
        json!({"jsonrpc": "2.0"}),
        json!({}),
        json!({"jsonrpc": "2.0", "method": 7}),
    ] {
        let r = send(bad.clone());
        assert_eq!(r.status, 200, "{bad}");
        assert_eq!(body(&r)["error"]["code"], json!(-32600), "{bad}");
    }
    for ok202 in [
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 1, "result": {}}),
        json!({"jsonrpc": "2.0", "id": "x", "error": {"code": 1, "message": "m"}}),
    ] {
        assert_eq!(send(ok202.clone()).status, 202, "{ok202}");
    }
    for ok in [json!("s"), json!(3), json!(null)] {
        let r = send(json!({"jsonrpc": "2.0", "id": ok, "method": "ping"}));
        assert_eq!(body(&r)["id"], ok);
        assert!(body(&r).get("result").is_some());
    }
    assert_eq!(probe.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn content_type_is_an_exact_media_type() {
    // P3-2: the media type up to ';', trimmed, compared case-insensitively and exactly.
    let (gw, _) = gateway();
    let b = gw.open_session("ct").expect("mint");
    let send = |ct: &str| {
        gw.handle(
            PORT,
            &post(
                Some(b.expose()),
                &rpc("ping", json!({})),
                &[("content-type", ct)],
            ),
        )
        .status
    };
    for ok in [
        "application/json",
        "application/json; charset=utf-8",
        " Application/JSON ",
        "APPLICATION/JSON;x=y",
    ] {
        assert_eq!(send(ok), 200, "{ok:?}");
    }
    for bad in [
        "application/jsonx",
        "application/json-seq",
        "application/json5",
        "text/json",
        "",
        "application/ json",
    ] {
        assert_eq!(send(bad), 415, "{bad:?}");
    }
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

#[test]
fn connection_slot_is_returned_when_the_thread_panics() {
    // P2-2: a connection thread that panics must give its slot back, or 32 panics would wedge
    // the gateway at 503 for good.
    let active = Arc::new(AtomicUsize::new(0));
    let slots: Vec<Slot> = (0..3).filter_map(|_| Slot::take(&active, 3)).collect();
    assert_eq!(slots.len(), 3);
    assert!(Slot::take(&active, 3).is_none(), "the cap holds");
    assert_eq!(active.load(Ordering::SeqCst), 3);
    for s in slots {
        let h = std::thread::spawn(move || {
            let _slot = s;
            panic!("connection handler panicked");
        });
        assert!(h.join().is_err());
    }
    assert_eq!(active.load(Ordering::SeqCst), 0, "every slot came back");
    assert!(Slot::take(&active, 3).is_some());
}

// L1-WP16a part 2: the node MCP toggle, caller ids across restarts, one session's share of the
// connections.

fn gateway_with(node_on: Arc<std::sync::atomic::AtomicBool>) -> (Arc<McpGateway>, Arc<Probe>) {
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe.clone(), Arc::new(ApprovalInbox::new())));
    let toggle: NodeToggle = Arc::new(move || node_on.load(Ordering::SeqCst));
    (Arc::new(McpGateway::new(core, toggle)), probe)
}

fn node_calls(gw: &McpGateway) -> usize {
    gw.core()
        .recent_calls()
        .iter()
        .filter(|c| c.method == "tools/call")
        .count()
}

#[test]
fn node_tools_follow_the_node_mcp_toggle() {
    let on = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (gw, probe) = gateway_with(on.clone());
    let b = gw.open_session("sess-toggle").expect("mint");
    let refused = |r: &crate::node_mcp_http::HttpResponse| {
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let v = body(r);
        assert_eq!(v["error"]["code"], json!(INVALID_PARAMS), "{v}");
        assert!(v["result"].is_null(), "no result: {v}");
    };
    // Off: no node tool is listed and none is called; the node core never sees the call.
    assert!(listed(&gw, b.expose()).is_empty(), "off: no node tools");
    for name in ["node__node_status", "node__wallet_address"] {
        refused(&gw.handle(PORT, &post(Some(b.expose()), &call(name), &[])));
    }
    assert_eq!(node_calls(&gw), 0, "the node core saw no call while off");
    // On: the read tools, called on the node core.
    on.store(true, Ordering::SeqCst);
    assert_eq!(listed(&gw, b.expose()), offered_reads());
    let r = gw.handle(
        PORT,
        &post(Some(b.expose()), &call("node__node_status"), &[]),
    );
    assert_eq!(body(&r)["result"]["isError"], json!(false));
    assert_eq!(node_calls(&gw), 1);
    // Turned off while a call runs: its result is not delivered.
    let o = on.clone();
    *probe.during_status.lock().unwrap() = Some(Box::new(move || o.store(false, Ordering::SeqCst)));
    refused(&gw.handle(
        PORT,
        &post(Some(b.expose()), &call("node__node_status"), &[]),
    ));
    assert!(listed(&gw, b.expose()).is_empty());
    assert_eq!(probe.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn caller_ids_never_repeat_across_restarts() {
    // Two runs of the app: a new gateway over the same node core, the same session key. The node
    // core's call log must tell them apart (the mint counter starts again in each run).
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe, Arc::new(ApprovalInbox::new())));
    let mut ids = Vec::new();
    for _run in 0..2 {
        let gw = McpGateway::new(core.clone(), Arc::new(|| true));
        let b = gw.open_session("codex:1").expect("mint");
        let r = gw.handle(
            PORT,
            &post(Some(b.expose()), &call("node__node_status"), &[]),
        );
        assert_eq!(r.status, 200);
        ids.push(
            core.recent_calls()
                .into_iter()
                .next()
                .expect("logged")
                .token_id,
        );
    }
    assert_ne!(ids[0], ids[1], "two runs, two caller ids");
    for id in &ids {
        // gw:<session>:<boot id, 16 hex>.<mint>
        let rest = id
            .strip_prefix("gw:codex:1:")
            .unwrap_or_else(|| panic!("{id}"));
        let (boot, n) = rest.split_once('.').unwrap_or_else(|| panic!("{id}"));
        assert_eq!(boot.len(), 16, "{id}");
        assert!(
            boot.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "{id}"
        );
        assert!(n.parse::<u64>().is_ok(), "{id}");
    }
    // Within one run the boot id is fixed and the mint counter moves on.
    let gw = McpGateway::new(core.clone(), Arc::new(|| true));
    let first = gw.open_session("s1").expect("mint");
    let second = gw.open_session("s2").expect("mint");
    let mut seen = Vec::new();
    for b in [&first, &second] {
        gw.handle(
            PORT,
            &post(Some(b.expose()), &call("node__node_status"), &[]),
        );
        seen.push(
            core.recent_calls()
                .into_iter()
                .next()
                .expect("logged")
                .token_id,
        );
    }
    let boot = |id: &str| {
        id.rsplit(':')
            .next()
            .and_then(|t| t.split('.').next())
            .map(String::from)
    };
    assert_eq!(boot(&seen[0]), boot(&seen[1]));
    assert_ne!(seen[0], seen[1]);
}

#[test]
fn one_session_cannot_take_every_connection() {
    // Review P3-5: at most MAX_PER_SESSION requests of one session run at once; another session
    // is still served.
    let (gw, probe) = gateway();
    let a = gw.open_session("sess-busy").expect("mint");
    let b = gw.open_session("sess-other").expect("mint");
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let entered = Arc::new(AtomicUsize::new(0));
    let (g, e) = (gate.clone(), entered.clone());
    *probe.during_status.lock().unwrap() = Some(Box::new(move || {
        e.fetch_add(1, Ordering::SeqCst);
        let (m, cv) = &*g;
        let mut open = m.lock().unwrap();
        while !*open {
            open = cv.wait(open).unwrap();
        }
    }));
    let running: Vec<_> = (0..MAX_PER_SESSION)
        .map(|_| {
            let (gw, bearer) = (gw.clone(), a.expose().to_string());
            std::thread::spawn(move || {
                gw.handle(PORT, &post(Some(&bearer), &call("node__node_status"), &[]))
                    .status
            })
        })
        .collect();
    // The probe runs one hook at a time, so the others wait inside the core holding their slot.
    let held = || {
        gw.running
            .lock()
            .unwrap()
            .get("sess-busy")
            .copied()
            .unwrap_or(0)
    };
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while held() < MAX_PER_SESSION && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(held(), MAX_PER_SESSION);
    assert!(
        entered.load(Ordering::SeqCst) >= 1,
        "a call is inside the node core"
    );
    let r = gw.handle(
        PORT,
        &post(Some(a.expose()), &rpc("tools/list", json!({})), &[]),
    );
    assert_eq!(r.status, 429, "the busy session waits");
    assert!(
        !listed(&gw, b.expose()).is_empty(),
        "another session is served"
    );
    let (m, cv) = &*gate;
    *m.lock().unwrap() = true;
    cv.notify_all();
    for t in running {
        assert_eq!(t.join().unwrap(), 200);
    }
    assert!(!listed(&gw, a.expose()).is_empty(), "its slots came back");
}

// L1-WP11 part 2 (#1099 review): the gateway's port is Core's own, so it is never a local endpoint.
#[test]
fn the_gateway_registers_its_port_as_cores_own_while_it_runs() {
    use crate::lanes::l1::local_endpoints::{check_local_host, core_ports};
    let (gw, _) = gateway();
    let server = start(gw).expect("start");
    let port = server.addr.port();
    assert!(core_ports().contains(&port));
    let e = check_local_host(&format!("http://127.0.0.1:{port}/mcp")).unwrap_err();
    assert!(e.contains("Core's own"), "{e}");
    server.stop();
    assert!(!core_ports().contains(&port), "released at stop");
}

// ---- L1-WP16c: lane tools mounted in the gateway (first: L3's notify_member) -------------------

fn ping_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"title": {"type": "string"}, "body": {"type": "string"}},
        "required": ["title", "body"],
        "additionalProperties": false,
    })
}

const PING: LaneTool = LaneTool {
    server: "member",
    name: "notify_member",
    title: "Notify the member",
    description: "Send the member a short notification.",
    input_schema: ping_schema,
};

type Seen = Arc<Mutex<Vec<(String, String, Value)>>>;

/// A gateway with the `member` lane server whose handler records (agent, tool, args).
fn lane_gateway(answer: Result<Value, String>) -> (Arc<McpGateway>, Seen) {
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe, Arc::new(ApprovalInbox::new())));
    let seen: Seen = Arc::default();
    let rec = seen.clone();
    let handler: LaneHandler = Arc::new(move |call: &LaneCall<'_>, tool: &str, args: &Value| {
        rec.lock()
            .unwrap()
            .push((call.agent.into(), tool.into(), args.clone()));
        Some(answer.clone())
    });
    let gw = McpGateway::new(core, Arc::new(|| true))
        .with_lane_tools(vec![PING], handler)
        .expect("a valid lane server");
    (Arc::new(gw), seen)
}

fn call_with(name: &str, args: Value) -> Value {
    rpc("tools/call", json!({"name": name, "arguments": args}))
}

#[test]
fn lane_tools_are_listed_namespaced_after_the_node_tools() {
    let (gw, _) = lane_gateway(Ok(json!({"outcome": "shown"})));
    let b = gw.open_session("hermes:1").unwrap();
    let names = listed(&gw, b.expose());
    let mut want = offered_reads();
    want.push("member__notify_member".into());
    assert_eq!(names, want);
    let r = gw.handle(
        PORT,
        &post(Some(b.expose()), &rpc("tools/list", json!({})), &[]),
    );
    let tools = body(&r)["result"]["tools"].as_array().cloned().unwrap();
    let t = tools
        .iter()
        .find(|t| t["name"] == "member__notify_member")
        .unwrap();
    assert_eq!(t["inputSchema"], ping_schema());
    // Not a read: it notifies. Not destructive, and it reaches no one but the member.
    assert_eq!(t["annotations"]["readOnlyHint"], false);
    assert_eq!(t["annotations"]["destructiveHint"], false);
    assert_eq!(t["annotations"]["openWorldHint"], false);
}

#[test]
fn a_lane_tool_call_reaches_its_handler_with_the_agent_id_only() {
    let (gw, seen) = lane_gateway(Ok(json!({"outcome": "shown"})));
    let b = gw.open_session("codex:7").unwrap();
    let args = json!({"title": "Build done", "body": "All 12 tests pass."});
    let r = gw.handle(
        PORT,
        &post(
            Some(b.expose()),
            &call_with("member__notify_member", args.clone()),
            &[],
        ),
    );
    assert_eq!(r.status, 200);
    let v = body(&r);
    assert_eq!(v["result"]["isError"], false, "{v}");
    assert_eq!(
        v["result"]["structuredContent"],
        json!({"outcome": "shown"})
    );
    // The handler sees the agent (the lease key before ':'), never the lease key or the bearer.
    assert_eq!(
        *seen.lock().unwrap(),
        vec![("codex".to_string(), "notify_member".to_string(), args)]
    );
}

#[test]
fn a_lane_tool_call_with_unknown_arguments_never_reaches_the_handler() {
    let (gw, seen) = lane_gateway(Ok(json!({"outcome": "shown"})));
    let b = gw.open_session("hermes:1").unwrap();
    let bad = json!({"title": "t", "body": "b", "url": "https://example.org"});
    let r = gw.handle(
        PORT,
        &post(
            Some(b.expose()),
            &call_with("member__notify_member", bad),
            &[],
        ),
    );
    assert_eq!(body(&r)["result"]["isError"], true);
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_handler_refusal_is_a_tool_error_the_model_can_read() {
    let (gw, _) = lane_gateway(Err("quiet hours".into()));
    let b = gw.open_session("hermes:1").unwrap();
    let args = json!({"title": "t", "body": "b"});
    let v = body(&gw.handle(
        PORT,
        &post(
            Some(b.expose()),
            &call_with("member__notify_member", args),
            &[],
        ),
    ));
    assert_eq!(v["result"]["isError"], true);
    assert!(v["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("quiet hours"));
}

#[test]
fn unmounted_or_misnamed_lane_tools_are_unknown() {
    let (gw, seen) = lane_gateway(Ok(json!({})));
    let b = gw.open_session("hermes:1").unwrap();
    for name in [
        "member__notify_all",
        "notify_member",
        "member__",
        "other__notify_member",
        "member___notify_member",
    ] {
        let v = body(&gw.handle(
            PORT,
            &post(
                Some(b.expose()),
                &call_with(name, json!({"title": "t", "body": "b"})),
                &[],
            ),
        ));
        assert_eq!(v["error"]["message"], "unknown tool", "{name}");
    }
    assert!(seen.lock().unwrap().is_empty());
    // The plain gateway mounts nothing.
    let (plain_gw, _) = gateway();
    let b = plain_gw.open_session("hermes:1").unwrap();
    assert_eq!(listed(&plain_gw, b.expose()), offered_reads());
}

#[test]
fn lane_tools_stay_listed_and_callable_with_the_node_switch_off() {
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe, Arc::new(ApprovalInbox::new())));
    let handler: LaneHandler =
        Arc::new(|_: &LaneCall<'_>, _: &str, _: &Value| Some(Ok(json!({"outcome": "shown"}))));
    let gw = McpGateway::new(core, Arc::new(|| false))
        .with_lane_tools(vec![PING], handler)
        .unwrap();
    let b = gw.open_session("hermes:1").unwrap();
    assert_eq!(
        listed(&gw, b.expose()),
        vec!["member__notify_member".to_string()]
    );
    let v = body(&gw.handle(
        PORT,
        &post(
            Some(b.expose()),
            &call_with("member__notify_member", json!({"title": "t", "body": "b"})),
            &[],
        ),
    ));
    assert_eq!(v["result"]["isError"], false);
}

#[test]
fn a_lane_server_cannot_shadow_node_or_repeat_a_name() {
    let mk = || {
        let probe = Arc::new(Probe::default());
        McpGateway::new(
            Arc::new(McpCore::new(probe, Arc::new(ApprovalInbox::new()))),
            Arc::new(|| true),
        )
    };
    let h = || -> LaneHandler { Arc::new(|_: &LaneCall<'_>, _: &str, _: &Value| None) };
    let node = LaneTool {
        server: "node",
        ..PING
    };
    assert!(
        mk().with_lane_tools(vec![node], h()).is_err(),
        "node is the node tools' server"
    );
    let bad_server = LaneTool {
        server: "Member_x",
        ..PING
    };
    assert!(mk().with_lane_tools(vec![bad_server], h()).is_err());
    let bad_tool = LaneTool {
        name: "notify member",
        ..PING
    };
    assert!(mk().with_lane_tools(vec![bad_tool], h()).is_err());
    assert!(
        mk().with_lane_tools(vec![PING, PING], h()).is_err(),
        "one name once"
    );
}

#[test]
fn a_handler_that_does_not_own_the_tool_is_an_error_not_a_silent_success() {
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe, Arc::new(ApprovalInbox::new())));
    let handler: LaneHandler = Arc::new(|_: &LaneCall<'_>, _: &str, _: &Value| None);
    let gw = McpGateway::new(core, Arc::new(|| true))
        .with_lane_tools(vec![PING], handler)
        .unwrap();
    let b = gw.open_session("hermes:1").unwrap();
    let v = body(&gw.handle(
        PORT,
        &post(
            Some(b.expose()),
            &call_with("member__notify_member", json!({"title": "t", "body": "b"})),
            &[],
        ),
    ));
    assert_eq!(v["result"]["isError"], true);
}

// ---- L1-WP16b: lane tools see the published session and ask the HIC decider -------------------

use crate::lanes::l2::hic::action::{ActionClass, ActionScope};
use crate::lanes::l2::hic::engine::{AllowBasis, ApprovalRoute, Decision, DenyCode};
use crate::lanes::l2::hic::level::HicLevel;

/// (agent, session) per handler call, and the gate's answer as a word.
type SessionSeen = Arc<Mutex<Vec<(String, Option<String>, String)>>>;
/// (session, agent, class) per decider call.
type Asked = Arc<Mutex<Vec<(String, String, ActionClass)>>>;

fn gate_word(d: &Decision) -> String {
    match d {
        Decision::Allow { record_id, .. } => format!("allow:{record_id}"),
        Decision::Ask { reason, .. } => format!("ask:{reason}"),
        Decision::Deny { reason, .. } => format!("deny:{reason}"),
    }
}

/// A `member` lane gateway whose handler asks the gate for one devnet deploy, then answers.
fn session_gateway(decider: Option<LaneDecider>) -> (Arc<McpGateway>, SessionSeen) {
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe, Arc::new(ApprovalInbox::new())));
    let seen: SessionSeen = Arc::default();
    let rec = seen.clone();
    let handler: LaneHandler = Arc::new(move |call: &LaneCall<'_>, _: &str, _: &Value| {
        let d = call.decide(&LaneAction {
            class: ActionClass::DevnetDeploy,
            scope: ActionScope {
                chain_id: Some(crate::lanes::l2::hic::action::DEVNET_CHAIN_ID),
                tool: Some("devnet_deploy".into()),
                ..Default::default()
            },
            cost: Default::default(),
            summary: "deploy Counter on the devnet".into(),
        });
        rec.lock().unwrap().push((
            call.agent.to_string(),
            call.session.map(str::to_string),
            gate_word(&d),
        ));
        Some(Ok(json!({"outcome": "shown"})))
    });
    let mut gw = McpGateway::new(core, Arc::new(|| true))
        .with_lane_tools(vec![PING], handler)
        .expect("a valid lane server");
    if let Some(d) = decider {
        gw = gw.with_decider(d);
    }
    (Arc::new(gw), seen)
}

fn recording_decider(asked: Asked, answer: Decision) -> LaneDecider {
    Arc::new(move |session: &str, agent: &str, a: &LaneAction| {
        // What the lane asked for reaches the decider whole.
        assert_eq!(a.scope.tool.as_deref(), Some("devnet_deploy"));
        assert_eq!(a.summary, "deploy Counter on the devnet");
        assert_eq!(a.cost, Default::default());
        asked
            .lock()
            .unwrap()
            .push((session.to_string(), agent.to_string(), a.class));
        answer.clone()
    })
}

fn ping_call(gw: &McpGateway, bearer: &str) {
    let r = gw.handle(
        PORT,
        &post(
            Some(bearer),
            &call_with("member__notify_member", json!({"title": "t", "body": "b"})),
            &[],
        ),
    );
    assert_eq!(r.status, 200);
}

fn allow() -> Decision {
    Decision::Allow {
        record_id: "r1".into(),
        level: HicLevel::Sandboxed,
        basis: AllowBasis::Sandbox,
    }
}

#[test]
fn a_lane_call_before_publish_has_no_session_and_the_gate_refuses_it() {
    let asked: Asked = Arc::default();
    let (gw, seen) = session_gateway(Some(recording_decider(asked.clone(), allow())));
    let b = gw.open_session("codex:7").unwrap();
    ping_call(&gw, b.expose());
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, "codex");
    assert_eq!(seen[0].1, None, "no published session yet");
    assert!(seen[0].2.starts_with("deny:"), "{}", seen[0].2);
    assert!(
        asked.lock().unwrap().is_empty(),
        "the decider is never asked without a session"
    );
}

#[test]
fn a_lane_call_after_publish_carries_the_published_session_to_the_decider() {
    let asked: Asked = Arc::default();
    let (gw, seen) = session_gateway(Some(recording_decider(asked.clone(), allow())));
    let b = gw.open_session("codex:7").unwrap();
    assert!(gw.bind_session("codex:7", "codex-rt-1:acp-abc"));
    ping_call(&gw, b.expose());
    assert_eq!(
        *seen.lock().unwrap(),
        vec![(
            "codex".to_string(),
            Some("codex-rt-1:acp-abc".to_string()),
            "allow:r1".to_string()
        )]
    );
    assert_eq!(
        *asked.lock().unwrap(),
        vec![(
            "codex-rt-1:acp-abc".to_string(),
            "codex".to_string(),
            ActionClass::DevnetDeploy
        )]
    );
}

#[test]
fn each_session_is_decided_as_itself() {
    let asked: Asked = Arc::default();
    let (gw, _) = session_gateway(Some(recording_decider(asked.clone(), allow())));
    let a = gw.open_session("codex:1").unwrap();
    let b = gw.open_session("codex:2").unwrap();
    assert!(gw.bind_session("codex:1", "rt-1:acp-a"));
    assert!(gw.bind_session("codex:2", "rt-1:acp-b"));
    ping_call(&gw, b.expose());
    ping_call(&gw, a.expose());
    let sessions: Vec<String> = asked.lock().unwrap().iter().map(|x| x.0.clone()).collect();
    assert_eq!(sessions, vec!["rt-1:acp-b", "rt-1:acp-a"]);
}

#[test]
fn a_binding_needs_a_live_bearer_and_ends_with_it() {
    let asked: Asked = Arc::default();
    let (gw, seen) = session_gateway(Some(recording_decider(asked.clone(), allow())));
    assert!(
        !gw.bind_session("codex:9", "rt:acp"),
        "no bearer, no binding"
    );
    let _ = gw.open_session("codex:9").unwrap();
    assert!(gw.bind_session("codex:9", "rt:acp"));
    assert!(
        !gw.bind_session("codex:9", "rt:other"),
        "bound once, never re-pointed"
    );
    assert!(gw.close_session("codex:9"));
    // The same lease key minted again is a new session: it starts unbound.
    let b = gw.open_session("codex:9").unwrap();
    ping_call(&gw, b.expose());
    assert_eq!(seen.lock().unwrap()[0].1, None);
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn a_bad_published_key_is_not_bound() {
    let (gw, _) = session_gateway(None);
    let _ = gw.open_session("codex:3").unwrap();
    assert!(!gw.bind_session("codex:3", ""));
    assert!(!gw.bind_session("codex:3", &"a".repeat(300)));
    assert!(!gw.bind_session("codex:3", "rt:acp\nx"));
}

#[test]
fn without_a_decider_every_lane_action_is_refused() {
    let (gw, seen) = session_gateway(None);
    let b = gw.open_session("codex:4").unwrap();
    assert!(gw.bind_session("codex:4", "rt:acp-4"));
    ping_call(&gw, b.expose());
    let w = seen.lock().unwrap()[0].2.clone();
    assert!(w.starts_with("deny:") && w.contains("HIC"), "{w}");
}

#[test]
fn the_deciders_ask_and_deny_reach_the_lane_unchanged() {
    for answer in [
        Decision::Ask {
            approval_id: "ap1".into(),
            route: ApprovalRoute::ControlDecision,
            reason: "the member decides".into(),
        },
        Decision::Deny {
            code: DenyCode::Quarantined,
            reason: "quarantined".into(),
        },
    ] {
        let (gw, seen) = session_gateway(Some(recording_decider(Arc::default(), answer.clone())));
        let b = gw.open_session("hermes:1").unwrap();
        assert!(gw.bind_session("hermes:1", "rt:acp-h"));
        ping_call(&gw, b.expose());
        assert_eq!(seen.lock().unwrap()[0].2, gate_word(&answer));
    }
}

// --- ACP-061 (A61-3b): the chat's tools for the session that registered them, and no other. ---

fn chat_tool_list() -> Vec<crate::lanes::l1::chat_tools::ChatTool> {
    crate::lanes::l1::chat_tools::parse_tools(&json!([{
        "type": "function",
        "function": {"name": "journal_read", "description": "read the journal", "parameters": {"type": "object", "properties": {}}},
        "annotations": {"effect": "none", "trust": "trusted"},
    }]))
    .unwrap()
}

#[test]
fn chat_tools_are_listed_and_called_only_in_their_own_session_and_close_with_it() {
    let (gw, _probe) = gateway();
    let a = gw.open_session("hermes:1").expect("mint a");
    let b = gw.open_session("goose:2").expect("mint b");
    gw.chat_tools().register("hermes:1", chat_tool_list());
    assert!(listed(&gw, a.expose()).contains(&"chat__journal_read".to_string()));
    assert!(
        !listed(&gw, b.expose())
            .iter()
            .any(|n| n.starts_with("chat__")),
        "another session does not see them"
    );
    // The other session's call is "unknown tool", before anything is sent to the app.
    let sent: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let s2 = sent.clone();
    gw.chat_tools()
        .set_notify(Arc::new(move |p: &str, v: Value| {
            s2.lock().unwrap().push((p.to_string(), v));
            Ok(())
        }));
    let r = body(&gw.handle(
        PORT,
        &post(Some(b.expose()), &call("chat__journal_read"), &[]),
    ));
    assert_eq!(r["result"]["content"][0]["text"], "unknown tool");
    // In its own session, before the session is published, nothing runs either.
    let r = body(&gw.handle(
        PORT,
        &post(Some(a.expose()), &call("chat__journal_read"), &[]),
    ));
    assert!(r["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("not published"));
    assert!(sent.lock().unwrap().is_empty());
    let before = node_calls(&gw);
    // Published: the call reaches the app under the published key; answered from another thread.
    assert!(gw.bind_session("hermes:1", "hermes:acp-1"));
    let g2 = gw.clone();
    let s3 = sent.clone();
    let answerer = std::thread::spawn(move || {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some((p, v)) = s3.lock().unwrap().pop() {
                assert_eq!(p, "hermes:acp-1");
                g2.chat_tools()
                    .answer(
                        "hermes:1",
                        v["callId"].as_str().unwrap(),
                        "ok",
                        "two entries",
                    )
                    .unwrap();
                return;
            }
            assert!(std::time::Instant::now() < end, "no call reached the app");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
    let r = body(&gw.handle(
        PORT,
        &post(Some(a.expose()), &call("chat__journal_read"), &[]),
    ));
    answerer.join().unwrap();
    assert_eq!(r["result"]["content"][0]["text"], "two entries");
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(
        node_calls(&gw),
        before,
        "a chat tool never touches the node core"
    );
    // Closing the session drops its chat tools.
    assert!(gw.close_session("hermes:1"));
    assert!(gw.chat_tools().list("hermes:1").is_empty());
}

#[test]
fn no_lane_may_mount_tools_under_the_chat_server() {
    let (gw, _) = gateway();
    let gw = Arc::try_unwrap(gw).ok().expect("sole owner");
    let t = LaneTool {
        server: "chat",
        name: "journal_read",
        title: "t",
        description: "d",
        input_schema: || json!({"type": "object"}),
    };
    let handler: LaneHandler = Arc::new(|_: &LaneCall<'_>, _: &str, _: &Value| None);
    let e = gw.with_lane_tools(vec![t], handler).err().expect("refused");
    assert!(e.contains("chat tools' server"), "{e}");
}

// ------------------------------------------------------------------------------ L1-WP26a

#[test]
fn connector_tools_reach_a_published_session_only_and_run_through_their_own_gate() {
    use crate::lanes::l1::connector_tools::tests::{reply, world, Policy};
    let w = world(Policy::AllowReads, |_| Ok(reply(200, "[]")));
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe, Arc::new(ApprovalInbox::new())));
    let gw = McpGateway::new(core, Arc::new(|| true)).with_connectors(w.tools.clone());
    let b = gw.open_session("goose:1").expect("session");
    let ask = |name: &str, args: Value| {
        body(&gw.handle(
            PORT,
            &post(
                Some(b.expose()),
                &rpc("tools/call", json!({"name": name, "arguments": args})),
                &[],
            ),
        ))
    };
    // Not published yet: no connector tool is listed, and a call to one is an unknown tool.
    assert!(listed(&gw, b.expose())
        .iter()
        .all(|n| !n.starts_with("github__")));
    assert!(ask("github__list_my_repos", json!({}))["error"].is_object());
    assert!(w.audit.lines.lock().unwrap().is_empty());

    assert!(gw.bind_session("goose:1", "goose-rt:acp-1"));
    let names = listed(&gw, b.expose());
    assert!(names.contains(&"github__list_my_repos".to_string()));
    assert!(names.contains(&"gcal__create_event".to_string()));
    assert!(names.iter().any(|n| n.starts_with("node__")));
    // A read: decided, recorded under the published session, answered as untrusted content.
    let out = ask("github__list_my_repos", json!({}));
    assert_eq!(out["result"]["isError"], json!(false), "{out}");
    assert_eq!(
        w.audit.lines.lock().unwrap()[0],
        "begin 1 goose-rt:acp-1 github list_my_repos read Allow args"
    );
    // A write: the member's card, through the connector gate.
    let out = ask(
        "github__create_issue",
        json!({"owner": "o", "repo": "r", "title": "t"}),
    );
    assert_eq!(out["result"]["isError"], json!(false), "{out}");
    assert_eq!(w.approver.cards.load(Ordering::SeqCst), 1);
    // A node tool still answers as before, and is not recorded as a connector call.
    let before = w.audit.lines.lock().unwrap().len();
    let reads = offered_reads();
    let node = ask(
        &namespaced(NODE_SERVER, &reads[0]).expect("name"),
        json!({}),
    );
    assert!(node.get("result").is_some() || node.get("error").is_some());
    assert_eq!(w.audit.lines.lock().unwrap().len(), before);
}

// ------------------------------------------------------------------------------ L1-WP26c

#[test]
fn closing_a_session_drops_what_the_member_allowed_its_connector_reads() {
    use crate::lanes::l1::connector_tools::tests::{reply, world, Policy};
    use crate::lanes::l1::connector_tools::ReadGate;
    let w = world(Policy::AllowReads, |_| Ok(reply(200, "[]")));
    w.reads.first_read_asks.store(true, Ordering::SeqCst);
    let probe = Arc::new(Probe::default());
    let core = Arc::new(McpCore::new(probe, Arc::new(ApprovalInbox::new())));
    let gw = McpGateway::new(core, Arc::new(|| true)).with_connectors(w.tools.clone());
    gw.open_session("goose:1").expect("session");
    gw.open_session("goose:2").expect("session");
    assert!(gw.bind_session("goose:1", "goose-rt:acp-1"));
    assert!(gw.bind_session("goose:2", "goose-rt:acp-2"));
    w.reads.remember("goose-rt:acp-1", "native:github");
    w.reads.remember("goose-rt:acp-2", "native:github");
    assert!(gw.close_session("goose:1"));
    // The closed session's answer is gone; the other session's is kept.
    assert!(!w.reads.allowed_before("goose-rt:acp-1", "native:github"));
    assert!(w.reads.allowed_before("goose-rt:acp-2", "native:github"));
    // Closing a session that was never published, or closing twice, changes nothing.
    gw.open_session("goose:3").expect("session");
    assert!(gw.close_session("goose:3"));
    assert!(!gw.close_session("goose:1"));
    assert!(w.reads.allowed_before("goose-rt:acp-2", "native:github"));
}
