// L6-WP17b part 2: which app events become webhook deliveries, with which fields, to whom.

use std::net::IpAddr;
use std::sync::Mutex;

use super::deliver::{Attempt, Transport};
use super::events::{
    dispatch, from_sidecar_alert, EventQueue, SourcedEvent, CLUSTER_HEALTH_FIELDS,
    NODE_STATE_FIELDS, QUEUE_MAX, WEBHOOKS,
};
use super::store::{WebhookEvent, WebhookView};

const NOW: u64 = 1_800_000_000;

fn alert(id: &str, kind: &str) -> String {
    serde_json::json!({
        "id": id,
        "label": "Citrate node",
        "kind": kind,
        "reason": "exit status 1 at /Users/me/Library/Application Support/x",
        "nextRetryAtUnixMs": 1_800_000_060_000u64,
        "atUnixMs": 1_800_000_000_123u64
    })
    .to_string()
}

#[test]
fn the_flag_is_on_in_this_build() {
    const { assert!(WEBHOOKS) };
    // A release build reads only the compiled flag, so delivery starts whatever the environment.
    assert!(super::events::webhooks_enabled());
}

#[test]
fn a_node_alert_becomes_node_state_with_only_documented_fields() {
    let ev = from_sidecar_alert(&alert("node", "failed")).expect("node alert");
    assert_eq!(ev.event, WebhookEvent::NodeState);
    assert_eq!(
        ev.data,
        serde_json::json!({ "service": "node", "state": "failed", "atUnixMs": 1_800_000_000_123u64 })
    );
    let ev = from_sidecar_alert(&alert("node", "recovered")).expect("recovered");
    assert_eq!(ev.data["state"], "recovered");
    // The exit text (it can hold paths) and the label never leave the app.
    let text = ev.data.to_string();
    assert!(!text.contains("Users") && !text.contains("label") && !text.contains("reason"));
    assert_eq!(NODE_STATE_FIELDS, ["service", "state", "atUnixMs"]);
}

#[test]
fn a_cluster_alert_becomes_cluster_health() {
    let ev = from_sidecar_alert(&alert("cluster", "failed")).expect("cluster alert");
    assert_eq!(ev.event, WebhookEvent::ClusterHealth);
    assert_eq!(ev.data["service"], "cluster");
    assert_eq!(CLUSTER_HEALTH_FIELDS, ["service", "state", "atUnixMs"]);
}

#[test]
fn other_services_and_bad_payloads_are_ignored() {
    for p in [
        alert("hermes", "failed"),
        alert("ipfs", "recovered"),
        alert("node", "restarting"),
        "not json".to_string(),
        "{}".to_string(),
        serde_json::json!({ "id": "node", "kind": "failed" }).to_string(),
        serde_json::json!({ "id": "node", "kind": "failed", "atUnixMs": "x" }).to_string(),
    ] {
        assert!(from_sidecar_alert(&p).is_none(), "{p}");
    }
}

struct Recorder {
    posted: Mutex<Vec<(String, String)>>,
}

impl Transport for Recorder {
    fn resolve(&self, _host: &str, _port: u16) -> Result<Vec<IpAddr>, String> {
        Ok(vec!["203.0.113.9".parse().expect("ip")])
    }
    fn post(
        &self,
        url: &url::Url,
        _pinned: &[IpAddr],
        headers: &[(&str, String)],
        body: &str,
    ) -> Attempt {
        let event = headers
            .iter()
            .find(|(k, _)| *k == "X-Citrate-Event")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        self.posted
            .lock()
            .expect("lock")
            .push((url.to_string(), format!("{event} {body}")));
        Attempt::Status(200)
    }
}

fn ep(n: u8, events: &[WebhookEvent]) -> WebhookView {
    WebhookView {
        id: format!("{n:032x}"),
        url: format!("https://ops{n}.example.com/hook"),
        events: events.to_vec(),
        created_at: NOW - 100,
    }
}

#[test]
fn only_endpoints_that_picked_the_event_receive_it() {
    let t = Recorder {
        posted: Mutex::new(Vec::new()),
    };
    let endpoints = vec![
        ep(1, &[WebhookEvent::NodeState]),
        ep(2, &[WebhookEvent::ClusterHealth]),
        ep(3, &[WebhookEvent::NodeState, WebhookEvent::CeremonyOutcome]),
    ];
    let ev = from_sidecar_alert(&alert("node", "failed")).expect("ev");
    let recs = dispatch(
        &t,
        &endpoints,
        |_| Some(zeroize::Zeroizing::new(String::from("whsec_x"))),
        &ev,
        NOW,
        |_| {},
    );
    let posted = t.posted.lock().expect("lock").clone();
    let urls: Vec<&str> = posted.iter().map(|(u, _)| u.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://ops1.example.com/hook",
            "https://ops3.example.com/hook"
        ]
    );
    assert_eq!(recs.len(), 2);
    assert!(recs.iter().all(|r| r.ok && r.event == "node_state"));
    // One delivery id per endpoint, and the body carries only the allowlisted fields.
    assert_ne!(recs[0].id, recs[1].id);
    for (_, line) in &posted {
        let (event, body) = line.split_once(' ').expect("line");
        assert_eq!(event, "node_state");
        let v: serde_json::Value = serde_json::from_str(body).expect("json");
        assert_eq!(v["type"], "node_state");
        let mut keys: Vec<&str> = v["data"]
            .as_object()
            .expect("data")
            .keys()
            .map(|k| k.as_str())
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["atUnixMs", "service", "state"]);
    }
}

#[test]
fn an_endpoint_without_its_secret_is_logged_not_posted() {
    let t = Recorder {
        posted: Mutex::new(Vec::new()),
    };
    let ev = from_sidecar_alert(&alert("cluster", "recovered")).expect("ev");
    let recs = dispatch(
        &t,
        &[ep(1, &[WebhookEvent::ClusterHealth])],
        |_| None,
        &ev,
        NOW,
        |_| {},
    );
    assert!(t.posted.lock().expect("lock").is_empty());
    assert_eq!(recs.len(), 1);
    assert!(!recs[0].ok);
    assert_eq!(recs[0].attempts, 0);
    assert!(recs[0]
        .error
        .as_deref()
        .is_some_and(|e| e.contains("secret")));
}

#[test]
fn the_queue_is_bounded_and_drops_when_full() {
    let (q, rx) = EventQueue::new();
    let ev = SourcedEvent {
        event: WebhookEvent::NodeState,
        data: serde_json::json!({}),
    };
    for _ in 0..QUEUE_MAX {
        assert!(q.offer(ev.clone()));
    }
    assert!(!q.offer(ev.clone()), "a full queue takes no more");
    assert_eq!(q.dropped(), 1);
    assert!(rx.try_recv().is_ok());
    assert!(q.offer(ev), "room again after one is taken");
}

#[test]
fn ceremony_outcome_is_never_sent_while_it_has_no_source() {
    // L6-WP17d: turning delivery on adds no event. No alert maps to ceremony_outcome, and an
    // endpoint that picked only ceremony_outcome receives nothing from any alert.
    for (id, kind) in [("node", "failed"), ("cluster", "recovered")] {
        let ev = from_sidecar_alert(&alert(id, kind)).expect("an alert");
        assert_ne!(ev.event, WebhookEvent::CeremonyOutcome);
        let t = Recorder {
            posted: Mutex::new(Vec::new()),
        };
        let only_ceremony = [ep(1, &[WebhookEvent::CeremonyOutcome])];
        let out = dispatch(
            &t,
            &only_ceremony,
            |_| Some(zeroize::Zeroizing::new(String::from("whsec_x"))),
            &ev,
            NOW,
            |_| {},
        );
        assert!(out.is_empty(), "{out:?}");
        assert!(t.posted.lock().expect("lock").is_empty());
    }
}

/// One post: its headers and its body.
type Post = (Vec<(String, String)>, String);

/// Keeps every header of every post.
struct Headers {
    posts: Mutex<Vec<Post>>,
}

impl Transport for Headers {
    fn resolve(&self, _host: &str, _port: u16) -> Result<Vec<IpAddr>, String> {
        Ok(vec!["203.0.113.9".parse().expect("ip")])
    }
    fn post(
        &self,
        _url: &url::Url,
        _pinned: &[IpAddr],
        headers: &[(&str, String)],
        body: &str,
    ) -> Attempt {
        self.posts.lock().expect("lock").push((
            headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            body.to_string(),
        ));
        Attempt::Status(204)
    }
}

#[test]
fn an_alert_delivery_is_signed_with_the_endpoints_secret() {
    // L6-WP17d: what a receiver checks (docs/WEBHOOKS.md), recomputed here with the HMAC crate
    // directly: v1 = HMAC-SHA256(whole secret, "<t>.<body>"), t = the delivery time, and the
    // delivery id header matches the body's id.
    use hmac::Mac as _;
    // Built at run time: a literal secret-shaped string trips the secret scan.
    let secret = format!("whsec_{}", "ab".repeat(32));
    let t = Headers {
        posts: Mutex::new(Vec::new()),
    };
    let ev = from_sidecar_alert(&alert("node", "recovered")).expect("ev");
    let recs = dispatch(
        &t,
        &[ep(7, &[WebhookEvent::NodeState])],
        |_| Some(zeroize::Zeroizing::new(secret.clone())),
        &ev,
        NOW,
        |_| {},
    );
    assert_eq!(recs.len(), 1);
    assert!(recs[0].ok, "{:?}", recs[0]);
    let posts = t.posts.lock().expect("lock").clone();
    assert_eq!(posts.len(), 1);
    let (headers, body) = &posts[0];
    let h = |name: &str| {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| panic!("no {name} header"))
    };
    let mut mac =
        hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    mac.update(format!("{NOW}.{body}").as_bytes());
    let want = format!("t={NOW},v1={}", hex::encode(mac.finalize().into_bytes()));
    assert_eq!(h("X-Citrate-Signature"), want);
    assert_eq!(h("X-Citrate-Event"), "node_state");
    let v: serde_json::Value = serde_json::from_str(body).expect("json");
    assert_eq!(h("X-Citrate-Delivery"), v["id"].as_str().expect("id"));
    assert_eq!(v["data"]["state"], "recovered");
}
