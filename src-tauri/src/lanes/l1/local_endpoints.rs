//! L1-WP11 part 1 (planset v060, lanes/L1_AGENT_RUNTIME.md WP11): local model endpoints, the
//! member's own loopback model servers (for example a local Ollama) that an agent Core spawned may
//! use. Part 2b adds the proxy route scope (`model_proxy::RouteScope::LocalAgent`, minted for a
//! lock agent by `agent_auth::mint_local_agent_route`, with no key) and its forwarder
//! (`lanes::l1::local_forward`). No ACP launch mints a local route yet, and no command adds an
//! endpoint yet, so nothing is sent to a local endpoint in a running app.
//!
//! Rules (fail closed):
//! - the host is exactly `127.0.0.1` or `[::1]`, or the name `localhost` (any case, one trailing
//!   dot allowed), which is mapped to `127.0.0.1` here and never looked up, so DNS cannot rebind
//!   it. Every other address (LAN, link-local, unspecified, CGNAT, other 127/8 addresses, IPv4
//!   mapped IPv6) and every other name is refused;
//! - `http` only (a loopback server has no certificate to check), an explicit non-zero port, no
//!   user info, query or fragment;
//! - an endpoint is usable only after the member confirms its exact URL (an echo of what was
//!   added); adding it again with another URL makes it unconfirmed again;
//! - never one of Core's own loopback services ([`core_ports`]): the fixed binds (node RPC 8545,
//!   WS 8546 and P2P 30303; the bundled kubo's API 5001, or its `CITRATE_KUBO_API` override, its
//!   gateway 48080 and swarm 4001; node MCP 47204, Hermes control 19700, node-agent supervision
//!   19600, llama-server 18080, the embedder 18085, comms 8787/8788, the OAuth loopback 8975,
//!   device pairing 4210) and every port Core binds at run time (the model proxy, the MCP
//!   gateway), so the proxy can never be a deputy into them (#1099 and #1176 reviews);
//! - the stored file is checked again on every read, so a file edited outside Core cannot turn a
//!   confirmed endpoint into a LAN or public host.
//!
//! The custom (cloud) endpoint rules (`provider_egress::check_custom_host`) are unchanged and still
//! refuse every local host (CH-7).
//!
//! Data source (Rule 7): the member's entries in `<app data>/providers/local_endpoints.json`
//! (written `0600`, atomically). URLs and model names only: no key is ever stored or read for a
//! local endpoint.

// add/confirm/remove are reached only from tests until the local_endpoint_* commands land.
#![cfg_attr(not(test), allow(dead_code))]

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Core's fixed loopback binds, with where each one is set.
const CORE_FIXED_PORTS: [(u16, &str); 15] = [
    (8545, "the node RPC (node.rs)"),
    (8546, "the node WebSocket RPC (node.rs)"),
    (30303, "the node's P2P port (node.rs)"),
    (
        5001,
        "the bundled kubo's RPC API (storage::DEFAULT_KUBO_API)",
    ),
    (
        48080,
        "the bundled kubo's gateway (ipfs.rs GATEWAY_MULTIADDR)",
    ),
    (4001, "the bundled kubo's swarm (kubo's default)"),
    (crate::node_mcp_http::DEFAULT_PORT, "the node MCP server"),
    (
        19700,
        "the Hermes control port (hermes::HERMES_CONTROL_ADDR)",
    ),
    (19600, "node-agent supervision (agent::SUPERVISION_ADDR)"),
    (crate::serve::DEFAULT_LLAMA_PORT, "Core's llama-server"),
    (crate::embed_serve::EMBED_PORT, "Core's embedder"),
    (8787, "comms"),
    (8788, "comms"),
    (
        crate::connections::OAUTH_LOOPBACK_PORT,
        "the OAuth sign-in loopback",
    ),
    (crate::fleet::PAIRING_PORT, "device pairing"),
];

/// Ports Core bound at run time, with a count per port (two holders may share one in tests).
fn runtime_ports() -> &'static Mutex<std::collections::BTreeMap<u16, usize>> {
    static PORTS: OnceLock<Mutex<std::collections::BTreeMap<u16, usize>>> = OnceLock::new();
    PORTS.get_or_init(Default::default)
}

/// Held while Core serves on a run-time port; dropping it releases the port.
#[must_use = "the port is Core's own only while this is held"]
pub(crate) struct CorePortGuard(u16);

impl Drop for CorePortGuard {
    fn drop(&mut self) {
        let mut m = runtime_ports().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(n) = m.get_mut(&self.0) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                m.remove(&self.0);
            }
        }
    }
}

/// Records that Core serves on loopback `port` (the model proxy, the MCP gateway) until the guard
/// drops. A server that runs for the whole process can `std::mem::forget` it.
pub(crate) fn register_core_port(port: u16) -> CorePortGuard {
    *runtime_ports()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(port)
        .or_default() += 1;
    CorePortGuard(port)
}

/// Every loopback port Core itself serves on now: the fixed binds and the run-time ones.
pub(crate) fn core_ports() -> Vec<u16> {
    let mut v: Vec<u16> = CORE_FIXED_PORTS.iter().map(|(p, _)| *p).collect();
    v.extend(
        runtime_ports()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keys()
            .copied(),
    );
    v
}

/// The port of a `CITRATE_KUBO_API` override (`storage::KUBO_API_ENV`): where Core's kubo API is
/// then served instead of 5001.
pub(crate) fn kubo_api_override_port(v: &str) -> Option<u16> {
    url::Url::parse(v.trim()).ok()?.port_or_known_default()
}

/// Refuses a port Core itself serves on.
fn check_not_core_port(port: u16) -> Result<(), String> {
    if std::env::var(crate::storage::KUBO_API_ENV)
        .ok()
        .and_then(|v| kubo_api_override_port(&v))
        == Some(port)
    {
        return Err(format!(
            "port {port} is Core's own service (the kubo API, {}), never a local model endpoint",
            crate::storage::KUBO_API_ENV
        ));
    }
    if let Some((_, what)) = CORE_FIXED_PORTS.iter().find(|(p, _)| *p == port) {
        return Err(format!(
            "port {port} is Core's own service ({what}), never a local model endpoint"
        ));
    }
    if runtime_ports()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains_key(&port)
    {
        return Err(format!(
            "port {port} is Core's own service (a port Core serves on now), never a local model endpoint"
        ));
    }
    Ok(())
}

/// The store's file name inside the providers folder.
pub(crate) const STORE_FILE: &str = "local_endpoints.json";
/// At most this many local endpoints.
pub(crate) const MAX_LOCAL_ENDPOINTS: usize = 16;
/// At most this many model ids per endpoint.
const MAX_MODELS: usize = 64;
/// The id prefix of every local endpoint (never `custom-`, so the two kinds cannot be confused).
const ID_PREFIX: &str = "local-";

/// Where a confirmed local endpoint is: a loopback socket address and its base path (`/v1`, or
/// empty), with no trailing slash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalTarget {
    pub addr: SocketAddr,
    pub path: String,
}

/// One member-added local endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LocalEndpoint {
    pub id: String,
    pub base_url: String,
    pub models: Vec<String>,
    /// The member confirmed this exact URL. Unconfirmed: no route may use it.
    pub confirmed: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoreFile {
    version: u32,
    endpoints: Vec<LocalEndpoint>,
}

/// The loopback target of `base_url`, or why it is not one (see the module rules).
pub(crate) fn check_local_host(base_url: &str) -> Result<LocalTarget, String> {
    let u = url::Url::parse(base_url).map_err(|e| format!("{base_url:?} is not a URL: {e}"))?;
    if u.scheme() != "http" {
        return Err("a local endpoint uses http on a loopback address".into());
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("a local endpoint URL carries no user name or password".into());
    }
    if u.query().is_some() || u.fragment().is_some() {
        return Err("a local endpoint URL has no query or fragment".into());
    }
    let ip = match u.host() {
        Some(url::Host::Ipv4(v4)) if v4 == Ipv4Addr::LOCALHOST => IpAddr::V4(v4),
        Some(url::Host::Ipv6(v6)) if v6 == Ipv6Addr::LOCALHOST => IpAddr::V6(v6),
        Some(url::Host::Domain(name)) if is_localhost_name(name) => IpAddr::V4(Ipv4Addr::LOCALHOST),
        _ => {
            return Err(
                "a local endpoint must be on this device's loopback address (127.0.0.1, [::1] or localhost)"
                    .into(),
            )
        }
    };
    // `port()` is None both for a missing port and for the scheme's default (80), so a default
    // port is refused too: the member names the port their server listens on.
    let port = u
        .port()
        .filter(|p| *p != 0)
        .ok_or("a local endpoint needs its server's port (for example :11434)")?;
    check_not_core_port(port)?;
    let path = u.path().trim_end_matches('/').to_string();
    Ok(LocalTarget {
        addr: SocketAddr::new(ip, port),
        path,
    })
}

/// `localhost` itself (any case, one trailing dot), never a name that only contains it.
fn is_localhost_name(name: &str) -> bool {
    let n = name.strip_suffix('.').unwrap_or(name);
    n.eq_ignore_ascii_case("localhost")
}

fn check_id(id: &str) -> Result<(), String> {
    let rest = id.strip_prefix(ID_PREFIX).unwrap_or("");
    let ok = id.len() <= 64
        && !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{id:?} is not a local endpoint id (local-<a-z, 0-9, ->, at most 64)"
        ))
    }
}

fn check_models(models: &[String]) -> Result<(), String> {
    if models.is_empty() || models.len() > MAX_MODELS {
        return Err(format!(
            "a local endpoint lists 1 to {MAX_MODELS} model ids"
        ));
    }
    if models
        .iter()
        .any(|m| m.is_empty() || m.len() > 200 || m.chars().any(char::is_control))
    {
        return Err("a model id is 1 to 200 printable characters".into());
    }
    Ok(())
}

/// The member's local endpoints, in `<dir>/local_endpoints.json`. One writer at a time in this
/// process; every read parses and checks the file again.
pub(crate) struct LocalEndpoints {
    path: PathBuf,
    lock: Mutex<()>,
}

impl LocalEndpoints {
    /// The store in the providers folder `dir` (`<app data>/providers`).
    pub(crate) fn new(dir: &Path) -> LocalEndpoints {
        LocalEndpoints {
            path: dir.join(STORE_FILE),
            lock: Mutex::new(()),
        }
    }

    fn read(&self) -> Result<StoreFile, String> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice::<StoreFile>(&bytes)
                .map_err(|e| format!("{STORE_FILE} is not readable: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(StoreFile {
                version: 1,
                endpoints: vec![],
            }),
            Err(e) => Err(format!("{STORE_FILE}: {e}")),
        }
    }

    fn write(&self, f: &StoreFile) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(f).map_err(|e| e.to_string())?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        crate::hermes_mcp::write_private(&self.path, &bytes)
            .map_err(|e| format!("{STORE_FILE}: {e}"))
    }

    /// Every stored endpoint. A file that does not parse is an error, never an empty list.
    pub(crate) fn list(&self) -> Result<Vec<LocalEndpoint>, String> {
        Ok(self.read()?.endpoints)
    }

    /// Adds (or replaces) endpoint `id`, unconfirmed.
    pub(crate) fn add(
        &self,
        id: &str,
        base_url: &str,
        models: &[String],
    ) -> Result<LocalEndpoint, String> {
        check_id(id)?;
        check_local_host(base_url)?;
        check_models(models)?;
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut f = self.read()?;
        f.endpoints.retain(|e| e.id != id);
        if f.endpoints.len() >= MAX_LOCAL_ENDPOINTS {
            return Err(format!(
                "at most {MAX_LOCAL_ENDPOINTS} local endpoints; remove one first"
            ));
        }
        let ep = LocalEndpoint {
            id: id.to_string(),
            base_url: base_url.to_string(),
            models: models.to_vec(),
            confirmed: false,
        };
        f.version = 1;
        f.endpoints.push(ep.clone());
        self.write(&f)?;
        Ok(ep)
    }

    /// Confirms endpoint `id` when `base_url_echo` is exactly the URL that was added.
    pub(crate) fn confirm(&self, id: &str, base_url_echo: &str) -> Result<LocalEndpoint, String> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut f = self.read()?;
        let ep = f
            .endpoints
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("no local endpoint {id:?}"))?;
        if ep.base_url != base_url_echo {
            return Err(format!(
                "{id}: the confirmation does not repeat the endpoint's URL; not confirmed"
            ));
        }
        check_local_host(&ep.base_url)?;
        ep.confirmed = true;
        let out = ep.clone();
        self.write(&f)?;
        Ok(out)
    }

    /// Removes endpoint `id` (no error when it is not there).
    pub(crate) fn remove(&self, id: &str) -> Result<(), String> {
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut f = self.read()?;
        let before = f.endpoints.len();
        f.endpoints.retain(|e| e.id != id);
        if f.endpoints.len() != before {
            self.write(&f)?;
        }
        Ok(())
    }

    /// The loopback target of confirmed endpoint `id`; its URL is checked again here.
    pub(crate) fn target(&self, id: &str) -> Result<LocalTarget, String> {
        let ep = self
            .read()?
            .endpoints
            .into_iter()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("no local endpoint {id:?}"))?;
        if !ep.confirmed {
            return Err(format!("{id}: not confirmed by the member; not used"));
        }
        check_local_host(&ep.base_url)
    }
}

#[cfg(test)]
#[path = "local_endpoints_tests.rs"]
mod tests;
