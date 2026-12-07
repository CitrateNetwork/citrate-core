//! L7-WP15 part a: Pages and Workers as the agent's deploy target, and the approval floor L7
//! puts on top of L2's HIC engine (section 3.4). Pure.
//!
//! Data source (Rule 7): Cloudflare API v4 Pages deployments and Workers scripts and subdomain
//! (`mod.rs`); the engine's [`Verdict`] for the same call (L2's `hic::engine::evaluate`). The URL
//! a deploy reports is the one in Cloudflare's answer, checked, never one built from the request.
//!
//! The floor only tightens: an engine `Ask` or `Deny` stands as it is. On an engine `Allow`:
//! - a production deploy (Pages production branch, or any Worker upload, which replaces the live
//!   script) asks the member, at every HIC level;
//! - a DNS record runs unasked only under an HIC-2 envelope and only during a deploy;
//! - a preview runs as the engine allowed it (HIC-3 inside the session's sandbox and budget).

// Not wired until part b (WP13 client, L1 tool registration); the tests use every item.
#![cfg_attr(not(test), allow(dead_code))]

use super::{envelope_result, is_cf_id, is_cf_name, is_ldh_label, ApiError, ApiRequest, Method};
use crate::lanes::l2::hic::engine::{ApprovalRoute, Verdict};
use crate::lanes::l2::hic::level::HicLevel;

/// The longest Pages branch name planned.
const MAX_BRANCH: usize = 100;

/// Where a deploy lands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Target {
    /// A preview URL only; nothing the public already uses changes.
    Preview,
    /// What the project's public address serves.
    Production,
}

/// The Cloudflare effect being judged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CfAction {
    /// `cf_dns_record_propose`; `during_deploy` is set by core from the running deploy, never by
    /// the agent.
    DnsRecord { during_deploy: bool },
    /// `cf_pages_deploy` or `cf_worker_deploy`.
    Deploy(Target),
}

/// Why no plan or result was produced.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum DeployError {
    BadAccount,
    /// A project or script name that is not one DNS label.
    BadName,
    BadBranch,
    /// The answer's URL is not https on the expected Cloudflare host.
    BadUrl,
    /// Cloudflare deployed to a different environment than the one asked for.
    TargetMismatch,
    Api(ApiError),
}

impl From<ApiError> for DeployError {
    fn from(e: ApiError) -> Self {
        DeployError::Api(e)
    }
}

/// L7's floor over the engine's verdict for a Cloudflare call.
pub(crate) fn floor(action: CfAction, level: HicLevel, engine: Verdict) -> Verdict {
    if !matches!(engine, Verdict::Allow { .. }) {
        return engine;
    }
    let ask = |reason: &str| Verdict::Ask {
        route: ApprovalRoute::ControlDecision,
        reason: reason.to_string(),
    };
    match action {
        CfAction::Deploy(Target::Production) => ask(
            "A production deploy changes what everyone sees, so it needs your approval at every HIC level.",
        ),
        CfAction::Deploy(Target::Preview) => engine,
        CfAction::DnsRecord { during_deploy: false } => {
            ask("A DNS change outside a deploy needs your approval.")
        }
        CfAction::DnsRecord { during_deploy: true } if level == HicLevel::Envelope => engine,
        CfAction::DnsRecord { during_deploy: true } => ask(
            "Each DNS record needs your approval unless an HIC-2 envelope covers this deploy.",
        ),
    }
}

/// Preview or production for a Pages deploy of `branch`. No branch deploys the production branch.
pub(crate) fn pages_target(branch: Option<&str>, production_branch: &str) -> Target {
    match branch {
        Some(b) if b != production_branch => Target::Preview,
        _ => Target::Production,
    }
}

fn is_branch(b: &str) -> bool {
    !b.is_empty()
        && b.len() <= MAX_BRANCH
        && !b.starts_with('-')
        && !b.contains("..")
        && b.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'/'))
}

/// Plan a Pages direct-upload deployment. Part b sends it as multipart form data: the `branch`
/// field from `body` plus the `manifest` of uploaded file hashes.
pub(crate) fn plan_pages_deployment(
    account_id: &str,
    project: &str,
    branch: Option<&str>,
) -> Result<ApiRequest, DeployError> {
    if !is_cf_id(account_id) {
        return Err(DeployError::BadAccount);
    }
    if !is_cf_name(project) {
        return Err(DeployError::BadName);
    }
    if branch.is_some_and(|b| !is_branch(b)) {
        return Err(DeployError::BadBranch);
    }
    Ok(ApiRequest {
        method: Method::Post,
        path: format!("/accounts/{account_id}/pages/projects/{project}/deployments"),
        body: branch.map(|b| serde_json::json!({ "branch": b })),
    })
}

/// A deploy as Cloudflare reported it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Deployed {
    pub id: String,
    pub url: String,
    pub target: Target,
    pub aliases: Vec<String>,
}

/// An https URL whose host is `suffix` or under it, with no user info or port.
fn https_under(raw: &str, suffix: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else {
        return false;
    };
    let host_ok = u.host_str().is_some_and(|h| {
        h.strip_suffix(suffix)
            .is_some_and(|head| head.is_empty() || head.ends_with('.'))
    });
    u.scheme() == "https"
        && host_ok
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
}

/// Read a Pages deployment answer. The environment must be the one asked for, and the URL https
/// on pages.dev; aliases that are not are dropped.
pub(crate) fn parse_pages_deployment(
    body: &serde_json::Value,
    expected: Target,
) -> Result<Deployed, DeployError> {
    let r = envelope_result(body)?;
    let field = |k: &str| r.get(k).and_then(serde_json::Value::as_str);
    let target = match field("environment") {
        Some("preview") => Target::Preview,
        Some("production") => Target::Production,
        _ => return Err(ApiError::Malformed("no environment".into()).into()),
    };
    if target != expected {
        return Err(DeployError::TargetMismatch);
    }
    let url = field("url").ok_or(DeployError::BadUrl)?;
    if !https_under(url, "pages.dev") {
        return Err(DeployError::BadUrl);
    }
    let id = field("id").ok_or_else(|| DeployError::Api(ApiError::Malformed("no id".into())))?;
    let aliases = r
        .get("aliases")
        .and_then(serde_json::Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(serde_json::Value::as_str)
                .filter(|s| https_under(s, "pages.dev"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(Deployed {
        id: id.to_string(),
        url: url.to_string(),
        target,
        aliases,
    })
}

/// Plan a Worker module upload. Part b sends it as multipart (metadata with `main_module` and
/// `compatibility_date`, then the module parts). An upload replaces the live script: production.
pub(crate) fn plan_worker_upload(
    account_id: &str,
    script: &str,
) -> Result<ApiRequest, DeployError> {
    if !is_cf_id(account_id) {
        return Err(DeployError::BadAccount);
    }
    if !is_cf_name(script) {
        return Err(DeployError::BadName);
    }
    Ok(ApiRequest {
        method: Method::Put,
        path: format!("/accounts/{account_id}/workers/scripts/{script}"),
        body: None,
    })
}

/// Plan the read of the account's workers.dev subdomain.
pub(crate) fn plan_workers_subdomain(account_id: &str) -> Result<ApiRequest, DeployError> {
    if !is_cf_id(account_id) {
        return Err(DeployError::BadAccount);
    }
    Ok(ApiRequest {
        method: Method::Get,
        path: format!("/accounts/{account_id}/workers/subdomain"),
        body: None,
    })
}

/// The Worker's workers.dev URL from the subdomain answer.
pub(crate) fn worker_url(script: &str, body: &serde_json::Value) -> Result<String, DeployError> {
    if !is_cf_name(script) {
        return Err(DeployError::BadName);
    }
    let sub = envelope_result(body)?
        .get("subdomain")
        .and_then(serde_json::Value::as_str)
        .ok_or(DeployError::BadUrl)?;
    if !is_ldh_label(sub) {
        return Err(DeployError::BadUrl);
    }
    Ok(format!("https://{script}.{sub}.workers.dev"))
}
