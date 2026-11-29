//! One git worktree per session (L1-WP04). A session in a git workspace works in
//! `<workspace>/.citrate/worktrees/<id>` on branch `agent/<runtime>/<id>`, made from the current
//! HEAD; closing it keeps any commit that is on no other branch and any uncommitted change.
//!
//! Data source (Rule 7): the workspace's own git repository, read and changed only through the
//! `git` program (`git worktree`, `rev-parse`, `rev-list`, `status`, `config`), run with the
//! repository named explicitly, an environment cleared down to `PATH`, no system or global config,
//! and the repository's hooks and fsmonitor switched off on the command line.
//!
//! Core runs git outside any agent sandbox, so it never runs a command the repository configures:
//! hooks and fsmonitor are overridden on every call, and a repository whose config sets a filter
//! driver (`filter.<name>.smudge`, `.clean`, `.process`) or redirects the work tree
//! (`core.worktree`) gets no worktree. An agent can write that config through its own worktree;
//! the check runs again before every git call Core makes after the agent has run (close). Keeping
//! the shared git config out of the agent's reach is the sandbox's job (L2-WP09).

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

/// Runs `git -C <dir> <args>` with a cleared environment and the repository's commands off.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    match git_code(dir, args)? {
        (0, out) => Ok(out),
        (_, err) => Err(err),
    }
}

/// [`git`] that answers the exit code with stdout (0) or the error text (any other code).
fn git_code(dir: &Path, args: &[&str]) -> Result<(i32, String), String> {
    let mut cmd = Command::new("git");
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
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

/// Refuses a repository whose config (as git reads it in `dir`, includes and that worktree's own
/// `config.worktree` too) would make git run a configured command or work elsewhere. Fails closed:
/// only git's "no such key" answer (exit 1) counts as clean.
fn check_repo_config(dir: &Path) -> Result<(), String> {
    let lookups: [(&[&str], &str); 2] = [
        (
            &[
                "config",
                "--get-regexp",
                r"^filter\..*\.(smudge|clean|process)$",
            ],
            "a filter driver",
        ),
        (
            &["config", "--get-regexp", r"^core\.worktree$"],
            "core.worktree",
        ),
    ];
    for (args, what) in lookups {
        match git_code(dir, args)? {
            (1, _) => {}
            (0, found) => {
                let key = found
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().next())
                    .unwrap_or(what);
                return Err(format!(
                    "the repository config sets {key}; Core does not run repository commands or work trees it did not make, so no worktree"
                ));
            }
            (_, err) => return Err(format!("cannot read the repository config: {err}")),
        }
    }
    Ok(())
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
        // The workspace counts as a repository only when it is the repository's top level: a
        // folder inside a larger repository (a home folder kept in git) never gets its worktrees.
        let top = git(&ws, &["rev-parse", "--show-toplevel"])
            .ok()
            .and_then(|t| PathBuf::from(t).canonicalize().ok());
        // A `.git` of its own also counts, so a repository whose config moves its work tree
        // elsewhere (`core.worktree`) is refused by `create` rather than taken for a plain folder.
        let is_repo = top.as_deref() == Some(ws.as_path())
            || std::fs::symlink_metadata(ws.join(".git")).is_ok();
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
        // `p` is absolute, so git never reads it as an option.
        git(
            &self.workspace,
            &["worktree", "add", "-q", "-b", &branch, &p, &base_rev],
        )?;
        let canon = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if !canon.starts_with(&root) {
            return Err(format!("{} left the workspace", canon.display()));
        }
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
        if std::fs::symlink_metadata(&file).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a link; no worktree", file.display()));
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        if text.lines().any(|l| l.trim() == EXCLUDE_LINE) {
            return Ok(());
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let sep = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        std::fs::write(&file, format!("{text}{sep}{EXCLUDE_LINE}\n"))
            .map_err(|e| format!("{}: {e}", file.display()))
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
        let dirty = git(
            &wt.path,
            &["status", "--porcelain", "--untracked-files=all"],
        )?;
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
