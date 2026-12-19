//! The HIC-2 envelope commands (L2 section 3.2, frozen names; L2-WP05 part 3). Main window only
//! (`permissions/l2-commands.toml`).
//!
//! Data source (Rule 7): the sealed envelope store [`EnvelopeStore`]
//! (`<app data>/agent/hic-envelopes.json`, HMAC-sealed with a keyring key); the member's active
//! folder grants (`agent_grants`, `<app data>/agent/agent-grants.json`, read only); the escalation
//! daily cap (`escalation_budget`, read only); for terms with the faucet, the faucet book
//! (`faucet.rs` `FaucetStore`) and the member's own wallet from custody (never from the agent).
//! Records go to core's HIC outbox (`hic.envelope_granted`, `hic.envelope_revoked`, and the
//! faucet's own `faucet.budget_granted` / `faucet.budget_revoked`).
//!
//! A grant is two steps, the pattern of the level commands: `hic_envelope_grant_prepare` checks
//! the terms against the grants and the cap of now and returns what changes with a one-shot id
//! valid for [`CONFIRM_WINDOW_MS`]; `hic_envelope_grant_confirm` checks the terms again against
//! the grants and cap at that moment and grants through
//! [`super::envelope_faucet::grant_envelope`], so terms with `faucet: true` turn the faucet budget
//! on in the same confirmation, bound to the envelope's end. A confirm id is used up by its first
//! confirm, valid or not. `hic_envelope_revoke` is immediate and goes through
//! [`super::envelope_faucet::revoke_envelope`] (the faucet budget goes with it; fail closed).
//!
//! Status: implemented and unit-tested, registered as commands; wired when L3 renders the
//! envelope card (L2 section 3.3) and the engine's app policy source reads the store (L2-WP07).
#![cfg_attr(not(test), allow(dead_code))]

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;

use super::envelope_faucet::{grant_envelope_with_taint, revoke_envelope, FaucetLink};
use super::hic::envelope::{validate_terms, EnvelopeTerms, GrantedRoot, TaintRule};
use super::hic::envelope_store::{EnvelopeStore, StoredEnvelope};
use super::hic::store::{valid_session_id, ChangeRecorder};

/// How long a prepared grant can be confirmed (the level commands' window).
pub const CONFIRM_WINDOW_MS: u64 = super::hic::store::CONFIRM_WINDOW_SECS * 1000;
/// At most this many prepared grants wait at once; the oldest goes first.
const MAX_PENDING: usize = 16;

/// `HicEnvelopeConfirmation`: what a grant changes, and its one-shot id.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HicEnvelopeConfirmation {
    pub id: String,
    /// `None`: the default envelope, for every session without its own.
    pub session_id: Option<String>,
    /// Confirm before this time.
    pub expires_at_ms: u64,
    pub consequences: Vec<String>,
}

struct Pending {
    id: String,
    file: PathBuf,
    terms: EnvelopeTerms,
    session: Option<String>,
    confirm_by_ms: u64,
    /// Set for an approved-plan envelope (0.6.3 AI-5): only the plan path takes this id, so no
    /// plan envelope is ever granted without its plan record.
    plan: Option<PlanBinding>,
    /// The untrusted-content rule Core's mode code chose (#1889); `Strict` for every envelope
    /// the webview's terms describe.
    taint: TaintRule,
}

/// The plan a pending envelope was prepared for: its goal and the hash of its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlanBinding {
    pub goal: String,
    pub sha: String,
}

fn pending() -> &'static Mutex<Vec<Pending>> {
    static P: OnceLock<Mutex<Vec<Pending>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(Vec::new()))
}

fn confirmation_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

fn consequences(t: &EnvelopeTerms, session: Option<&str>, now_ms: u64) -> Vec<String> {
    let minutes = t.expires_at_ms.saturating_sub(now_ms).div_ceil(60_000);
    let mut out = vec![
        match session {
            Some(s) => format!("Session {s} may act without asking, within these terms."),
            None => {
                "Every session without its own envelope may act without asking, within these terms."
                    .to_string()
            }
        },
        format!("Actions: {}.", t.action_classes.join(", ")),
        if t.scope_roots.is_empty() {
            "No folder.".to_string()
        } else {
            format!("Only inside: {}.", t.scope_roots.join(", "))
        },
        format!(
            "At most {} operations and {} minutes of work; it ends in {minutes} minutes.",
            t.max_ops,
            t.max_wall_ms.div_ceil(60_000)
        ),
    ];
    if t.model_spend_micro_usd > 0 {
        out.push(format!(
            "Model spend up to {} within the escalation daily cap.",
            crate::escalation::fmt_usd(t.model_spend_micro_usd)
        ));
    }
    if t.faucet {
        out.push(
            "The in-app faucet turns on for your wallet until the envelope ends: the agent may ask it for deploy gas, one top-up per 24 hours, only for a deploy that passed the gate."
                .to_string(),
        );
    }
    out.push("Anything else still asks you. Revoking ends it at once.".to_string());
    out
}

/// Step 1: check the terms against the folder grants and the cap of now; what changes, and a
/// one-shot id. Nothing is granted.
pub fn grant_prepare(
    envelopes: &EnvelopeStore,
    terms: &EnvelopeTerms,
    session: Option<&str>,
    grants: &[GrantedRoot],
    model_daily_cap_micros: u64,
    now_ms: u64,
) -> Result<HicEnvelopeConfirmation, String> {
    prepare(
        envelopes,
        terms,
        session,
        grants,
        model_daily_cap_micros,
        now_ms,
        None,
        TaintRule::Strict,
    )
}

/// Step 1 for "Auto for safe actions" (0.6.3 AI-5, owner D2): the default envelope on the
/// mode's terms. 0.6.4 (owner A1, 2026-12-18): under the safe-commands rule: a command Core read
/// and checked runs outside Core's sandbox until the session reads untrusted content, then the
/// local-undoable rule with commands only in the sandbox (#1889). Nothing is granted; the id is
/// confirmed like any other envelope.
pub(crate) fn grant_prepare_safe(
    envelopes: &EnvelopeStore,
    terms: &EnvelopeTerms,
    grants: &[GrantedRoot],
    now_ms: u64,
) -> Result<HicEnvelopeConfirmation, String> {
    prepare(
        envelopes,
        terms,
        None,
        grants,
        0,
        now_ms,
        None,
        TaintRule::SafeCommands,
    )
}

/// Step 1 for "Allow for this session" (0.6.4): one session's envelope on the safe mode's terms
/// in that session's folder, under the same rule as "Auto for safe actions" (the safe-commands
/// rule, owner A1). Nothing is granted; the id is confirmed like any other.
pub(crate) fn grant_prepare_safe_session(
    envelopes: &EnvelopeStore,
    terms: &EnvelopeTerms,
    session: &str,
    grants: &[GrantedRoot],
    now_ms: u64,
) -> Result<HicEnvelopeConfirmation, String> {
    prepare(
        envelopes,
        terms,
        Some(session),
        grants,
        0,
        now_ms,
        None,
        TaintRule::SafeCommands,
    )
}

/// Step 1 for "Allow for this session" (0.6.4): one session's envelope on the safe mode's terms
/// in that session's folder, under the same untrusted-content rule as "Auto for safe actions"
/// (commands only in Core's sandbox). Nothing is granted; the id is confirmed like any other.
pub(crate) fn grant_prepare_safe_session(
    envelopes: &EnvelopeStore,
    terms: &EnvelopeTerms,
    session: &str,
    grants: &[GrantedRoot],
    now_ms: u64,
) -> Result<HicEnvelopeConfirmation, String> {
    prepare(
        envelopes,
        terms,
        Some(session),
        grants,
        0,
        now_ms,
        None,
        TaintRule::LocalUndoable {
            shell_unsandboxed: false,
        },
    )
}

/// Step 1 for an approved plan: the default envelope on the plan's terms, bound to the plan so
/// that only [`take_plan`] can use the id. Nothing is granted.
pub(crate) fn grant_prepare_plan(
    envelopes: &EnvelopeStore,
    terms: &EnvelopeTerms,
    grants: &[GrantedRoot],
    plan: PlanBinding,
    now_ms: u64,
) -> Result<HicEnvelopeConfirmation, String> {
    prepare(
        envelopes,
        terms,
        None,
        grants,
        0,
        now_ms,
        Some(plan),
        TaintRule::Waived,
    )
}

#[allow(clippy::too_many_arguments)]
fn prepare(
    envelopes: &EnvelopeStore,
    terms: &EnvelopeTerms,
    session: Option<&str>,
    grants: &[GrantedRoot],
    model_daily_cap_micros: u64,
    now_ms: u64,
    plan: Option<PlanBinding>,
    taint: TaintRule,
) -> Result<HicEnvelopeConfirmation, String> {
    if session.is_some_and(|s| !valid_session_id(s)) {
        return Err("not a valid session id".into());
    }
    validate_terms(terms, grants, model_daily_cap_micros, now_ms, "prepare")?;
    let id = confirmation_id();
    let confirm_by_ms = now_ms.saturating_add(CONFIRM_WINDOW_MS);
    let file = envelopes.file();
    let mut p = pending().lock().unwrap_or_else(|e| e.into_inner());
    p.retain(|x| !(x.file == file && x.session.as_deref() == session) && now_ms < x.confirm_by_ms);
    while p.len() >= MAX_PENDING {
        p.remove(0);
    }
    p.push(Pending {
        id: id.clone(),
        file,
        terms: terms.clone(),
        session: session.map(str::to_string),
        confirm_by_ms,
        plan,
        taint,
    });
    Ok(HicEnvelopeConfirmation {
        id,
        session_id: session.map(str::to_string),
        expires_at_ms: confirm_by_ms,
        consequences: consequences(terms, session, now_ms),
    })
}

/// Step 2: the member confirmed `id` (used up here, valid or not). The terms are checked again
/// against the grants and cap of now, then granted with the faucet when the terms say so.
#[allow(clippy::too_many_arguments)]
pub fn grant_confirm(
    envelopes: &EnvelopeStore,
    id: &str,
    grants: &[GrantedRoot],
    model_daily_cap_micros: u64,
    now_ms: u64,
    rec: &dyn ChangeRecorder,
    faucet: Option<FaucetLink<'_>>,
) -> Result<StoredEnvelope, String> {
    let file = envelopes.file();
    let p = {
        let mut all = pending().lock().unwrap_or_else(|e| e.into_inner());
        let at = all.iter().position(|x| x.id == id && x.file == file);
        at.map(|i| all.remove(i))
    }
    .ok_or("nothing to confirm: prepare the envelope again")?;
    if p.plan.is_some() {
        return Err(
            "this is a plan's envelope: approve it on the plan screen, which records the plan with it"
                .into(),
        );
    }
    if now_ms >= p.confirm_by_ms {
        return Err("the time to confirm has passed: prepare the envelope again".into());
    }
    grant_envelope_with_taint(
        envelopes,
        &p.terms,
        p.taint,
        p.session.as_deref(),
        grants,
        model_daily_cap_micros,
        now_ms,
        rec,
        faucet,
    )
}

/// Step 2 for an approved plan: take `id` (used up here, valid or not) with its terms and its
/// plan. Only an id prepared by [`grant_prepare_plan`] is taken.
pub(crate) fn take_plan(
    envelopes: &EnvelopeStore,
    id: &str,
    now_ms: u64,
) -> Result<(EnvelopeTerms, PlanBinding), String> {
    let file = envelopes.file();
    let p = {
        let mut all = pending().lock().unwrap_or_else(|e| e.into_inner());
        let at = all.iter().position(|x| x.id == id && x.file == file);
        at.map(|i| all.remove(i))
    }
    .ok_or("nothing to approve: check the plan again")?;
    let Some(plan) = p.plan else {
        return Err("this id is not a plan's: check the plan again".into());
    };
    if now_ms >= p.confirm_by_ms {
        return Err("the time to approve has passed: check the plan again".into());
    }
    Ok((p.terms, plan))
}

/// Use up a confirm id without granting: an app adapter (the grants, the store, the faucet
/// state) failed before the grant, and the id is one-shot whatever stopped it.
pub fn discard(id: &str) {
    pending()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|x| x.id != id);
}

/// Every live envelope.
pub fn list(envelopes: &EnvelopeStore, now_ms: u64) -> Result<Vec<StoredEnvelope>, String> {
    envelopes.list(now_ms)
}

/// Revoke at once; a faucet budget the envelope turned on goes with it. The envelopes left come
/// back; a record that could not be written is reported in the log, never a refusal.
pub fn revoke(
    envelopes: &EnvelopeStore,
    envelope_id: &str,
    now_ms: u64,
    rec: &dyn ChangeRecorder,
    faucet: Option<FaucetLink<'_>>,
) -> Result<Vec<StoredEnvelope>, String> {
    let (left, note) = revoke_envelope(envelopes, envelope_id, now_ms, rec, faucet)?;
    if let Some(n) = note {
        eprintln!("[hic] envelope revoked; {n}");
    }
    Ok(left)
}

// ---- the app's adapters ----

struct AppRecorder<'a>(&'a tauri::AppHandle);

impl ChangeRecorder for AppRecorder<'_> {
    fn record(&self, ev: crate::hic_records::HicEvent, _now_ms: u64) -> Result<(), String> {
        crate::hic_records::record_for_app(self.0, ev).map(|_| ())
    }
}

pub(crate) fn store_for_app(app: &tauri::AppHandle) -> Result<EnvelopeStore, String> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("agent");
    Ok(EnvelopeStore::open(dir, Arc::new(crate::ai::OsAiKeyring)))
}

/// The member's active folder grants now. An unreadable grants file grants nothing (fail closed).
pub(crate) fn grants_for_app(
    app: &tauri::AppHandle,
    now_ms: u64,
) -> Result<Vec<GrantedRoot>, String> {
    match crate::agent_grants::GrantStore::for_app(app)?.load() {
        crate::agent_grants::Loaded::Ok(st) => {
            Ok(super::hic::envelope::active_roots(&st, now_ms / 1000))
        }
        crate::agent_grants::Loaded::Corrupted(e) => Err(format!(
            "the folder grants cannot be read ({e}), so no envelope can be granted"
        )),
    }
}

/// The escalation daily cap (micro-USD); unreadable counts as 0 (no model spend).
async fn cap_for_app(app: &tauri::AppHandle) -> u64 {
    match crate::escalation::escalation_budget(app.clone()).await {
        Ok(b) if !b.unreadable => b.cap_micros,
        _ => 0,
    }
}

fn now_ms() -> u64 {
    crate::hic_records::now_ms()
}

/// Run `f` with the faucet link for terms with the faucet (the faucet book and the member's own
/// wallet), or none.
fn with_faucet<T>(
    app: &tauri::AppHandle,
    wanted: bool,
    f: impl FnOnce(Option<FaucetLink<'_>>) -> Result<T, String>,
) -> Result<T, String> {
    if !wanted {
        return f(None);
    }
    let st = tauri::Manager::try_state::<crate::faucet::FaucetState>(app)
        .ok_or("the faucet settings are not available")?;
    let decisions = crate::faucet::AppDecisions(app);
    let Ok(wallet) = crate::faucet::wallet_of(app) else {
        return f(None);
    };
    f(Some(FaucetLink {
        store: &st.0,
        decisions: &decisions,
        wallet: &wallet,
    }))
}

/// **hic_envelope_list**: every live envelope.
/// Data source: the sealed envelope store `<app data>/agent/hic-envelopes.json` ([`EnvelopeStore`]).
#[tauri::command]
pub async fn hic_envelope_list(app: tauri::AppHandle) -> Result<Vec<StoredEnvelope>, String> {
    crate::blocking::off_main(move || list(&store_for_app(&app)?, now_ms())).await
}

/// **hic_envelope_grant_prepare**: what the terms change, and a one-shot confirm id.
/// Data source: the active folder grants (`agent_grants`) and the escalation daily cap
/// (`escalation_budget`), read only; the envelope store's file names the pending confirmation.
#[tauri::command]
pub async fn hic_envelope_grant_prepare(
    app: tauri::AppHandle,
    terms: EnvelopeTerms,
    session_id: Option<String>,
) -> Result<HicEnvelopeConfirmation, String> {
    let cap = cap_for_app(&app).await;
    crate::blocking::off_main(move || {
        let now = now_ms();
        let grants = grants_for_app(&app, now)?;
        grant_prepare(
            &store_for_app(&app)?,
            &terms,
            session_id.as_deref(),
            &grants,
            cap,
            now,
        )
    })
    .await
}

/// **hic_envelope_grant_confirm**: the member confirmed; granted (with the faucet when the terms
/// say so) and recorded.
/// Data source: the sealed envelope store `<app data>/agent/hic-envelopes.json`, the active folder
/// grants and escalation cap of now, and for the faucet the faucet book and custody's wallet;
/// records to core's HIC outbox.
#[tauri::command]
pub async fn hic_envelope_grant_confirm(
    app: tauri::AppHandle,
    id: String,
) -> Result<StoredEnvelope, String> {
    let cap = cap_for_app(&app).await;
    crate::blocking::off_main(move || {
        let run = || {
            let now = now_ms();
            let grants = grants_for_app(&app, now)?;
            let envelopes = store_for_app(&app)?;
            let wants_faucet = pending()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|p| p.id == id && p.terms.faucet);
            with_faucet(&app, wants_faucet, |link| {
                grant_confirm(&envelopes, &id, &grants, cap, now, &AppRecorder(&app), link)
            })
        };
        let r = run();
        if r.is_err() {
            discard(&id);
        }
        r
    })
    .await
}

/// **hic_envelope_revoke**: immediate; a faucet budget the envelope turned on goes with it.
/// Data source: the sealed envelope store `<app data>/agent/hic-envelopes.json` and the faucet
/// book; records to core's HIC outbox.
#[tauri::command]
pub async fn hic_envelope_revoke(
    app: tauri::AppHandle,
    envelope_id: String,
) -> Result<Vec<StoredEnvelope>, String> {
    crate::blocking::off_main(move || {
        let envelopes = store_for_app(&app)?;
        let st = tauri::Manager::try_state::<crate::faucet::FaucetState>(&app);
        let decisions = crate::faucet::AppDecisions(&app);
        // The wallet is not needed to turn the faucet off; the link names it for the record only.
        let wallet = crate::faucet::wallet_of(&app).unwrap_or_default();
        let link = st.as_ref().map(|s| FaucetLink {
            store: &s.0,
            decisions: &decisions,
            wallet: &wallet,
        });
        revoke(&envelopes, &envelope_id, now_ms(), &AppRecorder(&app), link)
    })
    .await
}
