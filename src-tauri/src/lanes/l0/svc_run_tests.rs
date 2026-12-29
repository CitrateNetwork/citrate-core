//! V60 SVC-1: the service process. The process tests re-run this test binary as the service
//! (and as a short-lived "app") with a stub node, a stub kubo and an in-memory keyring, in temp
//! dirs. Nothing here binds a node port, dials a host, or runs a unit manager.

use super::*;
use citrate_core_kit::custody::{CustodyError, Keyring};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::lanes::l0::svc::{attach, Link, SvcOp};

/// The env var that turns a re-run of this binary into the service child.
const CHILD_ENV: &str = "CITRATE_SVC_TEST_CHILD_ROOT";
/// The env var that turns a re-run into the short-lived app child.
const APP_ENV: &str = "CITRATE_SVC_TEST_APP_ROOT";

/// An in-memory keyring for the child service (the real one is the OS keyring). Test-only.
#[derive(Default)]
struct MemKeyring(std::sync::Mutex<HashMap<String, Vec<u8>>>);
impl Keyring for MemKeyring {
    fn get(&self, a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.0.lock().unwrap().get(a).cloned())
    }
    fn set(&self, a: &str, s: &[u8]) -> Result<(), CustodyError> {
        self.0.lock().unwrap().insert(a.to_string(), s.to_vec());
        Ok(())
    }
    fn delete(&self, a: &str) -> Result<(), CustodyError> {
        self.0.lock().unwrap().remove(a);
        Ok(())
    }
}

/// One keyring seen by two managers (the app and the service share the OS keyring). Test-only.
struct Shared(std::sync::Arc<MemKeyring>);
impl Keyring for Shared {
    fn get(&self, a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        self.0.get(a)
    }
    fn set(&self, a: &str, s: &[u8]) -> Result<(), CustodyError> {
        self.0.set(a, s)
    }
    fn delete(&self, a: &str) -> Result<(), CustodyError> {
        self.0.delete(a)
    }
}

/// A keyring that is not reachable (Linux before login). Test-only.
struct LockedKeyring;
impl Keyring for LockedKeyring {
    fn get(&self, _a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn set(&self, _a: &str, _s: &[u8]) -> Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn delete(&self, _a: &str) -> Result<(), CustodyError> {
        Ok(())
    }
}

/// The checked-in native node fixture, compiled once into OUT_DIR (as `node_tests` does).
fn stub_node() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/stub_node.rs");
        let out_dir = PathBuf::from(env!("OUT_DIR")).join("test-fixtures");
        std::fs::create_dir_all(&out_dir).unwrap();
        let out = out_dir.join(format!("svc_stub_node-{}", std::process::id()));
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let ok = Command::new(rustc)
            .arg("--edition=2021")
            .arg(&src)
            .arg("-o")
            .arg(&out)
            .status()
            .unwrap()
            .success();
        assert!(ok, "stub node fixture must compile");
        out
    })
    .clone()
}

/// A stub kubo: `init` and `config` succeed, `daemon` sleeps until signalled.
fn stub_ipfs(dir: &std::path::Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("stub-ipfs");
    std::fs::write(
        &p,
        "#!/bin/sh\ncase \"$1\" in daemon) exec sleep 3600;; *) exit 0;; esac\n",
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn tmp_root(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let p = std::env::temp_dir().join(format!("csr-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn opened_barrier() -> std::sync::Arc<crate::startup_barrier::StartupBarrier> {
    let b = std::sync::Arc::new(crate::startup_barrier::StartupBarrier::new());
    b.run_cleanup(|| {});
    b
}

/// A host over the stub node and kubo, with its own spawn gate (never the process-wide one, so
/// tests in this binary do not hold each other's gate).
fn stub_host(root: &std::path::Path, keyring: Box<dyn Keyring>) -> NodeHost {
    let paths = SvcPaths::under(root);
    let node = NodeManager::new(
        keyring,
        stub_node(),
        root.join("node"),
        root.join("node/crash-records.jsonl"),
        // Nothing listens here: status reads 0/0 honestly.
        "http://127.0.0.1:59998",
    )
    .with_startup_barrier(opened_barrier(), Duration::ZERO)
    .with_node_ports(Vec::new())
    .with_owner_lock(paths.owner.clone())
    .refusing_mint_over_existing_data();
    let ipfs = IpfsManager::new(
        stub_ipfs(root),
        root.join("ipfs"),
        root.join("ipfs/crash.jsonl"),
    );
    NodeHost::new(node, ipfs, paths, SpawnGate::global())
}

#[test]
fn coinbases_are_checked() {
    assert!(valid_coinbase("0x00000000000000000000000000000000000000aB"));
    assert!(!valid_coinbase(
        "00000000000000000000000000000000000000ab00"
    ));
    assert!(!valid_coinbase("0x123"));
    assert!(!valid_coinbase(
        "0xzz000000000000000000000000000000000000ab"
    ));
}

#[test]
fn a_drain_restarts_for_a_new_executable_and_releases_after_its_limit() {
    let max = Duration::from_secs(900);
    let a = Some((1, 10, 100));
    let b = Some((1, 11, 200));
    assert_eq!(drain_step(None, a, b, max), DrainStep::Keep);
    assert_eq!(
        drain_step(Some(Duration::from_secs(1)), a, a, max),
        DrainStep::Keep
    );
    assert_eq!(
        drain_step(Some(Duration::from_secs(1)), a, b, max),
        DrainStep::Restart
    );
    // Mid-replacement (no file yet): wait for the new one.
    assert_eq!(
        drain_step(Some(Duration::from_secs(1)), a, None, max),
        DrainStep::Keep
    );
    assert_eq!(drain_step(Some(max), a, a, max), DrainStep::Release);
}

#[test]
fn file_identity_changes_when_a_file_is_replaced() {
    let root = tmp_root("ident");
    let f = root.join("exe");
    std::fs::write(&f, "a").unwrap();
    let before = file_identity(&f);
    let tmp = root.join("exe.new");
    std::fs::write(&tmp, "b").unwrap();
    std::fs::rename(&tmp, &f).unwrap();
    assert!(before.is_some());
    assert_ne!(before, file_identity(&f));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_log_dir_is_the_apps() {
    let d = headless_log_dir(std::path::Path::new("/data/ai.citrate.core"));
    #[cfg(target_os = "macos")]
    assert!(
        d.ends_with("Library/Logs/ai.citrate.core"),
        "{}",
        d.display()
    );
    #[cfg(not(target_os = "macos"))]
    assert_eq!(d, PathBuf::from("/data/ai.citrate.core/logs"));
}

/// Spike finding 1: a keyring that is not reachable holds the node start with the reason and is
/// retried by the tick; the service does not fail and there is no plaintext fallback.
#[test]
fn a_locked_keyring_holds_the_node_and_is_retried() {
    let root = tmp_root("locked");
    let host = stub_host(&root, Box::new(LockedKeyring));
    host.tick();
    let st = host.status();
    assert_eq!(st.node.state, "stopped");
    let hold = st.node_hold.expect("held with a reason");
    assert!(hold.to_lowercase().contains("keyring"), "{hold}");
    // No key file was written anywhere under the data root.
    assert!(!root.join("node").join("storage.key").exists());
    host.tick();
    assert!(host.status().node_hold.is_some());
    host.ipfs_stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// In-process: start, a member Stop kept across ticks, the coinbase. The drain is exercised in
/// the process tests only, because it holds the process-wide spawn gate (other tests in this
/// binary start supervisors under it).
#[test]
fn the_host_starts_both_and_keeps_a_member_stop() {
    let root = tmp_root("host");
    let host = stub_host(&root, Box::new(MemKeyring::default()));
    host.tick();
    let st = host.status();
    assert_ne!(st.node.state, "stopped", "{st:?}");
    assert!(st.node_hold.is_none());
    // A member Stop is kept across ticks.
    host.node_stop();
    host.tick();
    assert_eq!(host.status().node.state, "stopped");
    host.node_start().unwrap();
    assert_ne!(host.status().node.state, "stopped");
    // The coinbase is checked, kept on disk and handed to the node. No tick runs after this:
    // with a coinbase the mining gate reads the public RPC, which no test may reach.
    assert!(host.set_coinbase("nope".into()).is_err());
    let cb = "0x00000000000000000000000000000000000000ab".to_string();
    host.set_coinbase(cb.clone()).unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("svc/coinbase")).unwrap(),
        cb
    );
    assert_eq!(host.status().coinbase.as_deref(), Some(cb.as_str()));
    host.node_stop();
    host.ipfs_stop();
    // A host built again over the same root picks the coinbase up from disk.
    let again = stub_host(&root, Box::new(MemKeyring::default()));
    assert_eq!(again.status().coinbase.as_deref(), Some(cb.as_str()));
    let _ = std::fs::remove_dir_all(&root);
}

/// A clock for the node's arm guard, set by the test (unix ms). Test-only.
struct ArmClock(std::sync::atomic::AtomicU64);
impl crate::supervisor::Clock for ArmClock {
    fn now_unix_ms(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}
impl ArmClock {
    fn set_secs(&self, secs: u64) {
        self.0.store(
            1_000_000_000 + secs * 1000,
            std::sync::atomic::Ordering::SeqCst,
        );
    }
}

/// Wait until the host's node child has been spawned; its run.
fn spawned(host: &NodeHost) -> Option<crate::mining_gate::NodeRun> {
    for _ in 0..200 {
        if host.node.current_run().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    host.node.current_run()
}

/// A gate verdict applied to the spawned node, as the tick applies one.
fn apply(host: &NodeHost, verdict: Result<(), crate::mining_gate::MiningHold>) -> bool {
    let _ = spawned(host);
    host.node.apply_mining_verdict(verdict)
}

/// 0.6.7: the service's tick runs the same arm guard as the app's watchdog. Its real gate read of
/// an armed node that does not answer yet (nothing listens on the stub's RPC port, so the gate
/// stops at its first, local read and never reaches the public RPC) keeps the producer armed and
/// the node running; once the incarnation was seen caught up, the same read disarms it; then the
/// tick and the socket's arm are refused for 10 minutes, and the next wait is 20.
#[test]
fn the_service_tick_holds_a_booting_armed_node_and_backs_off_after_a_disarm() {
    let root = tmp_root("arm-hold");
    let clock = std::sync::Arc::new(ArmClock(std::sync::atomic::AtomicU64::new(0)));
    clock.set_secs(0);
    let paths = SvcPaths::under(&root);
    let node = NodeManager::new(
        Box::new(MemKeyring::default()),
        stub_node(),
        root.join("node"),
        root.join("node/crash-records.jsonl"),
        "http://127.0.0.1:59998",
    )
    .with_startup_barrier(opened_barrier(), Duration::ZERO)
    .with_node_ports(Vec::new())
    .with_owner_lock(paths.owner.clone())
    .refusing_mint_over_existing_data()
    .with_arm_clock(clock.clone());
    let ipfs = IpfsManager::new(
        stub_ipfs(&root),
        root.join("ipfs"),
        root.join("ipfs/crash.jsonl"),
    );
    let host = NodeHost::new(node, ipfs, paths, SpawnGate::global());
    host.tick();
    assert_ne!(host.status().node.state, "stopped");
    host.node
        .set_coinbase("0x00000000000000000000000000000000000000ab".to_string());

    // The gate arms a caught-up follower; the arm respawns the node with --mine.
    assert!(apply(&host, Ok(())));
    spawned(&host);
    let armed = host.node.current_run().expect("the armed node runs");
    clock.set_secs(30);
    spawned(&host);
    host.tick();
    assert!(host.node.is_mining_armed(), "not answering yet: held armed");
    assert_eq!(spawned(&host), Some(armed), "and not restarted");

    // Seen caught up: the next "not answering" disarms as before.
    assert!(!apply(&host, Ok(())));
    clock.set_secs(60);
    spawned(&host);
    host.tick();
    assert!(
        !host.node.is_mining_armed(),
        "disarmed once it had been caught up"
    );

    // The re-arm wait: the tick and the socket's arm are refused, and the status says why.
    clock.set_secs(90);
    spawned(&host);
    host.tick();
    assert!(!host.arm_mining());
    let pending = host.status().node.mining_hold.unwrap_or_default();
    assert!(pending.contains("10-minute retry timer"), "{pending}");
    assert!(!apply(&host, Ok(())));
    assert!(!host.node.is_mining_armed());
    let hold = host.status().node.mining_hold.unwrap_or_default();
    assert!(hold.contains("more minute(s)"), "{hold}");
    clock.set_secs(60 + 10 * 60);
    assert!(!apply(&host, Ok(())), "the restore time does not count");
    clock.set_secs(90 + 10 * 60);
    assert!(apply(&host, Ok(())), "arms 10 minutes after recovery");

    // The second disarm in the streak waits 20 minutes.
    assert!(!apply(&host, Ok(())));
    clock.set_secs(90 + 10 * 60 + 30);
    spawned(&host);
    host.tick();
    assert!(!host.node.is_mining_armed());
    assert!(!apply(&host, Ok(())), "the follower recovered again");
    clock.set_secs(90 + 10 * 60 + 30 + 20 * 60 - 1);
    assert!(!apply(&host, Ok(())), "the wait doubled");
    clock.set_secs(90 + 10 * 60 + 30 + 20 * 60);
    assert!(apply(&host, Ok(())));

    host.node_stop();
    host.ipfs_stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// The app's in-process node over the same data root and keyring as the service (the real app
/// builds its manager with the same owner lock path and the same OS keyring entry).
fn stub_app_node(root: &std::path::Path, keyring: Box<dyn Keyring>) -> NodeManager {
    NodeManager::new(
        keyring,
        stub_node(),
        root.join("node"),
        root.join("node/crash-records.jsonl"),
        "http://127.0.0.1:59998",
    )
    .with_startup_barrier(opened_barrier(), Duration::ZERO)
    .with_node_ports(Vec::new())
    .with_owner_lock(SvcPaths::under(root).owner)
}

/// The app's node as the handover's local side. Test-only.
struct AppNode<'a>(&'a NodeManager);
impl crate::lanes::l0::svc::LocalNodes for AppNode<'_> {
    fn node_running(&self) -> bool {
        self.0.supervisor_slot().lock().unwrap().is_some()
    }
    fn ipfs_running(&self) -> bool {
        false
    }
    fn release_node(&self) {
        self.0.hand_off();
    }
    fn stop_ipfs(&self) {}
    fn coinbase(&self) -> Option<String> {
        self.0.coinbase()
    }
}

/// The service's real dispatch (`answer`) behind the bearer, without a socket. Test-only.
struct HostCalls<'a> {
    host: &'a NodeHost,
    control: std::sync::Arc<crate::lanes::l0::svc_server::Control>,
    bearer: String,
}
impl<'a> HostCalls<'a> {
    fn new(host: &'a NodeHost) -> Self {
        HostCalls {
            host,
            control: crate::lanes::l0::svc_server::Control::new(),
            bearer: "c".repeat(64),
        }
    }
}
impl crate::lanes::l0::svc::SvcCalls for HostCalls<'_> {
    fn call(&self, op: SvcOp) -> Result<Option<serde_json::Value>, String> {
        let req = crate::lanes::l0::svc::SvcRequest {
            v: PROTOCOL_VERSION,
            bearer: citrate_core_kit::secret::SecretString::new(self.bearer.clone()),
            op,
        };
        let line = serde_json::to_string(&req).unwrap();
        let r = crate::lanes::l0::svc_server::answer(&line, self.host, &self.control, &self.bearer);
        if r.ok {
            Ok(r.data)
        } else {
            Err(r.error.unwrap_or_default())
        }
    }
}

/// M1 (review): the app already runs the node when the service starts. The service holds its
/// start instead of opening a second node; the handover stops the app's node and the service
/// starts its own; after it the app cannot start a node beside the service's, even after a stop.
#[test]
fn exactly_one_process_owns_the_node_across_a_handover() {
    let root = tmp_root("owner");
    let ring = std::sync::Arc::new(MemKeyring::default());
    let app = stub_app_node(&root, Box::new(Shared(ring.clone())));
    app.start().expect("the app runs its node");
    // The app's node mines (armed, with the member's coinbase) when the service appears.
    let cb = "0x00000000000000000000000000000000000000ab".to_string();
    app.set_coinbase(cb.clone());
    app.arm_mining();
    assert!(app.is_mining_armed());
    let host = stub_host(&root, Box::new(Shared(ring)));
    host.tick();
    let st = host.status();
    assert_eq!(st.node.state, "stopped", "{st:?}");
    let hold = st.node_hold.unwrap_or_default();
    assert!(hold.contains("another Citrate Core process"), "{hold}");
    assert!(!host.ipfs.running(), "kubo waits for the node owner too");
    crate::lanes::l0::svc::hand_over(&AppNode(&app), &HostCalls::new(&host)).unwrap();
    assert!(
        app.supervisor_slot().lock().unwrap().is_none(),
        "the app's node is stopped"
    );
    let st = host.status();
    assert_ne!(st.node.state, "stopped", "{st:?}");
    assert!(st.node_hold.is_none());
    assert_eq!(
        st.coinbase.as_deref(),
        Some(cb.as_str()),
        "the coinbase went first"
    );
    assert!(
        !host.node.is_mining_armed(),
        "the service's gate arms it, not the handover"
    );
    assert!(matches!(app.start(), Err(crate::node::NodeError::Owner(_))));
    // Consensus review P2-1: the app's manager keeps no coinbase or arm for a later fallback.
    assert_eq!(app.coinbase(), None);
    assert!(!app.is_mining_armed());
    host.node_stop();
    assert!(
        app.start().is_err(),
        "a member Stop keeps the service the owner"
    );
    host.ipfs_stop();
    let _ = std::fs::remove_dir_all(&root);
}

/// Under the service a keyring can answer "no entry" without meaning it (Linux before the
/// member logs in, another Secret Service collection). Over a data dir that already holds
/// encrypted node data that is a hold, never a fresh key (a new key would make the chain data
/// unreadable); over a fresh dir it is a first run. (#626 review round 1, P2-1.)
#[test]
fn a_spurious_no_entry_never_mints_over_encrypted_data() {
    let root = tmp_root("nomint");
    let ring = std::sync::Arc::new(MemKeyring::default());
    std::fs::create_dir_all(root.join("node")).unwrap();
    std::fs::write(
        root.join("node/encryption.meta"),
        br#"{"cipher":"aes-256-gcm"}"#,
    )
    .unwrap();
    let host = stub_host(&root, Box::new(Shared(ring.clone())));
    host.tick();
    let st = host.status();
    assert_eq!(st.node.state, "stopped");
    let hold = st.node_hold.unwrap_or_default();
    assert!(hold.contains("waiting for the keyring"), "{hold}");
    assert!(ring.0.lock().unwrap().is_empty(), "no key was minted");
    host.ipfs_stop();
    // A RocksDB file alone counts as data too.
    let root2 = tmp_root("nomint2");
    std::fs::create_dir_all(root2.join("node")).unwrap();
    std::fs::write(root2.join("node/CURRENT"), "MANIFEST-000001\n").unwrap();
    assert!(crate::node::holds_encrypted_data(&root2.join("node")));
    // A fresh data dir is a first run: the key is minted and the node starts.
    let root3 = tmp_root("mint");
    let ring3 = std::sync::Arc::new(MemKeyring::default());
    let fresh = stub_host(&root3, Box::new(Shared(ring3.clone())));
    fresh.tick();
    assert_ne!(fresh.status().node.state, "stopped");
    assert!(
        !ring3.0.lock().unwrap().is_empty(),
        "a first run mints the key"
    );
    fresh.node_stop();
    fresh.ipfs_stop();
    for r in [root, root2, root3] {
        let _ = std::fs::remove_dir_all(&r);
    }
}

/// M2 (review): the app can clear the coinbase. It is forgotten on disk and in the node, the
/// producer is disarmed, and a service started again over the same root follows.
#[test]
fn clear_coinbase_forgets_it_on_disk_and_disarms() {
    let root = tmp_root("clearcb");
    let host = stub_host(&root, Box::new(MemKeyring::default()));
    let cb = "0x00000000000000000000000000000000000000ab".to_string();
    host.set_coinbase(cb.clone()).unwrap();
    host.node.arm_mining();
    assert!(host.node.is_mining_armed());
    host.clear_coinbase().unwrap();
    assert!(!host.node.is_mining_armed());
    assert_eq!(host.status().coinbase, None);
    assert!(!root.join("svc/coinbase").exists());
    assert!(host.clear_coinbase().is_ok(), "idempotent");
    let again = stub_host(&root, Box::new(MemKeyring::default()));
    assert_eq!(again.status().coinbase, None);
    let _ = std::fs::remove_dir_all(&root);
}

/// M2 (review): a different coinbase never keeps a producer armed for the old one.
#[test]
fn a_new_coinbase_disarms_the_producer_for_the_old_one() {
    let root = tmp_root("newcb");
    let host = stub_host(&root, Box::new(MemKeyring::default()));
    let a = "0x00000000000000000000000000000000000000aa".to_string();
    let b = "0x00000000000000000000000000000000000000bb".to_string();
    host.set_coinbase(a.clone()).unwrap();
    host.node.arm_mining();
    host.set_coinbase(a).unwrap();
    assert!(
        host.node.is_mining_armed(),
        "the same coinbase changes nothing"
    );
    host.set_coinbase(b.clone()).unwrap();
    assert!(!host.node.is_mining_armed());
    assert_eq!(host.status().coinbase.as_deref(), Some(b.as_str()));
    let _ = std::fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// Process tests
// ---------------------------------------------------------------------------

/// Re-run this test binary for one ignored entry point with `env=root`.
fn spawn_entry(entry: &str, env: &str, root: &std::path::Path) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args([
            entry,
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(env, root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap()
}

fn wait_attached(paths: &SvcPaths, within: Duration) -> crate::lanes::l0::svc::SvcClient {
    let t0 = Instant::now();
    loop {
        if let Link::Attached(c) = attach(paths) {
            return c;
        }
        assert!(t0.elapsed() < within, "the service did not come up");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wait_exit(child: &mut Child, within: Duration) -> Option<std::process::ExitStatus> {
    let t0 = Instant::now();
    loop {
        if let Some(s) = child.try_wait().unwrap() {
            return Some(s);
        }
        if t0.elapsed() >= within {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The service child: runs [`run_service`] over the stub host and exits with its code.
#[test]
#[ignore = "re-executed entry point of the SVC-1 process tests (#984); does nothing unless CITRATE_SVC_TEST_CHILD_ROOT is set"]
fn svc_child_entry() {
    let Some(root) = std::env::var_os(CHILD_ENV).map(PathBuf::from) else {
        return;
    };
    let host = std::sync::Arc::new(stub_host(&root, Box::new(MemKeyring::default())));
    let code = run_service(
        &SvcPaths::under(&root),
        host,
        Duration::from_millis(200),
        DRAIN_MAX,
    );
    std::process::exit(code);
}

/// The "app" child: attaches, reads the node's status the way `node_status` does, prints it, and
/// exits (the app window closing and the app quitting).
#[test]
#[ignore = "re-executed entry point of the SVC-1 process tests (#984); does nothing unless CITRATE_SVC_TEST_APP_ROOT is set"]
fn svc_app_entry() {
    let Some(root) = std::env::var_os(APP_ENV).map(PathBuf::from) else {
        return;
    };
    let Link::Attached(c) = attach(&SvcPaths::under(&root)) else {
        std::process::exit(3);
    };
    let st = c.status().unwrap();
    println!("APP-SAW node={} ipfs={}", st.node.state, st.ipfs_running);
    std::process::exit(0);
}

/// SVC-1 (planset 05) / F-B1: the node runs under the service, not under the app: the app
/// attaches, reads it, and exits, and the service and its node keep running. A Shutdown then
/// drains the node and the service exits 0 and removes its socket.
#[test]
fn svc_survives_app_exit() {
    let root = tmp_root("survive");
    let paths = SvcPaths::under(&root);
    let mut svc = spawn_entry(
        "lanes::l0::svc_run::tests::svc_child_entry",
        CHILD_ENV,
        &root,
    );
    let client = wait_attached(&paths, Duration::from_secs(20));
    assert_ne!(
        client.hello.pid,
        std::process::id(),
        "the service is its own process"
    );
    // Wait for the node to be up under the service.
    let t0 = Instant::now();
    while client.status().unwrap().node.state == "stopped" {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "the node did not start"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    // The app comes and goes.
    let app = spawn_entry("lanes::l0::svc_run::tests::svc_app_entry", APP_ENV, &root);
    let out = app.wait_with_output().unwrap();
    assert!(out.status.success(), "app child failed: {:?}", out.status);
    let seen = String::from_utf8_lossy(&out.stdout);
    assert!(seen.contains("APP-SAW node="), "{seen}");
    assert!(!seen.contains("node=stopped"), "{seen}");
    // After the app exited: the service is alive and its node still runs.
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        svc.try_wait().unwrap().is_none(),
        "the service exited with the app"
    );
    let again = wait_attached(&paths, Duration::from_secs(5));
    assert_eq!(
        again.hello.pid, client.hello.pid,
        "same service, not a restart"
    );
    let st = again.status().unwrap();
    assert_ne!(st.node.state, "stopped", "{st:?}");
    // A drain (CORE-D6) stops both and refuses starts until resume.
    let d = again.drain().unwrap();
    assert!(d.still_exiting.is_empty(), "{d:?}");
    let st = again.status().unwrap();
    assert!(st.drained);
    assert_eq!(st.node.state, "stopped");
    assert!(!st.ipfs_running);
    assert_eq!(again.call(SvcOp::NodeStart).unwrap_err(), DRAIN_HOLD);
    again.call(SvcOp::Resume).unwrap();
    assert!(!again.status().unwrap().drained);
    assert_ne!(again.status().unwrap().node.state, "stopped");
    // Turning the service off: drain, exit 0, socket and bearer gone.
    let report = again.call(SvcOp::Shutdown).unwrap().unwrap();
    let report: crate::lanes::l0::svc::SvcDrain = serde_json::from_value(report).unwrap();
    assert!(report.still_exiting.is_empty(), "{report:?}");
    let status = wait_exit(&mut svc, Duration::from_secs(40)).expect("the service exits");
    assert_eq!(status.code(), Some(0));
    assert!(!paths.socket.exists());
    assert!(!paths.bearer.exists());
    let _ = std::fs::remove_dir_all(&root);
}

/// SIGTERM (the unit manager's stop) drains and exits 0; a `restart` exits [`EXIT_RESTART`].
#[test]
fn svc_stops_on_sigterm_and_restarts_on_request() {
    let root = tmp_root("sigterm");
    let paths = SvcPaths::under(&root);
    let mut svc = spawn_entry(
        "lanes::l0::svc_run::tests::svc_child_entry",
        CHILD_ENV,
        &root,
    );
    let _ = wait_attached(&paths, Duration::from_secs(20));
    let pid = svc.id() as libc::pid_t;
    // SAFETY: kill(2) on our own child's pid with a valid signal number.
    #[allow(unsafe_code)]
    let rc = unsafe { libc::kill(pid, libc::SIGTERM) };
    assert_eq!(rc, 0);
    let status = wait_exit(&mut svc, Duration::from_secs(40)).expect("exits on SIGTERM");
    assert_eq!(status.code(), Some(0));
    assert!(!paths.socket.exists());

    let mut svc = spawn_entry(
        "lanes::l0::svc_run::tests::svc_child_entry",
        CHILD_ENV,
        &root,
    );
    let c = wait_attached(&paths, Duration::from_secs(20));
    c.call(SvcOp::Restart).unwrap();
    let status = wait_exit(&mut svc, Duration::from_secs(40)).expect("exits on restart");
    assert_eq!(status.code(), Some(EXIT_RESTART));
    let _ = std::fs::remove_dir_all(&root);
}

/// Code lines of a source file, comments dropped (so prose cannot satisfy or trip a check).
fn code_lines(src: &str) -> String {
    src.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// #1892 hardening: the service arms block production only through the node's gated arm, the same
/// one the app's `node_arm_mining` uses; never the raw arm that skips the gate.
#[test]
fn the_service_arms_only_through_the_shared_gate() {
    let svc = code_lines(include_str!("svc_run.rs"));
    assert!(
        !svc.contains(".arm_mining()"),
        "svc_run.rs calls the ungated arm"
    );
    assert!(
        svc.contains("arm_mining_if_synced()"),
        "svc_run.rs no longer runs the gate"
    );
    // The gated arm reads the mining gate, and the gate reads who the coinbase is.
    let node = code_lines(include_str!("../../node.rs"));
    let arm = node
        .split("pub fn arm_mining_if_synced(")
        .nth(1)
        .and_then(|rest| rest.split("\n    pub fn ").next())
        .unwrap_or("");
    assert!(
        arm.contains("self.mining_gate()"),
        "the gated arm skips the gate"
    );
    assert!(
        node.contains("crate::mining_gate::gather("),
        "the gate is not the shared one"
    );
    let gate = code_lines(include_str!("../../mining_gate.rs"));
    let gather = gate
        .split("pub fn gather<")
        .nth(1)
        .and_then(|rest| rest.split("\npub fn ").next())
        .unwrap_or("");
    assert!(
        gather.contains("producer_eligible"),
        "the shared gate does not read whether the coinbase may produce"
    );
}
