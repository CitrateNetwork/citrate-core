//! The per-session HIC level store and the setup default (L2-WP04; L2 section 3.2;
//! ADR-2026-11-27 decisions 5 and 6).
//!
//! **Data source (Rule 7):** `<app data>/agent/hic-levels.json`, owner-only (`0600` in a `0700`
//! folder), beside `agent-grants.json` and inside the agent's default-deny list (Citrate Core's
//! app data, `agent_grants.rs:5-7`), so an agent can never read or change its own level. Only the
//! section 3.2 commands write it ([`super::ipc`]).
//!
//! **Fail closed (H-9, H-10).** A missing file means no setup answer: every session runs at
//! HIC-1 until the member answers. A file that cannot be read or does not parse means every
//! session runs at HIC-1 and the view says so; nothing is written over it except by a change
//! that only adds control (raising a session's control, the kill switch), which first keeps the
//! damaged file beside it as `hic-levels.json.corrupt-<ms>`. A 0.5.x install has no file, so an
//! upgrade starts every session at HIC-1; the 0.5.x setting files (`terminal-settings.json`,
//! `agent-grants.json`) are read by their own modules and never touched here.
//!
//! **Transitions** follow [`transition`], never the level number. [`LevelStore::raise_control`]
//! applies only the instant moves and refuses the rest. Every other move (and the setup answer)
//! goes through [`LevelStore::lower_prepare`] then [`LevelStore::lower_confirm`] (or the default
//! pair): a one-shot id valid for [`CONFIRM_WINDOW_SECS`], the pattern of `agent_grants.rs`
//! `full_access_prepare`/`full_access_confirm`. A confirmed change is written, then recorded as
//! `hic.level_changed`; a record that cannot be written puts the old file back and refuses the
//! change. Adding control is never refused for a record: it is applied and the record error is
//! reported. `X` (quarantined) is set only by [`LevelStore::stop_all`].
//!
//! **Rollback flag** `CITRATE_HIC_LEVELS` (default on). Off, the store is not consulted and every
//! session runs at HIC-1 (the 0.5.x behavior), except that a quarantined session stays
//! quarantined (turning the flag off never widens anything). Keyless (Rule 3).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use super::engine::{PolicySource, SessionPolicy};
use super::envelope::SpendCaps;
use super::level::{transition, HicLevel, LevelError, LevelRead, Transition};
use super::record;
use crate::hic_records::{HicEvent, HicOutbox};

/// The store's file inside `<app data>/agent`.
pub const LEVELS_FILE: &str = "hic-levels.json";
/// The document format version.
pub const LEVELS_VERSION: u32 = 1;
/// How long a prepared confirmation may be confirmed (the folder-grant window).
pub const CONFIRM_WINDOW_SECS: u64 = crate::agent_grants::CONFIRM_WINDOW_SECS;
/// The rollback flag (default on).
pub const FLAG: &str = "CITRATE_HIC_LEVELS";
/// The level setup preselects. 0.6.4 (owner, ADR-2026-12-18-fewer-prompts): HIC-2 with "Auto
/// for safe actions" over the workspace folder, one tap to tighten. It was HIC-3 (owner L2-Q1),
/// which needs Core's sandbox and so behaved as HIC-1 on macOS and Linux. A preselect is never an
/// answer: until the member confirms, every session runs at HIC-1 (H-10).
pub const SETUP_PRESELECT: HicLevel = HicLevel::Envelope;
/// At most this many sessions are kept. Past it an entry is dropped only when its session loses
/// no control by falling back to the setup default (HIC-1 with no answer); see
/// [`LevelStore::evict`]. When no entry may be dropped the change is refused.
pub const MAX_SESSIONS: usize = 4096;
const MAX_SESSION_ID: usize = 128;
/// At most this many prepared confirmations are held for one store (one per target, across
/// session ids); past it the oldest is dropped, and confirming it is refused (start again).
pub const MAX_PENDING: usize = 64;
const STOP_ALL_REASON: &str = "the member stopped every agent session (stop all)";

/// One stored level.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LevelEntry {
    pub level: HicLevel,
    pub changed_at_ms: u64,
    /// Why Core quarantined the session (`X` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The stored document.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LevelDoc {
    pub version: u32,
    /// The member's setup answer; `None` until answered.
    pub default: Option<LevelEntry>,
    pub sessions: BTreeMap<String, LevelEntry>,
}

impl Default for LevelDoc {
    fn default() -> Self {
        LevelDoc {
            version: LEVELS_VERSION,
            default: None,
            sessions: BTreeMap::new(),
        }
    }
}

/// Why a store operation was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// The request itself is refused (unknown or `X` level, wrong command for the move, ...).
    Refused(String),
    /// The saved file cannot be read; every session runs at HIC-1.
    Unreadable(String),
    /// The disk refused the write.
    Io(String),
    /// The change could not be recorded, so it was put back.
    Record(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Refused(s) | StoreError::Unreadable(s) | StoreError::Io(s) => {
                f.write_str(s)
            }
            StoreError::Record(s) => {
                write!(
                    f,
                    "the change could not be recorded, so it was not made: {s}"
                )
            }
        }
    }
}

/// Why the stored document could not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
enum LoadError {
    /// The file was read but is not a valid document (H-9: set aside by a change that only adds
    /// control).
    Damaged(String),
    /// The file could not be read; it is left where it is.
    Unreadable(String),
}

/// Where a level change is recorded (core's HIC outbox in the app).
pub trait ChangeRecorder {
    fn record(&self, ev: HicEvent, now_ms: u64) -> Result<(), String>;
}

impl ChangeRecorder for HicOutbox {
    fn record(&self, ev: HicEvent, now_ms: u64) -> Result<(), String> {
        self.append(ev, now_ms).map(|_| ())
    }
}

/// Where a level comes from (`HicLevelView.source`).
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LevelSource {
    Setup,
    Session,
    Fallback,
}

/// What a level change is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Session(String),
    Default,
}

impl Target {
    fn session_id(&self) -> Option<&str> {
        match self {
            Target::Session(s) => Some(s),
            Target::Default => None,
        }
    }
    fn subject(&self) -> &str {
        self.session_id().unwrap_or("default (setup answer)")
    }
}

/// A prepared change the member must confirm (`HicLevelConfirmation`, frozen).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HicLevelConfirmation {
    pub id: String,
    pub from: HicLevel,
    pub to: HicLevel,
    pub expires_at_ms: u64,
    pub consequences: Vec<String>,
}

/// A change that was applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelChange {
    pub target: Target,
    pub from: HicLevel,
    pub to: HicLevel,
    /// Set when the change holds but its record could not be written (adding control only).
    pub record_error: Option<String>,
}

/// What the kill switch did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StopAll {
    /// Each session marked X, with the level it had before.
    pub quarantined: Vec<(String, HicLevel)>,
    /// The withdrawn setup answer, when it was set to anything but HIC-1 (sessions without a
    /// level of their own now run at HIC-1).
    pub default_withdrawn: Option<HicLevel>,
    pub store_error: Option<String>,
    pub record_error: Option<String>,
}

#[derive(Clone, Debug)]
struct Pending {
    id: String,
    file: PathBuf,
    target: Target,
    from: HicLevel,
    to: HicLevel,
    confirm_by_ms: u64,
}

/// Prepared confirmations, at most one per store and target. A newer prepare replaces an older.
fn pending() -> &'static Mutex<Vec<Pending>> {
    static P: OnceLock<Mutex<Vec<Pending>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(Vec::new()))
}

/// One writer at a time (load, change, save, record).
fn write_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

/// The flag's value: on unless set to an off word.
pub fn flag_on(v: Option<&str>) -> bool {
    !matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

/// A session id the store accepts: 1 to 128 of `A-Z a-z 0-9 . _ : -`.
pub fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SESSION_ID
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'-'))
}

fn check_doc(doc: &LevelDoc) -> Result<(), String> {
    if doc.version != LEVELS_VERSION {
        return Err(format!("unknown version {}", doc.version));
    }
    if doc.default.as_ref().is_some_and(|d| !d.level.is_settable()) {
        return Err("the setup answer cannot be X".into());
    }
    if doc.sessions.len() > MAX_SESSIONS {
        return Err(format!(
            "more than {MAX_SESSIONS} sessions have a level of their own"
        ));
    }
    if doc.sessions.keys().any(|k| !valid_session_id(k)) {
        return Err("a session id is malformed".into());
    }
    Ok(())
}

/// The quarantines a damaged file still shows (core #1007): setting the file aside must never
/// lift one. Only a well-formed `X` entry under a valid session id is kept; everything else in a
/// damaged file is dropped (H-9: a read error never widens a permission).
fn recover_quarantined(bytes: &[u8]) -> BTreeMap<String, LevelEntry> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return BTreeMap::new();
    };
    let Some(sessions) = v.get("sessions").and_then(|s| s.as_object()) else {
        return BTreeMap::new();
    };
    sessions
        .iter()
        .filter(|(id, _)| valid_session_id(id))
        .filter_map(|(id, e)| {
            let e: LevelEntry = serde_json::from_value(e.clone()).ok()?;
            (e.level == HicLevel::Quarantined).then(|| (id.clone(), e))
        })
        .take(MAX_SESSIONS)
        .collect()
}

fn parse_level(s: &str) -> Result<HicLevel, StoreError> {
    HicLevel::parse_setter(s).map_err(|e| {
        StoreError::Refused(match e {
            LevelError::NotSettable => {
                "HIC-X (quarantined) is a state Core detects; it is never a choice".into()
            }
            LevelError::Unknown => format!("{s:?} is not an HIC level (0, 1, 2 or 3)"),
        })
    })
}

/// What HIC-3 does not cover on Windows in this version (L2-WP11b, lead decision for 0.6.0): a
/// capability-less AppContainer has no null device, so git runs in Core only, and the per-command
/// runner is off there.
pub const WINDOWS_HIC3_NOTES: &[&str] = &[
    "On Windows in this version, git and tools that need the null device do not run inside the sandbox. Git runs in Core only, and such a tool stops with a message that says so.",
    "On Windows in this version, the commands Hermes runs on this computer (shell_run) are not sandboxed.",
];

/// The platform notes for HIC-3: [`WINDOWS_HIC3_NOTES`] on Windows, none elsewhere.
pub fn sandboxed_platform_notes(windows: bool) -> &'static [&'static str] {
    if windows {
        WINDOWS_HIC3_NOTES
    } else {
        &[]
    }
}

fn consequences(target: &Target, from: HicLevel, to: HicLevel) -> Vec<String> {
    let mut out = Vec::new();
    if *target == Target::Default {
        out.push(format!(
            "Every agent session without a level of its own runs at HIC-{}, including sessions running now.",
            to.as_str()
        ));
    }
    if from == HicLevel::Quarantined {
        out.push(
            "This session was quarantined. Releasing it lets the agent work again.".to_string(),
        );
    }
    match to {
        HicLevel::Observe => {
            out.push("The agent may read; it proposes and changes nothing.".into())
        }
        HicLevel::ApproveEach => out
            .push("The agent may propose actions. Each one still waits for your approval.".into()),
        HicLevel::Envelope => {
            out.push("Work inside an envelope you grant runs without asking you each time.".into());
            out.push("Until you grant an envelope, every action still asks you.".into());
            out.push("Anything outside the envelope, or after the agent read untrusted content, asks you.".into());
        }
        HicLevel::Sandboxed => {
            out.push(
                "The agent works without asking inside the sandbox and this session's worktree."
                    .into(),
            );
            out.push("Nothing leaves the worktree (push, deploy, send, sign, writes elsewhere) until you review it.".into());
            out.push(
                "If Core cannot enforce the sandbox, the session runs at HIC-1 and says so.".into(),
            );
            out.extend(
                sandboxed_platform_notes(cfg!(windows))
                    .iter()
                    .map(|n| n.to_string()),
            );
        }
        HicLevel::Quarantined => {}
    }
    out.push(
        "Chain transactions and key operations are always signed by you in the signature ceremony."
            .into(),
    );
    out.push(format!(
        "This confirmation expires in {CONFIRM_WINDOW_SECS} seconds."
    ));
    out
}

fn confirmation_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// How the store puts bytes on disk: the owner-only atomic write in the app.
pub(crate) type WriteFn = fn(&Path, &[u8]) -> std::io::Result<()>;

/// The owner-only atomic write (`atomic_file::stage_secret` then `commit_staged`).
fn atomic_write(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let staged = crate::atomic_file::stage_secret(file, bytes)?;
    crate::atomic_file::commit_staged(&staged, file)
}

/// The member's level store.
#[derive(Clone, Debug)]
pub struct LevelStore {
    dir: PathBuf,
    enabled: bool,
    write: WriteFn,
}

impl LevelStore {
    /// A store in `dir` (the app's `<app data>/agent`), flag on.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        LevelStore {
            dir: dir.into(),
            enabled: true,
            write: atomic_write,
        }
    }

    /// The same store writing through `write` (tests drive disk failures with it).
    #[cfg(test)]
    pub(crate) fn with_write(mut self, write: WriteFn) -> Self {
        self.write = write;
        self
    }

    /// The same store with the rollback flag set to `on`.
    pub fn with_flag(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// The production store: `<app data>/agent`, flag from the environment.
    pub fn for_app<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<Self, String> {
        use tauri::Manager;
        let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
        Ok(LevelStore::new(data.join("agent"))
            .with_flag(flag_on(std::env::var(FLAG).ok().as_deref())))
    }

    /// Whether the rollback flag is on.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn file(&self) -> PathBuf {
        self.dir.join(LEVELS_FILE)
    }

    /// The stored document. Missing = empty (no setup answer). Unreadable or invalid = an error.
    pub fn load(&self) -> Result<LevelDoc, String> {
        self.load_detail().map_err(|e| match e {
            LoadError::Damaged(s) | LoadError::Unreadable(s) => s,
        })
    }

    /// [`Self::load`], telling a damaged file (read, but not valid) from one that could not be
    /// read at all (a transient I/O error, a permission, a folder in its place). Only a damaged
    /// file is ever set aside; an unreadable one is left where it is.
    fn load_detail(&self) -> Result<LevelDoc, LoadError> {
        match std::fs::read(self.file()) {
            Ok(bytes) => {
                let doc: LevelDoc = serde_json::from_slice(&bytes).map_err(|_| {
                    LoadError::Damaged(
                        "the saved HIC levels are not valid, so every session runs at HIC-1"
                            .to_string(),
                    )
                })?;
                check_doc(&doc).map_err(|e| {
                    LoadError::Damaged(format!(
                        "the saved HIC levels are not valid ({e}), so every session runs at HIC-1"
                    ))
                })?;
                Ok(doc)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(LevelDoc::default()),
            Err(_) => Err(LoadError::Unreadable(
                "the saved HIC levels could not be read, so every session runs at HIC-1".into(),
            )),
        }
    }

    /// The level for a session (`None`: the setup default) and where it comes from. Taken under
    /// the writer lock, so a read never sees a change that is still being recorded (and may yet
    /// be put back).
    pub fn read(&self, session: Option<&str>) -> (LevelRead, LevelSource, Option<u64>) {
        let _w = write_lock().lock().unwrap_or_else(|e| e.into_inner());
        self.read_held(session)
    }

    /// [`Self::read`] for a caller that already holds the writer lock.
    fn read_held(&self, session: Option<&str>) -> (LevelRead, LevelSource, Option<u64>) {
        let doc = match self.load() {
            Ok(d) => d,
            Err(e) => return (LevelRead::Unreadable(e), LevelSource::Fallback, None),
        };
        let entry = session.and_then(|s| doc.sessions.get(s));
        if !self.enabled {
            // Off: 0.5.x behavior (HIC-1), but a quarantine is never lifted by the flag.
            return match entry {
                Some(e) if e.level == HicLevel::Quarantined => (
                    LevelRead::Set(HicLevel::Quarantined),
                    LevelSource::Session,
                    Some(e.changed_at_ms),
                ),
                _ => (LevelRead::NoAnswer, LevelSource::Fallback, None),
            };
        }
        if let Some(e) = entry {
            return (
                LevelRead::Set(e.level),
                LevelSource::Session,
                Some(e.changed_at_ms),
            );
        }
        match &doc.default {
            Some(d) => (
                LevelRead::Set(d.level),
                LevelSource::Setup,
                Some(d.changed_at_ms),
            ),
            None => (LevelRead::NoAnswer, LevelSource::Fallback, None),
        }
    }

    /// The level in force for `target`; the caller holds the writer lock.
    fn in_force(&self, target: &Target) -> HicLevel {
        self.read_held(target.session_id()).0.in_force()
    }

    fn save(&self, doc: &LevelDoc) -> Result<(), StoreError> {
        check_doc(doc).map_err(StoreError::Refused)?;
        let bytes = serde_json::to_vec_pretty(doc).map_err(|e| StoreError::Io(e.to_string()))?;
        self.write_raw(&bytes)
    }

    fn write_raw(&self, bytes: &[u8]) -> Result<(), StoreError> {
        (self.write)(&self.file(), bytes)
            .map_err(|_| StoreError::Io("cannot write the HIC levels".into()))
    }

    fn raw(&self) -> Result<Option<Vec<u8>>, StoreError> {
        match std::fs::read(self.file()) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(StoreError::Io("cannot read the HIC levels".into())),
        }
    }

    fn put_back(&self, raw: Option<Vec<u8>>) -> Result<(), StoreError> {
        match raw {
            Some(bytes) => self.write_raw(&bytes),
            None => match std::fs::remove_file(self.file()) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(_) => Err(StoreError::Io("cannot put the HIC levels back".into())),
            },
        }
    }

    /// The document to change: the stored one, or (only for a change that adds control) a fresh
    /// one after keeping a damaged file beside it.
    /// A file that could not be read (as opposed to one that is damaged) is never set aside: it
    /// may hold quarantined sessions and the setup answer, and the next read may succeed.
    fn doc_for_change(&self, adds_control_only: bool, now_ms: u64) -> Result<LevelDoc, StoreError> {
        match self.load_detail() {
            Ok(d) => Ok(d),
            Err(LoadError::Unreadable(e)) => Err(StoreError::Unreadable(format!(
                "{e}. Nothing was changed; try again."
            ))),
            Err(LoadError::Damaged(e)) if !adds_control_only => Err(StoreError::Unreadable(format!(
                "{e}. Pick HIC-1 or HIC-0 for a session (or stop all) to start a fresh file, then choose again."
            ))),
            Err(LoadError::Damaged(_)) => {
                let recovered = std::fs::read(self.file())
                    .map(|b| recover_quarantined(&b))
                    .unwrap_or_default();
                let kept = self.dir.join(format!("{LEVELS_FILE}.corrupt-{now_ms}"));
                std::fs::rename(self.file(), kept)
                    .map_err(|_| StoreError::Io("cannot set the damaged HIC levels aside".into()))?;
                Ok(LevelDoc {
                    sessions: recovered,
                    ..LevelDoc::default()
                })
            }
        }
    }

    fn refuse_if_off(&self) -> Result<(), StoreError> {
        if self.enabled {
            Ok(())
        } else {
            Err(StoreError::Refused(format!(
                "HIC levels are off on this device ({FLAG}); every session runs at HIC-1"
            )))
        }
    }

    fn set_entry(doc: &mut LevelDoc, target: &Target, level: HicLevel, now_ms: u64) {
        let entry = LevelEntry {
            level,
            changed_at_ms: now_ms,
            reason: None,
        };
        match target {
            Target::Default => doc.default = Some(entry),
            Target::Session(s) => {
                doc.sessions.insert(s.clone(), entry);
                Self::evict(doc, s);
            }
        }
    }

    /// Past [`MAX_SESSIONS`], drop entries whose session would lose no control by falling back
    /// to the setup default (HIC-1 with no answer): first an entry equal to the fallback (nothing
    /// changes for it), then the oldest entry for which the fall back is an instant move (it only
    /// adds control). Any other entry is kept, like a quarantined one: dropping it would give its
    /// session more authority (HIC-0 or HIC-1 under an HIC-3 default) or move it between HIC-2
    /// and HIC-3, without the member's confirmation. With only kept entries left the save is
    /// refused (`check_doc`).
    fn evict(doc: &mut LevelDoc, keep: &str) {
        let fallback = doc
            .default
            .as_ref()
            .map_or(HicLevel::ApproveEach, |d| d.level);
        while doc.sessions.len() > MAX_SESSIONS {
            let oldest = doc
                .sessions
                .iter()
                .filter(|(k, _)| *k != keep)
                .filter_map(|(k, e)| match transition(e.level, fallback) {
                    Transition::Unchanged => Some((0u8, e.changed_at_ms, k)),
                    Transition::Instant => Some((1u8, e.changed_at_ms, k)),
                    Transition::NeedsConfirmation | Transition::Refused => None,
                })
                .min()
                .map(|(_, _, k)| k.clone());
            match oldest {
                Some(k) => doc.sessions.remove(&k),
                None => break,
            };
        }
    }

    /// Add control to a session at once: only the instant moves (to HIC-0 from 1, 2 or 3; to
    /// HIC-1 from 2 or 3). Never refused for a record; a record error is reported in the change.
    pub fn raise_control(
        &self,
        session: &str,
        level: &str,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<LevelChange, StoreError> {
        let to = parse_level(level)?;
        if !valid_session_id(session) {
            return Err(StoreError::Refused("the session id is malformed".into()));
        }
        self.refuse_if_off()?;
        let target = Target::Session(session.to_string());
        let _w = write_lock().lock().unwrap_or_else(|e| e.into_inner());
        let damaged = self.load().is_err();
        let from = self.in_force(&target);
        match transition(from, to) {
            Transition::Instant => {}
            Transition::Unchanged if !damaged => {
                return Ok(LevelChange {
                    target,
                    from,
                    to,
                    record_error: None,
                })
            }
            Transition::Unchanged => {}
            Transition::NeedsConfirmation => {
                return Err(StoreError::Refused(format!(
                    "HIC-{} to HIC-{} gives the agent more authority; it needs your confirmation",
                    from.as_str(),
                    to.as_str()
                )))
            }
            Transition::Refused => {
                return Err(StoreError::Refused("HIC-X is never a choice".into()))
            }
        }
        let mut doc = self.doc_for_change(true, now_ms)?;
        Self::set_entry(&mut doc, &target, to, now_ms);
        self.save(&doc)?;
        let record_error = rec
            .record(
                record::level_changed_event(target.subject(), from, to, "member"),
                now_ms,
            )
            .err();
        Ok(LevelChange {
            target,
            from,
            to,
            record_error,
        })
    }

    fn prepare(
        &self,
        target: Target,
        to: HicLevel,
        now_ms: u64,
    ) -> Result<HicLevelConfirmation, StoreError> {
        self.refuse_if_off()?;
        let _w = write_lock().lock().unwrap_or_else(|e| e.into_inner());
        self.doc_for_change(false, now_ms)?;
        let from = self.in_force(&target);
        match (transition(from, to), &target) {
            (Transition::Refused, _) => {
                return Err(StoreError::Refused("HIC-X is never a choice".into()))
            }
            (Transition::NeedsConfirmation, _) | (_, Target::Default) => {}
            (Transition::Unchanged, Target::Session(_)) => {
                return Err(StoreError::Refused(format!(
                    "the session is already at HIC-{}",
                    to.as_str()
                )))
            }
            (Transition::Instant, Target::Session(_)) => {
                return Err(StoreError::Refused(
                    "this adds control; it applies at once without a confirmation".into(),
                ))
            }
        }
        let target_for_text = target.clone();
        let id = confirmation_id();
        let confirm_by_ms = now_ms.saturating_add(CONFIRM_WINDOW_SECS * 1000);
        let file = self.file();
        let mut p = pending().lock().unwrap_or_else(|e| e.into_inner());
        p.retain(|x| !(x.file == file && x.target == target));
        while p.iter().filter(|x| x.file == file).count() >= MAX_PENDING {
            match p.iter().position(|x| x.file == file) {
                Some(i) => p.remove(i),
                None => break,
            };
        }
        p.push(Pending {
            id: id.clone(),
            file,
            target,
            from,
            to,
            confirm_by_ms,
        });
        Ok(HicLevelConfirmation {
            id,
            from,
            to,
            expires_at_ms: confirm_by_ms,
            consequences: consequences(&target_for_text, from, to),
        })
    }

    fn confirm(
        &self,
        id: &str,
        default: bool,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<LevelChange, StoreError> {
        self.refuse_if_off()?;
        // The writer lock is taken before the confirmation is consumed, so stop all cannot
        // clear the pending list between the two and have this confirmation survive it.
        let _w = write_lock().lock().unwrap_or_else(|e| e.into_inner());
        let file = self.file();
        let p = {
            let mut list = pending().lock().unwrap_or_else(|e| e.into_inner());
            let at = list.iter().position(|x| {
                x.id == id && x.file == file && (x.target == Target::Default) == default
            });
            at.map(|i| list.remove(i))
        };
        let p = p.ok_or_else(|| {
            StoreError::Refused("this confirmation is not the current one; start again".into())
        })?;
        if now_ms >= p.confirm_by_ms {
            return Err(StoreError::Refused(
                "the confirmation timed out; start again".into(),
            ));
        }
        let mut doc = self.doc_for_change(false, now_ms)?;
        if self.in_force(&p.target) != p.from {
            return Err(StoreError::Refused(
                "the level changed since this confirmation was prepared; start again".into(),
            ));
        }
        let raw = self.raw()?;
        Self::set_entry(&mut doc, &p.target, p.to, now_ms);
        // H-8: in force only once recorded. A save can fail after the new file is in place (the
        // folder sync after the rename), so every failed save puts the old file back too.
        if let Err(e) = self.save(&doc) {
            return Err(match self.put_back(raw) {
                Ok(()) => e,
                Err(b) => StoreError::Io(format!("{e}; {b}")),
            });
        }
        if let Err(e) = rec.record(
            record::level_changed_event(p.target.subject(), p.from, p.to, "member"),
            now_ms,
        ) {
            self.put_back(raw)?;
            return Err(StoreError::Record(e));
        }
        Ok(LevelChange {
            target: p.target,
            from: p.from,
            to: p.to,
            record_error: None,
        })
    }

    /// Step 1 of every session move that is not instant (including any release from X): what
    /// changes, and a one-shot id valid for [`CONFIRM_WINDOW_SECS`].
    pub fn lower_prepare(
        &self,
        session: &str,
        level: &str,
        now_ms: u64,
    ) -> Result<HicLevelConfirmation, StoreError> {
        let to = parse_level(level)?;
        if !valid_session_id(session) {
            return Err(StoreError::Refused("the session id is malformed".into()));
        }
        self.prepare(Target::Session(session.to_string()), to, now_ms)
    }

    /// Step 2: the member confirmed `id`. Written, then recorded; a failed record puts it back.
    pub fn lower_confirm(
        &self,
        id: &str,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<LevelChange, StoreError> {
        self.confirm(id, false, now_ms, rec)
    }

    /// Step 1 of the setup answer (always confirmed, whatever the level).
    pub fn default_set_prepare(
        &self,
        level: &str,
        now_ms: u64,
    ) -> Result<HicLevelConfirmation, StoreError> {
        let to = parse_level(level)?;
        self.prepare(Target::Default, to, now_ms)
    }

    /// Step 2 of the setup answer.
    pub fn default_set_confirm(
        &self,
        id: &str,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<LevelChange, StoreError> {
        self.confirm(id, true, now_ms, rec)
    }

    /// Core detected that a session's sandbox did not hold (L2-WP09): the session becomes X at
    /// once, with the reason. It adds control only, so it is never refused for the rollback flag
    /// and a damaged file is set aside like a raise. Returns the record error when the change
    /// held but its record did not (the session stays quarantined either way).
    pub fn quarantine(
        &self,
        session: &str,
        reason: &str,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<Option<String>, StoreError> {
        if !valid_session_id(session) {
            return Err(StoreError::Refused("the session id is malformed".into()));
        }
        let _w = write_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut doc = self.doc_for_change(true, now_ms)?;
        doc.sessions.insert(
            session.to_string(),
            LevelEntry {
                level: HicLevel::Quarantined,
                changed_at_ms: now_ms,
                reason: Some(crate::hic_records::fit(reason, 400)),
            },
        );
        Self::evict(&mut doc, session);
        pending()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|x| !(x.file == self.file() && x.target == Target::Session(session.into())));
        self.save(&doc)?;
        Ok(rec
            .record(record::quarantine_event(session, reason), now_ms)
            .err())
    }

    /// The kill switch: every known session, and every running session in `live` (the ones the
    /// caller just stopped, which may have no level of their own), becomes X, and the setup answer
    /// is withdrawn, so a new session runs at HIC-1 until the member answers again. A malformed id
    /// in `live` is skipped. Unconditional: never refused (a store or record failure is reported;
    /// the caller stops every agent process before this runs). When the marks cannot be saved, it
    /// reports the error and claims nothing.
    pub fn stop_all(&self, now_ms: u64, rec: &dyn ChangeRecorder, live: &[String]) -> StopAll {
        let _w = write_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut out = StopAll {
            quarantined: Vec::new(),
            default_withdrawn: None,
            store_error: None,
            record_error: None,
        };
        let mut doc = match self.doc_for_change(true, now_ms) {
            Ok(d) => d,
            Err(e) => {
                out.store_error = Some(e.to_string());
                return out;
            }
        };
        // A running session with no entry was at the inherited setup answer (HIC-1 without one).
        let inherited = doc
            .default
            .as_ref()
            .map_or(HicLevel::ApproveEach, |d| d.level);
        for id in live.iter().filter(|id| valid_session_id(id)) {
            doc.sessions.entry(id.clone()).or_insert(LevelEntry {
                level: inherited,
                changed_at_ms: now_ms,
                reason: None,
            });
        }
        for (id, e) in doc.sessions.iter_mut() {
            let before = e.level;
            *e = LevelEntry {
                level: HicLevel::Quarantined,
                changed_at_ms: now_ms,
                reason: Some(STOP_ALL_REASON.into()),
            };
            out.quarantined.push((id.clone(), before));
        }
        out.default_withdrawn = doc
            .default
            .take()
            .map(|d| d.level)
            .filter(|l| *l != HicLevel::ApproveEach);
        pending()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|x| x.file != self.file());
        if let Err(e) = self.save(&doc) {
            // Nothing was marked: report the error and claim no quarantine (no events, no count,
            // no record). The caller has already stopped every agent process.
            out.quarantined.clear();
            out.default_withdrawn = None;
            out.store_error = Some(e.to_string());
            return out;
        }
        let ev = record::quarantine_event(
            "every session (stop all)",
            &format!(
                "{STOP_ALL_REASON}; {} sessions quarantined",
                out.quarantined.len()
            ),
        );
        out.record_error = rec.record(ev, now_ms).err();
        out
    }
}

impl PolicySource for LevelStore {
    fn policy(&self, session_id: &str, _now_ms: u64) -> SessionPolicy {
        SessionPolicy {
            level: self.read(Some(session_id)).0,
            envelope: None,
            worktree: None,
            caps: SpendCaps::default(),
        }
    }

    /// The level store alone holds no envelope ([`super::envelope_store::HicPolicy`] does).
    fn consume_envelope(
        &self,
        _: &super::action::ActionRequest,
        _: &str,
        _: &SpendCaps,
        _: u64,
    ) -> Result<u32, String> {
        Err("no envelope store".into())
    }
}

/// Every pending confirmation for this store (tests and diagnostics).
#[cfg(test)]
pub(crate) fn pending_count(file: &std::path::Path) -> usize {
    pending()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|p| p.file == file)
        .count()
}
