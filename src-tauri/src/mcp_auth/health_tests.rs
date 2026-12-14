// L6-WP11d (WP11b part 2b): the Connected tab's health check of a remote MCP connection is the
// unauthenticated MCP probe through the hardened client: it never sends a token, it is refused
// for a private or metadata address before anything is sent, and it reports the time it took and
// what the server answered.

use super::fixtures::*;
use super::health::probe;
use std::net::{IpAddr, Ipv4Addr};

const LINEAR: &str = "https://mcp.linear.app/mcp/readonly";

fn run(net: &std::sync::Arc<Net>, url: &str) -> super::health::Health {
    probe(&NetHttp(net.clone()), &url::Url::parse(url).expect("url"))
}

#[test]
fn a_server_that_asks_for_sign_in_is_healthy() {
    let net = Net::new();
    net.on(LINEAR, 401, Some("Bearer resource_metadata=\"https://mcp.linear.app/.well-known/oauth-protected-resource\""), "");
    let h = run(&net, LINEAR);
    assert!(h.ok, "{h:?}");
    assert!(h.latency_ms.is_some() && h.error.is_none());
    // One probe, and a probe carries no credential of any kind.
    let sent = net.sent_to(LINEAR);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].kind, "probe");
    assert!(sent[0].form.is_empty() && sent[0].basic.is_none() && sent[0].json.is_none());
}

#[test]
fn a_2xx_is_healthy_and_anything_else_says_what_the_server_answered() {
    let net = Net::new();
    net.on(LINEAR, 200, None, "");
    assert!(run(&net, LINEAR).ok);
    let net = Net::new();
    net.on(LINEAR, 503, None, "down");
    let h = run(&net, LINEAR);
    assert!(!h.ok);
    assert_eq!(h.error.as_deref(), Some("The server answered HTTP 503"));
    // A 401 without a Bearer challenge is not an MCP server asking for sign-in.
    let net = Net::new();
    net.on(LINEAR, 401, None, "");
    assert!(!run(&net, LINEAR).ok);
}

#[test]
fn a_private_or_metadata_address_is_refused_before_anything_is_sent() {
    for u in [
        "https://127.0.0.1/mcp",
        "https://169.254.169.254/latest",
        "http://mcp.linear.app/mcp",
    ] {
        let net = Net::new();
        let h = run(&net, u);
        assert!(
            !h.ok && h.latency_ms.is_none() && h.error.is_some(),
            "{u}: {h:?}"
        );
        assert!(net.sent().is_empty(), "{u}");
    }
    let net = Net::new();
    net.dns(
        "rebind.example.com",
        vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))],
    );
    assert!(!run(&net, "https://rebind.example.com/mcp").ok);
    assert!(net.sent().is_empty());
}
