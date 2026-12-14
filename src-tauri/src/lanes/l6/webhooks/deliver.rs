//! L6-WP17b: signed webhook delivery (lanes/L6 WP17, docs/WEBHOOKS.md).
//!
//! Data source (Rule 7): the saved endpoint and its keychain secret ([`super::store`]), the event
//! body the caller built with [`payload`] (only the fields its allowlist names), and the delivery
//! log `<app local data>/webhooks/deliveries.json` (0600, newest first, at most [`MAX_LOG`], no
//! body and no secret).
//!
//! One delivery: the saved URL is checked again with the save rules, the host is resolved once and
//! EVERY answer is checked with [`super::store::ip_problem`] (a name can point inside later), then
//! each attempt connects only to those addresses. The body is signed as
//! `X-Citrate-Signature: t=<unix>,v1=<hex HMAC-SHA256(secret, "<t>.<body>")>`, the key being the
//! whole secret string. No redirect is followed (a 3xx fails the delivery). A network error, a
//! timeout, a 429 or a 5xx is retried [`MAX_ATTEMPTS`]` - 1` times after [`BACKOFF`]; any other
//! status ends it. Each attempt has a [`TIMEOUT`] deadline.

use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::store::{canonical_url, ip_problem, WebhookView};

pub(crate) const SIGNATURE_HEADER: &str = "X-Citrate-Signature";
/// One try and three retries.
pub(crate) const MAX_ATTEMPTS: u32 = 4;
/// The wait before each retry.
pub(crate) const BACKOFF: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(4),
    Duration::from_secs(16),
];
/// Per-attempt deadline, connect to last byte.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);
/// The delivery log keeps this many records.
pub(crate) const MAX_LOG: usize = 50;
pub(crate) const LOG_FILE: &str = "deliveries.json";
const LOG_VERSION: u32 = 1;
const USER_AGENT: &str = "Citrate-Core-Webhooks/0.6";

/// What one post came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Attempt {
    /// The endpoint answered with this status (a 3xx is never followed).
    Status(u16),
    Timeout,
    Network,
}

/// The network seam. Production is [`LiveTransport`]; tests script it.
pub(crate) trait Transport: Send + Sync {
    /// Resolve `host` once; every answer is checked before any post.
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, String>;
    /// POST `body` to `url`, connecting only to `pinned` (never resolving again).
    fn post(
        &self,
        url: &url::Url,
        pinned: &[IpAddr],
        headers: &[(&str, String)],
        body: &str,
    ) -> Attempt;
}

/// One delivery, as logged and shown. No body, no secret, no URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DeliveryRecord {
    pub(crate) id: String,
    pub(crate) endpoint_id: String,
    pub(crate) event: String,
    /// Unix seconds of the first attempt.
    pub(crate) at: u64,
    /// Posts made (0 when it was refused before any).
    pub(crate) attempts: u32,
    pub(crate) ok: bool,
    /// The last status the endpoint answered, if any.
    pub(crate) status: Option<u16>,
    /// Why it failed, in member words.
    pub(crate) error: Option<String>,
}

type HmacSha256 = hmac::Hmac<sha2::Sha256>;

/// The signature header value for `body` sent at `t`.
pub(crate) fn sign(secret: &str, t: u64, body: &str) -> String {
    use hmac::Mac as _;
    // HMAC takes a key of any length, so this never fails.
    let mut m = match <HmacSha256 as hmac::Mac>::new_from_slice(secret.as_bytes()) {
        Ok(m) => m,
        Err(_) => return format!("t={t},v1="),
    };
    m.update(t.to_string().as_bytes());
    m.update(b".");
    m.update(body.as_bytes());
    format!("t={t},v1={}", hex::encode(m.finalize().into_bytes()))
}

/// The event body: `{ id, type, createdAt, data }`, `data` holding only the `allowed` fields of
/// `source` that it has (docs/WEBHOOKS.md lists each event's fields and their source).
pub(crate) fn payload(
    event: &str,
    delivery_id: &str,
    created_at: u64,
    source: serde_json::Value,
    allowed: &[&str],
) -> String {
    let mut data = serde_json::Map::new();
    if let serde_json::Value::Object(mut src) = source {
        for k in allowed {
            if let Some(v) = src.remove(*k) {
                data.insert((*k).to_string(), v);
            }
        }
    }
    serde_json::json!({
        "id": delivery_id,
        "type": event,
        "createdAt": created_at,
        "data": data,
    })
    .to_string()
}

fn refused(
    endpoint: &WebhookView,
    event: &str,
    delivery_id: &str,
    now: u64,
    why: impl Into<String>,
) -> DeliveryRecord {
    DeliveryRecord {
        id: delivery_id.to_string(),
        endpoint_id: endpoint.id.clone(),
        event: event.to_string(),
        at: now,
        attempts: 0,
        ok: false,
        status: None,
        error: Some(why.into()),
    }
}

/// Deliver `body` (from [`payload`]) to `endpoint`, signed with `secret`. `sleep` waits between
/// attempts (the real one sleeps; tests record). Never returns the body or the secret.
#[allow(clippy::too_many_arguments)]
pub(crate) fn deliver(
    transport: &dyn Transport,
    endpoint: &WebhookView,
    secret: &str,
    event: &str,
    delivery_id: &str,
    body: &str,
    now: u64,
    mut sleep: impl FnMut(Duration),
) -> DeliveryRecord {
    let url = match canonical_url(&endpoint.url)
        .and_then(|u| url::Url::parse(&u).map_err(|_| "this is not a valid URL".to_string()))
    {
        Ok(u) => u,
        Err(why) => return refused(endpoint, event, delivery_id, now, why),
    };
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs = match url.host() {
        Some(url::Host::Ipv4(ip)) => vec![IpAddr::V4(ip)],
        Some(url::Host::Ipv6(ip)) => vec![IpAddr::V6(ip)],
        Some(url::Host::Domain(d)) => match transport.resolve(d, port) {
            Ok(a) => a,
            Err(_) => {
                return refused(
                    endpoint,
                    event,
                    delivery_id,
                    now,
                    "the endpoint's name does not resolve",
                )
            }
        },
        None => return refused(endpoint, event, delivery_id, now, "the URL has no host"),
    };
    if addrs.is_empty() {
        return refused(
            endpoint,
            event,
            delivery_id,
            now,
            "the endpoint's name does not resolve",
        );
    }
    if let Some(why) = addrs.iter().find_map(|ip| ip_problem(*ip)) {
        return refused(
            endpoint,
            event,
            delivery_id,
            now,
            format!("the endpoint's name now points at a refused address ({why})"),
        );
    }
    let headers = [
        ("Content-Type", "application/json".to_string()),
        ("User-Agent", USER_AGENT.to_string()),
        ("X-Citrate-Event", event.to_string()),
        ("X-Citrate-Delivery", delivery_id.to_string()),
        (SIGNATURE_HEADER, sign(secret, now, body)),
    ];
    let mut status = None;
    let mut error = None;
    let mut attempts = 0;
    while attempts < MAX_ATTEMPTS {
        if attempts > 0 {
            sleep(BACKOFF[(attempts - 1) as usize]);
        }
        attempts += 1;
        let (retry, why) = match transport.post(&url, &addrs, &headers, body) {
            Attempt::Status(s) => {
                status = Some(s);
                match s {
                    200..=299 => {
                        error = None;
                        break;
                    }
                    300..=399 => (
                        false,
                        format!(
                            "the endpoint answered {s}, a redirect; redirects are not followed"
                        ),
                    ),
                    429 | 500..=599 => (true, format!("the endpoint answered {s}")),
                    _ => (false, format!("the endpoint answered {s}")),
                }
            }
            Attempt::Timeout => (true, format!("no answer within {} s", TIMEOUT.as_secs())),
            Attempt::Network => (true, "the endpoint could not be reached".to_string()),
        };
        error = Some(why);
        if !retry {
            break;
        }
    }
    DeliveryRecord {
        id: delivery_id.to_string(),
        endpoint_id: endpoint.id.clone(),
        event: event.to_string(),
        at: now,
        attempts,
        ok: error.is_none(),
        status,
        error,
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LogFile {
    version: u32,
    deliveries: Vec<DeliveryRecord>,
}

/// The delivery log in one dir, newest first, capped at [`MAX_LOG`].
pub(crate) struct DeliveryLog {
    dir: PathBuf,
}

impl DeliveryLog {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(LOG_FILE)
    }

    /// Absent file: no deliveries. A file that does not parse is an error and is left as found.
    pub(crate) fn list(&self) -> Result<Vec<DeliveryRecord>, String> {
        let text = match std::fs::read_to_string(self.path()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("the delivery log could not be read: {e}")),
        };
        let file: LogFile = serde_json::from_str(&text)
            .map_err(|e| format!("the delivery log is not valid ({e}); it was left as found"))?;
        if file.version != LOG_VERSION {
            return Err(format!(
                "the delivery log has version {}, this app reads version {LOG_VERSION}",
                file.version
            ));
        }
        Ok(file.deliveries)
    }

    /// Add `rec` as the newest record, dropping the oldest past [`MAX_LOG`].
    pub(crate) fn push(&self, rec: DeliveryRecord) -> Result<(), String> {
        let mut all = self.list()?;
        all.insert(0, rec);
        all.truncate(MAX_LOG);
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(&LogFile {
            version: LOG_VERSION,
            deliveries: all,
        })
        .map_err(|e| e.to_string())?;
        crate::hermes_mcp::write_private(&self.path(), text.as_bytes())
            .map_err(|e| format!("the delivery log could not be saved: {e}"))
    }
}

/// The production network: ureq over rustls, pinned to the vetted addresses, no redirects, no
/// proxy from the environment, statuses read not raised, the answer body never read.
pub(crate) struct LiveTransport;

impl Transport for LiveTransport {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, String> {
        let host = host.to_string();
        let deadline = std::time::Instant::now() + TIMEOUT;
        crate::connections::mcp_auth::http::resolve_within(deadline, move || {
            use std::net::ToSocketAddrs;
            (host.as_str(), port)
                .to_socket_addrs()
                .map(|a| a.map(|x| x.ip()).collect())
                .map_err(|_| crate::connections::mcp_auth::McpAuthError::Network)
        })
        .map_err(|_| "the endpoint's name does not resolve".to_string())
    }

    fn post(
        &self,
        url: &url::Url,
        pinned: &[IpAddr],
        headers: &[(&str, String)],
        body: &str,
    ) -> Attempt {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .proxy(None)
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build();
        let agent = ureq::Agent::with_parts(
            config,
            ureq::unversioned::transport::DefaultConnector::new(),
            crate::fl_collect::PinnedResolver(crate::fl_collect::pinned_socket_addrs(url, pinned)),
        );
        let mut req = agent.post(url.as_str());
        for (k, v) in headers {
            req = req.header(*k, v.as_str());
        }
        match req.send(body) {
            Ok(resp) => Attempt::Status(resp.status().as_u16()),
            Err(ureq::Error::Timeout(_)) => Attempt::Timeout,
            Err(_) => Attempt::Network,
        }
    }
}
