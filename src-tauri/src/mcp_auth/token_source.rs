//! `ConnectorTokenSource` (lanes/L6 section 3.2, frozen): the only way L1's MCP gateway gets a
//! bearer for a remote server (L6-WP06 step 4).
//!
//! - A bearer is returned only for the resource the token is bound to (or a URL below it on the
//!   same origin); anything else is `ResourceMismatch`, and nothing is sent.
//!   The binding is checked on every record read, including the one read after waiting for
//!   another caller's refresh (the connector may have been reconnected to another resource).
//! - An expired token is refreshed once, single-flight per vault and connector: concurrent
//!   callers wait on one refresh and read the record it wrote. A rotated refresh token replaces
//!   the old one in the same vault put, so the old one is never sent again. A refresh writes only
//!   over the record it started from: a record replaced meanwhile (a reconnect) is kept and the
//!   refreshed grant is dropped.
//! - A refresh is sent only while the vault is unlocked. If the provider rotated the refresh
//!   token but its replacement cannot be sealed (the vault locked, or auto-locked, while the
//!   request was in flight), the old refresh token is recorded as consumed in memory, keyed by
//!   vault, connector, record generation and a SHA-256 digest of that token. Later calls return
//!   `ReauthRequired` (one deduplicated notice) and never send it again, so a provider with
//!   refresh-token reuse detection does not revoke the grant. A reconnect seals another token,
//!   which the marker does not match. The marker lives for the life of the process: the vault
//!   is locked when it is needed, so it cannot be sealed.
//! - Refresh, revoke, 401 marking and the connect flow's seal (`flow::seal_grant`) for one vault
//!   and connector run under one process-wide lock ([`lifecycle_lock`]), so a revoke never
//!   returns while a refresh can still write credentials back, and a refresh never writes over a
//!   reconnect that sealed after it read the record.
//! - Only an explicit `401` `Bearer error="invalid_token"` challenge marks the record; the next
//!   use refreshes once. Any other 401 leaves the record as it is. Either way the member is asked
//!   to reconnect when a refresh cannot help, once per vault and connector
//!   (`l6:connector-auth-required`, deduped until the connector works again).
//! - Revoke calls the server's revocation endpoint (or the relay; only an explicit
//!   `"revoked": true` answer is a confirmed revoke) and clears the slot whatever the answer.

use super::discovery::parse_www_authenticate;
use super::flow::{client_fields, relay_err, send_token_form, split_scopes, Grant};
use super::http::{self, McpHttp, Request};
use super::registration::{self, Client};
use super::store::{self, TokenRecord};
use super::McpAuthError;
use crate::connections::now_unix;
use crate::connections::oauth_client::relay::{RelayError, RelayOp, RelayTransport};
use crate::custody::CustodyVault;
use sha2::{Digest as _, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use zeroize::Zeroizing;

/// A token this close to its stated expiry is refreshed before use.
pub(crate) const REFRESH_SKEW_SECS: u64 = 60;

/// The token source L1's gateway calls (frozen interface).
pub trait ConnectorTokenSource: Send + Sync {
    /// A bearer for exactly this connector and this resource (RFC 8707 canonical URI).
    /// Refreshes once if expired. Never returns a token minted for another resource.
    fn bearer_for(
        &self,
        connector_id: &str,
        resource: &url::Url,
    ) -> Result<Zeroizing<String>, ConnectorAuthError>;
    /// Called by the gateway on an upstream 401 with its WWW-Authenticate header.
    fn on_unauthorized(&self, connector_id: &str, www_authenticate: Option<&str>);
}

/// Why no bearer (frozen interface).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorAuthError {
    NotConnected,
    VaultLocked,
    Expired,
    ReauthRequired,
    ResourceMismatch,
    Network,
}

/// Where an auth-required notice goes: `(connectorId, reason)`. Production emits the Tauri event
/// `l6:connector-auth-required`; tests record it.
pub(crate) type AuthRequiredSink = Box<dyn Fn(&str, &str) + Send + Sync>;

/// Which vault (member profile) and connector a lock or a notice belongs to. Each profile has its
/// own `CustodyVault`, held for the life of the app, so its address identifies the profile here.
type Key = (usize, String);

fn key(vault: &CustodyVault, connector_id: &str) -> Key {
    (std::ptr::from_ref(vault) as usize, connector_id.to_string())
}

/// One lifecycle lock per vault and connector, shared by every caller in the process.
static LIFECYCLE: LazyLock<Mutex<HashMap<Key, Arc<Mutex<()>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The lifecycle lock for this vault and connector: refresh, revoke, 401 marking and the connect
/// flow's seal take it around their record writes, and the GitHub migration around its check and
/// legacy-slot deletion. Never taken while already held: none of those paths calls another of
/// them under it.
pub(crate) fn lifecycle_lock(vault: &CustodyVault, connector_id: &str) -> Arc<Mutex<()>> {
    let mut map = LIFECYCLE.lock().unwrap_or_else(PoisonError::into_inner);
    map.entry(key(vault, connector_id)).or_default().clone()
}

/// The separator the provider joins scopes with in a record's `scope`: a fixed relay row's
/// (Slack: comma), else a space (RFC 6749 section 3.3).
pub(crate) fn scope_sep_of(rec: &TokenRecord) -> &'static str {
    if rec.client.kind != "relay" {
        return " ";
    }
    fixed_row_of(rec)
        .and_then(|row| row.scopes)
        .map_or(" ", |(_, sep)| sep)
}

/// The fixed client row for a sealed record: its issuer and its bound resource must both match
/// the row. A resource that does not parse matches no row (never an issuer-only match).
fn fixed_row_of(rec: &TokenRecord) -> Option<&'static registration::FixedClient> {
    let resource = url::Url::parse(&rec.resource).ok()?;
    registration::fixed_for(&rec.issuer, &resource)
}

/// The relay refresh request: `{ refresh_token, resource }`, borrowed.
#[derive(serde::Serialize)]
struct RelayRefreshRequest<'a> {
    refresh_token: &'a str,
    resource: &'a str,
}

/// The process-wide MCP token manager.
pub(crate) struct McpTokens {
    net: Box<dyn McpHttp>,
    /// Notices sent, per vault, connector and record generation (`connected_at`): a reconnect
    /// seals a new generation, so its own later failure notifies again.
    notified: Mutex<HashSet<(Key, u64)>>,
    /// Refresh tokens the provider rotated away whose replacement was never sealed, per vault,
    /// connector and record generation (`connected_at`, SHA-256 of the consumed token).
    consumed: Mutex<HashMap<Key, (u64, [u8; 32])>>,
    sink: AuthRequiredSink,
}

/// SHA-256 of a refresh token: identifies a consumed token without keeping it.
fn digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// Why a refresh produced no grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// Transport failure or timeout: the refresh token is kept for the next try.
    Unreachable,
    /// The server refused the refresh token itself (`invalid_grant`, RFC 6749 section 5.2; the
    /// relay's 400): it is dropped from the record.
    Dead,
    /// A 2xx answer that is not a usable grant (not JSON, a blank access token, a `token_type`
    /// that is not accepted, `flow::accepts_token_type`). The provider may have rotated the
    /// refresh token while answering, so the sealed one is treated as consumed: dropped from the
    /// record, and marked so it is never sent again even if that write fails.
    Unparsed,
    /// Anything else (a 5xx or other non-OAuth answer, 429, no client, no relay session): the
    /// member is asked to reconnect, and the refresh token is kept.
    Other,
}

impl Refused {
    fn of(e: &McpAuthError) -> Refused {
        match e {
            McpAuthError::Network | McpAuthError::Timeout => Refused::Unreachable,
            McpAuthError::TokenRejected("invalid_grant") => Refused::Dead,
            _ => Refused::Other,
        }
    }
}

/// What a revoke did at the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Revoked {
    NothingStored,
    /// The server (or the relay) confirmed the revoke.
    Confirmed,
    /// No revocation endpoint: the grant stays listed at the provider.
    NotSupported,
    /// Attempted, not confirmed (HTTP status, or 0 for a transport failure).
    Failed(u16),
}

impl McpTokens {
    pub(crate) fn new(net: Box<dyn McpHttp>, sink: AuthRequiredSink) -> Self {
        McpTokens {
            net,
            notified: Mutex::new(HashSet::new()),
            consumed: Mutex::new(HashMap::new()),
            sink,
        }
    }

    /// Ask the member to reconnect, once per vault, connector and record generation (the
    /// record's `connected_at`, or 0 when none is readable) until the connector works again.
    pub(crate) fn notify(
        &self,
        vault: &CustodyVault,
        connector_id: &str,
        generation: u64,
        reason: &str,
    ) {
        let first = self
            .notified
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((key(vault, connector_id), generation));
        if first {
            (self.sink)(connector_id, reason);
        }
    }

    /// Whether the member was asked to reconnect for this vault, connector and record generation.
    pub(crate) fn auth_required(
        &self,
        vault: &CustodyVault,
        connector_id: &str,
        generation: u64,
    ) -> bool {
        self.notified
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&(key(vault, connector_id), generation))
    }

    /// The connector works again in this vault (a fresh token): a later failure may notify again.
    pub(crate) fn clear_notice(&self, vault: &CustodyVault, connector_id: &str) {
        let k = key(vault, connector_id);
        self.notified
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(n, _)| *n != k);
    }

    /// Record that the provider rotated `refresh` away for this record and its replacement was
    /// not sealed. Called under the connector's lifecycle lock.
    fn mark_consumed(
        &self,
        vault: &CustodyVault,
        connector_id: &str,
        generation: u64,
        refresh: &str,
    ) {
        self.consumed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key(vault, connector_id), (generation, digest(refresh)));
    }

    /// Whether `refresh`, sealed in `rec`, was already consumed by a rotation that was never
    /// sealed. A marker for another generation or token (a reconnect sealed since) is dropped.
    fn is_consumed(&self, vault: &CustodyVault, rec: &TokenRecord, refresh: &str) -> bool {
        let k = key(vault, &rec.connector_id);
        let mut map = self.consumed.lock().unwrap_or_else(PoisonError::into_inner);
        match map.get(&k) {
            Some(&(generation, d)) if generation == rec.connected_at && d == digest(refresh) => {
                true
            }
            Some(_) => {
                map.remove(&k);
                false
            }
            None => false,
        }
    }

    /// The generation of the record now sealed for this connector (0 when none is readable).
    fn generation(vault: &CustodyVault, connector_id: &str) -> u64 {
        store::read(vault, connector_id).map_or(0, |r| r.connected_at)
    }

    /// What the sealed record can do now, from its metadata only (L6-WP20a): no network, no
    /// token out. `Ok(false)`: usable as sealed. `Ok(true)`: at or past expiry (or marked by a
    /// 401) with a refresh token that may still be sent, so the next [`Self::bearer`] refreshes.
    pub(crate) fn readiness(
        &self,
        vault: &CustodyVault,
        connector_id: &str,
    ) -> Result<bool, ConnectorAuthError> {
        let rec = read(vault, connector_id)?;
        if usable(&rec, now_unix()) {
            return Ok(false);
        }
        match rec.refresh_token.as_ref().filter(|t| !t.is_blank()) {
            Some(rt) if !self.is_consumed(vault, &rec, rt.expose()) => Ok(true),
            _ => Err(ConnectorAuthError::ReauthRequired),
        }
    }

    /// See [`ConnectorTokenSource::bearer_for`].
    pub(crate) fn bearer(
        &self,
        vault: &CustodyVault,
        relay: Option<&dyn RelayTransport>,
        connector_id: &str,
        resource: &url::Url,
    ) -> Result<Zeroizing<String>, ConnectorAuthError> {
        let rec = read(vault, connector_id)?;
        if !rec.serves(resource) {
            return Err(ConnectorAuthError::ResourceMismatch);
        }
        if usable(&rec, now_unix()) {
            return Ok(token_of(&rec));
        }
        let flight = lifecycle_lock(vault, connector_id);
        let _guard = flight.lock().unwrap_or_else(PoisonError::into_inner);
        // Another caller may have refreshed, or the connector been reconnected (possibly to
        // another resource), while this one waited: the binding is checked again on this read.
        let rec = read(vault, connector_id)?;
        if !rec.serves(resource) {
            return Err(ConnectorAuthError::ResourceMismatch);
        }
        if usable(&rec, now_unix()) {
            return Ok(token_of(&rec));
        }
        let Some(refresh) = rec.refresh_token.as_ref().filter(|t| !t.is_blank()) else {
            self.notify(vault, connector_id, rec.connected_at, "expired");
            return Err(if rec.needs_refresh {
                ConnectorAuthError::ReauthRequired
            } else {
                ConnectorAuthError::Expired
            });
        };
        let refresh = Zeroizing::new(refresh.expose().to_string());
        if self.is_consumed(vault, &rec, &refresh) {
            // The provider rotated this token away and its replacement was never sealed:
            // sending it again could trip reuse detection and revoke the whole grant.
            self.notify(vault, connector_id, rec.connected_at, "refresh_not_saved");
            return Err(ConnectorAuthError::ReauthRequired);
        }
        // Never send a refresh whose answer cannot be sealed: the vault may have auto-locked
        // since the read above.
        if !vault.is_unlocked() {
            return Err(ConnectorAuthError::VaultLocked);
        }
        match self.refresh(vault, relay, &rec, &refresh) {
            Ok(grant) => {
                // The provider rotated the refresh token: the sealed one is consumed. If the
                // replacement cannot be sealed below (the vault locked while the request was in
                // flight, or the write failed), the old one is marked so it is never sent again.
                let rotated = grant.refresh_token.as_ref().is_some_and(|t| !t.is_blank());
                let generation = rec.connected_at;
                let unsaved = |e: ConnectorAuthError| {
                    if rotated {
                        self.mark_consumed(vault, connector_id, generation, &refresh);
                        self.notify(vault, connector_id, generation, "refresh_not_saved");
                    }
                    e
                };
                // A reconnect seals under this lock, so it cannot land between this read and the
                // write below; one that sealed before the lock was taken (or a direct store
                // write) is caught here: write only over the record this refresh started from.
                // A replaced record is kept and judged on its own.
                let current = read(vault, connector_id).map_err(unsaved)?;
                if !same_generation(&current, &rec) {
                    if !current.serves(resource) {
                        return Err(ConnectorAuthError::ResourceMismatch);
                    }
                    if usable(&current, now_unix()) {
                        return Ok(token_of(&current));
                    }
                    return Err(ConnectorAuthError::Expired);
                }
                let fresh = merge(rec, grant);
                store::write(vault, &fresh)
                    .map_err(|_| unsaved(ConnectorAuthError::VaultLocked))?;
                self.clear_notice(vault, connector_id);
                if !usable(&fresh, now_unix()) {
                    return Err(ConnectorAuthError::ReauthRequired);
                }
                Ok(token_of(&fresh))
            }
            Err(Refused::Unreachable) => Err(ConnectorAuthError::Network),
            Err(e @ (Refused::Dead | Refused::Unparsed)) => {
                // The server said this refresh token is no good, or answered 2xx with nothing
                // usable (it may have rotated the token): forget it (only on the record it was
                // read from), so later calls ask for a reconnect without re-sending it.
                if e == Refused::Unparsed {
                    self.mark_consumed(vault, connector_id, rec.connected_at, &refresh);
                }
                if let Ok(mut current) = read(vault, connector_id) {
                    if same_generation(&current, &rec) {
                        current.refresh_token = None;
                        current.needs_refresh = true;
                        let _ = store::write(vault, &current);
                    }
                }
                let reason = if e == Refused::Unparsed {
                    "refresh_unusable"
                } else {
                    "refresh_rejected"
                };
                self.notify(vault, connector_id, rec.connected_at, reason);
                Err(ConnectorAuthError::ReauthRequired)
            }
            Err(Refused::Other) => {
                self.notify(vault, connector_id, rec.connected_at, "refresh_rejected");
                Err(ConnectorAuthError::ReauthRequired)
            }
        }
    }

    /// One refresh request (direct, or through the relay), carrying `resource`.
    fn refresh(
        &self,
        vault: &CustodyVault,
        relay: Option<&dyn RelayTransport>,
        rec: &TokenRecord,
        refresh_token: &str,
    ) -> Result<Grant, Refused> {
        let client = client_of(vault, rec).map_err(|_| Refused::Other)?;
        if let Client::Relay { provider, .. } = &client {
            let relay = relay.ok_or(Refused::Other)?;
            // Serialized from borrowed fields into a presized zeroizing buffer: the refresh
            // token is never copied into a plain string.
            let body = http::json_zeroizing_str(
                &RelayRefreshRequest {
                    refresh_token,
                    resource: &rec.resource,
                },
                refresh_token.len() + rec.resource.len(),
            )
            .map_err(|_| Refused::Other)?;
            let out = relay
                .post(provider, RelayOp::Refresh, &body)
                .map_err(|e| match e {
                    // The relay's 400 is the provider refusing the grant itself.
                    RelayError::Rejected(400) => Refused::Dead,
                    e => Refused::of(&relay_err(e)),
                })?;
            // The relay answers 200 only with the provider's 2xx: anything it carries that is
            // not a usable grant means the provider may already have rotated the token.
            // A refused answer's tokens are revoked through the relay before it is dropped.
            return super::flow::parse_grant_or_revoke(
                self.net.as_ref(),
                Some(relay),
                &client,
                None,
                200,
                &out,
            )
            .map_err(|_| Refused::Unparsed);
        }
        let endpoint = http::parse_checked(&rec.token_endpoint).map_err(|_| Refused::Other)?;
        let mut form: Vec<(&str, &str)> = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("resource", rec.resource.as_str()),
        ];
        client_fields(&client, &mut form);
        let reply = send_token_form(self.net.as_ref(), &endpoint, &client, &form)
            .map_err(|e| Refused::of(&e))?;
        let ok = (200..300).contains(&reply.status);
        let revocation = rec
            .revocation_endpoint
            .as_deref()
            .and_then(|u| http::parse_checked(u).ok());
        super::flow::parse_grant_or_revoke(
            self.net.as_ref(),
            None,
            &client,
            revocation.as_ref(),
            reply.status,
            &reply.body,
        )
        .map_err(|e| {
            if ok {
                Refused::Unparsed
            } else {
                Refused::of(&e)
            }
        })
    }

    /// See [`ConnectorTokenSource::on_unauthorized`].
    ///
    /// The 401 carries no token identity, so an `invalid_token` marks whatever record is sealed
    /// when it arrives: a late 401 from a request that used the old token can mark a record a
    /// reconnect has just sealed. The cost is one extra refresh (or, without a refresh token, a
    /// reconnect notice) for that record; no token is sent anywhere it was not before.
    pub(crate) fn unauthorized(&self, vault: &CustodyVault, connector_id: &str, www: Option<&str>) {
        let challenge = www.and_then(parse_www_authenticate);
        match challenge.as_ref().and_then(|c| c.error.as_deref()) {
            Some("invalid_token") => {}
            Some("insufficient_scope") => {
                // More scope needs the member's consent (step-up); a refresh cannot add scope.
                let generation = Self::generation(vault, connector_id);
                self.notify(vault, connector_id, generation, "insufficient_scope");
                return;
            }
            // No header, another scheme, or a Bearer challenge without invalid_token: nothing
            // says the token is bad, so the record is left as it is.
            _ => {
                let generation = Self::generation(vault, connector_id);
                self.notify(vault, connector_id, generation, "unauthorized");
                return;
            }
        }
        let flight = lifecycle_lock(vault, connector_id);
        let _guard = flight.lock().unwrap_or_else(PoisonError::into_inner);
        let Ok(mut rec) = store::read(vault, connector_id) else {
            return;
        };
        let has_refresh = rec.refresh_token.as_ref().is_some_and(|t| !t.is_blank());
        rec.needs_refresh = true;
        let _ = store::write(vault, &rec);
        if !has_refresh {
            self.notify(vault, connector_id, rec.connected_at, "invalid_token");
        }
    }

    /// Revoke at the server where possible, then clear the slot whatever the answer. Runs under
    /// the connector's lifecycle lock: a refresh in flight finishes first and its rotated token
    /// is the one revoked, and nothing can write the record back after this returns.
    pub(crate) fn revoke(
        &self,
        vault: &CustodyVault,
        relay: Option<&dyn RelayTransport>,
        connector_id: &str,
    ) -> Result<Revoked, McpAuthError> {
        let flight = lifecycle_lock(vault, connector_id);
        let _guard = flight.lock().unwrap_or_else(PoisonError::into_inner);
        let rec = match store::read(vault, connector_id) {
            Ok(r) => r,
            Err(McpAuthError::Vault) => return Err(McpAuthError::Vault),
            Err(_) => return Ok(Revoked::NothingStored),
        };
        let token = rec
            .refresh_token
            .as_ref()
            .filter(|t| !t.is_blank())
            .unwrap_or(&rec.access_token);
        let hint = if rec.refresh_token.as_ref().is_some_and(|t| !t.is_blank()) {
            "refresh_token"
        } else {
            "access_token"
        };
        let outcome = match client_of(vault, &rec) {
            Ok(Client::Relay { provider, .. }) => match relay {
                Some(relay) => match super::flow::relay_revoke_body(token.expose()) {
                    Ok(body) => match relay.post(provider, RelayOp::Revoke, &body) {
                        Ok(answer) => relay_revoked(&answer),
                        Err(_) => Revoked::Failed(0),
                    },
                    Err(_) => Revoked::Failed(0),
                },
                None => Revoked::Failed(0),
            },
            Ok(client) => match rec.revocation_endpoint.as_deref().map(http::parse_checked) {
                Some(Ok(endpoint)) => {
                    let mut form: Vec<(&str, &str)> =
                        vec![("token", token.expose()), ("token_type_hint", hint)];
                    client_fields(&client, &mut form);
                    let basic = match &client {
                        Client::Confidential {
                            client_id,
                            secret,
                            basic: true,
                        } => Some((client_id.as_str(), secret.expose())),
                        _ => None,
                    };
                    match http::send(
                        self.net.as_ref(),
                        &endpoint,
                        Request::PostForm { form: &form, basic },
                    ) {
                        Ok(r) if (200..300).contains(&r.status) => Revoked::Confirmed,
                        Ok(r) => Revoked::Failed(r.status),
                        Err(_) => Revoked::Failed(0),
                    }
                }
                _ => Revoked::NotSupported,
            },
            Err(_) => Revoked::Failed(0),
        };
        store::clear(vault, connector_id)?;
        self.clear_notice(vault, connector_id);
        self.consumed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&key(vault, connector_id));
        Ok(outcome)
    }
}

/// The relay's revoke answer, `{"revoked":true,"upstream_status":N}` on success. Only an explicit
/// `"revoked": true` is confirmed; `false` is the upstream's failure (its status when given), and
/// a missing field or a body that is not JSON is not a confirmation.
fn relay_revoked(body: &str) -> Revoked {
    #[derive(serde::Deserialize)]
    struct Answer {
        #[serde(default)]
        revoked: Option<bool>,
        #[serde(default)]
        upstream_status: Option<u16>,
    }
    match serde_json::from_str::<Answer>(body) {
        Ok(Answer {
            revoked: Some(true),
            ..
        }) => Revoked::Confirmed,
        Ok(Answer {
            revoked: Some(false),
            upstream_status: Some(s),
        }) => Revoked::Failed(s),
        _ => Revoked::Failed(0),
    }
}

/// Whether `current` is still the record a refresh started from (not replaced by a reconnect).
fn same_generation(current: &TokenRecord, started: &TokenRecord) -> bool {
    current.connected_at == started.connected_at
        && current.resource == started.resource
        && current.issuer == started.issuer
        && current.client == started.client
        && current.access_token.expose() == started.access_token.expose()
        && current.refresh_token.as_ref().map(|t| t.expose())
            == started.refresh_token.as_ref().map(|t| t.expose())
}

fn read(vault: &CustodyVault, connector_id: &str) -> Result<TokenRecord, ConnectorAuthError> {
    store::read(vault, connector_id).map_err(|e| match e {
        McpAuthError::Vault => ConnectorAuthError::VaultLocked,
        _ => ConnectorAuthError::NotConnected,
    })
}

fn usable(rec: &TokenRecord, now: u64) -> bool {
    !rec.needs_refresh
        && !rec.access_token.is_blank()
        && rec
            .expires_at
            .is_none_or(|exp| exp > now.saturating_add(REFRESH_SKEW_SECS))
}

fn token_of(rec: &TokenRecord) -> Zeroizing<String> {
    Zeroizing::new(rec.access_token.expose().to_string())
}

/// The client a sealed record was connected with (a DCR client re-reads its sealed secret).
fn client_of(vault: &CustodyVault, rec: &TokenRecord) -> Result<Client, McpAuthError> {
    match rec.client.kind.as_str() {
        "cimd" => Ok(Client::Public {
            kind: "cimd",
            client_id: rec.client.client_id.clone(),
        }),
        "dcr" => registration::sealed_dcr(vault, &rec.issuer)
            .filter(|d| d.client_id == rec.client.client_id)
            .ok_or(McpAuthError::ReauthRequired)
            // A sealed registration that no longer validates needs a reconnect.
            .and_then(|d| registration::dcr_client(d).map_err(|_| McpAuthError::ReauthRequired)),
        "relay" => {
            let row = fixed_row_of(rec).ok_or(McpAuthError::ReauthRequired)?;
            let provider = rec.client.provider.as_deref().unwrap_or("");
            match row.client_id {
                Some(id) if row.provider == provider && id == rec.client.client_id => {
                    Ok(Client::Relay {
                        provider: row.provider,
                        client_id: id,
                        redirect_uri: row.redirect_uri,
                    })
                }
                _ => Err(McpAuthError::ReauthRequired),
            }
        }
        _ => Err(McpAuthError::ReauthRequired),
    }
}

/// The record after a refresh: the new access token, the rotated refresh token when the server
/// sent one (else the old one), the new expiry, the first `connected_at`. An explicit `scope`
/// replaces the granted scope and recomputes `missing_scopes` against the requested set.
fn merge(mut rec: TokenRecord, grant: Grant) -> TokenRecord {
    rec.access_token = grant.access_token;
    if let Some(rt) = grant.refresh_token.filter(|t| !t.is_blank()) {
        rec.refresh_token = Some(rt);
    }
    rec.expires_at = grant.expires_in.map(|e| now_unix().saturating_add(e));
    if let Some(scope) = grant.scope {
        if let Some(requested) = requested_scopes(&rec) {
            let granted = split_scopes(&scope, scope_sep_of(&rec));
            rec.missing_scopes = requested
                .into_iter()
                .filter(|s| !granted.contains(&s.as_str()))
                .collect();
        }
        rec.scope = Some(scope);
    }
    rec.needs_refresh = false;
    rec
}

/// The scopes the connection asked for, in order: the granted scope plus the ones it lacked
/// (`missing_scopes` is the requested set less the granted one).
///
/// A record sealed with no `scope` (the connect answer omitted it, RFC 6749 section 5.1, before
/// the connect flow sealed the requested scopes in its place) has no stored request. For a
/// fixed client row that names its scopes (Slack) the request is that list, so a narrowed
/// refresh is still seen. Otherwise `None`: no narrowing is visible, `missing_scopes` stays
/// empty, and the first scope a refresh states becomes the baseline later refreshes are
/// compared with. Such a record is unrestricted only as far as its stored state can show.
fn requested_scopes(rec: &TokenRecord) -> Option<Vec<String>> {
    let base: Vec<String> = match rec.scope.as_deref() {
        Some(scope) => split_scopes(scope, scope_sep_of(rec))
            .into_iter()
            .map(str::to_string)
            .collect(),
        None if rec.client.kind == "relay" => fixed_row_of(rec)?
            .scopes?
            .0
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        None => return None,
    };
    let mut out: Vec<String> = Vec::new();
    for s in base.into_iter().chain(rec.missing_scopes.iter().cloned()) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    Some(out)
}

/// The token source bound to the vault and the member's relay session for one call site.
pub(crate) struct BoundTokenSource<'a> {
    pub tokens: &'a McpTokens,
    pub vault: &'a CustodyVault,
    pub relay: Option<&'a (dyn RelayTransport + Sync)>,
}

impl ConnectorTokenSource for BoundTokenSource<'_> {
    fn bearer_for(
        &self,
        connector_id: &str,
        resource: &url::Url,
    ) -> Result<Zeroizing<String>, ConnectorAuthError> {
        let relay = self.relay.map(|r| r as &dyn RelayTransport);
        self.tokens
            .bearer(self.vault, relay, connector_id, resource)
    }

    fn on_unauthorized(&self, connector_id: &str, www_authenticate: Option<&str>) {
        self.tokens
            .unauthorized(self.vault, connector_id, www_authenticate);
    }
}

/// The app's one token source state (L6-WP11b): every in-app caller (the Connected tab's revoke
/// now, L1's gateway through [`BoundTokenSource`] later) shares it, so the consumed-refresh and
/// notice records it keeps are the same for all of them. Built on first use with the live HTTP
/// client and the Tauri event sink.
pub(crate) fn app_tokens(app: &tauri::AppHandle) -> &'static McpTokens {
    static APP_TOKENS: std::sync::OnceLock<McpTokens> = std::sync::OnceLock::new();
    APP_TOKENS
        .get_or_init(|| McpTokens::new(Box::new(super::http::LiveHttp), tauri_sink(app.clone())))
}

/// The production sink: the `l6:connector-auth-required { connectorId, reason }` event (L3's
/// inbox renders it; it never carries an approve button, F-13).
pub(crate) fn tauri_sink(app: tauri::AppHandle) -> AuthRequiredSink {
    Box::new(move |connector_id: &str, reason: &str| {
        use tauri::Emitter as _;
        let _ = app.emit(
            "l6:connector-auth-required",
            serde_json::json!({ "connectorId": connector_id, "reason": reason }),
        );
    })
}
