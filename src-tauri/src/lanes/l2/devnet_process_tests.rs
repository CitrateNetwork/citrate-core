//! L2-WP15 part 2a: the anvil process Core starts (lanes/L2 WP15 RED list: `devnet_stops_with_app`,
//! `anvil_not_found_is_an_honest_state` for start, plus the start, ready, stop and reset rules).
//! The "anvil" in the Unix tests is a fixture shell script that only sleeps, and the JSON-RPC
//! answers come from a scripted fixture; neither is a production path.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{json, Value};

use super::devnet::{AnvilState, DevnetRpc, DevnetUrl};
use super::devnet_process::*;

const SRC: &str = include_str!("devnet_process.rs");
const HOOKS: &str = include_str!("hooks.rs");

/// Answers `eth_chainId` with `id` after `fail_first` transport errors.
struct ChainAnswers {
    id: Option<&'static str>,
    fail_first: usize,
    calls: AtomicUsize,
}

impl ChainAnswers {
    fn new(id: Option<&'static str>, fail_first: usize) -> Self {
        Self {
            id,
            fail_first,
            calls: AtomicUsize::new(0),
        }
    }
}

impl DevnetRpc for ChainAnswers {
    fn request(&self, url: &DevnetUrl, method: &str, _: Value) -> Result<Value, String> {
        assert!(
            url.as_str().starts_with("http://127.0.0.1:"),
            "{}",
            url.as_str()
        );
        assert_eq!(method, "eth_chainId", "readiness asks only eth_chainId");
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        match self.id {
            Some(id) if n >= self.fail_first => Ok(json!(id)),
            _ => Err("the devnet did not answer eth_chainId: connection refused".into()),
        }
    }
}

fn scratch(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let d = std::env::temp_dir().join(format!("l2-devnet-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).expect("scratch dir");
    d
}

#[cfg(unix)]
fn fixture_anvil(dir: &Path, body: &str) -> AnvilState {
    let p = dir.join("anvil");
    write_executable(&p, format!("#!/bin/sh\n{body}\n"));
    AnvilState::Found(p)
}

/// Write an executable stand-in from a child process that exits before the stand-in runs.
///
/// Not `std::fs::write` + chmod (#1859): that holds the file open for writing in this test
/// process, and the tests run on many threads that spawn children; a child forked during the
/// write inherits the descriptor until it execs, and running the file while any writer is open
/// fails with ETXTBSY ("Text file busy"), so `Devnet::start` reports "anvil did not start". Once
/// the writing `sh` has exited, no process holds a writer, and none can gain one later. Same cause
/// and fix as fork_dry_run_tests' script() (#1086) and shutdown_coverage_tests' write_executable.
#[cfg(unix)]
pub(super) fn write_executable(path: &Path, body: impl AsRef<[u8]>) {
    use std::io::Write as _;
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("run sh to write the stand-in");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(body.as_ref())
        .expect("write the stand-in");
    let status = child.wait().expect("wait for sh");
    assert!(status.success(), "write stand-in {}", path.display());
}

#[cfg(unix)]
#[test]
fn a_written_stand_in_runs_at_once_with_its_body() {
    let dir = scratch("standin");
    let p = dir.join("anvil");
    write_executable(&p, "#!/bin/sh\necho \"ran $1\"\n");
    let out = std::process::Command::new(&p)
        .arg("--host")
        .output()
        .expect("the stand-in runs right after it is written");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "ran --host\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn no_l2_devnet_test_writes_an_executable_in_the_test_process() {
    // #1859: every anvil stand-in in these files comes from write_executable, never from an
    // in-process write followed by a chmod to an executable mode.
    let chmod_exec = format!("from_mode(0o{}", "755");
    for (name, text) in [
        (
            "devnet_process_tests.rs",
            include_str!("devnet_process_tests.rs"),
        ),
        (
            "devnet_tools_tests.rs",
            include_str!("devnet_tools_tests.rs"),
        ),
    ] {
        assert!(
            !text.contains(&chmod_exec),
            "{name} chmods a stand-in in-process"
        );
    }
}

#[test]
fn anvil_args_are_loopback_chain_31337_and_never_a_fork() {
    let args: Vec<String> = anvil_args(41234, Path::new("/x/devnet/state.json"))
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        [
            "--host",
            "127.0.0.1",
            "--port",
            "41234",
            "--chain-id",
            "31337",
            "--state",
            "/x/devnet/state.json"
        ]
    );
    for a in &args {
        assert!(
            !a.contains("fork") && !a.contains("40204") && a != "0.0.0.0",
            "{a}"
        );
    }
}

#[test]
fn free_loopback_port_is_nonzero_and_bindable() {
    let p = free_loopback_port().expect("port");
    assert_ne!(p, 0);
    // The probe listener is closed when free_loopback_port returns, but a child that another test
    // thread forked meanwhile holds a copy of it until that child execs (the same fork window as
    // #1859). AddrInUse is retried for up to 2 s so that copy can go; any other error, or a port
    // still taken after the wait, fails.
    let mut tries = 0;
    loop {
        match std::net::TcpListener::bind(("127.0.0.1", p)) {
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && tries < 100 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("the port was free: {e:?} after {tries} retries"),
        }
    }
}

#[test]
fn start_without_anvil_is_an_honest_refusal() {
    let d = Devnet::default();
    let dir = scratch("noanvil");
    let rpc = ChainAnswers::new(Some("0x7a69"), 0);
    let err = d
        .start(&AnvilState::NotFound, &dir, &rpc, Duration::from_secs(1))
        .expect_err("no anvil, no devnet");
    assert!(err.contains("not found"), "{err}");
    assert_eq!(rpc.calls.load(Ordering::SeqCst), 0, "nothing was asked");
    let s = d.status(&AnvilState::NotFound);
    assert!(!s.anvil_found && !s.running && s.url.is_none());
    assert_eq!(s.chain_id, 31337);
}

#[cfg(unix)]
#[test]
fn start_waits_for_chain_31337_then_stop_stops_it_once() {
    let dir = scratch("start");
    let anvil = fixture_anvil(&dir, "exec sleep 30");
    let d = Devnet::default();
    // Two refused connections first (anvil still starting), then 31337.
    let rpc = ChainAnswers::new(Some("0x7a69"), 2);
    let s = d
        .start(&anvil, &dir, &rpc, Duration::from_secs(10))
        .expect("started");
    assert!(s.running && s.anvil_found);
    let url = s.url.clone().expect("url");
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    assert_eq!(d.url().map(|u| u.as_str().to_string()), Some(url.clone()));
    // A second start while it runs is the same devnet.
    let again = d
        .start(&anvil, &dir, &rpc, Duration::from_secs(1))
        .expect("same");
    assert_eq!(again.url.as_deref(), Some(url.as_str()));
    assert!(d.stop(), "stopped the process");
    assert!(!d.status(&anvil).running);
    assert!(!d.stop(), "a second stop is a no-op");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn start_records_the_pid_for_the_startup_sweep_and_stop_removes_it() {
    // L0-WP04b (SWEEP ask 2): a crash leaves anvil running; the next launch finds it through
    // this file (owned_cleanup::sweep_devnet_anvil) and stops it only when its arguments name
    // this folder's state file.
    let dir = scratch("pidfile");
    let anvil = fixture_anvil(&dir, "exec sleep 30");
    let d = Devnet::default();
    let rpc = ChainAnswers::new(Some("0x7a69"), 0);
    d.start(&anvil, &dir, &rpc, Duration::from_secs(10))
        .expect("started");
    let text = std::fs::read_to_string(dir.join(PID_FILE)).expect("pid file written at start");
    let pid: u32 = text.trim().parse().expect("the file holds one pid");
    assert!(pid > 1);
    assert!(d.stop());
    assert!(!dir.join(PID_FILE).exists(), "stop removes the pid file");
    // A start that fails leaves no pid file behind.
    let silent = ChainAnswers::new(None, 0);
    d.start(&anvil, &dir, &silent, Duration::from_millis(300))
        .expect_err("not ready");
    assert!(
        !dir.join(PID_FILE).exists(),
        "a failed start removes the pid file"
    );
    // The sweep reads the same state file name start passes to anvil.
    assert!(anvil_args(1, &dir.join(STATE_FILE))
        .iter()
        .any(|a| a.to_string_lossy().ends_with(STATE_FILE)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_devnet_answering_40204_is_refused_and_stopped() {
    let dir = scratch("40204");
    let anvil = fixture_anvil(&dir, "exec sleep 30");
    let d = Devnet::default();
    let rpc = ChainAnswers::new(Some("0x9d0c"), 0);
    let err = d
        .start(&anvil, &dir, &rpc, Duration::from_secs(5))
        .expect_err("40204");
    assert!(err.contains("40204"), "{err}");
    assert!(!d.status(&anvil).running && d.url().is_none());
    let other = ChainAnswers::new(Some("0x1"), 0);
    let err = d
        .start(&anvil, &dir, &other, Duration::from_secs(5))
        .expect_err("chain 1");
    assert!(err.contains("not the local devnet"), "{err}");
    assert!(!d.status(&anvil).running);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn anvil_that_never_answers_is_stopped_after_the_wait() {
    let dir = scratch("silent");
    let anvil = fixture_anvil(&dir, "exec sleep 30");
    let d = Devnet::default();
    let rpc = ChainAnswers::new(None, 0);
    let err = d
        .start(&anvil, &dir, &rpc, Duration::from_millis(400))
        .expect_err("not ready");
    assert!(err.contains("did not answer in time"), "{err}");
    assert!(!d.status(&anvil).running);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn anvil_that_exits_at_start_says_so_and_names_the_log() {
    let dir = scratch("exits");
    let anvil = fixture_anvil(&dir, "echo boom >&2; exit 3");
    let d = Devnet::default();
    let rpc = ChainAnswers::new(None, 0);
    let err = d
        .start(&anvil, &dir, &rpc, Duration::from_secs(5))
        .expect_err("exited");
    assert!(
        err.contains("stopped while starting") && err.contains("anvil.log"),
        "{err}"
    );
    let log = std::fs::read_to_string(dir.join("anvil.log")).unwrap_or_default();
    assert!(
        log.contains("boom"),
        "anvil's output is kept in the log: {log}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reset_removes_only_the_state_file() {
    let dir = scratch("reset");
    std::fs::write(dir.join("state.json"), b"{}").expect("state");
    std::fs::write(dir.join("anvil.log"), b"log").expect("log");
    let d = Devnet::default();
    d.reset(&dir).expect("reset");
    assert!(!dir.join("state.json").exists());
    assert!(dir.join("anvil.log").exists());
    d.reset(&dir).expect("a second reset is fine");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn devnet_stops_with_app() {
    // L2's quit hook stops the managed devnet; lib.rs runs every lane's on_exit on quit.
    let exit = HOOKS
        .split("pub(crate) fn on_exit")
        .nth(1)
        .expect("on_exit");
    assert!(
        exit.contains("try_state::<super::devnet_process::Devnet>()"),
        "{exit}"
    );
    assert!(exit.contains("devnet.stop()"), "{exit}");
    let setup = HOOKS.split("pub(crate) fn setup").nth(1).expect("setup");
    assert!(setup.contains("app.manage(super::devnet_process::Devnet::default())"));
    // Dropping the state stops the process too.
    assert!(SRC.contains("impl Drop for Devnet"));
}

#[cfg(unix)]
#[test]
fn dropping_the_devnet_stops_its_process() {
    let dir = scratch("drop");
    let anvil = fixture_anvil(&dir, "echo $$ > \"$(dirname \"$0\")/pid\"; exec sleep 30");
    // A few refused answers first, so the fixture has written its pid before start returns.
    let rpc = ChainAnswers::new(Some("0x7a69"), 3);
    {
        let d = Devnet::default();
        d.start(&anvil, &dir, &rpc, Duration::from_secs(10))
            .expect("started");
    }
    let pid = std::fs::read_to_string(dir.join("pid")).expect("pid");
    // `kill -0` only asks whether the pid exists.
    let alive = std::process::Command::new("kill")
        .args(["-0", pid.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    assert!(!alive, "anvil outlived the devnet state");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn devnet_process_never_reads_custody_or_signs() {
    for (n, line) in SRC.lines().enumerate() {
        let l = line.to_lowercase();
        if l.trim_start().starts_with("//") {
            continue;
        }
        for word in [
            "custody",
            "ceremony",
            "wallet",
            "private_key",
            "signer",
            "fork-url",
            "0.0.0.0",
        ] {
            assert!(
                !l.contains(word),
                "devnet_process.rs:{}: {word}: {line}",
                n + 1
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn anvil_gets_none_of_the_apps_environment() {
    // Review R1 on #1423: the child starts from an empty environment plus HOME and TMPDIR.
    assert_eq!(ANVIL_ENV, &["HOME", "TMPDIR"]);
    assert!(SRC.contains("cmd.env_clear();"));
    let dir = scratch("env");
    let anvil = fixture_anvil(&dir, "env > \"$(dirname \"$0\")/env.txt\"; exec sleep 30");
    let d = Devnet::default();
    let rpc = ChainAnswers::new(Some("0x7a69"), 3);
    d.start(&anvil, &dir, &rpc, Duration::from_secs(10))
        .expect("started");
    d.stop();
    let env = std::fs::read_to_string(dir.join("env.txt")).expect("env");
    // cargo test always sets CARGO_* in this process; none of it may reach the child.
    assert!(
        std::env::vars().any(|(k, _)| k.starts_with("CARGO")),
        "the test process has CARGO_* to leak"
    );
    assert!(!env.lines().any(|l| l.starts_with("CARGO")), "{env}");
    for line in env.lines().filter(|l| !l.is_empty()) {
        let key = line.split('=').next().unwrap_or("");
        // sh itself may export PWD, SHLVL, _ and its default PATH; nothing else comes from the app.
        assert!(
            ["HOME", "TMPDIR", "PWD", "SHLVL", "_", "OLDPWD", "PATH"].contains(&key),
            "{line}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_start_fits_the_invoke_deadline() {
    // Ready wait plus a failed start's stop grace stays at or under the webview's 12 s deadline.
    assert!(READY_WAIT + STOP_GRACE <= Duration::from_secs(10));
}

#[test]
fn anvil_env_names_each_os_folders_and_nothing_else() {
    // Review J2 on #1441: a Windows child with no SystemRoot cannot start Winsock, so anvil could
    // not bind its RPC. Windows keeps SystemRoot and its own folder names; no list carries a
    // token or key variable.
    assert_eq!(ANVIL_ENV_UNIX, &["HOME", "TMPDIR"]);
    assert_eq!(
        ANVIL_ENV_WINDOWS,
        &["SystemRoot", "TEMP", "TMP", "USERPROFILE"]
    );
    let want = if cfg!(windows) {
        ANVIL_ENV_WINDOWS
    } else {
        ANVIL_ENV_UNIX
    };
    assert_eq!(ANVIL_ENV, want);
    for k in ANVIL_ENV_UNIX.iter().chain(ANVIL_ENV_WINDOWS) {
        let up = k.to_ascii_uppercase();
        assert!(
            !["TOKEN", "KEY", "SECRET", "PASS", "AUTH"]
                .iter()
                .any(|w| up.contains(w)),
            "{k}"
        );
    }
}
