//! L6-WP11d (WP11b part 2b): the health check of a remote MCP connection, for `connector_health`.
//!
//! It is the unauthenticated MCP `initialize` probe ([`Request::Probe`]) through the hardened
//! client ([`http::send`]: https only, public addresses only, pinned, no redirects, 10 s), the same
//! request discovery starts with. No token is ever sent: a server that answers a 2xx, or a 401
//! with a Bearer challenge (asking for sign-in), is answering. Data source (Rule 7): the server's
//! answer to that probe.

use super::http::{self, McpHttp, Request};
use std::time::Instant;

/// What the probe found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Health {
    pub ok: bool,
    /// Round trip of the probe; `None` when nothing was sent or nothing came back.
    pub latency_ms: Option<u64>,
    /// Why the server is not answering, in member words.
    pub error: Option<String>,
}

/// Probe `endpoint` once, without a credential.
pub(crate) fn probe(net: &dyn McpHttp, endpoint: &url::Url) -> Health {
    let start = Instant::now();
    match http::send(net, endpoint, Request::Probe) {
        Ok(r) => {
            let latency_ms = Some(u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX));
            let challenge = r
                .www_authenticate
                .as_deref()
                .is_some_and(|w| w.trim_start().to_ascii_lowercase().starts_with("bearer"));
            let ok = (200..300).contains(&r.status) || (r.status == 401 && challenge);
            Health {
                ok,
                latency_ms,
                error: (!ok).then(|| format!("The server answered HTTP {}", r.status)),
            }
        }
        Err(e) => Health {
            ok: false,
            latency_ms: None,
            error: Some(e.to_string()),
        },
    }
}
