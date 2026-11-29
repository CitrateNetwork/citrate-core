//! L1-WP13b: the interpreter is pinned too, and only files in Core's sealed install folder launch.
//!
//! A Node agent runs as `<pinned node> <pinned entry script>`: both files are hash-checked at
//! spawn, and the command must be the pinned runtime itself. The install folder
//! (`<app data>/agent-installs/`) is made read-only after an install, and a launch is refused when
//! the pinned file or the runtime is outside it, behind a symlink, writable by mode bits, or inside
//! a folder the agent works in. Here `/bin/sh` copied into the install folder stands in for Node
//! (it runs a script the same way); no real agent or Node runs. Unix only: the checks under test
//! are mode bits, symlinks and hard links.
#![cfg(unix)]

use citrate_acp_host::install::{host_platform, InstallLayout};
use citrate_acp_host::process::{self, SecretScan};
use citrate_acp_host::registry::{
    locked_launch, locked_runtime, sha256_file, verify_pin, AgentSpec, RuntimePin,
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
    layout.begin(&rt_dir).expect("begin runtime");
    std::fs::create_dir(rt_dir.join("bin")).expect("bin");
    let node = rt_dir.join("bin").join("node");
    std::fs::copy("/bin/sh", &node).expect("copy sh");
    layout.seal(&rt_dir).expect("seal runtime");
    let agent_dir = layout.agent_dir("claude", "0.113.0").expect("agent dir");
    layout.begin(&agent_dir).expect("begin agent");
    let entry = agent_dir.join("index.js");
    std::fs::write(&entry, format!("touch {}\n", marker.display())).expect("entry");
    layout.seal(&agent_dir).expect("seal agent");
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
    layout.begin(&dir).expect("begin");
    let bin = dir.join("goose");
    std::fs::write(&bin, format!("#!/bin/sh\ntouch {}\n", marker.display())).expect("bin");
    set_mode(&bin, 0o755);
    layout.seal(&dir).expect("seal");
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
    layout.begin(&dir).expect("begin");
    assert!(
        layout.begin(&dir).is_err(),
        "a version folder is never rewritten"
    );
    std::fs::create_dir(dir.join("lib")).expect("lib");
    std::fs::write(dir.join("lib/index.js"), b"//").expect("js");
    std::fs::write(dir.join("tool"), b"#!/bin/sh\n").expect("tool");
    set_mode(&dir.join("tool"), 0o775);
    std::fs::write(dir.join("data"), b"x").expect("data");
    set_mode(&dir.join("data"), 0o666);
    std::os::unix::fs::symlink("lib/index.js", dir.join("link")).expect("inner link");
    layout.seal(&dir).expect("seal");
    for p in [
        dir.clone(),
        dir.join("lib"),
        d.join("agent-installs/agents/codex"),
        d.join("agent-installs/agents"),
    ] {
        assert_eq!(mode(&p), 0o555, "{}", p.display());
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
    // A second install next to a sealed one still works (begin reopens only the parents).
    let dir2 = layout.agent_dir("codex", "2.13.0").expect("dir2");
    layout.begin(&dir2).expect("begin 2");
    layout.seal(&dir2).expect("seal 2");
    assert_eq!(mode(&dir), 0o555, "the sealed version is untouched");
    // Refused: a folder outside the install root, and a link that leaves the sealed tree.
    assert!(layout.seal(&d).is_err());
    let dir3 = layout.agent_dir("codex", "2.14.0").expect("dir3");
    layout.begin(&dir3).expect("begin 3");
    std::os::unix::fs::symlink("/etc/passwd", dir3.join("out")).expect("link");
    assert!(
        layout.seal(&dir3).is_err(),
        "an absolute link out is refused"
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
    layout.begin(&dir).expect("begin");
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
    assert!(
        l2.begin(&dir2).is_err()
            || l2
                .check_launchable(&dir2, &dir2.join("goose"), &[])
                .is_err()
    );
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
    // A writable folder between the file and the root.
    let parent = d.join("agent-installs/agents/claude");
    set_mode(&parent, 0o755);
    assert!(check(&n).unwrap_err().contains("writable"));
    set_mode(&parent, 0o555);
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
    assert!(layout.seal(&dir).is_err());
    unseal_for_cleanup(&d);
}
