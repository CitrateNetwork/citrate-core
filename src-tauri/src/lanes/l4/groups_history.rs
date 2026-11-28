//! 0.6.0 L4-WP03 (planset v060 L4 section 4, owner item D16, AR-E15.4 consumer part): **group chat
//! history, sealed on this device.** Until 0.6.0 the webview kept every group's history as plain JSON
//! in localStorage (`citrate.groups.history.v1`), which is not sealed at rest. It now lives here.
//!
//! **Crypto: reused, not invented.** Each file is sealed with the shipped at-rest envelope
//! [`crate::hermes_history::seal_in`] (a fresh AES-256-GCM DEK per file, wrapped under a KEK from an
//! ML-KEM-768 encapsulation to this device's key; HKDF-SHA256 with this store's own info string), as
//! `fl_datasets.rs` already uses it, under this store's own magic, HKDF info and keyring account
//! ([`KEY_ACCOUNT`]). L9's `sealed_store` replaces the envelope call once it is frozen (L4 section
//! 3.2); L9's migration re-seals every `SealDomain`, this one included. `hermes_history.rs` is not
//! edited; only its `pub(crate)` items are used.
//!
//! **Files** (owner-only `0600` in a `0700` folder, replaced atomically):
//!
//! ```text
//! <app data>/groups-history/g-<group id>.sealed   one group: its messages as a JSON array
//! AAD = magic | version | key generation | "|" | "g-<group id>"
//! ```
//!
//! The group id is the daemon's 32-byte id as 64 hex characters (lower-cased here), so a name can
//! never leave the folder. The AAD binds a file to its group: a file copied to another group's name,
//! or edited, does not open.
//!
//! **Erase.** Erasing one group removes its file and rotates the key: every remaining file is
//! resealed under a new key and the old one leaves the keyring, so an old copy of the erased file
//! (APFS blocks, a snapshot) no longer opens with any key on this device. A crash between removing
//! the file and storing the new key leaves the old key in place until the next erase; a crash during
//! the reseal leaves `{new, prev}` in the keyring, and the next command finishes it. Erasing every
//! group (sign-out, L3 E4.3) removes every file and the key itself. An OS backup taken earlier can
//! hold both an old file and the old keychain item (see `hermes_history.rs`); that is out of reach.
//!
//! **Fail closed.** A file that does not open is never shown and never overwritten; files with no key
//! in the keyring are refused, and a new key is never minted over them; an unreachable keyring
//! refuses every read and write. No key ever reaches the webview.
//!
//! Rule 7: the data source of every `groups_history_*` command is this folder, opened with the key in
//! the OS keyring; what is appended is what the webview drained from `groups_messages`. No network.
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::custody::Keyring;
use crate::hermes_history::{file_gen_in, open_in, seal_in, KeyGen, KeySet, SealDomain};

/// The keyring account (legacy `ai.citrate.core` service) holding the group history key.
pub const KEY_ACCOUNT: &str = "groups-history-key-v1";
/// The app-data folder holding the sealed files.
pub const HISTORY_DIR: &str = "groups-history";
/// Messages kept per group; the oldest go first.
pub const MAX_PER_GROUP: usize = 5000;
/// Most messages one load returns (a page can exceed it only to keep a run of equal times whole).
pub const MAX_PAGE: u32 = 500;
/// The longest message id and sender, bytes.
pub const MAX_ID_BYTES: usize = 512;
/// The longest message body, bytes.
pub const MAX_BODY_BYTES: usize = 256 * 1024;
/// The largest group file (plaintext JSON), bytes; the oldest messages go first past it.
pub const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
/// The largest legacy localStorage value an import reads, bytes.
pub const MAX_IMPORT_BYTES: usize = 64 * 1024 * 1024;
/// The feature flag (default on). Off, every command refuses and the app keeps group history for
/// the session only; it never goes back to plaintext.
pub const FLAG: &str = "CITRATE_GROUPS_SEALED_HISTORY";

const DOMAIN: SealDomain = SealDomain {
    magic: b"CITRGHS\0",
    hkdf_info: b"citrate.core.groups-history.kek.v1",
};
const PREFIX: &str = "g-";
const EXT: &str = "sealed";

/// One retained message, as the webview keeps it (`GroupMessage` without its group id).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryMsg {
    pub id: String,
    pub sender: String,
    pub body: String,
    /// The sort key: the send time when trusted, else the receipt time (ms).
    pub ts: u64,
    #[serde(default)]
    pub sent_at: Option<u64>,
    pub received_at: u64,
}

/// What `groups_history_load` answers: messages oldest first, and whether older ones exist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPage {
    pub messages: Vec<HistoryMsg>,
    pub more: bool,
}

/// What `groups_history_import_legacy` answers: the groups and messages imported and verified.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub groups: u32,
    pub messages: u32,
}

/// The flag's value: on unless set to an off word.
pub fn flag_on(v: Option<&str>) -> bool {
    !matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

/// A group id the store accepts: the daemon's 32-byte id as 64 hex characters. This is also the
/// path-traversal guard (mirror of `hermes_history::valid_thread_id`).
pub fn valid_group_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

fn stem(group: &str) -> Result<String, String> {
    if !valid_group_id(group) {
        return Err("that is not a group id".into());
    }
    Ok(format!("{PREFIX}{}", group.to_ascii_lowercase()))
}

fn check_msg(m: &HistoryMsg) -> Result<(), String> {
    if m.id.is_empty() || m.id.len() > MAX_ID_BYTES || m.sender.len() > MAX_ID_BYTES {
        return Err("a message has no id, or its id or sender is too long".into());
    }
    if m.body.len() > MAX_BODY_BYTES {
        return Err("a message is too long to keep".into());
    }
    Ok(())
}

/// Merge `incoming` into `prior`: dedup by id (the first copy wins), order by time then id, keep
/// the newest [`MAX_PER_GROUP`] and at most [`MAX_FILE_BYTES`] of them.
pub fn merge(mut prior: Vec<HistoryMsg>, incoming: Vec<HistoryMsg>) -> Vec<HistoryMsg> {
    let mut seen: std::collections::HashSet<String> = prior.iter().map(|m| m.id.clone()).collect();
    for m in incoming {
        if seen.insert(m.id.clone()) {
            prior.push(m);
        }
    }
    prior.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.id.cmp(&b.id)));
    let mut drop = prior.len().saturating_sub(MAX_PER_GROUP);
    // A generous per-message JSON overhead, so the file stays under the cap.
    let size = |m: &HistoryMsg| m.id.len() + m.sender.len() + m.body.len() * 2 + 128;
    let mut total: usize = prior[drop..].iter().map(size).sum();
    while total > MAX_FILE_BYTES && drop < prior.len() {
        total -= size(&prior[drop]);
        drop += 1;
    }
    prior.split_off(drop)
}

/// Serializes every read-modify-write in this process.
static STORE_LOCK: Mutex<()> = Mutex::new(());

/// The sealed group history under one folder, keyed from `keyring`.
pub struct GroupsHistoryStore<'a> {
    dir: PathBuf,
    keyring: &'a dyn Keyring,
}

impl<'a> GroupsHistoryStore<'a> {
    pub fn new(dir: impl Into<PathBuf>, keyring: &'a dyn Keyring) -> Self {
        Self {
            dir: dir.into(),
            keyring,
        }
    }

    fn unreachable() -> String {
        "the keychain is not reachable; group history stays closed".into()
    }

    fn path(&self, stem: &str) -> PathBuf {
        self.dir.join(format!("{stem}.{EXT}"))
    }

    /// The stems of every group file in the folder.
    fn stems(&self) -> Result<Vec<String>, String> {
        let rd = match std::fs::read_dir(&self.dir) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(format!(
                    "the group history folder cannot be read: {}",
                    e.kind()
                ))
            }
        };
        let mut out: Vec<String> = rd
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .filter_map(|n| n.strip_suffix(".sealed").map(str::to_string))
            .filter(|s| s.strip_prefix(PREFIX).is_some_and(valid_group_id))
            .collect();
        out.sort();
        Ok(out)
    }

    /// The key; minted only when `mint` and no group file exists. A `{cur, prev}` record (an erase
    /// that stopped during its reseal) is finished first.
    fn keys(&self, mint: bool) -> Result<Option<KeySet>, String> {
        let stored = self
            .keyring
            .get(KEY_ACCOUNT)
            .map_err(|_| Self::unreachable())?;
        let Some(raw) = stored.map(Zeroizing::new) else {
            if !self.stems()?.is_empty() {
                return Err(
                    "group history exists but its key is not in the keychain; it cannot be opened"
                        .into(),
                );
            }
            if !mint {
                return Ok(None);
            }
            let keys = KeySet {
                cur: KeyGen::mint(1),
                prev: None,
            };
            self.keyring
                .set(KEY_ACCOUNT, &keys.encode())
                .map_err(|_| Self::unreachable())?;
            return Ok(Some(keys));
        };
        let keys = KeySet::decode(&raw)
            .map_err(|_| "the group history key in the keychain is malformed".to_string())?;
        if keys.prev.is_some() {
            return self.finish_rotation(keys).map(Some);
        }
        Ok(Some(keys))
    }

    fn read(&self, keys: &KeySet, stem: &str) -> Result<Vec<HistoryMsg>, String> {
        let path = self.path(stem);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("a group history file cannot be read: {}", e.kind())),
        };
        let damaged = || {
            "this group's history does not open (changed, moved, or sealed under another key)"
                .to_string()
        };
        if !meta.is_file() || meta.len() as usize > MAX_FILE_BYTES * 2 {
            return Err(damaged());
        }
        let bytes = std::fs::read(&path)
            .map_err(|e| format!("a group history file cannot be read: {}", e.kind()))?;
        let plain = open_in(&DOMAIN, keys, stem, &bytes).ok_or_else(damaged)?;
        serde_json::from_slice(&plain).map_err(|_| damaged())
    }

    fn write(&self, key: &KeyGen, stem: &str, msgs: &[HistoryMsg]) -> Result<(), String> {
        create_private_dir(&self.dir)?;
        let plain = Zeroizing::new(serde_json::to_vec(msgs).map_err(|e| e.to_string())?);
        let sealed = seal_in(&DOMAIN, key, stem, &plain)
            .map_err(|_| "the group history could not be sealed".to_string())?;
        let path = self.path(stem);
        let staged = crate::atomic_file::stage_secret(&path, &sealed)
            .map_err(|e| format!("the group history could not be written: {}", e.kind()))?;
        crate::atomic_file::commit_staged(&staged, &path)
            .map_err(|e| format!("the group history could not be written: {}", e.kind()))
    }

    /// Reseal every file still under `keys.prev`, then drop it from the keyring.
    fn finish_rotation(&self, keys: KeySet) -> Result<KeySet, String> {
        if let Some(prev) = &keys.prev {
            for stem in self.stems()? {
                let bytes = std::fs::read(self.path(&stem))
                    .map_err(|e| format!("a group history file cannot be read: {}", e.kind()))?;
                if file_gen_in(&DOMAIN, &bytes) == Some(prev.gen) {
                    let msgs = self.read(&keys, &stem)?;
                    self.write(&keys.cur, &stem, &msgs)?;
                }
            }
        }
        let done = KeySet {
            cur: keys.cur,
            prev: None,
        };
        self.keyring
            .set(KEY_ACCOUNT, &done.encode())
            .map_err(|_| Self::unreachable())?;
        Ok(done)
    }

    /// Messages of `group` older than `before_ts` (all when `None`): the newest `limit`, oldest
    /// first. A run of messages with the page's oldest time is never split, so paging by time
    /// loses nothing.
    pub fn load(
        &self,
        group: &str,
        before_ts: Option<u64>,
        limit: u32,
    ) -> Result<HistoryPage, String> {
        let stem = stem(group)?;
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        let Some(keys) = self.keys(false)? else {
            return Ok(HistoryPage {
                messages: Vec::new(),
                more: false,
            });
        };
        let mut msgs = self.read(&keys, &stem)?;
        if let Some(before) = before_ts {
            msgs.retain(|m| m.ts < before);
        }
        let limit = limit.clamp(1, MAX_PAGE) as usize;
        let mut start = msgs.len().saturating_sub(limit);
        while start > 0 && msgs[start - 1].ts == msgs[start].ts {
            start -= 1;
        }
        Ok(HistoryPage {
            more: start > 0,
            messages: msgs.split_off(start),
        })
    }

    /// Add `messages` to `group` (dedup by id, time order, the per-group cap).
    pub fn append(&self, group: &str, messages: Vec<HistoryMsg>) -> Result<(), String> {
        let stem = stem(group)?;
        messages.iter().try_for_each(check_msg)?;
        if messages.is_empty() {
            return Ok(());
        }
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        self.append_locked(&stem, messages).map(|_| ())
    }

    fn append_locked(
        &self,
        stem: &str,
        messages: Vec<HistoryMsg>,
    ) -> Result<Vec<HistoryMsg>, String> {
        let keys = self.keys(true)?.ok_or_else(Self::unreachable)?;
        let merged = merge(self.read(&keys, stem)?, messages);
        self.write(&keys.cur, stem, &merged)?;
        Ok(merged)
    }

    /// Erase one group (its file, then a key rotation) or, with `None`, every group and the key.
    pub fn erase(&self, group: Option<&str>) -> Result<(), String> {
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        let remove = |p: PathBuf| match std::fs::remove_file(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!(
                "a group history file could not be removed: {}",
                e.kind()
            )),
            _ => Ok(()),
        };
        let Some(group) = group else {
            for s in self.stems()? {
                remove(self.path(&s))?;
            }
            return self
                .keyring
                .delete(KEY_ACCOUNT)
                .map_err(|_| Self::unreachable());
        };
        let stem = stem(group)?;
        let Some(keys) = self.keys(false)? else {
            return Ok(());
        };
        remove(self.path(&stem))?;
        if self.stems()?.is_empty() {
            return self
                .keyring
                .delete(KEY_ACCOUNT)
                .map_err(|_| Self::unreachable());
        }
        let next = keys
            .cur
            .gen
            .checked_add(1)
            .ok_or("the key generation is exhausted")?;
        let rotating = KeySet {
            cur: KeyGen::mint(next),
            prev: Some(keys.cur),
        };
        self.keyring
            .set(KEY_ACCOUNT, &rotating.encode())
            .map_err(|_| Self::unreachable())?;
        self.finish_rotation(rotating).map(|_| ())
    }

    /// Import the legacy localStorage value (`{ "<group id>": GroupMessage[] }`). Groups with a bad
    /// id and malformed messages are left out; every group written is reopened and compared before
    /// this answers, so the caller removes the legacy value only after a verified import.
    pub fn import_legacy(&self, json: &str) -> Result<ImportReport, String> {
        if json.len() > MAX_IMPORT_BYTES {
            return Err("the earlier group history is too large to import".into());
        }
        let parsed: serde_json::Map<String, serde_json::Value> = serde_json::from_str(json)
            .map_err(|_| "the earlier group history is not readable JSON".to_string())?;
        let mut report = ImportReport {
            groups: 0,
            messages: 0,
        };
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        for (group, entries) in parsed {
            let Ok(stem) = stem(&group) else { continue };
            let msgs: Vec<HistoryMsg> = entries
                .as_array()
                .map(|a| a.iter().filter_map(|v| legacy_msg(&group, v)).collect())
                .unwrap_or_default();
            if msgs.is_empty() {
                continue;
            }
            let count = msgs.len() as u32;
            let written = self.append_locked(&stem, msgs)?;
            let keys = self.keys(false)?.ok_or_else(Self::unreachable)?;
            if self.read(&keys, &stem)? != written {
                return Err("the imported group history did not reopen as written".into());
            }
            report.groups += 1;
            report.messages += count;
        }
        Ok(report)
    }
}

/// One legacy `GroupMessage`, or `None` when it is malformed or names another group.
fn legacy_msg(group: &str, v: &serde_json::Value) -> Option<HistoryMsg> {
    let o = v.as_object()?;
    let s = |k: &str| o.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let n = |k: &str| o.get(k).and_then(|x| x.as_u64());
    if o.get("groupId").is_some_and(|g| g.as_str() != Some(group)) {
        return None;
    }
    let ts = n("ts")?;
    let m = HistoryMsg {
        id: s("id")?,
        sender: s("sender")?,
        body: s("body")?,
        ts,
        sent_at: n("sentAt"),
        received_at: n("receivedAt").unwrap_or(ts),
    };
    check_msg(&m).ok()?;
    Some(m)
}

fn create_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| {
        format!(
            "the group history folder could not be created: {}",
            e.kind()
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

// ------------------------------------------------------------------------------ commands

/// Run `f` on the store off the main thread. `gated` commands refuse while [`FLAG`] is off; an
/// erase is never gated, so sign-out always wipes.
fn with_store<T: Send + 'static>(
    app: tauri::AppHandle,
    gated: bool,
    f: impl FnOnce(&GroupsHistoryStore<'_>) -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, String>> {
    crate::blocking::off_main(move || {
        if gated && !flag_on(std::env::var(FLAG).ok().as_deref()) {
            return Err(format!(
                "sealed group history is off on this device ({FLAG}); history is kept for this session only"
            ));
        }
        use tauri::Manager;
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join(HISTORY_DIR);
        let keyring = crate::custody::OsKeyring::legacy();
        f(&GroupsHistoryStore::new(dir, &keyring))
    })
}

/// **groups_history_load**: a page of one group's retained messages, oldest first. Data source:
/// `<app data>/groups-history/g-<group>.sealed`, opened with the key in the OS keyring.
#[tauri::command]
pub async fn groups_history_load(
    app: tauri::AppHandle,
    group: String,
    before_ts: Option<u64>,
    limit: u32,
) -> Result<HistoryPage, String> {
    with_store(app, true, move |s| s.load(&group, before_ts, limit)).await
}

/// **groups_history_append**: seal messages the webview drained from `groups_messages` (or its
/// own sent echo) into the group's file.
#[tauri::command]
pub async fn groups_history_append(
    app: tauri::AppHandle,
    group: String,
    messages: Vec<HistoryMsg>,
) -> Result<(), String> {
    with_store(app, true, move |s| s.append(&group, messages)).await
}

/// **groups_history_erase**: erase one group's history, or every group's and the key (`None`,
/// called by sign-out).
#[tauri::command]
pub async fn groups_history_erase(
    app: tauri::AppHandle,
    group: Option<String>,
) -> Result<(), String> {
    with_store(app, false, move |s| s.erase(group.as_deref())).await
}

/// **groups_history_import_legacy**: move the 0.5.x localStorage history into the sealed store.
#[tauri::command]
pub async fn groups_history_import_legacy(
    app: tauri::AppHandle,
    json: String,
) -> Result<ImportReport, String> {
    with_store(app, true, move |s| s.import_legacy(&json)).await
}

#[cfg(test)]
#[path = "groups_history_tests.rs"]
mod tests;
