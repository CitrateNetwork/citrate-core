//! Client registration (L6-WP06 step 2), in the MCP authorization specification 2025-11-25 order
//! ("Client Registration Approaches"; lead decision 2026-11-28):
//!
//! 1. A pre-registered client, when Citrate has a configured fixed row for the server's issuer
//!    (rows below; the secret is in the Citrate relay, only the public id is compiled in).
//! 2. CIMD, when the authorization server advertises `client_id_metadata_document_supported` and
//!    accepts a public client at its token endpoint ([`public_client_allowed`]). The client id is
//!    [`super::CIMD_CLIENT_ID`], a public client (`token_endpoint_auth_method: none`).
//! 3. Dynamic client registration (RFC 7591), when `registration_endpoint` is present. Registered
//!    once per issuer, sealed in `connection-dcr-<issuer hash>`, reused after. The registration is
//!    serialized per issuer (lookup, POST and seal under one lock), and a registration whose
//!    method and secret do not agree is refused before it is sealed and again when it is read.
//!
//! A fixed row without a compiled client id is skipped; if nothing else applies its reason is
//! reported.

use super::discovery::{issuers_match, AsMetadata};
use super::http::{self, McpHttp, Request};
use super::{store, McpAuthError, CIMD_CLIENT_ID, LOOPBACK_REDIRECT};
use crate::custody::CustodyVault;
use crate::secret::SecretString;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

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
}

/// The Slack Core app's public OAuth client id (lead, 2026-11-28).
pub(crate) const SLACK_CLIENT_ID: &str = "12717982880023.12719622703127";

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
    },
];

/// The fixed row for `issuer`, if any.
pub(crate) fn fixed_for(issuer: &str) -> Option<&'static FixedClient> {
    FIXED_CLIENTS
        .iter()
        .find(|r| issuers_match(r.issuer, issuer))
}

/// Discovery's fallback: metadata for a fixed-row issuer that publishes none.
pub(crate) fn fixed_metadata(issuer: &str) -> Option<AsMetadata> {
    let row = fixed_for(issuer)?;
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

/// Pick the path from the metadata alone (no network).
pub(crate) fn choose(meta: &AsMetadata) -> Result<Choice, McpAuthError> {
    let row = fixed_for(&meta.issuer);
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
}

/// `connection-dcr-<first 16 bytes of sha256(issuer without trailing slash), hex>`.
pub(crate) fn dcr_slot(issuer: &str) -> String {
    let norm = issuer.strip_suffix('/').unwrap_or(issuer);
    let digest = Sha256::digest(norm.as_bytes());
    format!("connection-dcr-{}", hex::encode(&digest[..16]))
}

/// The client for `meta`: CIMD, a reused or new DCR registration, or a fixed relay row.
pub(crate) fn resolve(
    net: &dyn McpHttp,
    vault: &CustodyVault,
    meta: &AsMetadata,
) -> Result<Client, McpAuthError> {
    match choose(meta)? {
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

/// The sealed, valid registration in `slot` for `issuer`, if any.
fn reusable(
    vault: &CustodyVault,
    slot: &str,
    issuer: &str,
    advertised: Option<&[String]>,
) -> Option<DcrRecord> {
    let bytes = vault.custody_get(slot).ok()?;
    let rec = serde_json::from_slice::<DcrRecord>(&bytes).ok()?;
    (issuers_match(&rec.issuer, issuer) && validate_dcr(&rec, advertised).is_ok()).then_some(rec)
}

/// The sealed registration for `meta.issuer`, or a new one (registered once, then reused). A
/// sealed record that fails [`validate_dcr`] is not reused: a new registration replaces it.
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
    ) {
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
    }
    let ans: Answer =
        serde_json::from_str(&reply.body).map_err(|_| McpAuthError::BadMetadata("registration"))?;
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
    };
    validate_dcr(&rec, meta.token_auth_methods.as_deref())?;
    let bytes = serde_json::to_vec(&rec).map_err(|_| McpAuthError::Vault)?;
    store::seal(vault, &slot, bytes)?;
    Ok(rec)
}

/// The sealed, valid DCR record for `issuer` (refresh and revoke of a DCR connection need it).
pub(crate) fn sealed_dcr(vault: &CustodyVault, issuer: &str) -> Option<DcrRecord> {
    reusable(vault, &dcr_slot(issuer), issuer, None)
}
