//! 0.6.4 (SEARCH-064): private web search installed on the member's own computer, from upstream
//! parts only, with no setup by the member (owner decision 2026-12-18).
//!
//! SearXNG is Python source plus native wheels, not a single binary, and the owner's licence
//! choice is upstream fetch with no Citrate re-hosting (`docs/LICENCE_REVIEW.md` 9.3 f, 9.5). So
//! nothing here is a Citrate-built artifact. The app assembles SearXNG on this computer from
//! three kinds of upstream part, each pinned in this app's own signed binary by URL, size and
//! SHA-256 and checked before it is used:
//!
//! 1. the python-build-standalone runtime for this platform (`components/toolchain-bundle.json`,
//!    tool `python`, status `measured`), from github.com/astral-sh/python-build-standalone;
//! 2. the SearXNG source archive at the pinned commit (tool `searxng`, `upstream`), from
//!    api.github.com/repos/searxng/searxng/tarball/<commit>;
//! 3. every wheel in `components/locks/searxng-<version>-<platform>-cp312.json` (written by
//!    `scripts/searxng-wheel-lock.py`), from files.pythonhosted.org by exact URL.
//!
//! Then, with no network: the runtime is unpacked by the same unpacker as signed components
//! ([`crate::extract`]), pip installs the wheels with `--no-index --require-hashes
//! --only-binary=:all:` (so pip checks every hash a second time and can fetch nothing), pip
//! installs the unmodified SearXNG source with `--no-deps --no-index`, a launcher and the licence
//! material are written, and the result is started once on 127.0.0.1 and must answer `/healthz`
//! before it is committed.
//!
//! Layout under `<components root>/searxng-local/` (owner-only on unix):
//!
//! ```text
//! current.json          the commit point: the current install and the one before it
//! status.json           what setup is doing, read by Hermes and the Settings card
//! <pin12>/              an installed tree (python/, bin/searxng-run[.cmd], LICENSES/)
//! .cache/<sha256>       verified downloads, kept across failed attempts, removed after success
//! .staging/<nonce>/     one attempt's tree (removed after every attempt)
//! ```
//!
//! The pin (`Plan::pin`) is a hash over every part's SHA-256 and the launcher version, so a new
//! app release with different pins installs a new tree beside the old one, and the old one keeps
//! serving searches until the new one is committed.
//!
//! Rule 3: nothing here holds a key or signs. Rule 8: no `.unwrap()` outside tests.
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::bundle::{ArtifactStatus, Bundle};
use crate::extract::extract;
use crate::fetch::Fetcher;
use crate::manifest::{is_https_url, ArchiveFormat};
use crate::platform::Platform;

/// The folder under the components root.
pub const LOCAL_DIR: &str = "searxng-local";
/// What setup is doing (see [`SetupStatus`]); Hermes reads it to say "setting up" instead of
/// "not installed".
pub const STATUS_FILE: &str = "status.json";
const CURRENT_FILE: &str = "current.json";
const CACHE: &str = ".cache";
const STAGING: &str = ".staging";
/// Every wheel comes from PyPI's file host, nowhere else.
pub const PYPI_FILES_PREFIX: &str = "https://files.pythonhosted.org/packages/";
/// The largest single wheel accepted (the largest in the locks is about 9 MB).
pub const MAX_WHEEL_BYTES: u64 = 64 << 20;
/// The largest runtime or source archive accepted.
pub const MAX_ARCHIVE_BYTES: u64 = 256 << 20;
/// Bumped whenever the launcher or the install steps change, so the pin changes with them.
pub const LAUNCHER_VERSION: u32 = 1;
/// How long one pip step may take.
pub const PIP_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// How long the first start may take to answer `/healthz`.
pub const SMOKE_TIMEOUT: Duration = Duration::from_secs(90);

/// The wheel locks, compiled into the app so the pins travel with its signature.
const LOCKS: [(&str, &str); 4] = [
    (
        "components/locks/searxng-2026.10.4-macos-arm64-cp312.json",
        include_str!("../locks/searxng-2026.10.4-macos-arm64-cp312.json"),
    ),
    (
        "components/locks/searxng-2026.10.4-linux-x64-cp312.json",
        include_str!("../locks/searxng-2026.10.4-linux-x64-cp312.json"),
    ),
    (
        "components/locks/searxng-2026.10.4-linux-arm64-cp312.json",
        include_str!("../locks/searxng-2026.10.4-linux-arm64-cp312.json"),
    ),
    (
        "components/locks/searxng-2026.10.4-windows-x64-cp312.json",
        include_str!("../locks/searxng-2026.10.4-windows-x64-cp312.json"),
    ),
];

/// The compiled-in text of the lock the bundle names, if it is one of the shipped locks.
pub fn lock_text(path: &str) -> Option<&'static str> {
    LOCKS.iter().find(|(p, _)| *p == path).map(|(_, t)| *t)
}

/// Every shipped lock path.
pub fn lock_paths() -> impl Iterator<Item = &'static str> {
    LOCKS.iter().map(|(p, _)| *p)
}

/// `components/locks/searxng-<version>-<platform>-cp312.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WheelLock {
    pub schema: u32,
    pub component: String,
    pub searxng: String,
    pub python: String,
    pub platform: Platform,
    pub wheel_tags: Vec<String>,
    pub generated_by: String,
    pub note: String,
    pub wheels: Vec<LockedWheel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedWheel {
    pub name: String,
    pub version: String,
    pub filename: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    /// Needed only to install the SearXNG source archive; SearXNG never imports it.
    pub build_only: bool,
}

/// One file to download: where from, how big, and the SHA-256 it must have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Plain name for progress and errors ("the Python runtime", a wheel's file name).
    pub label: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// Everything one install needs, all pinned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub platform: Platform,
    pub searxng_version: String,
    pub python_version: String,
    pub python: Part,
    pub source: Part,
    pub wheels: Vec<LockedWheel>,
    /// 16 hex characters over every part's hash and [`LAUNCHER_VERSION`].
    pub pin: String,
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn safe_wheel_name(f: &str) -> bool {
    f.ends_with(".whl")
        && f.len() <= 200
        && !f.starts_with('.')
        && f.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'+'))
}

fn safe_pin_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

impl Plan {
    /// The plan for `platform` from the bundle and the compiled-in lock it names. Refuses
    /// anything that is not fully pinned: an unmeasured runtime, a missing lock, a non-https or
    /// non-PyPI wheel URL, a hash that is not 64 lowercase hex, an unsafe file name.
    pub fn for_platform(bundle_json: &str, platform: Platform) -> Result<Plan, String> {
        let b = Bundle::parse(bundle_json).map_err(|e| e.to_string())?;
        Self::from_bundle(&b, platform, lock_text)
    }

    /// As [`Plan::for_platform`], with the lock text supplied (tests use this to check refusals).
    pub fn from_bundle(
        b: &Bundle,
        platform: Platform,
        lock: impl Fn(&str) -> Option<&'static str>,
    ) -> Result<Plan, String> {
        let p = platform.as_str();
        let tool = |n: &str| {
            b.tools
                .iter()
                .find(|t| t.name == n)
                .ok_or_else(|| format!("the bundle has no {n}"))
        };
        let sx = tool("searxng")?;
        let py = tool("python")?;
        let unavailable =
            || format!("web search cannot be set up on {p} yet: no pinned parts for this platform");
        let sa = sx.artifacts.get(p).ok_or_else(unavailable)?;
        if sa.status != ArtifactStatus::AssembledOnDevice {
            return Err(unavailable());
        }
        let lock_path = sa.build_from.as_deref().ok_or_else(unavailable)?;
        let text = lock(lock_path)
            .ok_or_else(|| format!("the lock {lock_path} is not built into this app"))?;
        let lk: WheelLock = serde_json::from_str(text).map_err(|e| format!("{lock_path}: {e}"))?;
        if lk.schema != 1 || lk.component != "searxng" || lk.platform != platform {
            return Err(format!("{lock_path}: not the SearXNG lock for {p}"));
        }
        if lk.searxng != sx.version || lk.python != py.version {
            return Err(format!(
                "{lock_path}: made for other SearXNG or Python versions"
            ));
        }
        if lk.wheels.is_empty() {
            return Err(format!("{lock_path}: no wheels"));
        }
        for w in &lk.wheels {
            let ok = safe_wheel_name(&w.filename)
                && is_https_url(&w.url)
                && w.url.starts_with(PYPI_FILES_PREFIX)
                && w.url.ends_with(&format!("/{}", w.filename))
                && is_hex64(&w.sha256)
                && w.size > 0
                && w.size <= MAX_WHEEL_BYTES
                && safe_pin_part(&w.name)
                && safe_pin_part(&w.version);
            if !ok {
                return Err(format!(
                    "{lock_path}: the entry for {} is not fully pinned",
                    w.filename
                ));
            }
        }
        let pa = py.artifacts.get(p).ok_or_else(unavailable)?;
        let python = match (pa.status, &pa.url, &pa.sha256, pa.size) {
            (ArtifactStatus::Measured, Some(url), Some(sha), Some(size))
                if is_https_url(url)
                    && is_hex64(sha)
                    && size > 0
                    && size <= MAX_ARCHIVE_BYTES
                    && pa.format == ArchiveFormat::TarGz =>
            {
                Part {
                    label: "the Python runtime".into(),
                    url: url.clone(),
                    sha256: sha.clone(),
                    size,
                }
            }
            _ => return Err(format!("python {p}: the runtime is not measured")),
        };
        let up = sx
            .upstream
            .as_ref()
            .ok_or_else(|| "searxng: no pinned upstream source".to_string())?;
        if !is_https_url(&up.url)
            || !is_hex64(&up.sha256)
            || up.size == 0
            || up.size > MAX_ARCHIVE_BYTES
        {
            return Err("searxng: the upstream source is not fully pinned".into());
        }
        let source = Part {
            label: "the SearXNG source".into(),
            url: up.url.clone(),
            sha256: up.sha256.clone(),
            size: up.size,
        };
        let mut h = Sha256::new();
        h.update(format!(
            "searxng-local/{LAUNCHER_VERSION}\n{p}\n{}\n{}\n",
            python.sha256, source.sha256
        ));
        let mut hashes: Vec<&str> = lk.wheels.iter().map(|w| w.sha256.as_str()).collect();
        hashes.sort_unstable();
        for s in hashes {
            h.update(s);
            h.update("\n");
        }
        let pin = hex::encode(h.finalize())[..16].to_string();
        Ok(Plan {
            platform,
            searxng_version: sx.version.clone(),
            python_version: py.version.clone(),
            python,
            source,
            wheels: lk.wheels,
            pin,
        })
    }

    /// Every download, in order: the runtime, the source, then the wheels.
    pub fn parts(&self) -> Vec<Part> {
        let mut v = vec![self.python.clone(), self.source.clone()];
        v.extend(self.wheels.iter().map(|w| Part {
            label: w.filename.clone(),
            url: w.url.clone(),
            sha256: w.sha256.clone(),
            size: w.size,
        }));
        v
    }

    /// The bytes downloaded for one install.
    pub fn download_bytes(&self) -> u64 {
        self.parts().iter().map(|p| p.size).sum()
    }

    /// The installed tree's folder name.
    pub fn dir_name(&self) -> String {
        self.pin[..12].to_string()
    }

    /// The launcher inside an installed tree.
    pub fn entrypoint_rel(&self) -> &'static str {
        entrypoint_rel(self.platform)
    }

    /// The pip requirements file: every wheel by exact version and hash.
    pub fn requirements_txt(&self) -> String {
        let mut s =
            String::from("# Written by Citrate Core from its compiled-in SearXNG wheel lock.\n");
        for w in &self.wheels {
            s.push_str(&format!(
                "{}=={} --hash=sha256:{}\n",
                w.name, w.version, w.sha256
            ));
        }
        s
    }

    /// `LICENSES/SOURCE.txt`: what was installed and where its source is.
    pub fn source_txt(&self) -> String {
        let mut s = format!(
            "SearXNG {}, AGPL-3.0-or-later, installed unmodified on this computer by Citrate Core from:\n  {}\n  sha256 {}\n",
            self.searxng_version, self.source.url, self.source.sha256
        );
        s.push_str(&format!(
            "Python {} (python-build-standalone, PSF-2.0 and the licences in python/):\n  {}\n  sha256 {}\n",
            self.python_version, self.python.url, self.python.sha256
        ));
        s.push_str("Python packages, each from PyPI with its licence in its .dist-info folder:\n");
        for w in &self.wheels {
            s.push_str(&format!(
                "  {} {}  {}  sha256 {}\n",
                w.name, w.version, w.url, w.sha256
            ));
        }
        s.push_str("Citrate does not host or change any of these. Hermes runs this SearXNG bound to 127.0.0.1, for this computer only.\n");
        s.push_str("Source offer: https://citrate.ai/source-offer\n");
        s
    }
}

/// `bin/searxng-run` (unix) or `bin/searxng-run.cmd` (Windows).
pub fn entrypoint_rel(platform: Platform) -> &'static str {
    match platform {
        Platform::WindowsX64 => "bin/searxng-run.cmd",
        _ => "bin/searxng-run",
    }
}

/// The Python interpreter inside the unpacked runtime.
pub fn python_rel(platform: Platform) -> &'static str {
    match platform {
        Platform::WindowsX64 => "python/python.exe",
        _ => "python/bin/python3",
    }
}

/// The launcher text. On Windows `system_root` is this computer's `%SystemRoot%` at install time:
/// Hermes starts SearXNG with a scrubbed environment, and Python's sockets need it.
pub fn launcher_text(platform: Platform, system_root: Option<&str>) -> String {
    match platform {
        Platform::WindowsX64 => {
            let mut s = String::from(
                "@echo off\r\nrem Starts the SearXNG Citrate Core installed on this computer (unmodified upstream,\r\nrem AGPL-3.0-or-later; see LICENSES\\). Settings come from SEARXNG_SETTINGS_PATH (127.0.0.1 only).\r\n",
            );
            if let Some(r) = system_root.filter(|r| !r.is_empty() && !r.contains(['"', '%', '\r', '\n'])) {
                s.push_str(&format!("if not defined SystemRoot set \"SystemRoot={r}\"\r\n"));
            }
            s.push_str("\"%~dp0..\\python\\python.exe\" -I -B -c \"from searx.webapp import run; run()\"\r\n");
            s
        }
        _ => "#!/bin/sh\n# Starts the SearXNG Citrate Core installed on this computer (unmodified upstream,\n# AGPL-3.0-or-later; see LICENSES/). Settings come from SEARXNG_SETTINGS_PATH (127.0.0.1 only).\nset -eu\nhere=$(CDPATH= cd -- \"$(dirname -- \"$0\")/..\" && pwd -P)\nexec \"$here/python/bin/python3\" -I -B -c 'from searx.webapp import run; run()'\n".to_string(),
    }
}

/// The two pip steps. Neither can reach an index: `--no-index`, local files only.
pub fn pip_args(wheels: &Path, requirements: &Path, source: &Path) -> [Vec<String>; 2] {
    let common = [
        "-I",
        "-B",
        "-m",
        "pip",
        "install",
        "--disable-pip-version-check",
        "--no-input",
        "--no-index",
        "--no-compile",
        "--no-warn-script-location",
        "--no-cache-dir",
    ];
    let mut a: Vec<String> = common.iter().map(|s| s.to_string()).collect();
    a.extend(
        ["--require-hashes", "--only-binary=:all:", "--find-links"]
            .iter()
            .map(|s| s.to_string()),
    );
    a.push(wheels.to_string_lossy().into_owned());
    a.push("-r".into());
    a.push(requirements.to_string_lossy().into_owned());
    let mut b: Vec<String> = common.iter().map(|s| s.to_string()).collect();
    b.extend(
        ["--no-deps", "--no-build-isolation"]
            .iter()
            .map(|s| s.to_string()),
    );
    b.push(source.to_string_lossy().into_owned());
    [a, b]
}

// ---------------------------------------------------------------------------------------------
// Status

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupState {
    /// Downloading or installing now.
    Installing,
    /// The last attempt failed; another follows at `next_retry_at` (or on Retry).
    Failed,
    /// Installed and checked.
    Ready,
    /// This platform has no pinned parts.
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupStage {
    Downloading,
    Installing,
    Checking,
}

/// `status.json`. Hermes reads `state` and `detail` only; the rest is for the Settings card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupStatus {
    pub schema: u32,
    pub state: SetupState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<SetupStage>,
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// One plain sentence.
    pub detail: String,
    pub attempt: u32,
    pub updated_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_retry_at: Option<u64>,
}

impl SetupStatus {
    pub fn new(state: SetupState, detail: impl Into<String>, attempt: u32, now: u64) -> Self {
        SetupStatus {
            schema: 1,
            state,
            stage: None,
            done_bytes: 0,
            total_bytes: 0,
            detail: detail.into(),
            attempt,
            updated_at: now,
            next_retry_at: None,
        }
    }
}

/// Write `status.json` (temporary file, then rename).
pub fn write_status(local: &Path, s: &SetupStatus) -> Result<(), String> {
    make_private_dir(local)?;
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    let tmp = local.join(format!("{STATUS_FILE}.tmp"));
    fs::write(&tmp, text).map_err(|e| plain_io(&e))?;
    fs::rename(&tmp, local.join(STATUS_FILE)).map_err(|e| plain_io(&e))
}

/// The last status written, if any.
pub fn read_status(local: &Path) -> Option<SetupStatus> {
    let text = fs::read_to_string(local.join(STATUS_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

// ---------------------------------------------------------------------------------------------
// The commit point

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledTree {
    pub pin: String,
    pub dir: String,
    pub searxng: String,
    pub installed_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Current {
    pub schema: u32,
    pub current: InstalledTree,
    pub previous: Option<InstalledTree>,
}

fn read_current(local: &Path) -> Option<Current> {
    let c: Current =
        serde_json::from_str(&fs::read_to_string(local.join(CURRENT_FILE)).ok()?).ok()?;
    (c.schema == 1 && safe_pin_part(&c.current.dir)).then_some(c)
}

/// The launcher of the committed install, whichever pin it has, when it exists on disk.
pub fn installed_program(local: &Path, platform: Platform) -> Option<PathBuf> {
    let c = read_current(local)?;
    let exe = local.join(&c.current.dir).join(entrypoint_rel(platform));
    exe.is_file().then_some(exe)
}

/// True when the committed install is exactly this plan and its launcher exists.
pub fn is_current(local: &Path, plan: &Plan) -> bool {
    read_current(local).is_some_and(|c| c.current.pin == plan.pin)
        && local
            .join(plan.dir_name())
            .join(plan.entrypoint_rel())
            .is_file()
}

/// Make `tree` (a finished, checked install of `plan`) current: rename it into place, then
/// replace `current.json` (write, fsync, rename). The install before it stays as `previous`
/// (it may still be serving a search); anything older, the cache and staging are removed.
pub fn commit(local: &Path, plan: &Plan, tree: &Path, now: u64) -> Result<PathBuf, String> {
    let dir = plan.dir_name();
    let dest = local.join(&dir);
    if dest.exists() {
        fs::remove_dir_all(&dest).map_err(|e| plain_io(&e))?;
    }
    fs::rename(tree, &dest).map_err(|e| plain_io(&e))?;
    let old = read_current(local);
    let previous = old.map(|c| c.current).filter(|t| t.dir != dir);
    let cur = Current {
        schema: 1,
        current: InstalledTree {
            pin: plan.pin.clone(),
            dir: dir.clone(),
            searxng: plan.searxng_version.clone(),
            installed_at: now,
        },
        previous,
    };
    let text = serde_json::to_string_pretty(&cur).map_err(|e| e.to_string())?;
    let tmp = local.join(format!("{CURRENT_FILE}.tmp"));
    {
        let mut f = fs::File::create(&tmp).map_err(|e| plain_io(&e))?;
        f.write_all(text.as_bytes()).map_err(|e| plain_io(&e))?;
        f.sync_all().map_err(|e| plain_io(&e))?;
    }
    fs::rename(&tmp, local.join(CURRENT_FILE)).map_err(|e| plain_io(&e))?;
    if let Ok(f) = fs::File::open(local) {
        let _ = f.sync_all();
    }
    // Best effort from here: the commit is done.
    let keep: Vec<String> = std::iter::once(dir)
        .chain(cur.previous.iter().map(|p| p.dir.clone()))
        .collect();
    if let Ok(rd) = fs::read_dir(local) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_tree = e.path().is_dir() && !name.starts_with('.');
            if is_tree && !keep.contains(&name) {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    let _ = fs::remove_dir_all(local.join(CACHE));
    let _ = fs::remove_dir_all(local.join(STAGING));
    Ok(dest.join(plan.entrypoint_rel()))
}

// ---------------------------------------------------------------------------------------------
// Downloads

/// Hashes, counts and writes what the fetcher streams, reporting progress about once per MiB.
struct Tee<'a> {
    file: fs::File,
    hash: Sha256,
    n: u64,
    last: u64,
    on_bytes: &'a mut dyn FnMut(u64),
}

impl Write for Tee<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let k = self.file.write(buf)?;
        self.hash.update(&buf[..k]);
        self.n += k as u64;
        if self.n - self.last >= 1 << 20 {
            (self.on_bytes)(self.n - self.last);
            self.last = self.n;
        }
        Ok(k)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// `part` as a verified file in `cache` (named by its SHA-256). A file already there with the
/// right hash is reused without a download; a download with the wrong size or hash is deleted
/// and refused. `on_bytes` gets the bytes as they arrive (or the whole size for a reused file).
pub fn fetch_part(
    cache: &Path,
    part: &Part,
    fetcher: &dyn Fetcher,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<PathBuf, String> {
    make_private_dir(cache)?;
    let dest = cache.join(&part.sha256);
    if dest.is_file() {
        if sha256_file(&dest).as_deref() == Some(part.sha256.as_str()) {
            on_bytes(part.size);
            return Ok(dest);
        }
        let _ = fs::remove_file(&dest);
    }
    let tmp = cache.join(format!("{}.part", part.sha256));
    let file = fs::File::create(&tmp).map_err(|e| plain_io(&e))?;
    let mut tee = Tee {
        file,
        hash: Sha256::new(),
        n: 0,
        last: 0,
        on_bytes,
    };
    let got = fetcher.fetch(&part.url, part.size, &mut tee);
    let rest = tee.n - tee.last;
    (tee.on_bytes)(rest);
    let flushed = tee.file.flush().and_then(|_| tee.file.sync_all());
    let digest = hex::encode(tee.hash.finalize());
    let n = tee.n;
    let fail = |msg: String| {
        let _ = fs::remove_file(&tmp);
        Err(msg)
    };
    if let Err(e) = got {
        return fail(format!("downloading {} failed: {e}", part.label));
    }
    if let Err(e) = flushed {
        return fail(plain_io(&e));
    }
    if n != part.size {
        return fail(format!(
            "{} was {n} bytes, the pin says {}",
            part.label, part.size
        ));
    }
    if digest != part.sha256 {
        return fail(format!(
            "{} did not match its pinned SHA-256, so it was not used",
            part.label
        ));
    }
    fs::rename(&tmp, &dest).map_err(|e| plain_io(&e))?;
    Ok(dest)
}

fn sha256_file(p: &Path) -> Option<String> {
    let mut f = fs::File::open(p).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(hex::encode(h.finalize()))
}

// ---------------------------------------------------------------------------------------------
// The install

/// The steps that run programs. [`ProcessSteps`] is the only production implementation.
pub trait LocalSteps {
    /// Run the unpacked Python with `args` (a pip step), output into `log`.
    fn pip(&self, python: &Path, args: &[String], work: &Path, log: &Path) -> Result<(), String>;
    /// Start the launcher once on 127.0.0.1 with no engines and wait for `/healthz`.
    fn smoke(&self, launcher: &Path, work: &Path) -> Result<(), String>;
}

/// Progress for the status file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub stage: SetupStage,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

fn nonce() -> String {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}-{:x}", std::process::id(), t)
}

/// Install `plan` under `local` and commit it. Returns the launcher. A failure leaves the
/// committed install (if any) untouched; verified downloads stay in the cache for the next try.
pub fn install(
    local: &Path,
    plan: &Plan,
    fetcher: &dyn Fetcher,
    steps: &dyn LocalSteps,
    system_root: Option<&str>,
    now: u64,
    progress: &mut dyn FnMut(Progress),
) -> Result<PathBuf, String> {
    make_private_dir(local)?;
    let _ = fs::remove_dir_all(local.join(STAGING));
    let work = local.join(STAGING).join(nonce());
    fs::create_dir_all(&work).map_err(|e| plain_io(&e))?;
    let r = install_in(
        local,
        plan,
        fetcher,
        steps,
        system_root,
        now,
        progress,
        &work,
    );
    let _ = fs::remove_dir_all(local.join(STAGING));
    r
}

#[allow(clippy::too_many_arguments)]
fn install_in(
    local: &Path,
    plan: &Plan,
    fetcher: &dyn Fetcher,
    steps: &dyn LocalSteps,
    system_root: Option<&str>,
    now: u64,
    progress: &mut dyn FnMut(Progress),
    work: &Path,
) -> Result<PathBuf, String> {
    let total = plan.download_bytes();
    let mut done = 0u64;
    progress(Progress {
        stage: SetupStage::Downloading,
        done_bytes: 0,
        total_bytes: total,
    });
    let cache = local.join(CACHE);
    let mut files = Vec::new();
    for part in plan.parts() {
        let mut tick = |n: u64| {
            done = (done + n).min(total);
            progress(Progress {
                stage: SetupStage::Downloading,
                done_bytes: done,
                total_bytes: total,
            });
        };
        files.push(fetch_part(&cache, &part, fetcher, &mut tick)?);
    }
    progress(Progress {
        stage: SetupStage::Installing,
        done_bytes: total,
        total_bytes: total,
    });
    let tree = work.join("tree");
    extract(ArchiveFormat::TarGz, &files[0], &tree, "python")
        .map_err(|e| format!("unpacking the Python runtime failed: {e}"))?;
    let python = tree.join(python_rel(plan.platform));
    if !python.is_file() {
        return Err("the Python runtime has no interpreter where it should be".into());
    }
    let wheels = work.join("wheels");
    fs::create_dir_all(&wheels).map_err(|e| plain_io(&e))?;
    for (w, f) in plan.wheels.iter().zip(files.iter().skip(2)) {
        fs::copy(f, wheels.join(&w.filename)).map_err(|e| plain_io(&e))?;
    }
    let req = work.join("requirements.txt");
    fs::write(&req, plan.requirements_txt()).map_err(|e| plain_io(&e))?;
    let source = work.join("searxng-source.tar.gz");
    fs::copy(&files[1], &source).map_err(|e| plain_io(&e))?;
    let log = work.join("pip.log");
    for args in pip_args(&wheels, &req, &source) {
        steps.pip(&python, &args, work, &log)?;
    }
    let bin = tree.join("bin");
    fs::create_dir_all(&bin).map_err(|e| plain_io(&e))?;
    let launcher = tree.join(plan.entrypoint_rel());
    fs::write(&launcher, launcher_text(plan.platform, system_root)).map_err(|e| plain_io(&e))?;
    set_exec(&launcher)?;
    let lic = tree.join("LICENSES");
    fs::create_dir_all(&lic).map_err(|e| plain_io(&e))?;
    let agpl = licence_from_source(&files[1])?;
    fs::write(lic.join("SearXNG-AGPL-3.0-or-later.txt"), agpl).map_err(|e| plain_io(&e))?;
    fs::write(lic.join("SOURCE.txt"), plan.source_txt()).map_err(|e| plain_io(&e))?;
    progress(Progress {
        stage: SetupStage::Checking,
        done_bytes: total,
        total_bytes: total,
    });
    steps.smoke(&launcher, work)?;
    commit(local, plan, &tree, now)
}

/// The AGPL text from the top-level `LICENSE` of the SearXNG source archive.
pub fn licence_from_source(archive: &Path) -> Result<Vec<u8>, String> {
    let f = fs::File::open(archive).map_err(|e| plain_io(&e))?;
    let mut t = tar::Archive::new(flate2::read::GzDecoder::new(f));
    let entries = t
        .entries()
        .map_err(|e| format!("the SearXNG source: {e}"))?;
    for e in entries {
        let mut e = e.map_err(|e| format!("the SearXNG source: {e}"))?;
        let path = e
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() == 2 && parts[1] == "LICENSE" && e.header().entry_type().is_file() {
            let mut data = Vec::new();
            e.by_ref()
                .take(1 << 20)
                .read_to_end(&mut data)
                .map_err(|e| format!("the SearXNG source: {e}"))?;
            const AGPL: &[u8] = b"GNU AFFERO GENERAL PUBLIC LICENSE";
            if !data.windows(AGPL.len()).any(|w| w == AGPL) {
                return Err("the SearXNG source's LICENSE is not the AGPL".into());
            }
            return Ok(data);
        }
    }
    Err("the SearXNG source has no top-level LICENSE".into())
}

// ---------------------------------------------------------------------------------------------
// Running the steps

/// Runs pip and the first start as child processes with a scrubbed environment.
pub struct ProcessSteps {
    pub pip_timeout: Duration,
    pub smoke_timeout: Duration,
}

impl Default for ProcessSteps {
    fn default() -> Self {
        ProcessSteps {
            pip_timeout: PIP_TIMEOUT,
            smoke_timeout: SMOKE_TIMEOUT,
        }
    }
}

/// The only variables a step sees: no user pip configuration, no user site, no bytecode, a
/// private home and temp folder, and on Windows the system folder Python needs.
pub fn step_env(work: &Path) -> Vec<(String, String)> {
    let home = work.join("home").to_string_lossy().into_owned();
    let tmp = work.join("tmp").to_string_lossy().into_owned();
    let mut v: Vec<(String, String)> = vec![
        (
            "PIP_CONFIG_FILE".into(),
            if cfg!(windows) {
                "NUL".into()
            } else {
                "/dev/null".into()
            },
        ),
        ("PIP_NO_CACHE_DIR".into(), "1".into()),
        ("PIP_NO_INPUT".into(), "1".into()),
        ("PIP_DISABLE_PIP_VERSION_CHECK".into(), "1".into()),
        ("PIP_ROOT_USER_ACTION".into(), "ignore".into()),
        ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
        ("PYTHONNOUSERSITE".into(), "1".into()),
        ("LANG".into(), "C.UTF-8".into()),
        ("TMPDIR".into(), tmp.clone()),
        ("TEMP".into(), tmp.clone()),
        ("TMP".into(), tmp),
    ];
    if cfg!(windows) {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        v.push(("PATH".into(), format!("{root}\\System32;{root}")));
        v.push(("SystemRoot".into(), root.clone()));
        v.push(("WINDIR".into(), root));
        v.push(("USERPROFILE".into(), home.clone()));
        v.push(("APPDATA".into(), home.clone()));
        v.push(("LOCALAPPDATA".into(), home.clone()));
    } else {
        v.push(("PATH".into(), "/usr/bin:/bin".into()));
    }
    v.push(("HOME".into(), home));
    v
}

fn wait_with_timeout(child: &mut std::process::Child, timeout: Duration) -> Result<bool, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Ok(st.success()),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("a setup step took too long and was stopped".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(plain_io(&e)),
        }
    }
}

fn healthz(port: u16) -> bool {
    let Ok(mut s) = std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    ) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    if s.write_all(b"GET /healthz HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut head = [0u8; 12];
    s.read_exact(&mut head).is_ok() && head.starts_with(b"HTTP/1.") && &head[9..12] == b"200"
}

impl LocalSteps for ProcessSteps {
    fn pip(&self, python: &Path, args: &[String], work: &Path, log: &Path) -> Result<(), String> {
        for d in ["home", "tmp"] {
            fs::create_dir_all(work.join(d)).map_err(|e| plain_io(&e))?;
        }
        let out = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .map_err(|e| plain_io(&e))?;
        let err = out.try_clone().map_err(|e| plain_io(&e))?;
        let mut cmd = std::process::Command::new(python);
        cmd.env_clear()
            .envs(step_env(work))
            .args(args)
            .current_dir(work)
            .stdin(std::process::Stdio::null())
            .stdout(out)
            .stderr(err);
        let mut child = cmd
            .spawn()
            .map_err(|_| "the Python runtime could not be started".to_string())?;
        if wait_with_timeout(&mut child, self.pip_timeout)? {
            Ok(())
        } else {
            let tail = fs::read_to_string(log)
                .map(|t| t.lines().rev().take(3).collect::<Vec<_>>().join(" | "))
                .unwrap_or_default();
            Err(format!(
                "installing the search program's packages failed ({tail})"
            ))
        }
    }

    fn smoke(&self, launcher: &Path, work: &Path) -> Result<(), String> {
        let dir = work.join("smoke");
        fs::create_dir_all(&dir).map_err(|e| plain_io(&e))?;
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .map_err(|_| "no free loopback port".to_string())?;
        let mut secret = [0u8; 32];
        let _ = fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut secret));
        let secret_hex = hex::encode(Sha256::digest([&secret[..], nonce().as_bytes()].concat()));
        let settings = dir.join("settings.yml");
        let yml = format!(
            "use_default_settings:\n  engines:\n    keep_only: []\nserver:\n  bind_address: \"127.0.0.1\"\n  port: {port}\n  secret_key: \"{secret_hex}\"\n  limiter: false\n  public_instance: false\n  image_proxy: false\nsearch:\n  formats:\n    - json\n"
        );
        fs::write(&settings, yml).map_err(|e| plain_io(&e))?;
        let log = fs::File::create(dir.join("searxng.log")).map_err(|e| plain_io(&e))?;
        let log2 = log.try_clone().map_err(|e| plain_io(&e))?;
        let mut cmd = std::process::Command::new(launcher);
        cmd.env_clear()
            .envs(step_env(work))
            .env("SEARXNG_SETTINGS_PATH", &settings)
            .current_dir(&dir)
            .stdin(std::process::Stdio::null())
            .stdout(log)
            .stderr(log2);
        let mut child = cmd
            .spawn()
            .map_err(|_| "the search program could not be started".to_string())?;
        let deadline = Instant::now() + self.smoke_timeout;
        let ok = loop {
            if let Ok(Some(_)) = child.try_wait() {
                break false;
            }
            if healthz(port) {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(300));
        };
        let _ = child.kill();
        let _ = child.wait();
        if ok {
            Ok(())
        } else {
            let tail = fs::read_to_string(dir.join("searxng.log"))
                .map(|t| t.lines().rev().take(3).collect::<Vec<_>>().join(" | "))
                .unwrap_or_default();
            Err(format!(
                "the search program was installed but did not start ({tail})"
            ))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Small helpers

/// An I/O error in plain words.
pub fn plain_io(e: &std::io::Error) -> String {
    if e.raw_os_error() == Some(28)
        || e.raw_os_error() == Some(112)
        || e.kind() == std::io::ErrorKind::StorageFull
    {
        return "there is not enough free disk space (web search needs about 400 MB while it installs)".into();
    }
    if e.kind() == std::io::ErrorKind::PermissionDenied {
        return "Citrate Core could not write to its own data folder (permission denied)".into();
    }
    format!("a file operation failed: {e}")
}

fn make_private_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| plain_io(&e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| plain_io(&e))?;
    }
    Ok(())
}

fn set_exec(p: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).map_err(|e| plain_io(&e))?;
    }
    #[cfg(not(unix))]
    let _ = p;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pip_steps_never_name_an_index_and_always_check_hashes() {
        let [a, b] = pip_args(Path::new("/w"), Path::new("/r.txt"), Path::new("/s.tar.gz"));
        for v in [&a, &b] {
            assert!(v.iter().any(|x| x == "--no-index"));
            assert!(!v
                .iter()
                .any(|x| x.contains("index-url") || x.starts_with("http")));
        }
        assert!(a.iter().any(|x| x == "--require-hashes"));
        assert!(a.iter().any(|x| x == "--only-binary=:all:"));
        assert!(b.iter().any(|x| x == "--no-deps"));
    }

    #[test]
    fn a_full_disk_is_said_in_plain_words() {
        let e = std::io::Error::from_raw_os_error(28);
        assert!(plain_io(&e).contains("not enough free disk space"));
    }
}
