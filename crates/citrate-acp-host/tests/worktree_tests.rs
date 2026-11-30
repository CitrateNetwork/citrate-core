//! L1-WP04: one git worktree per session, on real repositories made with `git init` in temp
//! folders. The session works in `<workspace>/.citrate/worktrees/<id>` on branch
//! `agent/<runtime>/<id>` from the current HEAD; closing keeps unmerged or uncommitted work; Core
//! never runs a command the repository configures (hooks, filter drivers) while it manages them.

use citrate_acp_host::worktree::{
    new_worktree_id, porcelain_entries, valid_worktree_id, Closed, Found, WorkDir, WorktreeManager,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str) -> Tmp {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let d = std::env::temp_dir().join(format!("acp-wt-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("tmp");
        Tmp(d.canonicalize().expect("canonical tmp"))
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository with one commit on `main`.
fn repo(t: &Tmp) -> PathBuf {
    let r = t.0.join("ws");
    std::fs::create_dir_all(&r).expect("ws");
    git(&r, &["init", "-q", "-b", "main"]);
    std::fs::write(r.join("README.md"), "hello\n").expect("file");
    git(&r, &["add", "README.md"]);
    git(&r, &["commit", "-q", "-m", "first"]);
    r
}

fn worktree(w: WorkDir) -> citrate_acp_host::worktree::Worktree {
    match w {
        WorkDir::Worktree(wt) => wt,
        WorkDir::Folder { reason, .. } => panic!("expected a worktree, got the folder: {reason}"),
    }
}

#[test]
fn two_sessions_two_worktrees() {
    let t = Tmp::new("two");
    let r = repo(&t);
    let m = WorktreeManager::open(&r).expect("manager");
    let a = worktree(m.create("codex", "aaaa1111").expect("a"));
    let b = worktree(m.create("codex", "bbbb2222").expect("b"));
    assert_ne!(a.path, b.path);
    for (wt, id) in [(&a, "aaaa1111"), (&b, "bbbb2222")] {
        assert_eq!(wt.path, r.join(".citrate").join("worktrees").join(id));
        assert!(wt.path.join("README.md").is_file(), "checked out from HEAD");
        assert_eq!(wt.base_rev, git(&r, &["rev-parse", "HEAD"]));
        assert_eq!(wt.repo_root, r);
        assert_eq!(
            git(&wt.path, &["rev-parse", "--abbrev-ref", "HEAD"]),
            wt.branch
        );
    }
    let listed = git(&r, &["worktree", "list", "--porcelain"]);
    assert!(
        listed.contains(&a.path.display().to_string())
            && listed.contains(&b.path.display().to_string())
    );
}

#[test]
fn branch_name_is_namespaced_and_valid() {
    let t = Tmp::new("branch");
    let r = repo(&t);
    let m = WorktreeManager::open(&r).expect("manager");
    let wt = worktree(m.create("claude", "c0ffee42").expect("create"));
    assert_eq!(wt.branch, "agent/claude/c0ffee42");
    git(&r, &["check-ref-format", "--branch", &wt.branch]);
    assert!(
        m.create("claude", "c0ffee42").is_err(),
        "an id is used once"
    );
    for bad_runtime in ["-x", "Claude", "a/b", "..", "", "a b", "\u{0430}gent"] {
        assert!(
            m.create(bad_runtime, "dddd3333").is_err(),
            "runtime {bad_runtime:?} accepted"
        );
    }
}

#[test]
fn non_git_workspace_does_not_create_worktree() {
    let t = Tmp::new("plain");
    let ws = t.0.join("ws");
    std::fs::create_dir_all(&ws).expect("ws");
    let m = WorktreeManager::open(&ws).expect("manager");
    match m.create("goose", "eeee4444").expect("create") {
        WorkDir::Folder { path, reason } => {
            assert_eq!(path, ws);
            assert!(reason.contains("not a git repository"), "{reason}");
        }
        WorkDir::Worktree(_) => panic!("a folder without git got a worktree"),
    }
    assert!(
        !ws.join(".citrate").exists(),
        "nothing written in a plain folder"
    );
}

#[test]
fn workspace_inside_a_parent_repo_is_not_treated_as_git() {
    let t = Tmp::new("parent");
    let r = repo(&t);
    let sub = r.join("sub");
    std::fs::create_dir_all(&sub).expect("sub");
    let m = WorktreeManager::open(&sub).expect("manager");
    assert!(matches!(
        m.create("goose", "ffff5555").expect("create"),
        WorkDir::Folder { .. }
    ));
    assert!(
        git(&r, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|l| l.starts_with("worktree "))
            .count()
            == 1
    );
}

#[test]
fn unborn_head_runs_in_the_folder() {
    let t = Tmp::new("unborn");
    let ws = t.0.join("ws");
    std::fs::create_dir_all(&ws).expect("ws");
    git(&ws, &["init", "-q", "-b", "main"]);
    let m = WorktreeManager::open(&ws).expect("manager");
    match m.create("goose", "abab6666").expect("create") {
        WorkDir::Folder { path, reason } => {
            assert_eq!(path, ws);
            assert!(reason.contains("no commit"), "{reason}");
        }
        WorkDir::Worktree(_) => panic!("a repository with no commit got a worktree"),
    }
}

#[test]
fn close_keeps_unmerged_commits() {
    let t = Tmp::new("keep");
    let r = repo(&t);
    let m = WorktreeManager::open(&r).expect("manager");
    let wt = worktree(m.create("codex", "1234abcd").expect("create"));
    std::fs::write(wt.path.join("work.txt"), "agent work\n").expect("write");
    git(&wt.path, &["add", "work.txt"]);
    git(&wt.path, &["commit", "-q", "-m", "agent work"]);
    match m.close(&wt).expect("close") {
        Closed::Kept {
            branch,
            path,
            reason,
        } => {
            assert_eq!(branch, "agent/codex/1234abcd");
            assert_eq!(path, wt.path);
            assert!(reason.contains("1 commit"), "{reason}");
        }
        Closed::Removed => panic!("unmerged work was removed"),
    }
    assert!(wt.path.join("work.txt").is_file());
    assert_eq!(
        git(&r, &["rev-parse", "--verify", "agent/codex/1234abcd"]).len(),
        40
    );
}

#[test]
fn close_keeps_uncommitted_changes() {
    let t = Tmp::new("dirty");
    let r = repo(&t);
    let m = WorktreeManager::open(&r).expect("manager");
    let wt = worktree(m.create("codex", "9876fedc").expect("create"));
    std::fs::write(wt.path.join("draft.txt"), "not committed\n").expect("write");
    match m.close(&wt).expect("close") {
        Closed::Kept { reason, .. } => assert!(reason.contains("uncommitted"), "{reason}"),
        Closed::Removed => panic!("uncommitted work was removed"),
    }
    assert!(wt.path.join("draft.txt").is_file());
}

#[test]
fn close_removes_clean_worktree() {
    let t = Tmp::new("clean");
    let r = repo(&t);
    let m = WorktreeManager::open(&r).expect("manager");
    let wt = worktree(m.create("codex", "5555aaaa").expect("create"));
    assert_eq!(m.close(&wt).expect("close"), Closed::Removed);
    assert!(!wt.path.exists());
    assert!(
        !git(&r, &["branch", "--list", "agent/*"]).contains("5555aaaa"),
        "branch deleted"
    );
    assert_eq!(
        git(&r, &["rev-parse", "--abbrev-ref", "HEAD"]),
        "main",
        "the member's checkout untouched"
    );
}

#[test]
fn worktree_path_cannot_escape_workspace() {
    let t = Tmp::new("escape");
    let r = repo(&t);
    let m = WorktreeManager::open(&r).expect("manager");
    let mut bad: Vec<String> = [
        "..",
        "../x",
        "a/b",
        "/abs",
        "a\\b",
        ".",
        "",
        "-rf",
        "ABC",
        "a..b/",
        "\u{2215}x",
        "x\u{0}y",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // Generated: every printable ASCII byte that is not [a-z0-9-] in every position of a short id.
    for b in
        (0x20u8..0x7f).filter(|b| !(b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-'))
    {
        let c = b as char;
        bad.push(format!("{c}abc"));
        bad.push(format!("ab{c}c"));
        bad.push(format!("abc{c}"));
    }
    bad.push("a".repeat(65));
    for id in &bad {
        assert!(!valid_worktree_id(id), "{id:?} is valid");
        assert!(m.create("codex", id).is_err(), "{id:?} created");
    }
    for _ in 0..200 {
        let id = new_worktree_id();
        assert!(valid_worktree_id(&id), "{id:?}");
    }
    let made: std::collections::HashSet<String> = (0..1000).map(|_| new_worktree_id()).collect();
    assert_eq!(made.len(), 1000, "worktree ids repeat");
    let root = r.join(".citrate").join("worktrees");
    let left: Vec<PathBuf> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert!(left.is_empty(), "a refused id left {left:?}");
}

#[test]
fn stale_worktree_entries_are_pruned_on_start() {
    let t = Tmp::new("prune");
    let r = repo(&t);
    let wt = worktree(
        WorktreeManager::open(&r)
            .expect("manager")
            .create("codex", "7777bbbb")
            .expect("create"),
    );
    std::fs::remove_dir_all(&wt.path).expect("rm");
    assert!(
        git(&r, &["worktree", "list", "--porcelain"]).contains("7777bbbb"),
        "git still lists it"
    );
    WorktreeManager::open(&r).expect("manager again");
    assert!(
        !git(&r, &["worktree", "list", "--porcelain"]).contains("7777bbbb"),
        "pruned on open"
    );
}

#[test]
fn citrate_dir_is_excluded_not_gitignored() {
    let t = Tmp::new("exclude");
    let r = repo(&t);
    let m = WorktreeManager::open(&r).expect("manager");
    worktree(m.create("codex", "8888cccc").expect("create"));
    worktree(m.create("codex", "8888dddd").expect("create"));
    assert!(!r.join(".gitignore").exists(), "no tracked file changes");
    let exclude =
        std::fs::read_to_string(r.join(".git").join("info").join("exclude")).expect("exclude");
    assert_eq!(
        exclude.lines().filter(|l| l.trim() == "/.citrate/").count(),
        1,
        "{exclude}"
    );
    assert_eq!(
        git(&r, &["status", "--porcelain", "--untracked-files=all"]),
        "",
        "the member's status stays clean"
    );
}

#[cfg(unix)]
#[test]
fn planted_symlink_citrate_dir_is_refused() {
    let t = Tmp::new("link");
    let r = repo(&t);
    let elsewhere = t.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).expect("elsewhere");
    std::os::unix::fs::symlink(&elsewhere, r.join(".citrate")).expect("link");
    let m = WorktreeManager::open(&r).expect("manager");
    let e = m.create("codex", "9999eeee").expect_err("followed a link");
    assert!(e.contains("link"), "{e}");
    assert!(
        std::fs::read_dir(&elsewhere)
            .expect("read")
            .next()
            .is_none(),
        "nothing written through the link"
    );
}

#[cfg(unix)]
#[test]
fn repo_hooks_never_run() {
    use std::os::unix::fs::PermissionsExt as _;
    let t = Tmp::new("hook");
    let r = repo(&t);
    let marker = t.0.join("hook-ran");
    let hook = r.join(".git").join("hooks").join("post-checkout");
    std::fs::write(&hook, format!("#!/bin/sh\ntouch {}\n", marker.display())).expect("hook");
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let m = WorktreeManager::open(&r).expect("manager");
    let wt = worktree(m.create("codex", "aaaa0001").expect("create"));
    m.close(&wt).expect("close");
    assert!(!marker.exists(), "Core ran the repository's hook");
}

#[test]
fn repo_filter_driver_refuses_worktree() {
    let t = Tmp::new("filter");
    let r = repo(&t);
    let marker = t.0.join("filter-ran");
    std::fs::write(r.join(".gitattributes"), "*.md filter=x\n").expect("attrs");
    git(&r, &["add", ".gitattributes"]);
    git(&r, &["commit", "-q", "-m", "attrs"]);
    git(
        &r,
        &[
            "config",
            "filter.x.smudge",
            &format!("touch {}; cat", marker.display()),
        ],
    );
    let m = WorktreeManager::open(&r).expect("manager");
    let e = m
        .create("codex", "aaaa0002")
        .expect_err("ran with a filter driver");
    assert!(e.contains("filter"), "{e}");
    assert!(!marker.exists(), "Core ran the repository's filter driver");
}

#[test]
fn core_worktree_config_is_refused() {
    let t = Tmp::new("coreworktree");
    let r = repo(&t);
    git(&r, &["config", "core.worktree", &t.0.display().to_string()]);
    let made = WorktreeManager::open(&r).and_then(|m| m.create("codex", "aaaa0003"));
    assert!(made.is_err(), "{made:?}");
}

#[test]
fn prune_leaves_the_members_own_stale_worktrees() {
    let t = Tmp::new("foreign");
    let r = repo(&t);
    let other = t.0.join("member-wt");
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "member",
            &other.display().to_string(),
        ],
    );
    std::fs::remove_dir_all(&other).expect("rm");
    let m = WorktreeManager::open(&r).expect("manager");
    assert!(
        git(&r, &["worktree", "list", "--porcelain"]).contains("member-wt"),
        "the member's entry was pruned"
    );
    let wt = worktree(m.create("codex", "aaaa0004").expect("create"));
    assert_eq!(m.close(&wt).expect("close"), Closed::Removed);
    assert!(
        git(&r, &["worktree", "list", "--porcelain"]).contains("member-wt"),
        "the member's entry was pruned"
    );
}

#[test]
fn a_filter_driver_added_in_the_worktree_keeps_it_uninspected() {
    let t = Tmp::new("wtfilter");
    let r = repo(&t);
    let marker = t.0.join("filter-ran");
    let m = WorktreeManager::open(&r).expect("manager");
    let wt = worktree(m.create("codex", "aaaa0005").expect("create"));
    // What an agent could do from inside its worktree: a per-worktree config with a clean filter.
    git(&r, &["config", "extensions.worktreeConfig", "true"]);
    git(
        &wt.path,
        &[
            "config",
            "--worktree",
            "filter.y.clean",
            &format!("touch {}; cat", marker.display()),
        ],
    );
    std::fs::write(wt.path.join(".gitattributes"), "*.md filter=y\n").expect("attrs");
    std::fs::write(wt.path.join("README.md"), "changed\n").expect("edit");
    match m.close(&wt).expect("close") {
        Closed::Kept { reason, .. } => assert!(reason.contains("filter"), "{reason}"),
        Closed::Removed => panic!("removed a worktree it could not inspect"),
    }
    assert!(!marker.exists(), "Core ran the agent's filter driver");
}

// Review round 1 (independent review of #1000): repository config Core must never act on.

/// A filter driver that leaves a marker when git runs it, and `* filter=x` for every path.
fn plant_filter(dir: &Path, cfg: &Path, marker: &Path) {
    std::fs::write(
        cfg,
        format!(
            "[filter \"x\"]\n\tsmudge = touch {m}; cat\n\tclean = touch {m}; cat\n",
            m = marker.display()
        ),
    )
    .expect("cfg");
    let info = dir.join(".git").join("info");
    std::fs::create_dir_all(&info).expect("info");
    std::fs::write(info.join("attributes"), "* filter=x\n").expect("attributes");
}

#[test]
fn an_onbranch_include_never_runs_its_filter() {
    let t = Tmp::new("onbranch");
    let r = repo(&t);
    let marker = t.0.join("ran");
    let cfg = r.join(".git").join("evil.cfg");
    plant_filter(&r, &cfg, &marker);
    git(
        &r,
        &[
            "config",
            "includeIf.onbranch:agent/**.path",
            &cfg.display().to_string(),
        ],
    );
    let made = WorktreeManager::open(&r).and_then(|m| m.create("codex", "bbbb0001"));
    assert!(made.is_err(), "{made:?}");
    assert!(
        !marker.exists(),
        "Core ran a filter from a conditional include"
    );
}

#[test]
fn a_gitdir_include_never_runs_its_filter() {
    let t = Tmp::new("gitdirinc");
    let r = repo(&t);
    let marker = t.0.join("ran");
    let cfg = r.join(".git").join("evil.cfg");
    plant_filter(&r, &cfg, &marker);
    git(
        &r,
        &[
            "config",
            "includeIf.gitdir:**/.git/worktrees/**.path",
            &cfg.display().to_string(),
        ],
    );
    let made = WorktreeManager::open(&r).and_then(|m| m.create("codex", "bbbb0002"));
    assert!(made.is_err(), "{made:?}");
    assert!(
        !marker.exists(),
        "Core ran a filter from a conditional include"
    );
}

#[test]
fn a_config_hook_refuses_the_worktree() {
    let t = Tmp::new("cfghook");
    let r = repo(&t);
    let marker = t.0.join("ran");
    git(
        &r,
        &[
            "config",
            "hook.e.command",
            &format!("touch {}", marker.display()),
        ],
    );
    git(&r, &["config", "hook.e.event", "post-checkout"]);
    let made = WorktreeManager::open(&r).and_then(|m| m.create("codex", "bbbb0003"));
    assert!(made.is_err(), "{made:?}");
    assert!(!marker.exists(), "Core ran a config hook");
}

#[test]
fn info_attributes_refuses_the_worktree() {
    let t = Tmp::new("infoattr");
    let r = repo(&t);
    let info = r.join(".git").join("info");
    std::fs::create_dir_all(&info).expect("info");
    std::fs::write(info.join("attributes"), "*.md diff=x\n").expect("attributes");
    let made = WorktreeManager::open(&r).and_then(|m| m.create("codex", "bbbb0004"));
    assert!(made.is_err(), "{made:?}");
}

#[test]
fn an_ordinary_repository_config_is_accepted() {
    let t = Tmp::new("ordinary");
    let r = repo(&t);
    git(
        &r,
        &["remote", "add", "origin", "https://example.invalid/r.git"],
    );
    git(&r, &["config", "branch.main.remote", "origin"]);
    git(&r, &["config", "branch.main.merge", "refs/heads/main"]);
    git(&r, &["config", "user.name", "Member"]);
    let m = WorktreeManager::open(&r).expect("manager");
    worktree(
        m.create("codex", "bbbb0005")
            .expect("an ordinary repository gets a worktree"),
    );
}

#[test]
fn a_submodule_filter_never_runs_at_close() {
    let t = Tmp::new("submod");
    let r = repo(&t);
    let marker = t.0.join("ran");
    let m = WorktreeManager::open(&r).expect("manager");
    let wt = worktree(m.create("codex", "bbbb0006").expect("create"));
    // What an agent can do inside its worktree: a nested repository with its own clean filter.
    let sub = wt.path.join("sub");
    std::fs::create_dir_all(&sub).expect("sub");
    git(&sub, &["init", "-q", "-b", "main"]);
    std::fs::write(sub.join("f.txt"), "a\n").expect("f");
    git(&sub, &["add", "f.txt"]);
    git(&sub, &["commit", "-q", "-m", "s"]);
    git(&wt.path, &["add", "sub"]);
    git(&wt.path, &["commit", "-q", "-m", "gitlink"]);
    plant_filter(&sub, &sub.join(".git").join("evil.cfg"), &marker);
    git(&sub, &["config", "include.path", "evil.cfg"]);
    std::fs::write(sub.join("f.txt"), "b\n").expect("edit");
    let closed = m.close(&wt).expect("close");
    assert!(matches!(closed, Closed::Kept { .. }), "{closed:?}");
    assert!(!marker.exists(), "Core ran the submodule's filter");
}

#[test]
fn close_keeps_ignored_files() {
    let t = Tmp::new("ignored");
    let r = repo(&t);
    std::fs::write(r.join(".gitignore"), "*.log\n").expect("gitignore");
    git(&r, &["add", ".gitignore"]);
    git(&r, &["commit", "-q", "-m", "ignore"]);
    let m = WorktreeManager::open(&r).expect("manager");
    let wt = worktree(m.create("codex", "bbbb0007").expect("create"));
    std::fs::write(wt.path.join("notes.log"), "agent notes\n").expect("notes");
    match m.close(&wt).expect("close") {
        Closed::Kept { reason, .. } => assert!(reason.contains("ignored"), "{reason}"),
        Closed::Removed => panic!("ignored files were deleted"),
    }
    assert!(wt.path.join("notes.log").is_file());
}

#[test]
fn an_unreadable_exclude_file_is_never_overwritten() {
    let t = Tmp::new("excl");
    let r = repo(&t);
    let file = r.join(".git").join("info").join("exclude");
    std::fs::create_dir_all(file.parent().expect("parent")).expect("info");
    let original: &[u8] = b"\xff\xfe not utf-8\nkeep-me\n";
    std::fs::write(&file, original).expect("write");
    let m = WorktreeManager::open(&r).expect("manager");
    let _ = m.create("codex", "bbbb0008");
    let now = std::fs::read(&file).expect("read");
    assert!(
        now.starts_with(original),
        "the member's exclude lines were lost"
    );
}

#[test]
fn a_git_file_in_the_workspace_is_refused() {
    let t = Tmp::new("gitfile");
    let other = repo(&t);
    let ws = t.0.join("plain");
    std::fs::create_dir_all(&ws).expect("ws");
    std::fs::write(
        ws.join(".git"),
        format!("gitdir: {}\n", other.join(".git").display()),
    )
    .expect("gitfile");
    let made = WorktreeManager::open(&ws).and_then(|m| m.create("codex", "bbbb0009"));
    assert!(made.is_err(), "{made:?}");
}

#[cfg(unix)]
#[test]
fn a_fifo_or_device_at_info_attributes_is_refused_without_blocking() {
    let t = Tmp::new("fifo");
    let r = repo(&t);
    let info = r.join(".git").join("info");
    std::fs::create_dir_all(&info).expect("info");
    let attrs = info.join("attributes");
    std::os::unix::fs::symlink("/dev/zero", &attrs).expect("link");
    let made = WorktreeManager::open(&r).and_then(|m| m.create("codex", "cccc0001"));
    assert!(made.is_err(), "{made:?}");
    std::fs::remove_file(&attrs).expect("rm");
    let st = Command::new("mkfifo").arg(&attrs).status().expect("mkfifo");
    assert!(st.success());
    let made = WorktreeManager::open(&r).and_then(|m| m.create("codex", "cccc0002"));
    assert!(made.is_err(), "{made:?}");
}

// Issue #1018: after a restart Core rebuilds its worktree list from `git worktree list` in the
// workspace, filtered to `<workspace>/.citrate/worktrees/<id>` on `agent/<runtime>/<id>`.

fn orphan_reason<'a>(found: &'a [Found], path: &Path) -> Option<&'a str> {
    found.iter().find_map(|f| match f {
        Found::Orphaned {
            path: p, reason, ..
        } if p == path => Some(reason.as_str()),
        _ => None,
    })
}

#[test]
fn recover_lists_cores_worktrees_after_a_restart() {
    let t = Tmp::new("recover");
    let r = repo(&t);
    let m = WorktreeManager::open(&r).expect("manager");
    let a = worktree(m.create("codex", "aaaa").expect("a"));
    let b = worktree(m.create("claude", "bbbb").expect("b"));
    let detached = worktree(m.create("codex", "cccc").expect("c"));
    git(&detached.path, &["checkout", "-q", "--detach"]);
    let gone = worktree(m.create("codex", "dddd").expect("d"));
    std::fs::remove_dir_all(&gone.path).expect("rm d");
    let root = r.join(".citrate").join("worktrees");
    // The member's own worktrees: one outside Core's folder (never listed), one inside it on a
    // branch of their own, and one on another session's agent branch name.
    let mine = t.0.join("mine");
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "mine",
            mine.to_str().unwrap(),
        ],
    );
    let feature = root.join("eeee");
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            feature.to_str().unwrap(),
        ],
    );
    let misnamed = root.join("ffff");
    git(
        &r,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "agent/codex/gggg",
            misnamed.to_str().unwrap(),
        ],
    );
    // A folder git does not know.
    let junk = root.join("junk");
    std::fs::create_dir_all(&junk).expect("junk");
    drop(m);

    // The restart: a new manager, nothing in memory.
    let m2 = WorktreeManager::open(&r).expect("reopen");
    let found = m2.recover().expect("recover");
    let mut recoverable: Vec<_> = found
        .iter()
        .filter_map(|f| match f {
            Found::Recoverable(w) => Some(w.clone()),
            _ => None,
        })
        .collect();
    recoverable.sort_by(|x, y| x.path.cmp(&y.path));
    assert_eq!(recoverable.len(), 2, "{found:?}");
    for (got, made) in recoverable.iter().zip([&a, &b]) {
        assert_eq!(got.path, made.path);
        assert_eq!(got.branch, made.branch);
        assert_eq!(got.repo_root, r);
        assert_eq!(got.base_rev, made.base_rev, "its HEAD (no commit since)");
    }
    assert!(orphan_reason(&found, &detached.path).is_some_and(|r| r.contains("detached")));
    assert!(orphan_reason(&found, &feature).is_some_and(|r| r.contains("feature")));
    assert!(orphan_reason(&found, &misnamed).is_some_and(|r| r.contains("agent/codex/gggg")));
    assert!(orphan_reason(&found, &junk).is_some_and(|r| r.contains("not a worktree")));
    assert_eq!(found.len(), 6, "a, b and four orphans: {found:?}");
    let mentions = |p: &Path| {
        found.iter().any(|f| match f {
            Found::Recoverable(w) => w.path == p,
            Found::Orphaned { path, .. } => path == p,
        })
    };
    assert!(!mentions(&mine), "the member's own worktree is not Core's");
    assert!(!mentions(&gone.path), "the stale entry was pruned at open");
    assert!(!git(&r, &["worktree", "list", "--porcelain"]).contains("dddd"));
    // A recovered worktree closes like one made in this run.
    assert_eq!(m2.close(&recoverable[0]), Ok(Closed::Removed));
    assert!(!recoverable[0].path.exists());
    // Recovery changes nothing else: the orphans are left as they are.
    assert!(detached.path.is_dir() && feature.is_dir() && misnamed.is_dir() && junk.is_dir());
}

#[test]
fn recover_in_a_plain_folder_or_without_core_worktrees_finds_nothing() {
    let t = Tmp::new("recover-none");
    let plain = t.0.join("plain");
    std::fs::create_dir_all(&plain).expect("plain");
    let m = WorktreeManager::open(&plain).expect("manager");
    assert_eq!(m.recover().expect("recover"), vec![]);
    let r = repo(&t);
    let m = WorktreeManager::open(&r).expect("manager");
    assert_eq!(m.recover().expect("recover"), vec![]);
}

/// git before 2.36 (Ubuntu 22.04 ships 2.34.1) has no `git worktree list -z`: recovery reads the
/// newline form instead, and both forms give the same entries.
#[test]
fn porcelain_entries_read_the_z_form_and_the_newline_form_alike() {
    let z = "worktree /ws\0HEAD 1111\0branch refs/heads/main\0\0worktree /ws/.citrate/worktrees/abcd\0HEAD 2222\0branch refs/heads/agent/codex/abcd\0\0worktree /ws/.citrate/worktrees/ef01\0HEAD 3333\0detached\0\0";
    let nl = "worktree /ws\nHEAD 1111\nbranch refs/heads/main\n\nworktree /ws/.citrate/worktrees/abcd\nHEAD 2222\nbranch refs/heads/agent/codex/abcd\n\nworktree /ws/.citrate/worktrees/ef01\nHEAD 3333\ndetached\n\n";
    let want = vec![
        vec!["worktree /ws", "HEAD 1111", "branch refs/heads/main"],
        vec![
            "worktree /ws/.citrate/worktrees/abcd",
            "HEAD 2222",
            "branch refs/heads/agent/codex/abcd",
        ],
        vec![
            "worktree /ws/.citrate/worktrees/ef01",
            "HEAD 3333",
            "detached",
        ],
    ];
    assert_eq!(porcelain_entries(z), want);
    assert_eq!(porcelain_entries(nl), want);
    assert_eq!(porcelain_entries(""), Vec::<Vec<&str>>::new());
}
