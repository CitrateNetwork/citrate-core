// L7-WP10 part 1: the private-only mesh decision. Pure.
use super::*;
use std::net::{Ipv4Addr, Ipv6Addr};

fn ip(s: &str) -> IpAddr {
    s.parse().expect("ip")
}

fn on(candidates: &[IpAddr]) -> PrivateMeshDecision {
    decide_private(None, true, true, false, PrivateLinkPolicy::ALL, candidates)
}

#[test]
fn decide_private_needs_a_private_addr() {
    let public = [
        ip("8.8.8.8"),
        ip("2606:4700::1111"),
        ip("127.0.0.1"),
        ip("0.0.0.0"),
    ];
    let d = on(&public);
    assert_eq!(d.source, MeshSource::Off);
    assert!(d.listen.is_empty());
    assert_eq!(d.reason, Some(NO_PRIVATE_LINK));
    assert!(!d.private_only);
    // Nothing at all: the same.
    assert_eq!(on(&[]).reason, Some(NO_PRIVATE_LINK));
}

#[test]
fn decide_private_emits_one_listen_per_private_addr() {
    let c = [
        ip("8.8.8.8"),
        ip("100.101.102.103"),
        ip("192.168.1.20"),
        ip("fd7a:115c:a1e0::1"),
        ip("192.168.1.20"),
        ip("fe80::1"),
    ];
    let d = on(&c);
    assert_eq!(d.source, MeshSource::Default);
    assert_eq!(
        d.listen,
        vec![
            "/ip4/100.101.102.103/tcp/4211".to_string(),
            "/ip4/192.168.1.20/tcp/4211".to_string(),
            "/ip6/fd7a:115c:a1e0::1/tcp/4211".to_string(),
        ],
        "deduplicated, in order, no public and no IPv6 link-local address"
    );
    assert!(d.private_only);
    assert!(!d.forward_relays);
    assert_eq!(d.reason, None);
}

#[test]
fn the_policy_limits_which_private_links_are_used() {
    let c = [ip("100.101.102.103"), ip("10.0.0.5")];
    let lan_only = PrivateLinkPolicy {
        allow_tailnet: false,
        allow_warp: false,
        allow_lan: true,
    };
    let d = decide_private(None, true, true, false, lan_only, &c);
    assert_eq!(d.listen, vec!["/ip4/10.0.0.5/tcp/4211".to_string()]);
}

/// Splitmix64, so the sweep is the same on every run.
struct Mix(u64);
impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

#[test]
fn decide_private_never_emits_0_0_0_0_or_public() {
    let mut m = Mix(40204);
    for round in 0..2000 {
        let mut c: Vec<IpAddr> = Vec::new();
        for _ in 0..6 {
            let r = m.next();
            c.push(if r & 1 == 0 {
                IpAddr::V4(Ipv4Addr::from((r >> 8) as u32))
            } else {
                IpAddr::V6(Ipv6Addr::from(((m.next() as u128) << 64) | r as u128))
            });
        }
        // Mix in the addresses that must never appear.
        c.push(ip("0.0.0.0"));
        c.push(ip("::"));
        c.push(ip("127.0.0.1"));
        c.push(ip("169.254.169.254"));
        let d = on(&c);
        for l in &d.listen {
            assert!(
                !l.contains("/0.0.0.0/") && !l.contains("/::/"),
                "{round}: {l}"
            );
            let addr: IpAddr = l
                .split('/')
                .nth(2)
                .expect("addr")
                .parse()
                .expect("ip in multiaddr");
            assert!(
                crate::fleet::net::private_links::is_private_link_ip(addr).is_some(),
                "{round}: {addr} is not on a private link"
            );
            assert!(!addr.is_loopback() && !addr.is_unspecified());
        }
    }
}

#[test]
fn operator_env_still_wins_and_is_labelled_operator() {
    for (signed, multi, off) in [
        (false, false, false),
        (true, true, true),
        (true, true, false),
    ] {
        let d = decide_private(
            Some(" /ip4/0.0.0.0/tcp/5000 "),
            signed,
            multi,
            off,
            PrivateLinkPolicy::ALL,
            &[],
        );
        assert_eq!(d.source, MeshSource::Operator);
        assert_eq!(d.listen, vec!["/ip4/0.0.0.0/tcp/5000".to_string()]);
    }
    // An empty operator value is not a setting.
    let d = decide_private(Some("  "), false, true, false, PrivateLinkPolicy::ALL, &[]);
    assert_eq!(d.source, MeshSource::Off);
}

#[test]
fn private_only_env_is_forwarded_whenever_libp2p_is_on() {
    // Whenever the DEFAULT mesh turns libp2p on. The operator's own setting runs as today (part 2
    // review): see `the_operator_setting_runs_exactly_as_today`.
    let default = on(&[ip("10.0.0.5")]);
    assert!(!default.listen.is_empty());
    assert!(default.private_only, "{default:?}");
    let off = decide_private(
        None,
        false,
        true,
        false,
        PrivateLinkPolicy::ALL,
        &[ip("10.0.0.5")],
    );
    assert!(off.listen.is_empty() && !off.private_only);
}

#[test]
fn relays_env_is_not_forwarded_when_private_only() {
    let d = on(&[ip("10.0.0.5")]);
    assert!(d.private_only && !d.forward_relays, "{d:?}");
}

#[test]
fn the_operator_setting_runs_exactly_as_today() {
    // The operator runbooks (docs/CLUSTER_CROSSMACHINE_SOAK_RUNBOOK.md, FLEET_MULTI_MACHINE_TEST.md)
    // listen on 0.0.0.0, which the daemon refuses in private-only mode: the operator's setting is
    // never turned private-only by Core, and its relays are forwarded as before.
    for listen in ["/ip4/0.0.0.0/tcp/4001", "/ip4/10.0.0.5/tcp/4211"] {
        let d = decide_private(Some(listen), true, true, false, PrivateLinkPolicy::ALL, &[]);
        assert_eq!(d.source, MeshSource::Operator);
        assert!(!d.private_only && d.forward_relays, "{d:?}");
    }
}

#[test]
fn before_sign_off_or_when_the_member_turned_it_off_nothing_changes() {
    let c = [ip("10.0.0.5")];
    for (signed, multi, off) in [
        (false, true, false),
        (true, false, false),
        (true, true, true),
    ] {
        let d = decide_private(None, signed, multi, off, PrivateLinkPolicy::ALL, &c);
        assert_eq!(d.source, MeshSource::Off);
        assert!(d.listen.is_empty());
        assert_eq!(
            d.reason, None,
            "no private-link hint when the mesh could not be on anyway"
        );
    }
    // Today's build: the flags as compiled, no operator setting: off, like cluster_mesh::decide.
    let d = decide_private(
        None,
        crate::cluster_mesh::TRANSPORT_SIGNED_OFF,
        crate::cluster_mesh::MULTI_GROUP_DAEMON,
        false,
        PrivateLinkPolicy::ALL,
        &c,
    );
    assert_eq!(d.source, MeshSource::Off);
}

#[test]
fn the_mesh_port_is_the_default_listen_port() {
    assert!(crate::cluster_mesh::DEFAULT_LISTEN.ends_with(&format!("/tcp/{MESH_PORT}")));
}
