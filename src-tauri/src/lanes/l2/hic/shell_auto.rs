//! L2-WP07 core part 2: a command Hermes holds goes through the HIC engine for the session it is
//! held in, before the member is asked (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP07).
//!
//! Data source (Rule 7): the sidecar's own `GET /sessions/:id/shell/pending` list, read by core
//! ([`crate::hermes::shell::shell_pending`]), never a copy the webview sends; the engine
//! ([`HicEngine`] over the app's level store, envelope store and HIC outbox); and, for taint, the
//! sidecar's HGW-1 record of the session carried on the held item (`taintSources`, `hicReason`).
//!
//! [`auto_decide_held`] finds the one held command with the id asked about and runs
//! [`decide_pending`] on it:
//! - an engine allow (record written first, H-8) is answered `shell_decide(allow = true)` by core,
//!   with the argv and folder exactly as the sidecar holds them: [`Outcome::Allowed`];
//! - an engine refusal (observe-only or quarantined session) is answered `allow = false`:
//!   [`Outcome::Declined`]. When that answer does not reach Hermes it is still reported as
//!   declined, never as a card the member could approve; the hold expires and the sidecar
//!   declines it;
//! - everything else is [`Outcome::Card`]: the member decides, as today. That covers an ask, a
//!   hold that is not there exactly once, a malformed hold, a record core could not write, and
//!   an allow whose answer did not reach Hermes (the command did not run; asking is the safe
//!   direction).
//!
//! Rollback flag [`FLAG`] (`CITRATE_HIC_AUTO_DECIDE`, read like `CITRATE_HIC_LEVELS`: on unless
//! `0`, `off`, `false` or `no`): off, every command is a card and core posts nothing. HIC-1 (every
//! session without a level, and every session while `CITRATE_HIC_LEVELS` is off) asks for every
//! command, so with the flag on the HIC-1 sequence is unchanged. HIC-3 needs the session worktree
//! from the launch record, which Hermes sessions do not report to core yet, so a Hermes session
//! at HIC-3 runs at HIC-1 in the engine (fail closed) until L1 reports it.
//!
//! Nothing here runs a command, signs or holds a key.

use serde::Serialize;

use super::action::Harness;
use super::auto_decider::{decide_pending, AutoDecision, Caller};
use super::engine::HicEngine;

/// The rollback flag: an environment variable, on unless it says off.
pub const FLAG: &str = "CITRATE_HIC_AUTO_DECIDE";

/// What happened to the held command.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The engine allowed it and core told Hermes to run it.
    Allowed,
    /// The engine refused it; core told Hermes not to run it (or the hold expires).
    Declined,
    /// The member decides on the approval card.
    Card,
}

/// The answer of `hic_shell_auto_decide`.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutoDecideView {
    pub outcome: Outcome,
    pub reason: String,
    /// The `hic.decision` record of an allow.
    pub record_id: Option<String>,
}

fn card(reason: impl Into<String>) -> AutoDecideView {
    AutoDecideView {
        outcome: Outcome::Card,
        reason: reason.into(),
        record_id: None,
    }
}

/// The answer while [`FLAG`] is off: every command is the member's.
pub fn off() -> AutoDecideView {
    card(format!(
        "core does not decide commands on this device ({FLAG} is off); the member decides"
    ))
}

/// The flag's value: on unless `0`, `off`, `false` or `no` (any case, trimmed).
pub fn enabled(v: Option<&str>) -> bool {
    super::store::flag_on(v)
}

/// Whether the sidecar's record of the session holds untrusted content (HGW-1). The sidecar
/// leaves `taintSources` out when the session is clean and `hicReason` out when no taint gate
/// applies; anything else present, or either field in another shape, counts as tainted.
pub fn held_taint(item: &serde_json::Value) -> bool {
    let sources = match item.get("taintSources") {
        None => false,
        Some(serde_json::Value::Array(a)) => !a.is_empty(),
        Some(_) => true,
    };
    sources || item.get("hicReason").is_some()
}

/// The held command `id` in `pending` (the sidecar's list for `session_id`) through `engine`.
/// `post(id, allow, argv, cwd)` sends core's answer to the sidecar; it is called at most once,
/// only for an engine allow or refusal, with the argv and folder as held.
pub fn auto_decide_held<F>(
    enabled: bool,
    engine: &HicEngine,
    session_id: &str,
    pending: &serde_json::Value,
    id: &str,
    now_ms: u64,
    post: F,
) -> AutoDecideView
where
    F: FnOnce(&str, bool, &[String], &str) -> Result<(), String>,
{
    auto_decide_held_with(
        false, enabled, engine, session_id, pending, id, now_ms, post,
    )
}

/// 0.6.4 (owner C1): whether Core marked Hermes session `session_id` as having read untrusted
/// content (a command that read from the network, a connected app's tool), under its own id or
/// the gateway's `hermes:<id>` key.
pub fn core_taint(session_id: &str) -> bool {
    super::taint::tainted(session_id).is_some()
        || super::taint::tainted(&format!("hermes:{session_id}")).is_some()
}

/// Whether the held command `id` in `pending` reads from the network (Core's reading,
/// [`super::command_check`]): the session counts as tainted after it.
pub fn held_reads_network(pending: &serde_json::Value, id: &str) -> bool {
    let Some(item) = pending.as_array().and_then(|l| {
        l.iter()
            .find(|p| p.get("id").and_then(|v| v.as_str()) == Some(id))
    }) else {
        return false;
    };
    let argv: Option<Vec<String>> = item
        .get("argv")
        .and_then(|a| a.as_array())
        .and_then(|a| a.iter().map(|w| w.as_str().map(str::to_string)).collect());
    let cwd = item.get("cwd").and_then(|c| c.as_str()).unwrap_or("/");
    argv.is_some_and(|a| {
        super::command_check::read_argv(&a, std::path::Path::new(cwd)).reads_network()
    })
}

/// [`auto_decide_held`] with Core's own record of the session's taint (`core_tainted`) added to
/// the sidecar's: either one makes the session tainted.
#[allow(clippy::too_many_arguments)]
pub fn auto_decide_held_with<F>(
    core_tainted: bool,
    enabled: bool,
    engine: &HicEngine,
    session_id: &str,
    pending: &serde_json::Value,
    id: &str,
    now_ms: u64,
    post: F,
) -> AutoDecideView
where
    F: FnOnce(&str, bool, &[String], &str) -> Result<(), String>,
{
    if !enabled {
        return off();
    }
    let Some(list) = pending.as_array() else {
        return card("the sidecar's waiting commands could not be read; the member decides");
    };
    let mut held = list
        .iter()
        .filter(|p| p.get("id").and_then(|v| v.as_str()) == Some(id));
    let item = match (held.next(), held.next()) {
        (Some(item), None) => item,
        _ => return card("that command is not waiting exactly once; the member decides"),
    };
    let caller = Caller {
        session_id,
        agent_id: "hermes",
        harness: Harness::Hermes,
        tainted: core_tainted || held_taint(item),
    };
    match decide_pending(engine, &caller, item, now_ms) {
        AutoDecision::Allow {
            id,
            argv,
            cwd,
            record_id,
            ..
        } => match post(&id, true, &argv, &cwd) {
            Ok(()) => AutoDecideView {
                outcome: Outcome::Allowed,
                reason: "allowed by the session's HIC level".into(),
                record_id: Some(record_id),
            },
            Err(e) => card(format!(
                "core allowed it, but the decision did not reach Hermes ({e}); the member decides"
            )),
        },
        AutoDecision::Decline {
            id,
            argv,
            cwd,
            reason,
        } => AutoDecideView {
            outcome: Outcome::Declined,
            reason: match post(&id, false, &argv, &cwd) {
                Ok(()) => reason,
                Err(e) => format!("{reason}; the decision did not reach Hermes ({e}), so the command waits until it expires"),
            },
            record_id: None,
        },
        AutoDecision::Ask { reason, .. } | AutoDecision::Leave { reason } => card(reason),
    }
}

// ---- the app's adapters ----

/// Records a level or envelope change in core's HIC outbox.
struct AppChanges(tauri::AppHandle);

impl super::store::ChangeRecorder for AppChanges {
    fn record(&self, ev: crate::hic_records::HicEvent, _now_ms: u64) -> Result<(), String> {
        crate::hic_records::record_for_app(&self.0, ev).map(|_| ())
    }
}

/// Writes the `hic.decision` record of an allow before it is returned (H-8).
struct AppDecisions(tauri::AppHandle);

impl super::engine::DecisionRecorder for AppDecisions {
    fn record_allow(
        &self,
        req: &super::action::ActionRequest,
        level: super::level::HicLevel,
        basis: &super::engine::AllowBasis,
        _now_ms: u64,
    ) -> Result<String, String> {
        let id = crate::hic_records::record_for_app(
            &self.0,
            super::record::decision_event(req, level, basis),
        )?;
        Ok(format!("core-hic-{id}"))
    }
}

/// The engine over the app's stores, with Full autonomy for Hermes laid over the mode envelope
/// (0.6.3 AI-7) and a revoked Hermes profile ending any mode for Hermes.
fn engine_for_app(app: &tauri::AppHandle) -> Result<HicEngine, String> {
    let levels = super::store::LevelStore::for_app(app)?;
    let policy = super::envelope_store::HicPolicy {
        levels: levels.clone(),
        envelopes: crate::lanes::l2::envelope_ipc::store_for_app(app)?,
        recorder: Box::new(AppChanges(app.clone())),
    };
    let profiles_app = app.clone();
    let grants_app = app.clone();
    let source = crate::lanes::l2::full_autonomy::HermesShellSource {
        inner: Box::new(policy),
        levels,
        profiles: Box::new(move || crate::lanes::l2::runtime_profile::store_for_app(&profiles_app)),
        grants: Box::new(move |now_ms| {
            crate::lanes::l2::runtime_profile::active_write_grants(&grants_app, now_ms)
        }),
        full: crate::lanes::l2::full_autonomy::global(),
        used: std::sync::Mutex::default(),
    };
    Ok(HicEngine::new(
        Box::new(source),
        Box::new(AppDecisions(app.clone())),
    ))
}

/// **hic_shell_auto_decide**: the command `id` Hermes holds in `session_id`, through the HIC
/// engine before the member is asked (main window only). Core reads the hold from the sidecar
/// and answers it itself; the webview never sends an argv or an allow here.
/// Data source: the sidecar's `GET /sessions/:id/shell/pending` (read by core), the level store
/// `<app data>/agent/hic-levels.json`, the sealed envelope store and core's HIC outbox.
#[tauri::command]
pub async fn hic_shell_auto_decide(
    app: tauri::AppHandle,
    session_id: String,
    id: String,
) -> Result<AutoDecideView, String> {
    crate::blocking::off_main(move || {
        if !enabled(std::env::var(FLAG).ok().as_deref()) {
            return Ok(off());
        }
        crate::hermes::shell::valid_approval_id(&id)?;
        let m = crate::hermes::manager(&app)?;
        let pending = crate::hermes::shell::shell_pending(m, &session_id)?;
        let engine = engine_for_app(&app)?;
        let core_tainted = core_taint(&session_id);
        let reads_network = held_reads_network(&pending, &id);
        let view = auto_decide_held_with(
            core_tainted,
            true,
            &engine,
            &session_id,
            &pending,
            &id,
            crate::hic_records::now_ms(),
            |i, allow, argv, cwd| {
                crate::hermes::shell::shell_decide(m, &session_id, i, allow, argv, cwd)
            },
        );
        // 0.6.4 (owner C1): what it reads from the network is untrusted for every later command
        // (marked whatever the answer: the member may still approve it on the card).
        if reads_network {
            super::taint::mark(
                &session_id,
                "Hermes ran a command that reads from the network",
            );
        }
        Ok(view)
    })
    .await
}
