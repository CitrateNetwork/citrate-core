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
//! (APFS blocks, a snapshot) no longer opens with any key on this device. The steps are the ones
//! `hermes_history.rs` uses, so every crash point is recoverable:
//! 1. write `rotate.pending` (atomically, sealed under the current key), naming the group to erase;
//! 2. remove its file;
//! 3. keyring = {new, prev: old};
//! 4. reseal every file that opens under the new key (one that opens under no key stays as it is,
//!    unreadable, and never blocks the others);
//! 5. remove `rotate.pending` (while the key it is sealed under is still in the keyring);
//! 6. keyring = {new}.
//!
//! Messages that fall off the per-group cap are dropped from the file but not key-erased: old
//! blocks holding them open under the current key until the next erase rotates it (unlike
//! `hermes_history`, which rotates on eviction). Tracked for L9's `sealed_store` migration.
//!
//! Any command that finds `rotate.pending`, or a `prev` key, finishes the erase first, removing the
//! files the marker names before anything is resealed: a crash after step 1 can never leave a
//! deleted group's old key on the device or bring the group back under the new key. A marker that
//! does not open fails closed. Erasing every group (sign-out, L3 E4.3) removes every file, the
//! marker and the key itself. An OS backup taken earlier can hold both an old file and the old
//! keychain item (see `hermes_history.rs`); that is out of reach.
//!
//! **A removal that is owed (L4-WP08g).** Sign-out records that every group's history is to be
//! removed BEFORE the session is ended, in two places: a keyring item beside the history key
//! ([`OWED_ACCOUNT`]) and `removal.owed` in the folder (a plain record, no secret, written and
//! synced like the group files). It is owed if either says so: the keyring item covers a disk
//! record that was removed, the disk record covers a keychain that could not be reached. Anything
//! at the record's path counts (a link is never followed), and a keyring that cannot be read
//! refuses. While it is owed nothing is read, sealed or imported. Both records are removed only
//! after the key, the member record and every group file are seen to be gone, so a removal that
//! failed, or an app that stopped part way, is still owed at the next start and is finished before
//! any history opens ([`GroupsHistoryStore::settle_removal`], or the next claim). A folder put
//! where the disk record goes cannot be cleared by the store: the history is still removed, and
//! the store then stays closed until that folder is taken away by hand.
//!
//! **Whose history it is (L4-WP08g).** The history key's own keyring record holds a SHA-256 tag
//! of the signed-in member's authority subject in front of the key ([`RECORD_MAGIC`]). Whose the
//! history is therefore cannot change unless the key itself is replaced, and a record put in its
//! place without the key opens nothing. Nothing in the folder, and no other keyring item, says
//! whose the history is. At sign-in the member claims the history
//! ([`GroupsHistoryStore::claim`]): the same member keeps it (a session that ended by itself, then
//! the same member signing back in); a different member's claim removes everything first. Only a
//! key record in the form used before 0.6.2 (the bare key, no tag) is history sealed before this
//! record existed: it goes to the first member who signs in, and the claim rewrites it with the
//! tag. A claim with no key and no history mints the key with the tag at once, and a key minted
//! for the claimed member later in the run carries the tag too. The commands also refuse every
//! read and write until a member has claimed in this run of the app ([`SessionGate`]), so nothing
//! is read or sealed while nobody is signed in. One app identifier runs one instance (the
//! single-instance plugin); two instances over one folder are not supported.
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

/// Magic `CITRGHS\0`, label `citrate.core.groups-history.kek.v1` (kept with every other domain in
/// `lanes::l9::pqc_seal`).
const DOMAIN: SealDomain = crate::lanes::l9::pqc_seal::GROUPS_HISTORY;
const PREFIX: &str = "g-";
const EXT: &str = "sealed";
/// The erase marker (not `*.sealed`, so it is never listed as a group).
const PENDING_FILE: &str = "rotate.pending";
/// The AAD name the erase marker is sealed under (not a group stem, so it can't pose as one).
const PENDING_STEM: &str = "rotate.pending";
/// The record that a removal of every group's history is owed (plain, no secret).
const OWED_FILE: &str = "removal.owed";
/// The keyring item, beside the history key, that says a removal of everything is owed.
pub const OWED_ACCOUNT: &str = "groups-history-removal-owed-v1";
/// A keyring item an earlier build of this work package kept beside the history key. Never read;
/// removed when seen. Whose the history is now lives in the key record itself.
pub const MEMBER_ACCOUNT: &str = "groups-history-member-v1";
/// The start of a key record that names its member: magic, the 64-character member tag, then the
/// key set. A record without it is the bare key set of a build before 0.6.2.
pub const RECORD_MAGIC: &[u8] = b"CGHM1\0";
const TAG_LEN: usize = 64;
/// A file an earlier build of this work package kept in the folder. Never read; removed when seen.
const STRAY_MEMBER_FILE: &str = "member";
const MEMBER_TAG_DOMAIN: &[u8] = b"citrate.core.groups-history.member.v1\0";
const OWED: &str =
    "group history on this device is waiting to be removed; it stays closed until that is done";
const NOT_CLAIMED: &str = "group history on this device is closed until a member is signed in";

/// What a member's claim at sign-in did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Claim {
    /// The history (if any) is this member's, or names no member yet: kept.
    Kept,
    /// A removal owed from an earlier sign-out was finished first.
    RemovedOwed,
    /// The history belonged to another member and was removed.
    RemovedOtherMember,
}

/// Open only while a member who claimed the history is signed in, in this run of the app.
pub struct SessionGate {
    open: std::sync::atomic::AtomicBool,
    /// What `open` was when the removal began, for a sign-out that did not end the session.
    before: std::sync::atomic::AtomicBool,
    /// A removal was already owed when this one began (or that could not be told): calling this
    /// one off clears nothing and opens nothing.
    already_owed: std::sync::atomic::AtomicBool,
    /// The tag of the member who claimed in this run, so a key minted later carries it.
    member: Mutex<Option<String>>,
}

impl SessionGate {
    pub const fn new() -> Self {
        Self {
            open: std::sync::atomic::AtomicBool::new(false),
            before: std::sync::atomic::AtomicBool::new(false),
            already_owed: std::sync::atomic::AtomicBool::new(false),
            member: Mutex::new(None),
        }
    }
    /// The tag of the member who claimed in this run, if any.
    pub fn member_tag(&self) -> Option<String> {
        self.member.lock().ok().and_then(|m| m.clone())
    }
    fn set_member_tag(&self, tag: Option<String>) {
        if let Ok(mut m) = self.member.lock() {
            *m = tag;
        }
    }
    pub fn is_open(&self) -> bool {
        self.open.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub fn open(&self) {
        self.open.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    pub fn close(&self) {
        self.open.store(false, std::sync::atomic::Ordering::SeqCst);
    }
    /// Sign-out begins: closed at once.
    pub fn begin_removal(&self) {
        let was = self.open.swap(false, std::sync::atomic::Ordering::SeqCst);
        self.before.store(was, std::sync::atomic::Ordering::SeqCst);
    }
    /// Whether a removal was already owed when the one in progress began.
    pub fn note_already_owed(&self, already: bool) {
        self.already_owed
            .store(already, std::sync::atomic::Ordering::SeqCst);
    }
    pub fn already_owed(&self) -> bool {
        self.already_owed.load(std::sync::atomic::Ordering::SeqCst)
    }
    /// The session did not end: as it was before the removal began, unless a removal was owed
    /// before that (then it stays closed until that one is done).
    pub fn cancel_removal(&self) {
        let was = self.before.swap(false, std::sync::atomic::Ordering::SeqCst);
        let open = was && !self.already_owed();
        self.open.store(open, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Default for SessionGate {
    fn default() -> Self {
        Self::new()
    }
}

/// The gate of this process.
static GATE: SessionGate = SessionGate::new();

fn member_tag(member: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(MEMBER_TAG_DOMAIN);
    h.update(member.as_bytes());
    hex::encode(h.finalize())
}

#[cfg(test)]
thread_local! {
    /// Crash injection (tests only): stop an erase at the numbered point ([`CrashPoint`]); 0 = off.
    static CRASH_AT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// The points an erase can stop at, in order. Every one must leave a state the next command
/// recovers from (`every_crash_point_in_an_erase_is_recoverable`).
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum CrashPoint {
    MarkerWritten = 1,
    FileRemoved = 2,
    NewKeyStored = 3,
    FirstResealed = 4,
    AllResealed = 5,
    MarkerRemoved = 6,
    /// Erasing the last group: the key is deleted, the marker not yet removed.
    KeyDeleted = 7,
}

#[cfg(test)]
fn crash_point(at: CrashPoint) -> Result<(), String> {
    if CRASH_AT.with(|c| c.get()) == at as u8 {
        return Err(format!("injected crash: {at:?}"));
    }
    Ok(())
}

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

/// What `groups_history_import_legacy` answers, counted from the sealed files as they reopened
/// (not from the input): `messages + dropped + rejected` is every legacy entry read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    /// Groups whose file was written and reopened as written.
    pub groups: u32,
    /// Legacy messages now in the sealed store (verified by id after the reopen).
    pub messages: u32,
    /// Of `messages`, how many were already there before this import (a repeat import).
    pub already: u32,
    /// Valid legacy messages the per-group cap left out (the oldest go first).
    pub dropped: u32,
    /// Legacy entries refused: malformed, naming another group, a repeated id, or in a group
    /// whose id is not a group id.
    pub rejected: u32,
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

/// Merge `incoming` into `prior`: dedup by id (the first copy wins), keep the [`MAX_PER_GROUP`]
/// received last and at most [`MAX_FILE_BYTES`] of them, ordered by time then id. The cap goes by
/// receipt time, never by `ts`: `ts` can be the sender's claimed send time, and a sender's clock
/// must not decide which messages this device keeps (the same rule as the webview's cap).
pub fn merge(mut prior: Vec<HistoryMsg>, incoming: Vec<HistoryMsg>) -> Vec<HistoryMsg> {
    let mut seen: std::collections::HashSet<String> = prior.iter().map(|m| m.id.clone()).collect();
    for m in incoming {
        if seen.insert(m.id.clone()) {
            prior.push(m);
        }
    }
    prior.sort_by(|a, b| {
        a.received_at
            .cmp(&b.received_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut drop = prior.len().saturating_sub(MAX_PER_GROUP);
    // The exact serialized size (escapes included): each message plus its comma, plus the brackets.
    let sizes: Vec<usize> = prior
        .iter()
        .map(|m| json_len(m).saturating_add(1))
        .collect();
    let mut total: usize = sizes[drop..]
        .iter()
        .fold(1usize, |t, n| t.saturating_add(*n));
    while total > MAX_FILE_BYTES && drop < prior.len() {
        total = total.saturating_sub(sizes[drop]);
        drop += 1;
    }
    let mut kept = prior.split_off(drop);
    kept.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.id.cmp(&b.id)));
    kept
}

/// How many bytes `serde_json` writes for `v` (`usize::MAX` if it cannot, so it is dropped).
fn json_len<T: Serialize>(v: &T) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(b.len());
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut c = Count(0);
    match serde_json::to_writer(&mut c, v) {
        Ok(()) => c.0,
        Err(_) => usize::MAX,
    }
}

/// Serializes every read-modify-write in this process.
static STORE_LOCK: Mutex<()> = Mutex::new(());

/// The sealed group history under one folder, keyed from `keyring`.
pub struct GroupsHistoryStore<'a> {
    dir: PathBuf,
    keyring: &'a dyn Keyring,
    /// The tag of the member who claimed in this run of the app; a key minted while it is set
    /// names that member.
    member: Option<String>,
}

/// The history key record: the key set, and the tag of the member it belongs to (`None` for a
/// record in the form used before 0.6.2).
struct KeyRecord {
    keys: KeySet,
    member: Option<String>,
}

fn malformed_key() -> String {
    "the group history key in the keychain is malformed".into()
}

fn encode_record(keys: &KeySet, member: Option<&str>) -> Zeroizing<Vec<u8>> {
    let inner = keys.encode();
    let Some(tag) = member else {
        return inner;
    };
    let mut out = Zeroizing::new(Vec::with_capacity(
        RECORD_MAGIC.len() + TAG_LEN + inner.len(),
    ));
    out.extend_from_slice(RECORD_MAGIC);
    out.extend_from_slice(tag.as_bytes());
    out.extend_from_slice(&inner);
    out
}

fn decode_record(b: &[u8]) -> Result<KeyRecord, String> {
    let Some(rest) = b.strip_prefix(RECORD_MAGIC) else {
        let keys = KeySet::decode(b).map_err(|_| malformed_key())?;
        return Ok(KeyRecord { keys, member: None });
    };
    if rest.len() < TAG_LEN {
        return Err(malformed_key());
    }
    let (tag, key) = rest.split_at(TAG_LEN);
    if !tag.iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(malformed_key());
    }
    let keys = KeySet::decode(key).map_err(|_| malformed_key())?;
    let member = String::from_utf8(tag.to_vec()).map_err(|_| malformed_key())?;
    Ok(KeyRecord {
        keys,
        member: Some(member),
    })
}

impl<'a> GroupsHistoryStore<'a> {
    pub fn new(dir: impl Into<PathBuf>, keyring: &'a dyn Keyring) -> Self {
        Self {
            dir: dir.into(),
            keyring,
            member: None,
        }
    }

    /// The store as seen by the member who claimed in this run (that member's tag).
    pub fn with_member_tag(mut self, tag: Option<String>) -> Self {
        self.member = tag;
        self
    }

    /// The key record, or `None` when the keyring holds none.
    fn record(&self) -> Result<Option<KeyRecord>, String> {
        let stored = self
            .keyring
            .get(KEY_ACCOUNT)
            .map_err(|_| Self::unreachable())?;
        match stored.map(Zeroizing::new) {
            None => Ok(None),
            Some(raw) => decode_record(&raw).map(Some),
        }
    }

    fn put_record(&self, keys: &KeySet, member: Option<&str>) -> Result<(), String> {
        self.keyring
            .set(KEY_ACCOUNT, &encode_record(keys, member))
            .map_err(|_| Self::unreachable())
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

    /// The key; minted only when `mint` and no group file exists.
    fn keys(&self, mint: bool) -> Result<Option<KeySet>, String> {
        self.keys_and_member(mint).map(|r| r.map(|r| r.keys))
    }

    /// The key record; a key is minted only when `mint` and no group file exists, naming the
    /// member this store was opened for. A `{cur, prev}` record (an erase that stopped during its
    /// reseal) is finished first.
    fn keys_and_member(&self, mint: bool) -> Result<Option<KeyRecord>, String> {
        let Some(rec) = self.record()? else {
            if !self.stems()?.is_empty() {
                return Err(
                    "group history exists but its key is not in the keychain; it cannot be opened"
                        .into(),
                );
            }
            if !mint {
                return Ok(None);
            }
            // No key and no group file: a marker left here names nothing that exists and no key
            // opens it, so it goes before a key is minted (it would otherwise close the store).
            remove_if_present(&self.pending_path())?;
            let keys = KeySet {
                cur: KeyGen::mint(1),
                prev: None,
            };
            self.put_record(&keys, self.member.as_deref())?;
            return Ok(Some(KeyRecord {
                keys,
                member: self.member.clone(),
            }));
        };
        if rec.keys.prev.is_some() || self.pending_path().exists() {
            // An interrupted erase: the file it named goes first, before anything is resealed.
            for stem in self.read_erase_marker(&rec.keys)? {
                remove_if_present(&self.path(&stem))?;
            }
            let keys = self.finish_erase(rec.keys, rec.member.as_deref())?;
            return Ok(Some(KeyRecord {
                keys,
                member: rec.member,
            }));
        }
        Ok(Some(rec))
    }

    fn pending_path(&self) -> PathBuf {
        self.dir.join(PENDING_FILE)
    }

    fn owed_path(&self) -> PathBuf {
        self.dir.join(OWED_FILE)
    }

    /// Whether anything at all is at the disk record's path. A link is not followed, and a path
    /// that cannot be looked at counts as there.
    fn owed_on_disk(&self) -> bool {
        !matches!(
            std::fs::symlink_metadata(self.owed_path()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound
        )
    }

    /// Whether a removal of everything is owed: the disk record or the keyring item says so. A
    /// keyring that cannot be read is an error, and the caller refuses.
    fn removal_owed(&self) -> Result<bool, String> {
        if self.owed_on_disk() {
            return Ok(true);
        }
        self.keyring
            .get(OWED_ACCOUNT)
            .map(|v| v.is_some())
            .map_err(|_| Self::unreachable())
    }

    fn refuse_if_owed(&self) -> Result<(), String> {
        if self.removal_owed()? {
            return Err(OWED.into());
        }
        Ok(())
    }

    /// Write the disk record, synced with its folder. Whatever is at the path is replaced, never
    /// written through.
    fn write_owed_on_disk(&self) -> Result<(), String> {
        let failed = |e: std::io::Error| {
            format!(
                "the group history removal could not be recorded: {}",
                e.kind()
            )
        };
        create_private_dir(&self.dir)?;
        let path = self.owed_path();
        let staged = crate::atomic_file::stage_secret(&path, b"1\n").map_err(failed)?;
        crate::atomic_file::commit_staged(&staged, &path).map_err(failed)
    }

    /// Record in both places that a removal is owed. It is recorded when either write landed.
    fn write_owed(&self) -> Result<(), String> {
        let in_keyring = self.keyring.set(OWED_ACCOUNT, b"1").is_ok();
        match self.write_owed_on_disk() {
            Ok(()) => Ok(()),
            Err(_) if in_keyring => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Sign-out is about to end the session: record that every group's history is to be removed.
    /// From here the store is closed until the removal is done or called off. `Ok(true)` when a
    /// removal was already owed before this call (or that could not be told): the caller must not
    /// call such a removal off.
    pub fn mark_removal_owed(&self) -> Result<bool, String> {
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        let already = self.removal_owed().unwrap_or(true);
        self.write_owed()?;
        Ok(already)
    }

    /// The session did not end. Clears the records this sign-out wrote; when a removal was
    /// `already` owed before it began, nothing is cleared and it stays owed.
    pub fn cancel_removal(&self, already: bool) -> Result<(), String> {
        if already {
            return Ok(());
        }
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        self.clear_owed()
    }

    /// Remove both records of an owed removal; the keyring item first, so a stop in between
    /// leaves it owed.
    fn clear_owed(&self) -> Result<(), String> {
        self.keyring
            .delete(OWED_ACCOUNT)
            .map_err(|_| Self::unreachable())?;
        remove_if_present(&self.owed_path())
    }

    /// Finish a removal that is owed. `Ok(true)` when one was owed and is now done, `Ok(false)`
    /// when nothing was owed; an error leaves it owed and the store closed.
    pub fn settle_removal(&self) -> Result<bool, String> {
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        if !self.removal_owed()? {
            return Ok(false);
        }
        self.erase_all_locked().map(|()| true)
    }

    /// Remove the key, the member record, every group file and the erase marker, look that they
    /// are gone, and only then remove the records that the removal is owed.
    fn erase_all_locked(&self) -> Result<(), String> {
        // The key goes first: if this stops part way, the files left behind have no key and
        // are refused (never served, never sealed over), and the next erase-all removes them.
        self.keyring
            .delete(KEY_ACCOUNT)
            .map_err(|_| Self::unreachable())?;
        self.keyring
            .delete(MEMBER_ACCOUNT)
            .map_err(|_| Self::unreachable())?;
        for s in self.stems()? {
            remove_if_present(&self.path(&s))?;
        }
        remove_if_present(&self.pending_path())?;
        remove_if_present(&self.dir.join(STRAY_MEMBER_FILE))?;
        let left = |account: &str| -> Result<bool, String> {
            self.keyring
                .get(account)
                .map(|v| v.is_some())
                .map_err(|_| Self::unreachable())
        };
        if left(KEY_ACCOUNT)? || left(MEMBER_ACCOUNT)? || !self.stems()?.is_empty() {
            return Err("group history on this device was not fully removed".into());
        }
        self.clear_owed()
    }

    /// A member signed in. Finishes a removal that is owed, removes the history when it belongs
    /// to another member, and records this member in the key record. An error leaves the store
    /// closed.
    pub fn claim(&self, member: &str) -> Result<Claim, String> {
        if member.is_empty() || member.len() > MAX_ID_BYTES {
            return Err("a member is needed to open group history".into());
        }
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        let mut done = Claim::Kept;
        if self.removal_owed()? {
            self.erase_all_locked()?;
            done = Claim::RemovedOwed;
        }
        // Nothing in the folder, and no item beside the key, says whose the history is; what an
        // earlier build left there is not read.
        remove_if_present(&self.dir.join(STRAY_MEMBER_FILE))?;
        let want = member_tag(member);
        let fresh = || KeySet {
            cur: KeyGen::mint(1),
            prev: None,
        };
        if self.record()?.is_none() {
            // Group files with no key are refused and never minted over; with none, the key is
            // minted now so that it names this member from the start.
            if self.stems()?.is_empty() {
                remove_if_present(&self.pending_path())?;
                self.put_record(&fresh(), Some(&want))?;
            }
            return Ok(done);
        }
        let rec = self.keys_and_member(false)?.ok_or_else(Self::unreachable)?;
        match rec.member.as_deref() {
            Some(have) if have == want => Ok(done),
            // A record in the form used before 0.6.2 (no member): it becomes this member's.
            None => {
                self.put_record(&rec.keys, Some(&want))?;
                Ok(done)
            }
            Some(_) => {
                // Another member's: the intent is recorded before anything goes.
                self.write_owed()?;
                self.erase_all_locked()?;
                self.put_record(&fresh(), Some(&want))?;
                Ok(Claim::RemovedOtherMember)
            }
        }
    }

    /// Erase step 1: record, sealed under the current key and written atomically, which group
    /// files this erase removes.
    fn write_erase_marker(&self, keys: &KeySet, stems: &[String]) -> Result<(), String> {
        create_private_dir(&self.dir)?;
        let plain = Zeroizing::new(serde_json::to_vec(stems).map_err(|e| e.to_string())?);
        let sealed = seal_in(&DOMAIN, &keys.cur, PENDING_STEM, &plain)
            .map_err(|_| "the group history could not be erased".to_string())?;
        let path = self.pending_path();
        let staged = crate::atomic_file::stage_secret(&path, &sealed)
            .map_err(|e| format!("the group history could not be erased: {}", e.kind()))?;
        crate::atomic_file::commit_staged(&staged, &path)
            .map_err(|e| format!("the group history could not be erased: {}", e.kind()))
    }

    /// The group files an interrupted erase named ([] when there is no marker). A marker that does
    /// not open, or names anything but a group file, fails closed: resealing without knowing what
    /// was being erased could bring an erased group back.
    fn read_erase_marker(&self, keys: &KeySet) -> Result<Vec<String>, String> {
        let bytes = match std::fs::read(self.pending_path()) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("the group history cannot be read: {}", e.kind())),
        };
        let damaged = || {
            "an interrupted erase left a record that does not open; group history stays closed"
                .to_string()
        };
        let plain = open_in(&DOMAIN, keys, PENDING_STEM, &bytes).ok_or_else(damaged)?;
        let stems: Vec<String> = serde_json::from_slice(&plain).map_err(|_| damaged())?;
        if !stems
            .iter()
            .all(|s| s.strip_prefix(PREFIX).is_some_and(valid_group_id))
        {
            return Err(damaged());
        }
        Ok(stems)
    }

    fn read(&self, keys: &KeySet, stem: &str) -> Result<Vec<HistoryMsg>, String> {
        self.read_typed(keys, stem).map_err(|e| match e {
            ReadErr::Damaged => {
                "this group's history does not open (changed, moved, or sealed under another key)"
                    .to_string()
            }
            ReadErr::Io(m) => m,
        })
    }

    /// A group file's messages; `Damaged` when it does not open (no retry changes that), `Io` when
    /// the file could not be read (a retry may).
    fn read_typed(&self, keys: &KeySet, stem: &str) -> Result<Vec<HistoryMsg>, ReadErr> {
        let Some(bytes) = self.read_bytes(stem)? else {
            return Ok(Vec::new());
        };
        open_msgs(keys, stem, &bytes)
    }

    /// A group file's sealed bytes (`None` when absent). Anything but a regular file within the
    /// size cap (a symlink, a folder, an oversized file) is `Damaged`, never followed or read.
    fn read_bytes(&self, stem: &str) -> Result<Option<Vec<u8>>, ReadErr> {
        let io = |e: std::io::Error| {
            ReadErr::Io(format!("a group history file cannot be read: {}", e.kind()))
        };
        let path = self.path(stem);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e)),
        };
        if !meta.is_file() || meta.len() as usize > MAX_FILE_BYTES * 2 {
            return Err(ReadErr::Damaged);
        }
        std::fs::read(&path).map(Some).map_err(io)
    }

    fn write(&self, key: &KeyGen, stem: &str, msgs: &[HistoryMsg]) -> Result<(), String> {
        create_private_dir(&self.dir)?;
        // Sized exactly first, so the plaintext buffer never reallocates and leaves no unzeroized
        // copy of a message body behind in freed memory.
        let len = json_len(&msgs);
        if len > MAX_FILE_BYTES {
            return Err("the group history is too large to keep".into());
        }
        let mut plain = Zeroizing::new(Vec::with_capacity(len));
        serde_json::to_writer(&mut *plain, msgs).map_err(|e| e.to_string())?;
        let sealed = seal_in(&DOMAIN, key, stem, &plain)
            .map_err(|_| "the group history could not be sealed".to_string())?;
        let path = self.path(stem);
        let staged = crate::atomic_file::stage_secret(&path, &sealed)
            .map_err(|e| format!("the group history could not be written: {}", e.kind()))?;
        crate::atomic_file::commit_staged(&staged, &path)
            .map_err(|e| format!("the group history could not be written: {}", e.kind()))
    }

    /// Erase steps 3 to 6: reseal every group file under a key the erased file never had, then
    /// forget the previous key. A file that opens under no key is left as it is (unreadable): it
    /// never blocks the others, and retiring the key cannot lose what no key opens. A file that
    /// could not be READ stops the erase (a retry may read it), and the next command resumes.
    fn finish_erase(&self, keys: KeySet, member: Option<&str>) -> Result<KeySet, String> {
        let keys = if keys.prev.is_some() {
            keys
        } else {
            let next = keys
                .cur
                .gen
                .checked_add(1)
                .ok_or("the key generation is exhausted")?;
            let rotating = KeySet {
                cur: KeyGen::mint(next),
                prev: Some(keys.cur),
            };
            self.put_record(&rotating, member)?;
            #[cfg(test)]
            crash_point(CrashPoint::NewKeyStored)?;
            rotating
        };
        #[cfg(test)]
        let mut resealed = 0usize;
        for stem in self.stems()? {
            let bytes = match self.read_bytes(&stem) {
                Ok(Some(b)) => b,
                Ok(None) | Err(ReadErr::Damaged) => continue,
                Err(ReadErr::Io(m)) => return Err(m),
            };
            if file_gen_in(&DOMAIN, &bytes) == Some(keys.cur.gen) {
                continue;
            }
            match open_msgs(&keys, &stem, &bytes) {
                Ok(msgs) => self.write(&keys.cur, &stem, &msgs)?,
                Err(ReadErr::Damaged) => continue,
                Err(ReadErr::Io(m)) => return Err(m),
            }
            #[cfg(test)]
            {
                resealed += 1;
                if resealed == 1 {
                    crash_point(CrashPoint::FirstResealed)?;
                }
            }
        }
        #[cfg(test)]
        crash_point(CrashPoint::AllResealed)?;
        remove_if_present(&self.pending_path())?;
        #[cfg(test)]
        crash_point(CrashPoint::MarkerRemoved)?;
        let done = KeySet {
            cur: keys.cur,
            prev: None,
        };
        self.put_record(&done, member)?;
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
        self.refuse_if_owed()?;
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
        if messages.len() > MAX_PER_GROUP {
            return Err("too many messages in one append".into());
        }
        messages.iter().try_for_each(check_msg)?;
        if messages.is_empty() {
            return Ok(());
        }
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        self.refuse_if_owed()?;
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
        let Some(group) = group else {
            return self.erase_all_locked();
        };
        let stem = stem(group)?;
        self.refuse_if_owed()?;
        let Some(rec) = self.keys_and_member(false)? else {
            return Ok(());
        };
        if !self.path(&stem).exists() {
            return Ok(());
        }
        let keys = rec.keys;
        // Step 1: the intent is durable before the file goes.
        self.write_erase_marker(&keys, std::slice::from_ref(&stem))?;
        #[cfg(test)]
        crash_point(CrashPoint::MarkerWritten)?;
        // Step 2.
        remove_if_present(&self.path(&stem))?;
        #[cfg(test)]
        crash_point(CrashPoint::FileRemoved)?;
        if self.stems()?.is_empty() && rec.member.is_none() {
            // Nothing left to reseal and no member named: the key itself goes, then the marker.
            // A record that names its member is rotated instead (below), so the member stays. If the delete fails,
            // the marker survives and the next command's recovery rotates the key away; if only
            // the marker removal fails, no key opens it and the next mint removes it.
            self.keyring
                .delete(KEY_ACCOUNT)
                .map_err(|_| Self::unreachable())?;
            #[cfg(test)]
            crash_point(CrashPoint::KeyDeleted)?;
            return remove_if_present(&self.pending_path());
        }
        self.finish_erase(keys, rec.member.as_deref()).map(|_| ())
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
            already: 0,
            dropped: 0,
            rejected: 0,
        };
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the store lock is poisoned")?;
        self.refuse_if_owed()?;
        for (group, entries) in parsed {
            let rows = entries.as_array().map(Vec::as_slice).unwrap_or_default();
            let Ok(stem) = stem(&group) else {
                report.rejected = report.rejected.saturating_add(count(rows.len()));
                continue;
            };
            // Valid rows, first copy of an id only (as `merge` keeps it).
            let mut ids = std::collections::HashSet::new();
            let mut msgs: Vec<HistoryMsg> = Vec::new();
            for v in rows {
                match legacy_msg(&group, v) {
                    Some(m) if ids.insert(m.id.clone()) => msgs.push(m),
                    _ => report.rejected = report.rejected.saturating_add(1),
                }
            }
            if msgs.is_empty() {
                continue;
            }
            let keys = self.keys(true)?.ok_or_else(Self::unreachable)?;
            let before: std::collections::HashSet<String> =
                self.read(&keys, &stem)?.into_iter().map(|m| m.id).collect();
            let written = self.append_locked(&stem, msgs.clone())?;
            let keys = self.keys(false)?.ok_or_else(Self::unreachable)?;
            let reopened = self.read(&keys, &stem)?;
            if reopened != written {
                return Err("the imported group history did not reopen as written".into());
            }
            let kept: std::collections::HashSet<&str> =
                reopened.iter().map(|m| m.id.as_str()).collect();
            for m in &msgs {
                if kept.contains(m.id.as_str()) {
                    report.messages = report.messages.saturating_add(1);
                    if before.contains(&m.id) {
                        report.already = report.already.saturating_add(1);
                    }
                } else {
                    report.dropped = report.dropped.saturating_add(1);
                }
            }
            report.groups += 1;
        }
        Ok(report)
    }
}

/// Open a group file's sealed bytes into its messages.
fn open_msgs(keys: &KeySet, stem: &str, bytes: &[u8]) -> Result<Vec<HistoryMsg>, ReadErr> {
    let plain = open_in(&DOMAIN, keys, stem, bytes).ok_or(ReadErr::Damaged)?;
    serde_json::from_slice(&plain).map_err(|_| ReadErr::Damaged)
}

/// Why a group file did not give its messages.
enum ReadErr {
    /// It does not open: wrong key, wrong name, a changed byte, or not a sealed file.
    Damaged,
    /// It could not be read from disk.
    Io(String),
}

/// Remove `path`; a missing file is fine.
fn remove_if_present(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!(
            "a group history file could not be removed: {}",
            e.kind()
        )),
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

/// Why a command is refused before it reaches the store, or `None`. Only `gated` commands (a
/// read, an append, an import) are refused: while [`FLAG`] is off, and until a member has claimed.
fn command_refusal(gated: bool, flag_on: bool, gate_open: bool) -> Option<String> {
    if !gated {
        return None;
    }
    if !flag_on {
        return Some(format!(
            "sealed group history is off on this device ({FLAG}); history is kept for this session only"
        ));
    }
    if !gate_open {
        return Some(NOT_CLAIMED.into());
    }
    None
}

/// Run `f` on the store off the main thread. `gated` commands refuse while [`FLAG`] is off and
/// until a member has claimed the history in this run of the app ([`SessionGate`]); an erase, a
/// removal record and a claim are never gated, so sign-out always wipes.
fn with_store<T: Send + 'static>(
    app: tauri::AppHandle,
    gated: bool,
    f: impl FnOnce(&GroupsHistoryStore<'_>) -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, String>> {
    crate::blocking::off_main(move || {
        if let Some(refused) = command_refusal(
            gated,
            flag_on(std::env::var(FLAG).ok().as_deref()),
            GATE.is_open(),
        ) {
            return Err(refused);
        }
        use tauri::Manager;
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join(HISTORY_DIR);
        let keyring = crate::custody::OsKeyring::legacy();
        f(&GroupsHistoryStore::new(dir, &keyring).with_member_tag(GATE.member_tag()))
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

/// **groups_history_removal_begin**: sign-out is about to end the session. Closes the history for
/// this run of the app and records that every group's history is to be removed.
///
/// Data source: the keyring item `groups-history-removal-owed-v1` and
/// `<app data>/groups-history/removal.owed`, both written by this command.
#[tauri::command]
pub async fn groups_history_removal_begin(app: tauri::AppHandle) -> Result<(), String> {
    // Closed first: even if nothing can be recorded, nothing more is read or sealed. Until the
    // store has answered, a removal counts as already owed, so a cancel clears nothing.
    GATE.begin_removal();
    GATE.note_already_owed(true);
    // Nothing minted from here on names the member who is signing out.
    GATE.set_member_tag(None);
    let already = with_store(app, false, |s| s.mark_removal_owed()).await?;
    GATE.note_already_owed(already);
    Ok(())
}

/// **groups_history_removal_cancel**: the session did not end. Clears the records this sign-out
/// wrote and leaves the history as open as it was; a removal owed since an earlier sign-out stays
/// owed and the history stays closed.
///
/// Data source: the keyring item `groups-history-removal-owed-v1` and
/// `<app data>/groups-history/removal.owed`, removed by this command.
#[tauri::command]
pub async fn groups_history_removal_cancel(app: tauri::AppHandle) -> Result<(), String> {
    let already = GATE.already_owed();
    with_store(app, false, move |s| s.cancel_removal(already)).await?;
    GATE.cancel_removal();
    Ok(())
}

/// **groups_history_removal_settle**: finish a removal that is owed (the app start, before any
/// history opens). `true` when one was owed and is now done.
///
/// Data source: the owed records (keyring item and `<app data>/groups-history/removal.owed`), the
/// group files, and the history key and member item in the OS keyring.
#[tauri::command]
pub async fn groups_history_removal_settle(app: tauri::AppHandle) -> Result<bool, String> {
    with_store(app, false, |s| s.settle_removal()).await
}

/// **groups_history_claim**: a member signed in. Finishes a removal that is owed, removes history
/// that belongs to another member, records this member, and opens the history for this run.
///
/// Data source: the keyring item `groups-history-member-v1` (a SHA-256 tag of the authority
/// subject the webview passes from the signed-in claim), the owed records and the history key.
#[tauri::command]
pub async fn groups_history_claim(app: tauri::AppHandle, member: String) -> Result<Claim, String> {
    let tag = member_tag(&member);
    match with_store(app, false, move |s| s.claim(&member)).await {
        Ok(c) => {
            GATE.set_member_tag(Some(tag));
            GATE.open();
            Ok(c)
        }
        Err(e) => {
            GATE.set_member_tag(None);
            GATE.close();
            Err(e)
        }
    }
}

#[cfg(test)]
#[path = "groups_history_tests.rs"]
mod tests;
