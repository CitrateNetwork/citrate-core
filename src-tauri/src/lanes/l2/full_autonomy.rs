//! 0.6.3 AI-7: Full autonomy (AUTONOMY-REVIEW 3.4 to 3.6, owner decisions D1, D2, D3, D5, D6,
//! D12). The member lets chosen agent runtimes act without asking for a while, the way a
//! bypass-permissions mode works, with loud warnings and an easy off switch.
//!
//! **Only the member turns it on.** Two steps, as every HIC change: [`FullAutonomy::prepare`]
//! (the member typed [`TYPED_PHRASE`], picked the runtimes, the hours and whether messages may go
//! out as them; nothing changes) and [`FullAutonomy::confirm`] inside 120 s with the one-shot id,
//! recorded before it takes effect. The commands are registered for the main window only
//! (`permissions/l2-commands.toml`); no agent tool, node MCP tool or chat tool reaches them, so an
//! agent can neither turn it on nor extend it. Turning it on again while it is on is the only
//! renewal (D3), and needs the same two steps.
//!
//! **Inside the signed profile of each runtime.** A runtime is accepted only with a signed
//! "Auto for safe actions" profile, and the activation is bound to that exact version (number and
//! terms hash). Its envelope ([`FullAutonomy::envelope_for`]) reaches only the profile's folders
//! (`runtime_profile::profile_roots`: Codex its session worktree, goose and Hermes the signed
//! folders still inside a write grant), keeps the profile's network rule (the internet only when
//! the profile says "open") and its own still-asks list. A profile that is revoked, changed or no
//! longer verifies gives no envelope at the next ask, and the revoke and sign-off commands end
//! Full autonomy for that runtime at once with a record ([`FullAutonomy::end_runtime`]).
//!
//! **What it never does (D1, D12).** Signing, money and keys go to the SignatureCeremony and
//! changes to grants or levels to a control decision: the engine never allows those classes at
//! any level, and none is envelope-eligible. A push has no envelope class. A connector write
//! (`McpWrite`, where messages to people go) is never in the envelope in this build: prepare
//! refuses "send messages as me" ([`MESSAGES_UNAVAILABLE`], #1916), and a call naming a push, a
//! pull request or a merge asks at use as well ([`push_or_pull_request`]). Daemon and scheduled
//! runs never get it (D5): Core marks them ([`mark_unattended`]), and only ACP runtime sessions
//! and Hermes's held commands consult it.
//!
//! **Taint (D2).** Full autonomy waives the untrusted-content rule for what its envelope covers.
//!
//! **Pauses, not fails (D6).** Anything it does not cover is an ordinary card: ACP cards and the
//! Hermes sidecar's cards wait for the member with no deadline and reach the inbox and the OS
//! notification (AI-6), so the run pauses and the member is told.
//!
//! **Time (D3).** 2 hours by default, 8 at most. Held in memory only: quitting the app ends it.
//!
//! **Audit.** On, off, ended and renewed are `hic.level_changed` (approved) records with one
//! evidence reference of kind [`EVIDENCE_KIND`] (the profile records' pattern, LEAD DECISION
//! 2026-12-17). Each action it allows is a `hic.decision` `auto_within_budget` record written
//! before the action runs (H-8), naming the envelope `profile-full-...`, which "Done without
//! asking" lists.
//!
//! Data sources (Rule 7): the sealed runtime profile store
//! (`<app data>/agent/runtime-profiles.json`, read only here), the member's active write grants
//! (`agent-grants.json`, read only), this module's in-memory activation, and core's HIC outbox.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::hic::action::{ActionClass as C, ActionRequest};
use super::hic::envelope::{Envelope, TaintRule, ENVELOPE_CLASSES};
use super::hic::store::ChangeRecorder;
use super::runtime_profile::{
    offers_auto, valid_runtime_id, Commands, NetworkKind, ProfileMode, ProfileRead, ProfileStore,
    ProfileVersion, SESSION_MAX_OPS,
};
use crate::hic_records::{fit, HicEvent, HicEvidence};

/// Hours when the member does not change it (D3). The panel's default
/// (`src/agent/modes/fullAutonomy.ts` `DEFAULT_FULL_HOURS`) must equal it; a test pins both.
#[cfg_attr(not(test), allow(dead_code))]
pub const DEFAULT_HOURS: u32 = 2;
/// Why "send messages as me" cannot be ticked in this build.
pub const MESSAGES_UNAVAILABLE: &str = "Sending messages as you always asks in this build: Core cannot yet tell a message from a pull request in a connector call";
/// The most hours one activation runs (D3); renewing means turning it on again.
pub const MAX_HOURS: u32 = 8;
/// What the member types to show they read the warning (the bypass-permissions pattern).
pub const TYPED_PHRASE: &str = "turn on full autonomy";
/// Envelope ids of Full autonomy. They start with the profile prefix, so the profile source
/// counts their uses.
pub const FULL_ENVELOPE_PREFIX: &str = "profile-full-";
/// The evidence kind of the on, off and ended records.
pub const EVIDENCE_KIND: &str = "autonomy.full";
/// What always asks, said on both screens (D1, D12).
pub const ALWAYS_ASKS: [&str; 6] = [
    "Signing anything or moving SALT or other value",
    "Using or exporting your keys",
    "Changing its own permissions, folders or control level",
    "Pushing code or opening a pull request",
    "Anything outside the folders its signed profile names",
    "Sending messages as you",
];
/// How long a prepared activation can be confirmed.
pub const CONFIRM_WINDOW_MS: u64 = super::runtime_profile::CONFIRM_WINDOW_MS;
const MAX_PENDING: usize = 8;
const HOUR_MS: u64 = 3_600_000;

/// What the member asked for on the first screen.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FullAutonomyRequest {
    pub runtimes: Vec<String>,
    pub hours: u32,
    /// "Also let it send messages as me": connector writes run without asking (never a push or a
    /// pull request).
    pub messages: bool,
    /// The phrase the member typed.
    pub typed: String,
}

/// The signed profile version an activation is bound to.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BoundProfile {
    pub runtime_id: String,
    pub version: u32,
    pub terms_hash: String,
}

/// What the confirm screen shows, and its one-shot id.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FullAutonomyConfirmation {
    pub id: String,
    pub runtimes: Vec<BoundProfile>,
    pub hours: u32,
    pub messages: bool,
    /// Confirm before this time.
    pub confirm_by_ms: u64,
    /// Core's plain statement of what changes.
    pub consequences: Vec<String>,
    pub always_asks: Vec<String>,
}

/// Full autonomy as the banner, the pill and the panel show it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FullAutonomyView {
    pub on: bool,
    pub runtimes: Vec<BoundProfile>,
    pub messages: bool,
    pub started_at_ms: Option<u64>,
    pub ends_at_ms: Option<u64>,
    /// Why it (or a runtime of it) ended since the last read, newest last.
    pub ended: Vec<String>,
}

/// What turning it off returns: the view, and why the record could not be written, if it could
/// not (it is off either way).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FullAutonomyStopped {
    pub view: FullAutonomyView,
    pub record_error: Option<String>,
}

#[derive(Clone, Debug)]
struct Active {
    id: String,
    runtimes: Vec<BoundProfile>,
    messages: bool,
    started_ms: u64,
    ends_ms: u64,
}

struct Pending {
    id: String,
    profiles_file: PathBuf,
    runtimes: Vec<BoundProfile>,
    hours: u32,
    messages: bool,
    confirm_by_ms: u64,
}

/// The activation (at most one) and the prepared ones.
#[derive(Default)]
pub struct FullAutonomy {
    active: Mutex<Option<Active>>,
    pending: Mutex<Vec<Pending>>,
    ended: Mutex<Vec<String>>,
}

/// The app's one.
pub fn global() -> Arc<FullAutonomy> {
    static G: OnceLock<Arc<FullAutonomy>> = OnceLock::new();
    G.get_or_init(|| Arc::new(FullAutonomy::default())).clone()
}

fn name(runtime_id: &str) -> &str {
    match runtime_id {
        "codex" => "Codex",
        "goose" => "goose",
        "hermes" => "Hermes",
        other => other,
    }
}

fn random_id(prefix: &str) -> String {
    use rand::RngCore;
    let mut b = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut b);
    format!("{prefix}{}", hex::encode(b))
}

fn short_hash(s: &str) -> String {
    hex::encode(&Sha256::digest(s.as_bytes())[..6])
}

/// The signed "Auto for safe actions" version of `runtime_id`, or why it cannot be used.
fn bind(profiles: &ProfileStore, runtime_id: &str) -> Result<BoundProfile, String> {
    if !valid_runtime_id(runtime_id) || !offers_auto(runtime_id) {
        return Err(format!(
            "{runtime_id} cannot run with Full autonomy in this version of Citrate Core"
        ));
    }
    match profiles.current(runtime_id) {
        ProfileRead::Signed(v) if v.terms.mode == ProfileMode::AutoSafe => Ok(BoundProfile {
            runtime_id: runtime_id.to_string(),
            version: v.version,
            terms_hash: v.terms_hash.clone(),
        }),
        ProfileRead::Signed(_) | ProfileRead::None => Err(format!(
            "{} has no signed profile that lets it work without asking. Sign its profile first; Full autonomy stays inside it.",
            name(runtime_id)
        )),
        ProfileRead::Unreadable(e) => Err(format!(
            "{}'s saved profile could not be read ({e}), so Full autonomy cannot be turned on for it",
            name(runtime_id)
        )),
    }
}

fn hours_ok(hours: u32) -> Result<u64, String> {
    if hours == 0 || hours > MAX_HOURS {
        return Err(format!(
            "Full autonomy runs between 1 and {MAX_HOURS} hours"
        ));
    }
    Ok(u64::from(hours) * HOUR_MS)
}

/// The digest of an activation's terms, recorded as its evidence.
fn terms_digest(runtimes: &[BoundProfile], messages: bool, ends_ms: u64) -> String {
    let mut h = Sha256::new();
    h.update(b"citrate-core/full-autonomy/v1\n");
    for r in runtimes {
        h.update(format!("{}|{}|{}\n", r.runtime_id, r.version, r.terms_hash).as_bytes());
    }
    h.update(format!("messages={messages}|ends={ends_ms}").as_bytes());
    format!("0x{}", hex::encode(h.finalize()))
}

fn list(runtimes: &[BoundProfile]) -> String {
    runtimes
        .iter()
        .map(|r| name(&r.runtime_id).to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn event(subject: &str, reason: &str, id: &str, digest: Option<String>) -> HicEvent {
    HicEvent {
        kind: "hic.level_changed".into(),
        decision: "approved".into(),
        subject: fit(subject, 300),
        reason: fit(reason, 400),
        outcome: Some("completed".into()),
        outcome_detail: None,
        evidence: vec![HicEvidence {
            kind: EVIDENCE_KIND.into(),
            uri: fit(&format!("autonomy:full:{id}"), 300),
            digest,
        }],
    }
}

/// The record of an activation the member confirmed.
pub fn on_event(a_id: &str, runtimes: &[BoundProfile], messages: bool, ends_ms: u64) -> HicEvent {
    let profiles = runtimes
        .iter()
        .map(|r| format!("{} v{}", r.runtime_id, r.version))
        .collect::<Vec<_>>()
        .join(", ");
    event(
        &format!("full autonomy on for {}", list(runtimes)),
        &format!(
            "The member typed the confirmation and confirmed. Until {ends_ms} ms; messages as the member {}; inside signed profiles {profiles}.",
            if messages { "allowed" } else { "ask" }
        ),
        a_id,
        Some(terms_digest(runtimes, messages, ends_ms)),
    )
}

/// The record of Full autonomy ending for `runtimes` (all of it when they are all of it).
pub fn ended_event(a_id: &str, runtimes: &[BoundProfile], why: &str) -> HicEvent {
    event(
        &format!("full autonomy ended for {}", list(runtimes)),
        why,
        a_id,
        None,
    )
}

/// Whether a connector write names a push, a pull request or a merge (D12: those ask in every
/// mode). Best effort and escalate-only: a match turns an allow into an ask, never the reverse.
pub fn push_or_pull_request(req: &ActionRequest) -> bool {
    let text = format!(
        "{} {}",
        req.scope.tool.as_deref().unwrap_or_default(),
        req.summary
    )
    .to_ascii_lowercase()
    .replace(['-', ' '], "_");
    [
        "pull_request",
        "pullrequest",
        "create_pr",
        "open_pr",
        "merge",
        "push",
    ]
    .iter()
    .any(|w| text.contains(w))
}

impl FullAutonomy {
    fn active(&self) -> std::sync::MutexGuard<'_, Option<Active>> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, Vec<Pending>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn note_ended(&self, why: String) {
        let mut e = self.ended.lock().unwrap_or_else(|e| e.into_inner());
        e.push(why);
        let n = e.len();
        if n > 8 {
            e.drain(..n - 8);
        }
    }

    /// Step 1: checks what the member asked for; nothing changes. Refused unless the member typed
    /// [`TYPED_PHRASE`], the hours are 1 to [`MAX_HOURS`], and every runtime named has a signed
    /// "Auto for safe actions" profile.
    pub fn prepare(
        &self,
        profiles: &ProfileStore,
        req: &FullAutonomyRequest,
        now_ms: u64,
    ) -> Result<FullAutonomyConfirmation, String> {
        if req.typed.trim().to_ascii_lowercase() != TYPED_PHRASE {
            return Err(format!(
                "Type \"{TYPED_PHRASE}\" to show you read the warning"
            ));
        }
        hours_ok(req.hours)?;
        // Connector calls over ACP name no tool Core can check (the harness reports only a kind
        // and the agent's own title), so a pull request could not be told from a message. Until a
        // structured tool identity exists, sending as the member always asks (D1, D12).
        if req.messages {
            return Err(MESSAGES_UNAVAILABLE.into());
        }
        if req.runtimes.is_empty() {
            return Err("Pick at least one agent".into());
        }
        let mut runtimes: Vec<BoundProfile> = Vec::new();
        for rt in &req.runtimes {
            if runtimes.iter().any(|r| &r.runtime_id == rt) {
                return Err(format!("{rt} is listed twice"));
            }
            runtimes.push(bind(profiles, rt)?);
        }
        runtimes.sort_by(|a, b| a.runtime_id.cmp(&b.runtime_id));
        let id = random_id("fa-");
        let confirm_by_ms = now_ms.saturating_add(CONFIRM_WINDOW_MS);
        let consequences = vec![
            format!(
                "{} will act without asking you for {} hour{}, inside the folders each signed profile names.",
                list(&runtimes),
                req.hours,
                if req.hours == 1 { "" } else { "s" }
            ),
            "It may edit and delete files there, run the commands its profile allows, and use the internet where its profile allows it, even after it reads a web page or a file that tries to trick it.".into(),
            "Changes are not undone automatically. Git or your backups are your safety net.".into(),
            if req.messages {
                "It may also send messages as you through your connected apps. These cannot be undone.".into()
            } else {
                "Sending messages as you still asks you.".into()
            },
            "Every action is recorded before it runs and listed under Done without asking.".into(),
            "Quitting Citrate Core turns it off.".into(),
        ];
        let mut p = self.pending();
        p.retain(|x| x.confirm_by_ms > now_ms);
        if p.len() >= MAX_PENDING {
            p.remove(0);
        }
        p.push(Pending {
            id: id.clone(),
            profiles_file: profiles.file(),
            runtimes: runtimes.clone(),
            hours: req.hours,
            messages: req.messages,
            confirm_by_ms,
        });
        Ok(FullAutonomyConfirmation {
            id,
            runtimes,
            hours: req.hours,
            messages: req.messages,
            confirm_by_ms,
            consequences,
            always_asks: ALWAYS_ASKS.iter().map(|s| (*s).to_string()).collect(),
        })
    }

    /// Drop a prepared activation (Cancel). Nothing changes.
    pub fn discard(&self, id: &str) {
        self.pending().retain(|x| x.id != id);
    }

    /// Step 2: the member confirmed `id` (used up here, valid or not). Each profile is read again
    /// and must still be the version shown; the record is written first, then it is on. A record
    /// that cannot be written turns nothing on. It replaces an activation already on (renewal).
    pub fn confirm(
        &self,
        profiles: &ProfileStore,
        id: &str,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<FullAutonomyView, String> {
        let taken = {
            let mut p = self.pending();
            let at = p.iter().position(|x| x.id == id);
            at.map(|i| p.remove(i))
        };
        let Some(p) = taken else {
            return Err("this confirmation is not known or was already used; start again".into());
        };
        if now_ms >= p.confirm_by_ms || p.profiles_file != profiles.file() {
            return Err("this confirmation has expired; start again".into());
        }
        for b in &p.runtimes {
            let now_bound = bind(profiles, &b.runtime_id)?;
            if &now_bound != b {
                return Err(format!(
                    "{}'s profile changed since you reviewed this; start again",
                    name(&b.runtime_id)
                ));
            }
        }
        let ends_ms = now_ms.saturating_add(hours_ok(p.hours)?);
        let a_id = random_id("fa-");
        rec.record(on_event(&a_id, &p.runtimes, p.messages, ends_ms), now_ms)
            .map_err(|e| {
                format!(
                    "Full autonomy was not turned on because its record could not be written: {e}"
                )
            })?;
        *self.active() = Some(Active {
            id: a_id,
            runtimes: p.runtimes,
            messages: p.messages,
            started_ms: now_ms,
            ends_ms,
        });
        Ok(self.view(now_ms))
    }

    fn view(&self, now_ms: u64) -> FullAutonomyView {
        let ended = self.ended.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match self.active().as_ref().filter(|a| now_ms < a.ends_ms) {
            Some(a) => FullAutonomyView {
                on: true,
                runtimes: a.runtimes.clone(),
                messages: a.messages,
                started_at_ms: Some(a.started_ms),
                ends_at_ms: Some(a.ends_ms),
                ended,
            },
            None => FullAutonomyView {
                ended,
                ..FullAutonomyView::default()
            },
        }
    }

    /// The state now. An activation past its end, or a runtime whose profile is no longer the
    /// version it was bound to (revoked, changed, unreadable), is ended here with a record.
    pub fn status(
        &self,
        profiles: &ProfileStore,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> FullAutonomyView {
        let (expired, stale) = {
            let a = self.active();
            match a.as_ref() {
                None => (None, Vec::new()),
                Some(a) if now_ms >= a.ends_ms => (Some(a.clone()), Vec::new()),
                Some(a) => (
                    None,
                    a.runtimes
                        .iter()
                        .filter(|b| bind(profiles, &b.runtime_id).as_ref() != Ok(*b))
                        .map(|b| b.runtime_id.clone())
                        .collect(),
                ),
            }
        };
        if let Some(a) = expired {
            *self.active() = None;
            let why = "Its time ran out. Your agent asks you again before it acts.";
            let _ = rec.record(ended_event(&a.id, &a.runtimes, why), now_ms);
            self.note_ended(why.into());
        }
        for rt in stale {
            let _ = self.end_runtime(
                &rt,
                &format!(
                    "{}'s profile is no longer the one it was turned on with.",
                    name(&rt)
                ),
                now_ms,
                rec,
            );
        }
        self.view(now_ms)
    }

    /// End Full autonomy for one runtime at once (its profile was revoked or changed). Never
    /// refused for its record; the record error, if any, is returned.
    pub fn end_runtime(
        &self,
        runtime_id: &str,
        why: &str,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Option<String> {
        let (a_id, gone) = {
            let mut a = self.active();
            let act = a.as_mut()?;
            let at = act
                .runtimes
                .iter()
                .position(|b| b.runtime_id == runtime_id)?;
            let gone = act.runtimes.remove(at);
            let id = act.id.clone();
            if act.runtimes.is_empty() {
                *a = None;
            }
            (id, gone)
        };
        self.note_ended(format!(
            "Full autonomy ended for {}. {why}",
            name(runtime_id)
        ));
        rec.record(ended_event(&a_id, &[gone], why), now_ms).err()
    }

    /// Turn it off at once (the banner's Stop). Never refused for its record.
    pub fn stop(&self, now_ms: u64, rec: &dyn ChangeRecorder) -> FullAutonomyStopped {
        let gone = self.active().take();
        let record_error = gone.and_then(|a| {
            let why = "The member turned it off. Your agent asks you again before it acts.";
            self.note_ended(why.into());
            rec.record(ended_event(&a.id, &a.runtimes, why), now_ms)
                .err()
        });
        FullAutonomyStopped {
            view: self.view(now_ms),
            record_error,
        }
    }

    /// The Full autonomy envelope of one session of `v`'s runtime, or `None`: it must be on, not
    /// past its end, bound to exactly this signed version, and `roots` (the profile's folders of
    /// now) must name a folder. Classes: file writes and deletes; local git (not goose, whose git
    /// runs as a command); commands for goose when its profile allows any command in its folder
    /// (D14) and, with `sandboxed_shell` (Hermes's held commands, which run in its sandbox), when
    /// the profile allows commands (and only the profile's command set, checked at use); the
    /// internet when the profile's network is open; never connector writes. The profile's
    /// still-asks classes are taken out. Taint is waived (D2).
    pub fn envelope_for(
        &self,
        v: &ProfileVersion,
        session_id: &str,
        roots: Vec<PathBuf>,
        sandboxed_shell: bool,
        ops_used: u32,
        now_ms: u64,
    ) -> Option<Envelope> {
        let a = self.active().clone()?;
        let t = &v.terms;
        let bound = a.runtimes.iter().any(|b| {
            b.runtime_id == t.runtime_id && b.version == v.version && b.terms_hash == v.terms_hash
        });
        if now_ms >= a.ends_ms
            || !bound
            || v.revoked_at_ms.is_some()
            || t.mode != ProfileMode::AutoSafe
            || roots.is_empty()
        {
            return None;
        }
        let goose = t.runtime_id == "goose";
        let mut classes = vec![C::FsWrite, C::FsDelete];
        if !goose {
            classes.push(C::GitLocal);
        }
        let shell = (goose && t.commands == Commands::AnyInFolder)
            || (sandboxed_shell && t.commands != Commands::None);
        if shell {
            classes.push(C::ShellExec);
        }
        if t.network.kind == NetworkKind::Open {
            classes.push(C::NetEgress);
        }
        classes.retain(|c| {
            !t.still_asks.iter().any(|n| {
                ENVELOPE_CLASSES
                    .iter()
                    .any(|(name, class)| name == n && class == c)
            })
        });
        if classes.is_empty() {
            return None;
        }
        Some(Envelope {
            id: format!(
                "{FULL_ENVELOPE_PREFIX}{}-{}-{}",
                t.runtime_id,
                short_hash(&a.id),
                short_hash(session_id)
            ),
            action_classes: classes,
            scope_roots: roots,
            max_ops: SESSION_MAX_OPS,
            ops_used: ops_used.min(SESSION_MAX_OPS),
            max_wall_ms: a.ends_ms - a.started_ms,
            wall_used_ms: 0,
            expires_at_ms: a.ends_ms,
            model_spend_micro_usd: 0,
            model_spent_micro_usd: 0,
            faucet: false,
            taint: TaintRule::Waived,
        })
    }

    /// Checked before a use of Full autonomy envelope `envelope_id` is counted: the activation it
    /// came from is still on (a Stop between the engine's read and its use wins), and a connector
    /// write that names a push, a pull request or a merge asks (D12).
    pub fn check_use(
        &self,
        req: &ActionRequest,
        envelope_id: &str,
        now_ms: u64,
    ) -> Result<(), String> {
        let live = self
            .active()
            .as_ref()
            .filter(|a| now_ms < a.ends_ms)
            .is_some_and(|a| envelope_id.contains(&format!("-{}-", short_hash(&a.id))));
        if !live {
            return Err("Full autonomy is no longer on".into());
        }
        if req.effective_class() == C::McpWrite && push_or_pull_request(req) {
            return Err("a push or a pull request always asks".into());
        }
        Ok(())
    }
}

// ---- Hermes's held commands (the sidecar's shell_run) ----

/// The engine's policy source for Hermes's held commands (`hic_shell_auto_decide`): the level
/// and mode envelope from `inner` (the level and envelope stores), with Full autonomy for Hermes
/// laid over it under the same rules as the ACP source (a member's own session level, HIC-0, a
/// quarantine or an unreadable level store win). A Hermes profile the member revoked also ends
/// any mode for Hermes here: its mode envelope is not used (spec 4.6 revert).
pub struct HermesShellSource {
    pub inner: Box<dyn super::hic::engine::PolicySource>,
    pub levels: super::hic::store::LevelStore,
    /// Opens the profile store; an error ends any mode for Hermes here (fails closed).
    pub profiles: Box<dyn Fn() -> Result<ProfileStore, String> + Send + Sync>,
    pub grants:
        Box<dyn Fn(u64) -> Result<Vec<super::hic::envelope::GrantedRoot>, String> + Send + Sync>,
    pub full: Arc<FullAutonomy>,
    pub used: Mutex<std::collections::HashMap<String, u32>>,
}

/// Whether the member revoked `runtime_id`'s latest profile (an unreadable store counts as
/// revoked: a permission never widens on a read error).
pub fn profile_revoked(profiles: &ProfileStore, runtime_id: &str) -> bool {
    match profiles.history(runtime_id) {
        Ok(h) => h.last().is_some_and(|v| v.revoked_at_ms.is_some()),
        Err(_) => true,
    }
}

impl super::hic::engine::PolicySource for HermesShellSource {
    fn policy(&self, session_id: &str, now_ms: u64) -> super::hic::engine::SessionPolicy {
        use super::hic::level::{HicLevel, LevelRead};
        use super::hic::store::LevelSource;
        let mut p = self.inner.policy(session_id, now_ms);
        // D5: a scheduled daemon run (a session the sidecar opened unattended) never gets Full
        // autonomy, whatever the webview wires.
        if is_unattended(session_id) {
            return p;
        }
        let Ok(profiles) = (self.profiles)() else {
            p.envelope = None;
            return p;
        };
        if profile_revoked(&profiles, "hermes") {
            p.envelope = None;
            return p;
        }
        let (read, source, _) = self.levels.read(Some(session_id));
        let open = match (&read, source) {
            (_, LevelSource::Session) | (LevelRead::Unreadable(_), _) => false,
            (r, _) => matches!(
                r.in_force(),
                HicLevel::ApproveEach | HicLevel::Envelope | HicLevel::Sandboxed
            ),
        };
        if !open || !self.levels.enabled() || p.level != read {
            return p;
        }
        let ProfileRead::Signed(v) = profiles.current("hermes") else {
            return p;
        };
        let Ok(grants) = (self.grants)(now_ms) else {
            return p;
        };
        let Some(roots) = super::runtime_profile::profile_roots(&v, None, &grants) else {
            return p;
        };
        let full = |used| {
            self.full
                .envelope_for(&v, session_id, roots.clone(), true, used, now_ms)
        };
        if let Some(probe) = full(0) {
            let used = self
                .used
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&probe.id)
                .copied()
                .unwrap_or(0);
            if let Some(env) = full(used) {
                p.level = LevelRead::Set(HicLevel::Envelope);
                p.envelope = Some(env);
            }
        }
        p
    }

    fn consume_envelope(
        &self,
        req: &ActionRequest,
        envelope_id: &str,
        caps: &super::hic::envelope::SpendCaps,
        now_ms: u64,
    ) -> Result<u32, String> {
        if !envelope_id.starts_with(FULL_ENVELOPE_PREFIX) {
            return self.inner.consume_envelope(req, envelope_id, caps, now_ms);
        }
        self.full.check_use(req, envelope_id, now_ms)?;
        if req.effective_class() == super::hic::action::ActionClass::ShellExec {
            // Hermes's commands run under Full autonomy only where Core's sandbox holds them: the
            // engine checks it here itself, not only the sidecar.
            if !req.in_sandbox {
                return Err("a command runs under Full autonomy only in Core's sandbox".into());
            }
            // And only the commands its signed profile allows (builds, tests and local git by
            // default), read again now; a store that cannot be read allows none.
            let commands = (self.profiles)()
                .ok()
                .and_then(|p| match p.current("hermes") {
                    ProfileRead::Signed(v) => Some(v.terms.commands),
                    _ => None,
                });
            hermes_command_allowed(commands, &req.summary)?;
        }
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        let n = used.entry(envelope_id.to_string()).or_insert(0);
        let next = n
            .checked_add(req.cost.ops.max(1))
            .filter(|x| *x <= SESSION_MAX_OPS)
            .ok_or("the session used every operation Full autonomy allows")?;
        *n = next;
        Ok(SESSION_MAX_OPS - next)
    }
}

/// Whether a held Hermes command may run under Full autonomy given the profile's command rule
/// (`None`: no signed profile could be read). `summary` is the request Core built from the held
/// argv ([`super::hic::auto_decider`]); its label says whether the command is a build, a test or
/// local git ([`super::hic::auto_decider::BUILD_TEST_GIT_LABEL`]).
pub fn hermes_command_allowed(commands: Option<Commands>, summary: &str) -> Result<(), String> {
    match commands {
        Some(Commands::AnyInFolder) => Ok(()),
        Some(Commands::BuildTestGit)
            if summary.starts_with(super::hic::auto_decider::BUILD_TEST_GIT_LABEL) =>
        {
            Ok(())
        }
        Some(Commands::BuildTestGit) => Err(
            "Hermes's signed profile allows builds, tests and local git; this command asks".into(),
        ),
        _ => Err("Hermes's signed profile allows no command without asking".into()),
    }
}

/// The sessions the sidecar opened for scheduled daemon runs (`hermes_session_open_unattended`).
/// Kept for the life of the app: an id is never reused, and a marked id only ever asks more.
fn unattended() -> std::sync::MutexGuard<'static, std::collections::HashSet<String>> {
    static U: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    U.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Marks `session_id` as a daemon run's: Full autonomy never covers it (D5).
pub fn mark_unattended(session_id: &str) {
    unattended().insert(session_id.to_string());
}

/// Whether `session_id` is a daemon run's.
pub fn is_unattended(session_id: &str) -> bool {
    unattended().contains(session_id)
}

// ---- the app's adapters ----

struct AppRecorder(tauri::AppHandle);

impl ChangeRecorder for AppRecorder {
    fn record(&self, ev: HicEvent, _now_ms: u64) -> Result<(), String> {
        crate::hic_records::record_for_app(&self.0, ev).map(|_| ())
    }
}

/// Ends Full autonomy for `runtime_id` after its profile was revoked or signed again (called by
/// the runtime profile commands). Returns the record error, if any.
pub fn end_for_profile_change(
    app: &tauri::AppHandle,
    runtime_id: &str,
    why: &str,
) -> Option<String> {
    global().end_runtime(
        runtime_id,
        why,
        crate::hic_records::now_ms(),
        &AppRecorder(app.clone()),
    )
}

/// **full_autonomy_status**: whether Full autonomy is on, for which agents, until when; ends it
/// when its time ran out or a bound profile changed.
/// Data source: the in-memory activation and the sealed runtime profile store (read only); ends
/// are recorded in core's HIC outbox.
#[tauri::command]
pub async fn full_autonomy_status(app: tauri::AppHandle) -> Result<FullAutonomyView, String> {
    crate::blocking::off_main(move || {
        let profiles = super::runtime_profile::store_for_app(&app)?;
        Ok(global().status(
            &profiles,
            crate::hic_records::now_ms(),
            &AppRecorder(app.clone()),
        ))
    })
    .await
}

/// **full_autonomy_prepare**: checks the member's request (typed phrase, hours, agents with a
/// signed profile); what changes and a one-shot id valid for 120 s. Nothing changes.
/// Data source: the sealed runtime profile store (read only).
#[tauri::command]
pub async fn full_autonomy_prepare(
    app: tauri::AppHandle,
    request: FullAutonomyRequest,
) -> Result<FullAutonomyConfirmation, String> {
    crate::blocking::off_main(move || {
        let profiles = super::runtime_profile::store_for_app(&app)?;
        global().prepare(&profiles, &request, crate::hic_records::now_ms())
    })
    .await
}

/// **full_autonomy_confirm**: the member's confirmation; the profiles are read again, the record
/// written, then it is on.
/// Data source: the sealed runtime profile store; records to core's HIC outbox.
#[tauri::command]
pub async fn full_autonomy_confirm(
    app: tauri::AppHandle,
    id: String,
) -> Result<FullAutonomyView, String> {
    crate::blocking::off_main(move || {
        let profiles = super::runtime_profile::store_for_app(&app)?;
        global().confirm(
            &profiles,
            &id,
            crate::hic_records::now_ms(),
            &AppRecorder(app.clone()),
        )
    })
    .await
}

/// **full_autonomy_discard**: the member pressed Cancel; the prepared activation is dropped.
/// Data source: the in-memory list of prepared activations.
#[tauri::command]
pub async fn full_autonomy_discard(id: String) -> Result<(), String> {
    crate::blocking::off_main(move || {
        global().discard(&id);
        Ok(())
    })
    .await
}

/// **full_autonomy_stop**: off at once (the banner's and the panel's Stop). Never refused.
/// Data source: the in-memory activation; records to core's HIC outbox.
#[tauri::command]
pub async fn full_autonomy_stop(app: tauri::AppHandle) -> Result<FullAutonomyStopped, String> {
    crate::blocking::off_main(move || {
        Ok(global().stop(crate::hic_records::now_ms(), &AppRecorder(app.clone())))
    })
    .await
}

#[cfg(test)]
#[path = "full_autonomy_tests.rs"]
mod tests;
