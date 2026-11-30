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
//! The kill switch [`hic_stop_all`] marks every known session quarantined and stops the Hermes
//! sidecar, which ends every agent session it runs (L1 has no per-session stop yet; when the ACP
//! host lands, its sessions are stopped through the same [`SessionStopper`]).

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
    /// session the stopper named.
    pub stopped_sessions: usize,
    /// Running sessions the stopper stopped, or `None` when it cannot list them (core #1007).
    pub live_stopped: Option<usize>,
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

/// What stops every agent session (the Hermes sidecar in production).
pub trait SessionStopper {
    /// Stops every running agent session. `Ok(Some(ids))` names the sessions it stopped, so they
    /// are marked X even without a level of their own; `Ok(None)` when it cannot list them.
    fn stop_all_sessions(&self) -> Result<Option<Vec<String>>, String>;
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
    now_ms: u64,
) -> StopAllView {
    let (live, stop_error) = match stopper.stop_all_sessions() {
        Ok(live) => (live, None),
        Err(e) => (None, Some(e)),
    };
    let StopAll {
        quarantined,
        default_withdrawn,
        store_error,
        record_error,
    } = store.stop_all(now_ms, rec, live.as_deref().unwrap_or(&[]));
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
    let error = [store_error, record_error, stop_error]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    StopAllView {
        stopped_sessions: quarantined.len(),
        live_stopped: live.as_ref().map(Vec::len),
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
    /// session list), so the running sessions are not named.
    fn stop_all_sessions(&self) -> Result<Option<Vec<String>>, String> {
        match crate::hermes::existing_manager() {
            Some(_) => crate::hermes::hermes_stop_sync(self.0.clone()).map(|()| None),
            None => Ok(Some(Vec::new())),
        }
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
/// Data source: the Hermes sidecar (stopped first), then the level store
/// `<app data>/agent/hic-levels.json` ([`LevelStore`]); records to core's HIC outbox.
#[tauri::command]
pub async fn hic_stop_all(app: tauri::AppHandle) -> Result<StopAllView, String> {
    crate::blocking::off_main(move || match LevelStore::for_app(&app) {
        Ok(store) => Ok(stop_all(
            &store,
            &AppRecorder(&app),
            &AppEvents(&app),
            &HermesStopper(&app),
            now_ms(),
        )),
        // No store path: still stop every agent process (the switch is unconditional).
        Err(e) => {
            let (live, stop) = match HermesStopper(&app).stop_all_sessions() {
                Ok(live) => (live, None),
                Err(s) => (None, Some(s)),
            };
            Ok(StopAllView {
                stopped_sessions: 0,
                live_stopped: live.as_ref().map(Vec::len),
                error: Some(match stop {
                    Some(s) => format!("{e}; {s}"),
                    None => e,
                }),
            })
        }
    })
    .await
}
