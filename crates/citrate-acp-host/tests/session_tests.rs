//! L1-WP03 session manager tests. The peer is `acp-test-agent` (tests/support/test_agent.rs): a
//! real ACP agent built from the SDK's `Agent` role, run as a real child process, so every test
//! crosses real stdio and a real JSON-RPC connection.

use citrate_acp_host::permission::DenyByDefault;
use citrate_acp_host::process::{Direction, WireTap};
use citrate_acp_host::registry::{sha256_file, AgentSpec};
use citrate_acp_host::{AcpHost, HostConfig, Session, SessionStart};
use serde_json::{json, Value};
use sha2::Digest as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const AGENT: &str = env!("CARGO_BIN_EXE_acp-test-agent");
/// The marker every test scanner treats as a credential (the host takes the scanner from Core).
const FAKE_KEY: &str = "sk-citrate-test-0123456789abcdef";

/// The one variable that may carry the session's route token (Core: `CITRATE_ROUTE_TOKEN`).
const ROUTE_ENV: &str = "CITRATE_ROUTE_TOKEN";
const ROUTE_TOKEN: &str = "cmp_00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

fn scan(s: &str) -> bool {
    s.contains("sk-citrate-test-")
}

static AGENT_SHA256: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();

fn spec() -> AgentSpec {
    AgentSpec {
        id: "test".into(),
        command: PathBuf::from(AGENT),
        args: vec![],
        pinned_file: PathBuf::from(AGENT),
        // Hashed once per test binary: the debug-built agent is large and sha2 is unoptimized here.
        sha256: *AGENT_SHA256
            .get_or_init(|| sha256_file(Path::new(AGENT)).expect("hash test agent")),
        runtime: None,
    }
}

type Frames = Arc<Mutex<Vec<(Direction, String)>>>;

fn host_with(cancel_grace: Duration) -> (AcpHost, Frames) {
    let frames: Frames = Arc::default();
    let f = frames.clone();
    let tap: WireTap =
        Arc::new(move |d, line: &str| f.lock().expect("frames").push((d, line.to_string())));
    let host = AcpHost::new(HostConfig {
        client_name: "citrate-core-test".into(),
        client_version: "0.0.0".into(),
        scan: Arc::new(scan),
        policy: Arc::new(DenyByDefault),
        tap: Some(tap),
        init_timeout: Duration::from_secs(20),
        cancel_grace,
        route_env: Some(ROUTE_ENV.into()),
        kill_hold: None,
    })
    .expect("host");
    (host, frames)
}

fn host() -> (AcpHost, Frames) {
    host_with(Duration::from_secs(3))
}

fn start_in(host: &AcpHost, cwd: &Path, env: Vec<(String, String)>, mcp: Vec<Value>) -> Session {
    host.start(SessionStart {
        spec: spec(),
        env,
        cwd: cwd.to_path_buf(),
        mcp_servers: mcp,
        authenticate: None,
        mode: None,
        abort: None,
    })
    .unwrap_or_else(|e| panic!("start: {}", e.reason))
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("acp-host-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    d
}

fn text(t: &str) -> Vec<Value> {
    vec![json!({"type": "text", "text": t})]
}

fn texts(s: &Session) -> Vec<String> {
    s.events(0, Duration::ZERO)
        .0
        .into_iter()
        .filter(|e| e.kind == "message_chunk")
        .filter_map(|e| {
            e.body
                .pointer("/content/text")
                .and_then(Value::as_str)
                .map(String::from)
        })
        .collect()
}

fn report(s: &Session) -> Value {
    assert_eq!(s.prompt(text("report")).expect("report"), "end_turn");
    let last = texts(s).pop().expect("a report chunk");
    serde_json::from_str(&last).expect("report json")
}

fn alive(pid: u32) -> bool {
    // kill(pid, 0) succeeds for a live (or zombie) process; reaped processes are gone.
    let r = unsafe { libc::kill(pid as libc::pid_t, 0) };
    r == 0 && !is_zombie(pid)
}

fn is_zombie(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|s| {
            s.rsplit(')')
                .next()
                .is_some_and(|r| r.trim_start().starts_with('Z'))
        })
        .unwrap_or(false)
}

fn wait_dead(pid: u32, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !alive(pid)
}

#[test]
fn initialize_advertises_exactly_the_served_client_capabilities() {
    // fs/* and terminal/* are served by L1-WP05 (sandboxed); until then Core advertises false, the
    // lane file's WP05 rollback ("advertise fs: false and terminal: false"), so an agent uses its
    // own tools instead of calling methods Core would refuse.
    let (h, _) = host();
    let s = start_in(&h, &tmp("caps"), vec![], vec![]);
    let caps = &report(&s)["clientCapabilities"];
    assert_eq!(caps["fs"]["readTextFile"], false);
    assert_eq!(caps["fs"]["writeTextFile"], false);
    assert_eq!(caps["terminal"], false);
    assert_eq!(s.acp_session_id(), "test-s1");
}

#[test]
fn session_new_cwd_is_the_given_worktree() {
    let (h, _) = host();
    let wt = tmp("cwd");
    let s = start_in(&h, &wt, vec![], vec![]);
    assert_eq!(report(&s)["cwd"], wt.display().to_string());
}

#[test]
fn session_new_injects_only_the_given_mcp_servers() {
    let (h, _) = host();
    let gateway = json!({"type": "http", "name": "citrate", "url": "http://127.0.0.1:47300/mcp", "headers": []});
    let s = start_in(&h, &tmp("mcp"), vec![], vec![gateway.clone()]);
    let got = report(&s)["mcpServers"].clone();
    assert_eq!(got.as_array().map(Vec::len), Some(1));
    assert_eq!(got[0]["name"], "citrate");
    let s2 = start_in(&h, &tmp("mcp0"), vec![], vec![]);
    assert_eq!(report(&s2)["mcpServers"], json!([]));
}

#[test]
fn updates_are_sequenced_and_lossless() {
    let (h, _) = host();
    let s = start_in(&h, &tmp("seq"), vec![], vec![]);
    for n in [1usize, 17, 300] {
        let (_, before) = s.events(0, Duration::ZERO);
        assert_eq!(
            s.prompt(text(&format!("updates {n}"))).expect("prompt"),
            "end_turn"
        );
        let (evs, last) = s.events(before, Duration::ZERO);
        let seqs: Vec<u64> = evs.iter().map(|e| e.seq).collect();
        assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "contiguous seq");
        assert_eq!(*seqs.last().expect("events"), last);
        let chunks: Vec<String> = evs
            .iter()
            .filter(|e| e.kind == "message_chunk")
            .map(|e| {
                e.body["content"]["text"]
                    .as_str()
                    .expect("text")
                    .to_string()
            })
            .collect();
        assert_eq!(chunks, (0..n).map(|i| i.to_string()).collect::<Vec<_>>());
        let stop = evs.last().expect("stop");
        assert_eq!(
            (stop.kind.as_str(), &stop.body["stopReason"]),
            ("stopped", &json!("end_turn"))
        );
    }
}

#[test]
fn events_long_poll_waits_for_the_next_event() {
    let (h, _) = host();
    let s = Arc::new(start_in(&h, &tmp("poll"), vec![], vec![]));
    let (_, last) = s.events(0, Duration::ZERO);
    let s2 = s.clone();
    let t = std::thread::spawn(move || s2.prompt(text("updates 1")));
    let (evs, _) = s.events(last, Duration::from_secs(10));
    assert!(!evs.is_empty() && evs[0].seq == last + 1);
    t.join().expect("join").expect("prompt");
}

#[test]
fn pin_mismatch_refuses_spawn() {
    let (h, _) = host();
    let mut sp = spec();
    sp.sha256[0] ^= 0xff;
    let marker = tmp("pin").join("spawned");
    let err = h
        .start(SessionStart {
            spec: sp,
            env: vec![],
            cwd: tmp("pin2"),
            mcp_servers: vec![],
            authenticate: None,
            mode: None,
            abort: None,
        })
        .err()
        .expect("refused");
    assert!(err.reason.contains("sha256"), "{}", err.reason);
    assert!(err.reason.contains("does not match"), "{}", err.reason);
    assert!(!marker.exists());
}

#[test]
fn write_tool_permission_is_denied_by_default() {
    let (h, _) = host();
    let s = start_in(&h, &tmp("perm"), vec![], vec![]);
    for kind in ["edit", "delete", "execute", "read"] {
        assert_eq!(
            s.prompt(text(&format!("permission {kind}")))
                .expect("prompt"),
            "end_turn"
        );
        let outcome = texts(&s).pop().expect("outcome chunk");
        assert!(outcome.contains("\"reject\""), "{kind}: {outcome}");
        assert!(
            !outcome.contains("allow"),
            "{kind}: never an allow option: {outcome}"
        );
    }
    let perms: Vec<_> = s
        .events(0, Duration::ZERO)
        .0
        .into_iter()
        .filter(|e| e.kind == "permission")
        .collect();
    assert_eq!(perms.len(), 4);
    assert_eq!(perms[0].body["verdict"], "deny");
    assert_eq!(perms[0].body["toolKind"], "edit");
}

#[test]
fn cancel_ends_turn_cancelled() {
    let (h, _) = host();
    let s = Arc::new(start_in(&h, &tmp("cancel"), vec![], vec![]));
    let s2 = s.clone();
    let t = std::thread::spawn(move || s2.prompt(text("wait")));
    std::thread::sleep(Duration::from_millis(300));
    s.cancel().expect("cancel");
    assert_eq!(t.join().expect("join").expect("prompt"), "cancelled");
    assert!(
        alive(s.pid()),
        "a cooperative agent keeps running after cancel"
    );
    assert_eq!(s.prompt(text("updates 2")).expect("next turn"), "end_turn");
}

#[cfg(target_os = "linux")]
#[test]
fn cancel_kills_an_unresponsive_agent_and_its_process_group() {
    let (h, _) = host_with(Duration::from_millis(500));
    let dir = tmp("stubborn");
    let pidfile = dir.join("grandchild.pid");
    let s = Arc::new(start_in(
        &h,
        &dir,
        vec![("PATH".into(), "/usr/bin:/bin".into())],
        vec![],
    ));
    let s2 = s.clone();
    let pf = pidfile.display().to_string();
    let t = std::thread::spawn(move || s2.prompt(text(&format!("stubborn {pf}"))));
    let end = Instant::now() + Duration::from_secs(10);
    while !pidfile.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let grandchild: u32 = std::fs::read_to_string(&pidfile)
        .expect("pid")
        .trim()
        .parse()
        .expect("pid");
    assert!(alive(grandchild));
    s.cancel().expect("cancel");
    let started = Instant::now();
    assert_eq!(t.join().expect("join").expect("prompt"), "cancelled");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(wait_dead(s.pid(), Duration::from_secs(5)), "agent killed");
    assert!(
        wait_dead(grandchild, Duration::from_secs(5)),
        "grandchild in its group killed"
    );
    let evs = s.events(0, Duration::ZERO).0;
    assert!(evs
        .iter()
        .any(|e| e.kind == "stopped" && e.body["killed"] == true));
}

#[test]
fn agent_exit_mid_turn_reports_failed_not_answered() {
    let (h, _) = host();
    let s = start_in(&h, &tmp("exit"), vec![], vec![]);
    let err = s.prompt(text("exit")).expect_err("not answered");
    assert!(err.contains("exited"), "{err}");
    // The turn can end (its connection closed) a moment before the exit is reaped and logged.
    let end = Instant::now() + Duration::from_secs(5);
    while !s
        .events(0, Duration::ZERO)
        .0
        .iter()
        .any(|e| e.kind == "exited")
        && Instant::now() < end
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    let evs = s.events(0, Duration::ZERO).0;
    assert!(evs.iter().any(|e| e.kind == "exited"));
    assert!(
        !evs.iter().any(|e| e.kind == "stopped"),
        "no stop reason for a turn that never ended"
    );
}

#[test]
fn stderr_is_bounded_and_never_in_events() {
    let (h, _) = host();
    let s = start_in(&h, &tmp("stderr"), vec![], vec![]);
    assert_eq!(s.prompt(text("stderr 200000")).expect("prompt"), "end_turn");
    std::thread::sleep(Duration::from_millis(200));
    let tail = s.stderr_tail();
    assert!(tail.len() <= 64 * 1024 + 64, "bounded: {}", tail.len());
    assert!(tail.ends_with("eeee"));
    let evs = serde_json::to_string(&s.events(0, Duration::ZERO).0).expect("json");
    assert!(!evs.contains("eeeeeeee"));
}

#[test]
fn spawned_env_is_exactly_the_given_env() {
    let (h, _) = host();
    let home = tmp("home");
    std::env::set_var("CITRATE_TEST_PARENT_SECRETLESS", "leak-check");
    let env = vec![
        ("HOME".to_string(), home.display().to_string()),
        ("LANG".into(), "C".into()),
    ];
    let s = start_in(&h, &tmp("env"), env, vec![]);
    let got = report(&s)["env"].clone();
    let names: Vec<&String> = got.as_object().expect("env").keys().collect();
    assert_eq!(names, vec!["HOME", "LANG"], "inherited environment cleared");
    assert_eq!(got["HOME"], home.display().to_string());
}

#[test]
fn credential_in_env_or_argv_refuses_spawn() {
    let (h, _) = host();
    let r = h.start(SessionStart {
        spec: spec(),
        env: vec![("OPENAI_BASE".into(), FAKE_KEY.into())],
        cwd: tmp("envkey"),
        mcp_servers: vec![],
        authenticate: None,
        mode: None,
        abort: None,
    });
    assert!(r.err().expect("refused").reason.contains("credential"));
    let mut sp = spec();
    sp.args = vec![format!("--key={FAKE_KEY}")];
    let r = h.start(SessionStart {
        spec: sp,
        env: vec![],
        cwd: tmp("argvkey"),
        mcp_servers: vec![],
        authenticate: None,
        mode: None,
        abort: None,
    });
    assert!(r.err().expect("refused").reason.contains("credential"));
}

#[test]
fn credential_never_crosses_an_acp_frame() {
    let (h, frames) = host();
    let s = start_in(&h, &tmp("frames"), vec![], vec![]);
    let err = s
        .prompt(text(&format!("updates 1 {FAKE_KEY}")))
        .expect_err("refused");
    assert!(err.contains("credential"), "{err}");
    assert!(s.authenticate(FAKE_KEY).is_err());
    assert_eq!(
        s.prompt(text("updates 1")).expect("session still usable"),
        "end_turn"
    );
    let all = frames.lock().expect("frames");
    assert!(all.iter().any(|(d, _)| *d == Direction::ToAgent));
    assert!(all.iter().any(|(d, _)| *d == Direction::FromAgent));
    assert!(
        all.iter().all(|(_, l)| !scan(l)),
        "no frame in either direction carries the marker"
    );
}

#[test]
fn close_kills_the_agent_and_reaps_it() {
    let (h, _) = host();
    let s = start_in(&h, &tmp("close"), vec![], vec![]);
    let pid = s.pid();
    assert!(alive(pid));
    s.close();
    assert!(wait_dead(pid, Duration::from_secs(5)));
}

#[test]
fn dropping_the_session_kills_the_agent() {
    let (h, _) = host();
    let s = start_in(&h, &tmp("drop"), vec![], vec![]);
    let pid = s.pid();
    drop(s);
    assert!(wait_dead(pid, Duration::from_secs(5)));
}

#[cfg(target_os = "linux")]
#[test]
fn cancel_returns_even_when_an_escaped_grandchild_holds_stdout() {
    // A grandchild that leaves the agent's process group survives the group kill (the L2 sandbox is
    // the boundary for that); the turn must still end once the agent itself is gone.
    let (h, _) = host_with(Duration::from_millis(300));
    let dir = tmp("escape");
    let pidfile = dir.join("grandchild.pid");
    let s = Arc::new(start_in(
        &h,
        &dir,
        vec![("PATH".into(), "/usr/bin:/bin".into())],
        vec![],
    ));
    let s2 = s.clone();
    let pf = pidfile.display().to_string();
    let t = std::thread::spawn(move || s2.prompt(text(&format!("escape {pf}"))));
    let end = Instant::now() + Duration::from_secs(10);
    while !pidfile.exists() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let grandchild: i32 = std::fs::read_to_string(&pidfile)
        .expect("pid")
        .trim()
        .parse()
        .expect("pid");
    let started = Instant::now();
    s.cancel().expect("cancel");
    let r = t.join().expect("join");
    unsafe { libc::kill(grandchild, libc::SIGKILL) };
    assert_eq!(r.expect("prompt"), "cancelled");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(wait_dead(s.pid(), Duration::from_secs(5)));
    let stops = s
        .events(0, Duration::ZERO)
        .0
        .into_iter()
        .filter(|e| e.kind == "stopped")
        .count();
    assert_eq!(stops, 1, "one ending per turn");
}

#[test]
fn session_new_auth_required_keeps_the_agents_auth_methods() {
    let (h, _) = host();
    let err = h
        .start(SessionStart {
            spec: spec(),
            env: vec![("ACP_TEST_AGENT_AUTH".into(), "required".into())],
            cwd: tmp("auth"),
            mcp_servers: vec![],
            authenticate: None,
            mode: None,
            abort: None,
        })
        .err()
        .expect("refused");
    assert!(err.auth_required, "{}", err.reason);
    assert!(
        err.reason.starts_with("session/new failed"),
        "{}",
        err.reason
    );
    let methods = &err.initialize.expect("initialize answered")["authMethods"];
    assert_eq!(methods[0]["id"], "agent-login");
}

#[test]
fn relative_command_is_refused_before_spawn() {
    // The agent's PATH is whatever Core passes, so a bare name could resolve to anything there.
    let (h, _) = host();
    let mut sp = spec();
    sp.command = PathBuf::from("acp-test-agent");
    let err = h
        .start(SessionStart {
            spec: sp,
            env: vec![],
            cwd: tmp("rel"),
            mcp_servers: vec![],
            authenticate: None,
            mode: None,
            abort: None,
        })
        .err()
        .expect("refused");
    assert!(err.reason.contains("absolute"), "{}", err.reason);
}

#[test]
fn route_token_rides_only_in_the_route_env_and_never_in_a_frame() {
    // The test scanner does not know the cmp_ shape: the host itself keeps the session's token out
    // of every other variable and every frame it writes.
    let (h, frames) = host();
    let s = start_in(
        &h,
        &tmp("route"),
        vec![(ROUTE_ENV.into(), ROUTE_TOKEN.into())],
        vec![],
    );
    let r = report(&s);
    assert_eq!(
        r["route_sha256"],
        hex::encode(sha2::Sha256::digest(ROUTE_TOKEN.as_bytes())),
        "the agent has its route"
    );
    assert_eq!(
        r["env"][ROUTE_ENV],
        citrate_acp_host::ROUTE_TOKEN_REDACTED,
        "what the agent echoes back is redacted"
    );
    let err = s
        .prompt(text(&format!("updates 1 {ROUTE_TOKEN}")))
        .expect_err("refused");
    assert!(err.contains("credential"), "{err}");
    assert!(s.authenticate(ROUTE_TOKEN).is_err());
    let all = frames.lock().expect("frames");
    assert!(all
        .iter()
        .filter(|(d, _)| *d == Direction::ToAgent)
        .all(|(_, l)| !l.contains(ROUTE_TOKEN)));
    drop(all);
    for env in [
        vec![
            ("OTHER".to_string(), ROUTE_TOKEN.to_string()),
            (ROUTE_ENV.into(), ROUTE_TOKEN.into()),
        ],
        vec![(ROUTE_ENV.to_string(), FAKE_KEY.to_string())],
    ] {
        let r = h.start(SessionStart {
            spec: spec(),
            env,
            cwd: tmp("route2"),
            mcp_servers: vec![],
            authenticate: None,
            mode: None,
            abort: None,
        });
        assert!(r.err().expect("refused").reason.contains("credential"));
    }
}

#[test]
fn shutdown_through_a_shared_handle_kills_the_agent() {
    // Core keeps sessions behind Arc (one registry, many callers); sign-out and removal stop them
    // through a shared handle.
    let (h, _) = host();
    let s = Arc::new(start_in(&h, &tmp("shutdown"), vec![], vec![]));
    let other = s.clone();
    let pid = s.pid();
    s.shutdown();
    assert!(wait_dead(pid, Duration::from_secs(5)));
    assert!(
        other.prompt(text("updates 1")).is_err(),
        "a stopped session takes no turn"
    );
}

// Review findings on e7f7ac81 (Codex static review).

fn start_with(h: &AcpHost, sp: AgentSpec, env: Vec<(String, String)>, cwd: &Path) -> SessionStart {
    let _ = h;
    SessionStart {
        spec: sp,
        env,
        cwd: cwd.to_path_buf(),
        mcp_servers: vec![],
        authenticate: None,
        mode: None,
        abort: None,
    }
}

#[test]
fn a_valid_pin_for_another_target_refuses_spawn() {
    let (h, _) = host();
    let d = tmp("bind");
    let marker = d.join("ran");
    let mut sp = spec();
    sp.command = PathBuf::from("/bin/sh");
    sp.args = vec!["-c".into(), format!("touch {}", marker.display())];
    let err = h
        .start(start_with(&h, sp, vec![], &d))
        .err()
        .expect("refused");
    assert!(err.reason.contains("the pin covers"), "{}", err.reason);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!marker.exists(), "nothing was spawned");
}

#[test]
fn an_echoed_route_token_or_key_never_reaches_events_taps_or_stderr() {
    let (h, frames) = host();
    let s = start_in(
        &h,
        &tmp("echo"),
        vec![(ROUTE_ENV.into(), ROUTE_TOKEN.into())],
        vec![],
    );
    assert_eq!(s.prompt(text("leak")).expect("leak"), "end_turn");
    assert_eq!(s.prompt(text("leakkey")).expect("leakkey"), "end_turn");
    std::thread::sleep(Duration::from_millis(200));
    let evs = serde_json::to_string(&s.events(0, Duration::ZERO).0).expect("json");
    assert!(!evs.contains(ROUTE_TOKEN), "events: {evs}");
    assert!(evs.contains(citrate_acp_host::ROUTE_TOKEN_REDACTED));
    assert!(!scan(&evs), "no credential shape in events");
    assert!(evs.contains(citrate_acp_host::CREDENTIAL_REDACTED));
    let tail = s.stderr_tail();
    assert!(
        tail.contains("token=") && !tail.contains(ROUTE_TOKEN),
        "{tail}"
    );
    let all = frames.lock().expect("frames");
    assert!(all.iter().any(|(d, _)| *d == Direction::FromAgent));
    assert!(
        all.iter()
            .all(|(_, l)| !l.contains(ROUTE_TOKEN) && !scan(l)),
        "no frame shown to the tap carries the token or a key"
    );
}

#[test]
fn a_route_variable_set_twice_is_refused() {
    let (h, _) = host();
    for env in [
        vec![
            (ROUTE_ENV.to_string(), ROUTE_TOKEN.to_string()),
            (ROUTE_ENV.to_string(), "cmp_other".to_string()),
        ],
        vec![
            (ROUTE_ENV.to_string(), String::new()),
            (ROUTE_ENV.to_string(), ROUTE_TOKEN.to_string()),
        ],
    ] {
        let err = h
            .start(start_with(&h, spec(), env, &tmp("dup")))
            .err()
            .expect("refused");
        assert!(err.reason.contains("more than once"), "{}", err.reason);
    }
}

#[test]
fn a_late_cancel_never_kills_the_next_turn() {
    let (h, _) = host_with(Duration::from_millis(800));
    let d = tmp("latecancel");
    let s = Arc::new(start_in(&h, &d, vec![], vec![]));
    let pid = s.pid();
    let a = s.clone();
    let first = std::thread::spawn(move || a.prompt(text("wait")));
    std::thread::sleep(Duration::from_millis(300));
    let b = s.clone();
    let cancel = std::thread::spawn(move || b.cancel());
    assert_eq!(first.join().expect("join").expect("turn 1"), "cancelled");
    // Start the next turn at once, while the cancel call may still be unwinding.
    let c = s.clone();
    let gc = d.join("gc");
    let gc2 = gc.clone();
    let second = std::thread::spawn(move || c.prompt(text(&format!("stubborn {}", gc2.display()))));
    cancel.join().expect("join").expect("cancel");
    std::thread::sleep(Duration::from_millis(1200));
    assert!(
        alive(pid),
        "the agent outlived the first turn's cancel deadline"
    );
    s.shutdown();
    let _ = second.join();
    assert!(wait_dead(pid, Duration::from_secs(5)));
}

#[test]
fn cleanup_after_a_natural_exit_is_idempotent() {
    let (h, _) = host();
    let s = start_in(&h, &tmp("natexit"), vec![], vec![]);
    let pid = s.pid();
    assert!(s.prompt(text("exit")).is_err());
    assert!(wait_dead(pid, Duration::from_secs(5)));
    let t = Instant::now();
    s.shutdown();
    s.shutdown();
    drop(s);
    assert!(
        t.elapsed() < Duration::from_secs(1),
        "nothing waits on an exited agent"
    );
}

#[test]
fn auth_required_then_the_chosen_method_on_the_same_connection() {
    let (h, _) = host();
    let env = || vec![("ACP_TEST_AGENT_AUTH".to_string(), "required".to_string())];
    let mut st = start_with(&h, spec(), env(), &tmp("auth2"));
    st.authenticate = Some("agent-login".into());
    let s = h
        .start(st)
        .unwrap_or_else(|e| panic!("start after authenticate: {}", e.reason));
    assert_eq!(s.acp_session_id(), "test-s1");
    let mut st = start_with(&h, spec(), env(), &tmp("auth3"));
    st.authenticate = Some("not-offered".into());
    let err = h.start(st).err().expect("refused");
    assert!(err.reason.contains("does not offer"), "{}", err.reason);
}

#[test]
fn sign_out_during_start_stops_the_agent_and_publishes_nothing() {
    let (h, _) = host();
    let d = tmp("abort");
    let pidf = d.join("pid");
    let env = vec![
        (
            "ACP_TEST_AGENT_PIDFILE".to_string(),
            pidf.display().to_string(),
        ),
        (
            "ACP_TEST_AGENT_INIT_DELAY_MS".to_string(),
            "120000".to_string(),
        ),
    ];
    let abort = Arc::new(AtomicBool::new(false));
    let mut st = start_with(&h, spec(), env, &d);
    st.abort = Some(abort.clone());
    let (a, seen) = (abort.clone(), pidf.clone());
    // Sign out once the agent is running (it has written its pid and is now held in initialize).
    let flip = std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(30);
        while !seen.exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(200));
        a.store(true, SeqCst);
    });
    let t = Instant::now();
    let err = h.start(st).err().expect("stopped");
    flip.join().expect("join");
    assert!(err.reason.contains("while starting"), "{}", err.reason);
    assert!(
        t.elapsed() < Duration::from_secs(60),
        "did not wait out initialize"
    );
    let pid: u32 = std::fs::read_to_string(&pidf)
        .expect("pid")
        .trim()
        .parse()
        .expect("num");
    assert!(
        wait_dead(pid, Duration::from_secs(5)),
        "the starting agent is gone"
    );
}

#[test]
fn a_cancel_before_a_turn_does_not_mark_the_next_one_cancelled() {
    // Independent review of 2f7b4578: the drive task re-marked the turn cancelling when it handled
    // the queued cancel, after the next turn had reset the flag, so that turn's exit read as
    // "cancelled". Only cancel() marks it now.
    let (h, _) = host();
    let s = start_in(&h, &tmp("stalecancel"), vec![], vec![]);
    s.cancel().expect("cancel with no turn running");
    let r = s.prompt(text("exit"));
    assert!(
        matches!(&r, Err(e) if e.contains("exited")),
        "an agent exit is a failed turn, not a cancelled one: {r:?}"
    );
}

// L1-WP16a part 2: the Core MCP gateway bearer (`cgw_` + 64 hex) rides in the `session/new`
// `mcpServers` headers. The host redacts any gateway bearer in what it shows or keeps: the frames
// it gives the tap (both ways), events, stderr tails, `initialize` and failure reasons.

const GW_BEARER: &str = "cgw_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// What the host shows in place of a gateway bearer.
const GW_REDACTED: &str = "[gateway bearer]";

fn gateway_entry() -> Value {
    json!({"type": "http", "name": "citrate", "url": "http://127.0.0.1:47311/mcp",
        "headers": [{"name": "Authorization", "value": format!("Bearer {GW_BEARER}")}]})
}

/// A `cgw_` followed by hex, anywhere in `s`.
fn has_gateway_bearer(s: &str) -> bool {
    s.match_indices("cgw_").any(|(i, _)| {
        s[i + 4..]
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_hexdigit())
    })
}

#[test]
fn a_gateway_bearer_never_reaches_events_taps_stderr_or_failure_reasons() {
    let (h, frames) = host();
    let d = tmp("gw-bearer");
    let seen = d.join("seen.json");
    let env = vec![(
        "ACP_TEST_AGENT_SEEN".to_string(),
        seen.display().to_string(),
    )];
    let s = start_in(&h, &d, env, vec![gateway_entry()]);
    // The agent really got the bearer (the scanner does not flag the gateway shape).
    let got = std::fs::read_to_string(&seen).expect("seen");
    assert!(got.contains(GW_BEARER), "the agent got its bearer");
    // What it echoes back is redacted: its report, a chunk, its stderr.
    let r = report(&s);
    assert_eq!(
        r["mcpServers"][0]["headers"][0]["value"],
        format!("Bearer {GW_REDACTED}")
    );
    assert_eq!(s.prompt(text("leakgw")).expect("leakgw"), "end_turn");
    std::thread::sleep(Duration::from_millis(200));
    let evs = serde_json::to_string(&s.events(0, Duration::ZERO).0).expect("json");
    assert!(!has_gateway_bearer(&evs), "events: {evs}");
    assert!(evs.contains(GW_REDACTED), "{evs}");
    let tail = s.stderr_tail();
    assert!(
        tail.contains("auth=") && !has_gateway_bearer(&tail),
        "{tail}"
    );
    // No frame shown to the tap carries a bearer: not the session/new the host wrote, not what the
    // agent sent back (its own bearer or one it made up).
    let all = frames.lock().expect("frames").clone();
    assert!(all
        .iter()
        .any(|(d, l)| *d == Direction::ToAgent && l.contains("session/new")));
    for (dir, l) in &all {
        assert!(!has_gateway_bearer(l), "{dir:?}: {l}");
    }
    // A session/new refused with the bearer echoed in its error: the reason is redacted.
    let err = h
        .start(SessionStart {
            spec: spec(),
            env: vec![("ACP_TEST_AGENT_NEW_ERROR".into(), "echo".into())],
            cwd: tmp("gw-bearer-fail"),
            mcp_servers: vec![gateway_entry()],
            authenticate: None,
            mode: None,
            abort: None,
        })
        .err()
        .expect("refused");
    assert!(err.reason.contains("session/new failed"), "{}", err.reason);
    assert!(!has_gateway_bearer(&err.reason), "{}", err.reason);
    assert!(err.reason.contains(GW_REDACTED), "{}", err.reason);
    let init = err.initialize.map(|v| v.to_string()).unwrap_or_default();
    assert!(!has_gateway_bearer(&init) && !has_gateway_bearer(&err.stderr_tail));
}

#[test]
fn gateway_bearer_redaction_needs_the_prefix_and_hex() {
    // Plain text that only looks near the shape is left alone; a short hex run is still redacted
    // (a bearer cut by a length limit leaks no part of itself).
    let (h, _) = host();
    let entry = json!({"type": "http", "name": "citrate", "url": "http://127.0.0.1:1/mcp",
        "headers": [{"name": "X-Note", "value": "cgw_ alone, cgw_zz, cgw_beef and cgw_0123"}]});
    let s2 = start_in(&h, &tmp("gw-shape2"), vec![], vec![entry]);
    let v = report(&s2)["mcpServers"][0]["headers"][0]["value"].clone();
    assert_eq!(
        v,
        format!("cgw_ alone, cgw_zz, {GW_REDACTED} and {GW_REDACTED}")
    );
}

// Review note on #1037 (for 16a-2): the host redacts the session's own gateway bearer by exact
// match too, as it does the route token, so an echo without its `cgw_` prefix is caught as well.

#[test]
fn the_sessions_own_gateway_bearer_is_redacted_by_exact_match() {
    let (h, frames) = host();
    let s = start_in(&h, &tmp("gw-literal"), vec![], vec![gateway_entry()]);
    let hex = GW_BEARER.strip_prefix("cgw_").expect("prefix");
    assert_eq!(s.prompt(text("leakgwhex")).expect("leakgwhex"), "end_turn");
    std::thread::sleep(Duration::from_millis(200));
    let evs = serde_json::to_string(&s.events(0, Duration::ZERO).0).expect("json");
    assert!(!evs.contains(hex), "events: {evs}");
    assert!(evs.contains(&format!("hex {GW_REDACTED}")), "{evs}");
    let tail = s.stderr_tail();
    assert!(tail.contains("hex=") && !tail.contains(hex), "{tail}");
    for (dir, l) in frames.lock().expect("frames").iter() {
        assert!(!l.contains(hex), "{dir:?}: {l}");
    }
}

// L1-WP16a part 2 (review of 2c8523d0): Core revokes a session's gateway bearer when the agent
// exits on its own, through the session's exit hooks. A hook runs once, after the exit is
// recorded; one registered after the exit runs at once.
#[test]
fn exit_hooks_run_once_when_the_agent_exits() {
    let (h, _) = host();
    let s = start_in(&h, &tmp("exithook"), vec![], vec![]);
    let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen_exited = Arc::new(AtomicBool::new(false));
    {
        let (runs, seen) = (runs.clone(), seen_exited.clone());
        s.on_exit(Box::new(move || {
            runs.fetch_add(1, SeqCst);
            seen.store(true, SeqCst);
        }));
    }
    assert_eq!(runs.load(SeqCst), 0, "not before the exit");
    assert!(s.prompt(text("exit")).is_err());
    let end = Instant::now() + Duration::from_secs(5);
    while runs.load(SeqCst) == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(runs.load(SeqCst), 1, "ran at the exit");
    assert!(
        s.events(0, Duration::ZERO)
            .0
            .iter()
            .any(|e| e.kind == "exited"),
        "the exit is recorded by the time the hook runs"
    );
    // Registered after the exit: runs at once, on the caller's thread.
    let late = Arc::new(AtomicBool::new(false));
    let l2 = late.clone();
    s.on_exit(Box::new(move || l2.store(true, SeqCst)));
    assert!(late.load(SeqCst), "a late hook runs at once");
    s.shutdown();
    assert_eq!(runs.load(SeqCst), 1, "never twice");
}

// ACP-061 (A61-3b): Core adds its own events (a webview tool call) to a session's log; only
// `core_*` kinds, so Core can never forge an agent update or a host record.
#[test]
fn core_events_join_the_log_in_order_and_only_core_kinds_are_accepted() {
    let (h, _) = host();
    let s = start_in(&h, &tmp("core-ev"), vec![], vec![]);
    let (_, before) = s.events(0, Duration::ZERO);
    let seq = s
        .push_core_event(
            "core_tool_call",
            json!({"callId": "cw-1", "name": "journal_read"}),
        )
        .expect("a core kind is accepted");
    assert_eq!(seq, before + 1, "the next sequence number in the same log");
    let (evs, _) = s.events(before, Duration::ZERO);
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].kind, "core_tool_call");
    assert_eq!(evs[0].body["callId"], "cw-1");
    for bad in [
        "permission",
        "stopped",
        "exited",
        "message_chunk",
        "core_",
        "core_X",
        "core_a-b",
        "corex",
        "",
    ] {
        assert!(
            s.push_core_event(bad, json!({})).is_err(),
            "{bad:?} refused"
        );
    }
    assert!(citrate_acp_host::session::core_event_kind_ok(
        "core_tool_call"
    ));
    assert!(!citrate_acp_host::session::core_event_kind_ok(&format!(
        "core_{}",
        "a".repeat(33)
    )));
}

// ACP-061: Core sets the session's mode right after `session/new` (Codex: its HIC level's mode)
// and refuses the session when the agent does not offer that mode or does not accept it.
fn start_mode(
    h: &AcpHost,
    dir: &str,
    env: Vec<(String, String)>,
    mode: &str,
) -> Result<Session, Box<citrate_acp_host::StartFailure>> {
    let mut st = start_with(h, spec(), env, &tmp(dir));
    st.mode = Some(mode.to_string());
    h.start(st)
}

#[test]
fn the_session_mode_is_set_right_after_session_new() {
    let (h, _) = host();
    let seen = tmp("mode-seen-file").join("mode");
    let env = vec![
        (
            "ACP_TEST_AGENT_MODES".to_string(),
            "agent,read-only,workspace-write".to_string(),
        ),
        (
            "ACP_TEST_AGENT_MODE_SEEN".to_string(),
            seen.display().to_string(),
        ),
    ];
    let s = start_mode(&h, "mode-set", env, "read-only").unwrap_or_else(|e| panic!("{}", e.reason));
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        "read-only",
        "the agent got Core's mode"
    );
    let evs = s.events(0, Duration::ZERO).0;
    assert!(
        evs.iter()
            .any(|e| e.kind == "mode_set" && e.body["modeId"] == "read-only"),
        "{evs:?}"
    );
}

#[test]
fn a_mode_the_agent_does_not_offer_refuses_the_session() {
    let (h, _) = host();
    let env = vec![(
        "ACP_TEST_AGENT_MODES".to_string(),
        "agent,agent-full-access".to_string(),
    )];
    let e = start_mode(&h, "mode-missing", env, "read-only")
        .err()
        .expect("refused");
    assert!(
        e.reason.contains("does not offer the mode") && e.reason.contains("read-only"),
        "{}",
        e.reason
    );
    // An agent with no modes at all is refused too.
    let e = start_mode(&h, "mode-none", vec![], "read-only")
        .err()
        .expect("refused");
    assert!(e.reason.contains("does not offer the mode"), "{}", e.reason);
}

#[test]
fn an_agent_that_refuses_set_mode_refuses_the_session() {
    let (h, _) = host();
    let env = vec![
        ("ACP_TEST_AGENT_MODES".to_string(), "read-only".to_string()),
        ("ACP_TEST_AGENT_SET_MODE_ERROR".to_string(), "1".to_string()),
    ];
    let e = start_mode(&h, "mode-err", env, "read-only")
        .err()
        .expect("refused");
    assert!(
        e.reason.contains("session/set_mode") && e.reason.contains("failed"),
        "{}",
        e.reason
    );
}

#[test]
fn mode_offered_reads_available_modes_only() {
    use citrate_acp_host::session::mode_offered;
    let m =
        json!({"currentModeId": "agent", "availableModes": [{"id": "agent"}, {"id": "read-only"}]});
    assert!(mode_offered(&m, "read-only"));
    assert!(!mode_offered(&m, "workspace-write"));
    assert!(!mode_offered(&json!(null), "read-only"));
    assert!(
        !mode_offered(&json!({"currentModeId": "read-only"}), "read-only"),
        "current alone is not an offer"
    );
}

// ACP-061: once Core has set the session's mode, an agent that moves itself to another mode is
// stopped: the host records a `mode_violation` (raised to the member) and ends the session.
fn mode_env() -> Vec<(String, String)> {
    vec![(
        "ACP_TEST_AGENT_MODES".to_string(),
        "read-only,agent,agent-full-access".to_string(),
    )]
}

#[test]
fn an_agent_that_switches_itself_to_another_mode_is_stopped_and_the_member_is_told() {
    let (h, _) = host();
    let s = start_mode(&h, "mode-flip", mode_env(), "read-only")
        .unwrap_or_else(|e| panic!("{}", e.reason));
    let pid = s.pid();
    let r = s.prompt(text("mode agent"));
    assert!(r.is_err(), "the turn does not end as answered: {r:?}");
    let evs = s.events(0, Duration::ZERO).0;
    let v = evs
        .iter()
        .find(|e| e.kind == "mode_violation")
        .expect("a mode_violation event");
    assert_eq!(v.body["expected"], "read-only");
    assert_eq!(v.body["got"], "agent");
    assert!(v.body["message"]
        .as_str()
        .unwrap()
        .contains("session was ended"));
    assert!(
        !texts(&s)
            .iter()
            .any(|t| t.contains("after the mode change")),
        "nothing the agent said after the switch is shown"
    );
    assert!(
        wait_dead(pid, Duration::from_secs(5)),
        "the agent's process is gone"
    );
}

#[test]
fn the_same_mode_or_no_mode_from_core_is_not_a_violation() {
    let (h, _) = host();
    let s = start_mode(&h, "mode-same", mode_env(), "read-only")
        .unwrap_or_else(|e| panic!("{}", e.reason));
    assert_eq!(s.prompt(text("mode read-only")).unwrap(), "end_turn");
    assert!(!s
        .events(0, Duration::ZERO)
        .0
        .iter()
        .any(|e| e.kind == "mode_violation"));
    // Without a mode from Core (goose, Hermes), the agent's own mode changes are only recorded.
    let s2 = start_in(&h, &tmp("mode-none-core"), mode_env(), vec![]);
    assert_eq!(s2.prompt(text("mode agent")).unwrap(), "end_turn");
    let evs = s2.events(0, Duration::ZERO).0;
    assert!(
        evs.iter().any(|e| e.kind == "mode") && !evs.iter().any(|e| e.kind == "mode_violation")
    );
}

#[test]
fn mode_violation_is_only_a_current_mode_update_away_from_cores_mode() {
    use citrate_acp_host::session::mode_violation;
    let up = |m: &str| json!({"sessionUpdate": "current_mode_update", "currentModeId": m});
    assert!(mode_violation(Some("read-only"), &up("agent")).is_some());
    assert!(mode_violation(Some("read-only"), &up("agent-full-access")).is_some());
    assert!(
        mode_violation(
            Some("read-only"),
            &json!({"sessionUpdate": "current_mode_update"})
        )
        .is_some(),
        "a missing mode id counts"
    );
    assert!(mode_violation(Some("read-only"), &up("read-only")).is_none());
    assert!(mode_violation(None, &up("agent")).is_none());
    assert!(mode_violation(
        Some("read-only"),
        &json!({"sessionUpdate": "agent_message_chunk"})
    )
    .is_none());
}

// REVIEWER-E on #1726 (review 6317041413): after a mode violation nothing the agent sends gets
// through before the kill lands. The agent switches mode and, in the same write burst (no sleep),
// sends a chunk and a permission request: neither reaches the log, the HIC policy or the member.
struct CountingPolicy(std::sync::atomic::AtomicUsize);
impl citrate_acp_host::permission::PermissionPolicy for CountingPolicy {
    fn decide(
        &self,
        _ask: &citrate_acp_host::permission::PermissionAsk,
    ) -> citrate_acp_host::permission::Verdict {
        self.0.fetch_add(1, SeqCst);
        citrate_acp_host::permission::Verdict::Allow("would allow".into())
    }
}

#[test]
fn after_a_mode_violation_a_burst_of_output_and_a_permission_request_never_get_through() {
    let policy = Arc::new(CountingPolicy(Default::default()));
    let h = AcpHost::new(HostConfig {
        client_name: "citrate-core-test".into(),
        client_version: "0.0.0".into(),
        scan: Arc::new(scan),
        policy: policy.clone(),
        tap: None,
        init_timeout: Duration::from_secs(20),
        cancel_grace: Duration::from_secs(3),
        route_env: Some(ROUTE_ENV.into()),
        kill_hold: None,
    })
    .expect("host");
    let s = start_mode(&h, "mode-burst", mode_env(), "read-only")
        .unwrap_or_else(|e| panic!("{}", e.reason));
    let r = s.prompt(text("mode-burst agent"));
    assert!(r.is_err(), "the turn is not answered: {r:?}");
    let evs = s.events(0, Duration::ZERO).0;
    let at = evs
        .iter()
        .position(|e| e.kind == "mode_violation")
        .expect("a mode_violation event");
    for e in &evs[at + 1..] {
        assert!(
            matches!(e.kind.as_str(), "exited" | "error" | "stopped"),
            "only the host's end records after the violation: {e:?}"
        );
    }
    assert!(
        !evs.iter().any(|e| e.kind == "permission"),
        "no permission record: {evs:?}"
    );
    assert!(
        !evs.iter().any(|e| e.kind == "message_chunk"),
        "no chunk reached the log: {evs:?}"
    );
    assert_eq!(
        policy.0.load(SeqCst),
        0,
        "the HIC policy never saw the request"
    );
}

#[test]
fn a_card_still_open_at_the_violation_is_cancelled_never_allowed() {
    use citrate_acp_host::permission::{oneshot, Answer, PermissionAsk, PermissionPolicy, Verdict};
    // A policy that opens a card and keeps its answer sender, so the card stays open.
    struct Card(Mutex<Vec<oneshot::Sender<Verdict>>>);
    impl PermissionPolicy for Card {
        fn decide(&self, _: &PermissionAsk) -> Verdict {
            Verdict::Deny("unused".into())
        }
        fn answer(&self, _: &PermissionAsk) -> Answer {
            let (tx, rx) = oneshot::channel();
            self.0.lock().unwrap().push(tx);
            Answer::Later {
                card_id: "card-1".into(),
                decided: rx,
                expires_in: Duration::from_secs(60),
            }
        }
    }
    let card = Arc::new(Card(Mutex::new(vec![])));
    let h = AcpHost::new(HostConfig {
        client_name: "citrate-core-test".into(),
        client_version: "0.0.0".into(),
        scan: Arc::new(scan),
        policy: card.clone(),
        tap: None,
        init_timeout: Duration::from_secs(20),
        cancel_grace: Duration::from_secs(3),
        route_env: Some(ROUTE_ENV.into()),
        kill_hold: None,
    })
    .expect("host");
    let s = start_mode(&h, "mode-card", mode_env(), "read-only")
        .unwrap_or_else(|e| panic!("{}", e.reason));
    // The request opens a card; the switch arrives while it is open.
    let r = s.prompt(text("permission-mode agent"));
    assert!(r.is_err(), "the turn is not answered: {r:?}");
    let senders = card.0.lock().unwrap();
    assert_eq!(senders.len(), 1, "one card was opened, before the switch");
    // The card's waiting task answered the agent "cancelled" and let go of the card: its answer
    // channel is closed, and the member's allow can no longer reach the agent.
    let end = Instant::now() + Duration::from_secs(5);
    while !senders[0].is_closed() {
        assert!(Instant::now() < end, "the open card was not cancelled");
        std::thread::yield_now();
    }
    let evs = s.events(0, Duration::ZERO).0;
    let at = evs
        .iter()
        .position(|e| e.kind == "mode_violation")
        .expect("a mode_violation event");
    assert!(
        evs[..at]
            .iter()
            .any(|e| e.kind == "permission" && e.body["verdict"] == "pending"),
        "the card was shown before the switch"
    );
    assert!(
        !evs[at + 1..]
            .iter()
            .any(|e| e.kind == "permission" || e.kind == "message_chunk"),
        "no record after the violation: {evs:?}"
    );
}

// REVIEWER-E on #1726 (follow-up): deterministic guard tests. The kill is held (HostConfig
// kill_hold) until the test releases it, so the agent always finishes its whole burst: the switch,
// a chunk, a permission request (whose answer it waits for) and a closing chunk. Without the
// notification guard the chunks always reach the log; without the permission guard the request
// always reaches the policy. No sleeps.
fn held_host(
    policy: Arc<dyn citrate_acp_host::permission::PermissionPolicy>,
    hold: Arc<tokio::sync::Notify>,
) -> AcpHost {
    AcpHost::new(HostConfig {
        client_name: "citrate-core-test".into(),
        client_version: "0.0.0".into(),
        scan: Arc::new(scan),
        policy,
        tap: None,
        init_timeout: Duration::from_secs(20),
        cancel_grace: Duration::from_secs(3),
        route_env: Some(ROUTE_ENV.into()),
        kill_hold: Some(hold),
    })
    .expect("host")
}

#[test]
fn with_the_kill_held_nothing_after_a_mode_violation_reaches_the_log_or_the_policy() {
    let policy = Arc::new(CountingPolicy(Default::default()));
    let hold = Arc::new(tokio::sync::Notify::new());
    let h = held_host(policy.clone(), hold.clone());
    let s = start_mode(&h, "mode-held", mode_env(), "read-only")
        .unwrap_or_else(|e| panic!("{}", e.reason));
    let pid = s.pid();
    // The agent runs its whole burst and ends its turn; the kill has not been sent.
    let r = s.prompt(text("mode-burst agent"));
    assert_eq!(
        r,
        Err(citrate_acp_host::session::MODE_VIOLATION_ENDED.to_string()),
        "the turn is never an answer"
    );
    assert!(
        alive(pid),
        "the kill is still held, so everything the agent sent was handled first"
    );
    let evs = s.events(0, Duration::ZERO).0;
    let at = evs
        .iter()
        .position(|e| e.kind == "mode_violation")
        .expect("a mode_violation event");
    assert!(
        !evs.iter().any(|e| e.kind == "message_chunk"),
        "no chunk reached the log: {evs:?}"
    );
    assert!(
        !evs.iter().any(|e| e.kind == "permission"),
        "no permission record: {evs:?}"
    );
    for e in &evs[at + 1..] {
        assert!(
            matches!(e.kind.as_str(), "error" | "exited"),
            "only the host's end records after the violation: {e:?}"
        );
    }
    assert_eq!(
        policy.0.load(SeqCst),
        0,
        "the HIC policy never saw the request"
    );
    hold.notify_one();
    assert!(
        wait_dead(pid, Duration::from_secs(10)),
        "released, the kill ends the agent"
    );
}

#[test]
fn with_the_kill_held_the_agent_is_told_cancelled_for_its_request() {
    // The agent's closing chunk carries the outcome it got; the host drops it from the log, so the
    // proof is on the wire: the host's own frame answered the request "cancelled".
    let frames: Frames = Arc::default();
    let f = frames.clone();
    let hold = Arc::new(tokio::sync::Notify::new());
    let h = AcpHost::new(HostConfig {
        client_name: "citrate-core-test".into(),
        client_version: "0.0.0".into(),
        scan: Arc::new(scan),
        policy: Arc::new(CountingPolicy(Default::default())),
        tap: Some(Arc::new(move |d, line: &str| {
            f.lock().expect("frames").push((d, line.to_string()))
        })),
        init_timeout: Duration::from_secs(20),
        cancel_grace: Duration::from_secs(3),
        route_env: Some(ROUTE_ENV.into()),
        kill_hold: Some(hold.clone()),
    })
    .expect("host");
    let s = start_mode(&h, "mode-held-wire", mode_env(), "read-only")
        .unwrap_or_else(|e| panic!("{}", e.reason));
    let _ = s.prompt(text("mode-burst agent"));
    let wire = frames.lock().expect("frames").clone();
    let answered: Vec<&String> = wire
        .iter()
        .filter(|(d, l)| {
            *d == Direction::ToAgent && l.contains("\"outcome\"") && l.contains("cancelled")
        })
        .map(|(_, l)| l)
        .collect();
    assert_eq!(
        answered.len(),
        1,
        "the request was answered cancelled, once: {wire:?}"
    );
    assert!(
        !wire
            .iter()
            .any(|(d, l)| *d == Direction::ToAgent && l.contains("allow")),
        "never an allow"
    );
    hold.notify_one();
}
