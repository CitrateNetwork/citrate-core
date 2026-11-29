//! L2-WP09, Core's half of the agent sandbox: the sandbox Core asks for when it starts an agent
//! session ([`spec_for`]), the folders it prepares for it ([`prepare_dirs`]), and what the launch
//! actually got ([`LaunchRecord`]), which caps the session's level ([`level_cap`]) and feeds the
//! level view ([`sandbox_view_for`]). A sign that the sandbox did not hold quarantines the
//! session (`quarantine`).
//!
//! The OS sandbox itself is citrate-agent-runtime `agent-shell::agent_sandbox` (Seatbelt on macOS,
//! bubblewrap on Linux; Windows per ADR-2026-11-28 in L2-WP11b). [`SessionSandboxSpec`] carries
//! the same fields as its `AgentSandboxSpec`, which re-checks every one before anything starts;
//! the conversion lands with the Rule-12 dependency on that crate (an L0 seam), and L1 starts every
//! agent process through it. Until then nothing here spawns anything.
//!
//! Data sources (Rule 7): the session's work folder from L1-WP04 (`citrate_acp_host::worktree`)
//! and its `.git` pointer file (which names the worktree's admin folder in the shared repository),
//! Core's own folders (the caller fills [`CorePaths`] from the Tauri path resolver: app data, local
//! data and config as deny roots, the app cache for harness state, the system temp folder), and the
//! fixed list of credential folders below.
//!
//! What the agent may write: its worktree, the worktree's admin folder (`<repo>/.git/worktrees/
//! <id>`, where git keeps the session's index and HEAD), a fresh scratch HOME under the system temp
//! folder, and the harness's state folder under Core's cache. Everything Core keeps (app data,
//! config, node data, keys) and the member's credential folders are deny roots.

use super::ipc::{sandbox_view, SandboxView};
use super::level::HicLevel;
use citrate_acp_host::worktree::WorkDir;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Credential, keychain and wallet folders under the member's home that no agent may read, even
/// through a read root above them (the sandbox's deny roots; `grant_deny.rs` keeps the
/// component-run copy for folder grants).
pub const HOME_DENY: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".config/gcloud",
    ".config/gh",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".password-store",
    "Library/Keychains",
    ".local/share/keyrings",
    ".citrate",
    ".citrate-wallet",
    ".ethereum",
    ".foundry/keystores",
    ".electrum",
    ".bitcoin",
    ".zsh_history",
    ".bash_history",
];

/// Core's folders the spec is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorePaths {
    /// The member's home.
    pub home: PathBuf,
    /// Core's app data, local data and config folders (deny roots).
    pub app_dirs: Vec<PathBuf>,
    /// Where each session's scratch HOME is made (`<temp>/citrate-agent`).
    pub temp_root: PathBuf,
    /// Where each harness keeps its state (`<app cache>`; the state is `agent-state/<runtime>`).
    pub state_root: PathBuf,
}

/// The session the sandbox is for.
#[derive(Debug, Clone)]
pub struct SessionLaunch<'a> {
    pub session_id: &'a str,
    /// The harness's runtime id (`codex`, `hermes`, ...): names its state folder.
    pub runtime: &'a str,
    pub workdir: &'a WorkDir,
    /// The harness install and toolchain folders it reads (absolute).
    pub read_roots: Vec<PathBuf>,
}

/// A git worktree's link to the shared repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitLink {
    pub common_dir: PathBuf,
    pub admin_dir: PathBuf,
}

/// What Core asks the OS sandbox for (field for field `agent_shell::agent_sandbox::AgentSandboxSpec`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSandboxSpec {
    pub worktree: PathBuf,
    pub git: Option<GitLink>,
    pub scratch_home: PathBuf,
    pub state_dirs: Vec<PathBuf>,
    pub read_roots: Vec<PathBuf>,
    pub deny_roots: Vec<PathBuf>,
    pub cwd: PathBuf,
}

impl SessionSandboxSpec {
    /// Every folder the agent may write.
    pub fn write_roots(&self) -> Vec<PathBuf> {
        let mut w: Vec<PathBuf> = self.git.iter().map(|g| g.admin_dir.clone()).collect();
        w.push(self.worktree.clone());
        w.push(self.scratch_home.clone());
        w.extend(self.state_dirs.iter().cloned());
        w
    }
}

/// `[a-z0-9]` then up to 63 of `[a-z0-9-]`: safe as one path segment.
fn valid_segment(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn canonical(p: &Path, what: &str) -> Result<PathBuf, String> {
    std::fs::canonicalize(p).map_err(|e| format!("{what} {} is unavailable: {e}", p.display()))
}

/// The shared git folder and this worktree's admin folder, from the worktree's `.git` pointer.
fn git_link(worktree: &Path) -> Result<GitLink, String> {
    let text = std::fs::read_to_string(worktree.join(".git"))
        .map_err(|e| format!("the worktree's .git pointer is unreadable: {e}"))?;
    let target = text
        .trim_end_matches(['\n', '\r'])
        .strip_prefix("gitdir: ")
        .ok_or("the worktree's .git is not a gitdir pointer")?;
    let admin = canonical(&worktree.join(target), "the worktree admin folder")?;
    let parent = admin.parent().filter(|p| p.ends_with("worktrees"));
    let common = parent
        .and_then(Path::parent)
        .ok_or("the worktree admin folder is not inside a worktrees folder")?;
    Ok(GitLink {
        common_dir: common.to_path_buf(),
        admin_dir: admin,
    })
}

/// The sandbox for `launch`. Computes paths only; [`prepare_dirs`] makes the folders.
pub fn spec_for(paths: &CorePaths, launch: &SessionLaunch) -> Result<SessionSandboxSpec, String> {
    if !valid_segment(launch.session_id) || !valid_segment(launch.runtime) {
        return Err("refused: the session or runtime id is not a plain name".into());
    }
    let worktree = canonical(launch.workdir.path(), "the session folder")?;
    let git = match launch.workdir {
        WorkDir::Worktree(_) => Some(git_link(&worktree)?),
        WorkDir::Folder { .. } => None,
    };
    let mut read_roots = Vec::new();
    for r in &launch.read_roots {
        if !r.is_absolute() {
            return Err(format!(
                "refused: the read root {} is relative",
                r.display()
            ));
        }
        read_roots.push(canonical(r, "the read root")?);
    }
    let mut deny_roots: Vec<PathBuf> = paths.app_dirs.clone();
    deny_roots.extend(HOME_DENY.iter().map(|d| paths.home.join(d)));
    let deny_roots = deny_roots
        .into_iter()
        .map(|d| std::fs::canonicalize(&d).unwrap_or(d))
        .collect();
    Ok(SessionSandboxSpec {
        cwd: worktree.clone(),
        worktree,
        git,
        scratch_home: paths.temp_root.join(launch.session_id),
        state_dirs: vec![paths.state_root.join("agent-state").join(launch.runtime)],
        read_roots,
        deny_roots,
    })
}

#[cfg(unix)]
fn private(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("cannot make {} private: {e}", dir.display()))
}

#[cfg(not(unix))]
fn private(_dir: &Path) -> Result<(), String> {
    Ok(())
}

/// Makes the scratch HOME fresh (an old one is removed; a link in its place is refused, never
/// followed) and the state folder, both owner-only.
pub fn prepare_dirs(spec: &SessionSandboxSpec) -> Result<(), String> {
    let home = &spec.scratch_home;
    match std::fs::symlink_metadata(home) {
        Ok(m) if m.file_type().is_dir() => std::fs::remove_dir_all(home)
            .map_err(|e| format!("cannot clear the old scratch HOME: {e}"))?,
        Ok(_) => {
            return Err("refused: something other than a folder is at the scratch HOME".into())
        }
        Err(_) => {}
    }
    if let Some(parent) = home.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot make the temp root: {e}"))?;
        private(parent)?;
    }
    std::fs::create_dir(home).map_err(|e| format!("cannot make the scratch HOME: {e}"))?;
    private(home)?;
    for s in &spec.state_dirs {
        if std::fs::symlink_metadata(s).is_ok_and(|m| !m.file_type().is_dir()) {
            return Err("refused: something other than a folder is at the state folder".into());
        }
        std::fs::create_dir_all(s).map_err(|e| format!("cannot make the state folder: {e}"))?;
        private(s)?;
    }
    Ok(())
}

/// What a launch actually got (from the sandbox's own summary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRecord {
    pub session_id: String,
    /// `seatbelt`, `bubblewrap`, `appcontainer` or `none`.
    pub backend: &'static str,
    pub enforced: bool,
    /// `denied` (no network), `proxy` (L2-WP10) or `allowed` (not enforced).
    pub network: &'static str,
    /// Why the sandbox is not enforced.
    pub reason: Option<String>,
    pub worktree: PathBuf,
    pub at_ms: u64,
}

impl LaunchRecord {
    /// `ActionRequest::in_sandbox` for this session's requests: set by Core from this record,
    /// never by the agent.
    pub fn in_sandbox(&self) -> bool {
        self.enforced
    }
}

/// HIC-3 only with an enforced sandbox: a session with no launch record, or one whose sandbox is
/// not enforced, runs at HIC-1. Other levels are unchanged.
pub fn level_cap(level: HicLevel, launch: Option<&LaunchRecord>) -> HicLevel {
    match level {
        HicLevel::Sandboxed if !launch.is_some_and(LaunchRecord::in_sandbox) => {
            HicLevel::ApproveEach
        }
        other => other,
    }
}

/// The level view's sandbox: the session's launch record when there is one, else what this
/// platform's backend would give (core #1007).
pub fn sandbox_view_for(launch: Option<&LaunchRecord>) -> SandboxView {
    match launch {
        Some(r) => SandboxView {
            backend: r.backend,
            network: r.network,
        },
        None => sandbox_view(),
    }
}

/// The launch records of running sessions (one per session; the newest launch wins).
#[derive(Default)]
pub struct LaunchRegistry(Mutex<HashMap<String, LaunchRecord>>);

impl LaunchRegistry {
    pub fn put(&self, r: LaunchRecord) {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.insert(r.session_id.clone(), r);
    }
    pub fn get(&self, session_id: &str) -> Option<LaunchRecord> {
        let m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.get(session_id).cloned()
    }
    pub fn remove(&self, session_id: &str) {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.remove(session_id);
    }
}
