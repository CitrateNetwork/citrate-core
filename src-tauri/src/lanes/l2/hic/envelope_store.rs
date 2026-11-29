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
//! A keyring that cannot be read gives a store with no key: nothing is in force and every write
//! is refused. A grant made over a damaged file first keeps it aside as
//! `hic-envelopes.json.corrupt-<ms>`.
//!
//! **How a session gets its envelope.** An envelope is either for one session (`sessionId`) or
//! the member's default (`sessionId: null`, the one the setup answer "HIC-2" creates, Q-1 terms
//! pending owner sign-off). [`EnvelopeStore::envelope_for`] gives a session its own live envelope,
//! else the default. At most one live envelope per session and one default: a new grant replaces
//! the old one (named in the grant's record).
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
//! #117) but not yet by core's outbox validator (an L0 seam), so today every grant and every use
//! is refused: the store fails closed. Keyless (Rule 3): the key seals a file, it signs nothing.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::action::ActionRequest;
use super::engine::{PolicySource, SessionPolicy};
use super::envelope::{
    validate_terms, Envelope, EnvelopeTerms, GrantedRoot, SpendCaps, ENVELOPE_CLASSES,
};
use super::store::{valid_session_id, ChangeRecorder, LevelStore};
use crate::ai::AiKeyring;
use crate::hic_records::{fit, HicEvent};

/// The store's file inside `<app data>/agent`.
pub const ENVELOPES_FILE: &str = "hic-envelopes.json";
/// Keyring account for the seal key (hex of 32 random bytes).
pub const MAC_ACCOUNT: &str = "hic-envelopes-mac-v1";
const SEALED_VERSION: u32 = 1;
const DOC_VERSION: u32 = 1;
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
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct EnvelopeDoc {
    version: u32,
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
    write: WriteFn,
}

impl EnvelopeStore {
    /// A store in `dir` (`<app data>/agent`) with its seal key from `keyring`, made on first use.
    /// A keyring that cannot be read or written gives a store with no key (fails closed).
    pub fn open(dir: impl Into<PathBuf>, keyring: &dyn AiKeyring) -> Self {
        let key = match keyring.get(MAC_ACCOUNT) {
            Ok(Some(h)) => hex::decode(Zeroizing::new(h).trim())
                .ok()
                .filter(|k| k.len() == 32)
                .map(Zeroizing::new),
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

    /// The stored document. Missing = no envelope. Anything else that does not verify is an error.
    fn load(&self) -> Result<EnvelopeDoc, String> {
        use hmac::Mac as _;
        let key = self
            .key
            .as_ref()
            .ok_or("the OS keyring is unavailable, so no envelope is in force")?;
        let Some(bytes) = self.raw()? else {
            return Ok(EnvelopeDoc {
                version: DOC_VERSION,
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
        Ok(doc)
    }

    fn save(&self, doc: &EnvelopeDoc) -> Result<(), String> {
        use hmac::Mac as _;
        check_doc(doc)?;
        let key = self.key.as_ref().ok_or("the OS keyring is unavailable")?;
        let body = serde_json::to_string(doc).map_err(|e| e.to_string())?;
        let tag = mac(key, &body).ok_or("seal")?.finalize().into_bytes();
        let sealed = serde_json::to_vec(&Sealed {
            v: SEALED_VERSION,
            doc: body,
            mac: hex::encode(tag),
        })
        .map_err(|e| e.to_string())?;
        self.write_raw(&sealed)
    }

    fn write_raw(&self, bytes: &[u8]) -> Result<(), String> {
        (self.write)(&self.file(), bytes).map_err(|_| "cannot write the HIC envelopes".to_string())
    }

    fn put_back(&self, raw: Option<Vec<u8>>) -> Result<(), String> {
        match raw {
            Some(b) => self.write_raw(&b),
            None => match std::fs::remove_file(self.file()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err("cannot put the HIC envelopes back".into())
                }
                _ => Ok(()),
            },
        }
    }

    /// Every live envelope (unexpired), or why none can be shown.
    pub fn list(&self, now_ms: u64) -> Result<Vec<StoredEnvelope>, String> {
        let _w = write_lock();
        Ok(self
            .load()?
            .envelopes
            .into_iter()
            .filter(|e| now_ms < e.expires_at_ms)
            .collect())
    }

    /// The envelope in force for `session_id`: its own live one, else the live default. `None`
    /// when there is none or the store does not verify.
    pub fn envelope_for(&self, session_id: &str, now_ms: u64) -> Option<Envelope> {
        let live = self.list(now_ms).ok()?;
        let own = live
            .iter()
            .find(|e| e.session_id.as_deref() == Some(session_id));
        own.or_else(|| live.iter().find(|e| e.session_id.is_none()))?
            .to_envelope()
    }

    /// Grant an envelope on terms the member confirmed. The terms are checked against the active
    /// folder grants and the escalation cap (`validate_terms`). It replaces the session's (or the
    /// default) envelope. Written, then recorded; a record that fails puts the old file back.
    pub fn grant(
        &self,
        terms: &EnvelopeTerms,
        session: Option<&str>,
        grants: &[GrantedRoot],
        model_daily_cap_micros: u64,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<StoredEnvelope, String> {
        if session.is_some_and(|s| !valid_session_id(s)) {
            return Err("not a valid session id".into());
        }
        let _w = write_lock();
        let env = validate_terms(terms, grants, model_daily_cap_micros, now_ms, &new_id())?;
        let before = self.raw()?;
        let mut doc = match self.load() {
            Ok(d) => d,
            Err(_) if self.key.is_some() && before.is_some() => {
                let aside = self.dir.join(format!("{ENVELOPES_FILE}.corrupt-{now_ms}"));
                std::fs::rename(self.file(), aside)
                    .map_err(|_| "cannot set the damaged HIC envelopes aside")?;
                EnvelopeDoc {
                    version: DOC_VERSION,
                    envelopes: Vec::new(),
                }
            }
            Err(e) => return Err(e),
        };
        doc.envelopes.retain(|e| now_ms < e.expires_at_ms);
        let (replaced, mut kept): (Vec<_>, Vec<_>) = doc
            .envelopes
            .into_iter()
            .partition(|e| e.session_id.as_deref() == session);
        let stored = StoredEnvelope::from_envelope(&env, session, now_ms);
        kept.push(stored.clone());
        doc.envelopes = kept;
        self.save(&doc)?;
        // One decision, one record: a replaced envelope is named in the grant's record, so the
        // outbox never says one thing happened while the other was put back.
        let replaces: Vec<&str> = replaced.iter().map(|e| e.id.as_str()).collect();
        let reason = format!(
            "{}{} in {}; {} operations, {} ms, {} micro-USD, faucet {}, until {} ms",
            if replaces.is_empty() {
                String::new()
            } else {
                format!("replaces {}; ", replaces.join(", "))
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
            stored.expires_at_ms
        );
        let ev = event(KIND_GRANTED, "approved", whose(&stored), reason, true);
        if let Err(e) = rec.record(ev, now_ms) {
            return Err(match self.put_back(before) {
                Ok(()) => format!(
                    "the envelope was not granted because its record could not be written: {e}"
                ),
                Err(u) => format!(
                    "the envelope record could not be written ({e}) and the change could not be undone ({u})"
                ),
            });
        }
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
        let Some(pos) = doc.envelopes.iter().position(|e| e.id == envelope_id) else {
            return Err("no such envelope".into());
        };
        let gone = doc.envelopes.remove(pos);
        doc.envelopes.retain(|e| now_ms < e.expires_at_ms);
        self.save(&doc)?;
        let err = rec
            .record(revoked_event(&gone, "revoked by the member"), now_ms)
            .err();
        Ok((doc.envelopes, err))
    }

    /// Consume `req` from envelope `envelope_id`, write-ahead: re-check that it is the envelope in
    /// force for the request's session and that it covers the request, add the use, write the
    /// sealed file, record `hic.envelope_used`. `Ok(operations left)` only once all of that held.
    pub fn consume(
        &self,
        req: &ActionRequest,
        envelope_id: &str,
        caps: &SpendCaps,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<u32, String> {
        let _w = write_lock();
        let before = self.raw()?;
        let mut doc = self.load()?;
        let live = |e: &&StoredEnvelope| now_ms < e.expires_at_ms;
        let in_force = doc
            .envelopes
            .iter()
            .filter(live)
            .find(|e| e.session_id.as_deref() == Some(req.session_id.as_str()))
            .or_else(|| {
                doc.envelopes
                    .iter()
                    .filter(live)
                    .find(|e| e.session_id.is_none())
            })
            .map(|e| e.id.clone());
        if in_force.as_deref() != Some(envelope_id) {
            return Err("the envelope is no longer in force for this session".into());
        }
        let slot = doc
            .envelopes
            .iter_mut()
            .find(|e| e.id == envelope_id)
            .ok_or("no such envelope")?;
        let remaining = slot
            .to_envelope()
            .and_then(|e| e.covers(req, req.effective_class(), caps, now_ms))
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
            return match self.put_back(before) {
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
        self.envelopes
            .consume(req, envelope_id, caps, now_ms, self.recorder.as_ref())
    }
}
