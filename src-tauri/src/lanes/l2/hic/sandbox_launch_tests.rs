//! L2-WP09 core half: the sandbox Core asks for per agent session, the launch record, the HIC-3
//! cap and HIC-X on an escape (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP09 RED list).

use super::level::HicLevel;
use super::sandbox_launch::*;
use citrate_acp_host::worktree::{WorkDir, Worktree};
use std::path::{Path, PathBuf};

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

fn record(enforced: bool) -> LaunchRecord {
    LaunchRecord {
        session_id: "s1".into(),
        backend: if enforced { "seatbelt" } else { "none" },
        enforced,
        network: if enforced { "denied" } else { "allowed" },
        reason: (!enforced).then(|| "no sandbox program on this machine".to_string()),
        worktree: PathBuf::from("/w"),
        at_ms: 1,
        core_euid: 501,
    }
}

#[test]
fn unenforced_launch_caps_session_at_hic1() {
    let unenforced = record(false);
    assert_eq!(
        level_cap(HicLevel::Sandboxed, Some(&unenforced)),
        HicLevel::ApproveEach
    );
    assert_eq!(level_cap(HicLevel::Sandboxed, None), HicLevel::ApproveEach);
    // Below HIC-3 nothing changes, and an enforced launch keeps HIC-3.
    for l in [
        HicLevel::Observe,
        HicLevel::ApproveEach,
        HicLevel::Envelope,
        HicLevel::Quarantined,
    ] {
        assert_eq!(level_cap(l, Some(&unenforced)), l);
    }
    assert_eq!(
        level_cap(HicLevel::Sandboxed, Some(&record(true))),
        HicLevel::Sandboxed
    );
    assert!(!unenforced.in_sandbox() && record(true).in_sandbox());
}

#[test]
fn unenforced_when_core_runs_as_root() {
    let mut r = record(true);
    r.core_euid = 0;
    assert!(!r.in_sandbox());
    assert_eq!(
        level_cap(HicLevel::Sandboxed, Some(&r)),
        HicLevel::ApproveEach
    );
    #[cfg(unix)]
    // SAFETY: geteuid has no preconditions.
    assert_eq!(launcher_euid(), unsafe { libc::geteuid() });
}

#[test]
fn the_view_reports_the_launch_record_not_the_platform() {
    let v = sandbox_view_for(Some(&record(false)));
    assert_eq!((v.backend, v.network), ("none", "allowed"));
    let v = sandbox_view_for(Some(&record(true)));
    assert_eq!((v.backend, v.network), ("seatbelt", "denied"));
    assert_eq!(sandbox_view_for(None), super::ipc::sandbox_view());
}

#[test]
fn the_registry_keeps_one_record_per_session() {
    let r = LaunchRegistry::default();
    r.put(record(true));
    r.put(record(false));
    assert!(
        !r.get("s1").expect("record").enforced,
        "the newest launch wins"
    );
    assert!(r.get("s2").is_none());
    r.remove("s1");
    assert!(r.get("s1").is_none());
}

// ---- HIC-X detection (quarantine.rs) ----

use super::quarantine::{check_write, quarantine_for, EscapeSignal};
use super::record::KIND_QUARANTINE;
use super::store::{ChangeRecorder, LevelStore};
use crate::hic_records::HicEvent;
use std::sync::Mutex;

#[derive(Default)]
struct Rec(Mutex<Vec<HicEvent>>);

impl ChangeRecorder for Rec {
    fn record(&self, ev: HicEvent, _now_ms: u64) -> Result<(), String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(ev);
        Ok(())
    }
}

#[test]
fn writes_inside_the_write_roots_are_no_escape() {
    let fx = Fx::new();
    let w = fx.worktree();
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    for p in [
        s.worktree.join("src/a.rs"),
        PathBuf::from("src/../b.rs"),
        s.scratch_home.join(".cache/x"),
        s.state_dirs[0].join("auth.json"),
        fx.p("ws/.git/worktrees/s1/index"),
    ] {
        assert_eq!(check_write(&s, "seatbelt", &p), None, "{}", p.display());
    }
}

#[test]
fn each_backends_private_writable_places_are_no_escape() {
    let fx = Fx::new();
    let w = fx.worktree();
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    for backend in ["seatbelt", "bubblewrap"] {
        for p in ["/dev/null", "/dev/stdout", "/dev/stderr", "/dev/fd/3"] {
            assert_eq!(
                check_write(&s, backend, Path::new(p)),
                None,
                "{backend} {p}"
            );
        }
    }
    // bubblewrap's /tmp is its own memory-backed folder; on macOS /tmp is the member's.
    assert_eq!(check_write(&s, "bubblewrap", Path::new("/tmp/x")), None);
    assert!(check_write(&s, "seatbelt", Path::new("/tmp/x")).is_some());
    assert!(check_write(&s, "bubblewrap", Path::new("/tmp/../etc/x")).is_some());
}

#[test]
fn escape_signal_quarantines() {
    let fx = Fx::new();
    let w = fx.worktree();
    let s = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    for p in [
        fx.p("ws/.git/config"),
        fx.p("home/.ssh/authorized_keys"),
        PathBuf::from("../../../escape.txt"),
        PathBuf::from("/../../etc/passwd"),
        fx.p("ws/.citrate/worktrees/s1-other/a"),
    ] {
        assert!(
            matches!(
                check_write(&s, "seatbelt", &p),
                Some(EscapeSignal::WriteOutside(_))
            ),
            "{}",
            p.display()
        );
    }
    let store = LevelStore::new(fx.p("levels"));
    let rec = Rec::default();
    let sig = check_write(&s, "seatbelt", &fx.p("ws/.git/config")).expect("an escape");
    let record_error = quarantine_for(&store, "s1", &sig, 10, &rec).expect("quarantined");
    assert_eq!(record_error, None);
    assert_eq!(store.read(Some("s1")).0.in_force(), HicLevel::Quarantined);
    let kinds: Vec<String> = rec
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|e| e.kind.clone())
        .collect();
    assert_eq!(kinds, vec![KIND_QUARANTINE.to_string()]);
    // Quarantine holds with the rollback flag off, and only a member release lifts it.
    let off = LevelStore::new(fx.p("levels")).with_flag(false);
    assert_eq!(off.read(Some("s1")).0.in_force(), HicLevel::Quarantined);
    assert!(off.lower_prepare("s1", "3", 11).is_err());
    // A malformed session id is refused, never stored.
    assert!(quarantine_for(&store, "../x", &sig, 12, &rec).is_err());
}

// L2-WP11b (Windows): Core's half of the sandbox's crash journal. The journal folder is a
// privileged input (recovery rewrites the permissions it lists with the member's full rights), so
// it must sit under Core's own folders and outside everything a session may read or write; and
// no Windows sandbox session starts before the journals of an earlier run were replayed.

#[test]
fn the_journal_folder_is_under_cores_local_data() {
    let fx = Fx::new();
    assert_eq!(
        sandbox_journal_dir(&fx.p("appdata")),
        fx.p("appdata/agent/sandbox-journal")
    );
}

#[test]
fn a_journal_folder_outside_every_session_root_is_accepted() {
    let fx = Fx::new();
    let w = fx.worktree();
    let spec = spec_for(&fx.paths(), &fx.launch(&w)).expect("spec");
    let dir = sandbox_journal_dir(&fx.p("appdata"));
    assert_eq!(check_journal_dir(&spec, &dir, &fx.paths().app_dirs), Ok(()));
}

#[test]
fn a_journal_folder_a_session_could_reach_is_refused() {
    let fx = Fx::new();
    let w = fx.worktree();
    let paths = fx.paths();
    let spec = spec_for(&paths, &fx.launch(&w)).expect("spec");
    let mut roots = spec.write_roots();
    roots.extend(spec.read_roots.iter().cloned());
    for r in &roots {
        for dir in [r.clone(), r.join("journal")] {
            let e = check_journal_dir(&spec, &dir, &paths.app_dirs).expect_err("reachable");
            assert!(e.contains("overlaps"), "{}: {e}", dir.display());
        }
    }
    // A folder holding a session root is reachable through it.
    let e = check_journal_dir(&spec, &fx.p("ws"), &paths.app_dirs).expect_err("holds roots");
    assert!(e.contains("overlaps"), "{e}");
    // A session root inside Core's folders makes that part of Core's folders reachable too.
    let mut inside = spec.clone();
    inside.state_dirs = vec![fx.p("appdata/agent/sandbox-journal/state")];
    let dir = sandbox_journal_dir(&fx.p("appdata"));
    let e = check_journal_dir(&inside, &dir, &paths.app_dirs).expect_err("holds a root");
    assert!(e.contains("overlaps"), "{e}");
    // Outside Core's own folders.
    assert!(check_journal_dir(&spec, &fx.p("elsewhere/journal"), &paths.app_dirs).is_err());
    assert!(check_journal_dir(&spec, &dir, &[]).is_err());
    // Relative.
    assert!(check_journal_dir(&spec, Path::new("journal"), &paths.app_dirs).is_err());
}

#[test]
fn prepare_makes_the_journal_folder_and_refuses_a_link() {
    let fx = Fx::new();
    let dir = sandbox_journal_dir(&fx.p("appdata"));
    prepare_journal_dir(&dir).expect("made");
    assert!(std::fs::symlink_metadata(&dir)
        .expect("exists")
        .file_type()
        .is_dir());
    prepare_journal_dir(&dir).expect("an existing private folder is kept");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&dir).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let linked = fx.p("appdata/agent/linked-journal");
        std::os::unix::fs::symlink(fx.p("tools"), &linked).expect("link");
        assert!(prepare_journal_dir(&linked).is_err());
    }
}

#[test]
fn no_windows_sandbox_session_starts_before_the_journals_are_recovered() {
    let r = JournalRecovery::pending();
    let e = r.launch_allowed().expect_err("refused before recovery");
    assert!(e.contains("recover"), "{e}");
    r.record(Ok(2));
    assert_eq!(r.launch_allowed(), Ok(()));
    assert_eq!(r.recovered(), Some(2));
    assert_eq!(r.problem(), None);
}

#[test]
fn a_failed_recovery_is_reported_and_kept_for_the_next_start() {
    let r = JournalRecovery::pending();
    r.record(Err("a journal is unreadable".into()));
    // The attempt ran, so sessions may start (their profiles are new); the failure is shown.
    assert_eq!(r.launch_allowed(), Ok(()));
    assert_eq!(r.recovered(), None);
    assert!(r
        .problem()
        .is_some_and(|p| p.contains("a journal is unreadable")));
}

#[test]
fn only_windows_needs_the_journal_recovery() {
    let r = JournalRecovery::for_this_platform();
    assert_eq!(r.launch_allowed().is_ok(), !cfg!(windows));
}
