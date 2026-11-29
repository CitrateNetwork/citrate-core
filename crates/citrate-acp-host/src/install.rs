//! Core's install folder for agents and their runtimes (L1-WP13b), and the launch check that only
//! lets files in it run.
//!
//! Layout, under Core's app data folder (never inside an agent home `<app data>/agents/<id>/home`
//! or a session root):
//!
//! ```text
//! <app data>/agent-installs/agents/<id>/<version>/...      an agent's pinned file and its tree
//! <app data>/agent-installs/runtimes/<runtime>/<version>/... a pinned runtime (Node)
//! ```
//!
//! After an install, [`InstallLayout::seal`] makes the version folder read-only (folders `0555`,
//! files `0444`, or `0555` when they were executable) together with the folders between it and the
//! root. [`InstallLayout::check_launchable`] refuses a launch whose file is outside its install
//! folder, is or sits under a symlink, is writable by mode bits (or any folder on the way is), or
//! lies inside a folder the agent works in.
//!
//! Limits, stated plainly: these are path and mode checks made by Core before the spawn. A process
//! running as the same user can still `chmod` the tree back and swap a file between the check, the
//! hash and the exec. The boundary that closes that is the L2-WP09 process sandbox (agents run
//! without write access to the install folder), which is not on main yet. Nothing here installs or
//! downloads anything: the component updater (WP13) waits on the signing ceremony (L1-Q2).

use std::path::{Component, Path, PathBuf};

/// The install folder's name under Core's app data folder.
pub const INSTALLS_DIR: &str = "agent-installs";
const AGENTS: &str = "agents";
const RUNTIMES: &str = "runtimes";

/// The lock's platform key for this build (`release/agents.lock.json` artifact `platform`), or
/// `None` where no agent runtime is pinned.
pub fn host_platform() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("darwin-aarch64")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("darwin-x86_64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux-x86_64")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("linux-aarch64")
    } else {
        None
    }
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

/// Refuses an entry another user could change: owned by someone other than this user or root.
#[cfg(unix)]
fn check_owner(p: &Path, m: &std::fs::Metadata) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt as _;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    if m.uid() == me || m.uid() == 0 {
        Ok(())
    } else {
        Err(format!(
            "{} is owned by another user; not started",
            p.display()
        ))
    }
}

/// Write bits that make `p` refused: `mask` is `0o222` below the root, `0o022` for the root.
#[cfg(unix)]
fn writable(m: &std::fs::Metadata, mask: u32) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    m.permissions().mode() & mask != 0
}

/// Off Unix only the read-only attribute is checked (ACLs are not).
#[cfg(not(unix))]
fn writable(m: &std::fs::Metadata, mask: u32) -> bool {
    mask == 0o222 && !m.permissions().readonly()
}

/// Where agents and runtimes are installed, under Core's app data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallLayout {
    root: PathBuf,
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
        component("agent id", id)?;
        component("version", version)?;
        Ok(self.root.join(AGENTS).join(id).join(version))
    }

    /// `<root>/runtimes/<runtime>/<version>`.
    pub fn runtime_dir(&self, runtime: &str, version: &str) -> Result<PathBuf, String> {
        component("runtime", runtime)?;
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

    /// Starts an install into `dir` (from [`Self::agent_dir`] or [`Self::runtime_dir`]): reopens
    /// the folders between the root and `dir` for the owner and creates `dir` itself. Refused when
    /// `dir` exists (a version folder is never rewritten) or anything on the way is a symlink.
    /// [`Self::seal`] closes the tree again.
    pub fn begin(&self, dir: &Path) -> Result<(), String> {
        let parts = self.parts(dir)?;
        std::fs::create_dir_all(&self.root).map_err(|e| format!("{}: {e}", self.root.display()))?;
        if meta(&self.root)?.file_type().is_symlink() {
            return Err(format!("{} is a symlink; refused", self.root.display()));
        }
        let mut p = self.root.clone();
        for (i, part) in parts.iter().enumerate() {
            p.push(part);
            match std::fs::symlink_metadata(&p) {
                Ok(_) if i == parts.len() - 1 => {
                    return Err(format!("{} is already installed", p.display()))
                }
                Ok(m) if m.is_dir() && !m.file_type().is_symlink() => set_mode(&p, 0o755)?,
                Ok(_) => return Err(format!("{} is not a plain folder; refused", p.display())),
                Err(_) => std::fs::create_dir(&p).map_err(|e| format!("{}: {e}", p.display()))?,
            }
        }
        Ok(())
    }

    /// Makes an installed tree read-only: every folder `0555`, every file `0444` (`0555` when it
    /// had an execute bit), then the folders between the root and `dir` `0555`. Links are left as
    /// they are only when they stay inside `dir` (relative, no `..` past it); any other link is
    /// refused, and so is a `dir` that is not an install folder.
    pub fn seal(&self, dir: &Path) -> Result<(), String> {
        let parts = self.parts(dir)?;
        if !meta(dir)?.is_dir() {
            return Err(format!("{} is not a plain folder; refused", dir.display()));
        }
        seal_tree(dir, dir)?;
        let mut p = self.root.clone();
        for part in &parts[..parts.len() - 1] {
            p.push(part);
            set_mode(&p, 0o555)?;
        }
        Ok(())
    }

    /// Refuses unless `file` may be launched from the install folder `within` (an
    /// [`Self::agent_dir`] or [`Self::runtime_dir`]): `file` is not inside any of `deny` (the
    /// agent's home, the launch folder; the reason names which), lies lexically below `within`,
    /// is a regular file with one name and no setuid, setgid or sticky bit, and neither it nor any
    /// folder between it and the root is a symlink, writable by mode bits or owned by another user;
    /// the root itself must not be a symlink or writable by group or others. Mode bits only: ACLs
    /// (macOS `chmod +a`, Windows) are not read.
    pub fn check_launchable(
        &self,
        within: &Path,
        file: &Path,
        deny: &[(&str, &Path)],
    ) -> Result<(), String> {
        let refuse = |why: String| Err(format!("{}: {why}; not started", file.display()));
        if let Some((label, _)) = deny.iter().find(|(_, d)| inside(file, d)) {
            return refuse(format!("it is inside {label}"));
        }
        self.parts(within)?;
        let rest = match below(within, file) {
            Some(r) if !r.is_empty() => r,
            _ => {
                return refuse(format!(
                    "it is not in its install folder {}",
                    within.display()
                ))
            }
        };
        let root = match std::fs::symlink_metadata(&self.root) {
            Ok(m) => m,
            Err(e) => return refuse(format!("no install root {} ({e})", self.root.display())),
        };
        if root.file_type().is_symlink() || writable(&root, 0o022) {
            return refuse(format!(
                "the install root {} is a symlink or writable by others",
                self.root.display()
            ));
        }
        #[cfg(unix)]
        check_owner(&self.root, &root)?;
        let mut p = self.root.clone();
        let steps = below(&self.root, within)
            .into_iter()
            .flatten()
            .chain(rest.iter().copied());
        for step in steps {
            p.push(step);
            let m = match std::fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(e) => return refuse(format!("{} is not installed ({e})", p.display())),
            };
            if m.file_type().is_symlink() {
                return refuse(format!("{} is a symlink", p.display()));
            }
            if writable(&m, 0o222) {
                return refuse(format!("{} is writable", p.display()));
            }
            #[cfg(unix)]
            check_owner(&p, &m)?;
        }
        let m = meta(file)?;
        if !m.is_file() {
            return refuse("it is not a regular file".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
            // A second name elsewhere shares the inode, so the file is not only the folder's.
            if m.nlink() != 1 {
                return refuse(format!("it has {} hard links", m.nlink()));
            }
            if m.permissions().mode() & 0o7000 != 0 {
                return refuse("it has a setuid, setgid or sticky bit".into());
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
fn set_mode(p: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
        .map_err(|e| format!("{}: {e}", p.display()))
}

#[cfg(not(unix))]
fn set_mode(p: &Path, mode: u32) -> Result<(), String> {
    let mut perm = meta(p)?.permissions();
    perm.set_readonly(mode & 0o200 == 0);
    std::fs::set_permissions(p, perm).map_err(|e| format!("{}: {e}", p.display()))
}

/// Seals `p` and everything below it (children first), refusing a link that leaves `top`.
fn seal_tree(top: &Path, p: &Path) -> Result<(), String> {
    let m = meta(p)?;
    let ft = m.file_type();
    if ft.is_symlink() {
        let target = std::fs::read_link(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let parent = p.parent().unwrap_or(top);
        let stays = target.is_relative() && {
            // Resolve the link's components against its folder without touching the disk.
            let mut at: Vec<_> = below(top, parent).unwrap_or_default();
            target.components().all(|c| match c {
                Component::Normal(n) => {
                    at.push(n);
                    true
                }
                Component::CurDir => true,
                Component::ParentDir => at.pop().is_some(),
                _ => false,
            })
        };
        return if stays {
            Ok(())
        } else {
            Err(format!(
                "{} links outside the install folder; refused",
                p.display()
            ))
        };
    }
    if ft.is_dir() {
        let entries = std::fs::read_dir(p).map_err(|e| format!("{}: {e}", p.display()))?;
        for e in entries {
            let e = e.map_err(|e| format!("{}: {e}", p.display()))?;
            seal_tree(top, &e.path())?;
        }
        return set_mode(p, 0o555);
    }
    if !ft.is_file() {
        return Err(format!("{} is not a file or folder; refused", p.display()));
    }
    set_mode(p, if is_exec(&m) { 0o555 } else { 0o444 })
}

#[cfg(unix)]
fn is_exec(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    m.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_exec(_: &std::fs::Metadata) -> bool {
    false
}
