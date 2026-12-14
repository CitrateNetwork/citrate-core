// L6-WP06 hardened fetch tests: https only, public addresses only (checked after DNS, then
// pinned), no user info or fragment.

use super::fixtures::*;
use super::http::{self, Request};
use super::McpAuthError;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[test]
fn only_plain_public_https_urls_pass() {
    for ok in [
        "https://mcp.linear.app/mcp",
        "https://93.184.215.14/x",
        "https://mcp.stripe.com",
    ] {
        assert_eq!(http::check_url(&url(ok)), Ok(()), "{ok}");
    }
    for (bad, want) in [
        ("http://mcp.linear.app/mcp", McpAuthError::InsecureUrl),
        ("ftp://mcp.linear.app/", McpAuthError::InsecureUrl),
        ("https://u@mcp.linear.app/", McpAuthError::InsecureUrl),
        ("https://mcp.linear.app/#x", McpAuthError::InsecureUrl),
        ("https://127.0.0.1/", McpAuthError::PrivateAddress),
        ("https://172.16.0.1/", McpAuthError::PrivateAddress),
        ("https://100.64.0.1/", McpAuthError::PrivateAddress),
        ("https://169.254.169.254/", McpAuthError::PrivateAddress),
        ("https://[::1]/", McpAuthError::PrivateAddress),
        ("https://[fd00::1]/", McpAuthError::PrivateAddress),
        ("https://[::ffff:10.0.0.1]/", McpAuthError::PrivateAddress),
        ("https://LOCALHOST./", McpAuthError::PrivateAddress),
    ] {
        assert_eq!(http::check_url(&url(bad)), Err(want), "{bad}");
    }
    assert_eq!(
        http::parse_checked("not a url"),
        Err(McpAuthError::InsecureUrl)
    );
}

#[test]
fn a_name_that_resolves_to_any_private_address_is_never_contacted() {
    let net = Net::new();
    for ips in [
        vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
        vec![PUBLIC_IP, IpAddr::V4(Ipv4Addr::new(192, 168, 0, 2))],
        vec![IpAddr::V6(Ipv6Addr::LOCALHOST)],
        vec![],
    ] {
        net.dns("evil.example.com", ips);
        assert!(http::send(
            &NetHttp(net.clone()),
            &url("https://evil.example.com/x"),
            Request::Get
        )
        .is_err());
    }
    assert!(net.sent().is_empty());
    // A public answer is sent, pinned to that answer (the seam asserts a non-empty pin).
    net.dns("ok.example.com", vec![PUBLIC_IP]);
    net.on("https://ok.example.com/x", 200, None, "{}");
    let r = http::send(
        &NetHttp(net.clone()),
        &url("https://ok.example.com/x"),
        Request::Get,
    )
    .unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(net.sent().len(), 1);
}

#[test]
fn the_probe_is_an_unauthenticated_initialize_with_no_member_data() {
    let v: serde_json::Value = serde_json::from_str(http::PROBE_BODY).unwrap();
    assert_eq!(v["method"], "initialize");
    assert_eq!(v["params"]["protocolVersion"], http::PROBE_PROTOCOL_VERSION);
    assert_eq!(v["params"]["clientInfo"]["name"], "Citrate Core");
}

#[test]
fn the_probe_names_this_builds_version() {
    let v: serde_json::Value = serde_json::from_str(http::PROBE_BODY).unwrap();
    assert_eq!(
        v["params"]["clientInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(v["params"]["protocolVersion"], http::PROBE_PROTOCOL_VERSION);
}

/// Non-global special-use addresses (IANA special-purpose registries) that the shared
/// `fl_collect::is_public_ip` lets through. Each is refused as a URL literal and as a DNS answer.
const NON_GLOBAL: &[&str] = &[
    "0.1.2.3",
    "192.0.0.8",
    "192.88.99.1",
    "198.18.0.1",
    "198.19.255.254",
    "240.0.0.1",
    "fec0::1",
    "feff:ffff::1",
    "100::1",
    "64:ff9b:1::a00:1",
    "64:ff9b::a00:1",
    "::a00:1",
    "2001::1",
    "2001:2::1",
    "2001:db8::1",
    "2002:a00:1::1",
    "3fff::1",
    "5f00::1",
];

#[test]
fn non_global_special_use_literals_are_refused() {
    for ip in NON_GLOBAL {
        let parsed: IpAddr = ip.parse().unwrap();
        assert!(!http::is_global_ip(parsed), "{ip}");
        let u = match parsed {
            IpAddr::V4(_) => format!("https://{ip}/mcp"),
            IpAddr::V6(_) => format!("https://[{ip}]/mcp"),
        };
        assert_eq!(
            http::check_url(&url(&u)),
            Err(McpAuthError::PrivateAddress),
            "{u}"
        );
    }
    for ip in [
        "93.184.215.14",
        "198.17.255.1",
        "198.20.0.1",
        "2606:4700::6810:84e5",
        "2a00:1450:4001:80b::200e",
        "64:ff9b::5db8:d70e",
    ] {
        assert!(http::is_global_ip(ip.parse().unwrap()), "{ip}");
    }
}

#[test]
fn a_name_that_resolves_to_a_non_global_special_use_address_is_never_contacted() {
    let net = Net::new();
    for ip in NON_GLOBAL {
        net.dns("special.example.com", vec![PUBLIC_IP, ip.parse().unwrap()]);
        assert_eq!(
            http::send(
                &NetHttp(net.clone()),
                &url("https://special.example.com/x"),
                Request::Get
            )
            .unwrap_err(),
            McpAuthError::PrivateAddress,
            "{ip}"
        );
    }
    assert!(net.sent().is_empty());
}

/// A seam that records the deadlines it was given and can stall resolution.
struct Clocked {
    resolve_takes: Duration,
    seen: Mutex<Vec<(&'static str, Instant)>>,
}

impl http::McpHttp for Clocked {
    fn resolve(&self, _h: &str, _p: u16, deadline: Instant) -> Result<Vec<IpAddr>, McpAuthError> {
        self.seen.lock().unwrap().push(("resolve", deadline));
        std::thread::sleep(self.resolve_takes);
        Ok(vec![PUBLIC_IP])
    }
    fn send(
        &self,
        _u: &url::Url,
        _p: &[IpAddr],
        _r: Request<'_>,
        deadline: Instant,
    ) -> Result<http::Reply, McpAuthError> {
        self.seen.lock().unwrap().push(("send", deadline));
        Ok(http::Reply {
            status: 200,
            www_authenticate: None,
            body: zeroize::Zeroizing::new(String::new()),
        })
    }
}

#[test]
fn the_deadline_starts_before_dns_and_the_request_gets_what_is_left() {
    let seam = Clocked {
        resolve_takes: Duration::ZERO,
        seen: Mutex::new(vec![]),
    };
    let before = Instant::now();
    http::send(&seam, &url("https://ok.example.com/x"), Request::Get).unwrap();
    let after = Instant::now();
    let seen = seam.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].0, "resolve");
    assert_eq!(seen[1].0, "send");
    // One deadline, fixed before resolution, shared by the request.
    assert_eq!(seen[0].1, seen[1].1);
    assert!(seen[0].1 >= before + http::TIMEOUT && seen[0].1 <= after + http::TIMEOUT);
}

#[test]
fn a_resolution_that_uses_up_the_budget_sends_nothing() {
    let seam = Clocked {
        resolve_takes: Duration::from_millis(40),
        seen: Mutex::new(vec![]),
    };
    let deadline = Instant::now() + Duration::from_millis(10);
    assert_eq!(
        http::send_by(
            &seam,
            &url("https://slow.example.com/x"),
            Request::Get,
            deadline
        )
        .unwrap_err(),
        McpAuthError::Timeout
    );
    let seen = seam.seen.lock().unwrap().clone();
    assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), ["resolve"]);
    // A deadline already passed refuses before any network call.
    assert_eq!(
        http::remaining(Instant::now() - Duration::from_millis(1)),
        Err(McpAuthError::Timeout)
    );
}

#[test]
fn a_stalled_resolver_is_cut_off_at_the_deadline() {
    // The lookup blocks until the test releases it, well after the deadline: deterministic.
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let start = Instant::now();
    let r = http::resolve_within(start + Duration::from_millis(50), move || {
        let _ = wait.recv();
        Ok(vec![PUBLIC_IP])
    });
    let took = start.elapsed();
    assert_eq!(r, Err(McpAuthError::Timeout));
    assert!(took >= Duration::from_millis(50), "{took:?}");
    assert!(took < http::TIMEOUT, "{took:?}");
    release.send(()).unwrap();
    // A lookup that answers in time is returned as is.
    assert_eq!(
        http::resolve_within(Instant::now() + http::TIMEOUT, || Ok(vec![PUBLIC_IP])),
        Ok(vec![PUBLIC_IP])
    );
}

#[test]
fn resolver_threads_stay_bounded_while_lookups_outlive_their_deadlines() {
    static GATE: http::ResolverGate = http::ResolverGate::new(2);
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let wait = Arc::new(Mutex::new(wait));
    for _ in 0..2 {
        let wait = wait.clone();
        let r = http::resolve_within_gate(
            &GATE,
            Instant::now() + Duration::from_millis(20),
            move || {
                let _ = wait.lock().unwrap().recv();
                Ok(vec![PUBLIC_IP])
            },
        );
        assert_eq!(r, Err(McpAuthError::Timeout));
    }
    // Both stalled threads still run after their callers timed out: the next lookup starts none.
    assert_eq!(GATE.running(), 2);
    let started = Arc::new(Mutex::new(false));
    let flag = started.clone();
    let r = http::resolve_within_gate(&GATE, Instant::now() + http::TIMEOUT, move || {
        *flag.lock().unwrap() = true;
        Ok(vec![PUBLIC_IP])
    });
    assert_eq!(r, Err(McpAuthError::Network));
    assert!(
        !*started.lock().unwrap(),
        "no thread was started over the cap"
    );
    // Once the resolver answers, the slots are released and lookups run again.
    release.send(()).unwrap();
    release.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while GATE.running() > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(GATE.running(), 0);
    assert_eq!(
        http::resolve_within_gate(&GATE, Instant::now() + http::TIMEOUT, || Ok(vec![
            PUBLIC_IP
        ])),
        Ok(vec![PUBLIC_IP])
    );
}

/// A body that must never be read (an MCP event stream that stays open).
struct NeverRead(Arc<Mutex<bool>>);
impl std::io::Read for NeverRead {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        *self.0.lock().unwrap() = true;
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "open stream",
        ))
    }
}

fn response(status: u16, www: Option<&str>, body: ureq::Body) -> ureq::http::Response<ureq::Body> {
    let mut b = ureq::http::Response::builder().status(status);
    if let Some(w) = www {
        b = b.header("WWW-Authenticate", w);
    }
    b.body(body).unwrap()
}

#[test]
fn the_probe_keeps_the_challenge_of_an_oversized_401() {
    let big = vec![b'x'; (http::MAX_BODY as usize) * 4];
    let r = http::read_reply(
        response(
            401,
            Some(LINEAR_WWW),
            ureq::Body::builder().data(big.clone()),
        ),
        false,
    )
    .unwrap();
    assert_eq!(r.status, 401);
    assert_eq!(r.www_authenticate.as_deref(), Some(LINEAR_WWW));
    assert!(r.body.is_empty());
    // A document read stays bounded.
    assert_eq!(
        http::read_reply(
            response(401, Some(LINEAR_WWW), ureq::Body::builder().data(big)),
            true
        )
        .unwrap_err(),
        McpAuthError::TooLarge
    );
}

#[test]
fn the_probe_never_reads_an_open_event_stream() {
    let touched = Arc::new(Mutex::new(false));
    let body = ureq::Body::builder()
        .mime_type("text/event-stream")
        .reader(NeverRead(touched.clone()));
    let r = http::read_reply(response(200, None, body), false).unwrap();
    assert_eq!(r.status, 200);
    assert_eq!(r.www_authenticate, None);
    assert!(r.body.is_empty());
    assert!(!*touched.lock().unwrap(), "the probe read the stream");
    // A document request does read (and here fails on) the same body.
    let body = ureq::Body::builder().reader(NeverRead(touched.clone()));
    assert!(http::read_reply(response(200, None, body), true).is_err());
    assert!(*touched.lock().unwrap());
}

#[test]
fn client_secret_basic_form_encodes_each_part_before_base64() {
    use base64::Engine as _;
    let h = http::basic_auth("FIXTURE-WP06 id:1+2", "FIXTURE-WP06/s:é&=%");
    let b64 = h.strip_prefix("Basic ").unwrap();
    let raw = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap();
    assert_eq!(
        String::from_utf8(raw).unwrap(),
        "FIXTURE-WP06+id%3A1%2B2:FIXTURE-WP06%2Fs%3A%C3%A9%26%3D%25"
    );
    // Alphanumerics and `*-._` pass unchanged, so a plain id and secret encode as before.
    let plain = http::basic_auth("FIXTURE-WP06_id", "FIXTURE-WP06.s*");
    assert_eq!(
        plain.as_str(),
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode("FIXTURE-WP06_id:FIXTURE-WP06.s*")
        )
    );
}
