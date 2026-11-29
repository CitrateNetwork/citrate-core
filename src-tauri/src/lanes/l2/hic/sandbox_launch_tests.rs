//! L2-WP09 core half: the sandbox Core asks for per agent session (`lanes/L2_HIC_SANDBOX_DEPLOY.md`
//! WP09 RED list).

use super::sandbox_launch::*;
use citrate_acp_host::worktree::{WorkDir, Worktree};
use std::path::PathBuf;

/// `ws/` with `.git/worktrees/s1` and the worktree at `ws/.citrate/worktrees/s1` (its `.git` a
/// pointer), plus a home with credential folders, an app data folder, a temp root and a cache.
struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl Fx {
    fn new() -> Self {
        let d = super::store_tests::tmp("sandbox-launch");
        std::fs::create_dir_all(&d).expect("tmp");
        let base = d.canonicalize().expect("canonical");
        for p in [
            "ws/.git/worktrees/s1",
            "ws/.citrate/worktrees/s1",
            "home/.ssh",
            "home/.citrate/node",
            "appdata",
            "cache",
            "tools",
        ] {
            std::fs::create_dir_all(base.join(p)).expect("mkdir");
        }
        private_dir(&base.join("tmp"));
        std::fs::write(
            base.join("ws/.citrate/worktrees/s1/.git"),
            format!("gitdir: {}\n", base.join("ws/.git/worktrees/s1").display()),
        )
        .expect("pointer");
        Fx { base }
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.base.join(rel)
    }
    fn paths(&self) -> CorePaths {
        CorePaths {
            home: self.p("home"),
            app_dirs: vec![self.p("appdata")],
            temp_root: self.p("tmp"),
            state_root: self.p("cache"),
        }
    }
    fn worktree(&self) -> WorkDir {
        WorkDir::Worktree(Worktree {
            repo_root: self.p("ws"),
            path: self.p("ws/.citrate/worktrees/s1"),
            branch: "agent/codex/s1".into(),
            base_rev: "0".repeat(40),
        })
    }
    fn launch<'a>(&self, w: &'a WorkDir) -> SessionLaunch<'a> {
        SessionLaunch {
            session_id: "s1",
            runtime: "codex",
            workdir: w,
            read_roots: vec![self.p("tools")],
        }
    }
}

/// A folder made owner-only from the start (mode 0700 on Unix).
fn private_dir(p: &std::path::Path) {
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        b.mode(0o700);
    }
    b.create(p).expect("private dir");
}

#[test]
fn spec_writes_only_worktree_home_state() {
    let fx = Fx::new();
    let w = fx.worktree();
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    assert_eq!(s.worktree, fx.p("ws/.citrate/worktrees/s1"));
    assert_eq!(s.cwd, s.worktree);
    assert_eq!(s.scratch_home, fx.p("tmp/s1"));
    assert_eq!(s.state_dirs, vec![fx.p("cache/agent-state/codex")]);
    let g = s.git.as_ref().expect("a git worktree");
    assert_eq!(g.common_dir, fx.p("ws/.git"));
    assert_eq!(g.admin_dir, fx.p("ws/.git/worktrees/s1"));
    let mut w = s.write_roots();
    w.sort();
    let mut want = vec![
        fx.p("ws/.git/worktrees/s1"),
        fx.p("ws/.citrate/worktrees/s1"),
        fx.p("tmp/s1"),
        fx.p("cache/agent-state/codex"),
    ];
    want.sort();
    assert_eq!(w, want, "nothing else is writable");
    assert_eq!(s.read_roots, vec![fx.p("tools")]);
}

#[test]
fn spec_denies_app_data_node_data_and_credentials() {
    let fx = Fx::new();
    let w = fx.worktree();
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    for d in [
        "appdata",
        "home/.citrate",
        "home/.ssh",
        "home/Library/Keychains",
    ] {
        assert!(s.deny_roots.contains(&fx.p(d)), "{d}: {:?}", s.deny_roots);
    }
    for w in s.write_roots() {
        assert!(
            !s.deny_roots.iter().any(|d| w.starts_with(d)),
            "{} is writable but denied",
            w.display()
        );
    }
}

#[test]
fn a_plain_folder_session_has_no_git_link() {
    let fx = Fx::new();
    let w = WorkDir::Folder {
        path: fx.p("ws/.citrate/worktrees/s1"),
        reason: "no git".into(),
    };
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    assert!(s.git.is_none());
}

#[test]
fn a_pointer_outside_a_worktrees_folder_is_refused() {
    let fx = Fx::new();
    std::fs::write(
        fx.p("ws/.citrate/worktrees/s1/.git"),
        format!("gitdir: {}\n", fx.p("ws/.git").display()),
    )
    .expect("pointer");
    let w = fx.worktree();
    assert!(spec_for(&fx.paths(), &fx.launch(&w)).is_err());
}

#[test]
fn bad_session_or_runtime_ids_are_refused() {
    let fx = Fx::new();
    let w = fx.worktree();
    for (sid, rt) in [
        ("../x", "codex"),
        ("s1", "../codex"),
        ("", "codex"),
        ("s1", ""),
    ] {
        let mut l = fx.launch(&w);
        l.session_id = sid;
        l.runtime = rt;
        assert!(spec_for(&fx.paths(), &l).is_err(), "{sid:?} {rt:?}");
    }
}

#[test]
fn prepare_makes_a_fresh_private_scratch_home() {
    let fx = Fx::new();
    let w = fx.worktree();
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    private_dir(&s.scratch_home);
    std::fs::create_dir(s.scratch_home.join("old")).expect("stale");
    prepare_dirs(&s).expect("prepare");
    assert!(s.scratch_home.is_dir() && !s.scratch_home.join("old").exists());
    assert!(s.state_dirs[0].is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        for d in [&s.scratch_home, &s.state_dirs[0]] {
            let mode = std::fs::metadata(d).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{}", d.display());
        }
    }
}

#[cfg(unix)]
#[test]
fn prepare_refuses_a_scratch_root_that_is_not_ours_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let fx = Fx::new();
    let w = fx.worktree();
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    let root = fx.p("tmp");
    // A link in place of the scratch root: refused, and its target is left alone.
    std::fs::remove_dir(&root).expect("rm");
    std::os::unix::fs::symlink(fx.p("home"), &root).expect("link");
    assert!(prepare_dirs(&s).is_err());
    assert!(
        !fx.p("home/s1").exists(),
        "nothing was made through the link"
    );
    let mode = std::fs::metadata(fx.p("home"))
        .expect("meta")
        .permissions()
        .mode()
        & 0o777;
    assert_ne!(mode, 0o700, "the link target was not chmodded");
    std::fs::remove_file(&root).expect("unlink");
    // A wider mode: refused.
    std::fs::create_dir(&root).expect("dir");
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    assert!(prepare_dirs(&s).is_err());
    // Owned by another user (only checkable as root): refused.
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        // SAFETY: chown on a path this test made; the error is checked.
        let c = std::ffi::CString::new(root.as_os_str().as_encoded_bytes()).expect("cstr");
        assert_eq!(unsafe { libc::chown(c.as_ptr(), 65534, 65534) }, 0);
        assert!(prepare_dirs(&s).is_err(), "another user's scratch root");
    }
}

#[test]
fn deny_roots_resolve_their_longest_existing_prefix() {
    let fx = Fx::new();
    // ~/.config is a link: a deny root below it still names the real place.
    std::fs::create_dir_all(fx.p("real-config")).expect("dir");
    #[cfg(unix)]
    std::os::unix::fs::symlink(fx.p("real-config"), fx.p("home/.config")).expect("link");
    let w = fx.worktree();
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    #[cfg(unix)]
    assert!(
        s.deny_roots.contains(&fx.p("real-config/gh")),
        "{:?}",
        s.deny_roots
    );
    assert!(s.deny_roots.contains(&fx.p("home/.codex")));
}

#[cfg(unix)]
#[test]
fn prepare_refuses_a_linked_scratch_home() {
    let fx = Fx::new();
    let w = fx.worktree();
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    std::os::unix::fs::symlink(fx.p("home"), &s.scratch_home).expect("link");
    assert!(prepare_dirs(&s).is_err());
    assert!(fx.p("home/.ssh").is_dir(), "the link target is untouched");
}
