//! L1-WP13b (part 1 of 3): the interpreter is pinned too.
//!
//! A Node agent runs as `<pinned node> <pinned entry script>`: both files are hash-checked at
//! spawn, and the command must be the pinned runtime itself, so a valid pin for the entry script
//! can no longer vouch for an unpinned interpreter. Lock rows name their runtime, and the lock's
//! `runtimes` section pins the interpreter binary per platform. Here `/bin/sh` copied into a
//! scratch folder stands in for Node (it runs a script the same way); no real agent or Node runs.
//! Core's sealed install folder is part 2; the app's launch wiring is part 3.
#![cfg(unix)]

use citrate_acp_host::process::{self, SecretScan};
use citrate_acp_host::registry::{
    host_platform, locked_launch, locked_runtime, sha256_file, verify_pin, AgentSpec, RuntimePin,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// A fresh, canonical scratch folder (canonical so `/var` and `/private/var` agree on macOS).
fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("acp-rtpin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    d.canonicalize().expect("canonical tmp")
}

fn scan() -> SecretScan {
    Arc::new(|s: &str| s.contains("sk-citrate-test-"))
}

fn env() -> Vec<(String, String)> {
    vec![("PATH".to_string(), "/usr/bin:/bin".to_string())]
}

fn set_mode(p: &Path, m: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).expect("chmod");
}

/// A Node-agent pair: `/bin/sh` copied in as `bin/node`, and an entry script that touches `marker`.
struct NodeInstall {
    node: PathBuf,
    entry: PathBuf,
}

fn node_install(d: &Path, marker: &Path) -> NodeInstall {
    std::fs::create_dir_all(d.join("runtime/bin")).expect("bin");
    let node = d.join("runtime/bin/node");
    std::fs::copy("/bin/sh", &node).expect("copy sh");
    std::fs::create_dir_all(d.join("agent")).expect("agent");
    let entry = d.join("agent/index.js");
    std::fs::write(&entry, format!("touch {}\n", marker.display())).expect("entry");
    NodeInstall { node, entry }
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
}

#[test]
fn native_agent_launch_unchanged() {
    let d = tmp("native");
    let marker = d.join("ran");
    let bin = d.join("goose");
    std::fs::write(&bin, format!("#!/bin/sh\ntouch {}\n", marker.display())).expect("bin");
    set_mode(&bin, 0o755);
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

#[test]
fn a_runtime_preload_is_bound_and_hashed_like_the_entry_script() {
    let d = tmp("preload");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let pre = d.join("runtime/preload.cjs");
    std::fs::write(&pre, "// a preload\n").expect("preload");
    let pre_sha = sha256_file(&pre).expect("hash");
    let mut spec = node_spec(&n);
    spec.runtime.as_mut().expect("rt").preload = Some(citrate_acp_host::registry::PinnedFile {
        path: pre.clone(),
        sha256: pre_sha,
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
    let mut relative = spec.clone();
    relative.args[1] = "preload.cjs".into();
    assert!(
        verify_pin(&relative).unwrap_err().contains("preload"),
        "a relative preload path is never taken as the pinned one"
    );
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
        e.contains(&hex::encode([9u8; 32])) && e.contains(&hex::encode(pre_sha)),
        "{e}"
    );
}

// Independent review of #1055 (launch/pin/TOCTOU).

/// P2-1: a bare or relative command is refused by the pin check itself (the public
/// `process::launch` path too), never resolved through `PATH` or the working folder.
#[test]
fn a_bare_or_relative_command_is_refused() {
    let d = tmp("relative");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let mut bare = node_spec(&n);
    bare.command = PathBuf::from("node");
    bare.runtime.as_mut().expect("rt").path = PathBuf::from("node");
    assert!(verify_pin(&bare).unwrap_err().contains("absolute"));
    let native = AgentSpec {
        id: "goose".into(),
        command: PathBuf::from("runtime/bin/node"),
        args: vec![],
        pinned_file: n.node.clone(),
        sha256: sha256_file(&n.node).expect("hash"),
        runtime: None,
    };
    assert!(verify_pin(&native).unwrap_err().contains("absolute"));
    assert!(spawn_ok(&bare, &d).is_err() && spawn_ok(&native, &d).is_err());
    assert!(!marker.exists());
}

/// P2-3: loader variables are refused at launch for every agent, and for an agent on a pinned
/// runtime every `NODE_*` variable except Core's exact `NODE_OPTIONS` preload line.
#[test]
fn loader_and_runtime_variables_are_refused_at_launch() {
    let d = tmp("loader-env");
    let marker = d.join("ran");
    let n = node_install(&d, &marker);
    let spec = node_spec(&n);
    let launch_with = |k: &str, v: &str| {
        let mut e = env();
        e.push((k.to_string(), v.to_string()));
        let rt = tokio::runtime::Runtime::new().expect("rt");
        rt.block_on(async { process::launch(&spec, &e, &d, &scan()).map(|_| ()) })
    };
    for (k, v) in [
        ("LD_PRELOAD", "/tmp/x.so"),
        ("ld_library_path", "/tmp"),
        ("DYLD_INSERT_LIBRARIES", "/tmp/x.dylib"),
        ("NODE_OPTIONS", "--require /tmp/evil.js"),
        ("NODE_PATH", "/tmp"),
        ("node_options", "--import /tmp/evil.mjs"),
        ("OPENSSL_CONF", "/tmp/evil.cnf"),
        ("OPENSSL_MODULES", "/tmp"),
        ("OPENSSL_ENGINES", "/tmp"),
        ("GCONV_PATH", "/tmp"),
        ("GLIBC_TUNABLES", "glibc.malloc.check=3"),
        ("LOCPATH", "/tmp"),
    ] {
        let e = launch_with(k, v).unwrap_err();
        assert!(e.contains(k), "{k}: {e}");
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(!marker.exists(), "nothing was spawned");
    // With a pinned preload, Core's own NODE_OPTIONS line (and only it) is accepted.
    let pre = d.join("runtime/preload.cjs");
    std::fs::write(&pre, "// preload\n").expect("preload");
    let mut with_pre = node_spec(&n);
    with_pre.runtime.as_mut().expect("rt").preload = Some(citrate_acp_host::registry::PinnedFile {
        path: pre.clone(),
        sha256: sha256_file(&pre).expect("hash"),
    });
    let ours = format!("--require \"{}\"", pre.display());
    assert!(process::check_loader_env(&with_pre, &[("NODE_OPTIONS".into(), ours.clone())]).is_ok());
    assert!(process::check_loader_env(
        &with_pre,
        &[("NODE_OPTIONS".into(), format!("{ours} --inspect"))]
    )
    .is_err());
    assert!(
        process::check_loader_env(&spec, &[("NODE_OPTIONS".into(), ours)]).is_err(),
        "no preload pinned, no NODE_OPTIONS"
    );
}

/// P3-3: a lock path with a backslash is refused (a path escape on a future Windows row).
#[test]
fn lock_paths_with_backslashes_are_refused() {
    let lock = r#"{"version":1,
 "runtimes":[{"id":"node","version":"1","binary":"bin\\node","artifacts":[
   {"platform":"linux-x86_64","url":"https://example.invalid/x","sha256":"00","binary_sha256":"2f822d544601dfff107f57d945b649d15c5bf6302595735a6bd9cdc7ee9669bd"}]}],
 "agents":[{"id":"a","version":"1","runtime":"node","entry":{"path":"dist\\..\\..\\x.js","sha256":"2f822d544601dfff107f57d945b649d15c5bf6302595735a6bd9cdc7ee9669bd"},"launch":{"cmd":"x"}}]}"#;
    assert!(locked_launch(lock, "a").unwrap_err().contains("entry.path"));
    assert!(locked_runtime(lock, "node", "linux-x86_64")
        .unwrap_err()
        .contains("binary"));
}
