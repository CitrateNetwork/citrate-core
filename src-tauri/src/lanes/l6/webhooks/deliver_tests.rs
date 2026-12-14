// L6-WP17b: signed webhook delivery. The network is a scripted seam; nothing here posts for real.

use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Duration;

use super::deliver::{
    deliver, payload, sign, Attempt, DeliveryLog, DeliveryRecord, Transport, BACKOFF, MAX_ATTEMPTS,
    MAX_LOG, SIGNATURE_HEADER,
};
use super::store::WebhookView;

const NOW: u64 = 1_800_000_000;

/// What the scripted transport saw for one post.
#[derive(Debug, Clone)]
struct Sent {
    url: String,
    pinned: Vec<IpAddr>,
    headers: Vec<(String, String)>,
    body: String,
}

/// A transport that answers from a script and records every post.
struct Scripted {
    addrs: Result<Vec<IpAddr>, String>,
    answers: Mutex<VecDeque<Attempt>>,
    sent: Mutex<Vec<Sent>>,
    resolves: Mutex<usize>,
}

impl Scripted {
    fn new(addrs: &[&str], answers: Vec<Attempt>) -> Self {
        Scripted {
            addrs: Ok(addrs.iter().map(|a| a.parse().expect("ip")).collect()),
            answers: Mutex::new(answers.into()),
            sent: Mutex::new(Vec::new()),
            resolves: Mutex::new(0),
        }
    }
    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().expect("lock").clone()
    }
}

impl Transport for Scripted {
    fn resolve(&self, _host: &str, _port: u16) -> Result<Vec<IpAddr>, String> {
        *self.resolves.lock().expect("lock") += 1;
        self.addrs.clone()
    }
    fn post(
        &self,
        url: &url::Url,
        pinned: &[IpAddr],
        headers: &[(&str, String)],
        body: &str,
    ) -> Attempt {
        self.sent.lock().expect("lock").push(Sent {
            url: url.to_string(),
            pinned: pinned.to_vec(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            body: body.to_string(),
        });
        self.answers
            .lock()
            .expect("lock")
            .pop_front()
            .unwrap_or(Attempt::Network)
    }
}

fn endpoint(url: &str) -> WebhookView {
    WebhookView {
        id: "0123456789abcdef0123456789abcdef".into(),
        url: url.into(),
        events: vec![super::store::WebhookEvent::NodeState],
        created_at: NOW - 10,
    }
}

fn secret() -> zeroize::Zeroizing<String> {
    zeroize::Zeroizing::new(format!("whsec_{}", "00".repeat(32)))
}

fn no_sleep() -> impl FnMut(Duration) {
    |_| {}
}

fn header<'a>(s: &'a Sent, name: &str) -> Option<&'a str> {
    s.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

#[test]
fn signature_matches_reference_vector() {
    // Reference: Python hmac.new(b"whsec_" + b"00" * 32, b"1800000000." + body, sha256).
    let body = r#"{"id":"d1","type":"ping"}"#;
    assert_eq!(
        sign(&secret(), NOW, body),
        "t=1800000000,v1=7edbab4d99b8c9a21d38ca8852d2f912cfc9ac7c7883fdf84dc4e5cfd09705b6"
    );
    // A second vector, so the key is the whole secret string (prefix included).
    assert_eq!(
        sign(
            &zeroize::Zeroizing::new(String::from("whsec_test")),
            1_700_000_000,
            "{}"
        ),
        "t=1700000000,v1=35495024f4ef3f94e5a93e22221544c4b75e9a42300cd965ab81cb85cd994e91"
    );
}

#[test]
fn timestamp_in_signature() {
    let t = Scripted::new(&["203.0.113.7"], vec![Attempt::Status(200)]);
    let body = payload(
        "ping",
        "d1",
        NOW,
        serde_json::json!({ "endpointId": "e" }),
        &["endpointId"],
    );
    let rec = deliver(
        &t,
        &endpoint("https://ops.example.com/citrate"),
        &secret(),
        "ping",
        "d1",
        &body,
        NOW,
        no_sleep(),
    );
    assert!(rec.ok, "{rec:?}");
    let sent = t.sent();
    assert_eq!(sent.len(), 1);
    let sig = header(&sent[0], SIGNATURE_HEADER).expect("signature header");
    assert_eq!(sig, sign(&secret(), NOW, &sent[0].body));
    assert!(sig.starts_with("t=1800000000,v1="), "{sig}");
    // The same body at another time signs differently: the timestamp is covered.
    assert_ne!(sign(&secret(), NOW + 1, &sent[0].body), sig);
    assert_eq!(header(&sent[0], "Content-Type"), Some("application/json"));
    assert_eq!(header(&sent[0], "X-Citrate-Event"), Some("ping"));
    assert_eq!(header(&sent[0], "X-Citrate-Delivery"), Some("d1"));
    // The secret itself never travels.
    for (_, v) in &sent[0].headers {
        assert!(!v.contains("whsec_"), "a header carries the secret");
    }
    assert!(!sent[0].body.contains("whsec_"));
}

#[test]
fn retries_3_with_backoff_then_records_failure() {
    let t = Scripted::new(
        &["203.0.113.7"],
        vec![
            Attempt::Status(503),
            Attempt::Timeout,
            Attempt::Network,
            Attempt::Status(500),
            Attempt::Status(200),
        ],
    );
    let mut slept = Vec::new();
    let rec = deliver(
        &t,
        &endpoint("https://ops.example.com/citrate"),
        &secret(),
        "ping",
        "d1",
        "{}",
        NOW,
        |d| slept.push(d),
    );
    // One try and three retries, then it stops: the fifth answer is never asked for.
    assert_eq!(MAX_ATTEMPTS, 4);
    assert_eq!(t.sent().len(), 4);
    assert_eq!(slept, BACKOFF.to_vec());
    assert!(slept.windows(2).all(|w| w[1] > w[0]), "backoff grows");
    assert!(!rec.ok);
    assert_eq!(rec.attempts, 4);
    assert_eq!(rec.status, Some(500));
    assert!(rec.error.is_some());
    // Every attempt is pinned to the address resolved once.
    assert_eq!(*t.resolves.lock().expect("lock"), 1);
    // A client error is not retried; a 429 is.
    let t = Scripted::new(&["203.0.113.7"], vec![Attempt::Status(400)]);
    let rec = deliver(
        &t,
        &endpoint("https://ops.example.com/x"),
        &secret(),
        "ping",
        "d2",
        "{}",
        NOW,
        no_sleep(),
    );
    assert_eq!((rec.ok, rec.attempts, rec.status), (false, 1, Some(400)));
    let t = Scripted::new(
        &["203.0.113.7"],
        vec![Attempt::Status(429), Attempt::Status(204)],
    );
    let rec = deliver(
        &t,
        &endpoint("https://ops.example.com/x"),
        &secret(),
        "ping",
        "d3",
        "{}",
        NOW,
        no_sleep(),
    );
    assert_eq!((rec.ok, rec.attempts, rec.status), (true, 2, Some(204)));
}

#[test]
fn no_redirect_following() {
    let t = Scripted::new(
        &["203.0.113.7"],
        vec![Attempt::Status(302), Attempt::Status(200)],
    );
    let rec = deliver(
        &t,
        &endpoint("https://ops.example.com/citrate"),
        &secret(),
        "ping",
        "d1",
        "{}",
        NOW,
        no_sleep(),
    );
    // A 3xx is a failed delivery, not followed and not retried.
    assert_eq!(t.sent().len(), 1);
    assert_eq!((rec.ok, rec.attempts, rec.status), (false, 1, Some(302)));
    assert!(
        rec.error.as_deref().is_some_and(|e| e.contains("redirect")),
        "{rec:?}"
    );
}

#[test]
fn delivery_checks_the_resolved_address() {
    // A name that now resolves to an internal address is refused before any post.
    for bad in [
        "127.0.0.1",
        "169.254.169.254",
        "::1",
        "fe80::1",
        "::ffff:127.0.0.1",
    ] {
        let t = Scripted::new(&["203.0.113.7", bad], vec![Attempt::Status(200)]);
        let rec = deliver(
            &t,
            &endpoint("https://ops.example.com/citrate"),
            &secret(),
            "ping",
            "d1",
            "{}",
            NOW,
            no_sleep(),
        );
        assert!(!rec.ok, "{bad}");
        assert_eq!(rec.attempts, 0, "{bad}");
        assert!(t.sent().is_empty(), "{bad}: posted");
    }
    // A saved URL that no longer passes the save rules is refused too.
    let t = Scripted::new(&["203.0.113.7"], vec![Attempt::Status(200)]);
    let rec = deliver(
        &t,
        &endpoint("http://ops.example.com/citrate"),
        &secret(),
        "ping",
        "d1",
        "{}",
        NOW,
        no_sleep(),
    );
    assert!(!rec.ok && t.sent().is_empty());
    // A private LAN address is allowed (a member's own ops server), and the post is pinned to it.
    let t = Scripted::new(&["192.168.1.20"], vec![Attempt::Status(200)]);
    let rec = deliver(
        &t,
        &endpoint("https://ops.lan.example/citrate"),
        &secret(),
        "ping",
        "d1",
        "{}",
        NOW,
        no_sleep(),
    );
    assert!(rec.ok, "{rec:?}");
    let ip: IpAddr = "192.168.1.20".parse().expect("ip");
    assert_eq!(t.sent()[0].pinned, vec![ip]);
    assert_eq!(t.sent()[0].url, "https://ops.lan.example/citrate");
}

#[test]
fn payload_contains_only_selected_event_fields() {
    let data = serde_json::json!({
        "endpointId": "e1",
        "secret": "whsec_leak",
        "token": "t",
        "nested": { "x": 1 }
    });
    let body = payload("ping", "d1", NOW, data, &["endpointId"]);
    let v: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(
        v,
        serde_json::json!({
            "id": "d1",
            "type": "ping",
            "createdAt": NOW,
            "data": { "endpointId": "e1" }
        })
    );
    // A field the allowlist names but the source lacks is left out, not invented.
    let body = payload("ping", "d2", NOW, serde_json::json!({}), &["endpointId"]);
    let v: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(v["data"], serde_json::json!({}));
    // Not an object: an empty data object.
    let body = payload("ping", "d3", NOW, serde_json::json!("x"), &["endpointId"]);
    assert!(body.contains(r#""data":{}"#), "{body}");
}

static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn tmp_dir() -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!(
        "core-l6-deliveries-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn record(i: u64) -> DeliveryRecord {
    DeliveryRecord {
        id: format!("{i:032x}"),
        endpoint_id: "0123456789abcdef0123456789abcdef".into(),
        event: "ping".into(),
        at: NOW + i,
        attempts: 1,
        ok: true,
        status: Some(200),
        error: None,
    }
}

#[test]
fn delivery_log_capped_50() {
    let dir = tmp_dir();
    let log = DeliveryLog::new(dir.clone());
    assert_eq!(MAX_LOG, 50);
    assert!(log.list().expect("empty").is_empty());
    for i in 0..60 {
        log.push(record(i)).expect("push");
    }
    let got = log.list().expect("list");
    assert_eq!(got.len(), 50);
    // Newest first; the ten oldest are gone.
    assert_eq!(got[0].at, NOW + 59);
    assert_eq!(got[49].at, NOW + 10);
    // It survives a reload, and the file holds no body or secret.
    let again = DeliveryLog::new(dir.clone()).list().expect("reload");
    assert_eq!(again, got);
    let text = std::fs::read_to_string(dir.join(super::deliver::LOG_FILE)).expect("file");
    assert!(!text.contains("whsec_") && !text.contains("\"body\""));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join(super::deliver::LOG_FILE))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn an_error_text_never_carries_the_url_query_or_secret() {
    let t = Scripted::new(&["203.0.113.7"], vec![Attempt::Network; 4]);
    let rec = deliver(
        &t,
        &endpoint("https://ops.example.com/citrate?token=abc"),
        &secret(),
        "ping",
        "d1",
        "{}",
        NOW,
        no_sleep(),
    );
    assert!(!rec.ok);
    let e = rec.error.expect("error");
    assert!(!e.contains("abc") && !e.contains("whsec_"), "{e}");
}
