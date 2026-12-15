//! L1-WP26a: the gateway's upstream HTTPS client for connector tools.
//!
//! One request, with these limits and no way around them from an argument or a server's answer:
//! https only, no credentials in the URL, the host resolved once and every answer a public
//! address (L6's `is_global_ip`), the connection pinned to that answer, no proxy from the
//! environment, no redirect followed (a redirect is returned as its status, so the bearer never
//! travels to another host), one deadline for the whole exchange and a capped reply. The bearer is
//! sent as the `Authorization` header only.
//!
//! Data source (Rule 7): the provider's own HTTPS API or the member's remote MCP server.

use super::connector_tools::{UpReply, UpRequest, Upstream, MAX_RESULT_BYTES};
use crate::connections::mcp_auth::http::{check_url, is_global_ip, remaining, resolve_within};
use crate::connections::mcp_auth::McpAuthError;
use std::io::Read;
use std::time::{Duration, Instant};

/// The whole exchange, the lookup included.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(30);

/// Why a URL may not be sent to, before anything is resolved. `None`: it may.
pub(crate) fn refused_url(url: &url::Url) -> Option<&'static str> {
    match check_url(url) {
        Ok(()) => None,
        Err(McpAuthError::PrivateAddress) => {
            Some("the address is not a public one, so nothing was sent")
        }
        Err(_) => Some("only a plain https address is sent to, so nothing was sent"),
    }
}

/// Why a resolved answer may not be connected to. `None`: it may.
pub(crate) fn refused_answer(ips: &[std::net::IpAddr]) -> Option<&'static str> {
    if ips.is_empty() {
        return Some("the service's address could not be found");
    }
    if ips.iter().any(|ip| !is_global_ip(*ip)) {
        return Some(
            "the service's name answers with an address that is not public, so nothing was sent",
        );
    }
    None
}

fn header(resp: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.chars().take(512).collect())
}

/// The production network.
pub(crate) struct PinnedHttps;

impl Upstream for PinnedHttps {
    fn send(&self, req: &UpRequest<'_>) -> Result<UpReply, String> {
        if let Some(why) = refused_url(req.url) {
            return Err(why.to_string());
        }
        let deadline = Instant::now() + TIMEOUT;
        let host = req
            .url
            .host_str()
            .ok_or("the address has no host")?
            .to_string();
        let port = req.url.port_or_known_default().unwrap_or(443);
        let ips = resolve_within(deadline, move || {
            use std::net::ToSocketAddrs;
            (host.as_str(), port)
                .to_socket_addrs()
                .map(|a| a.map(|x| x.ip()).collect())
                .map_err(|_| McpAuthError::Network)
        })
        .map_err(|_| "the service's address could not be found in time".to_string())?;
        if let Some(why) = refused_answer(&ips) {
            return Err(why.to_string());
        }
        let left =
            remaining(deadline).map_err(|_| "the service did not answer in time".to_string())?;
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .proxy(None)
            .timeout_global(Some(left))
            .http_status_as_error(false)
            .build();
        let agent = ureq::Agent::with_parts(
            config,
            ureq::unversioned::transport::DefaultConnector::new(),
            crate::fl_collect::PinnedResolver(crate::fl_collect::pinned_socket_addrs(
                req.url, &ips,
            )),
        );
        let auth = zeroize::Zeroizing::new(format!("Bearer {}", req.bearer));
        let sent = match req.method {
            "GET" => {
                let mut r = agent
                    .get(req.url.as_str())
                    .header("Accept", req.accept)
                    .header("Authorization", auth.as_str());
                for (k, v) in req.headers {
                    r = r.header(*k, *v);
                }
                r.call()
            }
            "POST" | "PATCH" => {
                let r = if req.method == "POST" {
                    agent.post(req.url.as_str())
                } else {
                    agent.patch(req.url.as_str())
                };
                let mut r = r
                    .header("Accept", req.accept)
                    .header("Authorization", auth.as_str());
                for (k, v) in req.headers {
                    r = r.header(*k, *v);
                }
                r.send(req.body.unwrap_or_default())
            }
            _ => return Err("this kind of request is not sent".into()),
        };
        let mut resp = sent.map_err(|e| match e {
            ureq::Error::Timeout(_) => "the service did not answer in time".to_string(),
            _ => "the service could not be reached".to_string(),
        })?;
        let status = resp.status().as_u16();
        let content_type = header(&resp, "content-type");
        let www_authenticate = header(&resp, "www-authenticate");
        let session_id = header(&resp, "mcp-session-id");
        let mut body = Vec::new();
        // One byte past the cap tells a cut reply from one that just fits.
        let read = resp
            .body_mut()
            .as_reader()
            .take(MAX_RESULT_BYTES as u64 + 1)
            .read_to_end(&mut body);
        if read.is_err() && body.is_empty() {
            return Err("the service's answer could not be read".into());
        }
        let truncated = body.len() > MAX_RESULT_BYTES;
        body.truncate(MAX_RESULT_BYTES);
        Ok(UpReply {
            status,
            content_type,
            www_authenticate,
            session_id,
            body,
            truncated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    fn u(s: &str) -> url::Url {
        url::Url::parse(s).expect("url")
    }

    #[test]
    fn only_a_plain_https_address_on_a_public_host_is_sent_to() {
        assert_eq!(refused_url(&u("https://api.github.com/user")), None);
        for bad in [
            "http://api.github.com/user",
            "https://user:pw@api.github.com/",
            "https://localhost/x",
            "https://a.localhost/x",
            "https://127.0.0.1/x",
            "https://10.0.0.8/x",
            "https://169.254.169.254/latest/meta-data",
            "https://[::1]/x",
            "https://192.168.1.10:8443/x",
        ] {
            assert!(refused_url(&u(bad)).is_some(), "{bad}");
        }
    }

    #[test]
    fn a_name_that_answers_with_any_non_public_address_is_not_connected_to() {
        let ip = |s: &str| s.parse::<IpAddr>().expect("ip");
        assert_eq!(refused_answer(&[ip("140.82.112.5")]), None);
        assert!(refused_answer(&[]).is_some());
        // One private answer among public ones refuses the whole lookup.
        assert!(refused_answer(&[ip("140.82.112.5"), ip("10.0.0.1")]).is_some());
        assert!(refused_answer(&[ip("127.0.0.1")]).is_some());
        assert!(refused_answer(&[ip("169.254.169.254")]).is_some());
        assert!(refused_answer(&[ip("::1")]).is_some());
        assert!(refused_answer(&[ip("fd00::1")]).is_some());
    }

    #[test]
    fn a_request_to_a_refused_address_fails_before_any_lookup() {
        let url = u("https://127.0.0.1:9/x");
        let out = PinnedHttps.send(&UpRequest {
            method: "GET",
            url: &url,
            bearer: "t",
            headers: &[],
            body: None,
            accept: "application/json",
        });
        assert_eq!(
            out.err().as_deref(),
            Some("the address is not a public one, so nothing was sent")
        );
        let url = u("http://example.com/x");
        let out = PinnedHttps.send(&UpRequest {
            method: "GET",
            url: &url,
            bearer: "t",
            headers: &[],
            body: None,
            accept: "application/json",
        });
        assert!(out.is_err());
    }
}
