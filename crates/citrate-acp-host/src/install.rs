//! Core's install folder for agents and their runtimes (L1-WP13b), and the launch check that only
//! lets files in it run.
//!
//! Layout, under Core's app data folder (never inside an agent home `<app data>/agents/<id>/home`
//! or a session root):
//!
//! ```text
//! <app data>/agent-installs/agents/<id>/<version>/...      an agent's installed package or binary
//! <app data>/agent-installs/runtimes/<runtime>/<version>/... a pinned runtime (Node) and Core's preload
//! <app data>/agent-installs/.staging/                      installs in progress
//! <app data>/agent-installs/.install.lock                  one install at a time
//! ```
//!
//! An install is staged ([`InstallLayout::begin`]), then [`Staging::commit`] makes the staged tree
//! read-only (folders `0555`, files `0444`, or `0555` when they were executable) and renames it
//! into place; a version folder is never rewritten. [`InstallLayout::check_launchable`] refuses a
//! launch whose file is outside its install folder, is or sits under a symlink, is writable by mode
//! bits (or any folder on its way inside the sealed version tree is; the shared parents may be the
//! owner's to write, never group's or others'), or lies inside a folder the agent works in. Ids are
//! lowercase, and the shared parents (`<root>`, `agents|runtimes`, `<id>`) must be plain folders,
//! never links, at begin, commit and remove; the commit rename never replaces anything.
//!
//! What is hash-checked at spawn (`registry::verify_pin`, with the runtime pin of L1-WP13b part 1):
//! a native agent's binary, or a Node agent's entry script, Core's Node binary and Core's preload. The rest of an installed tree is
//! mode-checked only (sealed at install), not hashed at launch.
//!
//! Limits, stated plainly: these are path and mode checks made by Core before the spawn. A process
//! running as the same user can still `chmod` the tree back and swap a file between the check, the
//! hash and the exec. The boundary that closes that is the L2-WP09 process sandbox (agents run
//! without write access to the install folder), which is not on main yet. Off Unix the launch
//! check refuses every launch: it relies on mode bits. ACLs are not read. Nothing here downloads
//! anything: the component updater (WP13) waits on the signing ceremony (L1-Q2).

use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};

/// The install folder's name under Core's app data folder.
pub const INSTALLS_DIR: &str = "agent-installs";
const AGENTS: &str = "agents";
const RUNTIMES: &str = "runtimes";
const STAGING: &str = ".staging";
const LOCK_FILE: &str = ".install.lock";

/// Where Core's Node preload sits inside the Node runtime folder.
pub const NODE_PRELOAD_PATH: &str = "citrate/preload.cjs";

/// Core's Node preload, loaded with `--require` before an agent's entry script (and, through
/// `NODE_OPTIONS`, by every Node process the agent starts). Node computes its CommonJS global
/// module folders (`$HOME/.node_modules`, `$HOME/.node_libraries`, `NODE_PATH`) at startup from
/// the environment, and the agent's `HOME` is its own writable home; this recomputes them without
/// `HOME`, `USERPROFILE` and `NODE_PATH`, leaving only the sealed `<runtime>/lib/node`, and then
/// puts the environment back. Clearing `Module.globalPaths` alone does not work: it is a copy.
/// Checked against the pinned Node 22.23.5 on the build host
/// (`tests/install_tests.rs::the_preload_keeps_the_pinned_node_off_the_homes_global_module_folders`).
pub const NODE_PRELOAD_JS: &str = r#""use strict";
// Citrate Core: drop the home's global module folders (see citrate-acp-host src/install.rs).
const Module = require("module");
const env = process.env;
const saved = { HOME: env.HOME, USERPROFILE: env.USERPROFILE, NODE_PATH: env.NODE_PATH };
delete env.HOME;
delete env.USERPROFILE;
delete env.NODE_PATH;
try {
  Module._initPaths();
} finally {
  for (const [k, v] of Object.entries(saved)) if (v !== undefined) env[k] = v;
}
"#;

/// The sha256 of [`NODE_PRELOAD_JS`], the pin its installed copy must match at spawn.
pub fn node_preload_sha256() -> [u8; 32] {
    Sha256::digest(NODE_PRELOAD_JS.as_bytes()).into()
}

/// One path component from the lock (an id or a version): plain characters only, so it can never
/// name a parent, a hidden file or another folder.
fn component(what: &str, s: &str) -> Result<(), String> {
    let ok = !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b));
    if ok {
        Ok(())
    } else {
        Err(format!("{what} {s:?} is not a plain path component"))
    }
}

/// An agent or runtime id: a plain component in lowercase, so two ids never share a folder on a
/// case-insensitive disk.
fn id_component(what: &str, s: &str) -> Result<(), String> {
    component(what, s)?;
    if s.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(format!("{what} {s:?} must be lowercase"));
    }
    Ok(())
}

/// Renames `from` to `to`, refused (never replacing) when anything is at `to`.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn rename_no_replace(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt as _;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|e| e.to_string());
    let (f, t) = (c(from)?, c(to)?);
    // SAFETY: both paths are NUL-terminated CStrings that outlive the call; renameat2 only reads
    // them, and AT_FDCWD resolves them like rename(2).
    let r = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            f.as_ptr(),
            libc::AT_FDCWD,
            t.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(format!(
            "{}: {}",
            to.display(),
            std::io::Error::last_os_error()
        ))
    }
}

/// Renames `from` to `to`, refused (never replacing) when anything is at `to`.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn rename_no_replace(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt as _;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|e| e.to_string());
    let (f, t) = (c(from)?, c(to)?);
    // SAFETY: both paths are NUL-terminated CStrings that outlive the call; renamex_np only reads
    // them.
    let r = unsafe { libc::renamex_np(f.as_ptr(), t.as_ptr(), libc::RENAME_EXCL) };
    if r == 0 {
        Ok(())
    } else {
        Err(format!(
            "{}: {}",
            to.display(),
            std::io::Error::last_os_error()
        ))
    }
}

/// Elsewhere: a check, then the rename (launches are refused off Linux and macOS's checks anyway).
#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios"
)))]
fn rename_no_replace(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(format!("{}: already exists", to.display()));
    }
    std::fs::rename(from, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// `p` exists and is a plain folder (not a link, not a file).
fn existing_plain_dir(p: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => Ok(()),
        _ => Err(format!("{} is not a plain folder; refused", p.display())),
    }
}

/// The plain components of `path` below `base`, or `None` when it is not lexically below it (a
/// `..`, `.` or root component never counts as below).
fn below<'a>(base: &Path, path: &'a Path) -> Option<Vec<&'a std::ffi::OsStr>> {
    let rest = path.strip_prefix(base).ok()?;
    rest.components()
        .map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect()
}

/// `p` is `base` or lies inside it, compared as written and, where both resolve, canonically.
#[cfg(unix)]
fn inside(p: &Path, base: &Path) -> bool {
    if p.starts_with(base) {
        return true;
    }
    match (std::fs::canonicalize(p), std::fs::canonicalize(base)) {
        (Ok(a), Ok(b)) => a.starts_with(b),
        _ => false,
    }
}

fn meta(p: &Path) -> Result<std::fs::Metadata, String> {
    std::fs::symlink_metadata(p).map_err(|e| format!("{}: {e}", p.display()))
}

fn io(p: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", p.display())
}

/// Refuses an entry another user could change: owned by someone other than this user or root.
#[cfg(unix)]
fn check_owner(p: &Path, m: &std::fs::Metadata) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt as _;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    if m.uid() == me || m.uid() == 0 {
        Ok(())
    } else {
        // The uids stay out of the reason (it reaches logs).
        Err(format!(
            "{} is owned by a user other than this one or root; not started",
            p.display()
        ))
    }
}

#[cfg(unix)]
fn mode_of(m: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    m.permissions().mode()
}

/// Sets `p`'s mode without following a link: the entry is opened with `O_NOFOLLOW` (and
/// `O_NONBLOCK`, so a FIFO swapped in never blocks), checked to be the same inode as `m`, and
/// changed through its descriptor.
#[cfg(unix)]
fn set_mode(p: &Path, m: &std::fs::Metadata, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(p)
        .map_err(io(p))?;
    let now = f.metadata().map_err(io(p))?;
    if (now.dev(), now.ino()) != (m.dev(), m.ino()) {
        return Err(format!(
            "{} changed while it was sealed; refused",
            p.display()
        ));
    }
    f.set_permissions(std::fs::Permissions::from_mode(mode))
        .map_err(io(p))
}

#[cfg(not(unix))]
fn set_mode(p: &Path, m: &std::fs::Metadata, mode: u32) -> Result<(), String> {
    let mut perm = m.permissions();
    perm.set_readonly(mode & 0o200 == 0);
    std::fs::set_permissions(p, perm).map_err(io(p))
}

/// Creates the folder `p` with mode `0755` set explicitly (not left to the umask).
fn make_dir(p: &Path) -> Result<(), String> {
    std::fs::create_dir(p).map_err(io(p))?;
    set_mode(p, &meta(p)?, 0o755)
}

/// A fresh suffix for a staging name (with the pid, never reused by a later install or removal).
fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default()
}

/// Holds the install lock (one install or removal at a time) until dropped.
struct InstallLock {
    _file: std::fs::File,
}

#[cfg(unix)]
fn take_lock(path: &Path) -> Result<InstallLock, String> {
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::os::unix::io::AsRawFd as _;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(io(path))?;
    // SAFETY: flock on a descriptor this function owns; it only blocks until the lock is free.
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(format!(
            "{}: {}",
            path.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(InstallLock { _file: f })
}

/// Off Unix installs are not serialized (and no launch passes the check there anyway).
#[cfg(not(unix))]
fn take_lock(path: &Path) -> Result<InstallLock, String> {
    Ok(InstallLock {
        _file: std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(io(path))?,
    })
}

/// Where agents and runtimes are installed, under Core's app data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallLayout {
    root: PathBuf,
}

/// An install in progress: write the tree into [`Staging::path`], then [`Staging::commit`] it.
/// Dropped without a commit (or after [`Staging::abort`]) it leaves nothing behind. It holds the
/// install lock, so installs run one at a time.
pub struct Staging {
    tmp: PathBuf,
    dest: PathBuf,
    /// The root and the shared parents of `dest`, checked again just before the rename.
    parents: Vec<PathBuf>,
    done: bool,
    _lock: InstallLock,
}

impl Staging {
    /// The staging folder to write the tree into (not the final path).
    pub fn path(&self) -> &Path {
        &self.tmp
    }

    /// Seals the staged tree ([`seal_tree`]) and renames it to its version folder; refused when
    /// that folder (or anything at its path, a link included) already exists.
    pub fn commit(mut self) -> Result<(), String> {
        if std::fs::symlink_metadata(&self.dest).is_ok() {
            return Err(format!(
                "{} is already installed; a version folder is never rewritten",
                self.dest.display()
            ));
        }
        // The children first; the top folder last, after the rename (renaming a folder to a new
        // parent needs write on the folder itself, to update its `..`).
        for e in std::fs::read_dir(&self.tmp).map_err(io(&self.tmp))? {
            seal_tree(&self.tmp, &e.map_err(io(&self.tmp))?.path())?;
        }
        // A shared parent swapped for a link since `begin` would carry the tree outside.
        for p in &self.parents {
            existing_plain_dir(p)?;
        }
        rename_no_replace(&self.tmp, &self.dest)?;
        self.done = true;
        set_mode(&self.dest, &meta(&self.dest)?, 0o555)
    }

    /// Drops the staged tree.
    pub fn abort(mut self) -> Result<(), String> {
        self.done = true;
        remove_tree(&self.tmp)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.done {
            let _ = remove_tree(&self.tmp);
        }
    }
}

/// Deletes a (possibly sealed) tree without following a link: folders are reopened for the owner
/// first, links are removed as links.
fn remove_tree(p: &Path) -> Result<(), String> {
    let Ok(m) = std::fs::symlink_metadata(p) else {
        return Ok(());
    };
    if m.is_dir() {
        set_mode(p, &m, 0o700)?;
        for e in std::fs::read_dir(p).map_err(io(p))? {
            remove_tree(&e.map_err(io(p))?.path())?;
        }
        std::fs::remove_dir(p).map_err(io(p))
    } else {
        std::fs::remove_file(p).map_err(io(p))
    }
}

impl InstallLayout {
    /// `<app_data>/agent-installs`.
    pub fn new(app_data: &Path) -> InstallLayout {
        InstallLayout {
            root: app_data.join(INSTALLS_DIR),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// `<root>/agents/<id>/<version>`.
    pub fn agent_dir(&self, id: &str, version: &str) -> Result<PathBuf, String> {
        id_component("agent id", id)?;
        component("version", version)?;
        Ok(self.root.join(AGENTS).join(id).join(version))
    }

    /// `<root>/runtimes/<runtime>/<version>`.
    pub fn runtime_dir(&self, runtime: &str, version: &str) -> Result<PathBuf, String> {
        id_component("runtime", runtime)?;
        component("version", version)?;
        Ok(self.root.join(RUNTIMES).join(runtime).join(version))
    }

    /// The parts of an install folder below the root: `[agents|runtimes, id, version]`.
    fn parts<'a>(&self, dir: &'a Path) -> Result<Vec<&'a std::ffi::OsStr>, String> {
        match below(&self.root, dir) {
            Some(p) if p.len() == 3 && (p[0] == AGENTS || p[0] == RUNTIMES) => Ok(p),
            _ => Err(format!(
                "{} is not an install folder under {}",
                dir.display(),
                self.root.display()
            )),
        }
    }

    /// The root and the shared parents of an install folder (`[root, root/kind, root/kind/id]`).
    fn parents(&self, parts: &[&std::ffi::OsStr]) -> Vec<PathBuf> {
        let mut out = vec![self.root.clone()];
        let mut p = self.root.clone();
        for part in &parts[..2] {
            p.push(part);
            out.push(p.clone());
        }
        out
    }

    /// The root (created `0755` if missing; refused if it is a link), and the install lock.
    fn open_root(&self) -> Result<InstallLock, String> {
        if std::fs::symlink_metadata(&self.root).is_err() {
            if let Some(parent) = self.root.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            // Another installer may create it first; either way it must end up a plain folder.
            match std::fs::create_dir(&self.root) {
                Ok(()) => set_mode(&self.root, &meta(&self.root)?, 0o755)?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("{}: {e}", self.root.display())),
            }
        }
        if !meta(&self.root)?.is_dir() {
            return Err(format!(
                "{} is not a plain folder; refused",
                self.root.display()
            ));
        }
        take_lock(&self.root.join(LOCK_FILE))
    }

    /// `p`, a plain folder (created `0755` when missing); refused when something else is there.
    fn plain_dir(p: &Path) -> Result<(), String> {
        match std::fs::symlink_metadata(p) {
            Ok(m) if m.is_dir() => Ok(()),
            Ok(_) => Err(format!("{} is not a plain folder; refused", p.display())),
            Err(_) => make_dir(p),
        }
    }

    /// Starts an install of `dir` (from [`Self::agent_dir`] or [`Self::runtime_dir`]): takes the
    /// install lock, makes the shared parents, and answers a fresh staging folder under
    /// `<root>/.staging`. A staging folder left by a crash is never reused and blocks nothing.
    /// The lock is held until the [`Staging`] is committed, aborted or dropped, so a second
    /// `begin` (in any thread or process) waits for it: never hold two at once.
    pub fn begin(&self, dir: &Path) -> Result<Staging, String> {
        let parts = self.parts(dir)?;
        let lock = self.open_root()?;
        let mut p = self.root.clone();
        for part in &parts[..2] {
            p.push(part);
            Self::plain_dir(&p)?;
        }
        let staging = self.root.join(STAGING);
        Self::plain_dir(&staging)?;
        let name = parts
            .iter()
            .map(|s| s.to_string_lossy())
            .collect::<Vec<_>>()
            .join("-");
        let tmp = staging.join(format!("{name}-{}-{}", std::process::id(), nanos()));
        make_dir(&tmp)?;
        Ok(Staging {
            tmp,
            dest: dir.to_path_buf(),
            parents: self.parents(&parts),
            done: false,
            _lock: lock,
        })
    }

    /// Removes an installed version folder: under the install lock it is renamed into staging
    /// first, so no launch ever sees a half-deleted tree, then deleted.
    pub fn remove(&self, dir: &Path) -> Result<(), String> {
        let parts = self.parts(dir)?;
        let _lock = self.open_root()?;
        // Never through a linked parent: the folder removed must be the one under the root.
        for p in self.parents(&parts) {
            existing_plain_dir(&p)?;
        }
        let m = meta(dir)?;
        if !m.is_dir() {
            return Err(format!("{} is not a plain folder; refused", dir.display()));
        }
        // Reopened for the owner: renaming a folder to a new parent needs write on it.
        set_mode(dir, &m, 0o700)?;
        let staging = self.root.join(STAGING);
        Self::plain_dir(&staging)?;
        let name = parts
            .iter()
            .map(|s| s.to_string_lossy())
            .collect::<Vec<_>>()
            .join("-");
        let tmp = staging.join(format!(
            "removing-{name}-{}-{}",
            std::process::id(),
            nanos()
        ));
        rename_no_replace(dir, &tmp)?;
        remove_tree(&tmp)
    }

    /// Refuses unless `file` may be launched from the install folder `within` (an
    /// [`Self::agent_dir`] or [`Self::runtime_dir`]): `file` is not inside any of `deny` (the
    /// agent's home, the launch folder; the reason names which), lies lexically below `within`,
    /// is a regular file with one name and no setuid, setgid or sticky bit, and neither it nor any
    /// folder on the way is a symlink or owned by another user. Write bits: none on `within` and
    /// below; no group or other write on the root and the shared parents. Mode bits only: ACLs are
    /// not read, and off Unix every launch is refused.
    pub fn check_launchable(
        &self,
        within: &Path,
        file: &Path,
        deny: &[(&str, &Path)],
    ) -> Result<(), String> {
        #[cfg(not(unix))]
        {
            let _ = (within, deny);
            Err(format!(
                "{}: the install folder checks need Unix mode bits; not started on this platform",
                file.display()
            ))
        }
        #[cfg(unix)]
        self.check_launchable_unix(within, file, deny)
    }

    #[cfg(unix)]
    fn check_launchable_unix(
        &self,
        within: &Path,
        file: &Path,
        deny: &[(&str, &Path)],
    ) -> Result<(), String> {
        use std::os::unix::fs::MetadataExt as _;
        let refuse = |why: String| Err(format!("{}: {why}; not started", file.display()));
        if let Some((label, _)) = deny.iter().find(|(_, d)| inside(file, d)) {
            return refuse(format!("it is inside {label}"));
        }
        let parts = self.parts(within)?;
        let rest = match below(within, file) {
            Some(r) if !r.is_empty() => r,
            _ => {
                return refuse(format!(
                    "it is not in its install folder {}",
                    within.display()
                ))
            }
        };
        // (path component, write bits refused there): the shared parents may be the owner's to
        // write (installs land there); the sealed version tree may not be written at all.
        let steps = parts
            .iter()
            .enumerate()
            .map(|(i, c)| (*c, if i < 2 { 0o022 } else { 0o222 }))
            .chain(rest.iter().map(|c| (*c, 0o222)));
        let mut p = self.root.clone();
        for (step, mask) in std::iter::once((std::ffi::OsStr::new(""), 0o022)).chain(steps) {
            if !step.is_empty() {
                p.push(step);
            }
            let m = match std::fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(e) => return refuse(format!("{} is not installed ({e})", p.display())),
            };
            if m.file_type().is_symlink() {
                return refuse(format!("{} is a symlink", p.display()));
            }
            if mode_of(&m) & mask != 0 {
                return refuse(format!("{} is writable", p.display()));
            }
            check_owner(&p, &m)?;
        }
        let m = meta(file)?;
        if !m.is_file() {
            return refuse("it is not a regular file".into());
        }
        // A second name elsewhere shares the inode, so the file is not only the folder's.
        if m.nlink() != 1 {
            return refuse(format!("it has {} hard links", m.nlink()));
        }
        if mode_of(&m) & 0o7000 != 0 {
            return refuse("it has a setuid, setgid or sticky bit".into());
        }
        Ok(())
    }
}

/// Seals `p` and everything below it (children first). A link is kept only when it resolves,
/// both as written and on disk, to the same entry inside `top`: its target is relative, its `..`
/// never climbs above `top`, and the resolved path equals that lexical one, so no link reaches
/// outside through another link (and the link means the same after the rename into place). A
/// dangling link is refused.
fn seal_tree(top: &Path, p: &Path) -> Result<(), String> {
    let m = meta(p)?;
    let ft = m.file_type();
    if ft.is_symlink() {
        let refuse = || {
            Err(format!(
                "{} links outside the install folder, through another link, or to nothing; refused",
                p.display()
            ))
        };
        let target = std::fs::read_link(p).map_err(io(p))?;
        let parent = p.parent().unwrap_or(top);
        let mut at: Vec<_> = below(top, parent).unwrap_or_default();
        let lexical_ok = target.is_relative()
            && target.components().all(|c| match c {
                Component::Normal(n) => {
                    at.push(n);
                    true
                }
                Component::CurDir => true,
                Component::ParentDir => at.pop().is_some(),
                _ => false,
            });
        if !lexical_ok {
            return refuse();
        }
        let (Ok(real), Ok(top_real)) = (std::fs::canonicalize(p), std::fs::canonicalize(top))
        else {
            return refuse();
        };
        let lexical: PathBuf = at.iter().fold(top_real.clone(), |acc, c| acc.join(c));
        return if real == lexical && real.starts_with(&top_real) {
            Ok(())
        } else {
            refuse()
        };
    }
    if ft.is_dir() {
        for e in std::fs::read_dir(p).map_err(io(p))? {
            seal_tree(top, &e.map_err(io(p))?.path())?;
        }
        return set_mode(p, &m, 0o555);
    }
    if !ft.is_file() {
        return Err(format!("{} is not a file or folder; refused", p.display()));
    }
    // The mode is set through the inode, so a second name elsewhere would change too.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if m.nlink() != 1 {
            return Err(format!(
                "{} has {} hard links; refused",
                p.display(),
                m.nlink()
            ));
        }
    }
    set_mode(p, &m, if is_exec(&m) { 0o555 } else { 0o444 })
}

#[cfg(unix)]
fn is_exec(m: &std::fs::Metadata) -> bool {
    mode_of(m) & 0o111 != 0
}

#[cfg(not(unix))]
fn is_exec(_: &std::fs::Metadata) -> bool {
    false
}
