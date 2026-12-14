//! L7-WP15 part a: the DNS records the agent may propose during a deploy. Pure.
//!
//! Data source (Rule 7): the member's connected zones (L7-WP13's `GET /zones` for the connected
//! account) and Cloudflare API v4 DNS records (`mod.rs`). Every record the agent creates carries
//! [`MANAGED_MARKER`] at the start of its `comment`; deletion is planned only for a record that
//! carries it, in a connected zone, so a record the member or anyone else made is never deleted.
//!
//! Only CNAME records strictly under a connected zone are planned: a deploy points a name at a
//! Pages or Workers host. The zone apex is refused (replacing it can take over a live site).

// Not wired until part b (WP13 client, L1 tool registration); the tests use every item.
#![cfg_attr(not(test), allow(dead_code))]

use super::{envelope_result, is_cf_id, is_ldh_label, ApiError, ApiRequest, Method};

/// The start of the `comment` of every record the agent creates.
pub(crate) const MANAGED_MARKER: &str = "citrate-core:managed";

/// The longest DNS name planned (RFC 1035, without the root dot).
const MAX_NAME: usize = 253;
/// The longest deploy id put in a record's comment.
const MAX_DEPLOY_ID: usize = 40;

/// A zone the member connected (id and name as `GET /zones` returned them).
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ConnectedZone {
    pub id: String,
    pub name: String,
}

/// A record as `GET /zones/{zone_id}/dns_records` returned it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct ExistingRecord {
    pub id: String,
    pub zone_id: String,
    pub name: String,
    pub comment: Option<String>,
}

/// Why no request was planned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DnsError {
    /// The name is not strictly under a zone the member connected.
    NotInConnectedZone,
    /// The record name is not a plain DNS name.
    BadName,
    /// The CNAME target is not a plain hostname of two labels or more, or equals the name.
    BadTarget,
    /// A connected zone's id is not a Cloudflare id.
    BadZone,
    /// The deploy id is not 1 to 40 of `[a-z0-9-]`.
    BadDeployId,
    /// The record does not carry [`MANAGED_MARKER`]: the agent did not create it.
    NotOurs,
    /// The record id is not a Cloudflare id.
    BadRecordId,
}

/// A planned CNAME: the zone it lands in, the normalized name and target, and the call.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct CnamePlan {
    pub zone: ConnectedZone,
    pub name: String,
    pub target: String,
    pub request: ApiRequest,
}

/// Lowercase, without a trailing dot, every label LDH. `None` if it is not a plain DNS name.
fn normalize(name: &str) -> Option<String> {
    let n = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    if n.is_empty() || n.len() > MAX_NAME || !n.split('.').all(is_ldh_label) {
        return None;
    }
    Some(n)
}

/// Whether a record's comment says the agent created it.
pub(crate) fn is_managed(comment: Option<&str>) -> bool {
    comment.is_some_and(|c| {
        c == MANAGED_MARKER
            || c.strip_prefix(MANAGED_MARKER)
                .is_some_and(|rest| rest.starts_with(' '))
    })
}

/// The connected zone a normalized name is strictly under (the most specific one).
fn zone_for<'a>(zones: &'a [ConnectedZone], name: &str) -> Result<&'a ConnectedZone, DnsError> {
    let mut best: Option<(&ConnectedZone, usize)> = None;
    for z in zones {
        let Some(zn) = normalize(&z.name) else {
            continue;
        };
        let under = name
            .strip_suffix(zn.as_str())
            .is_some_and(|head| head.len() > 1 && head.ends_with('.'));
        if under && best.is_none_or(|(_, len)| zn.len() > len) {
            best = Some((z, zn.len()));
        }
    }
    let (z, _) = best.ok_or(DnsError::NotInConnectedZone)?;
    if !is_cf_id(&z.id) {
        return Err(DnsError::BadZone);
    }
    Ok(z)
}

/// Plan `name CNAME target` for the deploy `deploy_id`, in the connected zone it falls under.
/// TTL 1 is Cloudflare's "automatic".
pub(crate) fn plan_cname(
    zones: &[ConnectedZone],
    name: &str,
    target: &str,
    proxied: bool,
    deploy_id: &str,
) -> Result<CnamePlan, DnsError> {
    let name = normalize(name).ok_or(DnsError::BadName)?;
    let target = normalize(target)
        .filter(|t| t.contains('.') && *t != name)
        .ok_or(DnsError::BadTarget)?;
    if deploy_id.len() > MAX_DEPLOY_ID || !is_ldh_label(deploy_id) {
        return Err(DnsError::BadDeployId);
    }
    let zone = zone_for(zones, &name)?.clone();
    let request = ApiRequest {
        method: Method::Post,
        path: format!("/zones/{}/dns_records", zone.id),
        body: Some(serde_json::json!({
            "type": "CNAME",
            "name": name,
            "content": target,
            "ttl": 1,
            "proxied": proxied,
            "comment": format!("{MANAGED_MARKER} deploy={deploy_id}"),
        })),
    };
    Ok(CnamePlan {
        zone,
        name,
        target,
        request,
    })
}

/// Plan the deletion of a record the agent created. Anything else is refused.
pub(crate) fn plan_delete(
    zones: &[ConnectedZone],
    rec: &ExistingRecord,
) -> Result<ApiRequest, DnsError> {
    if !is_cf_id(&rec.id) {
        return Err(DnsError::BadRecordId);
    }
    if !is_managed(rec.comment.as_deref()) {
        return Err(DnsError::NotOurs);
    }
    let name = normalize(&rec.name).ok_or(DnsError::BadName)?;
    let zone = zone_for(zones, &name)?;
    if zone.id != rec.zone_id {
        return Err(DnsError::NotInConnectedZone);
    }
    Ok(ApiRequest {
        method: Method::Delete,
        path: format!("/zones/{}/dns_records/{}", zone.id, rec.id),
        body: None,
    })
}

/// Plan the listing of the records the agent created in one connected zone.
pub(crate) fn list_managed(zone: &ConnectedZone) -> Result<ApiRequest, DnsError> {
    if !is_cf_id(&zone.id) {
        return Err(DnsError::BadZone);
    }
    let marker: String = url::form_urlencoded::byte_serialize(MANAGED_MARKER.as_bytes()).collect();
    Ok(ApiRequest {
        method: Method::Get,
        path: format!(
            "/zones/{}/dns_records?comment.contains={marker}&per_page=100",
            zone.id
        ),
        body: None,
    })
}

/// The records in a list answer that carry the marker (the filter is Cloudflare's; it is checked
/// again here, since `contains` also matches the marker in the middle of a comment).
pub(crate) fn parse_records(
    zone: &ConnectedZone,
    body: &serde_json::Value,
) -> Result<Vec<ExistingRecord>, ApiError> {
    let result = envelope_result(body)?;
    let rows = result
        .as_array()
        .ok_or_else(|| ApiError::Malformed("result is not a list".into()))?;
    let mut out = Vec::new();
    for r in rows {
        let comment = r.get("comment").and_then(serde_json::Value::as_str);
        if !is_managed(comment) {
            continue;
        }
        let (Some(id), Some(name)) = (
            r.get("id").and_then(serde_json::Value::as_str),
            r.get("name").and_then(serde_json::Value::as_str),
        ) else {
            return Err(ApiError::Malformed("a record without id or name".into()));
        };
        out.push(ExistingRecord {
            id: id.to_string(),
            zone_id: zone.id.clone(),
            name: name.to_string(),
            comment: comment.map(str::to_string),
        });
    }
    Ok(out)
}
