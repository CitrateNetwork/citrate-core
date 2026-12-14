//! One git worktree per session (L1-WP04). A session in a git workspace works in
//! `<workspace>/.citrate/worktrees/<id>` on branch `agent/<runtime>/<id>`, made from the current
//! HEAD; closing it keeps any commit that is on no other branch and any uncommitted change.
//!
//! Data source (Rule 7): the workspace's own git repository, read and changed only through the
//! `git` program at a fixed system path ([`GIT_CANDIDATES`]) (`git worktree`, `rev-parse`,
//! `rev-list`, `status`, `ls-files`, `config`), run with the repository named explicitly, an
//! environment cleared to a fixed `PATH`, no system or global config, and hooks, fsmonitor and
//! submodule recursion switched off on the command line.
//!
//! Core runs git outside any agent sandbox, in a repository an agent can write, so it acts only on
//! a repository whose local and per-worktree config holds nothing but the keys in
//! [`allowed_key`] (no include, `includeIf`, hook, filter, driver, program or work-tree key) and
//! whose `info/attributes` is empty; the check runs in the workspace before a worktree is made and
//! again in the workspace and the agent's worktree before close. That narrows, but does not close,
//! the window between a check and the git command after it: an agent process still alive (one that
//! left its process group) can change the config in between. Keeping the shared `.git` out of the
//! agent's reach is the L2-WP09 sandbox's job, and the session commands must not be wired to this
//! module before that sandbox lands.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

/// The folder, under the workspace, that holds Core's worktrees.
pub const WORKTREES_DIR: [&str; 2] = [".citrate", "worktrees"];

/// The line added to the repository's `info/exclude` (never to a tracked `.gitignore`).
pub const EXCLUDE_LINE: &str = "/.citrate/";

/// The longest worktree id.
pub const MAX_ID_LEN: usize = 64;

/// A session's worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// The workspace repository (canonical).
    pub repo_root: PathBuf,
    pub path: PathBuf,
    pub branch: String,
    /// The commit HEAD was on when the worktree was made.
    pub base_rev: String,
}

/// Where a session works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkDir {
    Worktree(Worktree),
    /// The workspace folder itself (no git, no commit yet, or no worktree asked for), and why.
    Folder {
        path: PathBuf,
        reason: String,
    },
}

impl WorkDir {
    pub fn path(&self) -> &Path {
        match self {
            WorkDir::Worktree(w) => &w.path,
            WorkDir::Folder { path, .. } => path,
        }
    }
}

/// What closing a worktree did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Closed {
    /// Clean and fully on other branches: the worktree and its branch are gone.
    Removed,
    /// Kept, with the branch that holds the work and why.
    Kept {
        branch: String,
        path: PathBuf,
        reason: String,
    },
}

/// What [`WorktreeManager::recover`] finds under Core's worktree folder after a restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// Registered with git, its folder present, on its own `agent/<runtime>/<id>` branch: Core can
    /// close it as one it made (its `base_rev` is the worktree's HEAD now, the commit it was made
    /// from is not recorded).
    Recoverable(Worktree),
    /// Anything else under the folder: reported, never changed.
    Orphaned {
        path: PathBuf,
        branch: Option<String>,
        reason: String,
    },
}

/// `agent/<runtime>/<id>` split, or `None` for any other name.
fn agent_branch(branch: &str) -> Option<(&str, &str)> {
    let rest = branch.strip_prefix("agent/")?;
    let (runtime, id) = rest.split_once('/')?;
    (valid_runtime(runtime) && valid_worktree_id(id)).then_some((runtime, id))
}

/// `[a-z0-9]` then up to 63 of `[a-z0-9-]`: safe as a path segment and in a branch name.
pub fn valid_worktree_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= MAX_ID_LEN
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// A runtime id as `agent_auth::AgentId` accepts it: a letter, then `[a-z0-9-]`, up to 32.
fn valid_runtime(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && !id.ends_with('-')
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// A fresh 16-hex worktree id (unique, not secret): the time, the process, a counter and the
/// standard library's per-process random hash keys, through sha256.
pub fn new_worktree_id() -> String {
    use std::hash::{BuildHasher as _, Hasher as _};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNT.fetch_add(1, SeqCst));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut s = Sha256::new();
    s.update(nanos.to_le_bytes());
    s.update(std::process::id().to_le_bytes());
    s.update(h.finish().to_le_bytes());
    hex::encode(&s.finalize()[..8])
}

/// Where Core looks for git, in order: system paths only, never the inherited `PATH`.
pub const GIT_CANDIDATES: [&str; 3] = [
    "/usr/bin/git",
    "/opt/homebrew/bin/git",
    "/usr/local/bin/git",
];

/// The first [`GIT_CANDIDATES`] entry that is a regular file not writable by group or others
/// (the final file only; its parent folders are not checked, and `/usr/bin/git` always exists on
/// macOS, where it is the system shim).
fn git_program() -> Result<&'static Path, String> {
    for c in GIT_CANDIDATES {
        let Ok(m) = std::fs::metadata(c) else {
            continue;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if m.permissions().mode() & 0o022 != 0 {
                continue;
            }
        }
        if m.is_file() {
            return Ok(Path::new(c));
        }
    }
    Err("git is not installed at a system path; no worktree".into())
}

/// The only `PATH` git runs with (its own helpers live next to it or under its exec path).
const GIT_PATH_ENV: &str = "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin";

/// Runs `git -C <dir> <args>` with a cleared environment and the repository's commands off.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    match git_code(dir, args)? {
        (0, out) => Ok(out),
        (_, err) => Err(err),
    }
}

/// [`git`] that answers the exit code with stdout (0) or the error text (any other code).
fn git_code(dir: &Path, args: &[&str]) -> Result<(i32, String), String> {
    let mut cmd = Command::new(git_program()?);
    cmd.env_clear()
        .env("PATH", GIT_PATH_ENV)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .env("LC_ALL", "C")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(["-c", "submodule.recurse=false"])
        .args(args)
        .stdin(std::process::Stdio::null());
    let out = cmd.output().map_err(|e| format!("git did not run: {e}"))?;
    if out.status.success() {
        return Ok((
            0,
            String::from_utf8_lossy(&out.stdout).trim_end().to_string(),
        ));
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let msg = format!(
        "git {}: {}",
        args.first().copied().unwrap_or(""),
        err.trim().chars().take(300).collect::<String>()
    );
    // A signal (no code) is never 0 or 1.
    Ok((out.status.code().unwrap_or(-1), msg))
}

/// The local and per-worktree config keys a repository may hold for Core to act on it. Anything
/// else (an include, `includeIf`, `hook.*`, `filter.*`, a diff or merge driver, a program, an
/// alias, `core.worktree`, `core.fsmonitor`, `core.hooksPath`, ...) makes Core refuse.
pub fn allowed_key(key: &str) -> bool {
    const EXACT: [&str; 22] = [
        "core.repositoryformatversion",
        "core.filemode",
        "core.bare",
        "core.logallrefupdates",
        "core.ignorecase",
        "core.precomposeunicode",
        "core.symlinks",
        "core.autocrlf",
        "core.eol",
        "core.safecrlf",
        "extensions.worktreeconfig",
        "extensions.objectformat",
        "extensions.refstorage",
        "init.defaultbranch",
        "user.name",
        "user.email",
        "user.signingkey",
        "commit.gpgsign",
        "tag.gpgsign",
        "pull.rebase",
        "pull.ff",
        "push.autosetupremote",
    ];
    let k = key.to_ascii_lowercase();
    if EXACT.contains(&k.as_str()) {
        return true;
    }
    // `<section>.<subsection>.<variable>`: the subsection may hold dots, the variable never does.
    let (Some((section, _)), Some((_, var))) = (k.split_once('.'), k.rsplit_once('.')) else {
        return false;
    };
    match section {
        "remote" => ["url", "pushurl", "fetch", "tagopt", "prune"].contains(&var),
        "branch" => ["remote", "merge", "rebase", "pushremote"].contains(&var),
        _ => false,
    }
}

/// Refuses a repository Core must not run git in: any local or per-worktree config key outside
/// [`allowed_key`] (as git reads the config in `dir`, so that worktree's own `config.worktree`
/// counts), or a non-empty `info/attributes`. Fails closed on anything git cannot read.
fn check_repo_config(dir: &Path) -> Result<(), String> {
    let refuse = |what: String| {
        Err(format!(
            "{what}; Core runs git only in a repository whose config holds no includes, hooks, filters, drivers or programs, so no worktree"
        ))
    };
    let list = git(dir, &["config", "--list", "--show-scope", "-z"])?;
    // `-z --show-scope`: `<scope> NUL <key> LF <value> NUL` per entry (no LF without a value).
    let mut fields = list.split('\0');
    while let Some(scope) = fields.next().filter(|f| !f.is_empty()) {
        let Some(entry) = fields.next() else {
            return refuse("the repository config could not be read".into());
        };
        let key = entry.split('\n').next().unwrap_or(entry);
        match scope {
            // Core's own `-c` overrides.
            "command" => {}
            "local" | "worktree" if allowed_key(key) => {}
            _ => return refuse(format!("the repository config sets {key} ({scope})")),
        }
    }
    let rel = git(dir, &["rev-parse", "--git-path", "info/attributes"])?;
    match read_small_file(&dir.join(rel)) {
        Ok(None) => {}
        Ok(Some(b)) if b.iter().all(u8::is_ascii_whitespace) => {}
        Ok(Some(_)) => return refuse("the repository has info/attributes".into()),
        Err(e) => return refuse(format!("info/attributes: {e}")),
    }
    Ok(())
}

/// The most Core reads of a repository's `info/` file.
const SMALL_FILE_CAP: u64 = 1 << 20;

/// Reads a regular file of at most [`SMALL_FILE_CAP`] bytes without following a link and without
/// blocking on a FIFO (opened non-blocking, then checked to be a regular file on the open handle).
/// `Ok(None)` when it does not exist.
fn read_small_file(path: &Path) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read as _;
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let f = match o.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{} cannot be read ({e})", path.display())),
    };
    let m = f
        .metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !m.is_file() || m.len() > SMALL_FILE_CAP {
        return Err(format!(
            "{} is not a regular file of at most {SMALL_FILE_CAP} bytes",
            path.display()
        ));
    }
    let mut b = Vec::new();
    f.take(SMALL_FILE_CAP)
        .read_to_end(&mut b)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(b))
}

/// The entries of `git worktree list --porcelain`, each as its attribute lines, from the `-z`
/// form (NUL after each attribute, an empty field between entries) or the newline form older git
/// prints (a blank line between entries).
pub fn porcelain_entries(list: &str) -> Vec<Vec<&str>> {
    let (entries, fields) = if list.contains('\0') {
        ("\0\0", '\0')
    } else {
        ("\n\n", '\n')
    };
    list.split(entries)
        .map(|e| {
            e.split(fields)
                .filter(|f| !f.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|e| !e.is_empty())
        .collect()
}

/// Whether the worktree at `path` has `branch` checked out, asked of that worktree itself.
fn on_branch(path: &Path, branch: &str) -> bool {
    git(path, &["symbolic-ref", "-q", "HEAD"])
        .is_ok_and(|r| r.trim().strip_prefix("refs/heads/") == Some(branch))
}

/// Prunes stale worktree entries, but only when every stale entry is one of Core's (under
/// `root`): a member's own worktree on a drive that is not mounted right now is never pruned.
fn prune_own(ws: &Path, root: &Path) -> Result<(), String> {
    let list = git(ws, &["worktree", "list", "--porcelain"])?;
    // Porcelain entries are separated by a blank line; a stale one carries a `prunable` line.
    let stale: Vec<&str> = list
        .split("\n\n")
        .filter(|e| e.lines().any(|l| l.starts_with("prunable")))
        .filter_map(|e| e.lines().find_map(|l| l.strip_prefix("worktree ")))
        .collect();
    if !stale.is_empty() && stale.iter().all(|p| Path::new(p).parent() == Some(root)) {
        git(ws, &["worktree", "prune"])?;
    }
    Ok(())
}

/// Creates each folder of `parts` under `base` that is missing; refuses one that is a link.
fn ensure_real_dirs(base: &Path, parts: &[&str]) -> Result<PathBuf, String> {
    let mut p = base.to_path_buf();
    for part in parts {
        p.push(part);
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(format!("{} is a link; no worktree", p.display()))
            }
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(format!("{} is not a folder; no worktree", p.display())),
            Err(_) => {
                let mut b = std::fs::DirBuilder::new();
                #[cfg(unix)]
                std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
                b.create(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            }
        }
    }
    Ok(p)
}

/// The worktrees of one workspace.
#[derive(Debug, Clone)]
pub struct WorktreeManager {
    workspace: PathBuf,
    /// Set when the workspace is the top level of a git repository.
    is_repo: bool,
}

impl WorktreeManager {
    /// Opens `workspace` (canonicalized). In a git workspace, worktree entries whose folder is gone
    /// are pruned first.
    pub fn open(workspace: &Path) -> Result<WorktreeManager, String> {
        let ws = workspace
            .canonicalize()
            .map_err(|e| format!("workspace {}: {e}", workspace.display()))?;
        if !ws.is_dir() {
            return Err(format!("workspace {} is not a folder", ws.display()));
        }
        // The workspace counts as a repository only when it has a `.git` folder of its own and is
        // that repository's top level: a folder inside a larger repository (a home folder kept in
        // git) is a plain folder. A `.git` that is a file or a link (it can point at any repository)
        // or a top level elsewhere (`core.worktree`) is refused.
        let is_repo = match std::fs::symlink_metadata(ws.join(".git")) {
            Err(_) => false,
            Ok(m) if m.is_dir() => {
                let top = git(&ws, &["rev-parse", "--show-toplevel"])
                    .ok()
                    .and_then(|t| PathBuf::from(t).canonicalize().ok());
                if top.as_deref() != Some(ws.as_path()) {
                    return Err(format!(
                        "{} is not the top level of its repository; no worktree",
                        ws.display()
                    ));
                }
                true
            }
            Ok(_) => {
                return Err(format!(
                    "{}/.git is not a folder; no worktree",
                    ws.display()
                ))
            }
        };
        if is_repo {
            prune_own(&ws, &ws.join(WORKTREES_DIR[0]).join(WORKTREES_DIR[1]))?;
        }
        Ok(WorktreeManager {
            workspace: ws,
            is_repo,
        })
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    fn folder(&self, reason: &str) -> WorkDir {
        WorkDir::Folder {
            path: self.workspace.clone(),
            reason: reason.to_string(),
        }
    }

    /// The working folder for session `id` of `runtime`: a new worktree on `agent/<runtime>/<id>`
    /// from HEAD, or the workspace folder itself when it is not a repository or has no commit.
    pub fn create(&self, runtime: &str, id: &str) -> Result<WorkDir, String> {
        if !valid_runtime(runtime) {
            return Err(format!("{runtime:?} is not a runtime id"));
        }
        if !valid_worktree_id(id) {
            return Err(format!("{id:?} is not a worktree id"));
        }
        if !self.is_repo {
            return Ok(self.folder("the workspace is not a git repository"));
        }
        check_repo_config(&self.workspace)?;
        let Ok(base_rev) = git(
            &self.workspace,
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        ) else {
            return Ok(self.folder("the repository has no commit yet"));
        };
        let branch = format!("agent/{runtime}/{id}");
        git(&self.workspace, &["check-ref-format", "--branch", &branch])?;
        self.exclude_citrate_dir()?;
        let root = ensure_real_dirs(&self.workspace, &WORKTREES_DIR)?;
        let path = root.join(id);
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(format!("{} already exists; no worktree", path.display()));
        }
        let p = path.to_string_lossy().into_owned();
        // Checked again right before git follows the path (narrows a swap to a link).
        ensure_real_dirs(&self.workspace, &WORKTREES_DIR)?;
        // `p` is absolute, so git never reads it as an option.
        git(
            &self.workspace,
            &["worktree", "add", "-q", "-b", &branch, &p, &base_rev],
        )?;
        let canon = path.canonicalize().ok().filter(|c| c.starts_with(&root));
        let Some(canon) = canon else {
            // Undo the registration and the branch: `worktree remove --force` deletes the checkout
            // at the recorded path, or fails (and leaves it) when the link moved again.
            let _ = git(&self.workspace, &["worktree", "remove", "--force", &p]);
            let _ = git(&self.workspace, &["branch", "-D", &branch]);
            return Err(format!("{} left the workspace; undone", path.display()));
        };
        Ok(WorkDir::Worktree(Worktree {
            repo_root: self.workspace.clone(),
            path: canon,
            branch,
            base_rev,
        }))
    }

    /// Adds [`EXCLUDE_LINE`] to the repository's `info/exclude` once.
    fn exclude_citrate_dir(&self) -> Result<(), String> {
        let rel = git(
            &self.workspace,
            &["rev-parse", "--git-path", "info/exclude"],
        )?;
        let file = self.workspace.join(rel);
        let info = file
            .parent()
            .ok_or_else(|| format!("{} has no folder", file.display()))?;
        // The workspace's `.git` is a real folder (checked at open); `info` and the file must not
        // be links either.
        for p in [info, file.as_path()] {
            if std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(format!("{} is a link; no worktree", p.display()));
            }
        }
        let bytes = read_small_file(&file)?.unwrap_or_default();
        if bytes
            .split(|b| *b == b'\n')
            .any(|l| l.trim_ascii() == EXCLUDE_LINE.as_bytes())
        {
            return Ok(());
        }
        std::fs::create_dir_all(info).map_err(|e| format!("{}: {e}", info.display()))?;
        let sep = if bytes.is_empty() || bytes.ends_with(b"\n") {
            ""
        } else {
            "\n"
        };
        use std::io::Write as _;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .and_then(|mut f| f.write_all(format!("{sep}{EXCLUDE_LINE}\n").as_bytes()))
            .map_err(|e| format!("{}: {e}", file.display()))
    }

    /// Rebuilds the list of Core's worktrees in this workspace from `git worktree list --porcelain
    /// -z`, or its newline form on git before 2.36 (stale entries were pruned at [`Self::open`]): every entry under
    /// `<workspace>/.citrate/worktrees/`, and every folder there git does not list. The main
    /// worktree and the member's own worktrees elsewhere are left out. Nothing is changed.
    pub fn recover(&self) -> Result<Vec<Found>, String> {
        let root = self.workspace.join(WORKTREES_DIR[0]).join(WORKTREES_DIR[1]);
        if !self.is_repo || !std::fs::symlink_metadata(&root).is_ok_and(|m| m.is_dir()) {
            return Ok(vec![]);
        }
        // `-z` needs git 2.36; older git (Ubuntu 22.04 ships 2.34) refuses the switch and is read
        // in the newline form. There a path holding a newline could pose as another entry, so each
        // entry recovered from that form is checked against the worktree's own HEAD below.
        let (list, newline_form) =
            match git(&self.workspace, &["worktree", "list", "--porcelain", "-z"]) {
                Ok(l) => (l, false),
                Err(e) if e.contains("unknown switch") => (
                    git(&self.workspace, &["worktree", "list", "--porcelain"])?,
                    true,
                ),
                Err(e) => return Err(e),
            };
        let mut found = Vec::new();
        let mut listed = Vec::new();
        for entry in porcelain_entries(&list) {
            let mut path = None;
            let (mut head, mut branch, mut detached, mut odd) = (None, None, false, None);
            for f in entry {
                let (k, v) = f.split_once(' ').unwrap_or((f, ""));
                match k {
                    "worktree" => path = Some(PathBuf::from(v)),
                    "HEAD" => head = Some(v.to_string()),
                    "branch" => {
                        branch = Some(v.strip_prefix("refs/heads/").unwrap_or(v).to_string())
                    }
                    "detached" => detached = true,
                    "locked" | "prunable" | "bare" => odd = Some(k.to_string()),
                    _ => {}
                }
            }
            let Some(path) = path.filter(|p| p.parent() == Some(root.as_path())) else {
                continue;
            };
            listed.push(path.clone());
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let orphan = |reason: String| Found::Orphaned {
                path: path.clone(),
                branch: branch.clone(),
                reason,
            };
            found.push(match (&branch, odd, head) {
                (_, Some(k), _) => orphan(format!("git marks the worktree {k}")),
                (None, _, _) if detached => orphan("its HEAD is detached".into()),
                // A name starting with `-` would read as an option: never used.
                (Some(b), None, Some(head))
                    if !b.starts_with('-')
                        && agent_branch(b).is_some_and(|(_, id)| id == name)
                        && (!newline_form || on_branch(&path, b)) =>
                {
                    Found::Recoverable(Worktree {
                        repo_root: self.workspace.clone(),
                        path: path.clone(),
                        branch: b.clone(),
                        base_rev: head,
                    })
                }
                (Some(b), _, _) => orphan(format!("it is on {b}, not on agent/<runtime>/{name}")),
                _ => orphan("git lists it without a branch or HEAD".into()),
            });
        }
        let dirs = std::fs::read_dir(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        for d in dirs.flatten() {
            let p = d.path();
            if !listed.contains(&p) {
                found.push(Found::Orphaned {
                    path: p,
                    branch: None,
                    reason: "a folder git does not list: not a worktree".into(),
                });
            }
        }
        Ok(found)
    }

    /// Closes a worktree this manager made: kept when it holds uncommitted changes or commits on no
    /// other branch, otherwise removed with its branch. Call it after the agent has stopped.
    pub fn close(&self, wt: &Worktree) -> Result<Closed, String> {
        let root = self.workspace.join(WORKTREES_DIR[0]).join(WORKTREES_DIR[1]);
        if wt.repo_root != self.workspace || wt.path.parent() != Some(root.as_path()) {
            return Err(format!(
                "{} is not a worktree of this workspace",
                wt.path.display()
            ));
        }
        let kept = |reason: String| Closed::Kept {
            branch: wt.branch.clone(),
            path: wt.path.clone(),
            reason,
        };
        if !wt.path.is_dir() {
            prune_own(&self.workspace, &root)?;
            return Ok(kept(
                "the worktree folder is gone; the branch is kept".into(),
            ));
        }
        // The agent may have changed the shared config, or its worktree's own, while it ran.
        for dir in [&self.workspace, &wt.path] {
            if let Err(e) = check_repo_config(dir) {
                return Ok(kept(format!("not inspected: {e}")));
            }
        }
        // A submodule is never entered (its own config is not checked), and `worktree remove`
        // refuses one anyway: such a worktree is kept.
        let staged = git(&wt.path, &["ls-files", "--stage"])?;
        if staged.lines().any(|l| l.starts_with("160000 ")) {
            return Ok(kept("the worktree holds a submodule".into()));
        }
        let dirty = git(
            &wt.path,
            &[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignored=matching",
                "--ignore-submodules=all",
            ],
        )?;
        if dirty.lines().any(|l| l.starts_with("!! ")) {
            return Ok(kept("the worktree holds ignored files".into()));
        }
        if !dirty.is_empty() {
            return Ok(kept("the worktree has uncommitted changes".into()));
        }
        let own = format!("refs/heads/{}", wt.branch);
        let has_branch = git(&self.workspace, &["rev-parse", "--verify", "--quiet", &own]).is_ok();
        // `--exclude` patterns are matched as git names the ref for that option: give both forms.
        let exclude = format!("--exclude={own}");
        let exclude_short = format!("--exclude={}", wt.branch);
        let mut args = vec!["rev-list", "--count", "HEAD"];
        if has_branch {
            args.push(&own);
        }
        args.extend([
            "--not",
            exclude.as_str(),
            exclude_short.as_str(),
            "--branches",
        ]);
        let unique: u64 = git(&wt.path, &args)?
            .trim()
            .parse()
            .map_err(|_| "git rev-list: not a count".to_string())?;
        if unique > 0 {
            let s = if unique == 1 { "" } else { "s" };
            return Ok(kept(format!("{unique} commit{s} on no other branch")));
        }
        let p = wt.path.to_string_lossy().into_owned();
        git(&self.workspace, &["worktree", "remove", &p])?;
        if has_branch {
            // The name starts with `agent/` (valid ids only), never with `-`.
            git(&self.workspace, &["branch", "-D", &wt.branch])?;
        }
        Ok(Closed::Removed)
    }
}
