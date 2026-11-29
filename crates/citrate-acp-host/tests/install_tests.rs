//! L1-WP13b: the interpreter is pinned too, and only files in Core's sealed install folder launch.
//!
//! A Node agent runs as `<pinned node> [--require <pinned preload>] <pinned entry script>`: every
//! one of those files is hash-checked at spawn, and the command must be the pinned runtime itself.
//! An install is staged, sealed read-only and renamed into `<app data>/agent-installs/`, and a
//! launch is refused when a pinned file is outside it, behind a symlink, writable by mode bits, or
//! inside a folder the agent works in. Here `/bin/sh` copied into the install folder stands in for Node
//! (it runs a script the same way); no real agent or Node runs. Unix only: the checks under test
//! are mode bits, symlinks and hard links.
#![cfg(unix)]

use citrate_acp_host::install::{
    host_platform, node_preload_sha256, InstallLayout, NODE_PRELOAD_JS, NODE_PRELOAD_PATH,
};
use citrate_acp_host::process::{self, SecretScan};
use citrate_acp_host::registry::{
    locked_launch, locked_runtime, sha256_file, verify_pin, AgentSpec, PinnedFile, RuntimePin,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// A fresh, canonical scratch folder (canonical so `/var` and `/private/var` agree on macOS).
fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("acp-install-{name}-{}", std::process::id()));
    unseal_for_cleanup(&d);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    d.canonicalize().expect("canonical tmp")
}

/// Gives the owner write back on a sealed tree so a test can delete it.
fn unseal_for_cleanup(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let Ok(m) = std::fs::symlink_metadata(p) else {
            return;
        };
        if m.file_type().is_symlink() {
            return;
        }
        let _ = std::fs::set_permissions(
            p,
            std::fs::Permissions::from_mode(m.permissions().mode() | 0o700),
        );
        if m.is_dir() {
            for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                unseal_for_cleanup(&e.path());
            }
        }
    }
    #[cfg(not(unix))]
    let _ = p;
}

fn scan() -> SecretScan {
    Arc::new(|s: &str| s.contains("sk-citrate-test-"))
}

fn env() -> Vec<(String, String)> {
    vec![("PATH".to_string(), "/usr/bin:/bin".to_string())]
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::symlink_metadata(p)
        .expect("meta")
        .permissions()
        .mode()
        & 0o7777
}

#[cfg(unix)]
fn set_mode(p: &Path, m: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).expect("chmod");
}

/// An installed, sealed Node-agent pair: `/bin/sh` copied in as the runtime's `bin/node`, and an
/// entry script that touches `marker`.
struct NodeInstall {
    layout: InstallLayout,
    agent_dir: PathBuf,
    node: PathBuf,
    entry: PathBuf,
}

fn node_install(d: &Path, marker: &Path) -> NodeInstall {
    let layout = InstallLayout::new(d);
    let rt_dir = layout.runtime_dir("node", "22.23.5").expect("runtime dir");
    let s = layout.begin(&rt_dir).expect("begin runtime");
    std::fs::create_dir(s.path().join("bin")).expect("bin");
    std::fs::copy("/bin/sh", s.path().join("bin/node")).expect("copy sh");
    s.commit().expect("commit runtime");
    let node = rt_dir.join("bin").join("node");
    let agent_dir = layout.agent_dir("claude", "0.113.0").expect("agent dir");
    let s = layout.begin(&agent_dir).expect("begin agent");
    std::fs::write(
        s.path().join("index.js"),
        format!("touch {}\n", marker.display()),
    )
    .expect("entry");
    s.commit().expect("commit agent");
    let entry = agent_dir.join("index.js");
    NodeInstall {
        layout,
        agent_dir,
        node,
        entry,
    }
}

fn node_spec(n: &NodeInstall) -> AgentSpec {
    AgentSpec {
        id: "claude".into(),
        command: n.node.clone(),
        args: vec![n.entry.display().to_string()],
        pinned_file: n.entry.clone(),
        sha256: sha256_file(&n.entry).expect("hash entry"),
        runtime: Some(RuntimePin {
            id: "node".into(),
            path: n.node.clone(),
            sha256: sha256_file(&n.node).expect("hash node"),
            preload: None,
        }),
    }
}

fn spawn_ok(spec: &AgentSpec, cwd: &Path) -> Result<(), String> {
    let rt = tokio::runtime::Runtime::new().expect("rt");
    rt.block_on(async {
        let mut c = process::launch(spec, &env(), cwd, &scan())?;
        c.wait().await.map_err(|e| e.to_string())?;
        Ok(())
    })
}

#[cfg(unix)]
#[test]
fn node_agent_launch_requires_the_pinned_node_runtime() {
    let d = tmp("node-pinned");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let good = node_spec(&n);
    verify_pin(&good).expect("pinned runtime and pinned entry");
    // Another interpreter running the same pinned entry script: refused, both paths named.
    let other = AgentSpec {
        command: PathBuf::from("/bin/sh"),
        ..good.clone()
    };
    let e = verify_pin(&other).unwrap_err();
    assert!(
        e.contains("/bin/sh") && e.contains(&n.node.display().to_string()),
        "{e}"
    );
    // The interpreter form without a runtime pin: refused (only the entry script would be bound).
    let unpinned = AgentSpec {
        runtime: None,
        ..good.clone()
    };
    assert!(
        verify_pin(&unpinned).unwrap_err().contains("runtime"),
        "an interpreter launch needs its runtime pinned"
    );
    // The runtime pin must name the command, and the entry script must be the first argument.
    let no_entry = AgentSpec {
        args: vec![],
        ..good.clone()
    };
    assert!(verify_pin(&no_entry).is_err());
    assert!(spawn_ok(&other, &d).is_err() && spawn_ok(&unpinned, &d).is_err());
    std::thread::sleep(Duration::from_millis(100));
    assert!(!marker.exists(), "nothing ran before the good launch");
    spawn_ok(&good, &d).expect("the pinned pair launches");
    assert!(
        marker.exists(),
        "the entry script ran through the pinned runtime"
    );
    let _ = n.layout;
    unseal_for_cleanup(&d);
}

#[cfg(unix)]
#[test]
fn node_runtime_hash_mismatch_refuses_spawn() {
    let d = tmp("node-mismatch");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let mut spec = node_spec(&n);
    let real = spec.runtime.as_ref().expect("runtime").sha256;
    let pinned = [7u8; 32];
    spec.runtime.as_mut().expect("runtime").sha256 = pinned;
    let e = spawn_ok(&spec, &d).unwrap_err();
    assert!(
        e.contains(&hex::encode(real)) && e.contains(&hex::encode(pinned)),
        "the reason names both values: {e}"
    );
    assert!(e.contains("node"), "{e}");
    std::thread::sleep(Duration::from_millis(100));
    assert!(!marker.exists(), "nothing was spawned");
    unseal_for_cleanup(&d);
}

#[cfg(unix)]
#[test]
fn native_agent_launch_unchanged() {
    let d = tmp("native");
    let marker = d.join("ran");
    let layout = InstallLayout::new(&d);
    let dir = layout.agent_dir("goose", "1.61.1").expect("dir");
    let s = layout.begin(&dir).expect("begin");
    let staged = s.path().join("goose");
    std::fs::write(&staged, format!("#!/bin/sh\ntouch {}\n", marker.display())).expect("bin");
    set_mode(&staged, 0o755);
    s.commit().expect("commit");
    let bin = dir.join("goose");
    let spec = AgentSpec {
        id: "goose".into(),
        command: bin.clone(),
        args: vec!["acp".into()],
        pinned_file: bin.clone(),
        sha256: sha256_file(&bin).expect("hash"),
        runtime: None,
    };
    spawn_ok(&spec, &d).expect("a native agent runs its pinned binary");
    assert!(marker.exists());
    unseal_for_cleanup(&d);
}

const LOCK: &str = r#"{"version":1,
 "runtimes":[{"id":"node","version":"22.23.5","binary":"bin/node","artifacts":[
   {"platform":"linux-x86_64","url":"https://nodejs.org/dist/v22.23.5/node-v22.23.5-linux-x64.tar.gz",
    "sha256":"c54118104acc524633b5abe106bbf44a53126ec8b4e5fa105cb92b5d7de8a1a1",
    "binary_sha256":"2f822d544601dfff107f57d945b649d15c5bf6302595735a6bd9cdc7ee9669bd"}]},
  {"id":"escape","version":"1","binary":"../../bin/sh","artifacts":[
   {"platform":"linux-x86_64","url":"https://example.invalid/x","sha256":"00","binary_sha256":"2f822d544601dfff107f57d945b649d15c5bf6302595735a6bd9cdc7ee9669bd"}]}],
 "agents":[
 {"id":"claude","version":"0.113.0","runtime":"node","launch":{"cmd":"claude-agent-acp","args":[],"env":{}}},
 {"id":"goose","version":"1.61.1","runtime":"native","launch":{"cmd":"goose","args":["acp"],"env":{}}},
 {"id":"noruntime","version":"1","launch":{"cmd":"x","args":[],"env":{}}}]}"#;

#[test]
fn lock_rows_name_their_runtime_and_the_runtime_pin_per_platform() {
    assert_eq!(
        locked_launch(LOCK, "claude").expect("claude").runtime,
        "node"
    );
    assert_eq!(
        locked_launch(LOCK, "goose").expect("goose").runtime,
        "native"
    );
    assert!(
        locked_launch(LOCK, "noruntime")
            .unwrap_err()
            .contains("runtime"),
        "a row without its runtime is malformed, never assumed"
    );
    let rt = locked_runtime(LOCK, "node", "linux-x86_64").expect("node");
    assert_eq!(
        (rt.version.as_str(), rt.binary.as_str()),
        ("22.23.5", "bin/node")
    );
    assert_eq!(
        hex::encode(rt.sha256),
        "2f822d544601dfff107f57d945b649d15c5bf6302595735a6bd9cdc7ee9669bd",
        "the pin is the binary's own hash, not the tarball's"
    );
    assert!(locked_runtime(LOCK, "node", "plan9-mips")
        .unwrap_err()
        .contains("plan9-mips"));
    assert!(locked_runtime(LOCK, "python", "linux-x86_64").is_err());
    assert!(
        locked_runtime(LOCK, "escape", "linux-x86_64").is_err(),
        "a binary path that leaves the runtime folder is refused"
    );
    if let Some(p) = host_platform() {
        assert!(
            [
                "darwin-aarch64",
                "darwin-x86_64",
                "linux-x86_64",
                "linux-aarch64"
            ]
            .contains(&p),
            "{p}"
        );
    }
}

#[cfg(unix)]
#[test]
fn install_tree_is_read_only_after_install() {
    let d = tmp("seal");
    let layout = InstallLayout::new(&d);
    assert_eq!(layout.root(), d.join("agent-installs"));
    let dir = layout.agent_dir("codex", "2.12.1").expect("dir");
    assert_eq!(dir, d.join("agent-installs/agents/codex/2.12.1"));
    assert_eq!(
        layout.runtime_dir("node", "22.23.5").expect("rt"),
        d.join("agent-installs/runtimes/node/22.23.5")
    );
    for bad in ["", ".", "..", "a/b", ".hidden", "a\0b"] {
        assert!(layout.agent_dir(bad, "1").is_err(), "id {bad:?}");
        assert!(layout.agent_dir("codex", bad).is_err(), "version {bad:?}");
    }
    let st = layout.begin(&dir).expect("begin");
    let sp = st.path().to_path_buf();
    assert!(
        !sp.starts_with(&dir),
        "an install is staged elsewhere first"
    );
    std::fs::create_dir(sp.join("lib")).expect("lib");
    std::fs::write(sp.join("lib/index.js"), b"//").expect("js");
    std::fs::write(sp.join("tool"), b"#!/bin/sh\n").expect("tool");
    set_mode(&sp.join("tool"), 0o775);
    std::fs::write(sp.join("data"), b"x").expect("data");
    set_mode(&sp.join("data"), 0o666);
    std::os::unix::fs::symlink("lib/index.js", sp.join("link")).expect("inner link");
    st.commit().expect("commit");
    assert!(!sp.exists(), "the staging folder was renamed into place");
    for p in [dir.clone(), dir.join("lib")] {
        assert_eq!(mode(&p), 0o555, "{}", p.display());
    }
    for p in [
        d.join("agent-installs/agents/codex"),
        d.join("agent-installs/agents"),
    ] {
        assert_eq!(
            mode(&p) & 0o022,
            0,
            "{}: no group or other write",
            p.display()
        );
    }
    assert_eq!(
        mode(&dir.join("tool")),
        0o555,
        "executables stay executable"
    );
    assert_eq!(mode(&dir.join("lib/index.js")), 0o444);
    assert_eq!(mode(&dir.join("data")), 0o444);
    assert!(
        std::fs::write(dir.join("new"), b"x").is_err() || nix_is_root(),
        "no new file in a sealed folder"
    );
    let again = layout.begin(&dir).expect("begin again");
    assert!(
        again.commit().is_err(),
        "a version folder is never rewritten"
    );
    // A second install next to a sealed one still works.
    let dir2 = layout.agent_dir("codex", "2.13.0").expect("dir2");
    layout
        .begin(&dir2)
        .expect("begin 2")
        .commit()
        .expect("commit 2");
    assert_eq!(mode(&dir), 0o555, "the sealed version is untouched");
    // Refused: a folder outside the install root, and a link that leaves the sealed tree.
    assert!(layout.begin(&d).is_err());
    let dir3 = layout.agent_dir("codex", "2.14.0").expect("dir3");
    let s3 = layout.begin(&dir3).expect("begin 3");
    std::os::unix::fs::symlink("/etc/passwd", s3.path().join("out")).expect("link");
    assert!(s3.commit().is_err(), "an absolute link out is refused");
    assert!(
        !dir3.exists(),
        "a refused install is not renamed into place"
    );
    unseal_for_cleanup(&d);
}

#[cfg(unix)]
fn nix_is_root() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .map(|s| {
            s.lines()
                .any(|l| l.starts_with("Uid:") && l.split_whitespace().nth(1) == Some("0"))
        })
        .unwrap_or(false)
}

#[cfg(unix)]
#[test]
fn launch_outside_the_install_root_is_refused() {
    let d = tmp("outside");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    n.layout
        .check_launchable(&n.agent_dir, &n.entry, &[])
        .expect("the sealed entry is launchable");
    // A file elsewhere on disk, even one that hashes right.
    let loose = d.join("index.js");
    std::fs::copy(&n.entry, &loose).expect("copy");
    set_mode(&loose, 0o444);
    let e = n
        .layout
        .check_launchable(&n.agent_dir, &loose, &[])
        .unwrap_err();
    assert!(e.contains("install folder"), "{e}");
    // Another agent's install folder does not vouch for this one.
    let rt_dir = n.layout.runtime_dir("node", "22.23.5").expect("rt");
    assert!(n.layout.check_launchable(&rt_dir, &n.entry, &[]).is_err());
    // `..` never climbs back in.
    let sneaky = n.agent_dir.join("..").join("0.113.0").join("index.js");
    assert!(n
        .layout
        .check_launchable(&n.agent_dir, &sneaky, &[])
        .is_err());
    // A `within` folder outside the install root is refused outright.
    assert!(n.layout.check_launchable(&d, &loose, &[]).is_err());
    unseal_for_cleanup(&d);
}

#[cfg(unix)]
#[test]
fn symlink_in_install_path_is_refused() {
    let d = tmp("symlink");
    let layout = InstallLayout::new(&d);
    let dir = layout.agent_dir("goose", "1.61.1").expect("dir");
    layout.begin(&dir).expect("begin").commit().expect("commit");
    // Planted after the install (an attacker with the owner's rights): reopen the folder.
    set_mode(&dir, 0o755);
    let real = d.join("real");
    std::fs::create_dir(&real).expect("real");
    std::fs::write(real.join("goose"), b"#!/bin/sh\n").expect("bin");
    set_mode(&real.join("goose"), 0o555);
    // A link as the pinned file.
    std::os::unix::fs::symlink(real.join("goose"), dir.join("goose")).expect("file link");
    // A link as a folder on the way.
    std::os::unix::fs::symlink(&real, dir.join("bin")).expect("dir link");
    for p in [dir.join("goose"), dir.join("bin").join("goose")] {
        let e = layout.check_launchable(&dir, &p, &[]).unwrap_err();
        assert!(e.contains("symlink"), "{}: {e}", p.display());
    }
    // A link where the install root itself should be.
    let d2 = tmp("symlink-root");
    std::fs::create_dir_all(d2.join("elsewhere")).expect("elsewhere");
    std::os::unix::fs::symlink(d2.join("elsewhere"), d2.join("agent-installs")).expect("root link");
    let l2 = InstallLayout::new(&d2);
    let dir2 = l2.agent_dir("goose", "1.61.1").expect("dir2");
    assert!(l2.begin(&dir2).is_err(), "no install through a linked root");
    assert!(l2
        .check_launchable(&dir2, &dir2.join("goose"), &[])
        .is_err());
    unseal_for_cleanup(&d);
    unseal_for_cleanup(&d2);
}

#[cfg(unix)]
#[test]
fn writable_pinned_file_is_refused() {
    let d = tmp("writable");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let check = |n: &NodeInstall| n.layout.check_launchable(&n.agent_dir, &n.entry, &[]);
    check(&n).expect("sealed");
    for m in [0o644, 0o464, 0o446] {
        set_mode(&n.entry, m);
        let e = check(&n).unwrap_err();
        assert!(e.contains("writable"), "mode {m:o}: {e}");
    }
    set_mode(&n.entry, 0o444);
    check(&n).expect("sealed again");
    // A writable folder inside the sealed version tree.
    set_mode(&n.agent_dir, 0o755);
    assert!(check(&n).unwrap_err().contains("writable"));
    set_mode(&n.agent_dir, 0o555);
    // A shared parent (agents/<id>) may be the owner's to write, so installs never wait on a
    // seal; group or other write is refused.
    let parent = d.join("agent-installs/agents/claude");
    set_mode(&parent, 0o755);
    check(&n).expect("owner-writable parent is fine");
    set_mode(&parent, 0o775);
    assert!(check(&n).unwrap_err().contains("writable"));
    set_mode(&parent, 0o755);
    // The root itself may be the owner's to write (new installs land there), but never others'.
    set_mode(n.layout.root(), 0o777);
    assert!(check(&n).unwrap_err().contains("writable"));
    set_mode(n.layout.root(), 0o755);
    check(&n).expect("owner-writable root is fine");
    unseal_for_cleanup(&d);
}

#[cfg(unix)]
#[test]
fn pinned_file_inside_agent_home_is_refused() {
    // The generic part: a file inside any folder the agent works in (its home, the launch cwd) is
    // refused, and the reason names which. src-tauri's agent_runtime_ipc_tests checks the real home.
    let d = tmp("deny");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let e = n
        .layout
        .check_launchable(
            &n.agent_dir,
            &n.entry,
            &[("the launch folder", n.agent_dir.as_path())],
        )
        .unwrap_err();
    assert!(e.contains("the launch folder"), "{e}");
    let e = n
        .layout
        .check_launchable(&n.agent_dir, &n.entry, &[("the agent's home", d.as_path())])
        .unwrap_err();
    assert!(e.contains("the agent's home"), "{e}");
    unseal_for_cleanup(&d);
}

// Self-review (security pass) on the first green commit.

#[cfg(unix)]
#[test]
fn a_hard_link_or_a_setuid_bit_on_the_pinned_file_is_refused() {
    let d = tmp("hardlink");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let check = |n: &NodeInstall| n.layout.check_launchable(&n.agent_dir, &n.entry, &[]);
    // A second name outside the install folder (for example in the agent's home) shares the
    // inode, so the file is no longer only the install folder's.
    let other = d.join("other-name.js");
    std::fs::hard_link(&n.entry, &other).expect("hard link");
    let e = check(&n).unwrap_err();
    assert!(e.contains("link"), "{e}");
    std::fs::remove_file(&other).expect("unlink");
    check(&n).expect("one name again");
    set_mode(&n.entry, 0o4555);
    assert!(check(&n).is_err(), "setuid is refused");
    set_mode(&n.entry, 0o444);
    unseal_for_cleanup(&d);
}

#[cfg(unix)]
#[test]
fn sealing_a_version_folder_that_is_a_symlink_is_refused() {
    let d = tmp("seal-link");
    let layout = InstallLayout::new(&d);
    let dir = layout.agent_dir("goose", "1.61.1").expect("dir");
    let parent = dir.parent().expect("parent").to_path_buf();
    std::fs::create_dir_all(&parent).expect("parent");
    std::fs::create_dir(d.join("real")).expect("real");
    std::os::unix::fs::symlink("../../../real", &dir).expect("dir link");
    assert!(
        layout.begin(&dir).expect("begin").commit().is_err(),
        "a link where the version folder goes is never replaced or followed"
    );
    assert_eq!(std::fs::read_dir(d.join("real")).expect("real").count(), 0);
    unseal_for_cleanup(&d);
}

// Fix round on #1011 (independent review).

#[cfg(unix)]
#[test]
fn a_link_that_escapes_through_an_earlier_link_is_refused() {
    // P1-1: each link stays inside lexically, but `esc` resolves through `up` to a file outside.
    let d = tmp("link-chain");
    let layout = InstallLayout::new(&d);
    let home = d.join("agents/claude/home");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::write(home.join("evil.js"), b"// planted").expect("evil");
    let dir = layout.agent_dir("claude", "0.113.0").expect("dir");
    let s = layout.begin(&dir).expect("begin");
    std::fs::create_dir_all(s.path().join("a/b/c")).expect("abc");
    std::os::unix::fs::symlink("../../..", s.path().join("a/b/c/up")).expect("up");
    let depth = s.path().components().count() - d.components().count();
    let back = "../".repeat(depth);
    std::os::unix::fs::symlink(
        format!("a/b/c/up/{back}agents/claude/home/evil.js"),
        s.path().join("esc"),
    )
    .expect("esc");
    assert!(
        std::fs::canonicalize(s.path().join("esc")).expect("resolves") == home.join("evil.js"),
        "the chain really reaches the home"
    );
    let e = s.commit().unwrap_err();
    assert!(e.contains("outside"), "{e}");
    assert!(!dir.exists());
    // A dangling link is refused too.
    let s = layout.begin(&dir).expect("begin 2");
    std::os::unix::fs::symlink("missing.js", s.path().join("dangling")).expect("dangling");
    assert!(s.commit().is_err(), "a dangling link is refused");
    unseal_for_cleanup(&d);
}

#[cfg(unix)]
#[test]
fn a_crashed_install_blocks_neither_launches_nor_installs() {
    // P2-3: a staging folder left by a crash, and parents left owner-writable, change nothing.
    let d = tmp("crash");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let crashed = n.layout.root().join(".staging/agents-claude-9.9.9-1-1");
    std::fs::create_dir_all(&crashed).expect("leftover");
    set_mode(&d.join("agent-installs/agents/claude"), 0o755);
    set_mode(&d.join("agent-installs/agents"), 0o755);
    n.layout
        .check_launchable(&n.agent_dir, &n.entry, &[])
        .expect("the sealed version still launches");
    let dir = n.layout.agent_dir("claude", "0.114.0").expect("dir");
    n.layout
        .begin(&dir)
        .expect("begin")
        .commit()
        .expect("a new install still lands");
    unseal_for_cleanup(&d);
}

#[cfg(unix)]
#[test]
fn concurrent_installs_are_serialized_and_all_land() {
    let d = tmp("concurrent");
    let layout = InstallLayout::new(&d);
    let threads: Vec<_> = (0..4)
        .map(|i| {
            let layout = layout.clone();
            std::thread::spawn(move || {
                let dir = layout.agent_dir("codex", &format!("2.{i}.0")).expect("dir");
                let s = layout.begin(&dir)?;
                std::fs::write(s.path().join("index.js"), b"//").map_err(|e| e.to_string())?;
                std::thread::sleep(Duration::from_millis(20));
                s.commit()?;
                layout.check_launchable(&dir, &dir.join("index.js"), &[])
            })
        })
        .collect();
    for t in threads {
        t.join().expect("thread").expect("install and launch check");
    }
    unseal_for_cleanup(&d);
}

#[cfg(unix)]
#[test]
fn an_aborted_install_leaves_nothing_and_remove_deletes_a_version() {
    let d = tmp("abort");
    let layout = InstallLayout::new(&d);
    let dir = layout.agent_dir("goose", "1.61.1").expect("dir");
    let s = layout.begin(&dir).expect("begin");
    let staged = s.path().to_path_buf();
    std::fs::write(staged.join("goose"), b"#!/bin/sh\n").expect("bin");
    s.abort().expect("abort");
    assert!(!staged.exists() && !dir.exists());
    let s = layout.begin(&dir).expect("begin");
    let staged = s.path().to_path_buf();
    drop(s);
    assert!(
        !staged.exists(),
        "dropping an uncommitted install removes its staging folder"
    );
    layout.begin(&dir).expect("begin").commit().expect("commit");
    layout.remove(&dir).expect("remove");
    assert!(!dir.exists(), "a sealed version can be removed");
    assert!(
        layout.remove(&d).is_err(),
        "only an install folder is removed"
    );
    unseal_for_cleanup(&d);
}

#[test]
fn the_node_preload_is_bound_and_hashed_like_the_entry_script() {
    let d = tmp("preload");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let pre = d.join("preload.cjs");
    std::fs::write(&pre, NODE_PRELOAD_JS).expect("preload");
    assert_eq!(sha256_file(&pre).expect("hash"), node_preload_sha256());
    assert_eq!(NODE_PRELOAD_PATH, "citrate/preload.cjs");
    let mut spec = node_spec(&n);
    spec.runtime.as_mut().expect("rt").preload = Some(PinnedFile {
        path: pre.clone(),
        sha256: node_preload_sha256(),
    });
    spec.args = vec![
        "--require".into(),
        pre.display().to_string(),
        n.entry.display().to_string(),
    ];
    verify_pin(&spec).expect("runtime, preload and entry bound");
    let mut skipped = spec.clone();
    skipped.args = vec![n.entry.display().to_string()];
    assert!(verify_pin(&skipped).unwrap_err().contains("preload"));
    let mut wrong = spec.clone();
    wrong
        .runtime
        .as_mut()
        .expect("rt")
        .preload
        .as_mut()
        .expect("pre")
        .sha256 = [9u8; 32];
    let e = verify_pin(&wrong).unwrap_err();
    assert!(
        e.contains(&hex::encode([9u8; 32])) && e.contains(&hex::encode(node_preload_sha256())),
        "{e}"
    );
    unseal_for_cleanup(&d);
}

/// Runtime evidence for P1-2, on the Linux build host only: `ACP_TEST_NODE` = the pinned Node
/// 22.23.5 `bin/node` from the nodejs.org tarball. A module planted in the agent's home
/// (`$HOME/.node_modules`, `$HOME/.node_libraries`) loads without Core's preload and does not load
/// with it, also in a child `node` the agent starts with its inherited `NODE_OPTIONS`.
#[test]
#[ignore = "needs the pinned Node binary (ACP_TEST_NODE); run on the build host, #936"]
fn the_preload_keeps_the_pinned_node_off_the_homes_global_module_folders() {
    let node = PathBuf::from(std::env::var("ACP_TEST_NODE").expect("ACP_TEST_NODE"));
    let d = tmp("globalpaths");
    let home = d.join("home");
    for (dir, name) in [(".node_modules", "evil"), (".node_libraries", "evil2")] {
        std::fs::create_dir_all(home.join(dir).join(name)).expect("plant dir");
        std::fs::write(
            home.join(dir).join(name).join("index.js"),
            b"module.exports='PLANTED'",
        )
        .expect("plant");
    }
    let pre = d.join("pre load.cjs");
    std::fs::write(&pre, NODE_PRELOAD_JS).expect("preload");
    let entry = d.join("entry.cjs");
    std::fs::write(
        &entry,
        "const out = [];\nfor (const m of ['evil', 'evil2']) { try { out.push(require(m)); } catch (e) { out.push(e.code); } }\nconst c = require('child_process').spawnSync(process.execPath, ['-e', \"try { require('evil'); console.log('PLANTED') } catch (e) { console.log(e.code) }\"], { encoding: 'utf8' });\nconsole.log(out.join(',') + ' child=' + c.stdout.trim());\n",
    )
    .expect("entry");
    let run = |with: bool| {
        let mut c = std::process::Command::new(&node);
        c.env_clear()
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin");
        if with {
            c.env("NODE_OPTIONS", format!("--require \"{}\"", pre.display()))
                .arg("--require")
                .arg(&pre);
        }
        let o = c.arg(&entry).output().expect("node");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let without = run(false);
    let with = run(true);
    println!("without preload: {without}\nwith preload: {with}");
    assert_eq!(without, "PLANTED,PLANTED child=PLANTED");
    assert_eq!(
        with,
        "MODULE_NOT_FOUND,MODULE_NOT_FOUND child=MODULE_NOT_FOUND"
    );
    unseal_for_cleanup(&d);
}

// Fix round, self-review (security pass).

#[test]
fn a_hard_link_in_a_staged_tree_is_refused_and_its_other_name_is_left_alone() {
    // Sealing changes the mode through the inode, so a hard link in a package would make Core
    // chmod a file outside the install folder.
    let d = tmp("seal-hardlink");
    let outside = d.join("outside.txt");
    std::fs::write(&outside, b"keep").expect("outside");
    set_mode(&outside, 0o644);
    let layout = InstallLayout::new(&d);
    let dir = layout.agent_dir("goose", "1.61.1").expect("dir");
    let s = layout.begin(&dir).expect("begin");
    std::fs::hard_link(&outside, s.path().join("inner.txt")).expect("hard link");
    let e = s.commit().unwrap_err();
    assert!(e.contains("hard link"), "{e}");
    assert_eq!(mode(&outside), 0o644, "the other name's mode is untouched");
    assert!(!dir.exists());
    unseal_for_cleanup(&d);
}

#[test]
fn a_crashed_removal_does_not_block_the_next_one() {
    let d = tmp("remove-twice");
    let layout = InstallLayout::new(&d);
    let dir = layout.agent_dir("goose", "1.61.1").expect("dir");
    let leftover = layout.root().join(format!(
        ".staging/removing-agents-goose-1.61.1-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(leftover.join("x")).expect("leftover");
    layout.begin(&dir).expect("begin").commit().expect("commit");
    layout.remove(&dir).expect("remove despite a leftover");
    assert!(!dir.exists());
    unseal_for_cleanup(&d);
}
