//! CX-S2 (lane s2) — storage & pinning host commands (C-17).
//!
//! S2.1 wires the **kubo seam**: a small HTTP client over the local IPFS (kubo) daemon API
//! (`/api/v0/{add,pin/add,pin/ls,pin/rm,cat}`) plus a [`StorageManager`] that orchestrates
//! add / pin / unpin / retrieve / list over it and a local pin index. The HTTP transport is a
//! trait ([`KuboTransport`]) so tests drive fixture responses — no real daemon in CI (mirrors
//! `model.rs`'s injectable transport).
//!
//! What S2.1 does NOT do yet: the SALT **bond** behind a pin is recorded as-passed here; making
//! it a real ceremony-gated `IPFSIncentivesV3` bond is S2.2. `pinState` is honestly only
//! `pinned`/`unpinned` (live in the daemon or not) — the on-chain `challenged` state arrives with
//! the bond client. Commands are STATELESS: each builds a manager from the app data dir (the pin
//! index lives on disk), so no managed Tauri state / no spine edit.
//!
//! Command NAMES are frozen in `lib.rs`; bodies + signatures are filled in HERE.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// K4: the marker recorded as the "bond" of a pin kept on this node only. Matches the frontend's
/// `LOCAL_PIN_MARKER` (src/shell/slices/storage.ts). No pin in this build carries a real bond.
pub const LOCAL_PIN_MARKER: &str = "local";

/// The default kubo HTTP API endpoint (loopback; the daemon is LOCAL, nothing remote).
pub const DEFAULT_KUBO_API: &str = "http://127.0.0.1:5001";
/// Env override for the kubo API root (dev/tests point this at a stub or an alt port).
pub const KUBO_API_ENV: &str = "CITRATE_KUBO_API";

// ---------------------------------------------------------------------------
// Errors — coarse, secret-free.
// ---------------------------------------------------------------------------

/// A storage/pinning error. Every `Display` is safe to surface to the UI.
#[derive(Debug)]
pub enum StorageError {
    /// The kubo daemon HTTP call failed (not running, non-2xx, TLS/transport).
    Transport(String),
    /// A local filesystem op failed (read the file to add, write a retrieved file, the index).
    Io(String),
    /// A kubo response could not be parsed into the expected shape.
    Parse(String),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StorageError::Transport(m) => write!(f, "kubo transport error: {m}"),
            StorageError::Io(m) => write!(f, "storage io error: {m}"),
            StorageError::Parse(m) => write!(f, "kubo response parse error: {m}"),
        }
    }
}
impl std::error::Error for StorageError {}

type Result<T> = std::result::Result<T, StorageError>;

/// The result of adding a file to IPFS.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AddOutcome {
    pub cid: String,
    pub size_bytes: u64,
}

/// One row of the pinning file store — mirrors the bridge `PinRow` DTO 1:1 (camelCase).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PinRow {
    pub cid: String,
    pub size_bytes: u64,
    /// The SALT bond behind this pin. Empty until a real bond is placed (S2.2); free-form here.
    pub bond_salt: String,
    pub pin_state: PinState,
    /// Unix seconds when first added locally (0 for a pin discovered live but not tracked).
    pub added_at: u64,
}

/// The lifecycle of a pin. S2.1 distinguishes only live-in-daemon (`Pinned`) vs not (`Unpinned`);
/// `Pinning`/`Challenged` are reserved for the S2.2 on-chain bond/challenge flow.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PinState {
    Pinned,
    Pinning,
    Challenged,
    Unpinned,
}

// ---------------------------------------------------------------------------
// The kubo HTTP transport seam (injectable — mirrors model.rs::ModelTransport).
// ---------------------------------------------------------------------------

/// The kubo `/api/v0` operations the manager needs. Production is [`UreqKuboTransport`]; tests
/// inject a fixture. All ops are POST in the real kubo API.
pub trait KuboTransport: Send + Sync {
    /// `POST /api/v0/add` (multipart) → the added object's CID + size.
    fn add(&self, filename: &str, bytes: &[u8]) -> Result<AddOutcome>;
    /// `POST /api/v0/pin/add?arg=<cid>`.
    fn pin_add(&self, cid: &str) -> Result<()>;
    /// `POST /api/v0/pin/rm?arg=<cid>`.
    fn pin_rm(&self, cid: &str) -> Result<()>;
    /// `POST /api/v0/pin/ls?type=recursive` → the recursively-pinned CIDs.
    fn pin_ls(&self) -> Result<Vec<String>>;
    /// `POST /api/v0/cat?arg=<cid>` → the raw bytes.
    fn cat(&self, cid: &str) -> Result<Vec<u8>>;
}

/// Production transport: blocking `ureq` against the loopback kubo API.
pub struct UreqKuboTransport {
    api: String,
}

impl UreqKuboTransport {
    pub fn new(api: impl Into<String>) -> Self {
        UreqKuboTransport { api: api.into() }
    }
    /// Resolve the API root from the env override or the loopback default.
    pub fn from_env() -> Self {
        let api = std::env::var(KUBO_API_ENV).unwrap_or_else(|_| DEFAULT_KUBO_API.to_string());
        UreqKuboTransport::new(api)
    }
}

impl KuboTransport for UreqKuboTransport {
    fn add(&self, filename: &str, bytes: &[u8]) -> Result<AddOutcome> {
        // kubo /add is multipart/form-data with a single `file` part. Hand-build the body
        // (ureq carries no multipart helper); the boundary is fixed + collision-safe for one part.
        let boundary = "----citratecoreKUBOaddBOUNDARY7f3a";
        let mut body: Vec<u8> = Vec::with_capacity(bytes.len() + 256);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let url = format!("{}/api/v0/add?cid-version=1", self.api);
        let resp = ureq::post(&url)
            .header(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .send(&body[..])
            .map_err(|e| StorageError::Transport(e.to_string()))?;
        let text = resp
            .into_body()
            .read_to_string()
            .map_err(|e| StorageError::Transport(e.to_string()))?;
        parse_add_response(&text)
    }

    fn pin_add(&self, cid: &str) -> Result<()> {
        self.post_empty(&format!("{}/api/v0/pin/add?arg={cid}", self.api))
    }
    fn pin_rm(&self, cid: &str) -> Result<()> {
        self.post_empty(&format!("{}/api/v0/pin/rm?arg={cid}", self.api))
    }

    fn pin_ls(&self) -> Result<Vec<String>> {
        let url = format!("{}/api/v0/pin/ls?type=recursive", self.api);
        let text = ureq::post(&url)
            .send_empty()
            .map_err(|e| StorageError::Transport(e.to_string()))?
            .into_body()
            .read_to_string()
            .map_err(|e| StorageError::Transport(e.to_string()))?;
        parse_pin_ls(&text)
    }

    fn cat(&self, cid: &str) -> Result<Vec<u8>> {
        let url = format!("{}/api/v0/cat?arg={cid}", self.api);
        let body = ureq::post(&url)
            .send_empty()
            .map_err(|e| StorageError::Transport(e.to_string()))?
            .into_body();
        // PBA-L7b-010: bounded — a multi-GB (or hostile, never-ending) object cannot OOM the app.
        read_capped(body.into_reader(), MAX_CAT_BYTES)
    }
}

impl UreqKuboTransport {
    fn post_empty(&self, url: &str) -> Result<()> {
        ureq::post(url)
            .send_empty()
            .map_err(|e| StorageError::Transport(e.to_string()))?;
        Ok(())
    }
}

/// Parse kubo `/add`'s JSON (`{"Name","Hash","Size"}`; `Size` is a decimal STRING).
fn parse_add_response(text: &str) -> Result<AddOutcome> {
    #[derive(Deserialize)]
    struct AddJson {
        #[serde(rename = "Hash")]
        hash: String,
        #[serde(rename = "Size", default)]
        size: String,
    }
    // kubo may stream multiple JSON objects (one per file); the LAST is the root add.
    let last = text
        .lines()
        .rfind(|l| !l.trim().is_empty())
        .ok_or_else(|| StorageError::Parse("empty add response".into()))?;
    let j: AddJson = serde_json::from_str(last).map_err(|e| StorageError::Parse(e.to_string()))?;
    let size = j.size.parse::<u64>().unwrap_or(0);
    Ok(AddOutcome {
        cid: j.hash,
        size_bytes: size,
    })
}

/// Parse kubo `/pin/ls`'s JSON (`{"Keys":{"<cid>":{"Type":"recursive"}}}`) → the CIDs.
fn parse_pin_ls(text: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct PinLs {
        #[serde(rename = "Keys", default)]
        keys: std::collections::BTreeMap<String, serde_json::Value>,
    }
    let j: PinLs = serde_json::from_str(text).map_err(|e| StorageError::Parse(e.to_string()))?;
    Ok(j.keys.into_keys().collect())
}

// ---------------------------------------------------------------------------
// The local pin index (cid → size/bond/added_at), persisted next to the app data.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
struct PinRecord {
    size_bytes: u64,
    bond_salt: String,
    added_at: u64,
}

/// The on-disk index of everything the app has added/pinned locally. Reconciled against the
/// daemon's live pin set on `list` (the daemon is the truth for *whether* a CID is pinned; the
/// index carries the metadata the daemon does not — size, the SALT bond, when we added it).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PinIndex {
    records: std::collections::BTreeMap<String, PinRecord>,
}

impl PinIndex {
    /// The index on disk: a missing file is empty; a file that can't be read or parsed is an
    /// error, never an empty index (a writer would save over it).
    fn read(path: &Path) -> std::result::Result<Self, String> {
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// For display only (`list`): a damaged index shows the daemon's live pins with no metadata.
    fn load_for_display(path: &Path) -> Self {
        Self::read(path).unwrap_or_default()
    }

    /// For a write. Builds before 0.5.2 saved the index with a plain truncating write, so a crash
    /// could leave a cut file. A damaged index is moved aside to `pins.json.damaged-<secs>` (kept
    /// byte for byte for recovery) and the write starts from an empty index. If it can't be moved
    /// aside, the write is refused rather than saved over it.
    fn load_for_write(path: &Path, now_secs: u64) -> Result<Self> {
        match Self::read(path) {
            Ok(idx) => Ok(idx),
            Err(why) => {
                let aside = damaged_aside_path(path, now_secs);
                std::fs::rename(path, &aside).map_err(|e| {
                    StorageError::Io(format!(
                        "the pin index is damaged ({why}) and could not be set aside: {e}"
                    ))
                })?;
                Ok(Self::default())
            }
        }
    }

    /// Write through a temp file in the same directory, fsync, then rename, then fsync the
    /// directory, so a crash or a power loss leaves either the old index or the new one. The temp
    /// name is unique per write (process id plus a counter), so no two writes share one.
    fn save(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let io = |e: std::io::Error| StorageError::Io(e.to_string());
        let s =
            serde_json::to_string_pretty(self).map_err(|e| StorageError::Parse(e.to_string()))?;
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_file_name(format!("pins.json.tmp-{}-{seq}", std::process::id()));
        let written = (|| {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(s.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&tmp, path)
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return Err(io(e));
        }
        sync_parent_dir(path).map_err(io)
    }
}

/// fsync the directory holding `path`, so a rename into it survives a power loss. Unix only:
/// Windows cannot open a directory as a file, and NTFS journals the rename itself.
fn sync_parent_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// #461: one pin index writer at a time in this process. The storage commands are stateless (a
/// manager per call, on the blocking pool) and a pin is also reached from the node MCP and a
/// backup restore, so without this two read-modify-write cycles overlap and one drops the other's
/// record. Held across load, change and save.
static PIN_INDEX_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `pins.json.damaged-<secs>`, with a counter if that name is taken.
fn damaged_aside_path(path: &Path, now_secs: u64) -> PathBuf {
    let mut n = 0u32;
    loop {
        let name = if n == 0 {
            format!("pins.json.damaged-{now_secs}")
        } else {
            format!("pins.json.damaged-{now_secs}-{n}")
        };
        let p = path.with_file_name(name);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

// ---------------------------------------------------------------------------
// The manager: the kubo transport + the local ipfs dir (index + retrieved files).
// ---------------------------------------------------------------------------

/// Orchestrates the storage ops over the kubo transport + the local pin index.
pub struct StorageManager {
    transport: Box<dyn KuboTransport>,
    /// The app's ipfs working dir: `<data>/ipfs` (holds `pins.json` + `retrieved/`).
    dir: PathBuf,
    /// Injected clock (unix seconds) so tests are deterministic; production is wall-clock.
    now: fn() -> u64,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// PBA-L7b-010: the most bytes `cat` will buffer in memory (1 GiB). `/cat` feeds the in-memory
/// bond commitments and the retrieve write; anything larger is refused rather than read unbounded.
pub const MAX_CAT_BYTES: u64 = 1 << 30;

/// PBA-L7b-010: the longest CID accepted (real CIDv0 is 46 chars; CIDv1 base32 sha2-256 is 59).
const MAX_CID_LEN: usize = 128;

/// Read `r` to the end, failing (instead of buffering) once more than `cap` bytes arrive.
fn read_capped<R: std::io::Read>(r: R, cap: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    r.take(cap.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| StorageError::Transport(e.to_string()))?;
    if buf.len() as u64 > cap {
        return Err(StorageError::Transport(format!(
            "object exceeds the {cap}-byte retrieval limit"
        )));
    }
    Ok(buf)
}

/// PBA-L7b-010: a renderer-supplied CID is interpolated into kubo query strings
/// (`?arg=<cid>`), so it must be a bare multibase CID: non-empty, bounded, ASCII alphanumeric
/// only. That rejects `&`/`=`/`#`/`%`/`/`/whitespace (query-parameter smuggling such as
/// `x&recursive=false`), path forms, and oversized strings — before any kubo call.
fn is_valid_cid(cid: &str) -> bool {
    !cid.is_empty() && cid.len() <= MAX_CID_LEN && cid.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn check_cid(cid: &str) -> Result<()> {
    if is_valid_cid(cid) {
        Ok(())
    } else {
        Err(StorageError::Io(format!("invalid cid: {cid:?}")))
    }
}

/// CORE-B-005: a `cid` is safe to use as a path component iff it is exactly one
/// `Normal` path component — no root/prefix (an absolute string discards the base
/// dir), no `..`/`.` traversal, and no embedded separator. This gates the
/// renderer-supplied cid before it is joined onto the retrieval dir.
fn is_safe_cid_component(cid: &str) -> bool {
    use std::path::Component;
    if cid.is_empty() {
        return false;
    }
    let mut comps = Path::new(cid).components();
    matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(_)), None)
    )
}

impl StorageManager {
    /// Build a manager over an explicit ipfs dir + transport (production wall-clock).
    pub fn new(transport: Box<dyn KuboTransport>, dir: PathBuf) -> Self {
        StorageManager {
            transport,
            dir,
            now: unix_now,
        }
    }

    /// Test hook: a deterministic clock.
    #[cfg(test)]
    pub fn with_clock(mut self, now: fn() -> u64) -> Self {
        self.now = now;
        self
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("pins.json")
    }

    /// Add a local file to IPFS (does NOT pin it — pinning is the bonded step). Records size +
    /// added_at in the index so a later `list` can show it. Reads the file into memory (fine for
    /// documents/datasets; streaming very large models is a follow-on).
    pub fn add_file(&self, path: &Path) -> Result<AddOutcome> {
        let bytes = std::fs::read(path).map_err(|e| StorageError::Io(e.to_string()))?;
        let filename = path
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".to_string());
        self.add_bytes(&filename, &bytes)
    }

    /// L9-WP15 part 2: add a file as private: its bytes are sealed for this device
    /// ([`crate::lanes::l9::ipfs_seal`], CPE-1) before they reach kubo, so the datastore and the
    /// CID's content hold ciphertext only. The plaintext is never written anywhere.
    pub fn add_file_sealed(
        &self,
        path: &Path,
        keyring: &dyn crate::custody::Keyring,
    ) -> Result<AddOutcome> {
        let bytes = zeroize::Zeroizing::new(
            std::fs::read(path).map_err(|e| StorageError::Io(e.to_string()))?,
        );
        let sealed =
            crate::lanes::l9::ipfs_seal::seal_object(keyring, &bytes).map_err(StorageError::Io)?;
        // The object's name in kubo says nothing about the file.
        self.add_bytes("private.sealed", &sealed)
    }

    /// K4: add bytes already in memory (a restore re-adds the verified bytes it just hashed, so
    /// the file is not read a second time). Records size + added_at in the index like
    /// [`Self::add_file`].
    pub fn add_bytes(&self, filename: &str, bytes: &[u8]) -> Result<AddOutcome> {
        let out = self.transport.add(filename, bytes)?;
        self.update_index(&out.cid, |rec| rec.size_bytes = out.size_bytes)?;
        Ok(out)
    }

    /// Pin a CID, recording the SALT bond behind it. S2.1 records the bond as-passed; S2.2 makes
    /// it a real ceremony-gated on-chain bond.
    pub fn pin(&self, cid: &str, bond_salt: &str) -> Result<()> {
        check_cid(cid)?;
        self.transport.pin_add(cid)?;
        self.update_index(cid, |rec| rec.bond_salt = bond_salt.to_string())
    }

    /// Change one index record (created if absent, `added_at` set on first sight) under
    /// [`PIN_INDEX_LOCK`], so overlapping writers each see the others' records.
    fn update_index(&self, cid: &str, change: impl FnOnce(&mut PinRecord)) -> Result<()> {
        let _one_writer = PIN_INDEX_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::create_dir_all(&self.dir).map_err(|e| StorageError::Io(e.to_string()))?;
        let mut idx = PinIndex::load_for_write(&self.index_path(), (self.now)())?;
        let rec = idx.records.entry(cid.to_string()).or_default();
        change(rec);
        if rec.added_at == 0 {
            rec.added_at = (self.now)();
        }
        idx.save(&self.index_path())
    }

    /// K4: pin a CID on THIS node only, recorded with [`LOCAL_PIN_MARKER`]. No bond and no
    /// transaction: pin bonds are not live until IPFSIncentivesV3 is funded at genesis (UI truth
    /// contract §1 "Pin bonds not live yet").
    pub fn pin_local(&self, cid: &str) -> Result<()> {
        self.pin(cid, LOCAL_PIN_MARKER)
    }

    /// Unpin a CID (releases the daemon pin; the index record is kept, marked by absence from the
    /// live set on the next `list`).
    pub fn unpin(&self, cid: &str) -> Result<()> {
        check_cid(cid)?;
        self.transport.pin_rm(cid)
    }

    /// Fetch a CID's raw bytes (no disk write) — used to compute the bond commitments (S2.2).
    pub fn cat(&self, cid: &str) -> Result<Vec<u8>> {
        check_cid(cid)?;
        self.transport.cat(cid)
    }

    /// Retrieve a CID's bytes to `<dir>/retrieved/<cid>` and return that path.
    ///
    /// CORE-B-005: `cid` is renderer-supplied and used as a path component, so it
    /// is validated FIRST to a single normal component — an absolute string (which
    /// discards the base dir) or one carrying `..`/separators is rejected before it
    /// reaches the filesystem, closing the path-traversal write sink.
    // Since L9-WP15 part 2 the command goes through `retrieve_with` (it can open private files);
    // this keyring-less form stays for the tests that pin the plain path.
    #[cfg(test)]
    pub fn retrieve(&self, cid: &str) -> Result<PathBuf> {
        self.retrieve_with(cid, None)
    }

    /// Retrieve, opening a private (sealed) object with `keyring` (L9-WP15 part 2). A
    /// sealed object is written owner-only (`0600`); a sealed object with no keyring, or one that
    /// does not open on this device, is an error and nothing is written. Plain objects are
    /// written as before.
    pub fn retrieve_with(
        &self,
        cid: &str,
        keyring: Option<&dyn crate::custody::Keyring>,
    ) -> Result<PathBuf> {
        if !is_safe_cid_component(cid) {
            return Err(StorageError::Io(format!(
                "unsafe cid path component: {cid:?}"
            )));
        }
        check_cid(cid)?;
        let bytes = self.transport.cat(cid)?;
        let opened = if crate::lanes::l9::ipfs_seal::is_sealed(&bytes) {
            let kr = keyring.ok_or_else(|| {
                StorageError::Io("this is a private file; open it from Files on this device".into())
            })?;
            crate::lanes::l9::ipfs_seal::open_object(kr, &bytes).map_err(StorageError::Io)?
        } else {
            None
        };
        let out_dir = self.dir.join("retrieved");
        std::fs::create_dir_all(&out_dir).map_err(|e| StorageError::Io(e.to_string()))?;
        let path = out_dir.join(cid);
        match opened {
            Some(plain) => {
                use std::io::Write as _;
                let _ = std::fs::remove_file(&path);
                let mut opts = std::fs::OpenOptions::new();
                opts.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                opts.open(&path)
                    .and_then(|mut f| f.write_all(&plain))
                    .map_err(|e| StorageError::Io(e.to_string()))?;
            }
            None => std::fs::write(&path, &bytes).map_err(|e| StorageError::Io(e.to_string()))?,
        }
        Ok(path)
    }

    /// The pinning file store: the union of index records and the daemon's live pins. `pinState`
    /// is truth-from-the-daemon (`Pinned` iff live), so an index row the daemon no longer holds
    /// honestly reads `Unpinned`; a live pin not in the index is surfaced with empty metadata.
    pub fn list(&self) -> Result<Vec<PinRow>> {
        let idx = PinIndex::load_for_display(&self.index_path());
        let live: std::collections::BTreeSet<String> =
            self.transport.pin_ls()?.into_iter().collect();
        let mut rows: Vec<PinRow> = Vec::new();
        for (cid, rec) in &idx.records {
            rows.push(PinRow {
                cid: cid.clone(),
                size_bytes: rec.size_bytes,
                bond_salt: rec.bond_salt.clone(),
                pin_state: if live.contains(cid) {
                    PinState::Pinned
                } else {
                    PinState::Unpinned
                },
                added_at: rec.added_at,
            });
        }
        // Live pins the app didn't track (pinned out-of-band) — honestly surfaced, empty metadata.
        for cid in &live {
            if !idx.records.contains_key(cid) {
                rows.push(PinRow {
                    cid: cid.clone(),
                    size_bytes: 0,
                    bond_salt: String::new(),
                    pin_state: PinState::Pinned,
                    added_at: 0,
                });
            }
        }
        rows.sort_by(|a, b| b.added_at.cmp(&a.added_at).then(a.cid.cmp(&b.cid)));
        Ok(rows)
    }
}

// ---------------------------------------------------------------------------
// Tauri commands — stateless: each builds a manager from the app data dir.
// ---------------------------------------------------------------------------

pub(crate) fn build_manager<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> std::result::Result<StorageManager, String> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("ipfs");
    Ok(StorageManager::new(
        Box::new(UreqKuboTransport::from_env()),
        dir,
    ))
}

/// **Command — storage_add.** Add a local file to IPFS; returns its CID + size. `private` is the
/// caller's choice: omitted or `true` seals the file to this device (the Files tab), `false`
/// adds it in the clear (a group share, readable by anyone with the CID).
#[tauri::command]
pub async fn storage_add(
    app_h: tauri::AppHandle,
    path: String,
    private: Option<bool>,
) -> std::result::Result<AddOutcome, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || storage_add_sync(app_h.clone(), path, private)).await
}

/// Blocking body of [`storage_add`]; reached only through [`crate::blocking::off_main`].
pub fn storage_add_sync(
    app: tauri::AppHandle,
    path: String,
    private: Option<bool>,
) -> std::result::Result<AddOutcome, String> {
    let mgr = build_manager(&app)?;
    // L9-WP15 part 2 (owner round 8): sealed to this device by default; a group share passes
    // private = false; CITRATE_IPFS_SEAL_PRIVATE=0 turns sealing off. See `lanes::l9::ipfs_seal`.
    let seal = crate::lanes::l9::ipfs_seal::seal_for_add(
        private,
        std::env::var(crate::lanes::l9::ipfs_seal::SEAL_PRIVATE_ENV)
            .ok()
            .as_deref(),
    );
    if seal {
        let keyring = crate::custody::OsKeyring::legacy();
        mgr.add_file_sealed(Path::new(&path), &keyring)
    } else {
        mgr.add_file(Path::new(&path))
    }
    .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// CX-S2.2 — IPFSIncentivesV3 model-bond builders (@rule8 · money path). NOT wired to any command
// until S2.2 ships (K4): kept so the chain-vector tests keep pinning them.
// ---------------------------------------------------------------------------

use sha3::{Digest as _, Keccak256};

#[cfg_attr(not(test), allow(dead_code))] // used by the S2.2 builders only
fn keccak256(bytes: &[u8]) -> [u8; 32] {
    let mut h = Keccak256::new();
    h.update(bytes);
    h.finalize().into()
}

/// The three 32-byte commitments the bond registers, from the file's bytes.
#[cfg_attr(not(test), allow(dead_code))] // S2.2 groundwork; no caller until bonds go live
pub struct BondCommitments {
    pub comm_d: [u8; 32],
    pub data_hash: [u8; 32],
    pub data_commit: [u8; 32],
}

/// Compute (commD, dataHash, dataCommit) EXACTLY as the chain's canonical `citrate-commd`
/// (Poseidon-BN254 Merkle / sponge + keccak). Byte-exactness is pinned by a storage_tests vector
/// check against citrate-commd's frozen `commd_frozen_v1.rs` — a mismatch would register a
/// slashable bond, so this is a hard gate, not a nicety.
///
/// Test-only since 0.6.0 (B21: no BN254 code in the app; citrate-commd is a dev-dependency). When
/// S2.2 wires a caller, the commitment scheme is decided again under the PQ policy first.
#[cfg(test)]
pub fn bond_commitments(bytes: &[u8]) -> BondCommitments {
    BondCommitments {
        comm_d: citrate_commd::compute_comm_d(bytes),
        data_hash: keccak256(bytes),
        data_commit: citrate_commd::compute_data_commit(bytes),
    }
}

/// The on-chain `bytes32 cid` = keccak256(dataUri). CONVENTION from the IPFSIncentivesV3 tests
/// (the contract treats cid as an opaque key); reconcile with the pinner cid when the seal/challenge
/// path activates (0x0130 + the trusted-setup ceremony — not live yet).
#[cfg_attr(not(test), allow(dead_code))] // S2.2 groundwork; no caller until bonds go live
pub fn bond_cid(data_uri: &str) -> [u8; 32] {
    keccak256(data_uri.as_bytes())
}

/// ABI-encode `registerModel(bytes32 cid, bytes32 commD, bytes32 dataHash, bytes32 dataCommit,
/// string dataUri)`: 4 static words + a string-offset word (0xa0), then the string tail.
#[cfg_attr(not(test), allow(dead_code))] // S2.2 groundwork; no caller until bonds go live
pub fn register_model_calldata(cid: [u8; 32], c: &BondCommitments, data_uri: &str) -> Vec<u8> {
    let selector = &keccak256(b"registerModel(bytes32,bytes32,bytes32,bytes32,string)")[..4];
    let mut out = Vec::with_capacity(4 + 32 * 6 + 64);
    out.extend_from_slice(selector);
    out.extend_from_slice(&cid);
    out.extend_from_slice(&c.comm_d);
    out.extend_from_slice(&c.data_hash);
    out.extend_from_slice(&c.data_commit);
    let mut offset = [0u8; 32]; // string offset = 5 head words × 32 = 160 = 0xa0
    offset[31] = 0xa0;
    out.extend_from_slice(&offset);
    let uri = data_uri.as_bytes();
    let mut len = [0u8; 32];
    len[24..].copy_from_slice(&(uri.len() as u64).to_be_bytes());
    out.extend_from_slice(&len);
    out.extend_from_slice(uri);
    let pad = (32 - uri.len() % 32) % 32;
    out.extend(std::iter::repeat_n(0u8, pad));
    out
}

// K4: the bonded `storage_pin` command (local pin + a pending `registerModel` signing request
// carrying the 55 SALT model bond) is REMOVED until S2.2 ships. IPFSIncentivesV3 is deployed but
// dormant and unfunded (UI truth contract §1 "Pin bonds not live yet"), so no command may open a
// bond signing request. The commitment and calldata builders above stay (tested against the chain's
// frozen vectors) for S2.2; the removed command body is in git history (citrate-core 7b874a1,
// src-tauri/src/storage.rs). Pins use `storage_pin_local` below.

/// HUP-S4.2 (`pin_add` over the citrate-node MCP server, after the member approved it): keep a CID
/// on THIS node only. No storage bond and no transaction (no bonded path exists until S2.2).
pub fn storage_pin_local_sync(app: tauri::AppHandle, cid: &str) -> std::result::Result<(), String> {
    build_manager(&app)?
        .pin_local(cid)
        .map_err(|e| e.to_string())
}

/// **Command — storage_pin_local.** K4: keep a CID on THIS node ("Local pin · no bond"). This is
/// the pin the Files and Pins surfaces use; it never opens a bond ceremony.
#[tauri::command]
pub async fn storage_pin_local(
    app_h: tauri::AppHandle,
    cid: String,
) -> std::result::Result<(), String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || storage_pin_local_sync(app_h.clone(), &cid)).await
}

// ---------------------------------------------------------------------------
// K4 — IPFSIncentivesV3 parameters (read-only; UI truth contract §2 "Pin bond / pin reward").
// ---------------------------------------------------------------------------

/// `BOND()` selector: keccak256("BOND()")[..4]. Pinned by `pin_param_selectors_match_the_contract_getters`.
pub const BOND_SELECTOR: [u8; 4] = [0xc1, 0xc1, 0xd2, 0x18];
/// `REWARD()` selector: keccak256("REWARD()")[..4].
pub const REWARD_SELECTOR: [u8; 4] = [0xca, 0xb3, 0x4c, 0x08];
/// `ROUNDS()` selector: keccak256("ROUNDS()")[..4].
pub const ROUNDS_SELECTOR: [u8; 4] = [0xc7, 0xab, 0xf7, 0x55];

/// The pin-bond PARAMETERS of IPFSIncentivesV3, read from chain. Parameters only: the contract is
/// deployed but dormant and unfunded, so no pin has a bond and no Pinned/Challenged/Released state
/// is live. Each value is `None` when its read failed (unknown is not zero), with the reason in
/// `errors`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PinParams {
    /// The IPFSIncentivesV3 address the values were read from (the pinned address book).
    pub contract: String,
    /// `BOND()` in wei (decimal string; SALT has 18 decimals).
    pub bond_wei: Option<String>,
    /// `REWARD()` in wei (decimal string), paid over `ROUNDS()` rounds.
    pub reward_wei: Option<String>,
    /// `ROUNDS()`.
    pub rounds: Option<u64>,
    /// Always false in this build: pin bonds go live with the genesis contract (S2.2).
    pub bonds_live: bool,
    /// False when this network's address book has no IPFSIncentivesV3 (the TOK1B block 0 leaves it
    /// out, L0-WP10t): nothing was read and the screens say "not available on this network".
    pub available: bool,
    /// Where the values came from, for the on-screen source line.
    pub source: String,
    /// One line per failed read ("BOND(): …").
    pub errors: Vec<String>,
}

/// Decode one ABI `uint256` return word to a u128. An empty or short answer (no contract code, a
/// revert decoded as empty) and a value above u128 are errors, never 0.
fn decode_u128_word(raw: &str) -> std::result::Result<u128, String> {
    let h = raw.strip_prefix("0x").unwrap_or(raw);
    if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "expected one 32-byte word, got {} hex chars",
            h.len()
        ));
    }
    let (high, low) = h.split_at(32);
    if high.bytes().any(|b| b != b'0') {
        return Err("value out of range".to_string());
    }
    u128::from_str_radix(low, 16).map_err(|e| e.to_string())
}

/// Read the three parameters through `call` (selector → raw `0x` return data). Pure over `call`
/// so tests drive it; production passes an `eth_call` on chain 40204.
pub fn read_pin_params(
    contract: &str,
    call: impl Fn([u8; 4]) -> std::result::Result<String, String>,
) -> PinParams {
    let mut errors = Vec::new();
    let mut read = |name: &str, sel: [u8; 4]| -> Option<u128> {
        match call(sel).and_then(|raw| decode_u128_word(&raw)) {
            Ok(v) => Some(v),
            Err(e) => {
                errors.push(format!("{name}: {e}"));
                None
            }
        }
    };
    let bond = read("BOND()", BOND_SELECTOR);
    let reward = read("REWARD()", REWARD_SELECTOR);
    let rounds = read("ROUNDS()", ROUNDS_SELECTOR);
    PinParams {
        contract: contract.to_string(),
        bond_wei: bond.map(|v| v.to_string()),
        reward_wei: reward.map(|v| v.to_string()),
        rounds: rounds.and_then(|v| u64::try_from(v).ok()),
        bonds_live: false,
        available: true,
        source: format!(
            "IPFSIncentivesV3 BOND() / REWARD() / ROUNDS() via eth_call on {}",
            crate::rpc::CITRATE_RPC_URL
        ),
        errors,
    }
}

/// The parameters for this network's book entry: read through `call` when the book pins the
/// contract, and "not available on this network" without any read when it does not (L0-WP10t: no
/// eth_call to a zero or guessed address, and absent is a state, not an error line).
pub fn pin_params_for(
    contract: Option<&str>,
    call: impl Fn([u8; 4]) -> std::result::Result<String, String>,
) -> PinParams {
    match contract {
        Some(c) => read_pin_params(c, call),
        None => PinParams {
            contract: String::new(),
            bond_wei: None,
            reward_wei: None,
            rounds: None,
            bonds_live: false,
            available: false,
            source: "IPFSIncentivesV3 is not available on this network (it is not in this network's address book)"
                .to_string(),
            errors: Vec::new(),
        },
    }
}

/// **Command — storage_pin_params.** The IPFSIncentivesV3 pin-bond parameters from chain 40204.
#[tauri::command]
pub async fn storage_pin_params() -> std::result::Result<PinParams, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(storage_pin_params_sync).await
}

/// Blocking body of [`storage_pin_params`]; reached only through [`crate::blocking::off_main`].
pub fn storage_pin_params_sync() -> std::result::Result<PinParams, String> {
    let Some(contract) = crate::addresses::ipfs_incentives_v3() else {
        return Ok(pin_params_for(None, |_| Err("not read".to_string())));
    };
    let client = crate::rpc::RpcClient::with_transport(crate::rpc::HttpTransport::new(
        crate::rpc::CITRATE_RPC_URL.to_string(),
    ));
    Ok(pin_params_for(Some(contract), |sel| {
        crate::contract_reader::view_call(&client, contract, &sel)
    }))
}

/// **Command — storage_list.** The pinning file store (index ∪ live pins).
#[tauri::command]
pub async fn storage_list(app_h: tauri::AppHandle) -> std::result::Result<Vec<PinRow>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || storage_list_sync(app_h.clone())).await
}

/// Blocking body of [`storage_list`]; reached only through [`crate::blocking::off_main`].
pub fn storage_list_sync(app: tauri::AppHandle) -> std::result::Result<Vec<PinRow>, String> {
    build_manager(&app)?.list().map_err(|e| e.to_string())
}

/// **Command — storage_retrieve.** Fetch a CID to a local file; returns its path.
#[tauri::command]
pub async fn storage_retrieve(
    app_h: tauri::AppHandle,
    cid: String,
) -> std::result::Result<String, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || storage_retrieve_sync(app_h.clone(), cid)).await
}

/// Blocking body of [`storage_retrieve`]; reached only through [`crate::blocking::off_main`].
pub fn storage_retrieve_sync(
    app: tauri::AppHandle,
    cid: String,
) -> std::result::Result<String, String> {
    // L9-WP15 part 2: a private object opens with this device's key; plain ones as before.
    let keyring = crate::custody::OsKeyring::legacy();
    build_manager(&app)?
        .retrieve_with(&cid, Some(&keyring))
        .map(|p| p.to_string_lossy().to_string())
        .map_err(|e| e.to_string())
}

/// **Command — storage_unpin.** Release a CID's pin.
#[tauri::command]
pub async fn storage_unpin(
    app_h: tauri::AppHandle,
    cid: String,
) -> std::result::Result<(), String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || storage_unpin_sync(app_h.clone(), cid)).await
}

/// Blocking body of [`storage_unpin`]; reached only through [`crate::blocking::off_main`].
pub fn storage_unpin_sync(app: tauri::AppHandle, cid: String) -> std::result::Result<(), String> {
    build_manager(&app)?.unpin(&cid).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    include!("storage_tests.rs");
}
