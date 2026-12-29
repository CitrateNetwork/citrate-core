//! The HIC-2 envelope store (L2-WP05 part 2; L2 section 3.2 `hic_envelope_*`).
//!
//! **Data source (Rule 7):** `<app data>/agent/hic-envelopes.json`, owner-only (`0600` in a
//! `0700` folder), beside `hic-levels.json` and inside the agent's default-deny list. The document
//! is sealed with an HMAC-SHA256 under a 32-byte key kept in the OS keyring (account
//! [`MAC_ACCOUNT`]), the pattern of the escalation ledger (`escalation.rs` `SealedLedger`). Only
//! Core writes it.
//!
//! **Fail closed.** A file that cannot be read, is not sealed, or whose seal does not verify (an
//! edit made outside the app, a key that is gone) holds NO envelope: every effect asks (HIC-1).
//! **Freshness:** the document seals a generation that every write increments and then commits to
//! the keyring ([`GEN_ACCOUNT`]); a file whose generation is not the committed one (an older
//! sealed file put back, which would bring a revoked envelope or a spent budget back) holds NO
//! envelope either.
//! A keyring that cannot be read gives a store with no key: nothing is in force and every write
//! is refused. A grant made over a damaged file first keeps it aside as
//! `hic-envelopes.json.corrupt-<ms>`.
//!
//! **How a session gets its envelope.** An envelope is either for one session (`sessionId`) or
//! the member's default (`sessionId: null`, the one the setup answer "HIC-2" creates, Q-1 terms
//! pending owner sign-off). [`EnvelopeStore::envelope_for`] gives a session its own live envelope,
//! else the default. At most one live envelope per session and one default: a new grant replaces
//! the old one (named in the grant's record). A grant is two-phase: saved as pending (never in
//! force), recorded, then made live, so a crash never leaves an unrecorded envelope in force.
//!
//! **Write-ahead use.** Before the engine returns `Allow{Envelope}` it calls
//! [`EnvelopeStore::consume`] (through `PolicySource::consume_envelope`): under one lock, the
//! envelope is re-read, it must still be the one in force for the session, its coverage is
//! re-checked, the operations, wall time and model spend are added and the sealed file written,
//! then `hic.envelope_used` is recorded. Only then does the effect run; an effect that later fails
//! still counts. A write or record that fails uses nothing and the request asks. Exhaustion means
//! the envelope covers nothing more, so the engine asks (HIC-1). [`HicPolicy`] is the engine's
//! `PolicySource`: the level from the level store, the envelope from here. Revoking removes the
//! envelope at once and is never refused for a record (it only adds control).
//!
//! The record kinds `hic.envelope_granted`, `hic.envelope_revoked` (`approved`) and
//! `hic.envelope_used` (`auto_within_budget`) are accepted by the sidecar (citrate-agent-runtime
//! #117) and by core's outbox validator (L0-WP01t); a grant or a use whose record cannot be
//! written is still refused, so the store fails closed. Keyless (Rule 3): the key seals a file, it
//! signs nothing.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::action::ActionRequest;
use super::engine::{PolicySource, SessionPolicy};
use super::envelope::{
    validate_terms, Envelope, EnvelopeTerms, GrantedRoot, SpendCaps, TaintRule, ENVELOPE_CLASSES,
};
use super::store::{valid_session_id, ChangeRecorder, LevelStore};
use crate::ai::AiKeyring;
use crate::hic_records::{fit, HicEvent};

/// The store's file inside `<app data>/agent`.
pub const ENVELOPES_FILE: &str = "hic-envelopes.json";
/// Keyring account for the seal key (hex of 32 random bytes).
pub const MAC_ACCOUNT: &str = "hic-envelopes-mac-v1";
/// Keyring account for the generation of the last saved document (decimal). The document seals
/// its generation, so an older sealed file put back (a backup, a copy) does not verify.
pub const GEN_ACCOUNT: &str = "hic-envelopes-gen-v1";
const SEALED_VERSION: u32 = 1;
const DOC_VERSION: u32 = 2;
/// At most this many envelopes are kept (expired ones are dropped on every write).
pub const MAX_ENVELOPES: usize = 256;
pub const KIND_GRANTED: &str = "hic.envelope_granted";
pub const KIND_REVOKED: &str = "hic.envelope_revoked";
pub const KIND_USED: &str = "hic.envelope_used";

/// One envelope as stored, and as `hic_envelope_list` shows it (`HicEnvelopeView`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredEnvelope {
    pub id: String,
    /// `None`: the member's default envelope, for every session without its own.
    pub session_id: Option<String>,
    pub action_classes: Vec<String>,
    pub scope_roots: Vec<String>,
    pub max_ops: u32,
    pub ops_used: u32,
    pub max_wall_ms: u64,
    pub wall_used_ms: u64,
    pub expires_at_ms: u64,
    pub model_spend_micro_usd: u64,
    pub model_spent_micro_usd: u64,
    pub faucet: bool,
    pub granted_at_ms: u64,
    /// Saved but not yet recorded (the first phase of a grant): never in force, never listed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
    /// The envelope's untrusted-content rule (owner D2, 0.6.3 #1889), sealed with it. Absent (an
    /// envelope saved before this field, or one the member granted on the envelope card) is the
    /// strict rule: after untrusted content every effect asks.
    #[serde(default, skip_serializing_if = "StoredTaint::is_strict")]
    pub taint: StoredTaint,
}

/// [`TaintRule`] as stored (`hic-envelopes.json`, inside the seal).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StoredTaint {
    #[default]
    Strict,
    LocalUndoable,
    LocalUndoableShellUnsandboxed,
    /// 0.6.4 (owner A1): [`TaintRule::SafeCommands`].
    SafeCommands,
    Waived,
}

impl StoredTaint {
    fn is_strict(&self) -> bool {
        *self == StoredTaint::Strict
    }

    pub fn of(t: TaintRule) -> Self {
        match t {
            TaintRule::Strict => StoredTaint::Strict,
            TaintRule::LocalUndoable {
                shell_unsandboxed: false,
            } => StoredTaint::LocalUndoable,
            TaintRule::LocalUndoable {
                shell_unsandboxed: true,
            } => StoredTaint::LocalUndoableShellUnsandboxed,
            TaintRule::SafeCommands => StoredTaint::SafeCommands,
            TaintRule::Waived => StoredTaint::Waived,
        }
    }

    pub fn rule(self) -> TaintRule {
        match self {
            StoredTaint::Strict => TaintRule::Strict,
            StoredTaint::LocalUndoable => TaintRule::LocalUndoable {
                shell_unsandboxed: false,
            },
            StoredTaint::LocalUndoableShellUnsandboxed => TaintRule::LocalUndoable {
                shell_unsandboxed: true,
            },
            StoredTaint::SafeCommands => TaintRule::SafeCommands,
            StoredTaint::Waived => TaintRule::Waived,
        }
    }

    /// The rule in the grant's record.
    pub fn words(self) -> &'static str {
        match self {
            StoredTaint::Strict => "after untrusted content every effect asks",
            StoredTaint::LocalUndoable => {
                "after untrusted content local undoable effects run, commands only in the sandbox"
            }
            StoredTaint::LocalUndoableShellUnsandboxed => {
                "after untrusted content local undoable effects and commands run"
            }
            StoredTaint::SafeCommands => {
                "commands Core read and checked run outside the sandbox; after untrusted content local undoable effects run, commands only in the sandbox"
            }
            StoredTaint::Waived => "untrusted content does not change what it covers",
        }
    }
}

impl StoredEnvelope {
    fn from_envelope(e: &Envelope, session: Option<&str>, now_ms: u64) -> Self {
        let name = |c| {
            ENVELOPE_CLASSES
                .iter()
                .find(|(_, x)| *x == c)
                .map(|(n, _)| *n)
        };
        StoredEnvelope {
            id: e.id.clone(),
            session_id: session.map(str::to_string),
            action_classes: e
                .action_classes
                .iter()
                .filter_map(|c| name(*c))
                .map(String::from)
                .collect(),
            scope_roots: e
                .scope_roots
                .iter()
                .map(|r| r.to_string_lossy().into_owned())
                .collect(),
            max_ops: e.max_ops,
            ops_used: e.ops_used,
            max_wall_ms: e.max_wall_ms,
            wall_used_ms: e.wall_used_ms,
            expires_at_ms: e.expires_at_ms,
            model_spend_micro_usd: e.model_spend_micro_usd,
            model_spent_micro_usd: e.model_spent_micro_usd,
            faucet: e.faucet,
            granted_at_ms: now_ms,
            pending: false,
            taint: StoredTaint::of(e.taint),
        }
    }

    /// The engine's view. `None` for a class name this build does not know.
    pub fn to_envelope(&self) -> Option<Envelope> {
        let mut classes = Vec::new();
        for n in &self.action_classes {
            classes.push(ENVELOPE_CLASSES.iter().find(|(x, _)| x == n)?.1);
        }
        Some(Envelope {
            id: self.id.clone(),
            action_classes: classes,
            scope_roots: self.scope_roots.iter().map(PathBuf::from).collect(),
            max_ops: self.max_ops,
            ops_used: self.ops_used,
            max_wall_ms: self.max_wall_ms,
            wall_used_ms: self.wall_used_ms,
            expires_at_ms: self.expires_at_ms,
            model_spend_micro_usd: self.model_spend_micro_usd,
            model_spent_micro_usd: self.model_spent_micro_usd,
            faucet: self.faucet,
            taint: self.taint.rule(),
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct EnvelopeDoc {
    version: u32,
    /// Equal to the keyring's [`GEN_ACCOUNT`] value, or the document is not the latest.
    generation: u64,
    envelopes: Vec<StoredEnvelope>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sealed {
    v: u32,
    doc: String,
    mac: String,
}

type Mac = hmac::Hmac<sha2::Sha256>;

fn mac(key: &[u8], body: &str) -> Option<Mac> {
    use hmac::Mac as _;
    let mut m = <Mac as hmac::Mac>::new_from_slice(key).ok()?;
    m.update(body.as_bytes());
    Some(m)
}

fn check_doc(doc: &EnvelopeDoc) -> Result<(), String> {
    if doc.version != DOC_VERSION || doc.envelopes.len() > MAX_ENVELOPES {
        return Err("unknown version or too many envelopes".into());
    }
    for (i, e) in doc.envelopes.iter().enumerate() {
        let ok = e.to_envelope().is_some()
            && e.session_id.as_deref().is_none_or(valid_session_id)
            && e.ops_used <= e.max_ops
            && e.wall_used_ms <= e.max_wall_ms
            && e.model_spent_micro_usd <= e.model_spend_micro_usd
            && doc.envelopes[..i].iter().all(|o| o.id != e.id);
        if !ok {
            return Err(format!("envelope {:?} is not valid", e.id));
        }
    }
    Ok(())
}

/// One writer at a time: load, change, save, record.
fn write_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub(crate) type WriteFn = fn(&Path, &[u8]) -> std::io::Result<()>;

fn atomic_write(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let staged = crate::atomic_file::stage_secret(file, bytes)?;
    crate::atomic_file::commit_staged(&staged, file)
}

fn new_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut b);
    format!("env-{}", hex::encode(b))
}

/// A fresh envelope id, for [`EnvelopeStore::grant_as`].
pub fn new_envelope_id() -> String {
    new_id()
}

/// The shape [`new_id`] makes: `env-` and 24 lowercase hex digits.
fn valid_envelope_id(id: &str) -> bool {
    id.strip_prefix("env-").is_some_and(|h| {
        h.len() == 24
            && h.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn event(kind: &str, decision: &str, subject: String, reason: String, done: bool) -> HicEvent {
    HicEvent {
        kind: kind.to_string(),
        decision: decision.to_string(),
        subject: fit(&subject, 300),
        reason: fit(&reason, 400),
        outcome: done.then(|| "completed".to_string()),
        outcome_detail: None,
        evidence: Vec::new(),
    }
}

fn whose(e: &StoredEnvelope) -> String {
    match &e.session_id {
        Some(s) => format!("envelope {} for session {s}", e.id),
        None => format!("envelope {} for every session (default)", e.id),
    }
}

fn revoked_event(e: &StoredEnvelope, why: &str) -> HicEvent {
    event(KIND_REVOKED, "approved", whose(e), why.to_string(), true)
}

/// The sealed envelope store.
#[derive(Clone)]
pub struct EnvelopeStore {
    dir: PathBuf,
    key: Option<Arc<Zeroizing<Vec<u8>>>>,
    keyring: Arc<dyn AiKeyring>,
    write: WriteFn,
}

impl EnvelopeStore {
    /// A store in `dir` (`<app data>/agent`) with its seal key from `keyring`, made on first use
    /// under the store lock (two first opens agree on one key). A keyring that cannot be read or
    /// written gives a store with no key (fails closed).
    pub fn open(dir: impl Into<PathBuf>, keyring: Arc<dyn AiKeyring>) -> Self {
        let _w = write_lock();
        let key = match keyring.get(MAC_ACCOUNT) {
            Ok(Some(h)) => {
                let h = Zeroizing::new(h);
                let k = Zeroizing::new(hex::decode(h.trim()).unwrap_or_default());
                (k.len() == 32).then_some(k)
            }
            Ok(None) => {
                let k = Zeroizing::new(rand::random::<[u8; 32]>().to_vec());
                let h = Zeroizing::new(hex::encode(k.as_slice()));
                keyring.set(MAC_ACCOUNT, &h).ok().map(|()| k)
            }
            Err(_) => None,
        };
        EnvelopeStore {
            dir: dir.into(),
            key: key.map(Arc::new),
            keyring,
            write: atomic_write,
        }
    }

    /// The same store writing through `write` (tests drive disk failures with it).
    #[cfg(test)]
    pub(crate) fn with_write(mut self, write: WriteFn) -> Self {
        self.write = write;
        self
    }

    pub fn file(&self) -> PathBuf {
        self.dir.join(ENVELOPES_FILE)
    }

    fn raw(&self) -> Result<Option<Vec<u8>>, String> {
        match std::fs::read(self.file()) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err("the HIC envelopes could not be read, so none is in force".into()),
        }
    }

    /// The generation last committed to the keyring (0 before the first write).
    fn committed(&self) -> Result<u64, String> {
        let down = || "the OS keyring is unavailable, so no envelope is in force".to_string();
        match self.keyring.get(GEN_ACCOUNT).map_err(|_| down())? {
            None => Ok(0),
            Some(g) => g
                .trim()
                .parse()
                .map_err(|_| "the HIC envelopes generation is damaged".to_string()),
        }
    }

    /// The stored document. Missing = no envelope. Anything else that does not verify, or whose
    /// generation is not the committed one (an older file put back), is an error.
    fn load(&self) -> Result<EnvelopeDoc, String> {
        use hmac::Mac as _;
        let key = self
            .key
            .as_ref()
            .ok_or("the OS keyring is unavailable, so no envelope is in force")?;
        let committed = self.committed()?;
        let Some(bytes) = self.raw()? else {
            return Ok(EnvelopeDoc {
                version: DOC_VERSION,
                generation: committed,
                envelopes: Vec::new(),
            });
        };
        let bad = || "the saved HIC envelopes do not verify, so none is in force".to_string();
        let sealed: Sealed = serde_json::from_slice(&bytes).map_err(|_| bad())?;
        let tag = hex::decode(&sealed.mac).map_err(|_| bad())?;
        let m = mac(key, &sealed.doc).ok_or_else(bad)?;
        if sealed.v != SEALED_VERSION || m.verify_slice(&tag).is_err() {
            return Err(bad());
        }
        let doc: EnvelopeDoc = serde_json::from_str(&sealed.doc).map_err(|_| bad())?;
        check_doc(&doc).map_err(|e| format!("{} ({e})", bad()))?;
        if doc.generation != committed {
            return Err(format!("{} (not the latest saved state)", bad()));
        }
        Ok(doc)
    }

    /// Seal `doc` under the next generation, write it, then commit that generation to the
    /// keyring. A crash or keyring failure between the two leaves a file that fails closed.
    fn save(&self, doc: &EnvelopeDoc) -> Result<(), String> {
        use hmac::Mac as _;
        let key = self.key.as_ref().ok_or("the OS keyring is unavailable")?;
        let next = self
            .committed()?
            .checked_add(1)
            .ok_or("the HIC envelopes generation is exhausted")?;
        let doc = EnvelopeDoc {
            generation: next,
            ..doc.clone()
        };
        check_doc(&doc)?;
        let body = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
        let tag = mac(key, &body).ok_or("seal")?.finalize().into_bytes();
        let sealed = serde_json::to_vec(&Sealed {
            v: SEALED_VERSION,
            doc: body,
            mac: hex::encode(tag),
        })
        .map_err(|e| e.to_string())?;
        (self.write)(&self.file(), &sealed)
            .map_err(|_| "cannot write the HIC envelopes".to_string())?;
        self.keyring
            .set(GEN_ACCOUNT, &next.to_string())
            .map_err(|_| {
                "cannot commit the HIC envelopes to the OS keyring, so none is in force".into()
            })
    }

    /// Put the state before a change back: `Some(doc)` is saved again (under a new generation),
    /// `None` (there was no valid file) removes the file.
    fn put_back(&self, before: Option<&EnvelopeDoc>) -> Result<(), String> {
        match before {
            Some(doc) => self.save(doc),
            None => match std::fs::remove_file(self.file()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err("cannot put the HIC envelopes back".into())
                }
                _ => Ok(()),
            },
        }
    }

    /// Every live envelope (unexpired and committed), or why none can be shown.
    pub fn list(&self, now_ms: u64) -> Result<Vec<StoredEnvelope>, String> {
        let _w = write_lock();
        Ok(self
            .load()?
            .envelopes
            .into_iter()
            .filter(|e| in_force(e, now_ms))
            .collect())
    }

    /// The envelope in force for `session_id`: its own live one, else the live default. `None`
    /// when there is none or the store does not verify.
    pub fn envelope_for(&self, session_id: &str, now_ms: u64) -> Option<Envelope> {
        let live = self.list(now_ms).ok()?;
        pick(&live, session_id)?.to_envelope()
    }

    /// The envelope granted for `session_id` itself, never the default (0.6.4: "Allow for this
    /// session" on an ACP card). `None` when there is none or the store does not verify.
    pub fn own_envelope_for(&self, session_id: &str, now_ms: u64) -> Option<Envelope> {
        let live = self.list(now_ms).ok()?;
        live.iter()
            .find(|e| e.session_id.as_deref() == Some(session_id))?
            .to_envelope()
    }

    /// 0.6.4 (owner C1, 2026-12-18): the envelope in force for an ACP session that works in
    /// `workdir` (canonical): its own envelope, else the live default when `workdir` lies inside
    /// one of the default's folders ("Auto for safe actions" over the workspace covers an agent
    /// session started there). A session with no known folder, or one outside the default's
    /// folders, gets only its own. `None` when there is none or the store does not verify.
    pub fn envelope_for_workdir(
        &self,
        session_id: &str,
        workdir: Option<&Path>,
        now_ms: u64,
    ) -> Option<Envelope> {
        let live = self.list(now_ms).ok()?;
        if let Some(own) = live
            .iter()
            .find(|e| e.session_id.as_deref() == Some(session_id))
        {
            return own.to_envelope();
        }
        let w = workdir?;
        let def = live.iter().find(|e| e.session_id.is_none())?;
        def.scope_roots
            .iter()
            .any(|r| super::action::is_inside(Path::new(r), w, false))
            .then(|| def.to_envelope())
            .flatten()
    }

    /// Grant an envelope on terms the member confirmed. The terms are checked against the active
    /// folder grants and the escalation cap (`validate_terms`). It replaces the session's (or the
    /// default) envelope. Two-phase: the envelope is saved as pending (never in force), recorded,
    /// then made live; a record that fails puts the previous state back. A crash before it is
    /// live leaves only a pending entry, which nothing reads and the next write drops.
    pub fn grant(
        &self,
        terms: &EnvelopeTerms,
        session: Option<&str>,
        grants: &[GrantedRoot],
        model_daily_cap_micros: u64,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<StoredEnvelope, String> {
        self.grant_as(
            &new_id(),
            terms,
            session,
            grants,
            model_daily_cap_micros,
            now_ms,
            rec,
        )
    }

    /// [`EnvelopeStore::grant`] under an id from [`new_envelope_id`], chosen first so a record
    /// written with the grant (an approved plan, 0.6.3 AI-5) can name the envelope it grants.
    #[allow(clippy::too_many_arguments)]
    pub fn grant_as(
        &self,
        id: &str,
        terms: &EnvelopeTerms,
        session: Option<&str>,
        grants: &[GrantedRoot],
        model_daily_cap_micros: u64,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<StoredEnvelope, String> {
        self.grant_with_taint(
            id,
            terms,
            TaintRule::Strict,
            session,
            grants,
            model_daily_cap_micros,
            now_ms,
            rec,
        )
    }

    /// [`EnvelopeStore::grant_as`] with the untrusted-content rule a mode compiled (owner D2,
    /// #1889): stored and sealed with the envelope, restored exactly. Only Core's mode code picks
    /// a rule other than [`TaintRule::Strict`]; the webview's terms never carry one.
    #[allow(clippy::too_many_arguments)]
    pub fn grant_with_taint(
        &self,
        id: &str,
        terms: &EnvelopeTerms,
        taint: TaintRule,
        session: Option<&str>,
        grants: &[GrantedRoot],
        model_daily_cap_micros: u64,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<StoredEnvelope, String> {
        if !valid_envelope_id(id) {
            return Err("not a valid envelope id".into());
        }
        if session.is_some_and(|s| !valid_session_id(s)) {
            return Err("not a valid session id".into());
        }
        let _w = write_lock();
        let mut env = validate_terms(terms, grants, model_daily_cap_micros, now_ms, id)?;
        env.taint = taint;
        if self.key.is_none() {
            return Err("the OS keyring is unavailable".into());
        }
        // A keyring that cannot be read is not a damaged file: never set a file aside for it.
        self.committed()?;
        let existed = self.raw()?.is_some();
        let (mut doc, before) = match self.load() {
            Ok(d) => {
                let before = existed.then(|| d.clone());
                (d, before)
            }
            Err(_) if existed => {
                let aside = self.dir.join(format!("{ENVELOPES_FILE}.corrupt-{now_ms}"));
                std::fs::rename(self.file(), aside)
                    .map_err(|_| "cannot set the damaged HIC envelopes aside")?;
                (empty_doc(), None)
            }
            Err(e) => return Err(e),
        };
        doc.envelopes.retain(|e| in_force(e, now_ms));
        let replaced: Vec<String> = doc
            .envelopes
            .iter()
            .filter(|e| e.session_id.as_deref() == session)
            .map(|e| e.id.clone())
            .collect();
        let mut stored = StoredEnvelope::from_envelope(&env, session, now_ms);
        stored.pending = true;
        doc.envelopes.push(stored.clone());
        self.save(&doc)?;
        // One decision, one record: a replaced envelope is named in the grant's record, so the
        // outbox never says one thing happened while the other was put back.
        let reason = format!(
            "{}{} in {}; {} operations, {} ms, {} micro-USD, faucet {}, until {} ms; {}",
            if replaced.is_empty() {
                String::new()
            } else {
                format!("replaces {}; ", replaced.join(", "))
            },
            stored.action_classes.join(", "),
            if stored.scope_roots.is_empty() {
                "no folder".into()
            } else {
                stored.scope_roots.join(", ")
            },
            stored.max_ops,
            stored.max_wall_ms,
            stored.model_spend_micro_usd,
            stored.faucet,
            stored.expires_at_ms,
            stored.taint.words()
        );
        let ev = event(KIND_GRANTED, "approved", whose(&stored), reason, true);
        if let Err(e) = rec.record(ev, now_ms) {
            return Err(match self.put_back(before.as_ref()) {
                Ok(()) => format!(
                    "the envelope was not granted because its record could not be written: {e}"
                ),
                Err(u) => format!(
                    "the envelope record could not be written ({e}) and the pending grant could not be removed ({u}); it is never in force"
                ),
            });
        }
        doc.envelopes.retain(|e| !replaced.contains(&e.id));
        stored.pending = false;
        for e in doc.envelopes.iter_mut().filter(|e| e.id == stored.id) {
            e.pending = false;
        }
        self.save(&doc).map_err(|e| {
            format!(
                "the envelope was recorded but could not be made live ({e}); it is not in force"
            )
        })?;
        Ok(stored)
    }

    /// Revoke an envelope at once. Never refused for a record (it only adds control); the
    /// record error, if any, is returned beside the remaining envelopes.
    pub fn revoke(
        &self,
        envelope_id: &str,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<(Vec<StoredEnvelope>, Option<String>), String> {
        let _w = write_lock();
        let mut doc = self.load()?;
        let Some(pos) = doc
            .envelopes
            .iter()
            .position(|e| e.id == envelope_id && !e.pending)
        else {
            return Err("no such envelope".into());
        };
        let gone = doc.envelopes.remove(pos);
        doc.envelopes.retain(|e| in_force(e, now_ms));
        self.save(&doc)?;
        let err = rec
            .record(revoked_event(&gone, "revoked by the member"), now_ms)
            .err();
        Ok((doc.envelopes, err))
    }

    /// Consume `req` from envelope `envelope_id`, write-ahead: re-check that it is the envelope in
    /// force for the request's session and that it covers the request, add the use, write the
    /// sealed file, record `hic.envelope_used`. `Ok(operations left)` only once all of that held.
    /// A record that fails puts the previous state back. A crash after the write and before the
    /// record counts a use that never ran (the safe direction).
    pub fn consume(
        &self,
        req: &ActionRequest,
        envelope_id: &str,
        caps: &SpendCaps,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<u32, String> {
        let _w = write_lock();
        let before = self.load()?;
        let mut doc = before.clone();
        doc.envelopes.retain(|e| in_force(e, now_ms));
        if pick(&doc.envelopes, &req.session_id).map(|e| e.id.as_str()) != Some(envelope_id) {
            return Err("the envelope is no longer in force for this session".into());
        }
        let slot = doc
            .envelopes
            .iter_mut()
            .find(|e| e.id == envelope_id)
            .ok_or("no such envelope")?;
        let env = slot
            .to_envelope()
            .ok_or("the envelope does not cover this (used up, expired or outside its terms)")?;
        // #1887 and 0.6.4 (owner A1): a command outside Core's sandbox runs without asking only
        // under the safe-commands rule, checked by Core, untainted. Checked here, under the lock
        // and before the use is counted, for every caller of the store.
        shell_needs_sandbox(req, env.taint)?;
        let remaining = env
            .covers(req, req.effective_class(), caps, now_ms)
            .ok_or("the envelope does not cover this (used up, expired or outside its terms)")?;
        slot.ops_used += req.cost.ops.max(1);
        slot.wall_used_ms += req.cost.wall_ms;
        slot.model_spent_micro_usd += req.cost.micro_usd;
        let ev = event(
            KIND_USED,
            "auto_within_budget",
            format!(
                "{:?} in session {} by {}: {}",
                req.class, req.session_id, req.agent_id, req.summary
            ),
            format!(
                "{}: {remaining} operations, {} ms left",
                whose(slot),
                slot.max_wall_ms - slot.wall_used_ms
            ),
            false,
        );
        self.save(&doc)?;
        if let Err(e) = rec.record(ev, now_ms) {
            return match self.put_back(Some(&before)) {
                Ok(()) => Err(format!(
                    "the use could not be recorded, so nothing was used: {e}"
                )),
                Err(u) => Err(format!(
                    "the use could not be recorded ({e}) or undone ({u})"
                )),
            };
        }
        Ok(remaining)
    }
}

/// Live and committed: what the engine and the member see.
fn in_force(e: &StoredEnvelope, now_ms: u64) -> bool {
    now_ms < e.expires_at_ms && !e.pending
}

/// The session's own envelope, else the default.
fn pick<'a>(live: &'a [StoredEnvelope], session_id: &str) -> Option<&'a StoredEnvelope> {
    live.iter()
        .find(|e| e.session_id.as_deref() == Some(session_id))
        .or_else(|| live.iter().find(|e| e.session_id.is_none()))
}

fn empty_doc() -> EnvelopeDoc {
    EnvelopeDoc {
        version: DOC_VERSION,
        generation: 0,
        envelopes: Vec::new(),
    }
}

/// The engine's policy source in the app: the level from the level store, the envelope from the
/// envelope store, uses recorded through `recorder`. Worktree and spend caps stay empty until
/// L2-WP07/WP09 fill them, so model spend and faucet requests are never covered yet (H-7).
pub struct HicPolicy {
    pub levels: LevelStore,
    pub envelopes: EnvelopeStore,
    pub recorder: Box<dyn ChangeRecorder + Send + Sync>,
}

impl PolicySource for HicPolicy {
    fn policy(&self, session_id: &str, now_ms: u64) -> SessionPolicy {
        SessionPolicy {
            level: self.levels.read(Some(session_id)).0,
            envelope: self.envelopes.envelope_for(session_id, now_ms),
            worktree: None,
            caps: SpendCaps::default(),
        }
    }

    fn consume_envelope(
        &self,
        req: &ActionRequest,
        envelope_id: &str,
        caps: &SpendCaps,
        now_ms: u64,
    ) -> Result<u32, String> {
        // 0.6.3 (#1887, hardening) and 0.6.4 (owner A1): the store's `consume` refuses a command
        // outside Core's sandbox unless the envelope's rule and Core's check let it run
        // ([`shell_needs_sandbox`]), before the use is counted; outside that the command asks.
        self.envelopes
            .consume(req, envelope_id, caps, now_ms, self.recorder.as_ref())
    }
}

/// Refuses a command that is not inside Core's enforced sandbox (#1887), unless the envelope's
/// rule is the safe-commands rule and Core read and checked the command in a session that has not
/// read untrusted content (0.6.4, owner A1: [`TaintRule::runs_unsandboxed`]).
pub fn shell_needs_sandbox(req: &ActionRequest, rule: TaintRule) -> Result<(), String> {
    if req.effective_class() == super::action::ActionClass::ShellExec
        && !req.in_sandbox
        && !rule.runs_unsandboxed(req)
    {
        return Err(
            "a command outside Core's sandbox runs without asking only when Core read the whole command, found nothing that always asks, and it stays in your granted folders; this one needs your decision".into(),
        );
    }
    Ok(())
}
