//! The hardened fetch every MCP authorization request goes through (L6-WP06 step 1): https only,
//! no user info or fragment, no redirect followed (a 3xx is returned as a status), DNS resolved
//! once and every address checked globally reachable ([`is_global_ip`]), the connection pinned to
//! those addresses, one 10 s deadline from before DNS to the last body byte, 64 KiB, no proxy
//! from the environment.
//!
//! The server URL comes from a catalog entry or the member, and every later URL (metadata,
//! endpoints) comes from the server's own documents, so each one is checked here, not trusted.

use super::McpAuthError;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};
use url::Url;
use zeroize::Zeroizing;

/// Cap on any body read (metadata, token answer, registration answer).
pub(crate) const MAX_BODY: u64 = 64 * 1024;

/// Whole-request deadline.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(10);

/// The MCP protocol version sent on the discovery probe.
pub(crate) const PROBE_PROTOCOL_VERSION: &str = "2025-11-25";

/// The unauthenticated `initialize` the discovery probe sends (it carries no member data). The
/// client version is this build's own (`CARGO_PKG_VERSION`), so it never drifts from the release.
pub(crate) const PROBE_BODY: &str = concat!(
    r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"Citrate Core","version":""#,
    env!("CARGO_PKG_VERSION"),
    r#""}}}"#
);

/// One request.
pub(crate) enum Request<'a> {
    Get,
    /// `application/x-www-form-urlencoded`; `basic` is HTTP Basic client authentication
    /// (`client_secret_basic`, encoded by [`basic_auth`]).
    PostForm {
        form: &'a [(&'a str, &'a str)],
        basic: Option<(&'a str, &'a str)>,
    },
    PostJson(&'a str),
    /// The MCP `initialize` probe ([`PROBE_BODY`]) with the MCP `Accept` header. Its answer is
    /// the status and the `WWW-Authenticate` challenge only: the body (an MCP stream that may stay
    /// open, or an error page of any size) is never read, and [`Reply::body`] is empty.
    Probe,
}

/// One answer. The body may hold tokens, so it wipes on drop.
pub(crate) struct Reply {
    pub status: u16,
    pub www_authenticate: Option<String>,
    /// At most [`MAX_BODY`] bytes. Always empty for [`Request::Probe`].
    pub body: Zeroizing<String>,
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reply")
            .field("status", &self.status)
            .field("body", &"<redacted>")
            .finish()
    }
}

/// The network seam. Production is [`LiveHttp`]; tests script it. Both calls share one
/// `deadline`, set before resolution starts.
pub(crate) trait McpHttp: Send + Sync {
    /// Resolve `host` once, giving up at `deadline`. The answer is vetted by [`send`], then
    /// pinned.
    fn resolve(
        &self,
        host: &str,
        port: u16,
        deadline: Instant,
    ) -> Result<Vec<IpAddr>, McpAuthError>;
    /// Send `req` to `url`, connecting only to `pinned` (never resolving again), finishing by
    /// `deadline`.
    fn send(
        &self,
        url: &Url,
        pinned: &[IpAddr],
        req: Request<'_>,
        deadline: Instant,
    ) -> Result<Reply, McpAuthError>;
}

/// Whether `ip` may be contacted: [`crate::fl_collect::is_public_ip`] and, stricter, not in any
/// range the IANA special-purpose registries (RFC 6890 and successors) mark not globally
/// reachable, nor a deprecated or translation range that can reach one.
///
/// IPv4 refused: 0/8, 10/8, 100.64/10, 127/8, 169.254/16, 172.16/12, 192.0.0/24, 192.0.2/24,
/// 192.88.99/24 (deprecated 6to4 relay), 192.168/16, 198.18/15 (benchmarking), 198.51.100/24,
/// 203.0.113/24, 224/4, 240/4 (reserved, broadcast included).
///
/// IPv6: only global unicast 2000::/3 passes (so ::/96 compatible, ::ffff:0:0/96 mapped,
/// 64:ff9b:1::/48 local NAT64, 100::/64 discard, fc00::/7, fe80::/10, fec0::/10 site-local and
/// ff00::/8 are refused), minus 2001::/23 (IETF protocol assignments, Teredo included),
/// 2001:db8::/32 and 3fff::/20 (documentation) and 2002::/16 (6to4). 64:ff9b::/96 (well-known
/// NAT64) passes only when the IPv4 address it carries does.
pub(crate) fn is_global_ip(ip: IpAddr) -> bool {
    if !crate::fl_collect::is_public_ip(ip) {
        return false;
    }
    match ip {
        IpAddr::V4(v) => is_global_v4(v),
        IpAddr::V6(v) => is_global_v6(v),
    }
}

/// IPv4 ranges that are never contacted, as (network, prefix length).
const V4_REFUSED: &[([u8; 4], u32)] = &[
    ([0, 0, 0, 0], 8),
    ([10, 0, 0, 0], 8),
    ([100, 64, 0, 0], 10),
    ([127, 0, 0, 0], 8),
    ([169, 254, 0, 0], 16),
    ([172, 16, 0, 0], 12),
    ([192, 0, 0, 0], 24),
    ([192, 0, 2, 0], 24),
    ([192, 88, 99, 0], 24),
    ([192, 168, 0, 0], 16),
    ([198, 18, 0, 0], 15),
    ([198, 51, 100, 0], 24),
    ([203, 0, 113, 0], 24),
    ([224, 0, 0, 0], 4),
    ([240, 0, 0, 0], 4),
];

fn is_global_v4(v: Ipv4Addr) -> bool {
    let a = u32::from(v);
    !V4_REFUSED.iter().any(|(net, len)| {
        let mask = u32::MAX << (32 - len);
        a & mask == u32::from_be_bytes(*net) & mask
    })
}

fn is_global_v6(v: Ipv6Addr) -> bool {
    let s = v.segments();
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        let o = v.octets();
        return is_global_ip(IpAddr::V4(Ipv4Addr::new(o[12], o[13], o[14], o[15])));
    }
    if s[0] & 0xe000 != 0x2000 {
        return false;
    }
    let ietf = s[0] == 0x2001 && s[1] < 0x0200;
    let doc = (s[0] == 0x2001 && s[1] == 0x0db8) || (s[0] == 0x3fff && s[1] & 0xf000 == 0);
    let six_to_four = s[0] == 0x2002;
    !(ietf || doc || six_to_four)
}

/// Refuse anything but a plain https URL on a global host. A literal IP host must pass
/// [`is_global_ip`]; `localhost` and `*.localhost` are refused by name.
pub(crate) fn check_url(url: &Url) -> Result<(), McpAuthError> {
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(McpAuthError::InsecureUrl);
    }
    match url.host() {
        None => Err(McpAuthError::InsecureUrl),
        Some(url::Host::Ipv4(ip)) if !is_global_ip(IpAddr::V4(ip)) => {
            Err(McpAuthError::PrivateAddress)
        }
        Some(url::Host::Ipv6(ip)) if !is_global_ip(IpAddr::V6(ip)) => {
            Err(McpAuthError::PrivateAddress)
        }
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            if d == "localhost" || d.ends_with(".localhost") {
                Err(McpAuthError::PrivateAddress)
            } else {
                Ok(())
            }
        }
        Some(_) => Ok(()),
    }
}

/// Parse and [`check_url`] a URL taken from a server document.
pub(crate) fn parse_checked(raw: &str) -> Result<Url, McpAuthError> {
    let url = Url::parse(raw).map_err(|_| McpAuthError::InsecureUrl)?;
    check_url(&url)?;
    Ok(url)
}

/// The time left before `deadline`, or `Timeout` when none is.
pub(crate) fn remaining(deadline: Instant) -> Result<Duration, McpAuthError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or(McpAuthError::Timeout)
}

/// A cap on resolver threads still running, including those whose caller already timed out.
/// The system resolver cannot be cancelled, so during a resolver outage every lookup leaves a
/// thread behind until the OS answers; the cap keeps that from growing without bound.
pub(crate) struct ResolverGate {
    running: std::sync::atomic::AtomicUsize,
    max: usize,
}

impl ResolverGate {
    pub(crate) const fn new(max: usize) -> Self {
        ResolverGate {
            running: std::sync::atomic::AtomicUsize::new(0),
            max,
        }
    }

    /// Resolver threads running now (finished ones are not counted).
    pub(crate) fn running(&self) -> usize {
        self.running.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn try_enter(&'static self) -> Option<ResolverSlot> {
        use std::sync::atomic::Ordering;
        let mut now = self.running.load(Ordering::SeqCst);
        loop {
            if now >= self.max {
                return None;
            }
            match self
                .running
                .compare_exchange(now, now + 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return Some(ResolverSlot(self)),
                Err(seen) => now = seen,
            }
        }
    }
}

/// One running resolver thread; released when the thread ends, however late.
struct ResolverSlot(&'static ResolverGate);

impl Drop for ResolverSlot {
    fn drop(&mut self) {
        self.0
            .running
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// At most this many resolver threads at once in the process.
pub(crate) const MAX_RESOLVER_THREADS: usize = 8;

static RESOLVERS: ResolverGate = ResolverGate::new(MAX_RESOLVER_THREADS);

/// Run a blocking resolution `lookup` and wait for it no later than `deadline`. The system
/// resolver cannot be cancelled, so a stalled lookup is left to finish on its own thread; its
/// answer is dropped and the caller gets `Timeout` on time. While [`MAX_RESOLVER_THREADS`]
/// lookups are still running, a new one is refused (`Network`) without starting a thread.
pub(crate) fn resolve_within<F>(deadline: Instant, lookup: F) -> Result<Vec<IpAddr>, McpAuthError>
where
    F: FnOnce() -> Result<Vec<IpAddr>, McpAuthError> + Send + 'static,
{
    resolve_within_gate(&RESOLVERS, deadline, lookup)
}

/// [`resolve_within`] over an explicit gate (tests use their own).
pub(crate) fn resolve_within_gate<F>(
    gate: &'static ResolverGate,
    deadline: Instant,
    lookup: F,
) -> Result<Vec<IpAddr>, McpAuthError>
where
    F: FnOnce() -> Result<Vec<IpAddr>, McpAuthError> + Send + 'static,
{
    let left = remaining(deadline)?;
    let slot = gate.try_enter().ok_or(McpAuthError::Network)?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("mcp-auth-dns".to_string())
        .spawn(move || {
            let _slot = slot;
            // The receiver is gone when the deadline passed first; that answer is unused.
            let _ = tx.send(lookup());
        })
        .map_err(|_| McpAuthError::Network)?;
    match rx.recv_timeout(left) {
        Ok(answer) => answer,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(McpAuthError::Timeout),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(McpAuthError::Network),
    }
}

/// Check `url`, resolve it once, refuse any non-global answer, then send pinned to that answer;
/// the whole request, DNS included, ends within [`TIMEOUT`].
pub(crate) fn send(http: &dyn McpHttp, url: &Url, req: Request<'_>) -> Result<Reply, McpAuthError> {
    send_by(http, url, req, Instant::now() + TIMEOUT)
}

/// [`send`] with an explicit `deadline`, shared by resolution and the request.
pub(crate) fn send_by(
    http: &dyn McpHttp,
    url: &Url,
    req: Request<'_>,
    deadline: Instant,
) -> Result<Reply, McpAuthError> {
    check_url(url)?;
    let addrs = match url.host() {
        Some(url::Host::Ipv4(ip)) => vec![IpAddr::V4(ip)],
        Some(url::Host::Ipv6(ip)) => vec![IpAddr::V6(ip)],
        Some(url::Host::Domain(d)) => {
            http.resolve(d, url.port_or_known_default().unwrap_or(443), deadline)?
        }
        None => return Err(McpAuthError::InsecureUrl),
    };
    if addrs.is_empty() {
        return Err(McpAuthError::Network);
    }
    if addrs.iter().any(|ip| !is_global_ip(*ip)) {
        return Err(McpAuthError::PrivateAddress);
    }
    remaining(deadline)?;
    http.send(url, &addrs, req, deadline)
}

/// The `Authorization` value for `client_secret_basic` (RFC 6749 section 2.3.1): the client id
/// and secret are each `application/x-www-form-urlencoded`, then joined with `:` and Base64.
pub(crate) fn basic_auth(client_id: &str, secret: &str) -> Zeroizing<String> {
    use base64::Engine as _;
    // Sized for the worst case (every byte percent-encoded) so the buffer never reallocates and
    // leaves an unwiped copy behind.
    let mut raw = Zeroizing::new(String::with_capacity(
        3 * (client_id.len() + secret.len()) + 1,
    ));
    raw.extend(url::form_urlencoded::byte_serialize(client_id.as_bytes()));
    raw.push(':');
    raw.extend(url::form_urlencoded::byte_serialize(secret.as_bytes()));
    // Encode straight into the final, pre-sized, wiping buffer: no intermediate Base64 copy.
    let encoded = base64::encoded_len(raw.len(), true).unwrap_or(usize::MAX / 2);
    let mut header = Zeroizing::new(String::with_capacity(
        "Basic ".len().saturating_add(encoded),
    ));
    header.push_str("Basic ");
    base64::engine::general_purpose::STANDARD.encode_string(raw.as_bytes(), &mut header);
    header
}

/// Bytes a JSON document adds around its strings: field names, quotes, separators and numbers.
/// Every caller's document has a handful of short, fixed fields, far under this.
pub(crate) const JSON_FRAMING: usize = 512;

/// `value` as JSON in a zeroizing buffer sized for the worst case, so serializing never
/// reallocates and leaves an unwiped copy of a secret behind. `string_bytes` is the total length
/// of every string in `value`; each byte becomes at most 6 (`\u00XX`), plus [`JSON_FRAMING`].
pub(crate) fn json_zeroizing(
    value: &impl serde::Serialize,
    string_bytes: usize,
) -> Result<Zeroizing<Vec<u8>>, McpAuthError> {
    let cap = string_bytes
        .checked_mul(6)
        .and_then(|n| n.checked_add(JSON_FRAMING))
        .ok_or(McpAuthError::TooLarge)?;
    let mut buf = Zeroizing::new(Vec::with_capacity(cap));
    serde_json::to_writer(&mut *buf, value).map_err(|_| McpAuthError::BadMetadata("json"))?;
    Ok(buf)
}

/// [`json_zeroizing`] as a string (a JSON request body), moved without a copy.
pub(crate) fn json_zeroizing_str(
    value: &impl serde::Serialize,
    string_bytes: usize,
) -> Result<Zeroizing<String>, McpAuthError> {
    let mut buf = json_zeroizing(value, string_bytes)?;
    match String::from_utf8(std::mem::take(&mut *buf)) {
        Ok(s) => Ok(Zeroizing::new(s)),
        Err(e) => {
            // serde_json writes UTF-8 only; wipe anyway.
            zeroize::Zeroize::zeroize(&mut e.into_bytes());
            Err(McpAuthError::BadMetadata("json"))
        }
    }
}

/// Turn a received response into a [`Reply`]. `read_body` false (the probe) returns the status
/// and challenge without touching the body; true reads at most [`MAX_BODY`] bytes of text.
pub(crate) fn read_reply(
    mut resp: ureq::http::Response<ureq::Body>,
    read_body: bool,
) -> Result<Reply, McpAuthError> {
    let status = resp.status().as_u16();
    let www_authenticate = resp
        .headers()
        .get_all("www-authenticate")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(", ");
    let body = if read_body {
        resp.body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_string()
            .map(Zeroizing::new)
            .map_err(|e| match e {
                ureq::Error::BodyExceedsLimit(_) => McpAuthError::TooLarge,
                ureq::Error::Timeout(_) => McpAuthError::Timeout,
                _ => McpAuthError::Network,
            })?
    } else {
        Zeroizing::new(String::new())
    };
    Ok(Reply {
        status,
        www_authenticate: (!www_authenticate.is_empty()).then_some(www_authenticate),
        body,
    })
}

/// The production network: ureq over rustls, pinned resolver, statuses read not raised.
pub(crate) struct LiveHttp;

impl McpHttp for LiveHttp {
    fn resolve(
        &self,
        host: &str,
        port: u16,
        deadline: Instant,
    ) -> Result<Vec<IpAddr>, McpAuthError> {
        let host = host.to_string();
        resolve_within(deadline, move || {
            use std::net::ToSocketAddrs;
            (host.as_str(), port)
                .to_socket_addrs()
                .map(|a| a.map(|x| x.ip()).collect())
                .map_err(|_| McpAuthError::Network)
        })
    }

    fn send(
        &self,
        url: &Url,
        pinned: &[IpAddr],
        req: Request<'_>,
        deadline: Instant,
    ) -> Result<Reply, McpAuthError> {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .proxy(None)
            .timeout_global(Some(remaining(deadline)?))
            .http_status_as_error(false)
            .build();
        let agent = ureq::Agent::with_parts(
            config,
            ureq::unversioned::transport::DefaultConnector::new(),
            crate::fl_collect::PinnedResolver(crate::fl_collect::pinned_socket_addrs(url, pinned)),
        );
        let read_body = !matches!(req, Request::Probe);
        let sent = match req {
            Request::Get => agent
                .get(url.as_str())
                .header("Accept", "application/json")
                .call(),
            Request::PostForm { form, basic } => {
                let mut r = agent
                    .post(url.as_str())
                    .header("Accept", "application/json");
                let auth;
                if let Some((id, secret)) = basic {
                    auth = basic_auth(id, secret);
                    r = r.header("Authorization", auth.as_str());
                }
                r.send_form(form.iter().copied())
            }
            Request::PostJson(body) => agent
                .post(url.as_str())
                .header("Content-Type", "application/json")
                .header("Accept", "application/json")
                .send(body),
            Request::Probe => agent
                .post(url.as_str())
                .header("Content-Type", "application/json")
                .header("Accept", "application/json, text/event-stream")
                .header("MCP-Protocol-Version", PROBE_PROTOCOL_VERSION)
                .send(PROBE_BODY),
        };
        let resp = sent.map_err(|e| match e {
            ureq::Error::Timeout(_) => McpAuthError::Timeout,
            _ => McpAuthError::Network,
        })?;
        read_reply(resp, read_body)
    }
}
