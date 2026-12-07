// HUP-S8.2 — fleet wizard backend: roles, roster file, and pairing end to end over loopback TCP.
// Written red-first, then brought green.

use super::*;
use crate::fleet_pairing::{PairError, PairIssuer, PAIR_TTL_SECS};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn tmpdir(tag: &str) -> std::path::PathBuf {
    use rand::RngCore;
    let mut r = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut r);
    let d = std::env::temp_dir().join(format!("n4-fleet-test-{tag}-{}", hex::encode(r)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn me(id: &str, label: &str, tier: Option<&str>) -> DeviceSelf {
    DeviceSelf {
        device_id: id.into(),
        label: label.into(),
        tier: tier.map(str::to_string),
        link_code: None,
    }
}

// ---- roles ----------------------------------------------------------------------------------

#[test]
fn roles_follow_the_tier() {
    assert_eq!(role_for(Some("T0")), "light");
    assert_eq!(role_for(Some("T1")), "worker");
    assert_eq!(role_for(Some("T2")), "heavy");
    assert_eq!(role_for(None), "unknown");
    assert_eq!(role_for(Some("T7")), "unknown");
}

// ---- roster file ----------------------------------------------------------------------------

#[test]
fn a_missing_roster_starts_fresh_with_a_device_id() {
    let d = tmpdir("fresh");
    let r = load_roster(&d.join(ROSTER_FILE)).unwrap();
    assert_eq!(r.device_id.len(), 32);
    assert!(r.devices.is_empty());
    // Not written until something is saved.
    assert!(!d.join(ROSTER_FILE).exists());
}

#[test]
fn the_roster_round_trips_and_upserts_by_id() {
    let d = tmpdir("rt");
    let p = d.join(ROSTER_FILE);
    let mut r = load_roster(&p).unwrap();
    let dev = FleetDevice {
        id: "b".repeat(32),
        label: "Linux box".into(),
        tier: Some("T1".into()),
        role: "worker".into(),
        addr: Some("192.168.1.30".into()),
        paired_at: 10,
        via: PairVia::Issued,
        device_link: None,
        code: None,
        device_address: None,
    };
    upsert(&mut r, dev.clone());
    upsert(
        &mut r,
        FleetDevice {
            label: "Renamed".into(),
            paired_at: 11,
            ..dev.clone()
        },
    );
    save_roster(&p, &r).unwrap();
    let back = load_roster(&p).unwrap();
    assert_eq!(back.device_id, r.device_id);
    assert_eq!(back.devices.len(), 1);
    assert_eq!(back.devices[0].label, "Renamed");
}

#[test]
fn a_corrupt_roster_is_reported_not_overwritten() {
    let d = tmpdir("corrupt");
    let p = d.join(ROSTER_FILE);
    std::fs::write(&p, b"{not json").unwrap();
    assert!(load_roster(&p).is_err());
    assert_eq!(std::fs::read(&p).unwrap(), b"{not json");
}

#[test]
fn the_roster_is_capped() {
    let mut r = RosterFile::fresh();
    for i in 0..(MAX_DEVICES + 5) {
        upsert(
            &mut r,
            FleetDevice {
                id: format!("{i:032x}"),
                label: format!("d{i}"),
                tier: None,
                role: "unknown".into(),
                addr: None,
                paired_at: i as u64,
                via: PairVia::Joined,
                device_link: None,
                code: None,
                device_address: None,
            },
        );
    }
    assert_eq!(r.devices.len(), MAX_DEVICES);
}

// ---- join request validation ----------------------------------------------------------------

#[test]
fn join_requests_are_validated() {
    let ok = JoinRequest {
        v: PAIR_PROTOCOL,
        link: "citrate://pair?c=x&s=y".into(),
        device_id: "a".repeat(32),
        label: "Laptop".into(),
        tier: Some("T0".into()),
        device_link: None,
    };
    assert!(ok.valid());
    // A device link code rides along, bounded like a pasted code.
    assert!(JoinRequest {
        device_link: Some("{}".into()),
        ..ok.clone()
    }
    .valid());
    assert!(!JoinRequest {
        device_link: Some("x".repeat(4097)),
        ..ok.clone()
    }
    .valid());
    // L7-WP12: v1 (pairing in the clear) is no longer a valid request; only v2, inside the session.
    assert!(!JoinRequest { v: 1, ..ok.clone() }.valid());
    assert!(!JoinRequest { v: 3, ..ok.clone() }.valid());
    assert!(!JoinRequest {
        device_id: "zz".into(),
        ..ok.clone()
    }
    .valid());
    assert!(!JoinRequest {
        label: "".into(),
        ..ok.clone()
    }
    .valid());
    assert!(!JoinRequest {
        tier: Some("T5".into()),
        ..ok.clone()
    }
    .valid());
}

// ---- pairing end to end (loopback TCP) ------------------------------------------------------

/// The tests run both machines on this one: loopback hints are allowed here. Production
/// `join_link` never connects to a loopback hint (see `hint_ip_allowed`).
fn join_local(link: &str, me: &DeviceSelf, now: u64) -> Result<JoinOutcome, JoinError> {
    join_link_with(link, me, now, &|ip: std::net::IpAddr| {
        ip.is_loopback() || hint_ip_allowed(ip)
    })
}

struct Rig {
    issuer: Arc<Mutex<PairIssuer>>,
    port: u16,
    roster: std::path::PathBuf,
    now: u64,
}

fn rig(tag: &str) -> Rig {
    rig_on(tag, std::net::TcpListener::bind("127.0.0.1:0").unwrap())
}

/// A pairing server on a listener the test chose (LQ-WP13: one on a given port).
fn rig_on(tag: &str, listener: std::net::TcpListener) -> Rig {
    let d = tmpdir(tag);
    let roster = d.join(ROSTER_FILE);
    let issuer = Arc::new(Mutex::new(PairIssuer::from_seed([5u8; 32])));
    let ctx = Arc::new(PairCtx {
        issuer: issuer.clone(),
        roster_path: roster.clone(),
        me: Mutex::new(me(&"c".repeat(32), "Studio", Some("T2"))),
        link_hook: None,
    });
    let port = listener.local_addr().unwrap().port();
    let now = now_secs();
    // Keep the token alive for the whole test by issuing before the server starts.
    std::thread::spawn(move || serve_pairing(listener, ctx, |_| false));
    Rig {
        issuer,
        port,
        roster,
        now,
    }
}

fn link_for(r: &Rig) -> String {
    let hint = format!("127.0.0.1:{}", r.port);
    r.issuer
        .lock()
        .unwrap()
        .issue("Studio", Some("T2"), vec![hint], r.now)
        .unwrap()
        .1
}

#[test]
fn a_device_pairs_once_and_both_rosters_record_it() {
    let r = rig("e2e");
    let link = link_for(&r);
    let joiner = me(&"d".repeat(32), "Linux box", Some("T1"));
    let got = join_local(&link, &joiner, r.now).unwrap();
    // The joiner learns the issuer.
    assert_eq!(got.device.id, "c".repeat(32));
    assert_eq!(got.device.label, "Studio");
    assert_eq!(got.device.tier.as_deref(), Some("T2"));
    assert_eq!(got.device.role, "heavy");
    assert_eq!(got.device.via, PairVia::Joined);
    assert_eq!(got.device.addr.as_deref(), Some("127.0.0.1"));
    // The issuer recorded the joiner, with the tier and role it reported.
    let roster = load_roster(&r.roster).unwrap();
    assert_eq!(roster.devices.len(), 1);
    let d = &roster.devices[0];
    assert_eq!(d.id, "d".repeat(32));
    assert_eq!(d.label, "Linux box");
    assert_eq!(d.role, "worker");
    assert_eq!(d.via, PairVia::Issued);
    assert_eq!(d.addr.as_deref(), Some("127.0.0.1"));
    // Single use over the wire too.
    let again = join_local(&link, &me(&"e".repeat(32), "Other", None), r.now);
    assert_eq!(
        again.err(),
        Some(JoinError::Refused(PairError::AlreadyUsed))
    );
    assert_eq!(load_roster(&r.roster).unwrap().devices.len(), 1);
}

#[test]
fn an_expired_link_is_refused_before_any_connection() {
    let r = rig("exp");
    let link = link_for(&r);
    let joiner = me(&"d".repeat(32), "Linux box", Some("T1"));
    assert_eq!(
        join_local(&link, &joiner, r.now + PAIR_TTL_SECS).err(),
        Some(JoinError::Link(PairError::Expired))
    );
}

#[test]
fn a_device_cannot_pair_with_itself() {
    let r = rig("self");
    let link = link_for(&r);
    let same = me(&"c".repeat(32), "Studio again", Some("T2"));
    assert_eq!(
        join_local(&link, &same, r.now).err(),
        Some(JoinError::Refused(PairError::SameDevice))
    );
}

/// Addresses no test can ever serve (LQ-WP13, #769): TEST-NET-1 (RFC 5737, never routed to a
/// listener; the join's connect timeout or an unreachable-network error ends it) and loopback port 1
/// (below the ephemeral range, so no `bind(":0")` in a parallel test can take it).
fn never_served() -> Vec<String> {
    vec!["192.0.2.1:9".to_string(), "127.0.0.1:1".to_string()]
}

/// [`join_link_with`] with every address allowed, so a TEST-NET hint is tried.
fn join_any(link: &str, me: &DeviceSelf, now: u64) -> Result<JoinOutcome, JoinError> {
    join_link_with(link, me, now, &|_| true)
}

#[test]
fn an_unreachable_issuer_is_reported_as_unreachable() {
    let mut iss = PairIssuer::from_seed([6u8; 32]);
    let now = now_secs();
    let (_c, link) = iss.issue("Studio", None, never_served(), now).unwrap();
    let res = join_any(&link, &me(&"d".repeat(32), "Linux box", None), now);
    match res {
        Err(JoinError::Unreachable(tried)) => assert_eq!(tried, never_served()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_unreachable_issuer_is_reported_even_when_every_free_port_is_served() {
    // #769: the old test freed an ephemeral port and expected it to stay dead. Here another
    // pairing server takes that port first, as a parallel test did in run 45079020320.
    let freed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let Ok(taken) = std::net::TcpListener::bind(("127.0.0.1", freed)) else {
        return; // the kernel handed the port elsewhere already; the race cannot be staged
    };
    let _other = rig_on("port-race", taken);
    let mut iss = PairIssuer::from_seed([6u8; 32]);
    let now = now_secs();
    let joiner = me(&"d".repeat(32), "Linux box", None);
    // The old address is answered by the other server, so the old test saw an answer, not
    // Unreachable. Under L7-WP12 (#1287) that server could not sign this link's session (the join
    // stopped at NotAuthentic); since L7-WP12b (#1331) it answers the hello itself: it holds no open
    // link with this nonce, so it refuses before any session starts. Either way nothing secret
    // leaves the joiner (the hello carries only the nonce and an ephemeral KEM key).
    let (_c, old) = iss.issue("Studio", None, vec![format!("127.0.0.1:{freed}")], now).unwrap();
    assert!(matches!(
        join_local(&old, &joiner, now),
        Err(JoinError::Refused(PairError::UnknownToken))
    ));
    // Addresses that can never be served stay unreachable whatever else is listening.
    let (_c, link) = iss.issue("Studio", None, never_served(), now).unwrap();
    match join_any(&link, &joiner, now) {
        Err(JoinError::Unreachable(tried)) => assert_eq!(tried, never_served()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn junk_on_the_pairing_port_is_answered_with_an_error_and_changes_nothing() {
    use std::io::{BufRead, BufReader, Write};
    let r = rig("junk");
    let _link = link_for(&r);
    let mut s = std::net::TcpStream::connect(("127.0.0.1", r.port)).unwrap();
    s.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).unwrap();
    let reply: JoinReply = serde_json::from_str(line.trim()).unwrap();
    assert!(!reply.ok);
    assert_eq!(reply.error, Some(PairError::Malformed));
    assert_eq!(r.issuer.lock().unwrap().outstanding(r.now), 1);
    assert!(!r.roster.exists());
}

#[test]
fn the_server_stops_when_told() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let ctx = Arc::new(PairCtx {
        issuer: Arc::new(Mutex::new(PairIssuer::from_seed([1u8; 32]))),
        roster_path: tmpdir("stop").join(ROSTER_FILE),
        me: Mutex::new(me(&"c".repeat(32), "Studio", None)),
        link_hook: None,
    });
    let h = std::thread::spawn(move || serve_pairing(listener, ctx, |_| true));
    assert!(h.join().is_ok());
}

// ---- hints ----------------------------------------------------------------------------------

#[test]
fn hints_dedupe_and_cap() {
    // L7-WP03: the candidates are collected first, then each bound address becomes a hint.
    let ips = candidate_ips(
        Some("192.168.1.20".parse().unwrap()),
        &[
            "100.64.1.10".into(),
            "100.64.1.10".into(),
            "not-an-ip".into(),
        ],
    );
    let bound: Vec<SocketAddr> = ips.iter().map(|ip| SocketAddr::new(*ip, 41234)).collect();
    let h = build_hints(&bound);
    assert_eq!(h, vec!["192.168.1.20:41234", "100.64.1.10:41234"]);
    assert!(build_hints(&[]).is_empty());
    assert!(candidate_ips(None, &[]).is_empty());
    let many: Vec<SocketAddr> = (1..=20)
        .map(|i| SocketAddr::new(std::net::Ipv4Addr::new(10, 0, 0, i).into(), 4210))
        .collect();
    assert_eq!(build_hints(&many).len(), crate::fleet_pairing::MAX_HINTS);
}

// ---- L7-WP03: the fixed pairing port on private addresses ----------------------------------
// Written red-first: PAIRING_PORT, bind_pairing_listeners and the per-address hints were absent.
// The tests bind loopback with a port picked for the test, never 4210 itself, so they cannot
// collide with a real Citrate Core or with each other.

/// A TCP port that was free a moment ago on loopback.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn the_pairing_listener_prefers_the_fixed_port() {
    assert_eq!(PAIRING_PORT, 4210);
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let port = free_port();
    let b = bind_pairing_listeners(&[lo], port).unwrap();
    assert_eq!(b.addrs, vec![SocketAddr::new(lo, port)]);
    assert!(!b.fallback);
    assert_eq!(b.listeners.len(), 1);
}

#[test]
fn a_bound_pairing_listener_is_already_nonblocking() {
    // L7-WP03e (Codex review of #1025): a listener is configured when it is bound, before its
    // address can be offered in a link, so a socket that cannot be configured is never offered.
    // Before, the worker thread set it nonblocking after a 300 ms grace and dropped it on failure,
    // while a link could already carry its address.
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let b = bind_pairing_listeners(&[lo], 0).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let l = b.listeners.into_iter().next().unwrap();
    std::thread::spawn(move || {
        let _ = tx.send(l.accept().map(|_| ()).map_err(|e| e.kind()));
    });
    let got = rx.recv_timeout(std::time::Duration::from_secs(2));
    assert_eq!(got, Ok(Err(std::io::ErrorKind::WouldBlock)), "accept must not block");
}

#[test]
fn a_taken_fixed_port_falls_back_and_is_reported() {
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let held = std::net::TcpListener::bind((lo, 0)).unwrap();
    let port = held.local_addr().unwrap().port();
    let b = bind_pairing_listeners(&[lo], port).unwrap();
    assert!(b.fallback, "the taken port is reported");
    assert_eq!(b.addrs.len(), 1);
    assert_ne!(b.addrs[0].port(), port);
    assert_ne!(b.addrs[0].port(), 0);
    // The hint carries the port actually bound.
    assert_eq!(build_hints(&b.addrs), vec![b.addrs[0].to_string()]);
}

#[test]
fn the_pairing_listener_never_binds_a_public_or_unspecified_address() {
    let bad: Vec<IpAddr> = [
        "0.0.0.0",
        "::",
        "8.8.8.8",
        "2001:4860:4860::8888",
        "169.254.169.254",
    ]
    .iter()
    .map(|x| x.parse().unwrap())
    .collect();
    // Asked directly, the binder refuses every one of them.
    assert!(bind_pairing_listeners(&bad, 0).is_err());
    // And production never asks: the private-link filter drops them first.
    let mut candidates = bad.clone();
    candidates.push("192.168.1.5".parse().unwrap());
    candidates.push("100.64.1.10".parse().unwrap());
    let addrs = crate::fleet::net::private_links::private_listen_addrs(
        crate::fleet::net::private_links::PrivateLinkPolicy::ALL,
        &candidates,
    );
    assert_eq!(
        addrs,
        vec![
            "192.168.1.5".parse::<IpAddr>().unwrap(),
            "100.64.1.10".parse::<IpAddr>().unwrap()
        ]
    );
    for ip in &addrs {
        assert!(!ip.is_unspecified() && !ip.is_loopback());
    }
}

#[test]
fn hints_use_the_bound_port_per_address() {
    let bound: Vec<SocketAddr> = vec![
        "192.168.1.5:4210".parse().unwrap(),
        "100.64.1.10:51234".parse().unwrap(),
    ];
    assert_eq!(
        build_hints(&bound),
        vec!["192.168.1.5:4210", "100.64.1.10:51234"]
    );
}

#[test]
fn a_pairing_offer_names_the_port_and_any_fallback() {
    let v = serde_json::to_value(PairOffer {
        link: "citrate://pair?c=a&s=b".into(),
        qr: QrMatrix {
            size: 1,
            rows: vec!["1".into()],
        },
        expires_at: 1,
        hints: vec!["192.168.1.5:4210".into()],
        install_url: INSTALL_URL.into(),
        install_qr: QrMatrix {
            size: 1,
            rows: vec!["1".into()],
        },
        carries_device_link: false,
        ephemeral_key: false,
        ledger_unsaved: true,
        port: PAIRING_PORT,
        port_fallback: true,
    })
    .unwrap();
    assert_eq!(v["port"], 4210);
    assert_eq!(v["portFallback"], true);
    // L7-WP02 review: a link the ledger could not save says so.
    assert_eq!(v["ledgerUnsaved"], true);
}

// ---- review additions: the issuer validates what arrives on the wire --------------------------

/// L7-WP12: present `body` to the issuer at `port` inside a correctly signed hybrid session for
/// `link` (what a v2 joiner does), and return the issuer's reply.
fn send_sealed(port: u16, link: &str, body: &str) -> JoinReply {
    let claim = crate::fleet_pairing::verify_link(link, now_secs()).unwrap();
    let s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let (hs, msg1, hello) = net::pq_pair::start(&claim.nonce).unwrap();
    write_line(&s, &hello).unwrap();
    let mut r = std::io::BufReader::new(&s);
    let line = read_bounded_line(&mut r, MAX_LINE).unwrap();
    let mut k = [0u8; 32];
    hex::decode_to_slice(&claim.k, &mut k).unwrap();
    let mut sess = net::pq_pair::finish(hs, &claim.nonce, &claim.issuer_pub, &k, &msg1, line.trim(), |t, sig| {
        crate::fleet_pairing::verify_transcript(&claim.issuer_pub, sig, t)
    })
    .unwrap();
    write_line(&s, &net::pq_pair::seal_line(&mut sess, body.as_bytes()).unwrap()).unwrap();
    let line = read_bounded_line(&mut r, MAX_SEALED_LINE).unwrap();
    serde_json::from_slice(&net::pq_pair::open_line(&mut sess, line.trim()).unwrap()).unwrap()
}

fn send_line(port: u16, line: &str) -> JoinReply {
    use std::io::{BufRead, BufReader, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(line.as_bytes()).unwrap();
    s.write_all(b"\n").unwrap();
    let mut reply = String::new();
    BufReader::new(s).read_line(&mut reply).unwrap();
    serde_json::from_str(reply.trim()).unwrap()
}

#[test]
fn an_invalid_join_request_on_the_wire_is_refused_and_burns_nothing() {
    let r = rig("badreq");
    let link = link_for(&r);
    // Well-formed JSON with a valid link, but a label carrying control characters and a tier
    // outside T0..T2: the issuer must refuse it before redeeming the link.
    // L7-WP12: sent the way a v2 joiner sends it, inside the hybrid session.
    let req = serde_json::json!({
        "v": PAIR_PROTOCOL,
        "link": link,
        "deviceId": "d".repeat(32),
        "label": "evil\u{1b}[2Jlabel",
        "tier": "T9",
    });
    let reply = send_sealed(r.port, &link, &req.to_string());
    assert!(!reply.ok);
    assert_eq!(reply.error, Some(PairError::Malformed));
    assert_eq!(r.issuer.lock().unwrap().outstanding(r.now), 1);
    assert!(!r.roster.exists());
    // The link still works for the real machine afterwards.
    let ok = join_local(&link, &me(&"d".repeat(32), "Linux box", Some("T1")), r.now);
    assert!(ok.is_ok(), "{ok:?}");
}

#[test]
fn a_broken_issuer_roster_never_burns_the_link() {
    let r = rig("brokenroster");
    let link = link_for(&r);
    std::fs::write(&r.roster, b"{not json").unwrap();
    let res = join_local(&link, &me(&"d".repeat(32), "Linux box", Some("T1")), r.now);
    assert_eq!(res.err(), Some(JoinError::Refused(PairError::Malformed)));
    assert_eq!(r.issuer.lock().unwrap().outstanding(r.now), 1);
    // The unreadable file is left exactly as it was.
    assert_eq!(std::fs::read(&r.roster).unwrap(), b"{not json");
}

// ---- HUP-S8.1/S8.2: paired machines exchange their DeviceLink codes ----------------------------

#[test]
fn paired_machines_exchange_their_device_link_codes() {
    let d = tmpdir("links");
    let roster = d.join(ROSTER_FILE);
    let issuer = Arc::new(Mutex::new(PairIssuer::from_seed([6u8; 32])));
    let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_hook = seen.clone();
    let mut studio = me(&"c".repeat(32), "Studio", Some("T2"));
    studio.link_code = Some("issuer-link-code".into());
    let ctx = Arc::new(PairCtx {
        issuer: issuer.clone(),
        roster_path: roster.clone(),
        me: Mutex::new(studio),
        link_hook: Some(Arc::new(move |code: Option<&str>| {
            seen_hook.lock().unwrap().push(code.map(str::to_string));
            PairedLink::Added
        })),
    });
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let now = now_secs();
    std::thread::spawn(move || serve_pairing(listener, ctx, |_| false));
    let link = issuer
        .lock()
        .unwrap()
        .issue("Studio", Some("T2"), vec![format!("127.0.0.1:{port}")], now)
        .unwrap()
        .1;

    let mut joiner = me(&"d".repeat(32), "Linux box", Some("T1"));
    joiner.link_code = Some("joiner-link-code".into());
    let got = join_local(&link, &joiner, now).unwrap();
    // The joiner receives the issuer's code (core verifies and stores it).
    assert_eq!(got.peer_link_code.as_deref(), Some("issuer-link-code"));
    // The issuer handed the joiner's code to its hook, and recorded the outcome on the roster entry.
    assert_eq!(
        *seen.lock().unwrap(),
        vec![Some("joiner-link-code".to_string())]
    );
    let r = load_roster(&roster).unwrap();
    assert_eq!(r.devices[0].device_link, Some(PairedLink::Added));
}

#[test]
fn a_pairing_without_link_codes_is_unchanged() {
    let r = rig("nolinks");
    let link = link_for(&r);
    let got = join_local(&link, &me(&"d".repeat(32), "Linux box", None), r.now).unwrap();
    assert_eq!(got.peer_link_code, None);
    let roster = load_roster(&r.roster).unwrap();
    assert_eq!(roster.devices[0].device_link, None);
}

// ---- L7-WP05: a linked machine's device address is kept on its roster entry ---------------------

/// A link code naming `device` (well formed; signatures are not checked by the roster code, the
/// link hook verifies them in production).
fn link_code_naming(device: &str) -> String {
    serde_json::json!({
        "member": format!("0x{}", "1".repeat(40)),
        "device": device,
        "wallet": format!("0x{}", "3".repeat(40)),
        "index": 1,
        "label": "Linux box",
        "issuedAt": 7,
        "memberSig": "00",
        "deviceSig": "00",
        "walletSig": "00",
    })
    .to_string()
}

#[test]
fn old_rosters_load_with_the_new_fields_absent() {
    let d = tmpdir("wp05-old");
    let p = d.join(ROSTER_FILE);
    // A roster as 0.5.x and early 0.6.0 wrote it: no deviceAddress.
    let old = serde_json::json!({
        "v": 1,
        "deviceId": "a".repeat(32),
        "devices": [{
            "id": "b".repeat(32), "label": "Linux box", "tier": "T1", "role": "worker",
            "addr": "192.168.1.30", "pairedAt": 10, "via": "issued",
            "deviceLink": "added", "code": "123456"
        }]
    });
    std::fs::write(&p, old.to_string()).unwrap();
    let r = load_roster(&p).unwrap();
    assert_eq!(r.devices.len(), 1);
    assert_eq!(r.devices[0].device_address, None);
    assert_eq!(r.devices[0].device_link, Some(PairedLink::Added));
    // Saving it back writes no deviceAddress key, so an older Core still reads the file.
    save_roster(&p, &r).unwrap();
    let text = std::fs::read_to_string(&p).unwrap();
    assert!(!text.contains("deviceAddress"), "{text}");
}

#[test]
fn a_paired_device_records_its_device_address() {
    let device = format!("0x{}", "2B".repeat(20));
    let code = link_code_naming(&device);
    let mut dev = FleetDevice {
        id: "b".repeat(32),
        label: "Linux box".into(),
        tier: None,
        role: "unknown".into(),
        addr: None,
        paired_at: 1,
        via: PairVia::Joined,
        device_link: None,
        code: None,
        device_address: None,
    };
    // Verified and stored: the canonical device address is kept.
    record_paired_link(&mut dev, PairedLink::Added, Some(&code));
    assert_eq!(dev.device_link, Some(PairedLink::Added));
    assert_eq!(dev.device_address, Some("2b".repeat(20)));
    // Any other outcome keeps no address, even with a well-formed code.
    for o in [PairedLink::OtherMember, PairedLink::Refused, PairedLink::None] {
        record_paired_link(&mut dev, o, Some(&code));
        assert_eq!(dev.device_address, None, "{o:?}");
    }
    assert_eq!(dev.device_link, None, "None is not recorded as an outcome");
    // Added with a code that is not a link code: no address.
    record_paired_link(&mut dev, PairedLink::Added, Some("not a link code"));
    assert_eq!(dev.device_address, None);
    record_paired_link(&mut dev, PairedLink::Added, None);
    assert_eq!(dev.device_address, None);
}

#[test]
fn the_issuer_records_the_joiners_device_address_when_its_link_is_added() {
    let d = tmpdir("wp05-issuer");
    let roster = d.join(ROSTER_FILE);
    let issuer = Arc::new(Mutex::new(PairIssuer::from_seed([7u8; 32])));
    let ctx = Arc::new(PairCtx {
        issuer: issuer.clone(),
        roster_path: roster.clone(),
        me: Mutex::new(me(&"c".repeat(32), "Studio", Some("T2"))),
        link_hook: Some(Arc::new(|_code: Option<&str>| PairedLink::Added)),
    });
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let now = now_secs();
    std::thread::spawn(move || serve_pairing(listener, ctx, |_| false));
    let link = issuer
        .lock()
        .unwrap()
        .issue("Studio", Some("T2"), vec![format!("127.0.0.1:{port}")], now)
        .unwrap()
        .1;
    let mut joiner = me(&"d".repeat(32), "Linux box", Some("T1"));
    joiner.link_code = Some(link_code_naming(&format!("0x{}", "4".repeat(40))));
    join_local(&link, &joiner, now).unwrap();
    let r = load_roster(&roster).unwrap();
    assert_eq!(r.devices[0].device_link, Some(PairedLink::Added));
    assert_eq!(r.devices[0].device_address, Some("4".repeat(40)));
}

// ---- red-team follow-ups: the joiner authenticates the issuer; hints stay on private networks --

#[test]
fn both_sides_show_the_same_confirmation_code() {
    let r = rig("code");
    let link = link_for(&r);
    let got = join_local(&link, &me(&"d".repeat(32), "Linux box", Some("T1")), r.now).unwrap();
    assert_eq!(got.code.len(), 6);
    assert!(got.code.bytes().all(|b| b.is_ascii_digit()));
    let roster = load_roster(&r.roster).unwrap();
    assert_eq!(roster.devices[0].code.as_deref(), Some(got.code.as_str()));
}

#[test]
fn inspect_shows_the_code_before_pairing_and_it_matches_both_sides() {
    let r = rig("inspect-code");
    let link = link_for(&r);
    let joiner = me(&"d".repeat(32), "Linux box", Some("T1"));
    let claim = verify_link(&link, r.now).unwrap();
    let before = pair_inspect(claim, &joiner.device_id);
    // Read and flattened: the claim's fields plus `code`.
    let v = serde_json::to_value(&before).unwrap();
    assert_eq!(v["issuerLabel"], "Studio");
    assert_eq!(v["code"], before.code.as_str());
    let got = join_local(&link, &joiner, r.now).unwrap();
    assert_eq!(
        before.code, got.code,
        "the code shown before pairing is the one both machines show"
    );
    let roster = load_roster(&r.roster).unwrap();
    assert_eq!(
        roster.devices[0].code.as_deref(),
        Some(before.code.as_str())
    );
}

#[test]
fn inspect_code_differs_for_another_machine() {
    let r = rig("inspect-other");
    let claim = verify_link(&link_for(&r), r.now).unwrap();
    let a = pair_inspect(claim.clone(), &"d".repeat(32)).code;
    let b = pair_inspect(claim, &"e".repeat(32)).code;
    assert_ne!(
        a, b,
        "a different machine redeeming the link shows a different code"
    );
}

#[test]
fn forget_removes_only_that_machine() {
    let mut r = RosterFile::fresh();
    for id in ["a", "b"] {
        upsert(
            &mut r,
            FleetDevice {
                id: id.repeat(32),
                label: id.into(),
                tier: None,
                role: "unknown".into(),
                addr: None,
                paired_at: 1,
                via: PairVia::Issued,
                device_link: None,
                code: None,
                device_address: None,
            },
        );
    }
    assert!(forget(&mut r, &"a".repeat(32)));
    assert_eq!(
        r.devices
            .iter()
            .map(|d| d.label.as_str())
            .collect::<Vec<_>>(),
        vec!["b"]
    );
    assert!(
        !forget(&mut r, &"a".repeat(32)),
        "forgetting an unknown machine reports it"
    );
}

/// A listener that answers like an issuer but does not hold the pairing key.
fn impostor(reply: serde_json::Value) -> u16 {
    use std::io::{BufRead, BufReader, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((s, _)) = l.accept() {
            let mut line = String::new();
            let _ = BufReader::new(s.try_clone().unwrap()).read_line(&mut line);
            let _ = (&s).write_all(format!("{reply}\n").as_bytes());
        }
    });
    port
}

#[test]
fn a_reply_without_the_issuers_proof_is_not_a_pairing() {
    let now = now_secs();
    for proof in [serde_json::Value::Null, serde_json::json!("00".repeat(64))] {
        let port = impostor(serde_json::json!({
            "ok": true, "error": null, "deviceId": "c".repeat(32), "label": "Studio",
            "tier": "T2", "proof": proof,
        }));
        let mut iss = PairIssuer::from_seed([9u8; 32]);
        let (_c, link) = iss
            .issue("Studio", None, vec![format!("127.0.0.1:{port}")], now)
            .unwrap();
        assert_eq!(
            join_local(&link, &me(&"d".repeat(32), "Linux box", None), now).err(),
            Some(JoinError::Protocol)
        );
    }
}

#[test]
fn hints_are_only_private_cgnat_or_link_local_addresses() {
    for ok in [
        "10.1.2.3",
        "172.16.0.9",
        "192.168.1.20",
        "100.64.1.10",
        "169.254.10.1",
        "fe80::1",
        "fd12::1",
    ] {
        assert!(hint_ip_allowed(ok.parse().unwrap()), "{ok}");
    }
    for bad in [
        "8.8.8.8",
        "127.0.0.1",
        "0.0.0.0",
        "169.254.169.254",
        "255.255.255.255",
        "::1",
        "2001:4860::8888",
        "224.0.0.1",
        "172.32.0.1",
        "100.128.0.1",
    ] {
        assert!(!hint_ip_allowed(bad.parse().unwrap()), "{bad}");
    }
}

#[test]
fn a_link_pointing_at_this_machine_or_the_internet_makes_no_connection() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    let now = now_secs();
    let mut iss = PairIssuer::from_seed([7u8; 32]);
    let (_c, link) = iss
        .issue(
            "Studio",
            None,
            vec![format!("127.0.0.1:{port}"), "8.8.8.8:53".into()],
            now,
        )
        .unwrap();
    let res = join_link(&link, &me(&"d".repeat(32), "Linux box", None), now);
    assert!(
        matches!(res, Err(JoinError::Unreachable(ref t)) if t.is_empty()),
        "{res:?}"
    );
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(
        l.accept().is_err(),
        "nothing connected to the loopback hint"
    );
}

#[test]
fn the_pairing_port_answers_only_local_network_peers() {
    for ok in ["127.0.0.1", "192.168.1.4", "100.70.1.2", "fe80::2"] {
        assert!(peer_allowed(ok.parse().unwrap()), "{ok}");
    }
    for bad in ["8.8.8.8", "2001:4860::8888"] {
        assert!(!peer_allowed(bad.parse().unwrap()), "{bad}");
    }
}

// ---- L7-WP03 follow-up: a network that comes up after a link is made ---------------------------

fn ips(v: &[&str]) -> Vec<IpAddr> {
    v.iter().map(|s| s.parse().unwrap()).collect()
}

fn sockets(v: &[&str]) -> Vec<SocketAddr> {
    v.iter().map(|s| s.parse().unwrap()).collect()
}

#[test]
fn a_network_that_comes_up_after_the_link_is_bound_next_time() {
    // The listener started on the LAN only; the tailnet came up afterwards.
    let bound = sockets(&["192.168.1.5:4210"]);
    let wanted = ips(&["192.168.1.5", "100.64.1.10"]);
    assert_eq!(unbound_pairing_addrs(&bound, &wanted), ips(&["100.64.1.10"]));
}

#[test]
fn an_address_already_listening_is_not_bound_twice() {
    let bound = sockets(&["192.168.1.5:4210", "100.64.1.10:51234"]);
    let wanted = ips(&["100.64.1.10", "192.168.1.5"]);
    assert!(unbound_pairing_addrs(&bound, &wanted).is_empty());
}

#[test]
fn an_address_that_went_away_is_not_offered() {
    // The LAN went away; its listener is still bound but no hint should send a machine there.
    let bound = sockets(&["192.168.1.5:4210", "100.64.1.10:4210"]);
    let wanted = ips(&["100.64.1.10"]);
    assert_eq!(
        live_pairing_addrs(&bound, &wanted),
        sockets(&["100.64.1.10:4210"])
    );
}

#[test]
fn rebinding_binds_only_the_new_address_and_reports_its_port() {
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let port = free_port();
    // Nothing bound yet for the loopback address: it is bound on the asked port.
    let b = rebind_pairing_listeners(&[], &[lo], port)
        .expect("a new address is bound");
    assert_eq!(b.addrs, vec![SocketAddr::new(lo, port)]);
    assert!(!b.fallback);
    // Once it is bound, a second pass binds nothing (and does not fall back to a random port
    // because the first listener holds the port).
    assert!(rebind_pairing_listeners(&b.addrs, &[lo], port).is_none());
    drop(b);
}

#[test]
fn rebinding_with_no_new_address_binds_nothing() {
    let bound = sockets(&["192.168.1.5:4210"]);
    assert!(rebind_pairing_listeners(&bound, &ips(&["192.168.1.5"]), 0).is_none());
    // And a new address that may not be bound (public) is never bound.
    assert!(rebind_pairing_listeners(&bound, &ips(&["8.8.8.8"]), 0).is_none());
}

#[test]
fn a_listener_that_stopped_is_bound_again_not_offered() {
    let lan: SocketAddr = "192.168.1.5:4210".parse().unwrap();
    let ts: SocketAddr = "100.64.1.10:4210".parse().unwrap();
    let mut listening = vec![
        Listening {
            addr: lan,
            alive: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        },
        Listening {
            addr: ts,
            alive: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        },
    ];
    // The LAN listener's thread stopped: it is dropped, so the LAN address is unbound again.
    let now = prune_listening(&mut listening);
    assert_eq!(now, vec![ts]);
    assert_eq!(listening.len(), 1);
    let wanted = ips(&["192.168.1.5", "100.64.1.10"]);
    assert_eq!(unbound_pairing_addrs(&now, &wanted), ips(&["192.168.1.5"]));
    assert_eq!(live_pairing_addrs(&now, &wanted), vec![ts]);
}

#[test]
fn offered_addresses_follow_the_current_address_order() {
    let bound = sockets(&["100.64.1.10:4210", "192.168.1.5:4210"]);
    let wanted = ips(&["192.168.1.5", "100.64.1.10"]);
    assert_eq!(
        live_pairing_addrs(&bound, &wanted),
        sockets(&["192.168.1.5:4210", "100.64.1.10:4210"])
    );
}

#[test]
fn listeners_added_to_a_live_server_share_its_count_and_stop_with_it() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let issuer = Arc::new(Mutex::new(PairIssuer::from_seed([9u8; 32])));
    let now = now_secs();
    let (_c, link) = issuer
        .lock()
        .unwrap()
        .issue("Studio", None, vec!["192.168.1.5:4210".into()], now)
        .unwrap();
    let ctx = Arc::new(PairCtx {
        issuer: issuer.clone(),
        roster_path: tmpdir("rebind-live").join(ROSTER_FILE),
        me: Mutex::new(me(&"c".repeat(32), "Studio", None)),
        link_hook: None,
    });
    let live = Arc::new(AtomicUsize::new(0));
    let mut listening = Vec::new();
    // The first listener, then one added later (the network that came up), on the same server.
    let first = bind_pairing_listeners(&[lo], free_port()).unwrap();
    spawn_pairing_listeners(first, &live, &ctx, &mut listening).unwrap();
    let later = rebind_pairing_listeners(&prune_listening(&mut listening), &[lo], 0);
    assert!(later.is_none(), "the same address is not bound twice");
    let added = bind_pairing_listeners(&[lo], 0).unwrap();
    spawn_pairing_listeners(added, &live, &ctx, &mut listening).unwrap();
    assert_eq!(live.load(Ordering::SeqCst), 2);
    assert_eq!(prune_listening(&mut listening).len(), 2);
    // The link is used: both listeners stop, the count drops to zero, and both are marked stopped.
    issuer.lock().unwrap().redeem(&link, now).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while live.load(Ordering::SeqCst) > 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(live.load(Ordering::SeqCst), 0);
    assert!(prune_listening(&mut listening).is_empty());
}

// ---- L7-WP12: pairing inside the hybrid post-quantum session ---------------------------------

fn join_request_json(link: &str, device: &str, label: &str, v: u8) -> String {
    serde_json::json!({ "v": v, "link": link, "deviceId": device, "label": label, "tier": null })
        .to_string()
}

#[test]
fn pairing_without_pq_session_is_refused_by_a_0_6_peer() {
    let r = rig("v1clear");
    let link = link_for(&r);
    // A v1 machine sends its link in the clear.
    let reply = send_line(r.port, &join_request_json(&link, &"d".repeat(32), "Linux box", 1));
    assert!(!reply.ok);
    assert_eq!(reply.error, Some(PairError::UpdateRequired));
    assert!(!r.roster.exists(), "nothing was paired");
    // The link crossed the network in the clear, so the issuer closed it.
    assert_eq!(r.issuer.lock().unwrap().outstanding(r.now), 0);
    assert_eq!(
        join_local(&link, &me(&"d".repeat(32), "Linux box", None), r.now).err(),
        Some(JoinError::Refused(PairError::AlreadyUsed))
    );
}

#[test]
fn a_v1_issuer_is_reported_as_needing_an_update() {
    // A v1 issuer reads the hello line as a malformed JSON request.
    let port = impostor(serde_json::json!({ "ok": false, "error": "malformed" }));
    let mut iss = PairIssuer::from_seed([9u8; 32]);
    let now = now_secs();
    let (_c, link) = iss
        .issue("Studio", None, vec![format!("127.0.0.1:{port}")], now)
        .unwrap();
    assert_eq!(
        join_local(&link, &me(&"d".repeat(32), "Linux box", None), now).err(),
        Some(JoinError::Refused(PairError::UpdateRequired))
    );
}

#[test]
fn a_request_for_another_link_inside_the_session_is_refused() {
    let r = rig("rebind");
    let a = link_for(&r);
    let b = link_for(&r);
    // A session bound to link A carrying link B: refused before anything is redeemed.
    let reply = send_sealed(r.port, &a, &join_request_json(&b, &"d".repeat(32), "Linux box", 2));
    assert_eq!(reply.error, Some(PairError::Malformed));
    assert_eq!(r.issuer.lock().unwrap().outstanding(r.now), 2);
    assert!(!r.roster.exists());
}

/// A relay between the joiner and the real issuer at `issuer_port`. `active` runs its own
/// handshake with each side (a machine in the middle); otherwise it forwards bytes untouched.
/// Returns the relay's port and what it captured or learned.
struct Relay {
    port: u16,
    seen: Arc<Mutex<Vec<u8>>>,
    joiner_sent_after_handshake: Arc<Mutex<Option<bool>>>,
}

fn forward(mut from: std::net::TcpStream, mut to: std::net::TcpStream, seen: Arc<Mutex<Vec<u8>>>) {
    use std::io::{Read, Write};
    let mut buf = [0u8; 4096];
    while let Ok(n) = from.read(&mut buf) {
        if n == 0 || to.write_all(&buf[..n]).is_err() {
            break;
        }
        seen.lock().unwrap().extend_from_slice(&buf[..n]);
    }
    let _ = to.shutdown(std::net::Shutdown::Write);
}

fn relay(issuer_port: u16, active: Option<[u8; 32]>) -> Relay {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let after = Arc::new(Mutex::new(None));
    let (seen2, after2) = (seen.clone(), after.clone());
    std::thread::spawn(move || {
        let Ok((joiner, _)) = l.accept() else { return };
        let upstream = std::net::TcpStream::connect(("127.0.0.1", issuer_port)).unwrap();
        let Some(seed) = active else {
            let (j2, u2) = (joiner.try_clone().unwrap(), upstream.try_clone().unwrap());
            let s = seen2.clone();
            std::thread::spawn(move || forward(u2, j2, s));
            forward(joiner, upstream, seen2);
            return;
        };
        // Machine in the middle: learn the nonce and the joiner's key, run a real handshake with
        // the issuer, then answer the joiner with its own key exchange. It can pass on the
        // issuer's signature (over the other transcript) or sign with a key of its own.
        joiner.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut jr = std::io::BufReader::new(joiner.try_clone().unwrap());
        let hello_line = read_bounded_line(&mut jr, MAX_LINE).unwrap();
        let hello = net::pq_pair::parse_hello(hello_line.trim()).unwrap().unwrap();
        let (_hs, _m1, up_hello) = net::pq_pair::start(&hello.nonce).unwrap();
        write_line(&upstream, &up_hello).unwrap();
        let mut ur = std::io::BufReader::new(upstream.try_clone().unwrap());
        let up_answer = read_bounded_line(&mut ur, MAX_LINE).unwrap();
        let issuer_sig = up_answer.trim().rsplit(' ').next().unwrap().to_string();
        let mine = PairIssuer::from_seed(seed);
        let issuer_pub = PairIssuer::from_seed([5u8; 32]).public_hex();
        // It never saw the link, so it cannot know the link's pairing secret (it guesses one; an
        // all-zero secret is refused outright since L7-WP12c).
        let (answer, _sess) = net::pq_pair::respond(&hello, &issuer_pub, &[0x11u8; 32], |t| {
            if seed == [0u8; 32] {
                let mut sig = [0u8; 64];
                sig.copy_from_slice(&hex::decode(&issuer_sig).unwrap());
                sig
            } else {
                mine.sign_transcript(t)
            }
        })
        .unwrap();
        write_line(&joiner, &answer).unwrap();
        let mut next = String::new();
        let sent = matches!(std::io::BufRead::read_line(&mut jr, &mut next), Ok(n) if n > 0);
        *after2.lock().unwrap() = Some(sent);
    });
    Relay {
        port,
        seen,
        joiner_sent_after_handshake: after,
    }
}

fn link_via(r: &Rig, port: u16) -> String {
    r.issuer
        .lock()
        .unwrap()
        .issue("Studio", Some("T2"), vec![format!("127.0.0.1:{port}")], r.now)
        .unwrap()
        .1
}

#[test]
fn a_machine_in_the_middle_cannot_complete_pairing_or_read_the_link() {
    // [0; 32] passes on the real issuer's signature; [7; 32] signs with the relay's own key.
    for seed in [[0u8; 32], [7u8; 32]] {
        let r = rig("mitm");
        let m = relay(r.port, Some(seed));
        let link = link_via(&r, m.port);
        let got = join_local(&link, &me(&"d".repeat(32), "Linux box", None), r.now);
        assert_eq!(got.err(), Some(JoinError::NotAuthentic));
        // The joiner sent nothing after the forged answer: the link never left it.
        for _ in 0..50 {
            if m.joiner_sent_after_handshake.lock().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(*m.joiner_sent_after_handshake.lock().unwrap(), Some(false));
        // The real issuer redeemed nothing and recorded no one.
        assert_eq!(r.issuer.lock().unwrap().outstanding(r.now), 1);
        assert!(!r.roster.exists());
    }
}

#[test]
fn a_passive_relay_pairs_and_sees_neither_the_link_nor_the_labels() {
    let r = rig("relay");
    let m = relay(r.port, None);
    let link = link_via(&r, m.port);
    let got = join_local(&link, &me(&"d".repeat(32), "Linux box", Some("T1")), r.now).unwrap();
    assert_eq!(got.device.label, "Studio");
    assert_eq!(load_roster(&r.roster).unwrap().devices.len(), 1);
    std::thread::sleep(Duration::from_millis(200));
    let seen = String::from_utf8_lossy(&m.seen.lock().unwrap()).to_string();
    assert!(seen.starts_with("CPAIR2 "), "the relay saw the handshake");
    let token = link.split_once('?').unwrap().1;
    assert!(!seen.contains(token), "the link crossed the relay in the clear");
    assert!(!seen.contains("Linux box") && !seen.contains("Studio"));
    assert!(!seen.contains("deviceId"));
}

#[test]
fn a_join_failure_that_is_not_authentic_says_nothing_was_sent() {
    let r = join_result(Err(JoinError::NotAuthentic));
    assert_eq!(r.error_kind.as_deref(), Some("protocol"));
    assert!(r.message.unwrap().contains("nothing was sent"));
}

// ---- L7-WP03b: an offered address always has a live listener when the link is issued ----------

fn live_server_rig(tag: &str) -> (Arc<Mutex<PairIssuer>>, Arc<PairCtx>) {
    let issuer = Arc::new(Mutex::new(PairIssuer::from_seed([11u8; 32])));
    let ctx = Arc::new(PairCtx {
        issuer: issuer.clone(),
        roster_path: tmpdir(tag).join(ROSTER_FILE),
        me: Mutex::new(me(&"c".repeat(32), "Studio", None)),
        link_hook: None,
    });
    (issuer, ctx)
}

#[test]
fn a_listener_that_decides_to_stop_is_marked_stopped_in_the_same_step() {
    let (issuer, _ctx) = live_server_rig("wp03b-mark");
    let alive = AtomicBool::new(true);
    let now = now_secs();
    // No link is open: the thread stops, and no one can see it as live after it decided to.
    assert!(pairing_listener_done(&issuer, &alive, now));
    assert!(!alive.load(Ordering::SeqCst));
    // With a link open it keeps serving and stays live.
    let alive = AtomicBool::new(true);
    issuer
        .lock()
        .unwrap()
        .issue("Studio", None, vec!["192.168.1.5:4210".into()], now)
        .unwrap();
    assert!(!pairing_listener_done(&issuer, &alive, now));
    assert!(alive.load(Ordering::SeqCst));
}

#[test]
fn a_listener_that_stops_just_before_a_link_is_issued_is_not_offered() {
    let (issuer, ctx) = live_server_rig("wp03b-race");
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let now = now_secs();
    // The running server's listener: its socket is held here, and its thread is about to run
    // its stop check (no link is open, the last one was just used).
    let old = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let old_addr = old.local_addr().unwrap();
    let old_alive = Arc::new(AtomicBool::new(true));
    let mut listening = vec![Listening {
        addr: old_addr,
        alive: old_alive.clone(),
    }];
    let live = Arc::new(AtomicUsize::new(1));
    // Injected thread exit: the old listener's stop check runs in the window before the issue.
    assert!(pairing_listener_done(&issuer, &old_alive, now));
    // fleet_pair_create: choose the addresses and issue the link under one issuer lock.
    let (offered, link) = {
        let mut iss = issuer.lock().unwrap();
        let offered =
            offer_on_running_server(&iss, &mut listening, &live, &ctx, &[lo], 0).unwrap();
        let hints = build_hints(&offered);
        let (_c, link) = iss.issue("Studio", None, hints, now).unwrap();
        (offered, link)
    };
    assert!(
        !offered.contains(&old_addr),
        "the stopped listener's address must not be offered: {offered:?}"
    );
    assert_eq!(offered.len(), 1, "{offered:?}");
    // Every offered address has a running listener that keeps running now the link is open.
    for a in &offered {
        let l = listening.iter().find(|l| l.addr == *a).expect("listener");
        assert!(l.alive.load(Ordering::SeqCst));
        assert!(!pairing_listener_done(&issuer, &AtomicBool::new(true), now));
    }
    // And it answers on the wire.
    let reply = send_line(offered[0].port(), "junk");
    assert!(!reply.ok);
    drop(old);
    issuer.lock().unwrap().redeem(&link, now).unwrap();
}

#[test]
fn a_listener_checked_after_the_issue_keeps_serving_the_offered_address() {
    let (issuer, ctx) = live_server_rig("wp03b-after");
    let lo: IpAddr = "127.0.0.1".parse().unwrap();
    let now = now_secs();
    let old = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let old_addr = old.local_addr().unwrap();
    let old_alive = Arc::new(AtomicBool::new(true));
    let mut listening = vec![Listening {
        addr: old_addr,
        alive: old_alive.clone(),
    }];
    let live = Arc::new(AtomicUsize::new(1));
    let offered = {
        let mut iss = issuer.lock().unwrap();
        let offered =
            offer_on_running_server(&iss, &mut listening, &live, &ctx, &[lo], 0).unwrap();
        iss.issue("Studio", None, build_hints(&offered), now).unwrap();
        offered
    };
    assert_eq!(offered, vec![old_addr], "the running listener is reused");
    // Its stop check runs after the issue: the link is open, so it keeps serving.
    assert!(!pairing_listener_done(&issuer, &old_alive, now));
    assert!(old_alive.load(Ordering::SeqCst));
}

// ---- L7-WP05b: a link still open after a restart is listened for again ----------------------

#[derive(Default)]
struct MemKeyring {
    store: Mutex<std::collections::HashMap<String, Vec<u8>>>,
}

impl crate::custody::Keyring for MemKeyring {
    fn get(&self, account: &str) -> Result<Option<Vec<u8>>, crate::custody::CustodyError> {
        Ok(self.store.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> Result<(), crate::custody::CustodyError> {
        self.store
            .lock()
            .unwrap()
            .insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), crate::custody::CustodyError> {
        self.store.lock().unwrap().remove(account);
        Ok(())
    }
}

fn fresh_runtime() -> Runtime {
    Runtime {
        issuer: None,
        instance_id: "test".into(),
        discovery: None,
        server: None,
    }
}

fn ctx_for(issuer: Arc<Mutex<PairIssuer>>, roster: std::path::PathBuf) -> Arc<PairCtx> {
    Arc::new(PairCtx {
        issuer,
        roster_path: roster,
        me: Mutex::new(me(&"c".repeat(32), "Studio", Some("T2"))),
        link_hook: None,
    })
}

const LOOPBACK: [IpAddr; 1] = [IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)];

#[test]
fn a_link_still_open_after_a_restart_is_listened_for_and_accepted() {
    let d = tmpdir("resume");
    let roster = d.join(ROSTER_FILE);
    let ledger = d.join(crate::fleet_pairing::LEDGER_FILE);
    let kr = MemKeyring::default();
    let port = free_port();
    let now = now_secs();
    // A makes a link, then Citrate Core restarts before B uses it.
    let link = {
        let mut a = PairIssuer::from_keyring(&kr, &ledger).unwrap();
        a.issue("Studio", Some("T2"), vec![format!("127.0.0.1:{port}")], now)
            .unwrap()
            .1
    };
    assert!(crate::fleet_pairing::ledger_has_open_link(&ledger, now));
    let a = Arc::new(Mutex::new(PairIssuer::from_keyring(&kr, &ledger).unwrap()));
    let mut rt = fresh_runtime();
    let started = resume_pairing_server(
        &mut rt,
        &a,
        now,
        || ctx_for(a.clone(), roster.clone()),
        || LOOPBACK.to_vec(),
        port,
    )
    .unwrap();
    assert!(started);
    // B opens the link; A accepts it.
    let got = join_local(&link, &me(&"d".repeat(32), "Linux box", Some("T1")), now).unwrap();
    assert_eq!(got.device.label, "Studio");
    assert_eq!(load_roster(&roster).unwrap().devices.len(), 1);
}

#[test]
fn no_listener_is_started_at_launch_when_no_link_is_open() {
    let d = tmpdir("noresume");
    let ledger = d.join(crate::fleet_pairing::LEDGER_FILE);
    assert!(!crate::fleet_pairing::ledger_has_open_link(&ledger, now_secs()));
    let a = Arc::new(Mutex::new(
        PairIssuer::from_keyring(&MemKeyring::default(), &ledger).unwrap(),
    ));
    let mut rt = fresh_runtime();
    let started = resume_pairing_server(
        &mut rt,
        &a,
        now_secs(),
        || panic!("no pairing state is built without an open link"),
        || panic!("no address is read without an open link"),
        free_port(),
    )
    .unwrap();
    assert!(!started);
    assert!(rt.server.is_none());
}

#[test]
fn a_running_pairing_server_is_not_started_twice() {
    let d = tmpdir("resume2");
    let roster = d.join(ROSTER_FILE);
    let ledger = d.join(crate::fleet_pairing::LEDGER_FILE);
    let kr = MemKeyring::default();
    let now = now_secs();
    let a = Arc::new(Mutex::new(PairIssuer::from_keyring(&kr, &ledger).unwrap()));
    a.lock()
        .unwrap()
        .issue("Studio", None, vec!["127.0.0.1:1".into()], now)
        .unwrap();
    let mut rt = fresh_runtime();
    let port = free_port();
    let first = resume_pairing_server(
        &mut rt,
        &a,
        now,
        || ctx_for(a.clone(), roster.clone()),
        || LOOPBACK.to_vec(),
        port,
    );
    assert_eq!(first, Ok(true));
    let again = resume_pairing_server(
        &mut rt,
        &a,
        now,
        || panic!("a second server would be built"),
        || panic!("a second bind would be tried"),
        port,
    );
    assert_eq!(again, Ok(false));
}

#[test]
fn a_hello_for_a_link_that_is_not_open_gets_no_session() {
    use std::io::BufRead;
    let r = rig("hellogate");
    let link = link_for(&r);
    let hello_reply = |nonce: &str| -> JoinReply {
        let s = std::net::TcpStream::connect(("127.0.0.1", r.port)).unwrap();
        let (_hs, _m1, hello) = net::pq_pair::start(nonce).unwrap();
        write_line(&s, &hello).unwrap();
        let mut line = String::new();
        std::io::BufReader::new(&s).read_line(&mut line).unwrap();
        // A refusal is a JSON line; a session would start with "CPAIR2 ".
        serde_json::from_str(line.trim()).unwrap()
    };
    assert_eq!(
        hello_reply("ffeeddccbbaa99887766554433221100").error,
        Some(PairError::UnknownToken)
    );
    join_local(&link, &me(&"d".repeat(32), "Linux box", None), r.now).unwrap();
    let nonce = crate::fleet_pairing::verify_link(&link, r.now).unwrap().nonce;
    assert_eq!(hello_reply(&nonce).error, Some(PairError::AlreadyUsed));
}
