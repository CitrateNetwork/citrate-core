// L7-WP07 (core, part c): tailnet peers matched to the member's linked machines, and the per-group
// dial addresses. Written red-first: the matcher and the auto-fill rule were seams.

use super::*;

use crate::device_link::{sign_eip191, DeviceLinkBody, DeviceLinkWire};
use crate::fleet::PairVia;
use crate::fleet_tailscale::{TsPeer, TsState};

fn seed(b: u8) -> String {
    let mut s = [b; 32];
    s[0] = b | 1;
    hex::encode(s)
}

fn addr_of(seed_hex: &str) -> String {
    crate::comms::address_from_secret_hex(seed_hex).expect("valid seed")
}

/// A DeviceLink signed by real member, device and wallet keys.
fn wire(member: &str, device: &str, wallet: &str) -> DeviceLinkWire {
    let b = DeviceLinkBody::new(
        &addr_of(member),
        &addr_of(device),
        &addr_of(wallet),
        0,
        "laptop",
        1_790_000_000,
    )
    .expect("valid");
    let msg = b.signing_message();
    DeviceLinkWire {
        member_sig: sign_eip191(member, &msg).expect("sign"),
        device_sig: sign_eip191(device, &msg).expect("sign"),
        wallet_sig: sign_eip191(wallet, &msg).expect("sign"),
        member: b.member,
        device: b.device,
        wallet: b.wallet,
        index: b.index,
        label: b.label,
        issued_at: b.issued_at,
    }
}

fn machine(id: &str, addr: &str, device: Option<String>) -> FleetDevice {
    FleetDevice {
        id: id.repeat(32),
        label: "laptop".into(),
        tier: None,
        role: "worker".into(),
        addr: Some(addr.into()),
        paired_at: 1,
        via: PairVia::Issued,
        device_link: None,
        code: None,
        device_address: device,
    }
}

fn peer(host: &str, ips: &[&str]) -> TsPeer {
    TsPeer {
        host_name: host.into(),
        os: "linux".into(),
        ips: ips.iter().map(|s| s.to_string()).collect(),
        online: true,
        dns_name: None,
        user_login: None,
    }
}

fn tailnet(peers: Vec<TsPeer>) -> TailscaleReport {
    TailscaleReport {
        state: TsState::Running,
        version: None,
        self_host: Some("studio".into()),
        self_ips: vec!["100.64.0.1".into()],
        peers,
    }
}

const MEMBER: u8 = 0x10;
const WALLET: u8 = 0x30;
/// PeerId of the device key `seed(0x11)` (mesh_addr_tests' independent vector).
const PEER_11: &str = "16Uiu2HAmHzBkRq62mG95vsjKMuYQBezZCtjPXYWUoyVxMxi71aB3";

fn linked_store(device: u8) -> DeviceLinkStore {
    DeviceLinkStore {
        links: vec![wire(&seed(MEMBER), &seed(device), &seed(WALLET))],
        revocations: vec![],
    }
}

#[test]
fn tailnet_peers_match_linked_machines_by_recorded_address() {
    let store = linked_store(0x11);
    let roster = [machine("b", "100.101.0.7", Some(addr_of(&seed(0x11))))];
    let ts = tailnet(vec![peer("linux-box", &["100.101.0.7", "fd7a:115c:a1e0::7"])]);
    let m = match_tailnet(&roster, &store, &addr_of(&seed(MEMBER)), &ts);
    assert_eq!(m.unmatched, Vec::<String>::new());
    assert_eq!(m.linked.len(), 1);
    assert_eq!(m.linked[0].fleet_id, "b".repeat(32));
    assert_eq!(m.linked[0].host, "linux-box");
    assert_eq!(m.linked[0].ip, "100.101.0.7".parse::<IpAddr>().unwrap());
    assert_eq!(m.linked[0].peer.as_str(), PEER_11);
}

#[test]
fn an_unmatched_tailnet_peer_is_shown_but_never_dialed() {
    let store = linked_store(0x11);
    let me = addr_of(&seed(MEMBER));
    let ts = tailnet(vec![
        peer("phone", &["100.101.0.9"]),
        peer("linux-box", &["100.101.0.7"]),
    ]);
    let cases = [
        // Paired over the LAN: no tailnet address on record.
        machine("b", "192.168.1.30", Some(addr_of(&seed(0x11)))),
        // Not linked (no device address).
        machine("b", "100.101.0.7", None),
        // A device address with no link in the store.
        machine("b", "100.101.0.7", Some(addr_of(&seed(0x12)))),
    ];
    for d in cases {
        let m = match_tailnet(std::slice::from_ref(&d), &store, &me, &ts);
        assert!(m.linked.is_empty(), "{d:?}");
        assert_eq!(m.unmatched, vec!["phone", "linux-box"]);
        assert!(group_dial_addrs(&m.linked, "g1", 4211).is_empty());
    }
    // A link under another member is not this member's machine.
    let other = DeviceLinkStore {
        links: vec![wire(&seed(0x20), &seed(0x11), &seed(WALLET))],
        revocations: vec![],
    };
    let roster = [machine("b", "100.101.0.7", Some(addr_of(&seed(0x11))))];
    assert!(match_tailnet(&roster, &other, &me, &ts).linked.is_empty());
    // A link whose device signature does not verify gives no PeerId.
    let mut broken = linked_store(0x11);
    broken.links[0].device_sig = broken.links[0].member_sig.clone();
    assert!(match_tailnet(&roster, &broken, &me, &ts).linked.is_empty());
}

#[test]
fn multiaddrs_end_in_the_peer_id_from_the_device_link() {
    let store = linked_store(0x11);
    let roster = [machine("b", "100.101.0.7", Some(addr_of(&seed(0x11))))];
    let ts = tailnet(vec![peer("linux-box", &["100.101.0.7"])]);
    let m = match_tailnet(&roster, &store, &addr_of(&seed(MEMBER)), &ts);
    let port = group_port(4211, "g1");
    assert_eq!(
        group_dial_addrs(&m.linked, "g1", 4211),
        vec![format!("/ip4/100.101.0.7/tcp/{port}/p2p/{PEER_11}")]
    );
    // An ephemeral base port gives nothing to dial.
    assert!(group_dial_addrs(&m.linked, "g1", 0).is_empty());
}

#[test]
fn operator_bootstrap_env_still_wins() {
    assert!(autofill_applies(true, false, None));
    assert!(autofill_applies(true, false, Some("  ")));
    assert!(!autofill_applies(true, false, Some("/ip4/10.0.0.2/tcp/4211/p2p/x")));
    // Mesh off: nothing is dialed. Relays on: the group runs under its own PeerId.
    assert!(!autofill_applies(false, false, None));
    assert!(!autofill_applies(true, true, None));
}

// ---- L7-WP07 part d: what the daemon is asked to dial after a join --------------------------

#[test]
fn the_base_port_comes_from_the_mesh_listen_address() {
    assert_eq!(listen_port("/ip4/0.0.0.0/tcp/4211"), Some(4211));
    assert_eq!(listen_port(" /ip4/100.101.0.2/tcp/4300 "), Some(4300));
    assert_eq!(listen_port("/ip6/::/tcp/4211"), Some(4211));
    for bad in [
        "",
        "/ip4/0.0.0.0/udp/4211/quic-v1",
        "/ip4/0.0.0.0/tcp/4211/p2p/12D3KooW",
        "/ip4/not-an-ip/tcp/4211",
        "/dns4/host/tcp/4211",
        "/ip4/0.0.0.0/tcp/70000",
        "ip4/0.0.0.0/tcp/4211",
    ] {
        assert_eq!(listen_port(bad), None, "{bad}");
    }
}

#[test]
fn a_join_dials_only_the_members_linked_machines_on_the_tailnet() {
    let store = linked_store(0x11);
    let me = addr_of(&seed(MEMBER));
    let roster = [
        machine("b", "100.101.0.7", Some(addr_of(&seed(0x11)))),
        // Paired but not linked under this member: never dialed.
        machine("c", "100.101.0.8", Some(addr_of(&seed(0x22)))),
    ];
    let ts = tailnet(vec![
        peer("linux-box", &["100.101.0.7"]),
        peer("other", &["100.101.0.8"]),
        peer("phone", &["100.101.0.9"]),
    ]);
    let port = group_port(4211, "g1");
    assert_eq!(
        autofill_addrs(&roster, &store, &me, &ts, "g1", Some("/ip4/0.0.0.0/tcp/4211"), false, None),
        vec![format!("/ip4/100.101.0.7/tcp/{port}/p2p/{PEER_11}")]
    );
}

#[test]
fn a_join_dials_nothing_when_auto_fill_does_not_apply() {
    let store = linked_store(0x11);
    let me = addr_of(&seed(MEMBER));
    let roster = [machine("b", "100.101.0.7", Some(addr_of(&seed(0x11))))];
    let ts = tailnet(vec![peer("linux-box", &["100.101.0.7"])]);
    let listen = Some("/ip4/0.0.0.0/tcp/4211");
    let plan = |listen: Option<&str>, relays: bool, boot: Option<&str>| {
        autofill_addrs(&roster, &store, &me, &ts, "g1", listen, relays, boot)
    };
    assert!(!plan(listen, false, None).is_empty());
    // Mesh off, relays on, the operator's bootstrap list, or an ephemeral / non-TCP listen.
    assert!(plan(None, false, None).is_empty());
    assert!(plan(listen, true, None).is_empty());
    assert!(plan(listen, false, Some("/ip4/10.0.0.2/tcp/4211/p2p/x")).is_empty());
    assert!(plan(Some("/ip4/0.0.0.0/tcp/0"), false, None).is_empty());
    assert!(plan(Some("/ip4/0.0.0.0/udp/4211/quic-v1"), false, None).is_empty());
}
