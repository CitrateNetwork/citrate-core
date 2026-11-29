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
        note: "The cross-machine mesh is off.".to_string(),
    }
}

fn mesh_on() -> MeshStatus {
    MeshStatus {
        on: true,
        source: MeshSource::Operator,
        signed_off: false,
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
    }
}

#[test]
fn the_event_name_is_the_frozen_one() {
    assert_eq!(STATUS_EVENT, "net://status-changed");
}

#[test]
fn the_event_goes_to_the_main_window_only() {
    // The main window is the only one holding the L7 commands; pop-outs may listen to events, so
    // the status (tailnet machine names, owner logins) is sent to the main window by label.
    assert_eq!(STATUS_EVENT_WINDOW, "main");
    let cap: serde_json::Value =
        serde_json::from_str(include_str!("../../capabilities/default.json")).expect("json");
    assert_eq!(cap["windows"], serde_json::json!(["main"]));
    assert!(cap["permissions"]
        .as_array()
        .expect("list")
        .iter()
        .any(|p| p == "l7-commands"));
    let popout: serde_json::Value =
        serde_json::from_str(include_str!("../../capabilities/popout.json")).expect("json");
    let windows = popout["windows"].as_array().expect("list");
    assert!(!windows.iter().any(|w| w == STATUS_EVENT_WINDOW));
    let src = include_str!("status.rs");
    assert!(!src.contains(&[".emit(", "STATUS_EVENT"].concat()));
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
        Some("100.96.0.4"),
        mesh_off(),
    ));
    assert_eq!(s.link, LinkKind::Lan);
    assert_eq!(s.private_addrs, vec!["100.96.0.4"]);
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
    assert!(watch_step(&mut last, s.clone(), |x| emitted
        .borrow_mut()
        .push(x.clone())));
    assert_eq!(emitted.borrow().as_slice(), std::slice::from_ref(&s));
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
fn a_network_that_comes_up_is_emitted_with_its_address() {
    let before = build(reading(TailscaleReport::not_installed(), Some("10.0.0.7"), mesh_off()));
    let after = build(reading(
        ts(TsState::Running, &["100.101.102.103"]),
        Some("10.0.0.7"),
        mesh_off(),
    ));
    let mut last = Some(before);
    let emitted = RefCell::new(Vec::new());
    assert!(watch_step(&mut last, after, |x| emitted
        .borrow_mut()
        .push(x.clone())));
    let got = emitted.borrow();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].private_addrs, vec!["10.0.0.7", "100.101.102.103"]);
    assert_eq!(got[0].link, LinkKind::TailnetOwn);
}

#[test]
fn a_mesh_change_alone_is_emitted() {
    let before = build(reading(TailscaleReport::not_installed(), None, mesh_off()));
    let after = build(reading(TailscaleReport::not_installed(), None, mesh_on()));
    let mut last = Some(before);
    let n = Cell::new(0);
    assert!(watch_step(&mut last, after, |_| n.set(n.get() + 1)));
    assert_eq!(n.get(), 1);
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
            build(reading(TailscaleReport::not_installed(), Some(lan), mesh_off()))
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
fn a_stopped_watch_reads_nothing() {
    let stop = AtomicBool::new(true);
    let reads = Cell::new(0u32);
    run_watch(
        &stop,
        || {
            reads.set(reads.get() + 1);
            build(reading(TailscaleReport::not_installed(), None, mesh_off()))
        },
        |_| panic!("nothing is emitted after stop"),
        |_| panic!("no wait after stop"),
    );
    assert_eq!(reads.get(), 0);
}

#[test]
fn the_watch_interval_bounds_cli_runs() {
    // The CLI fallback starts a process per reading; at most one every 15 s or slower.
    assert!(WATCH_INTERVAL >= std::time::Duration::from_secs(15));
}
