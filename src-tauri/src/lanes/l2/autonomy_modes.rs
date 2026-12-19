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
//! 0.6.4 (owner: fewer prompts, ADR-2026-12-18-fewer-prompts), with the engine's rules unchanged:
//! - Setup confirms HIC-2 with "Auto for safe actions" over one folder, the workspace
//!   ([`safe_terms_in`]).
//! - "Auto for safe actions" renews while the member uses Core ([`safe_renew`]) instead of
//!   silently ending; it still ends after its hours with no use, on Revoke, and when its folder
//!   loses its write grant.
//! - "Allow for this session" on an ACP card grants that one session the same terms in its own
//!   folder ([`session_allow_prepare`]), and HIC-2 for that session when it ran below it.
//! - Owner decisions A1 and C1 (2026-12-18, ADR-2026-12-19-agent-runs-ordinary-commands): both
//!   grant under the safe-commands rule (`TaintRule::SafeCommands`): a command Core read and
//!   checked runs outside Core's sandbox until the session reads untrusted content. Hermes's
//!   command card offers "Allow for this session" too ([`hic_hermes_session_allow_prepare`]).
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
    discard, grant_prepare_plan, grant_prepare_safe, grant_prepare_safe_session, take_plan,
    HicEnvelopeConfirmation, PlanBinding,
};
use super::hic::envelope::{
    validate_terms, EnvelopeTerms, GrantedRoot, TaintRule, ENVELOPE_CLASSES,
};
use super::hic::envelope_store::{
    new_envelope_id, EnvelopeStore, StoredEnvelope, StoredTaint, KIND_GRANTED,
};
use super::hic::level::HicLevel;
use super::hic::store::{valid_session_id, ChangeRecorder, HicLevelConfirmation, LevelStore};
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

/// [`safe_terms`] over one folder only (0.6.4: the setup default grants the workspace, not every
/// write grant). `None` is every write grant. The folder must be a full, clean path inside a
/// folder the member granted for writing.
pub fn safe_terms_in(
    grants: &[GrantedRoot],
    only: Option<&str>,
    hours: u32,
    now_ms: u64,
) -> Result<EnvelopeTerms, String> {
    let mut t = safe_terms(grants, hours, now_ms)?;
    if let Some(f) = only {
        let p = Path::new(f);
        let clean = p.is_absolute()
            && p.components().all(|c| {
                matches!(
                    c,
                    Component::RootDir | Component::Prefix(_) | Component::Normal(_)
                )
            });
        if !clean {
            return Err(format!("{f} is not a full folder path"));
        }
        if !grants.iter().any(|g| g.write && p.starts_with(&g.root)) {
            return Err(format!(
                "{f} is not inside a folder you granted for writing"
            ));
        }
        t.scope_roots = vec![f.to_string()];
    }
    Ok(t)
}

/// Whether `e` is the default envelope of "Auto for safe actions" as [`safe_prepare_in`] grants
/// it: no session, exactly [`SAFE_CLASSES`], the safe-commands rule (0.6.4) or the local-undoable
/// rule with commands only in the sandbox (granted before 0.6.4), [`MODE_MAX_OPS`], no spend and
/// no faucet. Only such an envelope is renewed.
pub fn is_safe_mode(e: &StoredEnvelope) -> bool {
    e.session_id.is_none()
        && matches!(
            e.taint,
            StoredTaint::LocalUndoable | StoredTaint::SafeCommands
        )
        && !e.faucet
        && e.model_spend_micro_usd == 0
        && e.max_ops == MODE_MAX_OPS
        && e.action_classes.len() == SAFE_CLASSES.len()
        && SAFE_CLASSES
            .iter()
            .all(|c| e.action_classes.iter().any(|x| x == c))
}

/// 0.6.4: "Auto for safe actions" renews while the member uses Core. The live default envelope,
/// when it is the safe mode's ([`is_safe_mode`]) and less than half its hours are left, is granted
/// again from `now_ms` for the same hours on the same folders and classes, checked against the
/// write grants of now; it replaces the old one in one recorded grant. Nothing happens when the
/// default level is not HIC-2, when the envelope ended or was revoked (an ended mode is shown as
/// ended, never revived), or for a plan's, a card's or a session's envelope. A refused renewal
/// (a folder lost its grant) leaves the envelope in force as it was, to end at its time.
pub fn safe_renew(
    envelopes: &EnvelopeStore,
    grants: &[GrantedRoot],
    default_level: HicLevel,
    now_ms: u64,
    rec: &dyn ChangeRecorder,
) -> Result<Option<StoredEnvelope>, String> {
    if default_level != HicLevel::Envelope {
        return Ok(None);
    }
    let live = envelopes.list(now_ms)?;
    let Some(cur) = live.iter().find(|e| e.session_id.is_none()) else {
        return Ok(None);
    };
    if !is_safe_mode(cur) || cur.expires_at_ms.saturating_sub(now_ms) > cur.max_wall_ms / 2 {
        return Ok(None);
    }
    let terms = EnvelopeTerms {
        action_classes: cur.action_classes.clone(),
        scope_roots: cur.scope_roots.clone(),
        max_ops: MODE_MAX_OPS,
        max_wall_ms: cur.max_wall_ms,
        expires_at_ms: now_ms.saturating_add(cur.max_wall_ms),
        model_spend_micro_usd: 0,
        faucet: false,
    };
    // The rule it was granted with, kept: a renewal never widens what the member confirmed (one
    // granted before 0.6.4 keeps commands in the sandbox until the member picks the mode again).
    envelopes
        .grant_with_taint(
            &new_envelope_id(),
            &terms,
            cur.taint.rule(),
            None,
            grants,
            0,
            now_ms,
            rec,
        )
        .map(Some)
}

/// Hours "Allow for this session" lasts at most; the session usually ends first.
pub const SESSION_ALLOW_HOURS: u32 = 8;

/// What the ACP card's "Allow for this session" prepared: the session's envelope (and HIC-2 for
/// that session when it ran below it). The webview confirms the envelope, then the level.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HicSessionAllowPrepared {
    pub session_id: String,
    pub folders: Vec<String>,
    pub hours: u32,
    pub confirmation: HicEnvelopeConfirmation,
    pub level: Option<HicLevelConfirmation>,
}

/// Step 1 of "Allow for this session" (0.6.4): [`SAFE_CLASSES`] in the session's own folder for
/// [`SESSION_ALLOW_HOURS`], under the safe mode's untrusted-content rule, as that session's
/// envelope; plus HIC-2 for the session when it runs below it. Refused when Core knows no folder
/// for the session, when the folder is not inside a write grant, or for a quarantined session.
/// Nothing is granted until the member's card confirms both ids.
pub fn session_allow_prepare(
    envelopes: &EnvelopeStore,
    levels: &LevelStore,
    grants: &[GrantedRoot],
    session_id: &str,
    workdir: Option<&Path>,
    now_ms: u64,
) -> Result<HicSessionAllowPrepared, String> {
    if !valid_session_id(session_id) {
        return Err("not a valid session id".into());
    }
    let Some(w) = workdir else {
        return Err("Core knows no folder for this session, so its actions keep asking you".into());
    };
    let folder = w.to_string_lossy().into_owned();
    let terms = safe_terms_in(grants, Some(&folder), SESSION_ALLOW_HOURS, now_ms)?;
    // Only a session that asks before each step (HIC-1, also no answer or an unreadable store) is
    // raised to HIC-2. HIC-2 and HIC-3 keep their level; HIC-0 and a stopped session are refused.
    let level = match levels.read(Some(session_id)).0.in_force() {
        HicLevel::Envelope | HicLevel::Sandboxed => None,
        HicLevel::Observe => {
            return Err("this session only observes (HIC-0), so nothing would run; change its level in Agent settings first".into())
        }
        HicLevel::Quarantined => {
            return Err("this session is stopped; release it before you allow anything".into())
        }
        HicLevel::ApproveEach => Some(
            levels
                .lower_prepare(session_id, HicLevel::Envelope.as_str(), now_ms)
                .map_err(|e| e.to_string())?,
        ),
    };
    let confirmation = grant_prepare_safe_session(envelopes, &terms, session_id, grants, now_ms)?;
    Ok(HicSessionAllowPrepared {
        session_id: session_id.to_string(),
        folders: terms.scope_roots,
        hours: SESSION_ALLOW_HOURS,
        confirmation,
        level,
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
/// envelope. Nothing is granted. The command calls [`safe_prepare_in`] (0.6.4: optional folder);
/// this every-write-grant form stays for the tests that pin it.
#[cfg(test)]
pub fn safe_prepare(
    envelopes: &EnvelopeStore,
    grants: &[GrantedRoot],
    hours: u32,
    now_ms: u64,
) -> Result<HicSafePrepared, String> {
    safe_prepare_in(envelopes, grants, None, hours, now_ms)
}

/// [`safe_prepare`] over one folder (`None`: every write grant), the setup default's form.
pub fn safe_prepare_in(
    envelopes: &EnvelopeStore,
    grants: &[GrantedRoot],
    only: Option<&str>,
    hours: u32,
    now_ms: u64,
) -> Result<HicSafePrepared, String> {
    let terms = safe_terms_in(grants, only, hours, now_ms)?;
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
/// envelope, over every write grant or (0.6.4, the setup default) only `folder`. Confirmed with
/// `hic_envelope_grant_confirm`.
/// Data source: the active folder grants (`agent_grants`), read only; the envelope store names
/// the pending confirmation; Hermes's profile history (`runtime-profiles.json`, read only).
#[tauri::command]
pub async fn hic_mode_safe_prepare(
    app: tauri::AppHandle,
    hours: u32,
    folder: Option<String>,
) -> Result<HicSafePrepared, String> {
    crate::blocking::off_main(move || {
        hermes_profile_not_revoked(&app)?;
        let now = crate::hic_records::now_ms();
        let grants = super::envelope_ipc::grants_for_app(&app, now)?;
        safe_prepare_in(
            &super::envelope_ipc::store_for_app(&app)?,
            &grants,
            folder.as_deref(),
            hours,
            now,
        )
    })
    .await
}

/// **hic_mode_safe_renew**: 0.6.4, called while the member uses Core (a chat turn, the mode
/// panel). Renews "Auto for safe actions" past half its hours ([`safe_renew`]); `None` when
/// nothing was due. Never turns a mode on, and never revives one that ended or was revoked.
/// Data source: the setup answer (`<app data>/agent/hic-levels.json`), the sealed envelope store,
/// the active folder grants of now; records to core's HIC outbox.
#[tauri::command]
pub async fn hic_mode_safe_renew(app: tauri::AppHandle) -> Result<Option<StoredEnvelope>, String> {
    crate::blocking::off_main(move || {
        let now = crate::hic_records::now_ms();
        let levels = LevelStore::for_app(&app)?;
        let default_level = levels.read(None).0.in_force();
        if default_level != HicLevel::Envelope {
            return Ok(None);
        }
        // A revoked Hermes profile ends every mode for Hermes; do not extend one then.
        if hermes_profile_not_revoked(&app).is_err() {
            return Ok(None);
        }
        let grants = super::envelope_ipc::grants_for_app(&app, now)?;
        safe_renew(
            &super::envelope_ipc::store_for_app(&app)?,
            &grants,
            default_level,
            now,
            &AppRecorder(&app),
        )
    })
    .await
}

/// **hic_session_allow_prepare**: 0.6.4, "Allow for this session" on the open ACP card `card_id`.
/// Core finds the card's session and that session's folder itself; the webview sends no folder
/// and no terms. Confirmed with `hic_envelope_grant_confirm`, then `hic_level_lower_confirm` when
/// a level change was prepared. Refused for a card that is not open or that a signature decides.
/// Data source: the open ACP cards (`acp_permission::cards`), the session's working folder (the
/// runtime's worktree table), the level store, the active folder grants and the envelope store.
#[tauri::command]
pub async fn hic_session_allow_prepare(
    app: tauri::AppHandle,
    card_id: String,
) -> Result<HicSessionAllowPrepared, String> {
    crate::blocking::off_main(move || {
        let now = crate::hic_records::now_ms();
        let session = crate::lanes::l1::acp_permission::cards()
            .control_session_of(&card_id, now)
            .ok_or("this card is no longer open, or a signature decides it")?;
        let workdir = crate::hermes::agent_runtime::session_workdir(&session)
            .and_then(|w| std::fs::canonicalize(w).ok());
        let grants = super::envelope_ipc::grants_for_app(&app, now)?;
        session_allow_prepare(
            &super::envelope_ipc::store_for_app(&app)?,
            &LevelStore::for_app(&app)?,
            &grants,
            &session,
            workdir.as_deref(),
            now,
        )
    })
    .await
}

/// 0.6.4 (owner A1): the folder of the command `id` Hermes holds, from the sidecar's own list
/// (`pending`): the held command must be there exactly once, a well-formed `shell_run` hold, with a
/// clean absolute folder. That folder is the one "Allow for this session" on Hermes's card covers.
pub fn held_folder(pending: &serde_json::Value, id: &str) -> Result<PathBuf, String> {
    let list = pending
        .as_array()
        .ok_or("Hermes's waiting commands could not be read")?;
    let mut held = list
        .iter()
        .filter(|p| p.get("id").and_then(|v| v.as_str()) == Some(id));
    let item = match (held.next(), held.next()) {
        (Some(item), None) => item,
        _ => return Err("that command is no longer waiting, so nothing was allowed".into()),
    };
    if item.get("tool").and_then(|t| t.as_str()) != Some("shell_run") {
        return Err("only a waiting command can be allowed for its session".into());
    }
    let cwd = item
        .get("cwd")
        .and_then(|c| c.as_str())
        .ok_or("the waiting command names no folder")?;
    let p = PathBuf::from(cwd);
    let clean = p.is_absolute()
        && p.components().all(|c| {
            matches!(
                c,
                Component::RootDir | Component::Prefix(_) | Component::Normal(_)
            )
        });
    if !clean {
        return Err("the waiting command's folder is not a full folder path".into());
    }
    Ok(p)
}

/// [`held_folder`] where it really is (links resolved), as the ACP path takes a session's
/// folder, so a link inside a granted folder that points elsewhere is judged where it points.
pub fn held_folder_real(pending: &serde_json::Value, id: &str) -> Result<PathBuf, String> {
    let p = held_folder(pending, id)?;
    std::fs::canonicalize(&p).map_err(|_| "the waiting command's folder could not be found".into())
}

/// **hic_hermes_session_allow_prepare**: 0.6.4 (owner A1), "Allow for this session" on Hermes's
/// card for the held command `id` in Hermes session `session_id`. Core reads the hold from the
/// sidecar itself and takes its folder; the webview sends no folder and no terms. Confirmed with
/// `hic_envelope_grant_confirm`, then `hic_level_lower_confirm` when a level change was prepared.
/// Data source: the sidecar's `GET /sessions/:id/shell/pending` (read by core), the level store,
/// the active folder grants and the envelope store.
#[tauri::command]
pub async fn hic_hermes_session_allow_prepare(
    app: tauri::AppHandle,
    session_id: String,
    id: String,
) -> Result<HicSessionAllowPrepared, String> {
    crate::blocking::off_main(move || {
        crate::hermes::shell::valid_approval_id(&id)?;
        hermes_profile_not_revoked(&app)?;
        let m = crate::hermes::manager(&app)?;
        let pending = crate::hermes::shell::shell_pending(m, &session_id)?;
        let folder = held_folder_real(&pending, &id)?;
        let now = crate::hic_records::now_ms();
        let grants = super::envelope_ipc::grants_for_app(&app, now)?;
        session_allow_prepare(
            &super::envelope_ipc::store_for_app(&app)?,
            &LevelStore::for_app(&app)?,
            &grants,
            &session_id,
            Some(&folder),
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
