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
