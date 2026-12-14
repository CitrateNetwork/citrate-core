//! L7-WP15 part a (AR-E9.3, F-22): Cloudflare as a deploy target for the agent. DNS records the
//! agent may propose during a deploy, Pages and Workers deploys, and the approval floor L7 puts
//! on top of L2's HIC engine. Pure: this part plans requests and reads responses; it sends
//! nothing.
//!
//! Data source (Rule 7): Cloudflare API v4 at [`API_BASE`], endpoints checked 2026-11-30 on
//! developers.cloudflare.com/api:
//! - DNS records: `GET /zones/{zone_id}/dns_records` (filter `comment.contains`),
//!   `POST /zones/{zone_id}/dns_records` (`type`, `name`, `content`, `ttl`, `proxied`,
//!   `comment`), `DELETE /zones/{zone_id}/dns_records/{dns_record_id}`.
//! - Pages direct upload: `POST /accounts/{account_id}/pages/projects/{project_name}/deployments`
//!   (form field `branch`; the response's `result.environment` is `"preview"` or `"production"`
//!   and `result.url` is the live URL).
//! - Workers: `PUT /accounts/{account_id}/workers/scripts/{script_name}` (multipart, module
//!   metadata) and `GET /accounts/{account_id}/workers/subdomain` (`result.subdomain`, the
//!   account's `workers.dev` name).
//!
//! The zones a record may land in are the member's connected zones, read by L7-WP13's client
//! (`GET /zones` for the connected account; [`api`]). Part b
//! sends these plans through that client with the token from the device keychain, and registers
//! `cf_dns_record_propose`, `cf_pages_deploy` and `cf_worker_deploy` through L1 (section 3.4).
//!
//! - [`dns`]: records only in connected zones, tagged with [`dns::MANAGED_MARKER`]; a record
//!   without the marker is never deleted.
//! - [`deploy`]: preview or production, the real URL from the API, and the approval floor.
//! - [`api`] (L7-WP13): the client every call goes through, with the member's API token.

// Not wired until part b (WP13 client, L1 tool registration); the tests use every item.
#![cfg_attr(not(test), allow(dead_code))]

pub(crate) mod api;
pub(crate) mod deploy;
pub(crate) mod dns;

#[cfg(test)]
mod api_tests;
#[cfg(test)]
mod deploy_tests;
#[cfg(test)]
mod dns_tests;

/// The only API host these plans are for (pinned; WP13's client refuses any other base).
pub(crate) const API_BASE: &str = "https://api.cloudflare.com/client/v4";

/// An HTTP method a plan uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Method {
    Get,
    Post,
    Put,
    Delete,
}

/// One planned Cloudflare API call: a method, a path under [`API_BASE`], and a JSON body if any.
/// It carries no credential; WP13's client adds the bearer token when it sends the call.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ApiRequest {
    pub method: Method,
    pub path: String,
    pub body: Option<serde_json::Value>,
}

impl ApiRequest {
    /// The full URL the call goes to.
    pub(crate) fn url(&self) -> String {
        format!("{API_BASE}{}", self.path)
    }
}

/// Cloudflare zone, account and record ids are 32 lowercase hex characters. Checked before an id
/// goes into a path, so no id can add a path segment or a query.
pub(crate) fn is_cf_id(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A Pages project or Worker script name: 1 to 63 of `[a-z0-9-]`, not starting or ending with
/// `-` (both become a DNS label under pages.dev or workers.dev).
pub(crate) fn is_cf_name(s: &str) -> bool {
    is_ldh_label(s)
}

/// One DNS label: 1 to 63 of `[a-z0-9-]`, no leading or trailing `-`.
pub(crate) fn is_ldh_label(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && !s.starts_with('-')
        && !s.ends_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Why a Cloudflare API answer was not read as a success.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum ApiError {
    /// The body was not the v4 envelope.
    Malformed(String),
    /// `success` was false; the first error's code and message, as Cloudflare gave them.
    Refused { code: i64, message: String },
}

/// The `result` of a v4 envelope, or why there is none.
pub(crate) fn envelope_result(body: &serde_json::Value) -> Result<&serde_json::Value, ApiError> {
    let ok = body
        .get("success")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(|| ApiError::Malformed("no success field".into()))?;
    if !ok {
        let first = body
            .get("errors")
            .and_then(serde_json::Value::as_array)
            .and_then(|e| e.first());
        let code = first
            .and_then(|e| e.get("code"))
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        let message = first
            .and_then(|e| e.get("message"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Cloudflare refused the request")
            .chars()
            .take(200)
            .collect();
        return Err(ApiError::Refused { code, message });
    }
    body.get("result")
        .ok_or_else(|| ApiError::Malformed("no result field".into()))
}
