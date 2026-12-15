//! Refresh an expired connection token before use (L6-WP05b).
//!
//! [`ConnectionManager::fresh_access_token`] returns the sealed access token while it is valid.
//! When the provider's stated expiry is near or past and a refresh token is sealed, it refreshes
//! once (through the relay in relay mode), seals the new record in one vault put, and returns the
//! new token. A rotated refresh token replaces the old one in that same put, so the old one is
//! never sent again. Any failure means "connect again" (`ReauthRequired`); it never loops.

use super::relay::{self, RelayError, RelayOp, RelayTransport};
use crate::connections::{
    now_unix, put_record, slot, ClientPlan, ConnError, ConnectionManager, SealedRecord, Service,
    StoredConnection,
};
use crate::custody::CustodyVault;
use zeroize::Zeroizing;

/// A token this close to its stated expiry is refreshed before use.
pub(crate) const REFRESH_SKEW_SECS: u64 = 60;

impl ConnectionManager {
    /// The service's access token for an in-process request, refreshed once if it has expired.
    /// I-2: crate-private and never reachable from a `#[tauri::command]` return value.
    pub(crate) fn fresh_access_token(
        &self,
        service: Service,
        vault: &CustodyVault,
        relay: Option<&dyn RelayTransport>,
    ) -> std::result::Result<Zeroizing<String>, ConnError> {
        // One refresh at a time per service: a second caller for the same service waits, then
        // reads the record the first wrote. Another service's refresh does not wait on this one.
        let lock = self.service_refresh_lock(service);
        let _guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let rec = read_record(service, vault)?;
        let now = now_unix();
        let present = !rec.access_token.expose().is_empty();
        let still_valid = present && rec.expires_at.is_none_or(|exp| exp > now);
        let due = rec
            .expires_at
            .is_some_and(|exp| exp <= now.saturating_add(REFRESH_SKEW_SECS));
        let current = || Zeroizing::new(rec.access_token.expose().to_string());
        if still_valid && !due {
            return Ok(current());
        }
        let Some(refresh_token) = rec.refresh_token.as_ref().filter(|t| !t.is_blank()) else {
            if still_valid {
                // Inside the skew with nothing to refresh with: usable until it expires.
                return Ok(current());
            }
            self.log(&format!(
                "connections: {} token expired and no refresh token is sealed; connect again",
                service.id()
            ));
            return Err(ConnError::ReauthRequired);
        };
        let plan = match self.plan(service) {
            Ok(plan) => plan,
            Err(_) if still_valid => return Ok(current()),
            Err(_) => return Err(ConnError::ReauthRequired),
        };
        // Set when the relay says the refresh token itself was refused (a 400, or a 2xx answer
        // carrying no usable token): that token is dead and is forgotten below.
        let mut refused = false;
        let relay_mode = matches!(plan, ClientPlan::Relay { .. });
        let body = match &plan {
            ClientPlan::Relay { provider, .. } => match relay {
                Some(relay) => relay::refresh_body(refresh_token.expose()).and_then(|req| {
                    relay.post(provider, RelayOp::Refresh, &req).map_err(|e| {
                        refused = e == RelayError::Rejected(400);
                        e.into_conn(ConnError::ReauthRequired)
                    })
                }),
                None => Err(ConnError::NotSignedIn),
            },
            // The dev file (debug builds) or a public client: straight to the provider.
            _ => self.post_provider_form(
                service.token_endpoint(),
                &plan.direct_refresh_params(refresh_token.expose()),
            ),
        };
        let sealed = body.and_then(|body| {
            self.seal_token_response(service, &body, vault, Some(&rec))
                .inspect_err(|e| refused |= relay_mode && *e == ConnError::TokenExchange)
        });
        if let Err(e) = sealed {
            self.log(&format!(
                "connections: {} refresh via {} failed: {e}",
                service.id(),
                plan.mode()
            ));
            if still_valid {
                return Ok(current());
            }
            if refused && forget_refresh_token(service, &rec, vault).is_ok() {
                // Later uses go straight to "connect again" instead of re-sending a dead token.
                self.log(&format!(
                    "connections: {} refresh token refused; forgotten until the member connects again",
                    service.id()
                ));
            }
            return Err(match e {
                ConnError::NotSignedIn
                | ConnError::RateLimited
                | ConnError::Vault
                | ConnError::Network => e,
                _ => ConnError::ReauthRequired,
            });
        }
        self.log(&format!(
            "connections: {} token refreshed via {}",
            service.id(),
            plan.mode()
        ));
        let fresh = read_record(service, vault)?;
        if fresh.access_token.expose().is_empty()
            || fresh.expires_at.is_some_and(|exp| exp <= now_unix())
        {
            // Refreshed once and still not usable: never loop.
            return Err(ConnError::ReauthRequired);
        }
        Ok(Zeroizing::new(fresh.access_token.expose().to_string()))
    }
}

/// What a sealed connection record says about its token, without the token (L6-WP20a). The
/// connector bearer seam (`lanes::l6::bearer`) decides readiness and the scope check from this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TokenMeta {
    /// An access token is sealed (not blank).
    pub present: bool,
    /// The provider's stated expiry, unix seconds.
    pub expires_at: Option<u64>,
    /// A refresh token is sealed (not blank).
    pub has_refresh: bool,
    /// The scope string sealed at consent, as the provider spelled it.
    pub scope: Option<String>,
    pub connected_at: Option<u64>,
}

impl TokenMeta {
    /// The token is sealed and inside its stated life.
    pub(crate) fn still_valid(&self, now: u64) -> bool {
        self.present && self.expires_at.is_none_or(|exp| exp > now)
    }

    /// The stated expiry is inside the refresh skew, or past.
    pub(crate) fn due(&self, now: u64) -> bool {
        self.expires_at
            .is_some_and(|exp| exp <= now.saturating_add(REFRESH_SKEW_SECS))
    }
}

impl ConnectionManager {
    /// The sealed record's metadata for `service`. `NotConnected` when the slot is absent,
    /// `Vault` when the vault is locked (never forces an unlock). No token leaves the vault read.
    pub(crate) fn token_meta(
        &self,
        service: Service,
        vault: &CustodyVault,
    ) -> std::result::Result<TokenMeta, ConnError> {
        let rec = read_record(service, vault)?;
        Ok(TokenMeta {
            present: !rec.access_token.expose().is_empty(),
            expires_at: rec.expires_at,
            has_refresh: rec.refresh_token.as_ref().is_some_and(|t| !t.is_blank()),
            scope: rec.scope.clone(),
            connected_at: rec.connected_at,
        })
    }

    /// The provider said this access token is no good (`401` with `invalid_token`): mark the
    /// sealed record expired, so the next use refreshes once (or asks the member to connect again
    /// when no refresh token is sealed) and the refused token is never sent again. Under the
    /// service's refresh lock; a missing record or a locked vault is left as it is.
    pub(crate) fn mark_token_rejected(
        &self,
        service: Service,
        vault: &CustodyVault,
    ) -> std::result::Result<(), ConnError> {
        let lock = self.service_refresh_lock(service);
        let _guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let rec = read_record(service, vault)?;
        let record = StoredConnection {
            access_token: rec.access_token.expose(),
            refresh_token: rec.refresh_token.as_ref().map(|t| t.expose()),
            token_type: rec.token_type.as_deref(),
            scope: rec.scope.as_deref(),
            expires_at: Some(0),
            connected_at: rec.connected_at.unwrap_or_else(now_unix),
        };
        put_record(service, &record, vault)
    }
}

/// The whole sealed record for `service`. `NotConnected` when the slot is absent; `Vault` when
/// the vault is locked (a read never forces an unlock).
pub(in crate::connections) fn read_record(
    service: Service,
    vault: &CustodyVault,
) -> std::result::Result<SealedRecord, ConnError> {
    if !vault.is_unlocked() {
        return Err(ConnError::Vault);
    }
    let bytes = vault
        .custody_get(&slot(service))
        .map_err(|_| ConnError::NotConnected)?;
    serde_json::from_slice(&bytes).map_err(|_| ConnError::NotConnected)
}

/// Rewrite `service`'s record without its refresh token (in one vault put), keeping the rest.
fn forget_refresh_token(
    service: Service,
    rec: &SealedRecord,
    vault: &CustodyVault,
) -> std::result::Result<(), ConnError> {
    let record = StoredConnection {
        access_token: rec.access_token.expose(),
        refresh_token: None,
        token_type: rec.token_type.as_deref(),
        scope: rec.scope.as_deref(),
        expires_at: rec.expires_at,
        connected_at: rec.connected_at.unwrap_or_else(now_unix),
    };
    put_record(service, &record, vault)
}
