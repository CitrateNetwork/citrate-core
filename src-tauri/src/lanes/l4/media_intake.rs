//! 0.6.0 L4-WP18a (planset v060 L4 section 4, AR-E7.1, F-16): **media intake, sealed on this
//! device.** A file the member drops, pastes or picks into a chat is copied here, sealed, and named
//! by a random blob id. The chat keeps the id, the name, the kind and the sha256; the bytes never
//! sit in the webview's storage. Every file is accepted: nothing is refused for its type.
//!
//! **Crypto: reused, not invented.** Each file is sealed with the shipped at-rest envelope
//! [`crate::hermes_history::seal_in`] (a fresh AES-256-GCM DEK per file, wrapped under a KEK from an
//! ML-KEM-768 encapsulation to this device's key; HKDF-SHA256 with this store's own info string), as
//! `fl_datasets.rs` already uses it, under this store's own magic (`CITRMED\0`), HKDF info
//! (`citrate.core.media.kek.v1`) and keyring account ([`KEY_ACCOUNT`]). L9's `sealed_store` replaces
//! the envelope call once it is frozen (L4 section 3.2); L9's migration re-seals every `SealDomain`,
//! this one included. `hermes_history.rs` is not edited; only its `pub(crate)` items are used.
//!
//! **Files** (owner-only `0600` in a `0700` folder, written atomically):
//!
//! ```text
//! <app data>/media/m-<blob id>.sealed   the record: name, mime, sha256, size, and the path of a
//!                                        file kept by reference
//! <app data>/media/b-<blob id>.sealed   the content of a copied file (absent for a reference)
//! AAD = magic | version | key generation | "|" | "m-<blob id>" or "b-<blob id>"
//! ```
//!
//! The blob id is 16 random bytes as 32 lower-case hex characters. It is checked before any path is
//! built, so a name can never leave the folder. The AAD binds each file to its id: a file copied to
//! another id, or edited, does not open. The member's file name is inside the sealed record, never
//! in a file name.
//!
//! **Copy or reference.** A file up to [`COPY_LIMIT`] (owner answer L4-Q3: 512 MB) is copied and
//! sealed. A larger file picked from disk is kept by reference: its canonical path, size and sha256
//! are sealed in the record and no copy is made, and the returned [`MediaRef`] says so
//! (`byReference`). Opening a reference is refused with that reason: a file that large is never read
//! into memory here. Pasted or dropped bytes have no path, so over the limit they are refused with a
//! reason ("Add files" picks it from disk instead).
//!
//! **Where a path may point.** A picked path is canonicalized first (symlinks resolved), then refused
//! when it falls in a location no agent grant may be rooted in ([`crate::grant_deny`]: credentials,
//! keychains, browser profiles, system secrets, Citrate's own app data). Only regular files are read.
//!
//! **Delete.** Deleting a blob removes its two files. When the last blob goes, the key leaves the
//! keyring too, so old blocks of every deleted file (APFS, an SSD) no longer open with any key on
//! this device. While other blobs remain, an old block of a deleted blob stays sealed under the
//! current key; an OS backup taken earlier can hold both a file and the keychain item (see
//! `hermes_history.rs`). Retention follows the chat thread (L4-WP18 media GC,
//! `hermes_history::MediaGc`): erasing a conversation (one, by retention, by the cap) removes the
//! blobs only it referenced, and "Delete all" removes the key, then every blob.
//!
//! **Fail closed.** A file that does not open is never shown; blobs with no key in the keyring are
//! refused and a new key is never minted over them; an unreachable keyring refuses every read and
//! write. No key ever reaches the webview. Rule 3: nothing here signs or holds a wallet key.
//!
//! Rule 7: the data source of `media_intake_put` is the file the member picked (its path, read here)
//! or the bytes the webview read from a drop or paste (`DataTransfer`); the sha256 is computed here.
//! The data source of `media_intake_get` and `media_intake_delete` is this folder, opened with the
//! key in the OS keyring. No network.
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use crate::custody::Keyring;
use crate::hermes_history::{open_in, seal_in, KeyGen, KeySet, SealDomain};

/// The keyring account (legacy `ai.citrate.core` service) holding the media key.
pub const KEY_ACCOUNT: &str = "media-intake-key-v1";
/// The app-data folder holding the sealed files.
pub const MEDIA_DIR: &str = "media";
/// The largest file copied into the store, bytes (owner answer L4-Q3: 512 MB). Larger files picked
/// from disk are kept by reference.
pub const COPY_LIMIT: u64 = 512 * 1024 * 1024;
/// The longest file name kept, characters (longer names are cut, never refused).
pub const MAX_NAME_CHARS: usize = 255;
/// The longest mime type kept, bytes; anything longer or malformed becomes the generic type.
pub const MAX_MIME_BYTES: usize = 127;
/// L4-WP18i (lead decision 2026-12-15, 0.6.2 MEDIA): the most sealed media bytes kept on this
/// device, 5 GB. A put that would go over removes the oldest unpinned media first; pinned media is
/// never removed to make room.
pub const TOTAL_CAP: u64 = 5_000_000_000;
/// The feature flag (default on). Off, every put refuses and the chat keeps a file as a name only.
pub const FLAG: &str = "CITRATE_MEDIA_INTAKE";

/// Magic `CITRMED\0`, label `citrate.core.media.kek.v1` (kept with every other domain in
/// `lanes::l9::pqc_seal`).
const DOMAIN: SealDomain = crate::lanes::l9::pqc_seal::MEDIA_INTAKE;
const RECORD_PREFIX: &str = "m-";
const BLOB_PREFIX: &str = "b-";
const EXT: &str = "sealed";
const GENERIC_MIME: &str = "application/octet-stream";
/// The envelope's own bytes on top of the plaintext (header, KEM ciphertext, wrapped DEK, nonces,
/// tags), with room to spare. A sealed file larger than its plaintext limit plus this is damaged.
const SEAL_OVERHEAD: u64 = 64 * 1024;
/// The largest sealed record (its plaintext is a short JSON object).
const MAX_RECORD_BYTES: u64 = 64 * 1024;
const HASH_CHUNK: usize = 1024 * 1024;

/// What a put answers (FROZEN shape `MediaRef { blob_id, sha256, bytes }`, L4 section 3.1).
/// `by_reference` is additive: it is serialized only when true, so a copy has exactly the frozen
/// shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaRef {
    pub blob_id: String,
    /// Lower-case hex sha256 of the file's bytes.
    pub sha256: String,
    pub bytes: u64,
    /// The file was over [`COPY_LIMIT`]: kept by its path and sha256, not copied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_reference: bool,
    /// L4-WP18i: the blobs removed to stay under [`TOTAL_CAP`], oldest first. Additive: absent
    /// when nothing was removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evicted: Vec<String>,
}

/// L4-WP18i: how much sealed media this device keeps (`media_intake_usage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaUsage {
    /// The bytes of the sealed content files on disk.
    pub bytes: u64,
    /// The media kept (one per record; a file kept by reference counts with no bytes).
    pub items: u64,
    /// [`TOTAL_CAP`].
    pub cap: u64,
}

/// The sealed record of one blob.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    name: String,
    mime: String,
    sha256: String,
    bytes: u64,
    /// The canonical path of a file kept by reference; `None` for a copy.
    path: Option<String>,
    /// L4-WP18i: the member pinned it: never removed to make room. Absent in older records.
    #[serde(default)]
    pinned: bool,
}

/// The flag's value: on unless set to an off word.
pub fn flag_on(v: Option<&str>) -> bool {
    !matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

/// A blob id the store accepts: 32 lower-case hex characters. This is also the path-traversal
/// guard: no other string ever becomes part of a path.
pub fn valid_blob_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// A short, member-facing reason for a disk error.
pub fn io_reason(kind: std::io::ErrorKind) -> String {
    use std::io::ErrorKind as K;
    match kind {
        K::StorageFull => "disk full".into(),
        K::QuotaExceeded => "disk quota exceeded".into(),
        K::PermissionDenied => "permission denied".into(),
        K::ReadOnlyFilesystem => "the disk is read-only".into(),
        K::NotFound => "not found".into(),
        other => other.to_string(),
    }
}

/// The message a failed write carries; the chip shows it after "kept as a name only: ".
pub fn save_error(e: &std::io::Error) -> String {
    format!(
        "could not be saved on this device ({})",
        io_reason(e.kind())
    )
}

fn read_error(e: &std::io::Error) -> String {
    format!("the file could not be read ({})", io_reason(e.kind()))
}

/// The bidirectional formatting characters, which can make a name read as another (`gpj.exe`
/// shown as `exe.jpg`). They are dropped from a kept name.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The name as kept: trimmed and cut to [`MAX_NAME_CHARS`], "unnamed" when empty.
fn clean_name(name: &str) -> String {
    let n: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control() && !is_bidi_control(*c))
        .take(MAX_NAME_CHARS)
        .collect();
    if n.is_empty() {
        "unnamed".into()
    } else {
        n
    }
}

/// The mime as kept: a `type/subtype` token, lower-cased; anything else is the generic type. A
/// mime is a hint from the webview, never a reason to refuse.
fn clean_mime(mime: &str) -> String {
    let m = mime.trim().to_ascii_lowercase();
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&c))
    };
    match m.split_once('/') {
        Some((t, s)) if m.len() <= MAX_MIME_BYTES && token(t) && token(s) => m,
        _ => GENERIC_MIME.into(),
    }
}

fn random_id() -> String {
    let mut b = [0u8; 16];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// Bytes as decimal GB with one decimal ("4.8 GB").
fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

fn sha_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Serializes every write in this process (a put, a delete and the key's mint and erase).
static STORE_LOCK: Mutex<()> = Mutex::new(());

/// The sealed media under one folder, keyed from `keyring`.
pub struct MediaStore<'a> {
    dir: PathBuf,
    keyring: &'a dyn Keyring,
    copy_limit: u64,
    total_cap: u64,
}

impl<'a> MediaStore<'a> {
    pub fn new(dir: impl Into<PathBuf>, keyring: &'a dyn Keyring) -> Self {
        Self {
            dir: dir.into(),
            keyring,
            copy_limit: COPY_LIMIT,
            total_cap: TOTAL_CAP,
        }
    }

    /// A store with a smaller total cap, so a test can cross it without 5 GB of files.
    #[cfg(test)]
    pub(crate) fn with_total_cap(mut self, cap: u64) -> Self {
        self.total_cap = cap;
        self
    }

    /// A store with a smaller copy limit, so a test can cross it without a 512 MB file.
    #[cfg(test)]
    pub(crate) fn with_copy_limit(mut self, limit: u64) -> Self {
        self.copy_limit = limit;
        self
    }

    fn unreachable() -> String {
        "the keychain is not reachable; media stays closed".into()
    }

    fn path(&self, prefix: &str, id: &str) -> PathBuf {
        self.dir.join(format!("{prefix}{id}.{EXT}"))
    }

    /// Whether any sealed file is in the folder.
    fn any_file(&self) -> Result<bool, String> {
        let rd = match std::fs::read_dir(&self.dir) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => {
                return Err(format!(
                    "the media folder cannot be read ({})",
                    io_reason(e.kind())
                ))
            }
        };
        Ok(rd.filter_map(Result::ok).any(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".sealed"))
                .and_then(|s| {
                    s.strip_prefix(RECORD_PREFIX)
                        .or_else(|| s.strip_prefix(BLOB_PREFIX))
                })
                .is_some_and(valid_blob_id)
        }))
    }

    /// The key; minted only when `mint` and no sealed file exists.
    fn keys(&self, mint: bool) -> Result<Option<KeySet>, String> {
        let stored = self
            .keyring
            .get(KEY_ACCOUNT)
            .map_err(|_| Self::unreachable())?;
        let Some(raw) = stored.map(Zeroizing::new) else {
            if self.any_file()? {
                return Err(
                    "media exists on this device but its key is not in the keychain; it cannot be opened"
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
        KeySet::decode(&raw)
            .map(Some)
            .map_err(|_| "the media key in the keychain is malformed; media stays closed".into())
    }

    fn open_file(
        &self,
        keys: &KeySet,
        prefix: &str,
        id: &str,
        max: u64,
    ) -> Result<Zeroizing<Vec<u8>>, String> {
        let path = self.path(prefix, id);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err("that media is not on this device".into())
            }
            Err(e) => return Err(read_error(&e)),
        };
        let damaged =
            || "this media does not open (changed, moved, or sealed under another key)".to_string();
        if !meta.is_file() || meta.len() > max.saturating_add(SEAL_OVERHEAD) {
            return Err(damaged());
        }
        let bytes = std::fs::read(&path).map_err(|e| read_error(&e))?;
        open_in(&DOMAIN, keys, &format!("{prefix}{id}"), &bytes).ok_or_else(damaged)
    }

    fn write_file(&self, key: &KeyGen, prefix: &str, id: &str, plain: &[u8]) -> Result<(), String> {
        create_private_dir(&self.dir)?;
        let sealed = seal_in(&DOMAIN, key, &format!("{prefix}{id}"), plain)
            .map_err(|_| "the media could not be sealed".to_string())?;
        let path = self.path(prefix, id);
        let staged =
            crate::atomic_file::stage_secret(&path, &sealed).map_err(|e| save_error(&e))?;
        crate::atomic_file::commit_staged(&staged, &path).map_err(|e| save_error(&e))
    }

    /// Take in one file: exactly one of `path` (picked from disk) or `bytes` (a drop or paste).
    pub fn put(
        &self,
        name: &str,
        mime: &str,
        path: Option<&str>,
        bytes: Option<Vec<u8>>,
    ) -> Result<MediaRef, String> {
        let source = match (path, bytes) {
            (Some(p), None) => Source::Path(PathBuf::from(p)),
            (None, Some(b)) => Source::Bytes(Zeroizing::new(b)),
            _ => return Err("give the file's path or its bytes, not both and not neither".into()),
        };
        let name = clean_name(name);
        let mime = clean_mime(mime);
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the media store lock is poisoned")?;
        let keys = self
            .keys(true)?
            .ok_or_else(|| "the media key could not be made".to_string())?;
        let id = random_id();
        let (content, record) = match source {
            Source::Bytes(b) => {
                if b.len() as u64 > self.copy_limit {
                    return Err(format!(
                        "this file is larger than the {} MB copy limit; use Add files to keep it by reference",
                        self.copy_limit / (1024 * 1024)
                    ));
                }
                let sha256 = sha_hex(&b);
                let bytes = b.len() as u64;
                (
                    Some(b),
                    Record {
                        name,
                        mime,
                        sha256,
                        bytes,
                        path: None,
                        pinned: false,
                    },
                )
            }
            Source::Path(p) => self.read_source(&p, name, mime)?,
        };
        if let Some(c) = &content {
            self.write_file(&keys.cur, BLOB_PREFIX, &id, c)?;
        }
        let plain = Zeroizing::new(serde_json::to_vec(&record).map_err(|e| e.to_string())?);
        if let Err(e) = self.write_file(&keys.cur, RECORD_PREFIX, &id, &plain) {
            let _ = std::fs::remove_file(self.path(BLOB_PREFIX, &id));
            return Err(e);
        }
        let evicted = match self.make_room(&keys, &id) {
            Ok(ev) => ev,
            Err(e) => {
                let _ = std::fs::remove_file(self.path(BLOB_PREFIX, &id));
                let _ = std::fs::remove_file(self.path(RECORD_PREFIX, &id));
                return Err(e);
            }
        };
        Ok(MediaRef {
            blob_id: id,
            sha256: record.sha256,
            bytes: record.bytes,
            by_reference: record.path.is_some(),
            evicted,
        })
    }

    /// This store's sealed files in the folder: (id, is content file, size, last write).
    fn sealed_files(&self) -> Result<Vec<(String, bool, u64, std::time::SystemTime)>, String> {
        let unreadable = |e: std::io::Error| {
            format!("the media folder cannot be read ({})", io_reason(e.kind()))
        };
        let rd = match std::fs::read_dir(&self.dir) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(unreadable(e)),
        };
        let mut out = Vec::new();
        for e in rd.filter_map(Result::ok) {
            let name = e.file_name();
            let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".sealed")) else {
                continue;
            };
            let (id, content) = match (
                stem.strip_prefix(BLOB_PREFIX),
                stem.strip_prefix(RECORD_PREFIX),
            ) {
                (Some(id), _) => (id, true),
                (_, Some(id)) => (id, false),
                _ => continue,
            };
            if !valid_blob_id(id) {
                continue;
            }
            let m = e.metadata().map_err(unreadable)?;
            let at = m.modified().map_err(unreadable)?;
            out.push((id.to_string(), content, m.len(), at));
        }
        Ok(out)
    }

    /// L4-WP18i: how much sealed media is kept. Data source: the sizes of this store's files.
    pub fn usage(&self) -> Result<MediaUsage, String> {
        let files = self.sealed_files()?;
        Ok(MediaUsage {
            bytes: files.iter().filter(|f| f.1).map(|f| f.2).sum(),
            items: files.iter().filter(|f| !f.1).count() as u64,
            cap: self.total_cap,
        })
    }

    /// Under the store lock, after `new_id` was written: remove the oldest unpinned content until
    /// the total is within the cap. A record that does not open is not pinned (it cannot be shown
    /// either). When pinned media alone keeps the total over the cap, refuse: the caller removes
    /// `new_id`.
    fn make_room(&self, keys: &KeySet, new_id: &str) -> Result<Vec<String>, String> {
        let files = self.sealed_files()?;
        let mut total: u64 = files.iter().filter(|f| f.1).map(|f| f.2).sum();
        if total <= self.total_cap {
            return Ok(Vec::new());
        }
        let mut oldest: Vec<_> = files.iter().filter(|f| f.1 && f.0 != new_id).collect();
        oldest.sort_by_key(|f| f.3);
        let mut evicted = Vec::new();
        for (id, _, size, _) in oldest {
            if total <= self.total_cap {
                break;
            }
            if self.record_pinned(keys, id) {
                continue;
            }
            self.remove_files(id)?;
            total = total.saturating_sub(*size);
            evicted.push(id.clone());
        }
        if total > self.total_cap {
            return Err(format!(
                "media on this device is full ({} of {}) and the rest is pinned, which is never removed to make room; unpin or delete some media, then add it again",
                gb(total),
                gb(self.total_cap)
            ));
        }
        Ok(evicted)
    }

    fn record_pinned(&self, keys: &KeySet, id: &str) -> bool {
        self.open_file(keys, RECORD_PREFIX, id, MAX_RECORD_BYTES)
            .ok()
            .and_then(|raw| serde_json::from_slice::<Record>(&raw).ok())
            .is_some_and(|r| r.pinned)
    }

    /// Remove one blob's two files (the caller holds the store lock).
    fn remove_files(&self, id: &str) -> Result<(), String> {
        for prefix in [BLOB_PREFIX, RECORD_PREFIX] {
            match std::fs::remove_file(self.path(prefix, id)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!(
                        "the media could not be removed ({})",
                        io_reason(e.kind())
                    ))
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// L4-WP18i: pin (never removed to make room) or unpin one blob. The pin is sealed in its
    /// record; the content is not touched.
    pub fn pin(&self, id: &str, pinned: bool) -> Result<(), String> {
        if !valid_blob_id(id) {
            return Err("that is not a media id".into());
        }
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the media store lock is poisoned")?;
        let keys = self
            .keys(false)?
            .ok_or_else(|| "that media is not on this device".to_string())?;
        let raw = self.open_file(&keys, RECORD_PREFIX, id, MAX_RECORD_BYTES)?;
        let mut record: Record = serde_json::from_slice(&raw)
            .map_err(|_| "this media's record does not open".to_string())?;
        record.pinned = pinned;
        let plain = Zeroizing::new(serde_json::to_vec(&record).map_err(|e| e.to_string())?);
        self.write_file(&keys.cur, RECORD_PREFIX, id, &plain)
    }

    /// Whether one blob is pinned.
    pub fn is_pinned(&self, id: &str) -> Result<bool, String> {
        if !valid_blob_id(id) {
            return Err("that is not a media id".into());
        }
        let keys = self
            .keys(false)?
            .ok_or_else(|| "that media is not on this device".to_string())?;
        let raw = self.open_file(&keys, RECORD_PREFIX, id, MAX_RECORD_BYTES)?;
        let record: Record = serde_json::from_slice(&raw)
            .map_err(|_| "this media's record does not open".to_string())?;
        Ok(record.pinned)
    }

    /// Read a picked file: its bytes (a copy) up to the limit, else its sha256 only (a reference).
    fn read_source(
        &self,
        p: &Path,
        name: String,
        mime: String,
    ) -> Result<(Content, Record), String> {
        let canon = std::fs::canonicalize(p).map_err(|e| read_error(&e))?;
        if let Some(why) = crate::grant_deny::denied_location(&canon) {
            return Err(format!(
                "Citrate does not read files from a protected location ({why})"
            ));
        }
        // Checked before the open: opening a FIFO or a device could block or have effects.
        if !std::fs::metadata(&canon)
            .map_err(|e| read_error(&e))?
            .is_file()
        {
            return Err("that is not a file".into());
        }
        let mut f = std::fs::File::open(&canon).map_err(|e| read_error(&e))?;
        let meta = f.metadata().map_err(|e| read_error(&e))?;
        if !meta.is_file() {
            return Err("that is not a file".into());
        }
        // Read up to one byte past the limit: the size check holds even if the file grows.
        // Sized up front so the read never reallocates: a reallocation would free an earlier
        // buffer holding part of the file without zeroizing it.
        let cap = meta.len().min(self.copy_limit.saturating_add(1));
        let mut buf = Zeroizing::new(Vec::with_capacity(usize::try_from(cap).unwrap_or(0)));
        f.by_ref()
            .take(self.copy_limit.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|e| read_error(&e))?;
        if buf.len() as u64 <= self.copy_limit {
            let sha256 = sha_hex(&buf);
            let bytes = buf.len() as u64;
            let record = Record {
                name,
                mime,
                sha256,
                bytes,
                path: None,
                pinned: false,
            };
            return Ok((Some(buf), record));
        }
        drop(buf);
        // Over the limit: hash the whole file in chunks, keep no copy.
        let mut f = std::fs::File::open(&canon).map_err(|e| read_error(&e))?;
        let mut h = Sha256::new();
        let mut chunk = Zeroizing::new(vec![0u8; HASH_CHUNK]);
        let mut bytes: u64 = 0;
        loop {
            let n = f.read(&mut chunk[..]).map_err(|e| read_error(&e))?;
            if n == 0 {
                break;
            }
            h.update(&chunk[..n]);
            bytes += n as u64;
        }
        let record = Record {
            name,
            mime,
            sha256: hex::encode(h.finalize()),
            bytes,
            path: Some(canon.to_string_lossy().into_owned()),
            pinned: false,
        };
        Ok((None, record))
    }

    /// The bytes of a copied blob. A blob kept by reference is refused with that reason.
    pub fn get(&self, id: &str) -> Result<Zeroizing<Vec<u8>>, String> {
        if !valid_blob_id(id) {
            return Err("that is not a media id".into());
        }
        let keys = self
            .keys(false)?
            .ok_or_else(|| "that media is not on this device".to_string())?;
        let raw = self.open_file(&keys, RECORD_PREFIX, id, MAX_RECORD_BYTES)?;
        let record: Record = serde_json::from_slice(&raw)
            .map_err(|_| "this media's record does not open".to_string())?;
        if record.path.is_some() {
            return Err(format!(
                "{} is kept by reference (larger than the {} MB copy limit) and is not opened here",
                record.name,
                self.copy_limit / (1024 * 1024)
            ));
        }
        self.open_file(&keys, BLOB_PREFIX, id, record.bytes)
    }

    /// Remove a blob's files (deleting one already gone is not an error). The last delete erases
    /// the key too.
    pub fn delete(&self, id: &str) -> Result<(), String> {
        if !valid_blob_id(id) {
            return Err("that is not a media id".into());
        }
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the media store lock is poisoned")?;
        for prefix in [BLOB_PREFIX, RECORD_PREFIX] {
            match std::fs::remove_file(self.path(prefix, id)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!(
                        "the media could not be removed ({})",
                        io_reason(e.kind())
                    ))
                }
                _ => {}
            }
        }
        if !self.any_file()? {
            self.keyring
                .delete(KEY_ACCOUNT)
                .map_err(|_| Self::unreachable())?;
        }
        Ok(())
    }

    /// L3-WP08 part b: every blob in the folder with its record's last write, for the
    /// leftover-media sweep. Only this store's well-formed record names count.
    pub fn list_blobs(&self) -> Result<Vec<(String, std::time::SystemTime)>, String> {
        let rd = match std::fs::read_dir(&self.dir) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(format!(
                    "the media folder cannot be read ({})",
                    io_reason(e.kind())
                ))
            }
        };
        let mut out = Vec::new();
        for e in rd.filter_map(Result::ok) {
            let name = e.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|n| n.strip_suffix(".sealed"))
                .and_then(|s| s.strip_prefix(RECORD_PREFIX))
                .filter(|id| valid_blob_id(id))
            else {
                continue;
            };
            let at = e.metadata().and_then(|m| m.modified()).map_err(|err| {
                format!(
                    "the media folder cannot be read ({})",
                    io_reason(err.kind())
                )
            })?;
            out.push((id.to_string(), at));
        }
        Ok(out)
    }

    /// L4-WP18 media GC ("Delete all" of the chat history): the key FIRST, so every blob and
    /// every old block of one stops opening at once (crypto-erase), then every sealed file of
    /// this store. Files that are not this store's are left alone. A keyring that cannot delete
    /// refuses before any file goes.
    pub fn erase_all(&self) -> Result<(), String> {
        let _g = STORE_LOCK
            .lock()
            .map_err(|_| "the media store lock is poisoned")?;
        self.keyring
            .delete(KEY_ACCOUNT)
            .map_err(|_| Self::unreachable())?;
        let rd = match std::fs::read_dir(&self.dir) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                return Err(format!(
                    "the media folder cannot be read ({})",
                    io_reason(e.kind())
                ))
            }
        };
        for e in rd.filter_map(Result::ok) {
            let ours = e
                .file_name()
                .to_str()
                .and_then(|n| n.strip_suffix(".sealed"))
                .and_then(|s| {
                    s.strip_prefix(RECORD_PREFIX)
                        .or_else(|| s.strip_prefix(BLOB_PREFIX))
                })
                .is_some_and(valid_blob_id);
            if !ours {
                continue;
            }
            match std::fs::remove_file(e.path()) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!(
                        "the media could not be removed ({})",
                        io_reason(err.kind())
                    ))
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// L4-WP18 media GC: the chat history removes a conversation's media through L4's store.
impl crate::hermes_history::MediaGc for MediaStore<'_> {
    fn delete_media(&self, ids: &[String]) -> Result<(), String> {
        for id in ids.iter().filter(|id| valid_blob_id(id)) {
            self.delete(id)?;
        }
        Ok(())
    }

    fn erase_all_media(&self) -> Result<(), String> {
        self.erase_all()
    }
}

/// `<app data>/media`, refused when it is outside Citrate Core's protected data folder.
pub(crate) fn media_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join(MEDIA_DIR);
    // The agent sidecar is denied Citrate's app data, so it never reads this folder directly.
    if crate::grant_deny::denied_location(&dir).is_none() {
        return Err(
            "the media folder is outside Citrate Core's protected data folder; media stays closed"
                .into(),
        );
    }
    Ok(dir)
}

/// A copied file's bytes, or `None` for a file kept by reference.
type Content = Option<Zeroizing<Vec<u8>>>;

enum Source {
    Path(PathBuf),
    Bytes(Zeroizing<Vec<u8>>),
}

fn create_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| save_error(&e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| save_error(&e))?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ commands

/// Run `f` on the store off the main thread. A put refuses while [`FLAG`] is off; get and delete
/// always run, so media already kept can still be shown and removed.
fn with_store<T: Send + 'static>(
    app: tauri::AppHandle,
    gated: bool,
    f: impl FnOnce(&MediaStore<'_>) -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, String>> {
    crate::blocking::off_main(move || {
        if gated && !flag_on(std::env::var(FLAG).ok().as_deref()) {
            return Err(format!(
                "media intake is off on this device ({FLAG}); the file is kept as a name only"
            ));
        }
        let dir = media_dir(&app)?;
        let keyring = crate::custody::OsKeyring::legacy();
        f(&MediaStore::new(dir, &keyring))
    })
}

/// **media_intake_put**: seal one dropped, pasted or picked file. Data source: the file at `path`
/// (from the OS file picker or a window drop, only when `media_paths` recorded it) or `bytes`
/// (from a paste), read here; the sha256 is computed here. Returns its blob id, sha256 and size.
#[tauri::command]
pub async fn media_intake_put(
    app: tauri::AppHandle,
    name: String,
    mime: String,
    path: Option<String>,
    bytes: Option<Vec<u8>>,
) -> Result<MediaRef, String> {
    with_store(app, true, move |s| {
        // L4-WP18d: a path is read only when the member picked or dropped it (media_paths.rs).
        if let Some(p) = path.as_deref() {
            if !super::media_paths::offered()
                .take(std::path::Path::new(p), super::media_paths::now_ms())
            {
                return Err(
                    "that file was not picked or dropped here; choose it again with Add files"
                        .into(),
                );
            }
        }
        s.put(&name, &mime, path.as_deref(), bytes)
    })
    .await
}

/// **media_intake_get**: the bytes of one copied blob, as a raw IPC response (an `ArrayBuffer` in
/// the webview). Data source: `<app data>/media/`, opened with the key in the OS keyring.
#[tauri::command]
pub async fn media_intake_get(
    app: tauri::AppHandle,
    blob_id: String,
) -> Result<tauri::ipc::Response, String> {
    with_store(app, false, move |s| {
        s.get(&blob_id)
            .map(|mut b| tauri::ipc::Response::new(std::mem::take(&mut *b)))
    })
    .await
}

/// **media_intake_delete**: remove one blob (its thread was deleted, or the member removed it).
#[tauri::command]
pub async fn media_intake_delete(app: tauri::AppHandle, blob_id: String) -> Result<(), String> {
    with_store(app, false, move |s| s.delete(&blob_id)).await
}

/// **media_intake_usage** (L4-WP18i): the sealed bytes kept, the number of media and the 5 GB cap,
/// for the media tray's line.
/// Data source: the sizes of this store's sealed files in `<app data>/media/` (no key needed).
#[tauri::command]
pub async fn media_intake_usage(app: tauri::AppHandle) -> Result<MediaUsage, String> {
    with_store(app, false, |s| s.usage()).await
}

/// **media_intake_pinned** (L4-WP18i): whether one blob is pinned, for its Pin control.
/// Data source: the blob's sealed record in `<app data>/media/`, opened with the key in the OS
/// keyring.
#[tauri::command]
pub async fn media_intake_pinned(app: tauri::AppHandle, blob_id: String) -> Result<bool, String> {
    with_store(app, false, move |s| s.is_pinned(&blob_id)).await
}

/// **media_intake_pin** (L4-WP18i): pin or unpin one blob, so it is never removed to make room.
/// Data source: the member's click on the media's Pin control; writes the sealed record in
/// `<app data>/media/`, opened with the key in the OS keyring.
#[tauri::command]
pub async fn media_intake_pin(
    app: tauri::AppHandle,
    blob_id: String,
    pinned: bool,
) -> Result<(), String> {
    with_store(app, false, move |s| s.pin(&blob_id, pinned)).await
}

/// **media_intake_erase_all** (L4-WP18i): "Delete all media": the key first (crypto-erase), then
/// every sealed file of this store. Conversations that showed them say the media is gone.
/// Data source: the member's click on Delete all media; this store's files and its keyring entry.
#[tauri::command]
pub async fn media_intake_erase_all(app: tauri::AppHandle) -> Result<(), String> {
    with_store(app, false, |s| s.erase_all()).await
}

#[cfg(test)]
#[path = "media_intake_tests.rs"]
mod tests;
