// L7 section 3.1 / 3.5: `net_status` and `net://status-changed`. Written red-first: the builder
// and the watch step were seams with no behavior (every reading said "no link", nothing was ever
// emitted), so these failed, then brought green.

use super::*;

use std::cell::{Cell, RefCell};
use std::sync::atomic::AtomicBool;

use crate::cluster_mesh::{MeshSource, MeshStatus};
use crate::fleet_tailscale::{TailscaleReport, TailscaleVia, TsPeer, TsState};

const FIXTURE: &str = include_str!("fixtures/net_status_v1.json");

fn fixture_status() -> serde_json::Value {
    let v: serde_json::Value = serde_json::from_str(FIXTURE).expect("fixture parses");
    v["netStatus"].clone()
}

fn mesh_off() -> MeshStatus {
    MeshStatus {
        on: false,
        source: MeshSource::Off,
        signed_off: false,
        private_only: false,
        listen_addrs: Vec::new(),
        note: "The cross-machine mesh is off.".to_string(),
    }
}

fn mesh_on() -> MeshStatus {
    MeshStatus {
        on: true,
        source: MeshSource::Operator,
        signed_off: false,
        private_only: false,
        listen_addrs: vec!["/ip4/0.0.0.0/tcp/4001".to_string()],
        note: "The cross-machine mesh is on (an operator setting on this machine).".to_string(),
    }
}

fn ts(state: TsState, self_ips: &[&str]) -> TailscaleReport {
    TailscaleReport {
        state,
        version: Some("1.90.0".to_string()),
        self_host: Some("studio".to_string()),
        self_ips: self_ips.iter().map(|s| s.to_string()).collect(),
        peers: vec![TsPeer {
            host_name: "laptop".to_string(),
            os: "macOS".to_string(),
            ips: vec!["100.70.0.2".to_string()],
            online: true,
            dns_name: Some("laptop.tail1234.ts.net".to_string()),
            user_login: Some("member@example.com".to_string()),
        }],
    }
}

fn reading(tailscale: TailscaleReport, lan: Option<&str>, mesh: MeshStatus) -> NetReading {
    let via = if tailscale.state == TsState::NotInstalled {
        TailscaleVia::None
    } else {
        TailscaleVia::Localapi
    };
    NetReading {
        tailscale,
        via,
        lan: lan.map(|s| s.parse().expect("ip")),
        mesh,
        choice: None,
    }
}

#[test]
fn the_event_name_is_the_frozen_one() {
    assert_eq!(STATUS_EVENT, "net://status-changed");
}

#[test]
fn the_event_carries_no_network_data() {
    // Tauri delivers an event to every webview's any-target listeners, pop-outs included, so the
    // notice names changed fields only: no machine name, login or address.
    let s = build(reading(
        ts(TsState::Running, &["100.101.102.103"]),
        Some("192.168.1.20"),
        mesh_on(),
    ));
    let mut last = None;
    let sent = RefCell::new(None);
    assert!(watch_step(&mut last, s, |n| *sent.borrow_mut() =
        Some(serde_json::to_value(n).expect("serializes"))));
    let v = sent.into_inner().expect("emitted");
    assert_eq!(v.as_object().expect("object").len(), 1);
    for name in v["changed"].as_array().expect("list") {
        assert!(FIELDS.contains(&name.as_str().expect("a string")), "{name}");
    }
    let text = v.to_string();
    for needle in ["laptop", "member@example.com", "studio", "100.", "192.168", "ts.net"] {
        assert!(!text.contains(needle), "{needle} in {text}");
    }
}

#[test]
fn the_full_reading_is_main_window_only() {
    // `net_status` is in the L7 ACL, which only the main window's capability holds.
    assert_eq!(STATUS_EVENT_WINDOW, "main");
    let cap: serde_json::Value =
        serde_json::from_str(include_str!("../../capabilities/default.json")).expect("json");
    assert_eq!(cap["windows"], serde_json::json!(["main"]));
    assert!(cap["permissions"]
        .as_array()
        .expect("list")
        .iter()
        .any(|p| p == "l7-commands"));
    let acl = include_str!("../../permissions/l7-commands.toml");
    assert!(acl.contains("\"net_status\""));
    let popout: serde_json::Value =
        serde_json::from_str(include_str!("../../capabilities/popout.json")).expect("json");
    let perms = popout["permissions"].as_array().expect("list");
    assert!(!perms.iter().any(|p| p == "l7-commands"));
}

#[test]
fn the_field_names_are_the_wire_names() {
    let s = build(reading(TailscaleReport::not_installed(), None, mesh_off()));
    let v = serde_json::to_value(&s).expect("serializes");
    let mut wire: Vec<&str> = v
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    let mut fields = FIELDS.to_vec();
    wire.sort();
    fields.sort();
    assert_eq!(wire, fields);
}

#[test]
fn a_machine_with_nothing_set_up_reads_as_the_fixture() {
    let s = build(reading(TailscaleReport::not_installed(), None, mesh_off()));
    assert_eq!(
        serde_json::to_value(&s).expect("serializes"),
        fixture_status()
    );
}

#[test]
fn the_wire_names_are_the_ts_net_status_fields() {
    let s = build(reading(
        ts(TsState::Running, &["100.101.102.103"]),
        Some("192.168.1.20"),
        mesh_on(),
    ));
    let v = serde_json::to_value(&s).expect("serializes");
    let mut got: Vec<String> = v.as_object().expect("object").keys().cloned().collect();
    let mut want: Vec<String> = fixture_status()
        .as_object()
        .expect("object")
        .keys()
        .cloned()
        .collect();
    got.sort();
    want.sort();
    assert_eq!(got, want);
    assert_eq!(v["tailscaleVia"], "localapi");
    assert_eq!(v["warp"]["present"], false);
}

#[test]
fn a_running_tailnet_is_the_link_and_its_address_is_private() {
    let s = build(reading(
        ts(TsState::Running, &["100.101.102.103", "fd7a:115c:a1e0::9"]),
        Some("192.168.1.20"),
        mesh_off(),
    ));
    assert_eq!(s.link, LinkKind::TailnetOwn);
    // The LAN address first, then the tailnet IPv4 (the same order a pairing link offers them).
    assert_eq!(s.private_addrs, vec!["192.168.1.20", "100.101.102.103"]);
    assert!(s.note.contains("tailnet"), "{}", s.note);
    // The peers travel unchanged, MagicDNS names included.
    assert_eq!(
        s.tailscale.peers[0].dns_name.as_deref(),
        Some("laptop.tail1234.ts.net")
    );
}

#[test]
fn a_tailnet_that_is_not_running_is_not_the_link() {
    for state in [
        TsState::NeedsLogin,
        TsState::Stopped,
        TsState::Starting,
        TsState::NotRunning,
    ] {
        let s = build(reading(
            ts(state, &["100.101.102.103"]),
            Some("10.0.0.7"),
            mesh_off(),
        ));
        assert_eq!(s.link, LinkKind::Lan, "{state:?}");
        assert_eq!(s.private_addrs, vec!["10.0.0.7"], "{state:?}");
    }
}

#[test]
fn a_cgnat_lan_address_without_tailscale_is_a_lan_link_not_a_tailnet() {
    let s = build(reading(
        TailscaleReport::not_installed(),
        Some("100.70.0.4"),
        mesh_off(),
    ));
    // CGNAT outside WARP's range (100.96.0.0/12 is WARP: see the WARP tests) and not Tailscale's.
    assert_eq!(s.link, LinkKind::Lan);
    assert_eq!(s.private_addrs, vec!["100.70.0.4"]);
}

#[test]
fn a_warp_address_on_the_primary_route_is_the_warp_link() {
    let s = build(reading(
        TailscaleReport::not_installed(),
        Some("100.100.12.7"),
        mesh_on(),
    ));
    assert_eq!(s.link, LinkKind::Warp);
    assert_eq!(
        s.warp,
        WarpView {
            present: true,
            ips: vec!["100.100.12.7".to_string()],
            client: None,
        }
    );
    assert!(s.note.contains("WARP"), "{}", s.note);
    // Still never post-quantum.
    assert_eq!(s.mesh_link_security, LinkSecurity::ClassicalE2e);
}

#[test]
fn a_tailscale_address_in_the_warp_range_is_tailnet_not_warp() {
    let s = build(reading(
        ts(TsState::Running, &["100.101.102.103"]),
        Some("192.168.1.20"),
        mesh_off(),
    ));
    assert_eq!(s.link, LinkKind::TailnetOwn);
    assert!(!s.warp.present);
    // Tailscale stopped: its address is still Tailscale's, never reported as WARP.
    let s = build(reading(
        ts(TsState::Stopped, &["100.101.102.103"]),
        Some("100.101.102.103"),
        mesh_off(),
    ));
    assert!(!s.warp.present);
    assert_eq!(s.link, LinkKind::Lan);
}

#[test]
fn a_public_or_loopback_address_is_never_private_and_gives_no_link() {
    for lan in ["203.0.113.5", "8.8.8.8", "127.0.0.1", "169.254.169.254"] {
        let s = build(reading(TailscaleReport::not_installed(), Some(lan), mesh_off()));
        assert!(s.private_addrs.is_empty(), "{lan}");
        assert_eq!(s.link, LinkKind::None, "{lan}");
        assert_eq!(s.note, "No private link is set up on this machine.");
    }
}

#[test]
fn the_members_choice_is_the_link_and_the_note_says_when_it_is_not_up() {
    // Chosen and up.
    let mut r = reading(ts(TsState::Running, &["100.101.102.103"]), Some("192.168.1.20"), mesh_on());
    r.choice = Some(LinkKind::TailnetOwn);
    let s = build(r);
    assert_eq!(s.link, LinkKind::TailnetOwn);
    assert!(s.note.contains("tailnet"), "{}", s.note);
    // Chosen, not up: the choice is reported, the note says why, the mesh follows what is up.
    let mut r = reading(ts(TsState::NeedsLogin, &[]), Some("192.168.1.20"), mesh_on());
    r.choice = Some(LinkKind::TailnetOwn);
    let s = build(r);
    assert_eq!(s.link, LinkKind::TailnetOwn);
    assert_eq!(
        s.note,
        "You chose your own Tailscale, but it is not up yet. Tailscale is not running or not \
         signed in on this machine."
    );
    assert_eq!(s.private_addrs, vec!["192.168.1.20"]);
    assert_eq!(s.mesh_link_security, LinkSecurity::ClassicalE2e);
    // Chosen WARP with no WARP address.
    let mut r = reading(TailscaleReport::not_installed(), None, mesh_on());
    r.choice = Some(LinkKind::Warp);
    let s = build(r);
    assert_eq!(s.link, LinkKind::Warp);
    assert!(s.note.contains("No WARP address"), "{}", s.note);
    assert_eq!(s.mesh_link_security, LinkSecurity::None);
}

#[test]
fn the_pairing_port_is_the_documented_one() {
    let s = build(reading(TailscaleReport::not_installed(), None, mesh_off()));
    assert_eq!(s.pairing_port, crate::fleet::PAIRING_PORT);
    assert_eq!(s.pairing_port, 4210);
}

#[test]
fn the_mesh_link_security_is_never_post_quantum_without_the_pq_layer() {
    // Mesh off: nothing runs over a link.
    let off = build(reading(
        ts(TsState::Running, &["100.101.102.103"]),
        Some("192.168.1.20"),
        mesh_off(),
    ));
    assert_eq!(off.mesh_link_security, LinkSecurity::None);
    // Mesh on over a private link: Noise end to end, classical only (no PQ session is reported).
    let on = build(reading(
        ts(TsState::Running, &["100.101.102.103"]),
        Some("192.168.1.20"),
        mesh_on(),
    ));
    assert_eq!(on.mesh_link_security, LinkSecurity::ClassicalE2e);
    let lan = build(reading(
        TailscaleReport::not_installed(),
        Some("192.168.1.20"),
        mesh_on(),
    ));
    assert_eq!(lan.mesh_link_security, LinkSecurity::ClassicalE2e);
    // Mesh on with no private link at all.
    let none = build(reading(TailscaleReport::not_installed(), None, mesh_on()));
    assert_eq!(none.mesh_link_security, LinkSecurity::None);
    for s in [off, on, lan, none] {
        assert_ne!(s.mesh_link_security, LinkSecurity::PqHybridE2e);
    }
}

#[test]
fn the_mesh_status_travels_unchanged() {
    let s = build(reading(TailscaleReport::not_installed(), None, mesh_on()));
    assert_eq!(s.mesh, mesh_on());
}

#[test]
fn the_first_reading_is_emitted() {
    let mut last = None;
    let emitted = RefCell::new(Vec::new());
    let s = build(reading(TailscaleReport::not_installed(), None, mesh_off()));
    assert!(watch_step(&mut last, s.clone(), |n| emitted
        .borrow_mut()
        .push(n.clone())));
    assert_eq!(
        emitted.borrow().as_slice(),
        &[StatusNotice {
            changed: FIELDS.to_vec()
        }]
    );
    assert_eq!(last, Some(s));
}

#[test]
fn an_unchanged_reading_is_not_emitted_again() {
    let s = build(reading(TailscaleReport::not_installed(), Some("10.0.0.7"), mesh_off()));
    let mut last = Some(s.clone());
    let n = Cell::new(0);
    assert!(!watch_step(&mut last, s, |_| n.set(n.get() + 1)));
    assert_eq!(n.get(), 0);
}

#[test]
fn a_network_that_comes_up_names_private_addrs() {
    let before = build(reading(
        TailscaleReport::not_installed(),
        Some("10.0.0.7"),
        mesh_off(),
    ));
    let after = build(reading(
        ts(TsState::Running, &["100.101.102.103"]),
        Some("10.0.0.7"),
        mesh_off(),
    ));
    let mut last = Some(before);
    let emitted = RefCell::new(Vec::new());
    assert!(watch_step(&mut last, after, |n| emitted
        .borrow_mut()
        .push(n.clone())));
    let got = emitted.borrow();
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].changed,
        vec!["link", "tailscale", "tailscaleVia", "privateAddrs", "note"]
    );
    // The reading remembered has the new address.
    let kept = last.expect("kept");
    assert_eq!(kept.private_addrs, vec!["10.0.0.7", "100.101.102.103"]);
    assert_eq!(kept.link, LinkKind::TailnetOwn);
}

#[test]
fn a_mesh_change_alone_names_only_the_mesh() {
    let before = build(reading(TailscaleReport::not_installed(), None, mesh_off()));
    let after = build(reading(TailscaleReport::not_installed(), None, mesh_on()));
    let mut last = Some(before);
    let emitted = RefCell::new(Vec::new());
    assert!(watch_step(&mut last, after, |n| emitted
        .borrow_mut()
        .push(n.clone())));
    assert_eq!(emitted.borrow()[0].changed, vec!["mesh"]);
}

#[test]
fn a_peer_coming_online_names_only_tailscale() {
    let before = build(reading(
        ts(TsState::Running, &["100.101.102.103"]),
        Some("10.0.0.7"),
        mesh_off(),
    ));
    let mut peer_off = ts(TsState::Running, &["100.101.102.103"]);
    peer_off.peers[0].online = false;
    let after = build(reading(peer_off, Some("10.0.0.7"), mesh_off()));
    assert_eq!(changed_fields(Some(&before), &after), vec!["tailscale"]);
    assert!(changed_fields(Some(&after), &after).is_empty());
}

#[test]
fn the_watch_reads_until_stopped_and_waits_between_readings() {
    let stop = AtomicBool::new(false);
    let reads = Cell::new(0u32);
    let waits = Cell::new(0u32);
    let emitted = Cell::new(0u32);
    run_watch(
        &stop,
        || {
            reads.set(reads.get() + 1);
            // The LAN address changes on the second reading, then stays.
            let lan = if reads.get() == 1 { "10.0.0.7" } else { "10.0.0.8" };
            Some(build(reading(TailscaleReport::not_installed(), Some(lan), mesh_off())))
        },
        |_| emitted.set(emitted.get() + 1),
        |d| {
            assert_eq!(d, WATCH_INTERVAL);
            waits.set(waits.get() + 1);
            if waits.get() == 3 {
                stop.store(true, Ordering::SeqCst);
            }
        },
    );
    assert_eq!(reads.get(), 3);
    assert_eq!(waits.get(), 3);
    // First reading, then the change; the third reading equals the second.
    assert_eq!(emitted.get(), 2);
}

#[test]
fn a_failed_reading_is_skipped_and_the_watch_goes_on() {
    let stop = AtomicBool::new(false);
    let reads = Cell::new(0u32);
    let emitted = RefCell::new(Vec::new());
    run_watch(
        &stop,
        || {
            reads.set(reads.get() + 1);
            match reads.get() {
                1 => Some(build(reading(TailscaleReport::not_installed(), Some("10.0.0.7"), mesh_off()))),
                2 => None,
                _ => Some(build(reading(TailscaleReport::not_installed(), Some("10.0.0.7"), mesh_off()))),
            }
        },
        |n: &StatusNotice| emitted.borrow_mut().push(n.clone()),
        |_| {
            if reads.get() == 3 {
                stop.store(true, Ordering::SeqCst);
            }
        },
    );
    assert_eq!(reads.get(), 3);
    // Only the first reading is emitted: the failure emits nothing, and the third equals the first.
    assert_eq!(emitted.borrow().len(), 1);
}

#[test]
fn a_stopped_watch_reads_nothing() {
    let stop = AtomicBool::new(true);
    let reads = Cell::new(0u32);
    run_watch(
        &stop,
        || {
            reads.set(reads.get() + 1);
            Some(build(reading(TailscaleReport::not_installed(), None, mesh_off())))
        },
        |_: &StatusNotice| panic!("nothing is emitted after stop"),
        |_| panic!("no wait after stop"),
    );
    assert_eq!(reads.get(), 0);
}

#[test]
fn the_watch_interval_bounds_cli_runs() {
    // The CLI fallback starts a process per reading; at most one every 15 s or slower.
    assert!(WATCH_INTERVAL >= std::time::Duration::from_secs(15));
}

// ---- L7-WP17 part c: the WARP client's own answer -------------------------------------------

#[test]
fn the_warp_client_is_asked_only_when_warp_is_up_or_chosen() {
    use crate::fleet::net::warp_cli::WarpClient;
    // Not on WARP and not chosen: warp-cli never runs.
    let lan = build(reading(ts(TsState::NotInstalled, &[]), Some("192.168.1.20"), mesh_on()));
    let s = with_warp_client(lan, || panic!("warp-cli ran on a machine that does not use WARP"));
    assert_eq!(s.warp.client, None);
    // A WARP address is up: asked.
    let up = build(reading(ts(TsState::NotInstalled, &[]), Some("100.100.12.7"), mesh_on()));
    assert!(up.warp.present);
    assert_eq!(
        with_warp_client(up, || WarpClient::Connected).warp.client,
        Some(WarpClient::Connected)
    );
    // WARP chosen but not up: asked, so the member sees why (for example setup is not finished).
    let mut chosen = reading(ts(TsState::NotInstalled, &[]), Some("192.168.1.20"), mesh_on());
    chosen.choice = Some(LinkKind::Warp);
    let s = with_warp_client(build(chosen), || WarpClient::NeedsSetup);
    assert_eq!(s.warp.client, Some(WarpClient::NeedsSetup));
}

#[test]
fn the_warp_clients_answer_is_on_the_wire_only_when_asked() {
    use crate::fleet::net::warp_cli::WarpClient;
    let lan = build(reading(ts(TsState::NotInstalled, &[]), Some("192.168.1.20"), mesh_on()));
    let v = serde_json::to_value(&lan).unwrap();
    assert!(v["warp"].get("client").is_none(), "{v}");
    let up = build(reading(ts(TsState::NotInstalled, &[]), Some("100.100.12.7"), mesh_on()));
    let v = serde_json::to_value(with_warp_client(up, || WarpClient::NotRunning)).unwrap();
    assert_eq!(v["warp"]["client"], serde_json::json!("notRunning"));
}

#[test]
fn an_unread_tailscale_never_turns_its_address_into_warp() {
    // Review #1162: Tailscale draws from all of 100.64.0.0/10, so with Tailscale installed but not
    // read (Unknown, Starting: no self addresses yet) an address in WARP's range may be its own.
    for state in [TsState::Unknown, TsState::Starting] {
        let s = build(reading(ts(state, &[]), Some("100.101.0.9"), mesh_on()));
        assert!(!s.warp.present, "{state:?}");
        assert_ne!(s.link, LinkKind::Warp, "{state:?}");
        assert!(!s.note.contains("WARP"), "{state:?}: {}", s.note);
    }
    // Not installed: nothing else can own it, so it is WARP.
    let s = build(reading(TailscaleReport::not_installed(), Some("100.101.0.9"), mesh_on()));
    assert!(s.warp.present);
}

#[test]
fn a_chosen_link_that_is_up_is_never_called_down_when_another_is_better() {
    // Review #1164: LAN chosen, Tailscale also running. The LAN address is up.
    let mut r = reading(ts(TsState::Running, &["100.101.102.103"]), Some("192.168.1.20"), mesh_on());
    r.choice = Some(LinkKind::Lan);
    let s = build(r);
    assert_eq!(s.link, LinkKind::Lan);
    assert!(!s.note.contains("not up"), "{}", s.note);
    assert!(s.note.contains("local network"), "{}", s.note);
    // WARP chosen, Tailscale running and a WARP address present.
    let mut r = reading(ts(TsState::Running, &["100.70.0.2"]), Some("100.100.12.7"), mesh_on());
    r.choice = Some(LinkKind::Warp);
    let s = build(r);
    assert!(s.warp.present);
    assert_eq!(s.link, LinkKind::Warp);
    assert!(!s.note.contains("not up"), "{}", s.note);
    assert!(s.note.contains("WARP"), "{}", s.note);
    // The mesh still follows the best link up.
    assert_eq!(s.mesh_link_security, LinkSecurity::ClassicalE2e);
}
