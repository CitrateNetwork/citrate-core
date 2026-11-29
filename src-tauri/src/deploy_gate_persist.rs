//! L2-WP12 (planset v060, AR-E3.3, D3) — the D-4 gate records survive a restart.
//!
//! **Storage.** One sealed file, `<app data>/deploy-gate/records.sealed`, written only by
//! [`super::GateStore::record_and_revoke`] under the store lock, so the file always holds the
//! store's records (at most [`super::MAX_GATE_RECORDS`], oldest first) as of the latest
//! evaluation. The file is AES-256-GCM under a 32-byte key in the OS keyring (account
//! [`KEY_ACCOUNT`], core's own keyring namespace), with the header (magic, format version, nonce)
//! as the associated data, the pattern of [`crate::deploy_records`]. It is owner-only (`0600` in a
//! `0700` folder) and replaced atomically. The key is minted only while no sealed file exists.
//!
//! **Load re-verifies every record** (a file that does not open or verify means **no records**):
//! the init-code hash is well formed, the binding hash is recomputed from it and the compiler
//! settings, the five items are present in order, READY holds exactly when every item passed and
//! each of them carries the digest of a tool report, the hashes are unique and the bound holds.
//! A record older than the lifetime ([`super::GATE_RECORD_MAX_AGE_MS`], owner question Q-7,
//! placeholder 7 days) or dated in the future is dropped: the gate must run again. Tool versions
//! stay in each item's evidence as the runner reported them.
//!
//! **What is not persisted.** Open deploy ceremonies: pending ceremonies are memory only (kit
//! `ceremony.rs`, E-27), so after a restart no ceremony from before it exists to revoke or approve.
//!
//! **When the file cannot be written.** The record stays in memory for this session. A file that
//! cannot be sealed now (no keychain, or the key is gone while the file exists) is left as it is
//! for a READY; for a NOT READY it is removed, so an older READY can never come back after a
//! restart (the latest evaluation wins). Gate records can always be rebuilt by running the gate.
//!
//! **Rollback.** [`FLAG`] set to an off word (`0`, `off`, `false`, `no`) keeps the store memory
//! only, as before 0.6.0.
//!
//! Rule 3: nothing here signs or holds a wallet key.
use std::path::PathBuf;

use aes_gcm::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{GateItemId, GateRecord, Verdict};
use crate::custody::Keyring;

/// The keyring account (core's own namespace) holding the gate-records key.
pub const KEY_ACCOUNT: &str = "deploy-gate-key";
/// The app-data folder holding the sealed file.
pub const GATE_DIR: &str = "deploy-gate";
/// The sealed file's name inside [`GATE_DIR`].
pub const GATE_FILE: &str = "records.sealed";
/// The rollback flag (default on).
pub const FLAG: &str = "CITRATE_GATE_PERSIST";

const MAGIC: &[u8; 8] = b"CITRGAT\0";
const FORMAT_VERSION: u8 = 1;
const NONCE_LEN: usize = 12;
const HEADER_LEN: usize = 8 + 1 + NONCE_LEN;
const TAG_LEN: usize = 16;
const KEY_LEN: usize = 32;
/// The largest sealed file read or written. 64 records of five items with bounded reasons fit
/// many times over.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// How far in the future a record's evaluation time may be before it is not trusted (clock skew).
const MAX_FUTURE_SKEW_MS: u64 = 5 * 60 * 1000;
/// The items of every record, in evaluation order.
const ITEM_ORDER: [GateItemId; 5] = [
    GateItemId::ForgeTests,
    GateItemId::Slither,
    GateItemId::Aderyn,
    GateItemId::Medusa,
    GateItemId::ForkDryRun,
];

/// The flag's value: on unless set to an off word.
pub fn flag_on(v: Option<&str>) -> bool {
    !matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

/// The plaintext of the sealed file.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GateFile {
    /// Oldest first (the store's eviction order).
    records: Vec<GateRecord>,
}

/// What loading the file found. Every outcome other than `Loaded` means no records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadOutcome {
    /// No sealed file yet.
    NoFile,
    /// The file opened and verified: `kept` records are in force, `dropped` were past their
    /// lifetime (or dated in the future) and are gone.
    Loaded { kept: usize, dropped: usize },
    /// The file exists but its key is not in the keychain. Nothing was minted.
    KeyMissing,
    /// The file (or the keychain) could not be read, or the file did not open or verify.
    Unreadable(String),
}

/// The sealed gate-records file of one app-data folder.
pub struct GatePersistence {
    dir: PathBuf,
    keyring: Box<dyn Keyring>,
    max_age_ms: u64,
}

/// The key for a write: usable, or none can be had now without minting over a file.
enum WriteKey {
    Key(Zeroizing<Vec<u8>>),
    Unavailable,
}

impl GatePersistence {
    /// Persistence over `dir` (the [`GATE_DIR`] folder), keyed from `keyring`.
    pub fn new(dir: impl Into<PathBuf>, keyring: Box<dyn Keyring>, max_age_ms: u64) -> Self {
        Self {
            dir: dir.into(),
            keyring,
            max_age_ms,
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(GATE_FILE)
    }

    fn read_file(&self) -> Result<Option<Vec<u8>>, String> {
        let path = self.path();
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!(
                "the gate records file cannot be read: {}",
                e.kind()
            )),
            Ok(m) if !m.is_file() => Err("the gate records file is not a plain file".to_string()),
            Ok(m) if m.len() > MAX_FILE_BYTES => {
                Err("the gate records file is larger than the limit".to_string())
            }
            Ok(_) => std::fs::read(&path)
                .map(Some)
                .map_err(|e| format!("the gate records file cannot be read: {}", e.kind())),
        }
    }

    fn file_exists(&self) -> Result<bool, String> {
        match std::fs::symlink_metadata(self.path()) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!(
                "the gate records file cannot be read: {}",
                e.kind()
            )),
        }
    }

    /// Read, open and verify the file at `now_ms`. Records come back oldest first.
    pub(super) fn load(&self, now_ms: u64) -> (Vec<GateRecord>, LoadOutcome) {
        let bytes = match self.read_file() {
            Ok(Some(b)) => b,
            Ok(None) => return (Vec::new(), LoadOutcome::NoFile),
            Err(e) => return (Vec::new(), LoadOutcome::Unreadable(e)),
        };
        let key = match self.keyring.get(KEY_ACCOUNT) {
            Ok(Some(k)) if k.len() == KEY_LEN => Zeroizing::new(k),
            Ok(Some(k)) => {
                drop(Zeroizing::new(k));
                return (
                    Vec::new(),
                    LoadOutcome::Unreadable("the gate records key is malformed".to_string()),
                );
            }
            Ok(None) => return (Vec::new(), LoadOutcome::KeyMissing),
            Err(_) => {
                return (
                    Vec::new(),
                    LoadOutcome::Unreadable("the keychain is not reachable".to_string()),
                )
            }
        };
        let records = match open(&key, &bytes).and_then(|f| verify(f.records)) {
            Ok(r) => r,
            Err(e) => return (Vec::new(), LoadOutcome::Unreadable(e)),
        };
        let total = records.len();
        let kept: Vec<GateRecord> = records
            .into_iter()
            .filter(|r| within_lifetime(r.evaluated_at_ms, now_ms, self.max_age_ms))
            .collect();
        let outcome = LoadOutcome::Loaded {
            kept: kept.len(),
            dropped: total - kept.len(),
        };
        (kept, outcome)
    }

    /// The key a write may use. Minted only when the keychain has none and no file exists.
    fn write_key(&self) -> Result<WriteKey, String> {
        match self.keyring.get(KEY_ACCOUNT) {
            Ok(Some(k)) if k.len() == KEY_LEN => Ok(WriteKey::Key(Zeroizing::new(k))),
            Ok(Some(k)) => {
                drop(Zeroizing::new(k));
                Ok(WriteKey::Unavailable)
            }
            Err(_) => Ok(WriteKey::Unavailable),
            Ok(None) if self.file_exists()? => Ok(WriteKey::Unavailable),
            Ok(None) => {
                let mut k = Zeroizing::new(vec![0u8; KEY_LEN]);
                rand::thread_rng().fill_bytes(&mut k);
                match self.keyring.set(KEY_ACCOUNT, &k) {
                    Ok(()) => Ok(WriteKey::Key(k)),
                    Err(_) => Ok(WriteKey::Unavailable),
                }
            }
        }
    }

    /// Remove the file (absent is fine).
    fn clear(&self) -> Result<(), String> {
        match std::fs::remove_file(self.path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!(
                "the saved gate records could not be cleared: {}",
                e.kind()
            )),
        }
    }

    fn write(&self, key: &[u8], records: &[&GateRecord]) -> Result<(), String> {
        let sealed = seal(key, records)?;
        let path = self.path();
        let staged = crate::atomic_file::stage_secret(&path, &sealed)
            .map_err(|e| format!("the gate records could not be written: {}", e.kind()))?;
        crate::atomic_file::commit_staged(&staged, &path)
            .map_err(|e| format!("the gate records could not be written: {}", e.kind()))
    }

    /// Save `records` (oldest first). `not_ready` says the evaluation that triggered the save
    /// was NOT READY. `Err` only when a NOT READY cannot be made durable and an older file could
    /// not be cleared either; the store's memory is current in every case.
    pub(super) fn save(&self, records: &[&GateRecord], not_ready: bool) -> Result<(), String> {
        let key = match self.write_key()? {
            WriteKey::Key(k) => k,
            WriteKey::Unavailable if not_ready => {
                // The file cannot be sealed now, and a READY it holds must not return after a
                // restart: remove it. With no file, a key may be minted for this save.
                self.clear()?;
                match self.write_key()? {
                    WriteKey::Key(k) => k,
                    WriteKey::Unavailable => return Ok(()),
                }
            }
            // A READY stays in memory for this session; the file is left for the key's return.
            WriteKey::Unavailable => return Ok(()),
        };
        match self.write(&key, records) {
            Ok(()) => Ok(()),
            Err(e) => {
                // An unwritten save must not leave an older file to come back after a restart.
                self.clear().map_err(|c| format!("{e}; {c}"))?;
                eprintln!("[deploy-gate] {e}; the gate records are kept for this session only");
                Ok(())
            }
        }
    }
}

fn header(nonce: &[u8]) -> Vec<u8> {
    let mut head = MAGIC.to_vec();
    head.push(FORMAT_VERSION);
    head.extend_from_slice(nonce);
    head
}

fn seal(key: &[u8], records: &[&GateRecord]) -> Result<Vec<u8>, String> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct GateFileRef<'a> {
        records: &'a [&'a GateRecord],
    }
    let plain = Zeroizing::new(
        serde_json::to_vec(&GateFileRef { records })
            .map_err(|_| "the gate records could not be encoded".to_string())?,
    );
    // A fresh random 96-bit nonce from the OS RNG for every seal.
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let head = header(&nonce);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let ct = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: &plain,
                aad: &head,
            },
        )
        .map_err(|_| "the gate records could not be sealed".to_string())?;
    let mut out = head;
    out.extend_from_slice(&ct);
    if out.len() as u64 > MAX_FILE_BYTES {
        return Err("the gate records would exceed the file limit".to_string());
    }
    Ok(out)
}

fn open(key: &[u8], bytes: &[u8]) -> Result<GateFile, String> {
    let damaged = || "the gate records file is damaged".to_string();
    if bytes.len() < HEADER_LEN + TAG_LEN || &bytes[..8] != MAGIC {
        return Err(damaged());
    }
    if bytes[8] != FORMAT_VERSION {
        return Err("the gate records file was written by another version".to_string());
    }
    let head = &bytes[..HEADER_LEN];
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let plain = Zeroizing::new(
        cipher
            .decrypt(
                Nonce::from_slice(&bytes[9..HEADER_LEN]),
                Payload {
                    msg: &bytes[HEADER_LEN..],
                    aad: head,
                },
            )
            .map_err(|_| damaged())?,
    );
    serde_json::from_slice(&plain).map_err(|_| damaged())
}

fn is_hash(s: &str) -> Option<[u8; 32]> {
    let h = s.strip_prefix("0x")?;
    if h.len() != 64 || !h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 32];
    hex::decode_to_slice(h, &mut out).ok()?;
    Some(out)
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Re-verify every record of an opened file. One record that does not verify refuses the file.
fn verify(records: Vec<GateRecord>) -> Result<Vec<GateRecord>, String> {
    let bad = |what: &str| format!("the gate records file does not verify: {what}");
    if records.len() > super::MAX_GATE_RECORDS {
        return Err(bad("more records than the store keeps"));
    }
    let mut seen = std::collections::HashSet::new();
    for r in &records {
        let digest = is_hash(&r.initcode_hash).ok_or_else(|| bad("an init-code hash"))?;
        if !seen.insert(r.initcode_hash.clone()) {
            return Err(bad("a repeated init-code hash"));
        }
        let binding = super::binding_from_digest(&digest, &r.compiler)
            .map_err(|_| bad("compiler settings"))?;
        if binding != r.binding_hash {
            return Err(bad("a binding hash"));
        }
        if r.items.len() != ITEM_ORDER.len()
            || r.items
                .iter()
                .zip(ITEM_ORDER)
                .any(|(i, id)| i.id != id || i.label != id.label())
        {
            return Err(bad("the gate items"));
        }
        let all_pass = r.items.iter().all(|i| i.pass);
        if all_pass != (r.verdict == Verdict::Ready) {
            return Err(bad("a verdict that its items do not give"));
        }
        if r.verdict == Verdict::Ready
            && !r.items.iter().all(|i| {
                i.evidence
                    .output_sha256
                    .as_deref()
                    .is_some_and(is_sha256_hex)
            })
        {
            return Err(bad("a READY item without its tool report digest"));
        }
    }
    Ok(records)
}

/// Whether a record evaluated at `at_ms` is still in force at `now_ms`.
fn within_lifetime(at_ms: u64, now_ms: u64, max_age_ms: u64) -> bool {
    if at_ms > now_ms {
        return at_ms - now_ms <= MAX_FUTURE_SKEW_MS;
    }
    now_ms - at_ms <= max_age_ms
}

/// Seal `records` into `dir` exactly as given, bypassing the store (tests of load verification).
#[cfg(test)]
pub(super) fn write_records_for_test(
    dir: &std::path::Path,
    keyring: &dyn Keyring,
    records: &[GateRecord],
) -> Result<(), String> {
    let key = match keyring.get(KEY_ACCOUNT).map_err(|e| e.to_string())? {
        Some(k) => Zeroizing::new(k),
        None => {
            let mut k = Zeroizing::new(vec![0u8; KEY_LEN]);
            rand::thread_rng().fill_bytes(&mut k);
            keyring.set(KEY_ACCOUNT, &k).map_err(|e| e.to_string())?;
            k
        }
    };
    let refs: Vec<&GateRecord> = records.iter().collect();
    let sealed = seal(&key, &refs)?;
    let path = dir.join(GATE_FILE);
    let staged = crate::atomic_file::stage_secret(&path, &sealed).map_err(|e| e.to_string())?;
    crate::atomic_file::commit_staged(&staged, &path).map_err(|e| e.to_string())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

/// Start-up (lane L2's setup hook): attach persistence to the managed gate store and load the
/// saved records. Never fails start-up: every problem leaves the store memory only, as before.
pub(crate) fn attach_at_startup<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    let Some(state) = tauri::Manager::try_state::<super::DeployGateState>(app) else {
        return;
    };
    if !flag_on(std::env::var(FLAG).ok().as_deref()) {
        eprintln!("[deploy-gate] {FLAG} is off; gate records are kept in memory only");
        return;
    }
    let dir = match tauri::Manager::path(app).app_data_dir() {
        Ok(d) => d.join(GATE_DIR),
        Err(e) => {
            eprintln!("[deploy-gate] no app data dir ({e}); gate records are kept in memory only");
            return;
        }
    };
    let p = GatePersistence::new(
        dir,
        Box::new(crate::custody::OsKeyring::with_service(
            crate::CUSTODY_KEYRING_SERVICE,
        )),
        super::GATE_RECORD_MAX_AGE_MS,
    );
    match state.0.attach_persistence(p, now_ms()) {
        Ok(LoadOutcome::Loaded { kept, dropped }) => {
            eprintln!("[deploy-gate] {kept} gate record(s) restored, {dropped} past their lifetime")
        }
        Ok(LoadOutcome::NoFile) => {}
        Ok(LoadOutcome::KeyMissing) => eprintln!(
            "[deploy-gate] saved gate records exist but their key is not in the keychain; \
             none were restored and none are saved until it returns (run the gate again)"
        ),
        Ok(LoadOutcome::Unreadable(e)) => {
            eprintln!("[deploy-gate] {e}; no gate records were restored (run the gate again)")
        }
        Err(e) => eprintln!("[deploy-gate] {e}; gate records are kept in memory only"),
    }
}
