//! L6-WP17a: the member's webhook endpoints (lanes/L6 WP17, docs/WEBHOOKS.md).
//!
//! Data source (Rule 7): `<app local data>/webhooks/endpoints.json` (0600, rewritten atomically,
//! never holds a secret) and one OS keychain item per endpoint, `webhook-secret:<id>`, holding its
//! signing secret. The secret is generated here, returned once by [`WebhookStore::add`] and never
//! returned again.
//!
//! An add writes the keychain item first and then the file, removing the item if the file write
//! fails. A remove rewrites the file first and then deletes the item; an item left behind by a
//! failed delete is unreferenced (ids are random), so it is never read.
//!
//! The URL rules here are checked when an endpoint is saved. WP17b checks them again at delivery
//! time, against the resolved address, since a name can resolve to an internal address later.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::mcp_servers::SecretStore;

/// The endpoints file in the webhooks dir.
pub(crate) const ENDPOINTS_FILE: &str = "endpoints.json";
/// Keychain account prefix for a signing secret; see [`secret_account`].
pub(crate) const SECRET_ACCOUNT_PREFIX: &str = "webhook-secret:";
pub(crate) const MAX_ENDPOINTS: usize = 16;
pub(crate) const MAX_URL: usize = 2048;
const FILE_VERSION: u32 = 1;

/// The events an endpoint can ask for. WP17b names each event's source and fields in
/// docs/WEBHOOKS.md before it delivers any.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WebhookEvent {
    CeremonyOutcome,
    NodeState,
    ClusterHealth,
}

/// One saved endpoint, as stored and as shown. It has no secret field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WebhookView {
    pub(crate) id: String,
    pub(crate) url: String,
    pub(crate) events: Vec<WebhookEvent>,
    /// Unix seconds.
    pub(crate) created_at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EndpointsFile {
    version: u32,
    endpoints: Vec<WebhookView>,
}

/// What an add returns: the endpoint and its signing secret, shown to the member this once.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WebhookAdded {
    pub(crate) endpoint: WebhookView,
    #[serde(serialize_with = "ser_secret")]
    pub(crate) secret_once: Zeroizing<String>,
}

/// Debug never prints the secret.
impl std::fmt::Debug for WebhookAdded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebhookAdded")
            .field("endpoint", &self.endpoint)
            .field("secret_once", &"<redacted>")
            .finish()
    }
}

fn ser_secret<S: serde::Serializer>(v: &Zeroizing<String>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(v)
}

/// The keychain account of an endpoint's signing secret: `webhook-secret:<id>`.
pub(crate) fn secret_account(id: &str) -> String {
    format!("{SECRET_ACCOUNT_PREFIX}{id}")
}

pub(crate) fn random_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut b = Zeroizing::new(vec![0u8; bytes]);
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(&*b)
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

const LOCAL: &str = "addresses on this computer are refused";
const LINK_LOCAL: &str = "link-local addresses are refused";
const METADATA: &str = "cloud metadata addresses are refused";
const MULTICAST: &str = "multicast and broadcast addresses are refused";

/// Names that reach a cloud instance's metadata service.
const METADATA_NAMES: &[&str] = &[
    "metadata",
    "metadata.google.internal",
    "metadata.goog",
    "instance-data",
    "instance-data.ec2.internal",
];

fn v4_problem(ip: Ipv4Addr) -> Option<&'static str> {
    if ip.is_loopback() || ip.is_unspecified() || ip.octets()[0] == 0 {
        Some(LOCAL)
    } else if ip == Ipv4Addr::new(169, 254, 169, 254)
        || ip == Ipv4Addr::new(100, 100, 100, 200)
        || ip == Ipv4Addr::new(168, 63, 129, 16)
    {
        Some(METADATA)
    } else if ip.is_link_local() {
        Some(LINK_LOCAL)
    } else if ip.is_multicast() || ip.is_broadcast() {
        Some(MULTICAST)
    } else {
        None
    }
}

fn v6_problem(ip: Ipv6Addr) -> Option<&'static str> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return v4_problem(v4);
    }
    let seg = ip.segments();
    // NAT64 well-known prefix 64:ff9b::/96 carries an IPv4 address in its last 32 bits.
    if seg[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let o = ip.octets();
        return v4_problem(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
    }
    if ip.is_loopback() || ip.is_unspecified() {
        return Some(LOCAL);
    }
    // The deprecated IPv4-compatible form ::a.b.c.d is checked as its IPv4 address.
    if seg[..6] == [0, 0, 0, 0, 0, 0] {
        let o = ip.octets();
        return v4_problem(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
    }
    if seg == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254] {
        Some(METADATA)
    } else if seg[0] & 0xffc0 == 0xfe80 {
        Some(LINK_LOCAL)
    } else if ip.is_multicast() {
        Some(MULTICAST)
    } else {
        None
    }
}

/// Why an address cannot receive a webhook (L6-WP17b checks every resolved address with it), if
/// it cannot. The same rules as a literal address in a saved URL.
pub(crate) fn ip_problem(ip: std::net::IpAddr) -> Option<&'static str> {
    match ip {
        std::net::IpAddr::V4(v) => v4_problem(v),
        std::net::IpAddr::V6(v) => v6_problem(v),
    }
}

/// Why `raw` cannot be a webhook endpoint, or its canonical form. Only `https`, no credentials,
/// and not an address on this computer, a link-local address or a cloud metadata address.
pub(crate) fn canonical_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.len() > MAX_URL {
        return Err(format!("the URL is longer than {MAX_URL} characters"));
    }
    let url = url::Url::parse(raw).map_err(|_| "this is not a valid URL".to_string())?;
    if url.scheme() != "https" {
        return Err("webhook endpoints must use https://; plain http is not accepted".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("credentials in the URL are not allowed".into());
    }
    let problem = match url.host() {
        None => return Err("the URL has no host".into()),
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            if d == "localhost" || d.ends_with(".localhost") {
                Some(LOCAL)
            } else if METADATA_NAMES.contains(&d.as_str()) {
                Some(METADATA)
            } else {
                None
            }
        }
        Some(url::Host::Ipv4(ip)) => v4_problem(ip),
        Some(url::Host::Ipv6(ip)) => v6_problem(ip),
    };
    match problem {
        Some(p) => Err(p.to_string()),
        None => Ok(url.to_string()),
    }
}

/// The member's webhook endpoints in one dir, secrets in `secrets`.
pub(crate) struct WebhookStore {
    dir: PathBuf,
    secrets: Arc<dyn SecretStore>,
}

impl WebhookStore {
    pub(crate) fn new(dir: PathBuf, secrets: Arc<dyn SecretStore>) -> Self {
        Self { dir, secrets }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(ENDPOINTS_FILE)
    }

    /// Absent file: no endpoints. A file that does not parse is an error and is left as found.
    fn read(&self) -> Result<Vec<WebhookView>, String> {
        let text = match std::fs::read_to_string(self.path()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("the webhook list could not be read: {e}")),
        };
        let file: EndpointsFile = serde_json::from_str(&text).map_err(|e| {
            format!("the webhook list file is not valid ({e}); it was left as found")
        })?;
        if file.version != FILE_VERSION {
            return Err(format!(
                "the webhook list file has version {}, this app reads version {FILE_VERSION}",
                file.version
            ));
        }
        Ok(file.endpoints)
    }

    fn write(&self, endpoints: Vec<WebhookView>) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
        }
        let file = EndpointsFile {
            version: FILE_VERSION,
            endpoints,
        };
        let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        crate::hermes_mcp::write_private(&self.path(), text.as_bytes())
            .map_err(|e| format!("the webhook list could not be saved: {e}"))
    }

    pub(crate) fn list(&self) -> Result<Vec<WebhookView>, String> {
        self.read()
    }

    /// Save an endpoint for `events` and return it with its new signing secret.
    pub(crate) fn add(
        &self,
        url: &str,
        events: &[WebhookEvent],
        now: u64,
    ) -> Result<WebhookAdded, String> {
        let url = canonical_url(url)?;
        let mut events = events.to_vec();
        events.sort();
        events.dedup();
        if events.is_empty() {
            return Err("choose at least one event for this endpoint".into());
        }
        let mut endpoints = self.read()?;
        if endpoints.len() >= MAX_ENDPOINTS {
            return Err(format!(
                "at most {MAX_ENDPOINTS} webhook endpoints; remove one first"
            ));
        }
        if endpoints.iter().any(|e| e.url == url) {
            return Err("this endpoint is already saved".into());
        }
        let endpoint = WebhookView {
            id: random_hex(16),
            url,
            events,
            created_at: now,
        };
        let hex = Zeroizing::new(random_hex(32));
        let secret = Zeroizing::new(format!("whsec_{}", hex.as_str()));
        let account = secret_account(&endpoint.id);
        self.secrets.set(&account, &secret).map_err(|_| {
            "the system keychain could not save the signing secret, so nothing was saved; try again"
                .to_string()
        })?;
        endpoints.push(endpoint.clone());
        if let Err(e) = self.write(endpoints) {
            let _ = self.secrets.delete(&account);
            return Err(e);
        }
        Ok(WebhookAdded {
            endpoint,
            secret_once: secret,
        })
    }

    /// Remove endpoint `id` and its secret. `Ok(false)`: no such endpoint.
    pub(crate) fn remove(&self, id: &str) -> Result<bool, String> {
        if !valid_id(id) {
            return Err("not a webhook endpoint id".into());
        }
        let mut endpoints = self.read()?;
        let before = endpoints.len();
        endpoints.retain(|e| e.id != id);
        if endpoints.len() == before {
            return Ok(false);
        }
        self.write(endpoints)?;
        let _ = self.secrets.delete(&secret_account(id));
        Ok(true)
    }
}

pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
