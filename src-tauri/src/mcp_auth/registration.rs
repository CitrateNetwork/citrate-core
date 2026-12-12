//! Client registration (L6-WP06 step 2), in the MCP authorization specification 2025-11-25 order
//! ("Client Registration Approaches"; lead decision 2026-11-28):
//!
//! 1. A pre-registered client, when Citrate has a configured fixed row for the server's issuer
//!    and the discovered resource is one of that provider's own MCP servers (rows below; the
//!    secret is in the Citrate relay, only the public id is compiled in). A third-party server
//!    that names the provider's issuer never gets the row: see [`FixedClient::resources`].
//! 2. CIMD, when the authorization server advertises `client_id_metadata_document_supported` and
//!    accepts a public client at its token endpoint ([`public_client_allowed`]). The client id is
//!    [`super::CIMD_CLIENT_ID`], a public client (`token_endpoint_auth_method: none`).
//! 3. Dynamic client registration (RFC 7591), when `registration_endpoint` is present. Registered
//!    once per issuer, sealed in `connection-dcr-<issuer hash>`, reused after. The registration is
//!    serialized per issuer (lookup, POST and seal under one lock), and a registration whose
//!    method and secret do not agree, or whose redirect URIs leave out the loopback, is refused
//!    before it is sealed; method and secret are checked again when it is read, and a record
//!    whose secret has expired (`client_secret_expires_at`) is registered again.
//!
//! A fixed row without a compiled client id is skipped; if nothing else applies its reason is
//! reported.

use super::discovery::{issuers_match, resource_covers, AsMetadata};
use super::http::{self, McpHttp, Request};
use super::{store, McpAuthError, CIMD_CLIENT_ID, LOOPBACK_REDIRECT};
use crate::custody::CustodyVault;
use crate::secret::SecretString;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use url::Url;

/// A fixed client: a provider whose authorization server offers no CIMD and no DCR. The secret
/// is in the relay deployment (`<PROVIDER>_CLIENT_SECRET`); only the public id is compiled in.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FixedClient {
    /// The relay provider name (`/oauth/relay/v1/{provider}/..`).
    pub provider: &'static str,
    /// The issuer this row serves (compared with [`issuers_match`]).
    pub issuer: &'static str,
    pub client_id: Option<&'static str>,
    /// The redirect registered on the provider's app.
    pub redirect_uri: &'static str,
    /// Why `client_id` is `None`, naming the missing registration.
    pub reason: Option<&'static str>,
    /// Endpoints for an issuer that publishes no RFC 8414 metadata. `None` when the issuer
    /// publishes its metadata.
    pub static_endpoints: Option<(&'static str, &'static str)>,
    /// The scopes this client asks for, when narrower than the server's list, and how the
    /// provider joins them in the `scope` parameter. `None`: the discovered scopes, space-joined.
    pub scopes: Option<(&'static [&'static str], &'static str)>,
    /// The host of the provider's authorization endpoint when it is not the issuer's host (the
    /// browser is opened only on the issuer's host or this one; `flow::check_browser_url`).
    pub authorize_host: Option<&'static str>,
    /// The provider's own MCP servers: their published PRM `resource`. The row serves a
    /// discovered resource only when one of these covers it ([`resource_covers`]). Without this
    /// a hostile MCP server could name the provider's issuer as its authorization server and get
    /// Citrate's provider client through the relay: the member would see the provider's genuine
    /// consent screen, and the token (GitHub and Slack ignore the RFC 8707 `resource`) would then
    /// be sent to the hostile server (a confused deputy).
    pub resources: &'static [&'static str],
}

impl FixedClient {
    /// Whether this row serves the discovered `resource`.
    pub(crate) fn serves(&self, resource: &Url) -> bool {
        self.resources
            .iter()
            .any(|r| Url::parse(r).is_ok_and(|r| resource_covers(&r, resource)))
    }
}

/// The Slack Core app's public OAuth client id (lead, 2026-11-28).
pub(crate) const SLACK_CLIENT_ID: &str = "12717982880023.12719622703127";

/// Why the Asana row has no compiled client id: the Citrate Core Asana MCP app is registered
/// (owner, 2026-11-29) and the relay's `asana` row is deployed (citrate-identity #59), but its
/// public client id is not compiled in yet.
const ASANA_ID_PENDING: &str = "the Citrate Core Asana MCP app's public client id is not \
     compiled into this build yet (relay row asana is deployed; docs/CONNECTIONS_RUNBOOK.md \
     section 7)";

/// Why the HubSpot row has no compiled client id (same state as Asana; relay row `hubspot`).
const HUBSPOT_ID_PENDING: &str = "the Citrate Core HubSpot MCP auth app's public client id is \
     not compiled into this build yet (relay row hubspot is deployed; \
     docs/CONNECTIONS_RUNBOOK.md section 7)";

/// The fixed rows (provider matrix 2026-11-28; lanes/L6 WP13 for GitHub).
pub(crate) const FIXED_CLIENTS: &[FixedClient] = &[
    FixedClient {
        provider: "github",
        issuer: "https://github.com/login/oauth",
        client_id: Some(crate::connections::oauth_client::GITHUB_CLIENT_ID),
        redirect_uri: LOOPBACK_REDIRECT,
        reason: None,
        // Endpoints from GitHub's docs: github.com publishes no RFC 8414 metadata. GitHub OAuth Apps
        // support PKCE S256. The token exchange goes through the relay's `github` row. To be
        // proven live by the cutover sign-in.
        static_endpoints: Some((
            "https://github.com/login/oauth/authorize",
            "https://github.com/login/oauth/access_token",
        )),
        scopes: None,
        authorize_host: None,
        // The GitHub MCP server's PRM `resource` (provider matrix 2026-11-28).
        resources: &["https://api.githubcopilot.com/mcp"],
    },
    FixedClient {
        provider: "slack",
        issuer: "https://mcp.slack.com",
        // The Slack Core app (app id A0CM5JALP3R) OAuth client id: public, it is in every
        // authorize URL. Its secret is in the relay's `slack` row (oauth.v2.user.access).
        client_id: Some(SLACK_CLIENT_ID),
        redirect_uri: crate::connections::HOSTED_REDIRECT_URI,
        reason: None,
        static_endpoints: None,
        // Slack's v2_user authorize takes the user scopes in `scope`, comma-joined, and rejects
        // `user_scope` (lead's live check 2026-11-28T06:18Z; docs.slack.dev installing-with-oauth).
        scopes: Some((
            &[
                "search:read.public",
                "channels:read",
                "channels:history",
                "users:read",
            ],
            ",",
        )),
        // Slack's MCP issuer is mcp.slack.com; its authorize page is on slack.com.
        authorize_host: Some("slack.com"),
        // The Slack MCP server's PRM `resource` (provider matrix 2026-11-28).
        resources: &["https://mcp.slack.com"],
    },
    FixedClient {
        provider: "notion",
        issuer: "https://mcp.notion.com",
        client_id: None,
        redirect_uri: crate::connections::HOSTED_REDIRECT_URI,
        // Not the Notion Core integration id: that client lives at api.notion.com (the native
        // connector, `oauth_client::providers`), and the relay's `notion` row exchanges there.
        // mcp.notion.com is its own authorization server and offers CIMD, which is used.
        reason: Some(
            "Notion's MCP authorization server (mcp.notion.com) has no Citrate pre-registered \
             client; it offers CIMD, which is used",
        ),
        static_endpoints: None,
        scopes: None,
        authorize_host: None,
        // The Notion MCP server's PRM `resource` (provider matrix 2026-11-28).
        resources: &["https://mcp.notion.com/mcp"],
    },
    FixedClient {
        provider: "asana",
        // Asana's v2 MCP server names app.asana.com as its authorization server, which offers
        // no CIMD and no DCR ("self-service pre-registration" of an MCP app). Metadata is
        // published (authorize /-/oauth_authorize on the issuer's host, token /-/oauth_token,
        // client_secret_post or _basic, PKCE S256, revocation /-/oauth_revoke; probed
        // 2026-12-12), so no static endpoints.
        issuer: "https://app.asana.com",
        client_id: None,
        redirect_uri: crate::connections::HOSTED_REDIRECT_URI,
        reason: Some(ASANA_ID_PENDING),
        static_endpoints: None,
        // The PRM lists the one scope `default`, which discovery sends as it is.
        scopes: None,
        authorize_host: None,
        // The Asana v2 MCP server's PRM `resource` (v1 /sse answers 410).
        resources: &["https://mcp.asana.com/v2/mcp"],
    },
    FixedClient {
        provider: "hubspot",
        // HubSpot's MCP server is its own authorization server (user-level MCP auth app; no
        // CIMD, no DCR). Authorize /oauth/authorize/user on the issuer's host, token
        // /oauth/v3/token, client_secret_post only, PKCE S256, no revocation endpoint (probed
        // 2026-12-12). Refresh tokens are single use; the relay passes the replacement through.
        issuer: "https://mcp.hubspot.com",
        client_id: None,
        redirect_uri: crate::connections::HOSTED_REDIRECT_URI,
        reason: Some(HUBSPOT_ID_PENDING),
        static_endpoints: None,
        // The PRM lists no scopes; the app's scopes are set on the HubSpot app itself.
        scopes: None,
        authorize_host: None,
        // The HubSpot MCP server's PRM `resource` (endpoint `/`, resource without the slash).
        resources: &["https://mcp.hubspot.com"],
    },
];

/// The fixed row for `issuer` that serves `resource` ([`FixedClient::serves`]), if any. A row
/// for the issuer that does not serve the resource is no row: that server is not the provider's.
pub(crate) fn fixed_for(issuer: &str, resource: &Url) -> Option<&'static FixedClient> {
    FIXED_CLIENTS
        .iter()
        .find(|r| issuers_match(r.issuer, issuer) && r.serves(resource))
}

/// Discovery's fallback: metadata for a fixed-row issuer that publishes none, only for one of
/// that provider's own resources. Another resource naming the issuer gets no endpoints, so
/// discovery refuses it.
pub(crate) fn fixed_metadata(issuer: &str, resource: &Url) -> Option<AsMetadata> {
    let row = fixed_for(issuer, resource)?;
    let (authorize, token) = row.static_endpoints?;
    Some(AsMetadata {
        issuer: row.issuer.to_string(),
        authorization_endpoint: http::parse_checked(authorize).ok()?,
        token_endpoint: http::parse_checked(token).ok()?,
        registration_endpoint: None,
        revocation_endpoint: None,
        cimd_supported: false,
        iss_parameter_supported: false,
        token_auth_methods: None,
    })
}

/// Which registration path the metadata allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    Cimd,
    Dcr,
    Fixed(&'static FixedClient),
}

/// Whether the token endpoint accepts a public client (`token_endpoint_auth_method: none`).
///
/// An explicit `token_endpoint_auth_methods_supported` list must contain `none`: an issuer that
/// lists only confidential methods (Hugging Face lists `client_secret_basic` and
/// `client_secret_post`) would refuse a public client's token exchange, so CIMD is not chosen and
/// DCR, if offered, registers a confidential client with an advertised method.
///
/// An omitted list is treated as allowing a public client. RFC 8414 says the default is
/// `client_secret_basic`, but that default describes clients that register without declaring a
/// method; a CIMD client declares `token_endpoint_auth_method: none` in its metadata document,
/// which the server reads as the registration, and a DCR request states `none` and the server
/// answers with the method it actually assigned (validated in [`validate_dcr`]). Refusing the
/// public path on omission would leave a CIMD-only server with no path at all, while a server
/// that does reject the public exchange fails visibly at the token endpoint with no secret sent.
pub(crate) fn public_client_allowed(meta: &AsMetadata) -> bool {
    match &meta.token_auth_methods {
        None => true,
        Some(m) => m.iter().any(|x| x == "none"),
    }
}

/// Pick the path from the metadata and the discovered resource (no network). A fixed row is
/// used only for a resource it serves; otherwise CIMD or DCR, as for any issuer.
pub(crate) fn choose(meta: &AsMetadata, resource: &Url) -> Result<Choice, McpAuthError> {
    let row = fixed_for(&meta.issuer, resource);
    if let Some(row) = row.filter(|r| r.client_id.is_some()) {
        return Ok(Choice::Fixed(row));
    }
    if meta.cimd_supported && public_client_allowed(meta) {
        return Ok(Choice::Cimd);
    }
    if meta.registration_endpoint.is_some() {
        return Ok(Choice::Dcr);
    }
    match row {
        Some(row) => Err(McpAuthError::NotConfigured(
            row.reason.unwrap_or("no client id"),
        )),
        None => Err(McpAuthError::NoRegistrationPath),
    }
}

/// How the flow authenticates as a client.
#[derive(Clone)]
pub(crate) enum Client {
    /// A public client (CIMD, or DCR with `none`).
    Public {
        kind: &'static str,
        client_id: String,
    },
    /// A DCR client the server made confidential; `basic` selects HTTP Basic over the form.
    Confidential {
        client_id: String,
        secret: SecretString,
        basic: bool,
    },
    /// A fixed client through the relay.
    Relay {
        provider: &'static str,
        client_id: &'static str,
        redirect_uri: &'static str,
    },
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.kind())
    }
}

impl Client {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Client::Public { kind, .. } => kind,
            Client::Confidential { .. } => "dcr",
            Client::Relay { .. } => "relay",
        }
    }
    pub(crate) fn client_id(&self) -> &str {
        match self {
            Client::Public { client_id, .. } | Client::Confidential { client_id, .. } => client_id,
            Client::Relay { client_id, .. } => client_id,
        }
    }
    /// The exact redirect this client registered.
    pub(crate) fn redirect_uri(&self) -> &'static str {
        match self {
            Client::Relay { redirect_uri, .. } => redirect_uri,
            _ => LOOPBACK_REDIRECT,
        }
    }
}

/// The DCR record sealed per issuer.
#[derive(Serialize, Deserialize)]
pub(crate) struct DcrRecord {
    pub issuer: String,
    pub client_id: String,
    #[serde(
        default,
        serialize_with = "crate::secret::serialize_exposed_opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub client_secret: Option<SecretString>,
    pub auth_method: String,
    pub registered_at: u64,
    /// RFC 7591 section 3.2.1: when the secret expires (seconds since the epoch); `0` or absent
    /// means never. An expired record is not reused.
    #[serde(default)]
    pub client_secret_expires_at: Option<u64>,
}

impl DcrRecord {
    /// Whether the secret had expired at `now` (`0` and absent never expire).
    pub(crate) fn secret_expired(&self, now: u64) -> bool {
        matches!(self.client_secret_expires_at, Some(t) if t != 0 && t <= now)
    }

    /// The record as JSON in a zeroizing buffer that never reallocates
    /// ([`http::json_zeroizing`]).
    pub(crate) fn sealed_bytes(&self) -> Result<zeroize::Zeroizing<Vec<u8>>, McpAuthError> {
        let strings = self.issuer.len()
            + self.client_id.len()
            + self.auth_method.len()
            + self.client_secret.as_ref().map_or(0, |s| s.expose().len());
        http::json_zeroizing(self, strings).map_err(|_| McpAuthError::Vault)
    }
}

/// `connection-dcr-<first 16 bytes of sha256(issuer without trailing slash), hex>`.
pub(crate) fn dcr_slot(issuer: &str) -> String {
    let norm = issuer.strip_suffix('/').unwrap_or(issuer);
    let digest = Sha256::digest(norm.as_bytes());
    format!("connection-dcr-{}", hex::encode(&digest[..16]))
}

/// The client for `meta` and the discovered `resource`: CIMD, a reused or new DCR registration,
/// or a fixed relay row that serves `resource`.
pub(crate) fn resolve(
    net: &dyn McpHttp,
    vault: &CustodyVault,
    meta: &AsMetadata,
    resource: &Url,
) -> Result<Client, McpAuthError> {
    match choose(meta, resource)? {
        Choice::Cimd => Ok(Client::Public {
            kind: "cimd",
            client_id: CIMD_CLIENT_ID.to_string(),
        }),
        Choice::Fixed(row) => Ok(Client::Relay {
            provider: row.provider,
            client_id: row
                .client_id
                .ok_or(McpAuthError::NotConfigured("no client id"))?,
            redirect_uri: row.redirect_uri,
        }),
        Choice::Dcr => {
            let rec = register_or_reuse(net, vault, meta)?;
            dcr_client(rec)
        }
    }
}

/// The client for a DCR record. The record is validated first ([`validate_dcr`]), so a record
/// that declares a confidential method without a secret never becomes a public client.
pub(crate) fn dcr_client(rec: DcrRecord) -> Result<Client, McpAuthError> {
    validate_dcr(&rec, None)?;
    Ok(match rec.client_secret {
        Some(secret) => Client::Confidential {
            client_id: rec.client_id,
            secret,
            basic: rec.auth_method == "client_secret_basic",
        },
        None => Client::Public {
            kind: "dcr",
            client_id: rec.client_id,
        },
    })
}

/// The token endpoint auth methods this client can perform.
const USABLE_AUTH_METHODS: &[&str] = &["none", "client_secret_basic", "client_secret_post"];

/// Whether a DCR record can be used: a non-empty client id; an effective method this client can
/// perform (and, when `advertised` is given, one the server lists); `none` with no secret; a
/// confidential method with a non-blank secret. Checked before sealing and on every reuse.
pub(crate) fn validate_dcr(
    rec: &DcrRecord,
    advertised: Option<&[String]>,
) -> Result<(), McpAuthError> {
    if rec.client_id.is_empty() {
        return Err(McpAuthError::BadMetadata("client_id"));
    }
    let method = rec.auth_method.as_str();
    if !USABLE_AUTH_METHODS.contains(&method) {
        return Err(McpAuthError::BadMetadata("token_endpoint_auth_method"));
    }
    if let Some(list) = advertised {
        if !list.iter().any(|m| m == method) {
            return Err(McpAuthError::BadMetadata("token_endpoint_auth_method"));
        }
    }
    let usable_secret = rec.client_secret.as_ref().is_some_and(|s| !s.is_blank());
    let consistent = if method == "none" {
        // A public client carries no secret.
        rec.client_secret.is_none()
    } else {
        // A confidential client needs a usable secret.
        usable_secret
    };
    if consistent {
        Ok(())
    } else {
        Err(McpAuthError::BadMetadata("client_secret"))
    }
}

/// The token endpoint auth method to ask for: `none` when a public client is allowed
/// ([`public_client_allowed`]), else `client_secret_post`, else `client_secret_basic` (the only
/// methods left in a list without `none` that this client can perform).
fn wanted_auth_method(meta: &AsMetadata) -> &'static str {
    let offers_post = meta
        .token_auth_methods
        .as_ref()
        .is_some_and(|m| m.iter().any(|x| x == "client_secret_post"));
    if public_client_allowed(meta) {
        "none"
    } else if offers_post {
        "client_secret_post"
    } else {
        "client_secret_basic"
    }
}

/// One lock per DCR slot (one issuer), shared by every vault in the process: the lookup, the
/// registration POST and the seal run under it, so two callers for the same issuer get the
/// same registration and one never overwrites the other's. Serializing across profiles too
/// costs nothing that matters (a registration happens once per issuer per profile).
fn registration_lock(slot: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut map = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    map.entry(slot.to_string()).or_default().clone()
}

/// Whether `slot` is absent from an unlocked vault. `Vault` when the vault is locked or its
/// slot list cannot be read: absence is then unknown.
fn slot_absent(vault: &CustodyVault, slot: &str) -> Result<bool, McpAuthError> {
    if !vault.is_unlocked() {
        return Err(McpAuthError::Vault);
    }
    let slots = vault.list().map_err(|_| McpAuthError::Vault)?;
    Ok(!slots.iter().any(|s| s.name == slot))
}

/// The sealed, usable registration in `slot` for `issuer`: `Ok(None)` when the slot is absent,
/// or holds a record that is unreadable, for another issuer, fails [`validate_dcr`], or whose
/// secret has expired (each is replaced by a new registration). A vault read that fails for a
/// slot that is present (locked, tampered, unavailable) is `Vault`, never "absent": a good
/// registration is never registered over because the vault could not be read.
fn reusable(
    vault: &CustodyVault,
    slot: &str,
    issuer: &str,
    advertised: Option<&[String]>,
) -> Result<Option<DcrRecord>, McpAuthError> {
    let bytes = match vault.custody_get(slot) {
        Ok(b) => b,
        // `custody_get` answers an absent slot and a locked vault alike (`Denied`, no oracle);
        // the slot list tells them apart.
        Err(_) if slot_absent(vault, slot)? => return Ok(None),
        Err(_) => return Err(McpAuthError::Vault),
    };
    let Ok(rec) = serde_json::from_slice::<DcrRecord>(&bytes) else {
        return Ok(None);
    };
    let usable = issuers_match(&rec.issuer, issuer)
        && validate_dcr(&rec, advertised).is_ok()
        && !rec.secret_expired(crate::connections::now_unix());
    Ok(usable.then_some(rec))
}

/// The sealed registration for `meta.issuer`, or a new one (registered once, then reused). A
/// sealed record that fails [`validate_dcr`] or has expired is not reused: a new registration
/// replaces it. A vault that cannot be read is `Vault` and nothing is registered.
pub(crate) fn register_or_reuse(
    net: &dyn McpHttp,
    vault: &CustodyVault,
    meta: &AsMetadata,
) -> Result<DcrRecord, McpAuthError> {
    let slot = dcr_slot(&meta.issuer);
    if !vault.is_unlocked() {
        return Err(McpAuthError::Vault);
    }
    let lock = registration_lock(&slot);
    let _held = lock.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(rec) = reusable(
        vault,
        &slot,
        &meta.issuer,
        meta.token_auth_methods.as_deref(),
    )? {
        return Ok(rec);
    }
    let endpoint = meta
        .registration_endpoint
        .as_ref()
        .ok_or(McpAuthError::NoRegistrationPath)?;
    let method = wanted_auth_method(meta);
    let body = serde_json::json!({
        "client_name": "Citrate Core",
        "client_uri": "https://citrate.ai",
        "redirect_uris": [LOOPBACK_REDIRECT],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": method,
        "application_type": "native",
    })
    .to_string();
    let reply = http::send(net, endpoint, Request::PostJson(&body))?;
    if !(200..300).contains(&reply.status) {
        return Err(McpAuthError::RegistrationRejected(reply.status));
    }
    #[derive(Deserialize)]
    struct Answer {
        client_id: String,
        #[serde(default)]
        client_secret: Option<SecretString>,
        #[serde(default)]
        token_endpoint_auth_method: Option<String>,
        #[serde(default)]
        client_secret_expires_at: Option<u64>,
        #[serde(default)]
        redirect_uris: Option<Vec<String>>,
    }
    let ans: Answer =
        serde_json::from_str(&reply.body).map_err(|_| McpAuthError::BadMetadata("registration"))?;
    // RFC 7591 section 3.2.1: the server may change the registered redirect URIs. The callback
    // listens on exactly the loopback, so a registration without it could never complete.
    if let Some(uris) = &ans.redirect_uris {
        if !uris.iter().any(|u| u == LOOPBACK_REDIRECT) {
            return Err(McpAuthError::BadMetadata("redirect_uris"));
        }
    }
    // RFC 7591 section 3.2.1: the response carries the registered metadata; an omitted method is
    // the one requested. A blank secret is no secret.
    let rec = DcrRecord {
        issuer: meta.issuer.clone(),
        client_id: ans.client_id,
        client_secret: ans.client_secret.filter(|s| !s.is_blank()),
        auth_method: ans
            .token_endpoint_auth_method
            .unwrap_or_else(|| method.to_string()),
        registered_at: crate::connections::now_unix(),
        client_secret_expires_at: ans.client_secret_expires_at,
    };
    validate_dcr(&rec, meta.token_auth_methods.as_deref())?;
    // A secret that had expired before it arrived is unusable: refused before anything is sealed
    // or returned (the cached-record check in [`reusable`] would only register it again).
    if rec.secret_expired(rec.registered_at) {
        return Err(McpAuthError::BadMetadata("client_secret_expires_at"));
    }
    let mut bytes = rec.sealed_bytes()?;
    // Moved out, not copied: `seal` wipes it.
    store::seal(vault, &slot, std::mem::take(&mut *bytes))?;
    Ok(rec)
}

/// The sealed, usable DCR record for `issuer` (refresh and revoke of a DCR connection need it).
/// `None` when absent, unusable, expired, or the vault cannot be read.
pub(crate) fn sealed_dcr(vault: &CustodyVault, issuer: &str) -> Option<DcrRecord> {
    reusable(vault, &dcr_slot(issuer), issuer, None)
        .ok()
        .flatten()
}
