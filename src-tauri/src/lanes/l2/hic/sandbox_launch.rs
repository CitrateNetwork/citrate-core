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
    // The member's own agent logins and password managers.
    ".codex",
    ".claude",
    ".config/op",
    ".op",
    ".config/hub",
    ".terraform.d/credentials.tfrc.json",
    // Browser profiles (cookies, saved passwords, wallet extensions).
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Chromium",
    "Library/Application Support/BraveSoftware",
    "Library/Application Support/Microsoft Edge",
    "Library/Application Support/Firefox",
    "Library/Application Support/Arc",
    "Library/Application Support/Vivaldi",
    "Library/Application Support/com.operasoftware.Opera",
    "Library/Safari",
    "Library/Cookies",
    ".mozilla",
    ".config/google-chrome",
    ".config/chromium",
    ".config/BraveSoftware",
    ".config/microsoft-edge",
];

/// Core's folders the spec is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorePaths {
    /// The member's home.
    pub home: PathBuf,
    /// Core's app data, local data and config folders (deny roots).
    pub app_dirs: Vec<PathBuf>,
    /// Where each session's scratch HOME is made: a per-user folder (the app cache, or
    /// `$XDG_RUNTIME_DIR` on Linux), never a shared one such as `/tmp`. [`prepare_dirs`] refuses
    /// it unless it is a real folder owned by this user with mode 0700.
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

/// `p` with its longest existing prefix resolved (a deny root need not exist, but a link above it,
/// such as a linked `~/.config`, must not stop it from matching).
fn canonical_prefix(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut cur = p;
    loop {
        if let Ok(c) = std::fs::canonicalize(cur) {
            return rest
                .iter()
                .rev()
                .fold(c, |acc: PathBuf, part| acc.join(part));
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                cur = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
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
        .map(|d| canonical_prefix(&d))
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

/// A folder that is ours alone: a real folder (not a link), owned by this user, mode 0700.
#[cfg(unix)]
fn check_private(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let m = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("refused: {} is unavailable: {e}", dir.display()))?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    if !m.file_type().is_dir() || m.uid() != me || m.permissions().mode() & 0o777 != 0o700 {
        return Err(format!(
            "refused: {} must be a folder owned by this user with mode 0700",
            dir.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_private(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.file_type().is_dir() => Ok(()),
        _ => Err(format!("refused: {} must be a real folder", dir.display())),
    }
}

/// Creates one folder level, owner-only from the start (never through a link), or accepts an
/// existing one that passes [`check_private`].
fn private_level(dir: &Path) -> Result<(), String> {
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        b.mode(0o700);
    }
    match b.create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("cannot make {}: {e}", dir.display())),
    }
    check_private(dir)
}

/// Makes the scratch HOME fresh and the state folder, owner-only, one level at a time and never
/// through a link. The scratch root must already be ours (a real folder, this user's, mode 0700)
/// or be made here under an existing parent; anything else is refused before any change. An old
/// scratch HOME is removed only once it too passes that check.
pub fn prepare_dirs(spec: &SessionSandboxSpec) -> Result<(), String> {
    let home = &spec.scratch_home;
    let root = home
        .parent()
        .ok_or("refused: the scratch HOME has no parent folder")?;
    private_level(root)?;
    match std::fs::symlink_metadata(home) {
        Ok(_) => {
            check_private(home)?;
            std::fs::remove_dir_all(home)
                .map_err(|e| format!("cannot clear the old scratch HOME: {e}"))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("refused: the scratch HOME is unavailable: {e}")),
    }
    private_level(home)?;
    for s in &spec.state_dirs {
        let runtime_level = s
            .parent()
            .ok_or("refused: the state folder has no parent")?;
        // The app's own cache folder, under the member's home.
        if let Some(cache) = runtime_level.parent() {
            std::fs::create_dir_all(cache)
                .map_err(|e| format!("cannot make the app cache folder: {e}"))?;
        }
        private_level(runtime_level)?;
        private_level(s)?;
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
    /// The effective user id Core ran as when it started the agent (`launcher_euid`).
    pub core_euid: u32,
}

/// The effective user id of this process (`u32::MAX` off Unix, where there is no root uid).
pub fn launcher_euid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() }
    }
    #[cfg(not(unix))]
    {
        u32::MAX
    }
}

impl LaunchRecord {
    /// `ActionRequest::in_sandbox` for this session's requests: set by Core from this record,
    /// never by the agent. A launch by a root Core is never counted as enforced: the sandbox is
    /// built for an unprivileged member.
    pub fn in_sandbox(&self) -> bool {
        self.enforced && self.core_euid != 0
    }
}

/// HIC-3 only with an enforced sandbox: a session with no launch record, one whose sandbox is not
/// enforced, or one Core started as root, runs at HIC-1. Other levels are unchanged.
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

// ------------------------------------------------------------------------------------------------
// Windows: the sandbox's crash journal (L2-WP11b)
// ------------------------------------------------------------------------------------------------
//
// The Windows sandbox changes the permissions of member files for a session (grants on the
// session folders, protected copies on `.git`, `.env*` and deny roots) and puts them back when the
// session ends. It writes each change to a journal first, so a crash, kill or power loss is undone
// at the next start (citrate-agent-runtime `agent_sandbox_windows::recover_journals`). Recovery
// rewrites whatever permissions a journal lists with the member's full rights, so the journal
// folder is a privileged input: it must sit under Core's own folders (a deny root, never granted)
// and outside everything a session may read or write, and recovery must run before any session
// starts. These are Core's halves of both conditions; the runtime call lands with Core's
// dependency on the agent runtime crates (an L0 seam).

/// The folder the Windows sandbox journals to: `<app local data>/agent/sandbox-journal`.
pub fn sandbox_journal_dir(app_local_data: &Path) -> PathBuf {
    app_local_data.join("agent").join("sandbox-journal")
}

/// Whether `a` is `b` or inside it, or `b` is inside `a` (compared on resolved prefixes).
fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Refuses a journal folder that is relative, equal to, inside, or holding any folder the session
/// `spec` may write or read, or not inside one of Core's own folders (`core_dirs`: the app data,
/// local data and config folders).
pub fn check_journal_dir(
    spec: &SessionSandboxSpec,
    dir: &Path,
    core_dirs: &[PathBuf],
) -> Result<(), String> {
    if !dir.is_absolute() {
        return Err(format!(
            "refused: the sandbox journal folder {} is relative",
            dir.display()
        ));
    }
    let d = canonical_prefix(dir);
    let mut roots = spec.write_roots();
    roots.extend(spec.read_roots.iter().cloned());
    if let Some(r) = roots.iter().find(|r| overlaps(&d, &canonical_prefix(r))) {
        return Err(format!(
            "refused: the sandbox journal folder {} overlaps the session folder {}",
            dir.display(),
            r.display()
        ));
    }
    if !core_dirs.iter().any(|c| d.starts_with(canonical_prefix(c))) {
        return Err(format!(
            "refused: the sandbox journal folder {} is not inside Core's own folders",
            dir.display()
        ));
    }
    Ok(())
}

/// Makes the journal folder (and its parents), the last level owner-only and never through a
/// link, or accepts an existing one that passes the same check.
pub fn prepare_journal_dir(dir: &Path) -> Result<(), String> {
    let parent = dir
        .parent()
        .ok_or("refused: the sandbox journal folder has no parent")?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("cannot make {}: {e}", parent.display()))?;
    private_level(dir)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RecoveryState {
    Pending,
    Done(usize),
    Failed(String),
}

/// Whether this start replayed the sandbox journals an earlier run left (Windows). Core records
/// the result of `recover_journals` once, at start, before any session; a Windows sandbox launch
/// is refused until then. A failed recovery keeps its journals for the next start and is shown;
/// it does not stop new sessions, whose AppContainer profiles are new.
#[derive(Debug)]
pub struct JournalRecovery(Mutex<RecoveryState>);

impl JournalRecovery {
    /// Recovery has not run yet.
    pub fn pending() -> Self {
        JournalRecovery(Mutex::new(RecoveryState::Pending))
    }

    /// Pending on Windows; elsewhere there is no journal, so nothing to wait for.
    pub fn for_this_platform() -> Self {
        let s = if cfg!(windows) {
            RecoveryState::Pending
        } else {
            RecoveryState::Done(0)
        };
        JournalRecovery(Mutex::new(s))
    }

    /// The result of `recover_journals`: how many journals were undone, or why it failed.
    pub fn record(&self, r: Result<usize, String>) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *s = match r {
            Ok(n) => RecoveryState::Done(n),
            Err(e) => RecoveryState::Failed(e),
        };
    }

    /// `Ok` once recovery ran at this start.
    pub fn launch_allowed(&self) -> Result<(), String> {
        match &*self.0.lock().unwrap_or_else(|e| e.into_inner()) {
            RecoveryState::Pending => Err(
                "refused: the sandbox journals from the last run have not been recovered yet"
                    .into(),
            ),
            RecoveryState::Done(_) | RecoveryState::Failed(_) => Ok(()),
        }
    }

    /// How many journals this start undid, once recovery succeeded.
    pub fn recovered(&self) -> Option<usize> {
        match &*self.0.lock().unwrap_or_else(|e| e.into_inner()) {
            RecoveryState::Done(n) => Some(*n),
            _ => None,
        }
    }

    /// Why recovery failed, for the member.
    pub fn problem(&self) -> Option<String> {
        match &*self.0.lock().unwrap_or_else(|e| e.into_inner()) {
            RecoveryState::Failed(e) => Some(format!(
                "Undoing an interrupted sandbox session's permission changes failed ({e}); Core tries again at the next start."
            )),
            _ => None,
        }
    }
}
