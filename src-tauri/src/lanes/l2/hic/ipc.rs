//! The HIC level commands and events (L2 sections 3.2 and 3.4; L2-WP04). Main window only
//! (`permissions/l2-commands.toml`).
//!
//! Data source (Rule 7): the level store [`super::store::LevelStore`]
//! (`<app data>/agent/hic-levels.json`); records go to core's HIC outbox (`hic_records`). Each
//! command's body is a plain function over the store, a recorder and an event sink, so the tests
//! drive the same code the app runs.
//!
//! Events (frozen): `hic://level-changed` `{ sessionId, from, to, by }`, `hic://quarantined`
//! `{ sessionId, reason }`, and `hic://approval-requested` [`HicApprovalRequested`]. The
//! approval event carries a summary and a deep link (`citrate://approvals/<id>`) and never an
//! approve or reject action: a notification built from it can only open the approval (F-13).
//!
//! The kill switch [`hic_stop_all`] ends every agent session the app runs and marks every known
//! session quarantined: first the ACP host's sessions ([`AgentSessionStopper`], L1), whose Core MCP
//! gateway bearers are revoked before any process stops, then the Hermes sidecar
//! ([`SessionStopper`]), whose node MCP connect token is revoked with it. Each half runs whatever
//! the other did, and the switch fails closed: a session it cannot confirm stopped is still marked
//! X and is reported as a failure, never as stopped.

use serde::Serialize;

use super::engine::ApprovalRoute;
use super::level::HicLevel;
use super::store::{
    ChangeRecorder, HicLevelConfirmation, LevelChange, LevelSource, LevelStore, StopAll, Target,
    SETUP_PRESELECT,
};
use crate::hic_records::HicEvent;

/// `hic://level-changed`.
pub const EVENT_LEVEL_CHANGED: &str = "hic://level-changed";
/// `hic://approval-requested`.
pub const EVENT_APPROVAL_REQUESTED: &str = "hic://approval-requested";
/// `hic://quarantined`.
pub const EVENT_QUARANTINED: &str = "hic://quarantined";
/// The deep-link prefix of an approval.
pub const APPROVAL_LINK_PREFIX: &str = "citrate://approvals/";

/// The OS sandbox the session's commands run in (`HicLevelView.sandbox`).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct SandboxView {
    pub backend: &'static str,
    pub network: &'static str,
}

/// The sandbox backend of this platform's `shell_run` (citrate-agent-runtime `agent-shell`:
/// Seatbelt on macOS, bubblewrap on Linux, none yet on Windows), with no network (no egress
/// proxy until L2-WP10).
pub fn sandbox_view() -> SandboxView {
    let backend = if cfg!(target_os = "macos") {
        "seatbelt"
    } else if cfg!(target_os = "linux") {
        "bubblewrap"
    } else {
        "none"
    };
    SandboxView {
        backend,
        network: "denied",
    }
}

/// `HicLevelView` (frozen), plus `recordError` (only when a change held but was not recorded).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HicLevelView {
    pub session_id: Option<String>,
    pub level: HicLevel,
    pub source: LevelSource,
    pub sandbox: SandboxView,
    pub envelope_id: Option<String>,
    pub changed_at_ms: Option<u64>,
    pub load_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_error: Option<String>,
}

/// `HicDefaultView`: the setup answer.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HicDefaultView {
    /// The level a session with no level of its own runs at (HIC-1 until answered).
    pub level: HicLevel,
    pub answered: bool,
    pub answered_at_ms: Option<u64>,
    /// What the setup question preselects (owner L2-Q1).
    pub preselect: HicLevel,
    pub load_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_error: Option<String>,
}

/// `hic_stop_all`'s answer.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StopAllView {
    /// Sessions this stop marked X: every session with a level of its own and every running
    /// session a stopper named.
    pub stopped_sessions: usize,
    /// Running Hermes sessions stopped, or `None` when Hermes cannot list them (core #1007).
    pub live_stopped: Option<usize>,
    /// ACP agent sessions stopped and confirmed ended.
    pub agent_sessions_stopped: usize,
    /// ACP agent sessions (or starts in flight) not confirmed stopped: marked X, their bearers
    /// revoked, and named in `error`.
    pub unconfirmed: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `hic://level-changed`.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LevelChangedEvent {
    pub session_id: Option<String>,
    pub from: HicLevel,
    pub to: HicLevel,
    pub by: &'static str,
}

/// `hic://quarantined`.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QuarantinedEvent {
    pub session_id: String,
    pub reason: String,
}

/// `hic://approval-requested` (frozen `HicApprovalRequested`). No action field exists.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HicApprovalRequested {
    pub approval_id: String,
    pub session_id: String,
    pub route: &'static str,
    pub summary: String,
    pub deep_link: String,
}

/// An approval id a deep link may carry: 1 to 128 of `A-Z a-z 0-9 _ -` (the same rule as
/// `parseApprovalDeepLink` in `src/agent/hic.ts`), so the link needs no encoding and a link
/// built here always parses there.
pub fn valid_approval_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

/// The approval event for an `Ask` (called by the wiring WP that surfaces engine asks, L2-WP07).
/// Refused for an id outside [`valid_approval_id`]: no link is built from one.
pub fn approval_requested(
    approval_id: &str,
    session_id: &str,
    route: ApprovalRoute,
    summary: &str,
) -> Result<HicApprovalRequested, String> {
    if !valid_approval_id(approval_id) {
        return Err("the approval id is malformed".into());
    }
    Ok(HicApprovalRequested {
        approval_id: approval_id.to_string(),
        session_id: session_id.to_string(),
        route: match route {
            ApprovalRoute::ControlDecision => "control",
            ApprovalRoute::SignatureCeremony => "ceremony",
        },
        summary: crate::hic_records::fit(summary, 300),
        deep_link: format!("{APPROVAL_LINK_PREFIX}{approval_id}"),
    })
}

/// Where events go (the app's webview in production).
pub trait HicEvents {
    fn level_changed(&self, ev: &LevelChangedEvent);
    fn quarantined(&self, ev: &QuarantinedEvent);
    fn approval_requested(&self, ev: &HicApprovalRequested);
}

/// What stops every Hermes session (the Hermes sidecar in production).
pub trait SessionStopper {
    /// Stops every running agent session. `Ok(Some(ids))` names the sessions it stopped, so they
    /// are marked X even without a level of their own; `Ok(None)` when it cannot list them.
    fn stop_all_sessions(&self) -> Result<Option<Vec<String>>, String>;
}

/// What stopping every ACP agent session did (L1's ACP host in production).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentSessionsStopped {
    /// Sessions (`<agent id>:<ACP session id>`) whose agent was stopped and seen to exit.
    pub stopped: Vec<String>,
    /// Further sessions stopped and confirmed ended that the host counted without naming them
    /// (L1's `stop_all_agent_sessions` answers each agent with a count).
    pub unnamed: usize,
    /// Sessions, or agents with a session or start in flight, not confirmed stopped. Their bearers
    /// are revoked anyway.
    pub unconfirmed: Vec<String>,
    /// Core MCP gateway bearers that still verify after the stop (anything but 0 is a failure).
    pub bearers_left: usize,
}

/// What stops every ACP agent session: revokes every Core MCP gateway bearer, then stops each
/// session and every start in flight, then checks that none is left. A stop, not a ban.
pub trait AgentSessionStopper {
    fn stop_all_agent_sessions(&self) -> AgentSessionsStopped;
}

/// Both halves of the kill switch's stop, before anything is marked.
struct AgentsStopped {
    hermes: Option<Vec<String>>,
    acp: AgentSessionsStopped,
    errors: Vec<String>,
}

impl AgentsStopped {
    /// Every session to mark X: the Hermes sessions named, and every ACP session stopped or not
    /// confirmed stopped. An entry that names an agent but no session (no `:`) is reported, never
    /// written as a session's level.
    fn to_mark(&self) -> Vec<String> {
        let mut v = self.hermes.clone().unwrap_or_default();
        v.extend(
            self.acp
                .stopped
                .iter()
                .chain(&self.acp.unconfirmed)
                .filter(|s| s.contains(':'))
                .cloned(),
        );
        v
    }

    /// ACP sessions stopped and confirmed ended, named or counted.
    fn acp_stopped(&self) -> usize {
        self.acp.stopped.len() + self.acp.unnamed
    }
}

/// Stops every agent: the ACP sessions first (their bearers go before any process does), then
/// Hermes. Each half runs whatever the other did, a panic included; every failure is reported.
fn stop_every_agent(hermes: &dyn SessionStopper, acp: &dyn AgentSessionStopper) -> AgentsStopped {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    let mut errors = Vec::new();
    let acp_out =
        catch_unwind(AssertUnwindSafe(|| acp.stop_all_agent_sessions())).unwrap_or_else(|_| {
            errors.push(
                "the ACP agent sessions could not be stopped (their stop failed); \
                 stop each agent from its card or quit Citrate Core"
                    .to_string(),
            );
            AgentSessionsStopped::default()
        });
    if !acp_out.unconfirmed.is_empty() {
        errors.push(format!(
            "{} agent session(s) not confirmed stopped (their Core bearers are revoked): {}",
            acp_out.unconfirmed.len(),
            acp_out.unconfirmed.join(", ")
        ));
    }
    if acp_out.bearers_left > 0 {
        errors.push(format!(
            "{} Core MCP gateway bearer(s) still verify after stop all",
            acp_out.bearers_left
        ));
    }
    let hermes_out = match catch_unwind(AssertUnwindSafe(|| hermes.stop_all_sessions())) {
        Ok(Ok(live)) => live,
        Ok(Err(e)) => {
            errors.push(e);
            None
        }
        Err(_) => {
            errors.push("Hermes could not be stopped (its stop failed)".to_string());
            None
        }
    };
    AgentsStopped {
        hermes: hermes_out,
        acp: acp_out,
        errors,
    }
}

/// `hic_stop_all` when the level store cannot be opened: every agent is still stopped (the switch
/// is unconditional) and nothing is marked; `store_error` and every stop failure are reported.
pub fn stop_agents_only(
    hermes: &dyn SessionStopper,
    acp: &dyn AgentSessionStopper,
    store_error: String,
) -> StopAllView {
    let a = stop_every_agent(hermes, acp);
    let agent_sessions_stopped = a.acp_stopped();
    let error = std::iter::once(store_error)
        .chain(a.errors)
        .collect::<Vec<_>>()
        .join("; ");
    StopAllView {
        stopped_sessions: 0,
        live_stopped: a.hermes.as_ref().map(Vec::len),
        agent_sessions_stopped,
        unconfirmed: a.acp.unconfirmed,
        error: Some(error),
    }
}

/// The Hermes half: revoke Hermes's node MCP connect token first (credentials go before
/// processes, as on the ACP side, so a stop that fails or panics cannot leave it live; a later
/// start mints a new one), then `stop`, then check it is no longer started.
pub fn hermes_stop_then_revoke(
    stop: impl FnOnce() -> Result<(), String>,
    still_started: impl FnOnce() -> bool,
    revoke_token: impl FnOnce(),
) -> Result<Option<Vec<String>>, String> {
    revoke_token();
    stop()?;
    if still_started() {
        return Err("Hermes is still running after stop all".into());
    }
    Ok(None)
}

/// The view of one session (or, with `None`, of a session with no level of its own).
pub fn level_view(store: &LevelStore, session: Option<&str>) -> HicLevelView {
    let (read, source, changed_at_ms) = store.read(session);
    let load_error = match &read {
        super::level::LevelRead::Unreadable(e) => Some(e.clone()),
        _ => None,
    };
    HicLevelView {
        session_id: session.map(str::to_string),
        level: read.in_force(),
        source,
        sandbox: sandbox_view(),
        envelope_id: None,
        changed_at_ms,
        load_error,
        record_error: None,
    }
}

/// The setup answer's view.
pub fn default_view(store: &LevelStore) -> HicDefaultView {
    let (read, source, at) = store.read(None);
    let load_error = match &read {
        super::level::LevelRead::Unreadable(e) => Some(e.clone()),
        _ => None,
    };
    HicDefaultView {
        level: read.in_force(),
        answered: source == LevelSource::Setup,
        answered_at_ms: at.filter(|_| source == LevelSource::Setup),
        preselect: SETUP_PRESELECT,
        load_error,
        record_error: None,
    }
}

fn announce(events: &dyn HicEvents, c: &LevelChange) {
    if c.from != c.to {
        events.level_changed(&LevelChangedEvent {
            session_id: c.target_session().map(str::to_string),
            from: c.from,
            to: c.to,
            by: "member",
        });
    }
}

impl LevelChange {
    fn target_session(&self) -> Option<&str> {
        match &self.target {
            Target::Session(s) => Some(s),
            Target::Default => None,
        }
    }
}

/// `hic_level_raise_control`'s body.
pub fn raise_control(
    store: &LevelStore,
    rec: &dyn ChangeRecorder,
    events: &dyn HicEvents,
    session: &str,
    level: &str,
    now_ms: u64,
) -> Result<HicLevelView, String> {
    let c = store
        .raise_control(session, level, now_ms, rec)
        .map_err(|e| e.to_string())?;
    announce(events, &c);
    let mut v = level_view(store, Some(session));
    v.record_error = c.record_error;
    Ok(v)
}

/// `hic_level_lower_confirm`'s body.
pub fn lower_confirm(
    store: &LevelStore,
    rec: &dyn ChangeRecorder,
    events: &dyn HicEvents,
    id: &str,
    now_ms: u64,
) -> Result<HicLevelView, String> {
    let c = store
        .lower_confirm(id, now_ms, rec)
        .map_err(|e| e.to_string())?;
    announce(events, &c);
    Ok(level_view(store, c.target_session()))
}

/// `hic_default_set_confirm`'s body.
pub fn default_set_confirm(
    store: &LevelStore,
    rec: &dyn ChangeRecorder,
    events: &dyn HicEvents,
    id: &str,
    now_ms: u64,
) -> Result<HicDefaultView, String> {
    let c = store
        .default_set_confirm(id, now_ms, rec)
        .map_err(|e| e.to_string())?;
    announce(events, &c);
    Ok(default_view(store))
}

/// `hic_stop_all`'s body: stop every agent process first (04 section 5, immediate), then mark,
/// record and announce what was saved. A slow disk, a held store lock or a slow record never
/// delays the stop.
pub fn stop_all(
    store: &LevelStore,
    rec: &dyn ChangeRecorder,
    events: &dyn HicEvents,
    stopper: &dyn SessionStopper,
    acp: &dyn AgentSessionStopper,
    now_ms: u64,
) -> StopAllView {
    let agents = stop_every_agent(stopper, acp);
    let StopAll {
        quarantined,
        default_withdrawn,
        store_error,
        record_error,
    } = store.stop_all(now_ms, rec, &agents.to_mark());
    for (s, before) in &quarantined {
        events.quarantined(&QuarantinedEvent {
            session_id: s.clone(),
            reason: "stopped by the member (stop all)".into(),
        });
        if *before != HicLevel::Quarantined {
            events.level_changed(&LevelChangedEvent {
                session_id: Some(s.clone()),
                from: *before,
                to: HicLevel::Quarantined,
                by: "quarantine",
            });
        }
    }
    if let Some(from) = default_withdrawn {
        events.level_changed(&LevelChangedEvent {
            session_id: None,
            from,
            to: HicLevel::ApproveEach,
            by: "quarantine",
        });
    }
    let agent_sessions_stopped = agents.acp_stopped();
    let error = [store_error, record_error]
        .into_iter()
        .flatten()
        .chain(agents.errors)
        .collect::<Vec<_>>();
    StopAllView {
        stopped_sessions: quarantined.len(),
        live_stopped: agents.hermes.as_ref().map(Vec::len),
        agent_sessions_stopped,
        unconfirmed: agents.acp.unconfirmed,
        error: (!error.is_empty()).then(|| error.join("; ")),
    }
}

// ---- the app's adapters ----

struct AppEvents<'a>(&'a tauri::AppHandle);

impl HicEvents for AppEvents<'_> {
    fn level_changed(&self, ev: &LevelChangedEvent) {
        use tauri::Emitter;
        let _ = self.0.emit(EVENT_LEVEL_CHANGED, ev);
    }
    fn quarantined(&self, ev: &QuarantinedEvent) {
        use tauri::Emitter;
        let _ = self.0.emit(EVENT_QUARANTINED, ev);
    }
    fn approval_requested(&self, ev: &HicApprovalRequested) {
        use tauri::Emitter;
        let _ = self.0.emit(EVENT_APPROVAL_REQUESTED, ev);
    }
}

struct AppRecorder<'a>(&'a tauri::AppHandle);

impl ChangeRecorder for AppRecorder<'_> {
    fn record(&self, ev: HicEvent, _now_ms: u64) -> Result<(), String> {
        crate::hic_records::record_for_app(self.0, ev).map(|_| ())
    }
}

struct HermesStopper<'a>(&'a tauri::AppHandle);

impl SessionStopper for HermesStopper<'_> {
    /// The Hermes sidecar stops as a whole; it does not list its sessions to Core yet (the L1
    /// session list), so the running sessions are not named. Its node MCP connect token is
    /// revoked whatever the stop did.
    fn stop_all_sessions(&self) -> Result<Option<Vec<String>>, String> {
        use tauri::Manager;
        let revoke = || {
            if let Some(node) = self.0.try_state::<crate::node_mcp::NodeMcpState>() {
                node.revoke_hermes_tokens();
            }
        };
        match crate::hermes::existing_manager() {
            Some(m) => hermes_stop_then_revoke(
                || crate::hermes::hermes_stop_sync(self.0.clone()),
                || m.is_started(),
                revoke,
            ),
            None => {
                revoke();
                Ok(Some(Vec::new()))
            }
        }
    }
}

/// What the ACP host's stop did, from L1's answers: `first` is the stop
/// (`agent_runtime_ipc::stop_all_agent_sessions`: each agent with the session keys it stopped,
/// bearers revoked), `second` the same stop run again at once. A session key the second pass
/// stopped outlived the first stop (a start that raced it): not confirmed stopped, and marked X
/// all the same. An agent the second pass found with no session key had only a start in flight:
/// reported by its agent id. `bearers` revokes an agent's remaining Core MCP gateway bearers and
/// answers how many it found; any is a failure. Fails closed: only a key stopped by the first pass
/// and not found again counts as stopped.
pub fn acp_outcome(
    first: Vec<(String, Vec<String>)>,
    second: Vec<(String, Vec<String>)>,
    mut bearers: impl FnMut(&str) -> usize,
) -> AgentSessionsStopped {
    let again: std::collections::BTreeSet<&str> = second
        .iter()
        .flat_map(|(_, keys)| keys.iter().map(String::as_str))
        .collect();
    let stopped = first
        .iter()
        .flat_map(|(_, keys)| keys.iter())
        .filter(|k| !again.contains(k.as_str()))
        .cloned()
        .collect();
    let mut unconfirmed = Vec::new();
    for (a, keys) in &second {
        if keys.is_empty() {
            unconfirmed.push(a.clone());
        } else {
            unconfirmed.extend(keys.iter().cloned());
        }
    }
    let mut checked = std::collections::BTreeSet::new();
    let mut bearers_left = 0;
    for (a, _) in first.iter().chain(&second) {
        if checked.insert(a.as_str()) {
            bearers_left += bearers(a);
        }
    }
    AgentSessionsStopped {
        stopped,
        unnamed: 0,
        unconfirmed,
        bearers_left,
    }
}

/// The ACP host's stop of every agent session (L1, `agent_runtime_ipc.rs`): each live session and
/// start in flight ends and its Core MCP gateway bearer is revoked; a second pass and a bearer
/// recheck confirm it ([`acp_outcome`]).
struct AcpStopper;

impl AgentSessionStopper for AcpStopper {
    fn stop_all_agent_sessions(&self) -> AgentSessionsStopped {
        let first = crate::hermes::agent_runtime::stop_all_agent_sessions();
        let second = crate::hermes::agent_runtime::stop_all_agent_sessions();
        acp_outcome(
            first,
            second,
            crate::lanes::l1::gateway_sessions::release_agent,
        )
    }
}

fn now_ms() -> u64 {
    crate::hic_records::now_ms()
}

/// **hic_level_get**: a session's level (or, without `sessionId`, a new session's).
/// Data source: the level store `<app data>/agent/hic-levels.json` ([`LevelStore`]).
#[tauri::command]
pub async fn hic_level_get(
    app: tauri::AppHandle,
    session_id: Option<String>,
) -> Result<HicLevelView, String> {
    crate::blocking::off_main(move || {
        let store = LevelStore::for_app(&app)?;
        Ok(level_view(&store, session_id.as_deref()))
    })
    .await
}

/// **hic_level_raise_control**: add control at once (to HIC-0, or to HIC-1 from 2 or 3).
/// Data source: the level store `<app data>/agent/hic-levels.json` ([`LevelStore`]); records to core's HIC outbox.
#[tauri::command]
pub async fn hic_level_raise_control(
    app: tauri::AppHandle,
    session_id: String,
    level: String,
) -> Result<HicLevelView, String> {
    crate::blocking::off_main(move || {
        let store = LevelStore::for_app(&app)?;
        raise_control(
            &store,
            &AppRecorder(&app),
            &AppEvents(&app),
            &session_id,
            &level,
            now_ms(),
        )
    })
    .await
}

/// **hic_level_lower_prepare**: what a move that adds authority changes, and its one-shot id.
/// Data source: the level store `<app data>/agent/hic-levels.json` ([`LevelStore`]) and the in-memory pending confirmations.
#[tauri::command]
pub async fn hic_level_lower_prepare(
    app: tauri::AppHandle,
    session_id: String,
    level: String,
) -> Result<HicLevelConfirmation, String> {
    crate::blocking::off_main(move || {
        LevelStore::for_app(&app)?
            .lower_prepare(&session_id, &level, now_ms())
            .map_err(|e| e.to_string())
    })
    .await
}

/// **hic_level_lower_confirm**: the member confirmed; written, recorded, announced.
/// Data source: the level store `<app data>/agent/hic-levels.json` ([`LevelStore`]); records to core's HIC outbox.
#[tauri::command]
pub async fn hic_level_lower_confirm(
    app: tauri::AppHandle,
    id: String,
) -> Result<HicLevelView, String> {
    crate::blocking::off_main(move || {
        let store = LevelStore::for_app(&app)?;
        lower_confirm(&store, &AppRecorder(&app), &AppEvents(&app), &id, now_ms())
    })
    .await
}

/// **hic_default_get**: the setup answer.
/// Data source: the level store `<app data>/agent/hic-levels.json` ([`LevelStore`]).
#[tauri::command]
pub async fn hic_default_get(app: tauri::AppHandle) -> Result<HicDefaultView, String> {
    crate::blocking::off_main(move || Ok(default_view(&LevelStore::for_app(&app)?))).await
}

/// **hic_default_set_prepare**: the setup answer's confirmation.
/// Data source: the level store `<app data>/agent/hic-levels.json` ([`LevelStore`]) and the in-memory pending confirmations.
#[tauri::command]
pub async fn hic_default_set_prepare(
    app: tauri::AppHandle,
    level: String,
) -> Result<HicLevelConfirmation, String> {
    crate::blocking::off_main(move || {
        LevelStore::for_app(&app)?
            .default_set_prepare(&level, now_ms())
            .map_err(|e| e.to_string())
    })
    .await
}

/// **hic_default_set_confirm**: the member confirmed the setup answer.
/// Data source: the level store `<app data>/agent/hic-levels.json` ([`LevelStore`]); records to core's HIC outbox.
#[tauri::command]
pub async fn hic_default_set_confirm(
    app: tauri::AppHandle,
    id: String,
) -> Result<HicDefaultView, String> {
    crate::blocking::off_main(move || {
        let store = LevelStore::for_app(&app)?;
        default_set_confirm(&store, &AppRecorder(&app), &AppEvents(&app), &id, now_ms())
    })
    .await
}

/// **hic_stop_all**: the kill switch (04 section 5): immediate, unconditional, recorded.
/// Data source: the ACP host's live session registry and Core MCP gateway bearers
/// (`agent_runtime_ipc`) and the Hermes sidecar (all stopped first), then the level store
/// `<app data>/agent/hic-levels.json` ([`LevelStore`]); records to core's HIC outbox.
#[tauri::command]
pub async fn hic_stop_all(app: tauri::AppHandle) -> Result<StopAllView, String> {
    crate::blocking::off_main(move || match LevelStore::for_app(&app) {
        Ok(store) => Ok(stop_all(
            &store,
            &AppRecorder(&app),
            &AppEvents(&app),
            &HermesStopper(&app),
            &AcpStopper,
            now_ms(),
        )),
        // No store path: still stop every agent process (the switch is unconditional).
        Err(e) => Ok(stop_agents_only(&HermesStopper(&app), &AcpStopper, e)),
    })
    .await
}
