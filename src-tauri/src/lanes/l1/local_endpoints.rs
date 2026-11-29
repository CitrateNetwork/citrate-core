//! L1-WP11 part 1 (planset v060, lanes/L1_AGENT_RUNTIME.md WP11): local model endpoints, the
//! member's own loopback model servers (for example a local Ollama) that an agent Core spawned may
//! use. Part 2 adds the proxy route scope (`RouteScope::LocalAgent`) that forwards to them with no
//! key; nothing routes to a local endpoint yet.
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
//! - the stored file is checked again on every read, so a file edited outside Core cannot turn a
//!   confirmed endpoint into a LAN or public host.
//!
//! The custom (cloud) endpoint rules (`provider_egress::check_custom_host`) are unchanged and still
//! refuse every local host (CH-7).
//!
//! Data source (Rule 7): the member's entries in `<app data>/providers/local_endpoints.json`
//! (written `0600`, atomically). URLs and model names only: no key is ever stored or read for a
//! local endpoint.

// Nothing calls this outside its tests until part 2 (the proxy route scope) lands.
#![cfg_attr(not(test), allow(dead_code))]

use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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
