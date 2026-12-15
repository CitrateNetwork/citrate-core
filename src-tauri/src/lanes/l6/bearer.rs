//! L6-WP20a: the connector bearer seam. One function, [`ConnectorBearers::bearer_for`], gives
//! L1's MCP gateway a short-lived access token for one connector, or a typed refusal.
//!
//! L6 owns storage, refresh, revoke and sealing; L1 owns tool mounting, the HIC decision per tool
//! and the upstream request. The gateway calls `bearer_for` once per upstream request and drops
//! the token after it, so a member's revoke is in force at the next call.
//!
//! **Two stores, no new one.** A `native:<service>` connector reads the custody vault slot
//! `connection-<service>` through `ConnectionManager::fresh_access_token`; an `mcp:<connectorId>`
//! connector reads `connection-mcp-<connectorId>` through `McpTokens::bearer` (the WP06 token
//! source, now the inner layer of this seam).
//!
//! **Audience binding.** A token is returned only for a plain https URL at or below one of the
//! connector's audience URLs: the compiled table [`native_audiences`] for a native connector, the
//! sealed RFC 8707 `resource` for a remote MCP connector. Anything else is `AudienceMismatch`
//! before a record is read.
//!
//! **Who may call it.** Code in this process only, on a blocking thread. Never a
//! `#[tauri::command]` return value, an event payload, a sidecar argument, an environment
//! variable or a file. [`Bearer`] is neither `Clone` nor `Serialize` and its `Debug` prints no
//! token.
//!
//! **Audit.** Every `bearer_for` call writes one [`BearerAudit`] record through the bound sink:
//! the connector, the audience host, the scope asked, the caller and the outcome word. Never a
//! token, a token digest, a URL path or an argument.
//!
//! Data sources (Rule 7): the two vault slots above; the compiled audience table here; the
//! Citrate relay (`/oauth/relay/v1/{provider}/refresh`) or the provider's token endpoint for a
//! refresh. At rest both slots are sealed by the custody vault (AES-256-GCM under an Argon2id
//! data key wrapped by the OS keyring master key: symmetric only).
//!
//! Claim status: implemented and unit-tested over injected seams. Not wired: L1's gateway is the
//! caller and lands on top of this (hence the dead-code allowance outside tests). Not
//! runtime-proven: no real provider token has passed through it.
#![cfg_attr(not(test), allow(dead_code))]

use super::connectors::{target, Target};
use crate::connections::mcp_auth::discovery::resource_covers;
use crate::connections::mcp_auth::store;
use crate::connections::mcp_auth::token_source::{ConnectorAuthError, McpTokens};
use crate::connections::mcp_auth::McpAuthError;
use crate::connections::oauth_client::relay::RelayTransport;
use crate::connections::{ConnError, ConnectionManager, Service};
use crate::custody::CustodyVault;
use zeroize::Zeroizing;

/// The longest `Need::caller` accepted.
pub(crate) const MAX_CALLER_LEN: usize = 96;

/// What the caller needs the token for. All of it is checked before a token is read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Need<'a> {
    /// The exact https URL the token will be sent to (the upstream request URL).
    pub audience: &'a url::Url,
    /// One scope the call needs, as the provider spells it; `None`: any granted scope.
    pub scope: Option<&'a str>,
    /// Who asks, for the audit line: the gateway session label (`gw:<session>`) or
    /// `app:<surface>`. 1..=[`MAX_CALLER_LEN`] bytes of `[A-Za-z0-9:._-]`.
    pub caller: &'a str,
}

/// A bearer for one upstream request. Wiped on drop.
pub(crate) struct Bearer {
    /// The access token. Never a refresh token.
    pub token: Zeroizing<String>,
    /// The provider's stated expiry (unix seconds), when it gave one.
    pub expires_at: Option<u64>,
    /// This call refreshed the token before returning it.
    pub refreshed: bool,
}

impl std::fmt::Debug for Bearer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bearer")
            .field("token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field("refreshed", &self.refreshed)
            .finish()
    }
}

/// Why no bearer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BearerRefusal {
    /// Not `native:<service>` or `mcp:<connectorId>`, or it names nothing known.
    UnknownConnector,
    /// The connector exists and is never an agent credential (Hugging Face).
    NotAgentUsable,
    /// The connector kind is off in this build (`MCP_REMOTE_AUTH` for `mcp:` ids, the provider
    /// registry for `native:` ids).
    Disabled,
    /// `Need::caller` is malformed, or `Need::audience` is not a plain https URL.
    BadRequest,
    /// The app is starting or shutting down: its managed state is not there.
    Unavailable,
    /// Nothing is sealed for this connector.
    NotConnected,
    /// The vault is locked. A read never forces an unlock.
    VaultLocked,
    /// `Need::audience` is not covered by this connector's audience. Nothing was read.
    AudienceMismatch,
    /// `Need::scope` was not granted at consent.
    ScopeNotGranted,
    /// A refresh through the Citrate relay needs the member's Citrate session; there is none.
    NotSignedIn,
    /// The token expired or was refused and cannot be renewed: the member must connect again.
    ReauthRequired,
    /// The refresh could not reach the relay or the provider. Nothing changed.
    Network,
    /// The relay answered 429.
    RateLimited,
}

/// Every refusal, for tests and for tables that must cover them all.
pub(crate) const ALL_REFUSALS: [BearerRefusal; 13] = [
    BearerRefusal::UnknownConnector,
    BearerRefusal::NotAgentUsable,
    BearerRefusal::Disabled,
    BearerRefusal::BadRequest,
    BearerRefusal::Unavailable,
    BearerRefusal::NotConnected,
    BearerRefusal::VaultLocked,
    BearerRefusal::AudienceMismatch,
    BearerRefusal::ScopeNotGranted,
    BearerRefusal::NotSignedIn,
    BearerRefusal::ReauthRequired,
    BearerRefusal::Network,
    BearerRefusal::RateLimited,
];

impl BearerRefusal {
    /// The stable word for audit lines and tool errors.
    pub(crate) const fn code(self) -> &'static str {
        match self {
            BearerRefusal::UnknownConnector => "unknown_connector",
            BearerRefusal::NotAgentUsable => "not_agent_usable",
            BearerRefusal::Disabled => "disabled",
            BearerRefusal::BadRequest => "bad_request",
            BearerRefusal::Unavailable => "unavailable",
            BearerRefusal::NotConnected => "not_connected",
            BearerRefusal::VaultLocked => "vault_locked",
            BearerRefusal::AudienceMismatch => "audience_mismatch",
            BearerRefusal::ScopeNotGranted => "scope_not_granted",
            BearerRefusal::NotSignedIn => "not_signed_in",
            BearerRefusal::ReauthRequired => "reauth_required",
            BearerRefusal::Network => "network",
            BearerRefusal::RateLimited => "rate_limited",
        }
    }

    /// Whether the same call may succeed later without the member doing anything.
    pub(crate) const fn retryable(self) -> bool {
        matches!(
            self,
            BearerRefusal::Network | BearerRefusal::RateLimited | BearerRefusal::Unavailable
        )
    }

    /// The sentence a member or an agent is shown.
    pub(crate) const fn member_message(self) -> &'static str {
        match self {
            BearerRefusal::UnknownConnector => "That connection is not in your list.",
            BearerRefusal::NotAgentUsable => "This connection is not available to agents.",
            BearerRefusal::Disabled => "This kind of connection is not turned on in this version.",
            BearerRefusal::BadRequest => "The request for this connection was not valid.",
            BearerRefusal::Unavailable => "Citrate Core is starting or closing. Try again.",
            BearerRefusal::NotConnected => "Not connected. Connect it in Connections first.",
            BearerRefusal::VaultLocked => "Unlock Citrate Core to use this connection.",
            BearerRefusal::AudienceMismatch => "This connection cannot be used with that address.",
            BearerRefusal::ScopeNotGranted => {
                "This connection was not given that permission. Connect it again to add it."
            }
            BearerRefusal::NotSignedIn => "Sign in to Citrate to use this connection.",
            BearerRefusal::ReauthRequired => "The connection expired. Connect it again.",
            BearerRefusal::Network => "The sign-in service could not be reached. Try again.",
            BearerRefusal::RateLimited => "The Citrate relay is busy. Try again in a minute.",
        }
    }
}

impl std::fmt::Display for BearerRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.member_message())
    }
}

/// What a connector can do right now, from sealed metadata only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Readiness {
    /// A token is sealed and inside its stated life.
    Ready,
    /// The token is at or past expiry and a refresh token is sealed: the next `bearer_for`
    /// refreshes it.
    RefreshDue,
}

/// One `bearer_for` call, as it is recorded. No token, no digest, no path, no argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BearerAudit<'a> {
    pub at: u64,
    pub connector: &'a str,
    /// The audience host only.
    pub audience_host: &'a str,
    pub scope: Option<&'a str>,
    pub caller: &'a str,
    /// `issued`, or [`BearerRefusal::code`].
    pub outcome: &'static str,
    pub refreshed: bool,
}

impl BearerAudit<'_> {
    /// The production log line.
    pub(crate) fn line(&self) -> String {
        format!(
            "connector_bearer: connector={} host={} scope={} caller={} outcome={} refreshed={}",
            self.connector,
            self.audience_host,
            self.scope.unwrap_or("-"),
            self.caller,
            self.outcome,
            self.refreshed
        )
    }
}

/// Where audit records go.
pub(crate) type AuditSink<'a> = &'a (dyn Fn(&BearerAudit<'_>) + Sync);

/// The production sink: one stderr line, through the secret-shape redactor.
// The production binding has no caller in a test build until the gateway and the Connections
// list call it (the module-level allow covers the other builds).
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn stderr_audit(rec: &BearerAudit<'_>) {
    eprintln!("{}", crate::secret_shapes::redact(&rec.line()));
}

/// The https URLs a native connector's token may be sent to: the URL itself or anything below
/// it on the same origin, on whole path segments. Empty: never an agent credential.
pub(crate) const fn native_audiences(service: Service) -> &'static [&'static str] {
    match service {
        Service::GitHub => &["https://api.github.com/"],
        Service::Notion => &["https://api.notion.com/v1/"],
        Service::GoogleDrive => &["https://www.googleapis.com/drive/v3/"],
        Service::GoogleSheets => &["https://sheets.googleapis.com/v4/spreadsheets"],
        Service::GoogleCalendar => &["https://www.googleapis.com/calendar/v3/"],
        // Model-download auth for Hugging Face origins only (`hf_auth.rs`), never an agent tool.
        Service::HuggingFace => &[],
    }
}

/// Whether `audience` is a plain https URL: no user info, no fragment, a host.
fn plain_https(audience: &url::Url) -> bool {
    audience.scheme() == "https"
        && audience.username().is_empty()
        && audience.password().is_none()
        && audience.fragment().is_none()
        && audience.host_str().is_some_and(|h| !h.is_empty())
}

fn valid_caller(caller: &str) -> bool {
    !caller.is_empty()
        && caller.len() <= MAX_CALLER_LEN
        && caller
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-'))
}

/// Whether `scope` is one of the scopes in a sealed scope string (space or comma separated;
/// GitHub and Slack answer with commas).
fn scope_granted(sealed: &str, scope: &str) -> bool {
    sealed
        .split([' ', ','])
        .any(|s| !s.is_empty() && s == scope)
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn of_conn(e: &ConnError) -> BearerRefusal {
    match e {
        ConnError::NotConnected => BearerRefusal::NotConnected,
        ConnError::Vault => BearerRefusal::VaultLocked,
        ConnError::NotSignedIn => BearerRefusal::NotSignedIn,
        ConnError::RateLimited => BearerRefusal::RateLimited,
        ConnError::Network | ConnError::Timeout => BearerRefusal::Network,
        ConnError::NotConfigured => BearerRefusal::Disabled,
        _ => BearerRefusal::ReauthRequired,
    }
}

fn of_mcp(e: ConnectorAuthError) -> BearerRefusal {
    match e {
        ConnectorAuthError::NotConnected => BearerRefusal::NotConnected,
        ConnectorAuthError::VaultLocked => BearerRefusal::VaultLocked,
        ConnectorAuthError::Expired | ConnectorAuthError::ReauthRequired => {
            BearerRefusal::ReauthRequired
        }
        ConnectorAuthError::ResourceMismatch => BearerRefusal::AudienceMismatch,
        ConnectorAuthError::Network => BearerRefusal::Network,
    }
}

/// The seam, bound to one vault and the member's relay session for one call site.
pub(crate) struct ConnectorBearers<'a> {
    pub conns: &'a ConnectionManager,
    pub mcp: &'a McpTokens,
    pub vault: &'a CustodyVault,
    pub relay: Option<&'a dyn RelayTransport>,
    /// Whether remote MCP sign-in is on in this run (`mcp_remote_auth_enabled`).
    pub mcp_on: bool,
    pub audit: AuditSink<'a>,
}

/// Run `f` with the production binding: the app's connection manager, vault and Citrate session,
/// the process-wide MCP token state and the stderr audit sink. `Unavailable` when the app's
/// managed state is not there (start or shutdown). Blocking: call it off the main thread.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn with_app<T>(
    app: &tauri::AppHandle,
    f: impl FnOnce(&ConnectorBearers<'_>) -> T,
) -> Result<T, BearerRefusal> {
    let conn = tauri::Manager::try_state::<crate::connections::ConnectionState>(app)
        .ok_or(BearerRefusal::Unavailable)?;
    let custody = tauri::Manager::try_state::<crate::custody::CustodyState>(app)
        .ok_or(BearerRefusal::Unavailable)?;
    let auth = tauri::Manager::try_state::<crate::oidc::AuthState>(app)
        .ok_or(BearerRefusal::Unavailable)?;
    let relay = crate::connections::oauth_client::relay::AuthorityRelay::new(&auth.0, &custody.0);
    let bearers = ConnectorBearers {
        conns: &conn.0,
        mcp: crate::connections::mcp_auth::token_source::app_tokens(app),
        vault: &custody.0,
        relay: Some(&relay),
        mcp_on: crate::connections::mcp_auth::mcp_remote_auth_enabled(),
        audit: &stderr_audit,
    };
    Ok(f(&bearers))
}

impl ConnectorBearers<'_> {
    /// THE SEAM. A bearer for `connector` (a `connectors_list` id: `native:<service>` or
    /// `mcp:<connectorId>`) that may be sent to `need.audience`, refreshed once if it is due.
    /// Blocking (a refresh is one HTTPS round trip). Writes one audit record either way.
    pub(crate) fn bearer_for(
        &self,
        connector: &str,
        need: &Need<'_>,
    ) -> Result<Bearer, BearerRefusal> {
        let out = self.issue(connector, need);
        // A malformed caller is never echoed into a log line.
        let caller = if valid_caller(need.caller) {
            need.caller
        } else {
            "invalid"
        };
        // A scope the caller made up is recorded only when it is a plain token.
        let scope = need
            .scope
            .filter(|s| s.len() <= 128 && s.bytes().all(|b| b.is_ascii_graphic() && b != b'"'));
        (self.audit)(&BearerAudit {
            at: now_unix(),
            // Only an id in one of the two forms is recorded as given.
            connector: if target(connector).is_some() {
                connector
            } else {
                "unknown"
            },
            audience_host: need.audience.host_str().unwrap_or(""),
            scope,
            caller,
            outcome: match &out {
                Ok(_) => "issued",
                Err(e) => e.code(),
            },
            refreshed: out.as_ref().is_ok_and(|b| b.refreshed),
        });
        out
    }

    fn issue(&self, connector: &str, need: &Need<'_>) -> Result<Bearer, BearerRefusal> {
        let target = target(connector).ok_or(BearerRefusal::UnknownConnector)?;
        if !valid_caller(need.caller) || !plain_https(need.audience) {
            return Err(BearerRefusal::BadRequest);
        }
        match target {
            Target::Native(service) => self.native(connector, service, need),
            Target::Mcp(id) => self.remote(connector, id, need),
        }
    }

    /// The gate every native call passes before a record is read.
    fn native_gate(&self, service: Service) -> Result<(), BearerRefusal> {
        if native_audiences(service).is_empty() {
            return Err(BearerRefusal::NotAgentUsable);
        }
        if !self.conns.is_configured(service) {
            return Err(BearerRefusal::Disabled);
        }
        Ok(())
    }

    fn native(
        &self,
        connector: &str,
        service: Service,
        need: &Need<'_>,
    ) -> Result<Bearer, BearerRefusal> {
        self.native_gate(service)?;
        let covered = native_audiences(service).iter().any(|base| {
            url::Url::parse(base).is_ok_and(|base| resource_covers(&base, need.audience))
        });
        if !covered {
            return Err(BearerRefusal::AudienceMismatch);
        }
        let before = self
            .conns
            .token_meta(service, self.vault)
            .map_err(|e| of_conn(&e))?;
        if !before.present {
            return Err(BearerRefusal::NotConnected);
        }
        if let Some(scope) = need.scope {
            let granted = before
                .scope
                .as_deref()
                .is_some_and(|sealed| scope_granted(sealed, scope));
            if !granted {
                return Err(BearerRefusal::ScopeNotGranted);
            }
        }
        let generation = before.connected_at.unwrap_or(0);
        match self
            .conns
            .fresh_access_token(service, self.vault, self.relay)
        {
            Ok(token) => {
                let after = self.conns.token_meta(service, self.vault).ok();
                let expires_at = after.as_ref().and_then(|m| m.expires_at);
                self.mcp.clear_notice(self.vault, connector);
                Ok(Bearer {
                    token,
                    expires_at,
                    refreshed: before.due(now_unix()) && expires_at != before.expires_at,
                })
            }
            Err(e) => {
                let refusal = of_conn(&e);
                if refusal == BearerRefusal::ReauthRequired {
                    // Once per sealed record, as for a remote connector.
                    self.mcp
                        .notify(self.vault, connector, generation, "expired");
                }
                Err(refusal)
            }
        }
    }

    fn remote(&self, _connector: &str, id: &str, need: &Need<'_>) -> Result<Bearer, BearerRefusal> {
        if !self.mcp_on {
            return Err(BearerRefusal::Disabled);
        }
        let before = store::read(self.vault, id).map_err(|e| match e {
            McpAuthError::Vault => BearerRefusal::VaultLocked,
            _ => BearerRefusal::NotConnected,
        })?;
        if !before.serves(need.audience) {
            return Err(BearerRefusal::AudienceMismatch);
        }
        if let Some(scope) = need.scope {
            let missing = before.missing_scopes.iter().any(|m| m == scope);
            let absent = before
                .scope
                .as_deref()
                .is_some_and(|sealed| !scope_granted(sealed, scope));
            if missing || absent {
                return Err(BearerRefusal::ScopeNotGranted);
            }
        }
        let token = self
            .mcp
            .bearer(self.vault, self.relay, id, need.audience)
            .map_err(of_mcp)?;
        let after = store::read(self.vault, id).ok();
        let expires_at = after.as_ref().and_then(|r| r.expires_at);
        Ok(Bearer {
            token,
            expires_at,
            refreshed: after
                .is_some_and(|r| r.access_token.expose() != before.access_token.expose()),
        })
    }

    /// The same decision without the token and without a network call. `connectors_list` reads
    /// it, so "connected" in the UI and "`bearer_for` would answer" are one rule. No audit
    /// record.
    pub(crate) fn ready(&self, connector: &str) -> Result<Readiness, BearerRefusal> {
        match target(connector).ok_or(BearerRefusal::UnknownConnector)? {
            Target::Native(service) => {
                self.native_gate(service)?;
                let meta = self
                    .conns
                    .token_meta(service, self.vault)
                    .map_err(|e| of_conn(&e))?;
                if !meta.present {
                    return Err(BearerRefusal::NotConnected);
                }
                let now = now_unix();
                let valid = meta.still_valid(now);
                if valid && !meta.due(now) {
                    Ok(Readiness::Ready)
                } else if meta.has_refresh {
                    Ok(Readiness::RefreshDue)
                } else if valid {
                    // Inside the skew with nothing to refresh with: usable until it expires.
                    Ok(Readiness::Ready)
                } else {
                    Err(BearerRefusal::ReauthRequired)
                }
            }
            Target::Mcp(id) => {
                if !self.mcp_on {
                    return Err(BearerRefusal::Disabled);
                }
                match self.mcp.readiness(self.vault, id) {
                    Ok(false) => Ok(Readiness::Ready),
                    Ok(true) => Ok(Readiness::RefreshDue),
                    Err(e) => Err(of_mcp(e)),
                }
            }
        }
    }

    /// The upstream answered 401 to a request that carried this connector's bearer. The sealed
    /// token is marked, so the next `bearer_for` refreshes once (or asks for a reconnect): for a
    /// remote MCP connector only on a `Bearer error="invalid_token"` challenge (the WP06 rule);
    /// for a native connector on any 401 except a challenge naming another error. Never touches
    /// the network.
    pub(crate) fn on_unauthorized(&self, connector: &str, www_authenticate: Option<&str>) {
        match target(connector) {
            Some(Target::Mcp(id)) => self.mcp.unauthorized(self.vault, id, www_authenticate),
            Some(Target::Native(service)) => {
                // A native connector's audience is the provider's own API, so a 401 to a request
                // that carried this token means the token is refused, whether or not the provider
                // sends a Bearer challenge (GitHub and Notion send none). Only a challenge that
                // names another error (a scope step-up) leaves the token as it is.
                let other_error = www_authenticate
                    .and_then(crate::connections::mcp_auth::discovery::parse_www_authenticate)
                    .and_then(|c| c.error)
                    .is_some_and(|e| e != "invalid_token");
                if !other_error && !native_audiences(service).is_empty() {
                    let _ = self.conns.mark_token_rejected(service, self.vault);
                }
            }
            None => {}
        }
    }
}
