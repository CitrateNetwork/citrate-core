// L1-WP11 part 1 (planset v060, lanes/L1_AGENT_RUNTIME.md WP11): local model endpoints for local
// agents only. Included as `crate::lanes::l1::local_endpoints::tests`.
//
// A local endpoint is the member's own loopback server (for example a local Ollama). Only
// 127.0.0.1 and [::1] are accepted; the name `localhost` is mapped to 127.0.0.1 without any DNS
// lookup (no rebinding); LAN, link-local, unspecified and public hosts are refused. An endpoint is
// usable only after the member confirms its exact URL. The custom (cloud) endpoint rules are
// unchanged (CH-7): they still refuse every local host.

use super::*;
use crate::provider_egress::check_custom_host;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!(
            "l1-local-ep-{name}-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&d).expect("dir");
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn only_127_0_0_1_and_ipv6_loopback_accepted() {
    for (url, ip, port) in [
        (
            "http://127.0.0.1:11434",
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            11434,
        ),
        (
            "http://127.0.0.1:11434/v1",
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            11434,
        ),
        (
            "http://[::1]:8080/v1",
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            8080,
        ),
    ] {
        let t = check_local_host(url).unwrap_or_else(|e| panic!("{url}: {e}"));
        assert_eq!((t.addr.ip(), t.addr.port()), (ip, port), "{url}");
    }
    let t = check_local_host("http://127.0.0.1:11434/v1/").expect("trailing slash");
    assert_eq!(t.path, "/v1", "one canonical path, no trailing slash");
    for bad in [
        "http://127.0.0.2:11434",
        "http://127.1.2.3:11434",
        "http://[::ffff:127.0.0.1]:11434",
        "http://127.0.0.1",
        "http://127.0.0.1:0",
        "https://127.0.0.1:11434",
        "ftp://127.0.0.1:21",
        "http://user:pw@127.0.0.1:11434",
        "http://127.0.0.1:11434/v1?x=1",
        "http://127.0.0.1:11434/v1#f",
        "127.0.0.1:11434",
        "",
    ] {
        assert!(check_local_host(bad).is_err(), "{bad} accepted");
    }
}

#[test]
fn localhost_name_resolves_only_to_loopback() {
    for url in [
        "http://localhost:11434",
        "http://LOCALHOST:11434/v1",
        "http://localhost.:11434",
    ] {
        let t = check_local_host(url).unwrap_or_else(|e| panic!("{url}: {e}"));
        assert_eq!(
            t.addr.ip(),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            "{url}: mapped, never looked up"
        );
    }
    // A name that merely contains localhost, or any other name, is never resolved.
    for bad in [
        "http://localhost.example.com:11434",
        "http://evil.localhost:11434",
        "http://my-ollama:11434",
        "http://ollama.local:11434",
    ] {
        assert!(check_local_host(bad).is_err(), "{bad} accepted");
    }
}

#[test]
fn lan_and_public_refused() {
    for bad in [
        "http://192.168.1.5:11434",
        "http://10.0.0.2:11434",
        "http://172.16.0.1:11434",
        "http://169.254.169.254:80",
        "http://0.0.0.0:11434",
        "http://[::]:11434",
        "http://[fe80::1]:11434",
        "http://[fd00::1]:11434",
        "http://100.64.0.1:11434",
        "http://8.8.8.8:11434",
        "http://api.openai.com:443",
    ] {
        let e = check_local_host(bad).unwrap_err();
        assert!(e.contains("loopback"), "{bad}: {e}");
    }
}

#[test]
fn unconfirmed_local_refused() {
    let d = Dir::new("confirm");
    let store = LocalEndpoints::new(&d.0);
    let ep = store
        .add(
            "local-ollama",
            "http://127.0.0.1:11434/v1",
            &["llama3.2".to_string()],
        )
        .expect("add");
    assert!(!ep.confirmed);
    assert!(store
        .target("local-ollama")
        .unwrap_err()
        .contains("not confirmed"));
    // The echo must be the exact URL that was added.
    assert!(store
        .confirm("local-ollama", "http://127.0.0.1:11435/v1")
        .is_err());
    assert!(store.target("local-ollama").is_err());
    let ep = store
        .confirm("local-ollama", "http://127.0.0.1:11434/v1")
        .expect("confirm");
    assert!(ep.confirmed);
    let t = store.target("local-ollama").expect("target");
    assert_eq!(t.addr.port(), 11434);
    // Kept across a reopen; removal takes it away.
    let again = LocalEndpoints::new(&d.0);
    assert!(again.target("local-ollama").is_ok());
    again.remove("local-ollama").expect("remove");
    assert!(LocalEndpoints::new(&d.0).target("local-ollama").is_err());
}

#[test]
fn re_adding_an_endpoint_needs_a_new_confirmation() {
    let d = Dir::new("readd");
    let store = LocalEndpoints::new(&d.0);
    store
        .add("local-a", "http://127.0.0.1:11434", &["m".to_string()])
        .expect("add");
    store
        .confirm("local-a", "http://127.0.0.1:11434")
        .expect("confirm");
    store
        .add("local-a", "http://127.0.0.1:9999", &["m".to_string()])
        .expect("re-add");
    assert!(
        store.target("local-a").is_err(),
        "a changed URL is unconfirmed again"
    );
}

#[test]
fn ids_models_and_counts_are_bounded() {
    let d = Dir::new("bounds");
    let store = LocalEndpoints::new(&d.0);
    for bad in ["", "Local", "local a", "../x", "custom-a", &"x".repeat(65)] {
        assert!(
            store
                .add(bad, "http://127.0.0.1:1", &["m".to_string()])
                .is_err(),
            "{bad:?}"
        );
    }
    assert!(
        store.add("local-a", "http://127.0.0.1:1", &[]).is_err(),
        "needs a model"
    );
    assert!(store
        .add("local-a", "http://127.0.0.1:1", &["".to_string()])
        .is_err());
    for i in 0..MAX_LOCAL_ENDPOINTS {
        store
            .add(
                &format!("local-{i}"),
                "http://127.0.0.1:1",
                &["m".to_string()],
            )
            .expect("under the cap");
    }
    assert!(store
        .add("local-over", "http://127.0.0.1:1", &["m".to_string()])
        .is_err());
}

#[test]
fn a_tampered_store_file_is_refused_not_trusted() {
    let d = Dir::new("tamper");
    let store = LocalEndpoints::new(&d.0);
    store
        .add("local-a", "http://127.0.0.1:11434", &["m".to_string()])
        .expect("add");
    store
        .confirm("local-a", "http://127.0.0.1:11434")
        .expect("confirm");
    // Someone rewrites the confirmed URL to a LAN host: the target check runs again on read.
    let p = d.0.join(STORE_FILE);
    let text = std::fs::read_to_string(&p)
        .expect("read")
        .replace("127.0.0.1", "192.168.1.5");
    std::fs::write(&p, text).expect("write");
    assert!(store.target("local-a").unwrap_err().contains("loopback"));
    std::fs::write(&p, b"{not json").expect("write");
    assert!(
        store.list().is_err(),
        "a corrupt file is an error, never an empty list"
    );
}

#[test]
fn custom_host_rules_unchanged() {
    // CH-7: custom (cloud) endpoints still refuse every local host, including the ones a local
    // endpoint accepts.
    for local in [
        "http://127.0.0.1:11434/v1",
        "http://[::1]:8080",
        "http://localhost:11434",
    ] {
        assert!(check_custom_host(local).is_err(), "{local}");
    }
    assert!(check_custom_host("https://api.example.com/v1").is_ok());
}

// L1-WP11 part 2 (#1099 review): Core's own loopback services are never a "local endpoint", so the
// proxy can never become a deputy into them (the node RPC, node MCP, the MCP gateway, the Hermes
// sidecar, the model proxy itself, llama-server, the embedder, and the other fixed binds).

#[test]
fn cores_fixed_loopback_ports_are_refused_as_local_endpoints() {
    let d = Dir::new("core-fixed");
    let store = LocalEndpoints::new(&d.0);
    // #1176 review: the node's WS and P2P ports, and the bundled kubo's RPC API, gateway and swarm.
    for port in [
        8545u16, 8546, 30303, 47204, 19700, 19600, 18080, 18085, 8787, 8788, 8975, 4210, 5001,
        48080, 4001,
    ] {
        for host in ["127.0.0.1", "[::1]", "localhost"] {
            let url = format!("http://{host}:{port}/v1");
            let e = check_local_host(&url).unwrap_err();
            assert!(e.contains("Core's own"), "{url}: {e}");
            assert!(
                store.add("local-a", &url, &["m".to_string()]).is_err(),
                "{url}"
            );
        }
    }
    assert!(
        check_local_host("http://127.0.0.1:11434").is_ok(),
        "a member's own server still is"
    );
}

#[test]
fn a_port_core_binds_at_run_time_is_refused_even_after_confirmation() {
    let d = Dir::new("core-dynamic");
    let store = LocalEndpoints::new(&d.0);
    // A port no test binds: below the Linux and macOS ephemeral ranges (so the parallel proxy and
    // gateway tests, which bind port 0 and keep their registration, can never be handed it).
    let port = 29517u16;
    assert!(
        !core_ports().contains(&port),
        "not one of Core's own already"
    );
    let url = format!("http://127.0.0.1:{port}");
    store
        .add("local-late", &url, &["m".to_string()])
        .expect("add");
    store.confirm("local-late", &url).expect("confirm");
    assert!(store.target("local-late").is_ok());
    // Core later binds that port for one of its own services: the confirmed endpoint stops working.
    let guard = register_core_port(port);
    assert!(store
        .target("local-late")
        .unwrap_err()
        .contains("Core's own"));
    assert!(check_local_host(&url).is_err());
    drop(guard);
    assert!(
        store.target("local-late").is_ok(),
        "released when Core no longer binds it"
    );
}

#[test]
fn the_model_proxy_registers_its_port() {
    use crate::provider_fixtures_tests::MemKeyring;
    let d = Dir::new("proxy-port");
    let proxy = std::sync::Arc::new(crate::model_proxy::ModelProxy::new(
        d.0.clone(),
        std::sync::Arc::new(MemKeyring::default()),
        std::sync::Arc::new(crate::provider_egress::PinnedHttp),
    ));
    let port = crate::model_proxy_http::start(proxy).expect("proxy");
    assert!(
        core_ports().contains(&port),
        "the model proxy's port is Core's own"
    );
    let e = check_local_host(&format!("http://127.0.0.1:{port}/v1")).unwrap_err();
    assert!(e.contains("Core's own"), "{e}");
}

// #1176 review (non-blocking 2): `CITRATE_KUBO_API` moves the kubo API off 5001; its port is Core's
// own too.
#[test]
fn the_kubo_api_override_port_is_cores_own() {
    assert_eq!(kubo_api_override_port("http://127.0.0.1:5101"), Some(5101));
    assert_eq!(kubo_api_override_port("http://localhost:6001/"), Some(6001));
    assert_eq!(kubo_api_override_port("http://127.0.0.1"), Some(80));
    assert_eq!(kubo_api_override_port("not a url"), None);
}

// L1-WP11 part 2b (1/2): a route's scope. `RouteScope::LocalAgent` is minted only for an agent the
// ACP host spawns (a lock agent, label `ag:<id>:`), only to a confirmed endpoint of the member's
// whose model list names the model (or Core's own llama-server), and it reads no key. Its bearer
// is never a cloud route. The forwarder that serves it is part 2b (2/2).

use crate::hermes::agent_auth::{mint_local_agent_route, revoke_agent_routes, AgentId};
use crate::model_proxy::tests::Rig;
use crate::model_proxy::{LocalSource, ProxyError, RouteScope};
use std::sync::atomic::Ordering;

/// A confirmed endpoint `id` serving `models`, in the rig's providers folder.
fn confirmed(rig: &Rig, id: &str, url: &str, models: &[&str]) {
    let store = LocalEndpoints::new(rig.proxy.dir());
    let models: Vec<String> = models.iter().map(|m| m.to_string()).collect();
    store.add(id, url, &models).expect("add");
    store.confirm(id, url).expect("confirm");
}

#[test]
fn local_route_reads_no_key() {
    let rig = Rig::new("l1-local-nokey");
    confirmed(
        &rig,
        "local-ollama",
        "http://127.0.0.1:11434",
        &["llama3.2"],
    );
    // Every keychain read now fails: a mint that read a key would fail too.
    rig.kr.fail.store(true, Ordering::SeqCst);
    let goose = AgentId::parse("goose").unwrap();
    let g = mint_local_agent_route(
        &rig.proxy,
        &goose,
        "llama3.2",
        LocalSource::Endpoint("local-ollama".into()),
    )
    .expect("a local route needs no key");
    let (model, scope) = rig.proxy.route_scope(g.bearer.expose()).expect("live");
    assert_eq!(model, "llama3.2");
    assert_eq!(
        scope,
        RouteScope::LocalAgent(LocalSource::Endpoint("local-ollama".into()))
    );
    let g = mint_local_agent_route(&rig.proxy, &goose, "gemma", LocalSource::CoreLlama)
        .expect("Core's llama-server");
    assert_eq!(
        rig.proxy.route_scope(g.bearer.expose()).map(|(_, s)| s),
        Some(RouteScope::LocalAgent(LocalSource::CoreLlama))
    );
}

#[test]
fn delegate_cannot_mint_local() {
    let rig = Rig::new("l1-local-delegate");
    confirmed(
        &rig,
        "local-ollama",
        "http://127.0.0.1:11434",
        &["llama3.2"],
    );
    // Cognition is a delegate, not an agent the ACP host spawns: it is not in the lock.
    let cognition = AgentId::parse("cognition").unwrap();
    let src = LocalSource::Endpoint("local-ollama".into());
    assert!(mint_local_agent_route(&rig.proxy, &cognition, "llama3.2", src.clone()).is_err());
    // A route label that is not an ACP agent's (`ag:<id>:`) never gets a local scope.
    for label in ["esc:1", "hermes-cloud:1", "chat", "ag:", "ag:goose"] {
        let e = rig
            .proxy
            .mint_local_route(label, "llama3.2", src.clone())
            .err();
        assert!(
            matches!(e, Some(ProxyError::BadRequest(_))),
            "{label}: {e:?}"
        );
    }
}

#[test]
fn unconfirmed_or_unlisted_local_refused() {
    let rig = Rig::new("l1-local-unconfirmed");
    let store = LocalEndpoints::new(rig.proxy.dir());
    store
        .add(
            "local-new",
            "http://127.0.0.1:11434",
            &["llama3.2".to_string()],
        )
        .unwrap();
    let goose = AgentId::parse("goose").unwrap();
    let new = LocalSource::Endpoint("local-new".into());
    assert!(
        mint_local_agent_route(&rig.proxy, &goose, "llama3.2", new.clone()).is_err(),
        "unconfirmed"
    );
    store
        .confirm("local-new", "http://127.0.0.1:11434")
        .unwrap();
    assert!(
        mint_local_agent_route(&rig.proxy, &goose, "other-model", new.clone()).is_err(),
        "a model the endpoint does not list"
    );
    assert!(
        mint_local_agent_route(
            &rig.proxy,
            &goose,
            "llama3.2",
            LocalSource::Endpoint("nope".into())
        )
        .is_err(),
        "unknown"
    );
    assert!(mint_local_agent_route(&rig.proxy, &goose, "llama3.2", new).is_ok());
}

#[test]
fn a_local_route_is_never_a_cloud_route_and_is_revoked_with_its_agent() {
    let rig = Rig::new("l1-local-cloud");
    confirmed(
        &rig,
        "local-ollama",
        "http://127.0.0.1:11434",
        &["llama3.2"],
    );
    let goose = AgentId::parse("goose").unwrap();
    let g = mint_local_agent_route(
        &rig.proxy,
        &goose,
        "llama3.2",
        LocalSource::Endpoint("local-ollama".into()),
    )
    .unwrap();
    let b = g.bearer.expose().to_string();
    assert!(
        rig.proxy.route_for(&b).is_none(),
        "the cloud path never sees a local route"
    );
    let req = crate::model_proxy_http::from_openai_body(
        &serde_json::json!({"model": "llama3.2", "messages": [{"role": "user", "content": "hi"}]}),
    )
    .unwrap();
    let e = rig.proxy.call_routed_until(
        &b,
        req,
        None,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        &mut |_| {},
    );
    assert!(matches!(e, Err(ProxyError::Unauthorized)), "{e:?}");
    assert_eq!(rig.vendor.calls(), 0, "nothing reached a vendor");
    revoke_agent_routes(Some(&rig.proxy), &goose);
    assert!(
        rig.proxy.route_scope(&b).is_none(),
        "revoked with the agent's routes"
    );
}

// L1-WP11 part 2b (2/2): the proxy serves a local route by forwarding to the local server, with
// no key, the route's model, and none of the caller's headers; an endpoint removed since the mint
// stops the route; a local route serves chat completions only.

use crate::model_proxy_http::{serve_one, HttpReq, CHAT_PATH, MESSAGES_PATH, RESPONSES_PATH};
use std::io::{Read as _, Write as _};

/// A one-shot local model server: answers `reply` to the first request and hands back what it got.
fn local_server(reply: &'static str) -> (u16, std::thread::JoinHandle<String>) {
    local_server_owned(reply.to_string())
}

/// [`local_server`] for a reply built by the test.
fn local_server_owned(reply: String) -> (u16, std::thread::JoinHandle<String>) {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    let t = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut got = Vec::new();
        let mut b = [0u8; 4096];
        loop {
            let n = s.read(&mut b).unwrap_or(0);
            got.extend_from_slice(&b[..n]);
            let text = String::from_utf8_lossy(&got).to_string();
            if let Some(i) = text.find("\r\n\r\n") {
                let len: usize = text[..i]
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                if got.len() >= i + 4 + len {
                    break;
                }
            }
            if n == 0 {
                break;
            }
        }
        s.write_all(reply.as_bytes()).unwrap();
        String::from_utf8_lossy(&got).to_string()
    });
    (port, t)
}

fn local_post(path: &str, bearer: &str, body: serde_json::Value) -> HttpReq {
    HttpReq {
        method: "POST".into(),
        path: path.into(),
        headers: vec![
            ("host".into(), "127.0.0.1:1".into()),
            ("authorization".into(), format!("Bearer {bearer}")),
            ("cookie".into(), "session=member".into()),
            ("x-forwarded-for".into(), "10.0.0.9".into()),
            ("content-type".into(), "application/json".into()),
        ],
        body: body.to_string().into_bytes(),
    }
}

fn served(rig: &Rig, req: &HttpReq) -> String {
    let mut out = Vec::new();
    serve_one(&rig.proxy, req, 1, &mut out);
    String::from_utf8_lossy(&out).to_string()
}

const LOCAL_REPLY: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 17\r\nSet-Cookie: up=1\r\nX-Upstream-Secret: s\r\n\r\n{\"choices\": [1]}\n";

fn local_route(rig: &Rig, port: u16) -> String {
    confirmed(
        rig,
        "local-ollama",
        &format!("http://127.0.0.1:{port}/v1"),
        &["llama3.2"],
    );
    let goose = AgentId::parse("goose").unwrap();
    let g = mint_local_agent_route(
        &rig.proxy,
        &goose,
        "llama3.2",
        LocalSource::Endpoint("local-ollama".into()),
    )
    .unwrap();
    g.bearer.expose().to_string()
}

#[test]
fn a_local_route_is_forwarded_with_no_key_and_its_routes_model() {
    let rig = Rig::new("l1-local-fwd");
    let (port, up) = local_server(LOCAL_REPLY);
    let b = local_route(&rig, port);
    rig.kr.fail.store(true, Ordering::SeqCst);
    let resp = served(
        &rig,
        &local_post(
            CHAT_PATH,
            &b,
            serde_json::json!({"messages": [{"role": "user", "content": "hi"}]}),
        ),
    );
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert!(resp.ends_with("{\"choices\": [1]}\n"), "{resp}");
    let lower = resp.to_ascii_lowercase();
    assert!(
        !lower.contains("set-cookie") && !lower.contains("x-upstream-secret"),
        "only the content headers pass: {resp}"
    );
    let got = up.join().unwrap();
    assert!(
        got.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"),
        "{got}"
    );
    let got_lower = got.to_ascii_lowercase();
    for h in ["authorization", "cookie", "x-forwarded-for", &b] {
        assert!(
            !got_lower.contains(&h.to_ascii_lowercase()),
            "{h} crossed: {got}"
        );
    }
    assert!(
        got.contains("\"model\":\"llama3.2\""),
        "the route's model is named: {got}"
    );
    assert_eq!(rig.vendor.calls(), 0);
}

#[test]
fn a_local_route_refuses_another_model_and_other_paths() {
    let rig = Rig::new("l1-local-model");
    let (port, _up) = local_server(LOCAL_REPLY);
    let b = local_route(&rig, port);
    let resp = served(
        &rig,
        &local_post(
            CHAT_PATH,
            &b,
            serde_json::json!({"model": "gpt-known", "messages": []}),
        ),
    );
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");
    let resp = served(
        &rig,
        &local_post(
            RESPONSES_PATH,
            &b,
            serde_json::json!({"model": "gpt-known", "input": "hi"}),
        ),
    );
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");
    let resp = served(
        &rig,
        &local_post(
            MESSAGES_PATH,
            &b,
            serde_json::json!({"model": "llama3.2", "messages": []}),
        ),
    );
    assert!(resp.starts_with("HTTP/1.1 404"), "{resp}");
}

#[test]
fn an_endpoint_removed_since_the_mint_stops_its_route() {
    let rig = Rig::new("l1-local-removed");
    let (port, _up) = local_server(LOCAL_REPLY);
    let b = local_route(&rig, port);
    LocalEndpoints::new(rig.proxy.dir())
        .remove("local-ollama")
        .unwrap();
    let resp = served(
        &rig,
        &local_post(CHAT_PATH, &b, serde_json::json!({"messages": []})),
    );
    assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");
}

#[test]
fn a_local_server_that_is_down_is_a_502() {
    let rig = Rig::new("l1-local-down");
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let b = local_route(&rig, port);
    let resp = served(
        &rig,
        &local_post(CHAT_PATH, &b, serde_json::json!({"messages": []})),
    );
    assert!(resp.starts_with("HTTP/1.1 502"), "{resp}");
}

#[test]
fn revoking_a_local_route_cuts_its_running_answer_off() {
    let rig = Rig::new("l1-local-revoke");
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let up = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut b = [0u8; 4096];
        let _ = s.read(&mut b);
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n6\r\nFIRST\n\r\n").unwrap();
        go_rx.recv().unwrap();
        let _ = s.write_all(b"7\r\nSECOND\n\r\n0\r\n\r\n");
    });
    let b = local_route(&rig, port);
    let proxy = rig.proxy.clone();
    let req = local_post(
        CHAT_PATH,
        &b,
        serde_json::json!({"messages": [], "stream": true}),
    );
    let call = std::thread::spawn(move || {
        let mut out = Vec::new();
        serve_one(&proxy, &req, 1, &mut out);
        String::from_utf8_lossy(&out).to_string()
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    revoke_agent_routes(Some(&rig.proxy), &AgentId::parse("goose").unwrap());
    go_tx.send(()).unwrap();
    let resp = call.join().unwrap();
    up.join().unwrap();
    assert!(resp.contains("FIRST"), "{resp}");
    assert!(!resp.contains("SECOND"), "nothing after the revoke: {resp}");
    assert!(
        !resp.to_ascii_lowercase().contains("content-length"),
        "chunked, never a length too: {resp}"
    );
}

// ACP-LOCALFIX (0.6.2): Core's own llama-server takes a per-session key (PBA-L7b-001), so a route
// to it presents the running server's key, which the agent never holds; a member's endpoint is
// still called with none. And a local route answers the Responses wire (Codex) from the
// chat-completions wire every local server speaks.

use crate::model_proxy::CoreLlamaLive;
use serde_json::{json, Value};

fn core_key() -> String {
    "c".repeat(64)
}

/// A route of `agent` to Core's own llama-server, which is running at `port` (`None`: stopped).
fn core_route(rig: &Rig, port: Option<u16>, agent: &str) -> String {
    rig.proxy.set_core_llama(std::sync::Arc::new(move || {
        port.map(|port| CoreLlamaLive {
            port,
            key: zeroize::Zeroizing::new(core_key()),
        })
    }));
    let id = AgentId::parse(agent).unwrap();
    mint_local_agent_route(&rig.proxy, &id, "gemma.gguf", LocalSource::CoreLlama)
        .unwrap()
        .bearer
        .expose()
        .to_string()
}

fn http_reply(status: &str, content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

/// A chunked server-sent-event answer, one chunk per event.
fn chunked_sse(events: &[&str], finished: bool) -> String {
    let mut out = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
    );
    for e in events {
        let line = format!("data: {e}\n\n");
        out.push_str(&format!("{:x}\r\n{line}\r\n", line.len()));
    }
    if finished {
        out.push_str("0\r\n\r\n");
    }
    out
}

fn answer_body(resp: &str) -> Value {
    serde_json::from_str(resp.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap_or(Value::Null)
}

/// The `data:` documents of every `kind` event in a streamed answer, in order.
fn events_of(resp: &str, kind: &str) -> Vec<Value> {
    let head = format!("event: {kind}");
    let mut out = Vec::new();
    let mut lines = resp.lines();
    while let Some(l) = lines.next() {
        if l == head {
            let data = lines.next().and_then(|d| d.strip_prefix("data: "));
            out.push(serde_json::from_str(data.unwrap_or("")).unwrap_or(Value::Null));
        }
    }
    out
}

fn authorization_lines(got: &str) -> Vec<String> {
    got.lines()
        .filter(|l| l.to_ascii_lowercase().starts_with("authorization:"))
        .map(str::to_string)
        .collect()
}

fn responses_body(stream: bool) -> Value {
    json!({
        "model": "gemma.gguf", "store": false, "stream": stream, "instructions": "be brief",
        "input": [
            {"type": "message", "role": "developer",
             "content": [{"type": "input_text", "text": "rules"}]},
            {"type": "message", "role": "user",
             "content": [{"type": "input_text", "text": "context"}]},
            {"type": "message", "role": "user",
             "content": [{"type": "input_text", "text": "hi"}]}],
        "tools": [{"type": "function", "name": "shell", "description": "run a command",
                   "strict": false, "parameters": {"type": "object"}}],
        "tool_choice": "auto",
    })
}

#[test]
fn cores_own_server_is_called_with_its_key_and_never_the_agents_token() {
    let rig = Rig::new("l1-local-corekey");
    let (port, up) = local_server(LOCAL_REPLY);
    let b = core_route(&rig, Some(port), "goose");
    // No keychain read: the server's key is Core's own state, not a stored secret.
    rig.kr.fail.store(true, Ordering::SeqCst);
    let resp = served(
        &rig,
        &local_post(
            CHAT_PATH,
            &b,
            json!({"messages": [{"role": "user", "content": "hi"}]}),
        ),
    );
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert!(resp.ends_with("{\"choices\": [1]}\n"), "{resp}");
    assert!(
        !resp.contains(&core_key()),
        "the server's key never reaches the agent"
    );
    let got = up.join().unwrap();
    assert!(
        got.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"),
        "{got}"
    );
    assert_eq!(
        authorization_lines(&got),
        [format!("Authorization: Bearer {}", core_key())],
        "exactly the running server's key"
    );
    let lower = got.to_ascii_lowercase();
    for h in ["cookie", "x-forwarded-for", &b] {
        assert!(!lower.contains(&h.to_ascii_lowercase()), "{h} crossed");
    }
    assert!(got.contains("\"model\":\"gemma.gguf\""), "{got}");
    assert_eq!(rig.vendor.calls(), 0);
}

#[test]
fn cores_own_server_that_is_not_running_is_not_called() {
    let rig = Rig::new("l1-local-corestopped");
    let goose = AgentId::parse("goose").unwrap();
    // Nothing has told the proxy where Core's server is.
    let unset = mint_local_agent_route(&rig.proxy, &goose, "gemma.gguf", LocalSource::CoreLlama)
        .unwrap()
        .bearer
        .expose()
        .to_string();
    // The server is known and stopped.
    let stopped = core_route(&rig, None, "goose");
    for b in [unset, stopped] {
        for (path, body) in [
            (CHAT_PATH, json!({"messages": []})),
            (RESPONSES_PATH, json!({"input": "hi"})),
        ] {
            let resp = served(&rig, &local_post(path, &b, body));
            assert!(resp.starts_with("HTTP/1.1 503"), "{path}: {resp}");
            assert!(resp.contains("local_model_stopped"), "{path}: {resp}");
        }
    }
}

#[test]
fn a_members_endpoint_is_never_sent_cores_key() {
    let rig = Rig::new("l1-local-epnokey");
    let (port, up) = local_server(LOCAL_REPLY);
    // Core's server is running with a key; the route below is to the member's own endpoint.
    let _core = core_route(&rig, Some(1), "goose");
    let b = local_route(&rig, port);
    let resp = served(
        &rig,
        &local_post(
            CHAT_PATH,
            &b,
            json!({"messages": [{"role": "user", "content": "hi"}]}),
        ),
    );
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    let got = up.join().unwrap();
    assert!(authorization_lines(&got).is_empty(), "{got}");
    assert!(!got.contains(&core_key()), "{got}");
}

#[test]
fn a_local_route_answers_the_responses_wire_from_a_chat_completions_server() {
    let rig = Rig::new("l1-local-resp");
    let reply = json!({
        "choices": [{"index": 0, "finish_reason": "stop",
                     "message": {"role": "assistant", "content": "local says hi"}}],
        "usage": {"prompt_tokens": 7, "completion_tokens": 3},
    });
    let (port, up) =
        local_server_owned(http_reply("200 OK", "application/json", &reply.to_string()));
    let b = core_route(&rig, Some(port), "codex");
    let resp = served(&rig, &local_post(RESPONSES_PATH, &b, responses_body(false)));
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    let v = answer_body(&resp);
    assert_eq!(v["object"], "response", "{resp}");
    assert_eq!(v["status"], "completed");
    assert_eq!(v["model"], "gemma.gguf");
    assert_eq!(v["output"][0]["content"][0]["text"], "local says hi");
    assert_eq!(v["usage"]["input_tokens"], 7);
    assert_eq!(v["usage"]["output_tokens"], 3);
    let got = up.join().unwrap();
    assert!(
        got.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"),
        "the local server is asked on the chat wire: {got}"
    );
    assert_eq!(
        authorization_lines(&got),
        [format!("Authorization: Bearer {}", core_key())]
    );
    assert!(!got.contains(&b), "the agent's route token never crosses");
    let sent = answer_body(&got);
    assert_eq!(sent["model"], "gemma.gguf");
    assert_eq!(sent["stream"], false);
    // A strict chat template takes one system turn and alternating turns after it.
    let roles: Vec<&str> = sent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["system", "user"], "{sent}");
    assert_eq!(sent["messages"][0]["content"], "be brief\n\nrules");
    assert_eq!(sent["messages"][1]["content"], "context\n\nhi");
    assert_eq!(sent["tools"][0]["type"], "function");
    assert_eq!(sent["tools"][0]["function"]["name"], "shell");
    assert!(
        sent.get("max_tokens").is_none(),
        "no output ceiling was asked for, so none is invented: {sent}"
    );
    assert_eq!(
        rig.vendor.calls(),
        0,
        "a local route never reaches a vendor"
    );
}

#[test]
fn a_local_route_streams_the_responses_wire() {
    let rig = Rig::new("l1-local-resp-stream");
    let (port, up) = local_server_owned(chunked_sse(
        &[
            r#"{"choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}]}"#,
            r#"{"choices":[{"index":0,"delta":{"content":"local "},"finish_reason":null}]}"#,
            r#"{"choices":[{"index":0,"delta":{"content":"stream"},"finish_reason":null}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":4,"completion_tokens":2}}"#,
            "[DONE]",
        ],
        true,
    ));
    let b = core_route(&rig, Some(port), "codex");
    let mut body = responses_body(true);
    body["max_output_tokens"] = json!(64);
    let resp = served(&rig, &local_post(RESPONSES_PATH, &b, body));
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert!(resp.contains("Content-Type: text/event-stream"), "{resp}");
    assert_eq!(events_of(&resp, "response.created").len(), 1, "{resp}");
    let deltas: Vec<String> = events_of(&resp, "response.output_text.delta")
        .iter()
        .map(|d| d["delta"].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(deltas, ["local ", "stream"], "text arrives as it is made");
    let done = events_of(&resp, "response.completed");
    assert_eq!(done.len(), 1, "{resp}");
    assert_eq!(
        done[0]["response"]["output"][0]["content"][0]["text"],
        "local stream"
    );
    assert_eq!(done[0]["response"]["usage"]["output_tokens"], 2);
    let sent = answer_body(&up.join().unwrap());
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["max_tokens"], 64);
}

#[test]
fn a_local_models_tool_call_reaches_the_agent_as_a_function_call() {
    let rig = Rig::new("l1-local-resp-tool");
    let (port, _up) = local_server_owned(chunked_sse(
        &[
            r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"shell","arguments":"{\"command\":"}}]},"finish_reason":null}]}"#,
            r#"{"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"[\"ls\"]}"}}]},"finish_reason":null}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}"#,
            "[DONE]",
        ],
        true,
    ));
    let b = core_route(&rig, Some(port), "codex");
    let resp = served(&rig, &local_post(RESPONSES_PATH, &b, responses_body(true)));
    let done = events_of(&resp, "response.completed");
    assert_eq!(done.len(), 1, "{resp}");
    let call = &done[0]["response"]["output"][0];
    assert_eq!(call["type"], "function_call", "{resp}");
    assert_eq!(call["call_id"], "call_1");
    assert_eq!(call["name"], "shell");
    assert_eq!(call["arguments"], "{\"command\":[\"ls\"]}");
}

#[test]
fn a_local_server_that_refuses_is_an_error_never_an_answer() {
    for stream in [false, true] {
        let rig = Rig::new("l1-local-resp-refused");
        let (port, _up) = local_server_owned(http_reply(
            "401 Unauthorized",
            "application/json",
            "{\"error\": {\"message\": \"Invalid API Key\"}}",
        ));
        let b = core_route(&rig, Some(port), "codex");
        let resp = served(
            &rig,
            &local_post(RESPONSES_PATH, &b, responses_body(stream)),
        );
        assert!(resp.starts_with("HTTP/1.1 502"), "{resp}");
        assert!(
            resp.contains("HTTP 401"),
            "the local status is named: {resp}"
        );
        assert!(!resp.contains("response.completed"), "{resp}");
        assert!(!resp.contains(&core_key()), "{resp}");
    }
}

#[test]
fn a_local_answer_cut_off_mid_stream_never_completes() {
    let rig = Rig::new("l1-local-resp-cut");
    let (port, _up) = local_server_owned(chunked_sse(
        &[r#"{"choices":[{"index":0,"delta":{"content":"half"},"finish_reason":null}]}"#],
        false,
    ));
    let b = core_route(&rig, Some(port), "codex");
    let resp = served(&rig, &local_post(RESPONSES_PATH, &b, responses_body(true)));
    assert_eq!(
        events_of(&resp, "response.output_text.delta").len(),
        1,
        "{resp}"
    );
    assert_eq!(events_of(&resp, "error").len(), 1, "{resp}");
    assert!(events_of(&resp, "response.completed").is_empty(), "{resp}");
}

#[test]
fn a_tool_a_local_model_cannot_run_is_refused_before_anything_is_sent() {
    let rig = Rig::new("l1-local-resp-hosted");
    // Bound and never accepted: a call that reached it would hang, not answer 400.
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let b = core_route(&rig, Some(l.local_addr().unwrap().port()), "codex");
    let mut body = responses_body(false);
    body["tools"] = json!([{"type": "web_search"}]);
    let resp = served(&rig, &local_post(RESPONSES_PATH, &b, body));
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");
    assert!(resp.contains("only function tools"), "{resp}");
}
