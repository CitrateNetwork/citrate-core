//! 0.6.3 AI-5 (AUTONOMY-REVIEW 3.1, 3.3, 3.6 and 3.10): the terms of the autonomy modes a
//! member picks on a screen. Core composes them; the agent never does.
//!
//! - **Ask each time** is HIC-1 with no default envelope. Nothing here is needed for it: the app
//!   revokes the default envelope (`hic_envelope_revoke`) and sets the default level.
//! - **Auto for safe actions** is HIC-2 with a default envelope over [`SAFE_CLASSES`] in every
//!   folder the member granted for writing ([`safe_terms`]).
//! - **Approve the plan** is HIC-2 with a default envelope compiled from a written plan
//!   ([`compile_plan`]): the folders it names, the actions it names from [`PLAN_ACTIONS`], and its
//!   hours. A plan may also name actions that stay outside every envelope ([`STILL_ASKS`]); the
//!   plan card lists them as still asking. Anything outside the plan asks.
//!
//! Both are prepared through the frozen envelope path (`envelope_ipc`): the same validation
//! against the member's grants, the same one-shot id inside 120 s, the same records. A plan's id
//! is bound to its plan, so `hic_envelope_grant_confirm` refuses it and only
//! `hic_mode_plan_confirm` takes it. There the envelope id is chosen first and the plan record (a
//! `hic.decision` `approved`, its evidence the plan's sha256 and `hic:envelope:<id>`) is written
//! inside the grant, just before the grant's own record, which names the plan's sha256 back. A
//! plan whose record cannot be written grants nothing; a grant refused before its record writes no
//! plan record; a grant whose record fails after the plan's is followed by a `failed` record.
//!
//! Data sources (Rule 7): the member's active folder grants (`agent_grants`,
//! `<app data>/agent/agent-grants.json`, read only), the member's written plan (the screen's
//! text), the sealed envelope store (`<app data>/agent/hic-envelopes.json`) through
//! `envelope_ipc`, and core's HIC outbox for the plan record.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::envelope_ipc::{
    discard, grant_prepare_plan, grant_prepare_safe, take_plan, HicEnvelopeConfirmation,
    PlanBinding,
};
use super::hic::envelope::{
    validate_terms, EnvelopeTerms, GrantedRoot, TaintRule, ENVELOPE_CLASSES,
};
use super::hic::envelope_store::{new_envelope_id, EnvelopeStore, StoredEnvelope, KIND_GRANTED};
use super::hic::store::ChangeRecorder;
use crate::hic_records::{fit, HicEvent, HicEvidence};

/// The classes "Auto for safe actions" covers (spec 3.3 column 2): reads, edits inside a write
/// grant, sandboxed project commands and local git. Deletes, installs, the network, connected
/// apps and messages still ask.
pub const SAFE_CLASSES: [&str; 4] = ["FsRead", "FsWrite", "ShellExec", "GitLocal"];
/// The member-facing action words a plan may name, and the envelope class each one grants.
pub const PLAN_ACTIONS: [(&str, &str); 5] = [
    ("read files", "FsRead"),
    ("edit files", "FsWrite"),
    ("delete files", "FsDelete"),
    ("run commands", "ShellExec"),
    ("local git", "GitLocal"),
];
/// Action words a plan may name that no envelope covers in this build: the plan card lists them
/// as still asking (push and pull requests always ask, owner decision D12; an envelope cannot yet
/// name the sites, servers or recipients these would need).
pub const STILL_ASKS: [(&str, &str); 6] = [
    ("push", "Pushing a branch or opening a pull request"),
    ("install packages", "Installing packages"),
    ("use the internet", "Using the internet"),
    ("connected apps", "Changing things in your connected apps"),
    ("send messages", "Sending messages as you"),
    ("spend", "Spending on a cloud model"),
];
/// Hours a plan runs when it does not say (spec 3.6, mode 3 card).
pub const DEFAULT_PLAN_HOURS: u32 = 3;
/// Most hours a mode may run: the envelope ceiling (`MAX_ENVELOPE_MS`).
pub const MAX_MODE_HOURS: u32 = 24;
/// Operations a mode's envelope allows before it asks again.
pub const MODE_MAX_OPS: u32 = 1_000;
/// Longest plan text accepted (bytes).
pub const MAX_PLAN_BYTES: usize = 8_192;
/// Most steps a plan may list.
pub const MAX_STEPS: usize = 50;
/// Longest goal and step lines kept (characters).
pub const MAX_LINE_CHARS: usize = 200;
/// The evidence kind of a plan record.
pub const PLAN_EVIDENCE_KIND: &str = "autonomy.plan";

const HOUR_MS: u64 = 3_600_000;

fn hours_ok(hours: u32) -> Result<u64, String> {
    if hours == 0 || hours > MAX_MODE_HOURS {
        return Err(format!("a mode runs between 1 and {MAX_MODE_HOURS} hours"));
    }
    Ok(u64::from(hours) * HOUR_MS)
}

/// The terms of "Auto for safe actions" for `hours`: [`SAFE_CLASSES`] in every folder the member
/// granted for writing. Refused with a plain reason when no folder is granted for writing.
pub fn safe_terms(
    grants: &[GrantedRoot],
    hours: u32,
    now_ms: u64,
) -> Result<EnvelopeTerms, String> {
    let span = hours_ok(hours)?;
    let mut roots: Vec<String> = grants
        .iter()
        .filter(|g| g.write)
        .map(|g| g.root.to_string_lossy().into_owned())
        .collect();
    roots.sort();
    roots.dedup();
    if roots.is_empty() {
        return Err("Grant a folder for writing first. Auto for safe actions works only inside folders you granted for writing.".into());
    }
    Ok(EnvelopeTerms {
        action_classes: SAFE_CLASSES.iter().map(|c| (*c).to_string()).collect(),
        scope_roots: roots,
        max_ops: MODE_MAX_OPS,
        max_wall_ms: span,
        expires_at_ms: now_ms.saturating_add(span),
        model_spend_micro_usd: 0,
        faucet: false,
    })
}

/// A written plan as core read it: what the plan card shows, verbatim, and the terms it grants.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompiledPlan {
    pub goal: String,
    pub steps: Vec<String>,
    /// The folders the envelope covers (absolute, as checked against the grants).
    pub folders: Vec<String>,
    /// The action words that run without asking, in [`PLAN_ACTIONS`] order.
    pub actions: Vec<String>,
    /// What the plan names that still asks (from [`STILL_ASKS`]).
    pub still_asks: Vec<String>,
    pub hours: u32,
    /// `0x` and the sha256 of the plan text with line ends normalized.
    pub plan_sha256: String,
    #[serde(skip)]
    pub terms: EnvelopeTerms,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Goal,
    Folders,
    Actions,
    Hours,
    Steps,
}

fn header(line: &str) -> Option<(Section, &str)> {
    let (k, v) = line.split_once(':')?;
    let s = match k.trim().to_ascii_lowercase().as_str() {
        "goal" => Section::Goal,
        "folders" | "folder" => Section::Folders,
        "actions" => Section::Actions,
        "hours" => Section::Hours,
        "steps" => Section::Steps,
        _ => return None,
    };
    Some((s, v.trim()))
}

/// A list item's text without its marker (`- `, `* `, `1. `, `1) `).
fn item(line: &str) -> &str {
    let t = line.trim();
    if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
        return r.trim();
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return r.trim();
        }
    }
    t
}

fn clip(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_LINE_CHARS)
        .collect()
}

/// A plan folder as an absolute, clean path: `~/` is the member's home; an existing folder is
/// resolved through its links, so the grant check judges where it really is.
fn folder_path(raw: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    let p = match raw.strip_prefix("~/") {
        Some(rest) => home
            .ok_or("the home folder is not known, so write the folder's full path")?
            .join(rest),
        None => PathBuf::from(raw),
    };
    let clean = p.is_absolute()
        && p.components().all(|c| {
            matches!(
                c,
                Component::RootDir | Component::Prefix(_) | Component::Normal(_)
            )
        });
    if !clean {
        return Err(format!("{raw} is not a full folder path"));
    }
    Ok(std::fs::canonicalize(&p).unwrap_or(p))
}

/// Read a written plan into the plan card and its envelope terms. The format, one section per
/// heading, in any order:
///
/// ```text
/// Goal: fix the failing login test
/// Folders: ~/Citrate Workspace/app
/// Actions: edit files, run commands, local git
/// Hours: 3
/// Steps:
/// 1. Run the tests
/// 2. Fix the login check
/// ```
///
/// Refused, with the reason, when: the text is too long; a line sits outside a section; the
/// goal, a folder, a step, or an action that runs without asking is missing; an action word is
/// unknown; the hours are not 1 to 24; a folder is not a full path inside a folder the member
/// granted for writing.
pub fn compile_plan(
    text: &str,
    grants: &[GrantedRoot],
    home: Option<&Path>,
    now_ms: u64,
) -> Result<CompiledPlan, String> {
    if text.len() > MAX_PLAN_BYTES {
        return Err(format!("a plan is at most {MAX_PLAN_BYTES} bytes"));
    }
    let normalized: String = text
        .replace("\r\n", "\n")
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    let mut section = Section::None;
    let mut goal = String::new();
    let mut folders_raw: Vec<String> = Vec::new();
    let mut actions_raw: Vec<String> = Vec::new();
    let mut hours_raw: Option<String> = None;
    let mut steps: Vec<String> = Vec::new();
    let mut add = |s: Section, v: &str, goal: &mut String| -> Result<(), String> {
        if v.is_empty() {
            return Ok(());
        }
        match s {
            Section::Goal => {
                if !goal.is_empty() {
                    goal.push(' ');
                }
                goal.push_str(v);
            }
            Section::Folders => folders_raw.push(item(v).to_string()),
            Section::Actions => actions_raw.extend(
                item(v)
                    .split(',')
                    .map(|a| a.trim().to_ascii_lowercase())
                    .filter(|a| !a.is_empty()),
            ),
            Section::Hours => hours_raw = Some(v.to_string()),
            Section::Steps => {
                if steps.len() >= MAX_STEPS {
                    return Err(format!("a plan lists at most {MAX_STEPS} steps"));
                }
                steps.push(clip(item(v)));
            }
            Section::None => {
                return Err(format!(
                    "{v:?} is not under a heading (Goal, Folders, Actions, Hours or Steps)"
                ))
            }
        }
        Ok(())
    };
    for line in normalized.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Some((s, v)) = header(t) {
            section = s;
            if s == Section::Folders && v.contains(',') {
                for f in v.split(',') {
                    add(s, f.trim(), &mut goal)?;
                }
            } else {
                add(s, v, &mut goal)?;
            }
        } else {
            add(section, t, &mut goal)?;
        }
    }
    let goal = clip(goal.trim());
    if goal.is_empty() {
        return Err("a plan needs a Goal line".into());
    }
    if steps.is_empty() {
        return Err("a plan needs at least one step under Steps".into());
    }
    let hours = match hours_raw {
        None => DEFAULT_PLAN_HOURS,
        Some(h) => h
            .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c.is_whitespace())
            .trim()
            .parse::<u32>()
            .map_err(|_| format!("Hours must be a whole number from 1 to {MAX_MODE_HOURS}"))?,
    };
    let span = hours_ok(hours)?;
    let mut classes: Vec<&str> = Vec::new();
    let mut still: Vec<String> = Vec::new();
    for a in &actions_raw {
        if let Some((_, class)) = PLAN_ACTIONS.iter().find(|(w, _)| *w == a.as_str()) {
            if !classes.contains(class) {
                classes.push(class);
            }
        } else if let Some((_, said)) = STILL_ASKS.iter().find(|(w, _)| *w == a.as_str()) {
            if !still.iter().any(|s| s == said) {
                still.push((*said).to_string());
            }
        } else {
            let known: Vec<&str> = PLAN_ACTIONS
                .iter()
                .map(|(w, _)| *w)
                .chain(STILL_ASKS.iter().map(|(w, _)| *w))
                .collect();
            return Err(format!(
                "{a:?} is not an action a plan can name. Use: {}.",
                known.join(", ")
            ));
        }
    }
    if !classes.iter().any(|c| *c != "FsRead") {
        return Err("name at least one action that runs without asking: edit files, delete files, run commands or local git".into());
    }
    // Reads are free at every level; the envelope lists them so its scope reads as one whole.
    if !classes.contains(&"FsRead") {
        classes.push("FsRead");
    }
    // Envelope order, so the same plan always compiles to the same terms.
    let ordered: Vec<String> = ENVELOPE_CLASSES
        .iter()
        .map(|(n, _)| *n)
        .filter(|n| classes.contains(n))
        .map(str::to_string)
        .collect();
    if folders_raw.is_empty() {
        return Err("a plan needs at least one folder under Folders".into());
    }
    let mut folders: Vec<String> = Vec::new();
    for f in &folders_raw {
        let p = folder_path(f, home)?;
        let s = p.to_string_lossy().into_owned();
        if !folders.contains(&s) {
            folders.push(s);
        }
    }
    let terms = EnvelopeTerms {
        action_classes: ordered,
        scope_roots: folders.clone(),
        max_ops: MODE_MAX_OPS,
        max_wall_ms: span,
        expires_at_ms: now_ms.saturating_add(span),
        model_spend_micro_usd: 0,
        faucet: false,
    };
    validate_terms(&terms, grants, 0, now_ms, "plan")?;
    let actions = PLAN_ACTIONS
        .iter()
        .filter(|(_, c)| classes.contains(c))
        .map(|(w, _)| (*w).to_string())
        .collect();
    Ok(CompiledPlan {
        goal,
        steps,
        folders,
        actions,
        still_asks: still,
        hours,
        plan_sha256: format!("0x{}", hex::encode(Sha256::digest(normalized.as_bytes()))),
        terms,
    })
}

/// What the plan screen shows before the member approves: the plan as core read it, and the
/// envelope confirmation (its one-shot id and consequences).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HicPlanPrepared {
    pub plan: CompiledPlan,
    pub confirmation: HicEnvelopeConfirmation,
}

/// What the safe-actions screen shows before the member confirms.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HicSafePrepared {
    pub folders: Vec<String>,
    pub hours: u32,
    pub confirmation: HicEnvelopeConfirmation,
}

/// Step 1 of "Auto for safe actions": the terms from the grants, prepared as the default
/// envelope. Nothing is granted.
pub fn safe_prepare(
    envelopes: &EnvelopeStore,
    grants: &[GrantedRoot],
    hours: u32,
    now_ms: u64,
) -> Result<HicSafePrepared, String> {
    let terms = safe_terms(grants, hours, now_ms)?;
    let confirmation = grant_prepare_safe(envelopes, &terms, grants, now_ms)?;
    Ok(HicSafePrepared {
        folders: terms.scope_roots,
        hours,
        confirmation,
    })
}

/// Step 1 of "Approve the plan": the plan compiled and prepared as the default envelope, its id
/// bound to the plan's goal and hash. Nothing is granted.
pub fn plan_prepare(
    envelopes: &EnvelopeStore,
    text: &str,
    grants: &[GrantedRoot],
    home: Option<&Path>,
    now_ms: u64,
) -> Result<HicPlanPrepared, String> {
    let plan = compile_plan(text, grants, home, now_ms)?;
    let confirmation = grant_prepare_plan(
        envelopes,
        &plan.terms,
        grants,
        PlanBinding {
            goal: plan.goal.clone(),
            sha: plan.plan_sha256.clone(),
        },
        now_ms,
    )?;
    Ok(HicPlanPrepared { plan, confirmation })
}

fn plan_evidence(sha: &str) -> HicEvidence {
    HicEvidence {
        kind: PLAN_EVIDENCE_KIND.into(),
        uri: "autonomy:plan".into(),
        digest: Some(sha.to_string()),
    }
}

/// The record of an approved plan: its hash and the envelope it grants (`hic:envelope:<id>`).
pub fn plan_record(goal: &str, sha: &str, envelope_id: &str) -> HicEvent {
    HicEvent {
        kind: "hic.decision".into(),
        decision: "approved".into(),
        subject: fit(&format!("plan approved: {goal}"), 300),
        reason: "The member approved a written plan; its envelope is granted with this record."
            .into(),
        outcome: None,
        outcome_detail: None,
        evidence: vec![
            plan_evidence(sha),
            HicEvidence {
                kind: "hic.envelope".into(),
                uri: fit(&format!("hic:envelope:{envelope_id}"), 300),
                digest: None,
            },
        ],
    }
}

/// What follows a plan record whose envelope was then not granted: the same plan and envelope,
/// outcome `failed`.
pub fn plan_not_granted(plan: &HicEvent, why: &str) -> HicEvent {
    HicEvent {
        subject: fit(&plan.subject.replacen("plan approved", "plan not granted", 1), 300),
        reason: "The plan was approved but its envelope was not granted, so nothing runs without asking."
            .into(),
        outcome: Some("failed".into()),
        outcome_detail: Some(fit(why, 300)),
        ..plan.clone()
    }
}

/// Writes the plan record just before the grant's own record, and names the plan in the grant's.
struct PlanLinked<'a> {
    inner: &'a dyn ChangeRecorder,
    plan: HicEvent,
    sha: String,
    plan_written: AtomicBool,
}

impl ChangeRecorder for PlanLinked<'_> {
    fn record(&self, mut ev: HicEvent, now_ms: u64) -> Result<(), String> {
        if ev.kind == KIND_GRANTED {
            self.inner.record(self.plan.clone(), now_ms)?;
            self.plan_written.store(true, Ordering::SeqCst);
            ev.evidence.push(plan_evidence(&self.sha));
        }
        self.inner.record(ev, now_ms)
    }
}

/// Step 2 of "Approve the plan": the member approved `id` (used up here, valid or not). The
/// envelope is granted on the plan's terms, checked again against the grants of now, with the
/// plan record written inside the grant (see the module notes).
pub fn plan_confirm(
    envelopes: &EnvelopeStore,
    id: &str,
    grants: &[GrantedRoot],
    now_ms: u64,
    rec: &dyn ChangeRecorder,
) -> Result<StoredEnvelope, String> {
    let (terms, plan) = take_plan(envelopes, id, now_ms)?;
    // The grant below does not go through the faucet link, so a plan never turns the faucet on.
    if terms.faucet {
        return Err("a plan never turns on spending: check the plan again".into());
    }
    let envelope_id = new_envelope_id();
    let linked = PlanLinked {
        inner: rec,
        plan: plan_record(&plan.goal, &plan.sha, &envelope_id),
        sha: plan.sha,
        plan_written: AtomicBool::new(false),
    };
    match envelopes.grant_with_taint(
        &envelope_id,
        &terms,
        TaintRule::Waived,
        None,
        grants,
        0,
        now_ms,
        &linked,
    ) {
        Ok(e) => Ok(e),
        Err(e) if linked.plan_written.load(Ordering::SeqCst) => {
            let note = match rec.record(plan_not_granted(&linked.plan, &e), now_ms) {
                Ok(()) => String::new(),
                Err(u) => format!("; that it was not granted could not be recorded ({u})"),
            };
            Err(format!("the plan's envelope was not granted: {e}{note}"))
        }
        Err(e) => Err(format!("the plan's envelope was not granted: {e}")),
    }
}

// ---- the app's adapters ----

struct AppRecorder<'a>(&'a tauri::AppHandle);

impl ChangeRecorder for AppRecorder<'_> {
    fn record(&self, ev: HicEvent, _now_ms: u64) -> Result<(), String> {
        crate::hic_records::record_for_app(self.0, ev).map(|_| ())
    }
}

/// A mode covers Hermes's held commands; once the member revoked Hermes's profile, a mode is
/// refused (0.6.3 AI-7 review requirement) and the engine no longer uses one for Hermes.
pub fn mode_refusal(revoked: bool) -> Result<(), String> {
    if revoked {
        return Err("You revoked Hermes's profile, so it asks you each time. Sign its profile again before you pick a mode.".into());
    }
    Ok(())
}

fn hermes_profile_not_revoked(app: &tauri::AppHandle) -> Result<(), String> {
    let profiles = super::runtime_profile::store_for_app(app)?;
    mode_refusal(super::full_autonomy::profile_revoked(&profiles, "hermes"))
}

/// **hic_mode_safe_prepare**: "Auto for safe actions" for `hours`, prepared as the default
/// envelope. Confirmed with `hic_envelope_grant_confirm`.
/// Data source: the active folder grants (`agent_grants`), read only; the envelope store names
/// the pending confirmation; Hermes's profile history (`runtime-profiles.json`, read only).
#[tauri::command]
pub async fn hic_mode_safe_prepare(
    app: tauri::AppHandle,
    hours: u32,
) -> Result<HicSafePrepared, String> {
    crate::blocking::off_main(move || {
        hermes_profile_not_revoked(&app)?;
        let now = crate::hic_records::now_ms();
        let grants = super::envelope_ipc::grants_for_app(&app, now)?;
        safe_prepare(
            &super::envelope_ipc::store_for_app(&app)?,
            &grants,
            hours,
            now,
        )
    })
    .await
}

/// **hic_mode_plan_prepare**: the member's written plan, compiled and prepared as the default
/// envelope, its id bound to the plan.
/// Data source: the plan text from the screen and the active folder grants (`agent_grants`),
/// read only.
#[tauri::command]
pub async fn hic_mode_plan_prepare(
    app: tauri::AppHandle,
    plan: String,
) -> Result<HicPlanPrepared, String> {
    crate::blocking::off_main(move || {
        hermes_profile_not_revoked(&app)?;
        let now = crate::hic_records::now_ms();
        let grants = super::envelope_ipc::grants_for_app(&app, now)?;
        let home = dirs::home_dir();
        plan_prepare(
            &super::envelope_ipc::store_for_app(&app)?,
            &plan,
            &grants,
            home.as_deref(),
            now,
        )
    })
    .await
}

/// **hic_mode_plan_confirm**: the member approved the plan; granted with the plan's record.
/// Data source: the sealed envelope store and the active folder grants of now; records to core's
/// HIC outbox.
#[tauri::command]
pub async fn hic_mode_plan_confirm(
    app: tauri::AppHandle,
    id: String,
) -> Result<StoredEnvelope, String> {
    crate::blocking::off_main(move || {
        let now = crate::hic_records::now_ms();
        let grants = match super::envelope_ipc::grants_for_app(&app, now) {
            Ok(g) => g,
            Err(e) => {
                discard(&id);
                return Err(e);
            }
        };
        let envelopes = match super::envelope_ipc::store_for_app(&app) {
            Ok(s) => s,
            Err(e) => {
                discard(&id);
                return Err(e);
            }
        };
        plan_confirm(&envelopes, &id, &grants, now, &AppRecorder(&app))
    })
    .await
}

#[cfg(test)]
#[path = "autonomy_modes_tests.rs"]
mod tests;
