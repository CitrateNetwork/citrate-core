//! L1-WP16b part a: the MCP gateway's audit log, `<app data>/agent/mcp-audit.jsonl`.
//!
//! One JSON line per record, append-only. Each record names the previous line's SHA-256
//! (`prevSha256`), and each line carries `HMAC-SHA256(key, record)` under a 32-byte key kept in the
//! OS keyring: the usage-log scheme (`provider_usage_log.rs`), until L9's local signer lands and
//! adds its signature beside it (planset v060 L1 Q9). Editing, deleting, inserting or reordering a
//! line breaks the chain from that point: [`verify`] names the first bad sequence number, and an
//! open log that does not verify refuses every write, so the gateway refuses every call.
//!
//! **Write-ahead.** The gateway writes a `begin` record (the session, the tool, its kind and the
//! HIC verdict) before a tool call has any effect, and an `end` record with the outcome after it.
//! A call whose `begin` cannot be written is refused; an `end` that cannot be written withholds the
//! result (the same rule as the model proxy's usage log, `model_proxy.rs`).
//!
//! **No content.** Arguments are stored only as their SHA-256 ([`AuditRecord::args_sha256`]); the
//! field set is closed (`deny_unknown_fields`) so a later field cannot carry arguments or results
//! by accident. An outcome is a short status word, never the tool's output.
//!
//! Not wired yet: the gateway's per-call policy hook (the rest of WP16b, after WP06) calls
//! [`AuditLog::begin`] and [`AuditLog::end`]. Until then only the tests do, hence the dead-code
//! allowance (the one `lanes/l1/workspace_default.rs` carried before its wiring).
//!
//! Data sources (Rule 7): the gateway's call (session, server, tool, kind, verdict), the OS
//! keyring (MAC key, account [`AUDIT_MAC_ACCOUNT`]), and the log file itself.
#![cfg_attr(not(test), allow(dead_code))]

use crate::ai::AiKeyring;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use zeroize::Zeroizing;

/// The log's file name in `<app data>/agent`.
pub const AUDIT_FILE: &str = "mcp-audit.jsonl";
/// The keyring account holding the log's MAC key.
pub const AUDIT_MAC_ACCOUNT: &str = "mcp-audit-log-mac-v1";
/// The `prevSha256` of the first record.
pub const GENESIS_PREV: &str = "0000000000000000000000000000000000000000000000000000000000000000";
/// Longest outcome word kept (anything longer is cut, so no tool output fits).
pub const OUTCOME_MAX: usize = 64;

/// Which half of a call a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Begin,
    End,
}

/// What the HIC policy decided for the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Allow,
    /// The member was asked (a card); `end` records the answer as the outcome.
    Ask,
    Deny,
}

/// One audit record. The field set is closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AuditRecord {
    pub seq: u64,
    pub at_ms: u64,
    pub phase: Phase,
    /// For an `end`: the `seq` of its `begin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub begin_seq: Option<u64>,
    pub session: String,
    pub server: String,
    pub tool: String,
    /// The tool's kind as the catalog declares it (`read`, `action`, `signature`, `budgeted`).
    pub kind: String,
    pub verdict: Verdict,
    /// SHA-256 of the call's argument bytes, lower-case hex. The arguments are never stored.
    pub args_sha256: String,
    /// For an `end`: a short status word (`ok`, `error`, `denied`, `declined`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    pub prev_sha256: String,
}

/// One line on disk: the record and its MAC.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    record: AuditRecord,
    mac: String,
}

/// Why a write was refused or a log does not verify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditError {
    /// The MAC key could not be read or created in the keyring.
    NoKey,
    /// The log does not verify from this sequence number on (edited, removed, reordered).
    Broken { first_bad_seq: u64 },
    /// The record could not be written durably.
    Write(String),
    /// `end` named a sequence number with no `begin` record in this log.
    UnknownBegin(u64),
}

impl std::fmt::Display for AuditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuditError::NoKey => f.write_str("the audit log key is not available"),
            AuditError::Broken { first_bad_seq } => {
                write!(
                    f,
                    "the audit log does not verify from record {first_bad_seq}"
                )
            }
            AuditError::Write(e) => write!(f, "the audit record could not be written: {e}"),
            AuditError::UnknownBegin(s) => write!(f, "no call {s} was started in this log"),
        }
    }
}

fn sha256_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

fn mac_hex(key: &[u8], record: &AuditRecord) -> Result<String, AuditError> {
    let body = serde_json::to_vec(record).map_err(|e| AuditError::Write(e.to_string()))?;
    let mut m = Hmac::<Sha256>::new_from_slice(key).map_err(|_| AuditError::NoKey)?;
    m.update(&body);
    Ok(hex::encode(m.finalize().into_bytes()))
}

fn mac_ok(key: &[u8], line: &Line) -> bool {
    let Ok(body) = serde_json::to_vec(&line.record) else {
        return false;
    };
    let Ok(tag) = hex::decode(&line.mac) else {
        return false;
    };
    let Ok(mut m) = Hmac::<Sha256>::new_from_slice(key) else {
        return false;
    };
    m.update(&body);
    // Constant-time compare inside `verify_slice`.
    m.verify_slice(&tag).is_ok()
}

/// The chain's tail after a successful check: the next seq, the last line's hash, and the `begin`
/// records still open.
struct Tail {
    next_seq: u64,
    last_sha: String,
    begins: std::collections::BTreeMap<u64, AuditRecord>,
}

/// Check every line of `text` under `key`.
fn check(text: &str, key: &[u8]) -> Result<Tail, AuditError> {
    let mut tail = Tail {
        next_seq: 0,
        last_sha: GENESIS_PREV.to_string(),
        begins: Default::default(),
    };
    for raw in text.split_terminator('\n') {
        let bad = AuditError::Broken {
            first_bad_seq: tail.next_seq,
        };
        let line: Line = serde_json::from_str(raw).map_err(|_| bad.clone())?;
        let r = &line.record;
        if r.seq != tail.next_seq || r.prev_sha256 != tail.last_sha || !mac_ok(key, &line) {
            return Err(bad);
        }
        match r.phase {
            Phase::Begin => {
                tail.begins.insert(r.seq, r.clone());
            }
            Phase::End => {
                if r.begin_seq.and_then(|b| tail.begins.remove(&b)).is_none() {
                    return Err(bad);
                }
            }
        }
        tail.last_sha = sha256_hex(raw.as_bytes());
        tail.next_seq += 1;
    }
    Ok(tail)
}

/// Verify the log at `path` under the keyring's key: the number of records, or the first bad seq.
/// A missing file is an empty, valid log.
pub fn verify(path: &Path, keyring: &dyn AiKeyring) -> Result<u64, AuditError> {
    let key = crate::provider_guard::mac_key(keyring, AUDIT_MAC_ACCOUNT)
        .map_err(|_| AuditError::NoKey)?;
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err(AuditError::Broken { first_bad_seq: 0 }),
    };
    check(&text, &key).map(|t| t.next_seq)
}

struct State {
    tail: Option<Tail>,
    broken: Option<AuditError>,
}

/// The open audit log. Every write takes one lock, so records are in call order.
pub struct AuditLog {
    path: PathBuf,
    key: Option<Zeroizing<Vec<u8>>>,
    state: Mutex<State>,
}

impl AuditLog {
    /// Open the log in `dir` (`<app data>/agent`). A log that does not verify, or a missing key,
    /// is kept as it is and refuses every write ([`Self::begin`] returns the reason).
    pub fn open(dir: &Path, keyring: &dyn AiKeyring) -> AuditLog {
        let path = dir.join(AUDIT_FILE);
        let key = crate::provider_guard::mac_key(keyring, AUDIT_MAC_ACCOUNT).ok();
        let (tail, broken) = match &key {
            None => (None, Some(AuditError::NoKey)),
            Some(k) => {
                let text = match std::fs::read_to_string(&path) {
                    Ok(t) => Ok(t),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
                    Err(_) => Err(AuditError::Broken { first_bad_seq: 0 }),
                };
                match text.and_then(|t| check(&t, k)) {
                    Ok(t) => (Some(t), None),
                    Err(e) => (None, Some(e)),
                }
            }
        };
        AuditLog {
            path,
            key,
            state: Mutex::new(State { tail, broken }),
        }
    }

    /// Why writes are refused, if they are.
    pub fn refused(&self) -> Option<AuditError> {
        self.lock().broken.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Record the start of a call, durably, before it has any effect. Returns its seq, which the
    /// matching [`Self::end`] names. On `Err` the gateway refuses the call.
    #[allow(clippy::too_many_arguments)]
    pub fn begin(
        &self,
        at_ms: u64,
        session: &str,
        server: &str,
        tool: &str,
        kind: &str,
        verdict: Verdict,
        args: &[u8],
    ) -> Result<u64, AuditError> {
        let rec = |seq, prev: String| AuditRecord {
            seq,
            at_ms,
            phase: Phase::Begin,
            begin_seq: None,
            session: session.to_string(),
            server: server.to_string(),
            tool: tool.to_string(),
            kind: kind.to_string(),
            verdict,
            args_sha256: sha256_hex(args),
            outcome: None,
            prev_sha256: prev,
        };
        self.append(|seq, prev, _| Ok(rec(seq, prev)))
    }

    /// Record the end of the call started at `begin_seq`, with a short `outcome` word. On `Err`
    /// the gateway withholds the call's result.
    pub fn end(&self, at_ms: u64, begin_seq: u64, outcome: &str) -> Result<u64, AuditError> {
        let outcome: String = outcome.chars().take(OUTCOME_MAX).collect();
        self.append(|seq, prev, tail| {
            let b = tail
                .begins
                .get(&begin_seq)
                .ok_or(AuditError::UnknownBegin(begin_seq))?;
            Ok(AuditRecord {
                seq,
                at_ms,
                phase: Phase::End,
                begin_seq: Some(begin_seq),
                outcome: Some(outcome.clone()),
                prev_sha256: prev,
                ..b.clone()
            })
        })
    }

    fn append(
        &self,
        make: impl FnOnce(u64, String, &Tail) -> Result<AuditRecord, AuditError>,
    ) -> Result<u64, AuditError> {
        let mut st = self.lock();
        if let Some(e) = &st.broken {
            return Err(e.clone());
        }
        let key = self.key.as_ref().ok_or(AuditError::NoKey)?;
        let tail = st.tail.as_ref().ok_or(AuditError::NoKey)?;
        let rec = make(tail.next_seq, tail.last_sha.clone(), tail)?;
        let line = Line {
            mac: mac_hex(key, &rec)?,
            record: rec.clone(),
        };
        let raw = serde_json::to_string(&line).map_err(|e| AuditError::Write(e.to_string()))?;
        if let Err(e) = write_line(&self.path, &raw) {
            // A part of the line may be on disk: no later record could chain after it, so this
            // log refuses every write from now on (the next open reports where it breaks).
            let e = AuditError::Write(e.to_string());
            st.broken = Some(e.clone());
            return Err(e);
        }
        let tail = st.tail.as_mut().ok_or(AuditError::NoKey)?;
        match rec.phase {
            Phase::Begin => {
                tail.begins.insert(rec.seq, rec.clone());
            }
            Phase::End => {
                if let Some(b) = rec.begin_seq {
                    tail.begins.remove(&b);
                }
            }
        }
        tail.last_sha = sha256_hex(raw.as_bytes());
        tail.next_seq = rec.seq + 1;
        Ok(rec.seq)
    }
}

/// Append one line and fsync it (the folder is created owner-only on first use).
fn write_line(path: &Path, raw: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        citrate_core_kit::fsutil::ensure_private_dir(dir)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(raw.as_bytes())?;
    f.write_all(b"\n")?;
    f.sync_all()
}

#[cfg(test)]
#[path = "mcp_audit_tests.rs"]
mod tests;
