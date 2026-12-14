//! `connectors_list` (lanes/L6 section 3.3; needed by L6-WP11b Connected tab, WP14 and WP19): one
//! row per connection the member can make, in the bridge shape `ConnectorView` (section 3.4).
//!
//! Data sources (Rule 7), read only, nothing returned that is a secret:
//! - native rows (`native:<service>`): the custody vault slots `connection-<service>` through
//!   `ConnectionManager::status` (scope and time only), and whether the flow can start
//!   (`ConnectionManager::is_configured`, the compiled provider registry `oauth_client::setup_for`);
//! - remote MCP rows (`mcp:<connectorId>`): the saved servers in `mcp-servers.json` whose sign-in
//!   reference names their current URL (`mcp_servers::sign_in_for`), and the sealed record in
//!   `connection-mcp-<connectorId>` (`mcp_auth::store::read`), which counts only when it serves
//!   that URL; the trust badge from the brand rows pinned in the binary (`brand::BRAND_SERVERS`);
//! - offered rows (`mcp:<id>`, L6-WP20b): the working-set servers pinned in the binary that are
//!   not saved yet (`sign_in::unsaved_offers`), each a row to sign in from;
//! - the state of a row (`sign_in::state_of`): what is sealed, the token source's reconnect
//!   notice, and the sign-in attempts of this run of the app (in memory);
//! - the agent column: L1's MCP gateway report (`mcp_gateway_status`, section 3.6). This build has
//!   no gateway, so the report is the build's real state: not running, no servers.
//!
//! Social identities (`social_status`) and vendor agent sign-ins (`agent_signin_list`) keep their
//! own commands and sections; they are not rows here.

use serde::Serialize;

use crate::connections::mcp_auth::token_source::Revoked;
use crate::connections::{ConnectionStatus, Service};
use crate::lanes::l6::mcp_catalog::brand::{BrandServer, Client};
use crate::lanes::l6::mcp_catalog::TrustBadge;
use crate::lanes::l6::sign_in::{state_of, Phase};
use crate::mcp_servers::{sign_in_for, Registry};

/// The gateway's reason while it is not part of the build (same words as the Marketplace's
/// `GATEWAY_NOT_IN_BUILD` in `src/surfaces/marketplace/agentTools.ts`).
pub(crate) const GATEWAY_NOT_IN_BUILD: &str =
    "The MCP gateway is not part of this build, so connections are not yet agent tools.";
/// Why a native row cannot start while connections v2 is off in this version.
pub(crate) const V2_OFF: &str =
    "Connecting this service is not turned on in this version (connections v2 is off)";
/// Why a remote MCP row cannot sign in while MCP sign-in is off in this version.
pub(crate) const MCP_SIGN_IN_OFF: &str =
    "Signing in to MCP servers is not turned on in this version";
const NO_SERVER: &str = "The MCP gateway reports no server for this connection.";
const NO_TOOLS: &str = "The MCP gateway reports no tools for this connection.";

/// One server in L1's gateway report (frozen shape, lanes/L6 section 3.6).
#[derive(Debug, Clone)]
pub(crate) struct GatewayServer {
    pub(crate) connector_id: Option<String>,
    pub(crate) live: bool,
    pub(crate) tool_count: u32,
    pub(crate) error: Option<String>,
}

/// L1's gateway report.
#[derive(Debug, Clone)]
pub(crate) struct GatewayReport {
    pub(crate) running: bool,
    pub(crate) reason: Option<String>,
    pub(crate) servers: Vec<GatewayServer>,
}

impl GatewayReport {
    /// The report of a build without the gateway.
    pub(crate) fn not_in_build() -> Self {
        GatewayReport {
            running: false,
            reason: Some(GATEWAY_NOT_IN_BUILD.to_string()),
            servers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct AgentTools {
    pub(crate) live: bool,
    pub(crate) count: u32,
    pub(crate) reason: Option<String>,
}

/// `ConnectorView` (lanes/L6 section 3.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectorView {
    pub(crate) id: String,
    pub(crate) name: String,
    /// `native` or `remote_mcp`.
    pub(crate) kind: &'static str,
    pub(crate) trust: TrustBadge,
    pub(crate) connected: bool,
    pub(crate) scope: Option<String>,
    pub(crate) connected_at: Option<u64>,
    pub(crate) agent_tools: AgentTools,
    /// `public_pkce`, `cimd`, `dcr` or `relay`; `None` when not known.
    pub(crate) client_mode: Option<&'static str>,
    pub(crate) configured: bool,
    pub(crate) not_configured_reason: Option<String>,
    /// L6-WP11e: a remote MCP row whose sign-in expired or was refused and cannot be renewed;
    /// core asked the member to reconnect (`l6:connector-auth-required`) for this very record.
    pub(crate) auth_required: bool,
    /// L6-WP20b: `not_connected`, `connecting`, `connected`, `needs_reconsent`, `revoked` or
    /// `error` (`sign_in::state_of`, the one place it is decided).
    pub(crate) state: &'static str,
    /// Why the row is in `error` or `needs_reconsent`; `None` otherwise. The flow's own words.
    pub(crate) state_reason: Option<String>,
}

/// A native service's status and whether its flow can start in this run.
#[derive(Debug, Clone)]
pub(crate) struct NativeRow {
    pub(crate) service: Service,
    pub(crate) status: ConnectionStatus,
    pub(crate) configured: bool,
}

/// What a remote row shows of a sealed MCP token record: never the token.
#[derive(Debug, Clone)]
pub(crate) struct RecordMeta {
    /// The record's bound resource covers the server URL (`TokenRecord::serves`).
    pub(crate) serves: bool,
    pub(crate) scope: Option<String>,
    pub(crate) connected_at: u64,
    /// `cimd`, `dcr` or `relay` (`ClientRef::kind`).
    pub(crate) client_kind: String,
    /// The token source asked the member to reconnect for this record (its generation).
    pub(crate) auth_required: bool,
}

fn service_name(s: Service) -> &'static str {
    match s {
        Service::GitHub => "GitHub",
        Service::GoogleDrive => "Google Drive",
        Service::Notion => "Notion",
        Service::HuggingFace => "Hugging Face",
        Service::GoogleSheets => "Google Sheets",
        Service::GoogleCalendar => "Google Calendar",
    }
}

fn mode_str(m: &crate::connections::oauth_client::ClientMode) -> &'static str {
    use crate::connections::oauth_client::ClientMode;
    match m {
        ClientMode::PublicPkce => "public_pkce",
        ClientMode::Cimd => "cimd",
        ClientMode::Dcr { .. } => "dcr",
        ClientMode::Relay => "relay",
    }
}

fn record_mode(kind: &str) -> Option<&'static str> {
    match kind {
        "cimd" => Some("cimd"),
        "dcr" => Some("dcr"),
        "relay" => Some("relay"),
        _ => None,
    }
}

/// The agent column for connector `connector_id` (`None` for a native row) from `report`, as
/// `agentToolsFor` in `src/surfaces/marketplace/agentTools.ts` decides it.
fn agent_tools(report: &GatewayReport, connector_id: Option<&str>) -> AgentTools {
    let not = |reason: Option<String>| AgentTools {
        live: false,
        count: 0,
        reason,
    };
    if !report.running {
        return not(report.reason.clone());
    }
    let found = connector_id.and_then(|id| {
        report
            .servers
            .iter()
            .find(|s| s.connector_id.as_deref() == Some(id))
    });
    match found {
        None => not(Some(NO_SERVER.to_string())),
        Some(s) if !s.live || s.tool_count < 1 => not(Some(
            s.error.clone().unwrap_or_else(|| NO_TOOLS.to_string()),
        )),
        Some(s) => AgentTools {
            live: true,
            count: s.tool_count,
            reason: None,
        },
    }
}

/// Every row with no offers and no attempt of this run known ([`build_with`]); the tests' form.
#[cfg(test)]
pub(crate) fn build(
    native: &[NativeRow],
    v2_on: bool,
    servers: &Registry,
    mcp_sign_in_on: bool,
    record: &dyn Fn(&str, &str) -> Option<RecordMeta>,
    gateway: &GatewayReport,
) -> Vec<ConnectorView> {
    build_with(
        native,
        v2_on,
        servers,
        mcp_sign_in_on,
        record,
        gateway,
        &[],
        &|_| None,
    )
}

/// Every row: the native services in `ALL_SERVICES` order, then each saved server whose sign-in
/// names its URL, in file order, then each of `offers` (the working-set servers not saved yet,
/// `sign_in::unsaved_offers`). `record(connectorId, url)` reads a sealed record's metadata;
/// `phase(rowId)` is what this run of the app saw of the row's last sign-in (L6-WP20b).
// One argument per source the list is built from; each is a test seam.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_with(
    native: &[NativeRow],
    v2_on: bool,
    servers: &Registry,
    mcp_sign_in_on: bool,
    record: &dyn Fn(&str, &str) -> Option<RecordMeta>,
    gateway: &GatewayReport,
    offers: &[&BrandServer],
    phase: &dyn Fn(&str) -> Option<Phase>,
) -> Vec<ConnectorView> {
    let mut rows: Vec<ConnectorView> = native
        .iter()
        .map(|n| {
            let setup = crate::connections::oauth_client::setup_for(n.service);
            let reason = (!n.configured).then(|| {
                if v2_on {
                    setup.reason.unwrap_or(V2_OFF).to_string()
                } else {
                    V2_OFF.to_string()
                }
            });
            let id = format!("native:{}", n.service.id());
            let (state, state_reason) = state_of(n.status.connected, false, phase(&id).as_ref());
            ConnectorView {
                id,
                name: service_name(n.service).to_string(),
                kind: "native",
                // Compiled into the app, as a pinned brand row is.
                trust: TrustBadge::VerifiedBrand,
                connected: n.status.connected,
                scope: n.status.scope.clone(),
                connected_at: n.status.connected_at,
                agent_tools: agent_tools(gateway, None),
                client_mode: Some(mode_str(&setup.mode)),
                configured: n.configured,
                not_configured_reason: reason,
                auth_required: false,
                state: state.as_str(),
                state_reason,
            }
        })
        .collect();
    for s in &servers.servers {
        let Some((id, url)) = sign_in_for(s) else {
            continue;
        };
        // A pinned row: a Marketplace brand row, or a working-set row pinned for sign-in.
        let brand = crate::lanes::l6::sign_in::pinned_at(url.as_str());
        let meta = record(id, url.as_str()).filter(|m| m.serves);
        let brand_mode = brand.and_then(brand_mode);
        let row_id = format!("mcp:{id}");
        let auth_required = meta.as_ref().is_some_and(|m| m.auth_required);
        let (state, state_reason) =
            state_of(meta.is_some(), auth_required, phase(&row_id).as_ref());
        rows.push(ConnectorView {
            id: row_id,
            name: brand.map_or_else(|| s.name.clone(), |b| b.name.to_string()),
            kind: "remote_mcp",
            trust: if brand.is_some() {
                TrustBadge::VerifiedBrand
            } else {
                TrustBadge::MemberAdded
            },
            connected: meta.is_some(),
            scope: meta.as_ref().and_then(|m| m.scope.clone()),
            connected_at: meta.as_ref().map(|m| m.connected_at),
            agent_tools: agent_tools(gateway, Some(id)),
            client_mode: meta
                .as_ref()
                .and_then(|m| record_mode(&m.client_kind))
                .or(brand_mode),
            configured: mcp_sign_in_on,
            not_configured_reason: (!mcp_sign_in_on).then(|| MCP_SIGN_IN_OFF.to_string()),
            auth_required,
            state: state.as_str(),
            state_reason,
        });
    }
    // L6-WP20b: the working-set servers that are not saved yet, so each has a row to sign in
    // from. A sealed record without its saved server is not a connection the agent could use, so
    // such a row reads not connected (its record's scope and time are not shown).
    for b in offers {
        let row_id = format!("mcp:{}", b.id);
        let (state, state_reason) = state_of(false, false, phase(&row_id).as_ref());
        rows.push(ConnectorView {
            id: row_id,
            name: b.name.to_string(),
            kind: "remote_mcp",
            trust: TrustBadge::VerifiedBrand,
            connected: false,
            scope: None,
            connected_at: None,
            agent_tools: agent_tools(gateway, Some(b.id)),
            client_mode: brand_mode(b),
            configured: mcp_sign_in_on,
            not_configured_reason: (!mcp_sign_in_on).then(|| MCP_SIGN_IN_OFF.to_string()),
            auth_required: false,
            state: state.as_str(),
            state_reason,
        });
    }
    rows
}

fn brand_mode(b: &BrandServer) -> Option<&'static str> {
    match b.client {
        Client::Cimd | Client::CimdThenDcr => Some("cimd"),
        Client::Dcr => Some("dcr"),
        Client::Relay => Some("relay"),
        Client::NotNeeded => None,
    }
}

/// **connectors_list**: every connection the member can make, with its state.
/// Data source: the custody vault (`connection-<service>`, `connection-mcp-<connectorId>`; scope
/// and time only), `mcp-servers.json`, the compiled provider registry and brand rows, the MCP token
/// source's reconnect notices (in memory, per record; L6-WP11e), and L1's gateway report (absent
/// in this build). Never returns a token; never unlocks the vault.
#[tauri::command]
pub(crate) async fn connectors_list(app: tauri::AppHandle) -> Result<Vec<ConnectorView>, String> {
    crate::blocking::off_main(move || {
        let conn = tauri::Manager::try_state::<crate::connections::ConnectionState>(&app)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let custody = tauri::Manager::try_state::<crate::custody::CustodyState>(&app)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let vault = &custody.0;
        let native: Vec<NativeRow> = conn
            .0
            .status(vault)
            .into_iter()
            .filter_map(|status| {
                let service = Service::from_id(&status.service)?;
                Some(NativeRow {
                    service,
                    configured: conn.0.is_configured(service),
                    status,
                })
            })
            .collect();
        let reg = crate::mcp_servers::with_store(&app, |st| st.load())?;
        let record = |id: &str, raw: &str| {
            let url = url::Url::parse(raw).ok()?;
            let rec = crate::connections::mcp_auth::store::read(vault, id).ok()?;
            Some(RecordMeta {
                serves: rec.serves(&url),
                scope: rec.scope.clone(),
                connected_at: rec.connected_at,
                client_kind: rec.client.kind.clone(),
                auth_required: crate::connections::mcp_auth::token_source::app_tokens(&app)
                    .auth_required(vault, id, rec.connected_at),
            })
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let phase = |row: &str| crate::lanes::l6::sign_in::attempts().get(row, now);
        Ok(build_with(
            &native,
            crate::connections::oauth_client::connections_v2_enabled(),
            &reg,
            crate::connections::mcp_auth::mcp_remote_auth_enabled(),
            &record,
            &GatewayReport::not_in_build(),
            &crate::lanes::l6::sign_in::unsaved_offers(&reg),
            &phase,
        ))
    })
    .await
}

/// What a `connectors_list` id names (L6-WP11b part 2a).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target<'a> {
    Native(Service),
    Mcp(&'a str),
}

/// The connection `id` names, only in the forms `connectors_list` writes: `native:<service id>` or
/// `mcp:<valid connector id>`.
pub(crate) fn target(id: &str) -> Option<Target<'_>> {
    if let Some(s) = id.strip_prefix("native:") {
        return Service::from_id(s).map(Target::Native);
    }
    let c = id.strip_prefix("mcp:")?;
    crate::connections::mcp_auth::store::valid_connector_id(c).then_some(Target::Mcp(c))
}

/// What the member is told after a remote revoke; `None` when there is nothing to add.
pub(crate) fn revoke_message(r: &Revoked, name: &str) -> Option<String> {
    match r {
        Revoked::Confirmed | Revoked::NothingStored => None,
        Revoked::NotSupported => Some(format!(
            "Disconnected on this device: the sign-in is removed from this computer. {name} offers \
             no way to revoke it from here; you can remove Citrate Core in your {name} account \
             settings."
        )),
        Revoked::Failed(_) => Some(format!(
            "Disconnected on this device: the sign-in is removed from this computer. {name} did \
             not confirm it revoked access; you can remove Citrate Core in your {name} account \
             settings."
        )),
    }
}

/// **connector_revoke**: disconnect one connection: revoked at the provider where it supports
/// that, and removed from this computer whatever the answer. A native row goes through the same
/// path as `connection_disconnect`; a remote MCP row through the token source's revoke (under its
/// lifecycle lock, so a refresh in flight finishes first). Resolves with the row as it reads after;
/// rejects with what happened when the provider did not confirm (the sign-in is gone either way).
/// Data source: the custody vault (`connection-<service>`, `connection-mcp-<connectorId>`), the
/// provider's revocation endpoint or the Citrate relay, then `connectors_list`'s sources.
#[tauri::command]
pub(crate) async fn connector_revoke(
    app: tauri::AppHandle,
    connector_id: String,
) -> Result<ConnectorView, String> {
    let rows = connectors_list(app.clone()).await?;
    let name = rows
        .iter()
        .find(|r| r.id == connector_id)
        .map(|r| r.name.clone())
        .ok_or_else(|| "That connection is not in your list".to_string())?;
    let app2 = app.clone();
    let id = connector_id.clone();
    let outcome: Result<(), String> = crate::blocking::off_main(move || {
        let state = |e: &str| format!("internal: managed state unavailable ({e})");
        let conn = tauri::Manager::try_state::<crate::connections::ConnectionState>(&app2)
            .ok_or_else(|| state("connections"))?;
        let custody = tauri::Manager::try_state::<crate::custody::CustodyState>(&app2)
            .ok_or_else(|| state("custody"))?;
        let auth = tauri::Manager::try_state::<crate::oidc::AuthState>(&app2)
            .ok_or_else(|| state("auth"))?;
        match target(&id) {
            Some(Target::Native(s)) => crate::connections::connection_disconnect_sync(
                conn,
                custody,
                auth,
                s.id().to_string(),
            ),
            Some(Target::Mcp(c)) => {
                let relay = crate::connections::oauth_client::relay::AuthorityRelay::new(
                    &auth.0, &custody.0,
                );
                let r = crate::connections::mcp_auth::token_source::app_tokens(&app2)
                    .revoke(&custody.0, Some(&relay), c)
                    .map_err(|e| e.to_string())?;
                revoke_message(&r, &name).map_or(Ok(()), Err)
            }
            None => Err("That connection is not in your list".to_string()),
        }
    })
    .await;
    // L6-WP20b: the sign-in is gone from this computer whatever the provider answered (only a
    // locked vault leaves it, and then the row still reads connected), so the row says revoked.
    let gone = connectors_list(app.clone())
        .await?
        .iter()
        .any(|r| r.id == connector_id && !r.connected);
    if gone {
        crate::lanes::l6::sign_in::attempts().revoked(&connector_id);
        use tauri::Emitter as _;
        let _ = app.emit(
            crate::lanes::l6::sign_in::CHANGED_EVENT,
            serde_json::json!({ "connectorId": connector_id }),
        );
    }
    let after = connectors_list(app.clone()).await?;
    let row = after
        .into_iter()
        .find(|r| r.id == connector_id)
        .ok_or_else(|| "That connection is not in your list".to_string())?;
    outcome.map(|()| row)
}

/// `ConnectorHealth` (lanes/L6 section 3.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectorHealth {
    pub(crate) id: String,
    pub(crate) ok: bool,
    pub(crate) checked_at: u64,
    pub(crate) latency_ms: Option<u64>,
    pub(crate) error: Option<String>,
    pub(crate) token_expires_at: Option<u64>,
}

/// **connector_health { connectorId }**: is this connection answering. A remote MCP row is probed
/// without a credential (`mcp_auth::health::probe`: the server's answer to the unauthenticated MCP
/// probe) and carries its access token's stated expiry from the sealed record (metadata only). A
/// native row is refused: it is not checked with its provider from here.
/// Data source: the remote MCP server's answer to the unauthenticated probe, the sealed sign-in
/// record's stated expiry (`connections::mcp_auth::store`), and `connectors_list`'s sources for
/// the row.
#[tauri::command]
pub(crate) async fn connector_health(
    app: tauri::AppHandle,
    connector_id: String,
) -> Result<ConnectorHealth, String> {
    let rows = connectors_list(app.clone()).await?;
    let row = rows
        .into_iter()
        .find(|r| r.id == connector_id)
        .ok_or_else(|| "That connection is not in your list".to_string())?;
    crate::blocking::off_main(move || {
        let checked_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        match target(&row.id) {
            // A native row is not checked with its provider from here; saying "answering"
            // without asking anyone would overclaim (#1320 review).
            Some(Target::Native(_)) => {
                Err("Only an MCP connection can be checked from here".to_string())
            }
            Some(Target::Mcp(c)) => {
                let reg = crate::mcp_servers::with_store(&app, |st| st.load())?;
                let url = reg
                    .servers
                    .iter()
                    .filter_map(sign_in_for)
                    .find(|(id, _)| *id == c)
                    .map(|(_, u)| u)
                    .ok_or_else(|| "That connection is not in your list".to_string())?;
                let expires = tauri::Manager::try_state::<crate::custody::CustodyState>(&app)
                    .and_then(|custody| {
                        crate::connections::mcp_auth::store::read(&custody.0, c)
                            .ok()
                            .filter(|r| r.serves(&url))
                            .and_then(|r| r.expires_at)
                    });
                let h = crate::connections::mcp_auth::health::probe(
                    &crate::connections::mcp_auth::http::LiveHttp,
                    &url,
                );
                Ok(ConnectorHealth {
                    id: row.id,
                    ok: h.ok,
                    checked_at,
                    latency_ms: h.latency_ms,
                    error: h.error,
                    token_expires_at: expires,
                })
            }
            None => Err("That connection is not in your list".to_string()),
        }
    })
    .await
}
