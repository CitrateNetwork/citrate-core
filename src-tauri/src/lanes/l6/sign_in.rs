//! L6-WP20b: sign in to a connection from the app, and the state each row is in.
//!
//! `mcp_auth::flow::connect` (discovery, client registration, PKCE S256, `state`, the RFC 8707
//! resource, the RFC 9207 issuer check, exchange, seal) had no caller outside its tests. This
//! module is the caller: the command [`connector_sign_in`] runs it for one row of
//! `connectors_list`, and [`state_of`] is the one place a row's state is decided.
//!
//! The states (the bridge type `ConnectorState`):
//! - `not_connected`: nothing is sealed for this row;
//! - `connecting`: a sign-in for this row is open in the browser, in this run of the app;
//! - `connected`: a sealed record serves this row (a remote row: its bound resource covers the
//!   server URL). Whether the agent can use it is the row's `agentTools`, never this word;
//! - `needs_reconsent`: a record is sealed, and it expired or was refused and could not be renewed;
//! - `revoked`: the member disconnected this row in this run of the app (after a restart the row
//!   reads `not_connected`: nothing on disk says "revoked");
//! - `error`: the last sign-in in this run failed; `stateReason` is the flow's own reason.
//!
//! `connecting`, `revoked` and `error` live in memory ([`Attempts`]); nothing about an attempt is
//! written to disk, and no reason carries a token, a code or text a server sent
//! (`McpAuthError`'s and `ConnError`'s own words only).
//!
//! Which remote rows can be signed in to ([`OFFERS`]): a saved MCP server whose sign-in reference
//! names its URL (as before), and the working-set brand servers, offered before they are saved.
//! Their endpoints are pinned in the binary: Notion, Linear, Asana and HubSpot are rows of
//! `brand::BRAND_SERVERS`; Slack and GitHub are pinned here ([`PINNED`]) with the endpoint their
//! fixed relay client serves (`mcp_auth::registration::FIXED_CLIENTS`). No URL comes from the
//! webview: the command takes a row id and nothing else.
//!
//! A first sign-in to an offered row saves its server in `mcp-servers.json` the way a Marketplace
//! install does: turned off, write tools off, needing review. Signing in never turns a server on.
//!
//! Data sources (Rule 7): the row list of `connectors_list`; `mcp-servers.json`; the pinned
//! endpoints named above; the remote server's own OAuth metadata (fetched by
//! `mcp_auth::discovery`: https only, no redirects, public addresses only, size-capped); the
//! auth.citrate.ai relay for a fixed client's token exchange; the custody vault slot
//! `connection-mcp-<connectorId>` (written by `flow::seal_grant`), or `connection-<service>` for
//! a native row (`ConnectionManager::connect_with`).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::lanes::l6::mcp_catalog::brand::{Auth, BrandServer, Client, BRAND_SERVERS};
use crate::lanes::l6::mcp_catalog::normalize_url;
use crate::mcp_servers::{sign_in_for, AuthRef, Registry, ServerInput};

/// The event the webview reloads its rows on: `{ connectorId }`, never a token or a reason.
pub(crate) const CHANGED_EVENT: &str = "l6:connectors-changed";

/// An attempt older than this is no longer "connecting": the callback listener gave up after
/// `connections::CALLBACK_TIMEOUT` (300 s), so a later click may start again.
pub(crate) const ATTEMPT_STALE_SECS: u64 = 330;

pub(crate) const IN_PROGRESS: &str =
    "A sign-in for this connection is already open in your browser. Finish it there, or try again in a few minutes.";
pub(crate) const NOT_LISTED: &str = "That connection is not in your list";
pub(crate) const NO_SIGN_IN: &str = "This server needs no sign-in";

/// The date the two rows below were checked against the code that serves them.
const PINNED_CHECKED: &str = "2026-12-14";

/// Working-set servers that are not Marketplace brand rows yet (`brand.rs` leaves them out until
/// a recorded connect), pinned for sign-in only. Each is the endpoint of its fixed relay client:
/// `FIXED_CLIENTS` serves a discovered resource only when the provider's own resource covers it,
/// so neither row can be pointed anywhere else.
pub(crate) const PINNED: &[BrandServer] = &[
    BrandServer {
        id: "slack",
        name: "Slack",
        publisher: "Slack",
        summary: "Search public channels and read channel history and people in your Slack workspace.",
        url: "https://mcp.slack.com/mcp",
        auth: Auth::Oauth,
        client: Client::Relay,
        write_tools_default: false,
        checked: PINNED_CHECKED,
        source: "https://docs.slack.dev/ai/mcp-server",
    },
    BrandServer {
        // `mcp_auth::migration::GITHUB_CONNECTOR` and `GITHUB_MCP_READONLY`.
        id: "github",
        name: "GitHub MCP server",
        publisher: "GitHub",
        summary: "Read repositories, issues and pull requests through GitHub's own MCP server (read-only endpoint).",
        url: "https://api.githubcopilot.com/mcp/readonly",
        auth: Auth::Oauth,
        client: Client::Relay,
        write_tools_default: false,
        checked: PINNED_CHECKED,
        source: "https://github.com/github/github-mcp-server",
    },
];

/// The brand rows offered for sign-in before they are saved (the 0.6.2 working set).
pub(crate) const OFFERED_BRANDS: &[&str] = &["notion", "linear", "asana", "hubspot"];

/// Every server offered for sign-in, in the order the rows are listed.
pub(crate) fn offers() -> Vec<&'static BrandServer> {
    let mut out: Vec<&'static BrandServer> = Vec::new();
    for id in OFFERED_BRANDS {
        if let Some(b) = BRAND_SERVERS.iter().find(|b| b.id == *id) {
            out.push(b);
        }
    }
    out.extend(PINNED.iter());
    out
}

/// The pinned row (a brand row or one of [`PINNED`]) at `url`, if any.
pub(crate) fn pinned_at(url: &str) -> Option<&'static BrandServer> {
    let want = normalize_url(url);
    BRAND_SERVERS
        .iter()
        .chain(PINNED.iter())
        .find(|b| normalize_url(b.url) == want)
}

/// The offered servers that still need a row of their own: not saved at their URL, and no saved
/// server already signs in under their connection id.
pub(crate) fn unsaved_offers(reg: &Registry) -> Vec<&'static BrandServer> {
    offers()
        .into_iter()
        .filter(|b| {
            let want = normalize_url(b.url);
            let at_url = reg
                .servers
                .iter()
                .any(|s| s.url.as_deref().map(normalize_url).as_deref() == Some(want.as_str()));
            let same_id = reg
                .servers
                .iter()
                .filter_map(sign_in_for)
                .any(|(id, _)| id == b.id);
            !at_url && !same_id
        })
        .collect()
}

/// What one attempt left behind, in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Phase {
    Connecting { since: u64 },
    Failed { reason: String },
    Revoked,
}

/// The sign-in attempts of this run of the app, by row id (`native:<service>`, `mcp:<id>`).
#[derive(Default)]
pub(crate) struct Attempts(Mutex<HashMap<String, Phase>>);

impl Attempts {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Phase>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start an attempt for `id`. Refused while another one for the same row is still open.
    pub(crate) fn begin(&self, id: &str, now: u64) -> Result<(), &'static str> {
        let mut m = self.map();
        if let Some(Phase::Connecting { since }) = m.get(id) {
            if now.saturating_sub(*since) < ATTEMPT_STALE_SECS {
                return Err(IN_PROGRESS);
            }
        }
        m.insert(id.to_string(), Phase::Connecting { since: now });
        Ok(())
    }

    /// The attempt for `id` ended: connected (nothing kept) or failed with the flow's reason.
    pub(crate) fn finish(&self, id: &str, outcome: Result<(), String>) {
        let mut m = self.map();
        match outcome {
            Ok(()) => {
                m.remove(id);
            }
            Err(reason) => {
                m.insert(id.to_string(), Phase::Failed { reason });
            }
        }
    }

    /// The member disconnected `id`.
    pub(crate) fn revoked(&self, id: &str) {
        self.map().insert(id.to_string(), Phase::Revoked);
    }

    /// What is known about `id` at `now`; a stale "connecting" is nothing.
    pub(crate) fn get(&self, id: &str, now: u64) -> Option<Phase> {
        match self.map().get(id) {
            Some(Phase::Connecting { since })
                if now.saturating_sub(*since) >= ATTEMPT_STALE_SECS =>
            {
                None
            }
            other => other.cloned(),
        }
    }
}

/// The app's attempts.
pub(crate) fn attempts() -> &'static Attempts {
    static A: OnceLock<Attempts> = OnceLock::new();
    A.get_or_init(Attempts::default)
}

/// A row's state (the bridge type `ConnectorState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    NotConnected,
    Connecting,
    Connected,
    NeedsReconsent,
    Revoked,
    Error,
}

#[cfg(test)]
pub(crate) const ALL_STATES: [State; 6] = [
    State::NotConnected,
    State::Connecting,
    State::Connected,
    State::NeedsReconsent,
    State::Revoked,
    State::Error,
];

impl State {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            State::NotConnected => "not_connected",
            State::Connecting => "connecting",
            State::Connected => "connected",
            State::NeedsReconsent => "needs_reconsent",
            State::Revoked => "revoked",
            State::Error => "error",
        }
    }
}

pub(crate) const RECONSENT_REASON: &str =
    "This sign-in expired or was refused and could not be renewed. Sign in again.";

/// The one decision: a row's state and its reason from what is sealed (`connected`,
/// `auth_required`) and what this run saw (`phase`).
///
/// An open attempt wins (the member is in the browser). A sealed record then decides: it is
/// `connected`, or `needs_reconsent` when it could not be renewed; an earlier failure or
/// disconnect of this run says nothing about a record that is sealed now. With nothing sealed,
/// the last thing this run saw is shown.
pub(crate) fn state_of(
    connected: bool,
    auth_required: bool,
    phase: Option<&Phase>,
) -> (State, Option<String>) {
    if matches!(phase, Some(Phase::Connecting { .. })) {
        return (State::Connecting, None);
    }
    if connected {
        return if auth_required {
            (State::NeedsReconsent, Some(RECONSENT_REASON.to_string()))
        } else {
            (State::Connected, None)
        };
    }
    match phase {
        Some(Phase::Failed { reason }) => (State::Error, Some(reason.clone())),
        Some(Phase::Revoked) => (State::Revoked, None),
        _ => (State::NotConnected, None),
    }
}

/// Where a remote row signs in, and whether its server still has to be saved.
#[derive(Debug, Clone)]
pub(crate) struct Endpoint {
    pub(crate) url: url::Url,
    /// `Some`: the offered server to save (turned off) once the sign-in succeeds.
    pub(crate) save: Option<&'static BrandServer>,
}

/// The endpoint of remote row `connector_id`: a saved server whose sign-in reference names its
/// URL, else an offered server that still needs its row. Anything else is not in the list.
pub(crate) fn endpoint(reg: &Registry, connector_id: &str) -> Result<Endpoint, &'static str> {
    if let Some((_, url)) = reg
        .servers
        .iter()
        .filter_map(sign_in_for)
        .find(|(id, _)| *id == connector_id)
    {
        return Ok(Endpoint { url, save: None });
    }
    let offer = unsaved_offers(reg)
        .into_iter()
        .find(|b| b.id == connector_id)
        .ok_or(NOT_LISTED)?;
    if offer.auth != Auth::Oauth {
        return Err(NO_SIGN_IN);
    }
    let url = url::Url::parse(offer.url).map_err(|_| NOT_LISTED)?;
    Ok(Endpoint {
        url,
        save: Some(offer),
    })
}

/// The form an offered server is saved with after its first sign-in: turned off (a new entry
/// always is), write tools off, bound to its connection by a sign-in reference for its URL, under
/// a name the agent gateway can carry (`<id>`, else `<id>-mcp`, else a numbered one).
pub(crate) fn save_input(offer: &BrandServer, reg: &Registry) -> Result<ServerInput, String> {
    // A name the agent gateway can mount too: a server saved as `github` or `notion` (the native
    // connectors' gateway names) could be signed in to and never reach an agent.
    let free = |n: &str| {
        !crate::mcp_servers::is_reserved_name(n)
            && crate::lanes::l1::connector_tools::carries_server_name(n)
            && !reg.servers.iter().any(|s| s.name == n)
    };
    let name = if free(offer.id) {
        offer.id.to_string()
    } else {
        std::iter::once(format!("{}-mcp", offer.id))
            .chain((2..=9).map(|i| format!("{}-{i}", offer.id)))
            .find(|n| free(n))
            .ok_or_else(|| {
                "No free server name for this connection; rename or remove a server first"
                    .to_string()
            })?
    };
    let auth = AuthRef::for_url(offer.id, offer.url)
        .ok_or_else(|| "This connection's address is not valid".to_string())?;
    Ok(ServerInput {
        name,
        transport: "http".to_string(),
        command: None,
        args: Vec::new(),
        cwd: None,
        url: Some(offer.url.to_string()),
        env: Vec::new(),
        allow_write_tools: false,
        previous_name: None,
        auth: Some(auth),
    })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn changed(app: &tauri::AppHandle, connector_id: &str) {
    use tauri::Emitter as _;
    // The gateway is told by a call, never by the event (the event is for the screens).
    crate::lanes::l1::connector_app::connectors_changed();
    let _ = app.emit(
        CHANGED_EVENT,
        serde_json::json!({ "connectorId": connector_id }),
    );
}

/// The sign-in itself, off the main thread. `Err` is the member-safe reason.
fn run(
    app: &tauri::AppHandle,
    target: crate::lanes::l6::connectors::Target<'_>,
) -> Result<(), String> {
    use crate::connections::mcp_auth;
    use crate::lanes::l6::connectors::Target;
    let state = |e: &str| format!("internal: managed state unavailable ({e})");
    let conn = tauri::Manager::try_state::<crate::connections::ConnectionState>(app)
        .ok_or_else(|| state("connections"))?;
    let custody = tauri::Manager::try_state::<crate::custody::CustodyState>(app)
        .ok_or_else(|| state("custody"))?;
    let auth =
        tauri::Manager::try_state::<crate::oidc::AuthState>(app).ok_or_else(|| state("auth"))?;
    let vault = &custody.0;
    let relay = crate::connections::oauth_client::relay::AuthorityRelay::new(&auth.0, vault);
    match target {
        Target::Native(service) => {
            let opener = app.clone();
            let open = move |url: &str| -> Result<(), crate::connections::ConnError> {
                use tauri_plugin_opener::OpenerExt;
                opener
                    .opener()
                    .open_url(url.to_string(), None::<&str>)
                    .map_err(|_| crate::connections::ConnError::Network)
            };
            conn.0
                .connect_with(service, vault, Some(&relay), open)
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        Target::Mcp(c) => {
            if !mcp_auth::mcp_remote_auth_enabled() {
                return Err(crate::lanes::l6::connectors::MCP_SIGN_IN_OFF.to_string());
            }
            let reg = crate::mcp_servers::with_store(app, |st| st.load())?;
            let at = endpoint(&reg, c).map_err(str::to_string)?;
            let opener = app.clone();
            let open = move |url: &str| -> Result<(), mcp_auth::McpAuthError> {
                use tauri_plugin_opener::OpenerExt;
                opener
                    .opener()
                    .open_url(url.to_string(), None::<&str>)
                    .map_err(|_| mcp_auth::McpAuthError::Network)
            };
            mcp_auth::flow::connect(
                &mcp_auth::http::LiveHttp,
                vault,
                Some(&relay),
                c,
                &at.url,
                open,
            )
            .map_err(|e| e.to_string())?;
            // A fresh record: a later failure may ask the member to reconnect again.
            mcp_auth::token_source::app_tokens(app).clear_notice(vault, c);
            if let Some(offer) = at.save {
                // Saved after the sign-in, under the lock every server edit holds, against the
                // file as it reads now. If it cannot be saved the sign-in still stands and the
                // reason is reported: the row then has no server to carry it to the agent.
                crate::mcp_servers::with_store(app, |st| {
                    let mut reg = st.load()?;
                    if endpoint(&reg, c).is_ok_and(|e| e.save.is_none()) {
                        return Ok(());
                    }
                    let input = save_input(offer, &reg)?;
                    let effects = crate::mcp_servers::apply_save(&mut reg, input, st.secrets())
                        .map_err(|errs| {
                            errs.into_iter()
                                .map(|e| e.message)
                                .collect::<Vec<_>>()
                                .join("; ")
                        })?;
                    st.commit(&reg, &effects)
                })
                .map_err(|e| format!("Signed in, but the server could not be saved: {e}"))?;
            }
            Ok(())
        }
    }
}

/// **connector_sign_in { connectorId }**: sign in to one row of `connectors_list` in the system
/// browser and seal the result. Takes a row id only (`native:<service>` or `mcp:<connectorId>`);
/// the endpoint comes from the saved server or the pinned row, never from the caller. Resolves
/// with the row as it reads after; rejects with the flow's reason (the row then reads `error`
/// with the same reason until the next attempt). Emits `l6:connectors-changed` when the attempt
/// starts and when it ends. Never returns a token, a code or a URL.
/// Data source: see the module header.
#[tauri::command]
pub(crate) async fn connector_sign_in(
    app: tauri::AppHandle,
    connector_id: String,
) -> Result<crate::lanes::l6::connectors::ConnectorView, String> {
    use crate::lanes::l6::connectors::{connectors_list, target};
    if target(&connector_id).is_none() {
        return Err(NOT_LISTED.to_string());
    }
    let listed = connectors_list(app.clone()).await?;
    let row = listed
        .iter()
        .find(|r| r.id == connector_id)
        .ok_or_else(|| NOT_LISTED.to_string())?;
    if !row.configured {
        return Err(row
            .not_configured_reason
            .clone()
            .unwrap_or_else(|| "This connection cannot be made in this version".to_string()));
    }
    attempts().begin(&connector_id, now_secs())?;
    changed(&app, &connector_id);
    let app2 = app.clone();
    let id = connector_id.clone();
    let outcome = crate::blocking::off_main(move || match target(&id) {
        Some(t) => run(&app2, t),
        None => Err(NOT_LISTED.to_string()),
    })
    .await;
    attempts().finish(&connector_id, outcome.clone());
    changed(&app, &connector_id);
    let after = connectors_list(app.clone()).await?;
    let row = after
        .into_iter()
        .find(|r| r.id == connector_id)
        .ok_or_else(|| NOT_LISTED.to_string())?;
    outcome.map(|()| row)
}
