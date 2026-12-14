//! L6-WP17b part 2: app events delivered to the member's webhook endpoints (docs/WEBHOOKS.md),
//! behind the `WEBHOOKS` flag (on since L6-WP17d, RC2).
//!
//! Data source (Rule 7): the sidecar alert watch's `sidecars://alert` event
//! (`services::spawn_alert_watch`, one event when a supervised service fails and one when it is
//! alive again). The `node` service's alerts are `node_state`; the `cluster` daemon's are
//! `cluster_health`. Each carries only `service`, `state` (`failed` or `recovered`) and
//! `atUnixMs`; the exit text (it can hold local paths) and the label are never sent.
//! `ceremony_outcome` has no source yet and is never sent.
//!
//! Events wait in a bounded queue ([`QUEUE_MAX`]; a full queue drops the event and counts it)
//! and one worker thread delivers them in order, to every endpoint that picked the event, through
//! [`super::deliver::deliver`], logging each delivery.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use zeroize::Zeroizing;

use super::deliver::{deliver, payload, DeliveryRecord, Transport};
use super::store::{random_hex, WebhookEvent, WebhookView};

/// Automatic webhook delivery (lanes/L6 WP17). On (L6-WP17d, owner 2026-12-12 for RC2): only the
/// member's own endpoints that picked `node_state` or `cluster_health` receive anything, each post
/// signed and checked against the save-time URL rules again. The runtime proof the lane set (a
/// release build's recorded delivery to a test endpoint with its signature verified) is an RC2
/// QA step (docs/WEBHOOKS.md). Row in `release/flags.json` (L0-WP09i): lane L6, default true,
/// sign-off none.
// @flag WEBHOOKS
pub(crate) const WEBHOOKS: bool = true;

/// Whether automatic delivery is on for this run. A debug build can turn it on with
/// `CITRATE_WEBHOOKS=1`; a release build reads only the compiled flag.
pub(crate) fn webhooks_enabled() -> bool {
    #[cfg(debug_assertions)]
    if std::env::var("CITRATE_WEBHOOKS").is_ok_and(|v| v == "1") {
        return true;
    }
    WEBHOOKS
}

/// `node_state` data fields.
pub(crate) const NODE_STATE_FIELDS: [&str; 3] = ["service", "state", "atUnixMs"];
/// `cluster_health` data fields.
pub(crate) const CLUSTER_HEALTH_FIELDS: [&str; 3] = ["service", "state", "atUnixMs"];
/// Events waiting for the worker at most.
pub(crate) const QUEUE_MAX: usize = 64;

/// One app event ready for delivery.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SourcedEvent {
    pub(crate) event: WebhookEvent,
    pub(crate) data: serde_json::Value,
}

/// The wire name of `e` (the same as its serde form).
pub(crate) fn event_name(e: WebhookEvent) -> &'static str {
    match e {
        WebhookEvent::CeremonyOutcome => "ceremony_outcome",
        WebhookEvent::NodeState => "node_state",
        WebhookEvent::ClusterHealth => "cluster_health",
    }
}

fn fields(e: WebhookEvent) -> &'static [&'static str] {
    match e {
        WebhookEvent::NodeState => &NODE_STATE_FIELDS,
        WebhookEvent::ClusterHealth => &CLUSTER_HEALTH_FIELDS,
        WebhookEvent::CeremonyOutcome => &[],
    }
}

/// The webhook event a `sidecars://alert` payload is, if any.
pub(crate) fn from_sidecar_alert(payload: &str) -> Option<SourcedEvent> {
    let v: serde_json::Value = serde_json::from_str(payload).ok()?;
    let event = match v.get("id")?.as_str()? {
        "node" => WebhookEvent::NodeState,
        "cluster" => WebhookEvent::ClusterHealth,
        _ => return None,
    };
    let state = match v.get("kind")?.as_str()? {
        k @ ("failed" | "recovered") => k,
        _ => return None,
    };
    let at = v.get("atUnixMs")?.as_u64()?;
    let service = v.get("id")?.as_str()?;
    Some(SourcedEvent {
        event,
        data: json!({ "service": service, "state": state, "atUnixMs": at }),
    })
}

/// Deliver `ev` to every endpoint in `endpoints` that picked it, each with its own delivery id.
/// `secret_for` reads an endpoint's signing secret by id; one that is missing is logged as a
/// failed delivery and nothing is posted to that endpoint.
pub(crate) fn dispatch(
    transport: &dyn Transport,
    endpoints: &[WebhookView],
    secret_for: impl Fn(&str) -> Option<Zeroizing<String>>,
    ev: &SourcedEvent,
    now: u64,
    mut sleep: impl FnMut(Duration),
) -> Vec<DeliveryRecord> {
    let name = event_name(ev.event);
    let mut out = Vec::new();
    for ep in endpoints.iter().filter(|e| e.events.contains(&ev.event)) {
        let id = random_hex(16);
        let Some(secret) = secret_for(&ep.id) else {
            out.push(DeliveryRecord {
                id,
                endpoint_id: ep.id.clone(),
                event: name.to_string(),
                at: now,
                attempts: 0,
                ok: false,
                status: None,
                error: Some(
                    "this endpoint's signing secret is missing from the keychain; remove it and add it again"
                        .into(),
                ),
            });
            continue;
        };
        let body = payload(name, &id, now, ev.data.clone(), fields(ev.event));
        out.push(deliver(
            transport, ep, &secret, name, &id, &body, now, &mut sleep,
        ));
    }
    out
}

/// The bounded hand-off from the event listener to the worker.
pub(crate) struct EventQueue {
    tx: SyncSender<SourcedEvent>,
    dropped: Arc<AtomicU64>,
}

impl EventQueue {
    pub(crate) fn new() -> (Self, Receiver<SourcedEvent>) {
        let (tx, rx) = sync_channel(QUEUE_MAX);
        (
            EventQueue {
                tx,
                dropped: Arc::new(AtomicU64::new(0)),
            },
            rx,
        )
    }

    /// Queue `ev` without waiting. `false`: the queue was full (or the worker is gone) and the
    /// event was dropped.
    pub(crate) fn offer(&self, ev: SourcedEvent) -> bool {
        match self.tx.try_send(ev) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    pub(crate) fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Start automatic delivery when the flag is on: listen for sidecar alerts and run the worker.
pub(crate) fn start<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    use tauri::Listener;
    if !webhooks_enabled() {
        return;
    }
    let (queue, rx) = EventQueue::new();
    let worker_app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("webhook-delivery".into())
        .spawn(move || {
            while let Ok(ev) = rx.recv() {
                deliver_now(&worker_app, &ev);
            }
        });
    if let Err(e) = spawned {
        eprintln!("[webhooks] the delivery worker did not start: {e}");
        return;
    }
    app.listen_any(crate::services::ALERT_EVENT, move |e| {
        if let Some(ev) = from_sidecar_alert(e.payload()) {
            if !queue.offer(ev) {
                eprintln!(
                    "[webhooks] delivery queue full; {} event(s) dropped",
                    queue.dropped()
                );
            }
        }
    });
}

fn deliver_now<R: tauri::Runtime>(app: &tauri::AppHandle<R>, ev: &SourcedEvent) {
    use crate::mcp_servers::SecretStore as _;
    let endpoints = {
        let _g = super::LOCK.lock().unwrap_or_else(|e| e.into_inner());
        match super::os_store(app).and_then(|s| s.list()) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("[webhooks] the endpoint list could not be read: {e}");
                return;
            }
        }
    };
    let records = dispatch(
        &super::deliver::LiveTransport,
        &endpoints,
        |id| {
            crate::mcp_servers::OsSecretStore
                .get(&super::store::secret_account(id))
                .ok()
                .flatten()
        },
        ev,
        super::store::unix_now(),
        std::thread::sleep,
    );
    let Ok(dir) = super::webhooks_dir(app) else {
        return;
    };
    let _g = super::LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let log = super::deliver::DeliveryLog::new(dir);
    for r in records {
        if let Err(e) = log.push(r) {
            eprintln!("[webhooks] {e}");
        }
    }
}
