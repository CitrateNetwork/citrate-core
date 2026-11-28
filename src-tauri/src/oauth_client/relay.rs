//! The Citrate token relay client (L6-WP05; relay built by L6-WP04 in citrate-identity,
//! `src/oauth-relay/routes.ts`, `docs/OAUTH_RELAY.md`).
//!
//! `POST https://auth.citrate.ai/oauth/relay/v1/{provider}/{token|refresh|revoke}`, JSON body,
//! `Authorization: Bearer <the member's auth.citrate.ai access token>`. The relay adds the
//! client secret server-side and returns the provider's token answer unchanged (`token`,
//! `refresh`), or `{"revoked":true,"upstream_status":N}` (`revoke`). The bearer is the member's
//! Citrate session, sent by `AuthManager::post_json_to_authority` to the pinned issuer only: this
//! module never sees it.

use crate::connections::ConnError;
use crate::custody::CustodyVault;
use crate::oidc::{AuthError, AuthManager};
use serde::Serialize;
use std::sync::{Mutex, MutexGuard, PoisonError};
use zeroize::Zeroizing;

/// The relay's path prefix on the authority (lanes/L6 section 3.1, frozen).
pub(crate) const RELAY_PATH_PREFIX: &str = "/oauth/relay/v1";

/// One relay operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelayOp {
    Token,
    Refresh,
    Revoke,
}

impl RelayOp {
    fn segment(self) -> &'static str {
        match self {
            RelayOp::Token => "token",
            RelayOp::Refresh => "refresh",
            RelayOp::Revoke => "revoke",
        }
    }
}

/// The path of one relay operation for one provider, on the authority.
pub(crate) fn relay_path(provider: &str, op: RelayOp) -> String {
    format!("{RELAY_PATH_PREFIX}/{provider}/{}", op.segment())
}

/// Why a relay call failed. Carries a status code at most, never a body (a relay error body can
/// echo request fields).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelayError {
    /// No Citrate session, or the relay answered 401 `not_signed_in` after one refresh.
    NotSignedIn,
    /// 429 `rate_limited`.
    RateLimited,
    /// 503 (`not_configured` / `relay_disabled`, or the host is down; a status alone cannot
    /// tell them apart), or a provider name the relay client refuses to put in a path.
    NotConfigured,
    /// Any other non-2xx (400 `bad_request`, 403 `client_not_permitted`, 404, 502
    /// `provider_rejected`, ...).
    Rejected(u16),
    /// A transport failure.
    Network,
    /// The vault holding the Citrate refresh token is locked or unavailable.
    Vault,
}

impl RelayError {
    /// The connection error for a failed relay call; `rejected` names what a rejection means for
    /// the operation (a code exchange that failed is `TokenExchange`).
    pub(crate) fn into_conn(self, rejected: ConnError) -> ConnError {
        match self {
            RelayError::NotSignedIn => ConnError::NotSignedIn,
            RelayError::RateLimited => ConnError::RateLimited,
            RelayError::NotConfigured => ConnError::NotConfigured,
            RelayError::Rejected(_) => rejected,
            RelayError::Network => ConnError::Network,
            RelayError::Vault => ConnError::Vault,
        }
    }

    /// A short reason for a log line or a member message (no body, no credential).
    pub(crate) fn reason(self) -> String {
        match self {
            RelayError::NotSignedIn => "not signed in to Citrate".to_string(),
            RelayError::RateLimited => "the Citrate relay is busy".to_string(),
            RelayError::NotConfigured => "the Citrate relay is not available for it".to_string(),
            RelayError::Rejected(status) => format!("the relay answered HTTP {status}"),
            RelayError::Network => "the Citrate relay could not be reached".to_string(),
            RelayError::Vault => "the secure vault is locked".to_string(),
        }
    }

    fn from_auth(e: AuthError) -> RelayError {
        match e {
            AuthError::Unauthorized | AuthError::NotSignedIn => RelayError::NotSignedIn,
            AuthError::Rejected(429) => RelayError::RateLimited,
            AuthError::Rejected(503) => RelayError::NotConfigured,
            AuthError::Rejected(status) => RelayError::Rejected(status),
            _ => RelayError::Network,
        }
    }

    /// A failed Citrate session refresh: a locked vault and a transport fault keep their own
    /// meaning; anything the authority refused means "sign in again".
    fn from_refresh(e: AuthError) -> RelayError {
        match e {
            AuthError::Custody => RelayError::Vault,
            AuthError::Network | AuthError::Timeout | AuthError::Unavailable => RelayError::Network,
            _ => RelayError::NotSignedIn,
        }
    }
}

/// The relay as the connection manager uses it: one JSON POST per operation. The production
/// transport is [`AuthorityRelay`]; tests script it.
pub(crate) trait RelayTransport {
    /// POST `body` to `/oauth/relay/v1/{provider}/{op}` as the signed-in member; the 2xx body.
    fn post(
        &self,
        provider: &str,
        op: RelayOp,
        body: &str,
    ) -> std::result::Result<Zeroizing<String>, RelayError>;

    /// Whether a relay call can carry a Citrate session right now (refreshing a missing
    /// in-memory session from the vault once). Checked before a connect binds the loopback or
    /// opens the browser, so a signed-out member is told to sign in before any consent screen.
    fn ready(&self) -> std::result::Result<(), RelayError>;
}

/// The member's Citrate session as the relay client uses it: the seam that pins the
/// refresh-once-then-retry rule. Production is [`AuthorityRelay`]; tests script it.
pub(crate) trait RelaySession {
    /// POST `body` to `path` on the pinned authority with the session bearer.
    fn post_json(&self, path: &str, body: &str) -> std::result::Result<String, AuthError>;
    /// Refresh the session from the vaulted refresh token.
    fn refresh(&self) -> std::result::Result<(), AuthError>;
    /// Whether a session (live or expired, with an identity) is present in memory.
    fn signed_in(&self) -> bool;
}

/// Serializes Citrate session refreshes started by the relay client. There is one vaulted
/// refresh token and the authority may rotate it, so two callers that see a 401 at once must not
/// both spend it. The guarded counter is the number of refreshes completed: a caller refreshes
/// only if none finished since it last read the counter, otherwise it retries with the session
/// the other caller refreshed. (Session refreshes started outside the relay client, by the
/// sign-in surface, do not take this gate.)
pub(crate) struct SessionGate(Mutex<u64>);

impl SessionGate {
    pub(crate) const fn new() -> Self {
        SessionGate(Mutex::new(0))
    }

    fn lock(&self) -> MutexGuard<'_, u64> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn generation(&self) -> u64 {
        *self.lock()
    }
}

/// The process-wide gate for [`AuthorityRelay`].
static SESSION_GATE: SessionGate = SessionGate::new();

/// A provider name the relay client will put in a path: the registry's lower-case names only,
/// so no caller can reach another path under the relay prefix.
fn valid_provider(provider: &str) -> bool {
    !provider.is_empty() && provider.len() <= 32 && provider.bytes().all(|b| b.is_ascii_lowercase())
}

/// One relay call with the session rule: on a 401 or a missing session, refresh the session
/// once (unless another caller just did) and retry once. The relay's own 401 comes from its
/// bearer check, before it calls the provider, so the retried code or refresh token was not
/// spent. (A provider 401 the relay passes through, for example `invalid_client`, also takes
/// this path; client authentication failures do not spend a grant, and the retry is bounded.)
pub(crate) fn post_with_session<S: RelaySession + ?Sized>(
    session: &S,
    gate: &SessionGate,
    provider: &str,
    op: RelayOp,
    body: &str,
) -> std::result::Result<Zeroizing<String>, RelayError> {
    if !valid_provider(provider) {
        return Err(RelayError::NotConfigured);
    }
    let path = relay_path(provider, op);
    let seen = gate.generation();
    match session.post_json(&path, body) {
        Ok(out) => Ok(Zeroizing::new(out)),
        Err(AuthError::Unauthorized | AuthError::NotSignedIn) => {
            {
                let mut done = gate.lock();
                if *done == seen {
                    session.refresh().map_err(RelayError::from_refresh)?;
                    *done += 1;
                }
            }
            session
                .post_json(&path, body)
                .map(Zeroizing::new)
                .map_err(RelayError::from_auth)
        }
        Err(e) => Err(RelayError::from_auth(e)),
    }
}

/// [`RelayTransport::ready`] over a session: present, or refreshed once from the vault.
pub(crate) fn ensure_session<S: RelaySession + ?Sized>(
    session: &S,
    gate: &SessionGate,
) -> std::result::Result<(), RelayError> {
    if session.signed_in() {
        return Ok(());
    }
    let mut done = gate.lock();
    if session.signed_in() {
        return Ok(());
    }
    session.refresh().map_err(RelayError::from_refresh)?;
    *done += 1;
    Ok(())
}

/// The production transport: the member's live session on auth.citrate.ai.
pub(crate) struct AuthorityRelay<'a> {
    auth: &'a AuthManager,
    vault: &'a CustodyVault,
}

impl<'a> AuthorityRelay<'a> {
    pub(crate) fn new(auth: &'a AuthManager, vault: &'a CustodyVault) -> Self {
        AuthorityRelay { auth, vault }
    }
}

impl RelaySession for AuthorityRelay<'_> {
    fn post_json(&self, path: &str, body: &str) -> std::result::Result<String, AuthError> {
        self.auth.post_json_to_authority(path, body)
    }

    fn refresh(&self) -> std::result::Result<(), AuthError> {
        // Answer the two cases that need no request first. `AuthManager::refresh` reports a
        // missing refresh slot as a custody failure; with the vault open that means there is no
        // Citrate session to restore, so the member is told to sign in, not that the vault is
        // locked.
        if !self.vault.is_unlocked() {
            return Err(AuthError::Custody);
        }
        let has_refresh_token = self
            .vault
            .list()
            .map(|slots| slots.iter().any(|s| s.name == crate::oidc::REFRESH_SLOT))
            .unwrap_or(true);
        if !has_refresh_token {
            return Err(AuthError::NotSignedIn);
        }
        self.auth.refresh(self.vault).map(|_| ())
    }

    fn signed_in(&self) -> bool {
        self.auth.status().signed_in
    }
}

impl RelayTransport for AuthorityRelay<'_> {
    fn post(
        &self,
        provider: &str,
        op: RelayOp,
        body: &str,
    ) -> std::result::Result<Zeroizing<String>, RelayError> {
        post_with_session(self, &SESSION_GATE, provider, op, body)
    }

    fn ready(&self) -> std::result::Result<(), RelayError> {
        // The token is sealed in the vault after consent, and an expired session can only be
        // refreshed from it, so a locked vault stops the connect before the consent screen.
        // (A present session whose access token has expired, with no refresh token sealed, is
        // still found only at the exchange: kit does not expose the session expiry.)
        if !self.vault.is_unlocked() {
            return Err(RelayError::Vault);
        }
        ensure_session(self, &SESSION_GATE)
    }
}

#[derive(Serialize)]
struct TokenRequest<'a> {
    code: &'a str,
    code_verifier: &'a str,
    redirect_uri: &'a str,
}

#[derive(Serialize)]
struct RefreshRequest<'a> {
    refresh_token: &'a str,
}

#[derive(Serialize)]
struct RevokeRequest<'a> {
    token: &'a str,
}

/// Serialize into a buffer sized up front for the worst case (`hint` is the field values'
/// length; JSON escapes a byte to at most six, a `\u00XX` escape, plus framing), so the code,
/// verifier or token is never left behind in a freed, unwiped reallocation.
fn to_body(
    value: &impl Serialize,
    hint: usize,
) -> std::result::Result<Zeroizing<String>, ConnError> {
    let mut buf = Zeroizing::new(Vec::with_capacity(
        hint.saturating_mul(6).saturating_add(128),
    ));
    serde_json::to_writer(&mut *buf, value).map_err(|_| ConnError::TokenExchange)?;
    let bytes = std::mem::take(&mut *buf);
    String::from_utf8(bytes).map(Zeroizing::new).map_err(|e| {
        drop(Zeroizing::new(e.into_bytes()));
        ConnError::TokenExchange
    })
}

/// `{ code, code_verifier, redirect_uri }`. No client id or secret: the relay adds both.
pub(crate) fn token_body(
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> std::result::Result<Zeroizing<String>, ConnError> {
    to_body(
        &TokenRequest {
            code,
            code_verifier: verifier,
            redirect_uri,
        },
        code.len() + verifier.len() + redirect_uri.len(),
    )
}

/// `{ refresh_token }`.
pub(crate) fn refresh_body(
    refresh_token: &str,
) -> std::result::Result<Zeroizing<String>, ConnError> {
    to_body(&RefreshRequest { refresh_token }, refresh_token.len())
}

/// `{ token }` (RFC 7009 field name; the relay maps it to the provider's own field).
pub(crate) fn revoke_body(token: &str) -> std::result::Result<Zeroizing<String>, ConnError> {
    to_body(&RevokeRequest { token }, token.len())
}
