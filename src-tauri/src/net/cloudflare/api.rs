//! L7-WP13 (slice a): the Cloudflare API v4 client every Cloudflare call goes through.
//!
//! Data source: Cloudflare API v4 at [`API_BASE`] (`GET /user/tokens/verify`, `GET /accounts`,
//! `GET /zones`, and the plans of [`super::dns`] and [`super::deploy`]), authenticated with the
//! member's own API token.
//!
//! - The token is a [`CfApiToken`]: wiped on drop, redacted in `Debug`, never serialized, and
//!   refused unless it is the plain token alphabet (so it can never add a header line). It only
//!   ever goes into the `Authorization` header of a request to [`API_HOST`].
//! - Every request goes to [`API_BASE`] and nowhere else: the path is checked before the URL is
//!   built, and the built URL is checked again (scheme, host, no user info, no fragment).
//! - The live transport is https only, follows no redirect, ignores proxy settings from the
//!   environment, gives up after [`TIMEOUT`] and reads at most [`MAX_BODY`] bytes.
//! - A token Cloudflare does not accept is "not configured", not an error to retry: one call, no
//!   loop ([`CfError::NotConfigured`]).
//!
//! Storage of the token (the member's custody vault) and the `cf_connect_*` commands come in the
//! next slice, through L6's provider seam.

use super::{envelope_result, is_cf_id, ApiError, ApiRequest, Method, API_BASE};
use crate::secret::SecretString;
use serde::Serialize;
use std::time::Duration;
use zeroize::Zeroizing;

/// The only host the client talks to.
pub(crate) const API_HOST: &str = "api.cloudflare.com";
/// Cap on any answer body.
pub(crate) const MAX_BODY: u64 = 256 * 1024;
/// Whole-request deadline.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(15);
/// Longest token accepted (Cloudflare API tokens are 40 characters today).
pub(crate) const MAX_TOKEN_LEN: usize = 128;
/// Most rows read from one list answer (one page; the member picks from these).
pub(crate) const MAX_ROWS: usize = 50;

/// The permissions the member gives the token, and nothing more. Each line is what the
/// Cloudflare dashboard's token form calls it, and the WP that needs it. No user-level permission
/// (API tokens, memberships, billing) and no account settings are ever asked for.
pub(crate) const TOKEN_PERMISSIONS: &[(&str, &str)] = &[
    (
        "Zone / Zone / Read",
        "WP13: list the zones this token can manage",
    ),
    (
        "Zone / DNS / Edit",
        "WP15: deploy records, only in connected zones",
    ),
    (
        "Account / Cloudflare Pages / Edit",
        "WP15: Pages deploy target",
    ),
    (
        "Account / Workers Scripts / Edit",
        "WP15: Workers deploy target",
    ),
    (
        "Account / Cloudflare Tunnel / Edit",
        "WP14: the tunnel for node services",
    ),
    (
        "Account / Access: Apps and Policies / Edit",
        "WP14: Access in front of the tunnel",
    ),
];

/// The member's Cloudflare API token.
pub(crate) struct CfApiToken(SecretString);

impl std::fmt::Debug for CfApiToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CfApiToken(<redacted>)")
    }
}

impl CfApiToken {
    /// Accept what the member pasted: no surrounding blanks, 20 to [`MAX_TOKEN_LEN`] characters of
    /// `[A-Za-z0-9_-]`. Anything else is refused without echoing it.
    pub(crate) fn parse(raw: SecretString) -> Result<CfApiToken, CfError> {
        let s = raw.expose();
        let ok = (20..=MAX_TOKEN_LEN).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if ok {
            Ok(CfApiToken(raw))
        } else {
            Err(CfError::BadToken)
        }
    }

    /// The `Authorization` header value, in a wiping buffer.
    fn bearer(&self) -> Zeroizing<String> {
        let mut h = Zeroizing::new(String::with_capacity(7 + self.0.expose().len()));
        h.push_str("Bearer ");
        h.push_str(self.0.expose());
        h
    }
}

/// Why a Cloudflare call gave no usable answer. No variant carries the token or a raw body.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum CfError {
    /// The pasted value is not a token.
    BadToken,
    /// Cloudflare does not accept the token (invalid, expired, disabled, or too few rights).
    NotConfigured,
    /// The request would leave [`API_BASE`].
    BadPath,
    /// Cloudflare answered with an error envelope.
    Refused {
        code: i64,
        message: String,
    },
    /// The answer was not the v4 envelope we expect.
    Malformed(String),
    /// More than [`MAX_BODY`] bytes.
    TooLarge,
    Timeout,
    Network,
}

impl From<ApiError> for CfError {
    fn from(e: ApiError) -> Self {
        match e {
            // 1000: invalid API token; 9109: unauthorized; 10000: authentication error.
            ApiError::Refused {
                code: 1000 | 9109 | 10000,
                ..
            } => CfError::NotConfigured,
            ApiError::Refused { code, message } => CfError::Refused { code, message },
            ApiError::Malformed(m) => CfError::Malformed(m),
        }
    }
}

/// One answer: the status and at most [`MAX_BODY`] bytes of body.
pub(crate) struct CfReply {
    pub status: u16,
    pub body: Zeroizing<String>,
}

/// The network seam. Production is [`LiveCf`]; tests script it.
pub(crate) trait CfTransport: Send + Sync {
    /// Send one request to `url` (already checked) with `authorization` as the header value.
    fn send(
        &self,
        method: Method,
        url: &url::Url,
        authorization: &str,
        body: Option<&str>,
    ) -> Result<CfReply, CfError>;
}

/// The checked URL for `path` under [`API_BASE`].
pub(crate) fn api_url(path: &str) -> Result<url::Url, CfError> {
    let ok = path.starts_with('/')
        && !path.contains("//")
        && !path.split(['/', '?']).any(|seg| seg == ".." || seg == ".")
        && !path
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '@' | '\\' | '#'));
    if !ok {
        return Err(CfError::BadPath);
    }
    let url = url::Url::parse(&format!("{API_BASE}{path}")).map_err(|_| CfError::BadPath)?;
    let pinned = url.scheme() == "https"
        && url.host_str() == Some(API_HOST)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.path().starts_with("/client/v4/");
    if pinned {
        Ok(url)
    } else {
        Err(CfError::BadPath)
    }
}

/// A Cloudflare account the token can act in.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub(crate) struct CfAccount {
    pub id: String,
    pub name: String,
}

/// What Core shows once Cloudflare is connected. It holds no credential.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CloudflareStatus {
    pub connected: bool,
    pub accounts: Vec<CfAccount>,
    /// The zones the token can manage (id and name), the only zones a deploy may touch.
    pub zones: Vec<CfZone>,
}

/// A zone as `GET /zones` returned it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CfZone {
    pub id: String,
    pub name: String,
    pub account_id: String,
}

impl CfZone {
    /// The zone as [`super::dns`] plans take it.
    pub(crate) fn connected(&self) -> super::dns::ConnectedZone {
        super::dns::ConnectedZone {
            id: self.id.clone(),
            name: self.name.clone(),
        }
    }
}

/// The client: one transport, one token.
pub(crate) struct CfClient<'a> {
    transport: &'a dyn CfTransport,
    token: &'a CfApiToken,
}

impl std::fmt::Debug for CfClient<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CfClient(<redacted>)")
    }
}

/// Display text from Cloudflare: control characters dropped, at most 100 characters.
fn display_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(100).collect()
}

/// A zone name: 1 to 253 bytes of lowercase LDH labels.
fn is_zone_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 253 && s.split('.').all(super::is_ldh_label)
}

impl<'a> CfClient<'a> {
    pub(crate) fn new(transport: &'a dyn CfTransport, token: &'a CfApiToken) -> Self {
        CfClient { transport, token }
    }

    /// Send one planned call and return the parsed answer. 401 and 403 are "not configured".
    pub(crate) fn send(&self, req: &ApiRequest) -> Result<serde_json::Value, CfError> {
        let url = api_url(&req.path)?;
        let body = match &req.body {
            Some(v) => Some(serde_json::to_string(v).map_err(|_| CfError::BadPath)?),
            None => None,
        };
        let reply = self
            .transport
            .send(req.method, &url, &self.token.bearer(), body.as_deref())?;
        if reply.status == 401 || reply.status == 403 {
            return Err(CfError::NotConfigured);
        }
        serde_json::from_str(&reply.body).map_err(|_| CfError::Malformed("not json".into()))
    }

    fn get(&self, path: &str) -> Result<serde_json::Value, CfError> {
        self.send(&ApiRequest {
            method: Method::Get,
            path: path.to_string(),
            body: None,
        })
    }

    /// `GET /user/tokens/verify`: Ok only for an active token.
    pub(crate) fn verify(&self) -> Result<(), CfError> {
        let body = self.get("/user/tokens/verify")?;
        let result = envelope_result(&body)?;
        match result.get("status").and_then(serde_json::Value::as_str) {
            Some("active") => Ok(()),
            _ => Err(CfError::NotConfigured),
        }
    }

    /// `GET /accounts`: the accounts the token can act in (ids checked).
    pub(crate) fn accounts(&self) -> Result<Vec<CfAccount>, CfError> {
        let body = self.get(&format!("/accounts?per_page={MAX_ROWS}"))?;
        let rows = list(&body)?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                let id = r.get("id")?.as_str()?;
                let name = r.get("name")?.as_str()?;
                is_cf_id(id).then(|| CfAccount {
                    id: id.to_string(),
                    name: display_text(name),
                })
            })
            .collect())
    }

    /// `GET /zones?status=active`: the zones the token can manage (ids and names checked).
    pub(crate) fn zones(&self) -> Result<Vec<CfZone>, CfError> {
        let body = self.get(&format!("/zones?status=active&per_page={MAX_ROWS}"))?;
        let rows = list(&body)?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                let id = r.get("id")?.as_str()?;
                let name = r.get("name")?.as_str()?;
                let account_id = r.get("account")?.get("id")?.as_str()?;
                (is_cf_id(id) && is_cf_id(account_id) && is_zone_name(name)).then(|| CfZone {
                    id: id.to_string(),
                    name: name.to_string(),
                    account_id: account_id.to_string(),
                })
            })
            .collect())
    }

    /// Check the token, then read what it can manage. Stops at the first refusal.
    pub(crate) fn status(&self) -> Result<CloudflareStatus, CfError> {
        self.verify()?;
        Ok(CloudflareStatus {
            connected: true,
            accounts: self.accounts()?,
            zones: self.zones()?,
        })
    }
}

/// The `result` list of an answer, at most [`MAX_ROWS`] rows.
fn list(body: &serde_json::Value) -> Result<&[serde_json::Value], CfError> {
    let rows = envelope_result(body)?
        .as_array()
        .ok_or_else(|| CfError::Malformed("result is not a list".into()))?;
    Ok(&rows[..rows.len().min(MAX_ROWS)])
}

/// The production transport: ureq over rustls, https only, no redirect, no proxy, one deadline.
pub(crate) struct LiveCf;

impl CfTransport for LiveCf {
    fn send(
        &self,
        method: Method,
        url: &url::Url,
        authorization: &str,
        body: Option<&str>,
    ) -> Result<CfReply, CfError> {
        if url.scheme() != "https" || url.host_str() != Some(API_HOST) {
            return Err(CfError::BadPath);
        }
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .proxy(None)
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build();
        let agent = ureq::Agent::new_with_config(config);
        let u = url.as_str();
        let json = "application/json";
        let sent = match (method, body) {
            (Method::Get, _) => agent
                .get(u)
                .header("Authorization", authorization)
                .header("Accept", json)
                .call(),
            (Method::Delete, _) => agent
                .delete(u)
                .header("Authorization", authorization)
                .header("Accept", json)
                .call(),
            (Method::Post, b) => agent
                .post(u)
                .header("Authorization", authorization)
                .header("Content-Type", json)
                .send(b.unwrap_or("{}")),
            (Method::Put, b) => agent
                .put(u)
                .header("Authorization", authorization)
                .header("Content-Type", json)
                .send(b.unwrap_or("{}")),
        };
        let mut resp = sent.map_err(|e| match e {
            ureq::Error::Timeout(_) => CfError::Timeout,
            _ => CfError::Network,
        })?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_string()
            .map(Zeroizing::new)
            .map_err(|e| match e {
                ureq::Error::BodyExceedsLimit(_) => CfError::TooLarge,
                ureq::Error::Timeout(_) => CfError::Timeout,
                _ => CfError::Network,
            })?;
        Ok(CfReply { status, body })
    }
}
