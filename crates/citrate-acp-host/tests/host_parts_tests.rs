//! L1-WP03a: the host's parts without a session: the lock and pin check, the agent process
//! (cleared environment, process group, bounded stderr, scanned and tapped stdio), the event log and
//! the permission answers.

use citrate_acp_host::events::{update_reads_untrusted, EventLog, EVENT_CAP};
use citrate_acp_host::permission::{
    outcome, DenyByDefault, PermissionAsk, PermissionPolicy, Verdict,
};
use citrate_acp_host::process::{
    self, Direction, ScannedWriter, SecretScan, StderrRing, TappedReader, WireTap, STDERR_CAP,
};
use citrate_acp_host::registry::{
    locked_launch, parse_sha256, sha256_file, verify_pin, AgentSpec, RuntimePin,
};
use futures::io::{AsyncReadExt as _, AsyncWriteExt as _};
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("acp-parts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    d
}

/// `/bin/sh` pinned as the interpreter (WP13b: an interpreter launch needs its runtime pinned).
fn sh_runtime() -> Option<RuntimePin> {
    Some(RuntimePin {
        id: "sh".into(),
        path: PathBuf::from("/bin/sh"),
        sha256: sha256_file(std::path::Path::new("/bin/sh")).expect("hash sh"),
        preload: None,
    })
}

/// A `/bin/sh <script>` launch whose pin covers the script (the interpreter-and-entry-script form).
fn sh_spec(dir: &std::path::Path, body: &str) -> AgentSpec {
    let f = dir.join("agent.sh");
    std::fs::write(&f, body).expect("script");
    AgentSpec {
        id: "t".into(),
        command: PathBuf::from("/bin/sh"),
        args: vec![f.display().to_string()],
        pinned_file: f.clone(),
        sha256: sha256_file(&f).expect("hash"),
        runtime: sh_runtime(),
    }
}

fn scan() -> SecretScan {
    Arc::new(|s: &str| s.contains("sk-citrate-test-"))
}

const LOCK: &str = r#"{"version":1,"agents":[
 {"id":"codex","version":"2.12.1","runtime":"node","launch":{"cmd":"codex-acp","args":[],"env":{}}},
 {"id":"muse","version":"1.4.24","runtime":"native","launch":{"cmd":"muse","args":["acp"],"env":{"MUSE_EXPERIMENTAL_ACP":"on"}}},
 {"id":"broken","version":"1","runtime":"native","launch":{"args":[]}}]}"#;

#[test]
fn lock_row_gives_the_launch_command_args_and_env() {
    let m = locked_launch(LOCK, "muse").expect("muse");
    assert_eq!((m.cmd.as_str(), m.version.as_str()), ("muse", "1.4.24"));
    assert_eq!(m.args, vec!["acp"]);
    assert_eq!(
        m.env,
        vec![("MUSE_EXPERIMENTAL_ACP".to_string(), "on".to_string())]
    );
    assert!(locked_launch(LOCK, "codex").expect("codex").args.is_empty());
}

#[test]
fn unknown_or_incomplete_lock_rows_are_refused() {
    assert!(locked_launch(LOCK, "nope")
        .unwrap_err()
        .contains("not in agents.lock.json"));
    assert!(locked_launch(LOCK, "broken")
        .unwrap_err()
        .contains("launch.cmd"));
    assert!(locked_launch("{", "codex").is_err());
}

#[test]
fn pin_check_passes_only_on_the_exact_hash() {
    let d = tmp("pin");
    let f = d.join("agent");
    std::fs::write(&f, b"#!/bin/sh\n").expect("write");
    let good = sha256_file(&f).expect("hash");
    let mut spec = AgentSpec {
        id: "t".into(),
        command: f.clone(),
        args: vec![],
        pinned_file: f.clone(),
        sha256: good,
        runtime: None,
    };
    verify_pin(&spec).expect("matches");
    std::fs::write(&f, b"#!/bin/sh\necho changed\n").expect("write");
    let e = verify_pin(&spec).unwrap_err();
    assert!(
        e.contains("does not match") && e.contains(&hex::encode(good)),
        "{e}"
    );
    spec.pinned_file = d.join("missing");
    assert!(verify_pin(&spec).unwrap_err().contains("cannot read"));
    assert_eq!(parse_sha256(&hex::encode(good)).expect("hex"), good);
    assert!(parse_sha256("abcd").is_err() && parse_sha256(&"zz".repeat(32)).is_err());
}

#[test]
fn launch_with_a_credential_in_env_or_argv_is_refused() {
    let s = scan();
    assert!(process::check_launch(&[("HOME".into(), "/h".into())], &[], &s).is_ok());
    let e =
        process::check_launch(&[("X".into(), "sk-citrate-test-1".into())], &[], &s).unwrap_err();
    assert!(
        e.contains("X") && !e.contains("sk-citrate"),
        "names the variable, never the value: {e}"
    );
    assert!(process::check_launch(&[], &["--k=sk-citrate-test-1".into()], &s).is_err());
}

#[cfg(unix)]
#[test]
fn spawned_child_gets_only_the_given_env_and_leads_its_own_group() {
    let rt = tokio::runtime::Runtime::new().expect("rt");
    let d = tmp("spawn");
    let out = d.join("out");
    std::env::set_var("CITRATE_PARENT_ONLY", "1");
    let spec = sh_spec(
        &d,
        &format!("env > {0}; ps -o pgid= -p $$ >> {0}\n", out.display()),
    );
    let env = vec![
        ("PATH".to_string(), "/usr/bin:/bin".to_string()),
        ("LANG".into(), "C".into()),
    ];
    let mut child =
        rt.block_on(async { process::launch(&spec, &env, &d, &scan()).expect("launch") });
    let pid = child.id().expect("pid");
    rt.block_on(child.wait()).expect("wait");
    let text = std::fs::read_to_string(&out).expect("out");
    let mut lines: Vec<&str> = text.lines().collect();
    let pgid: u32 = lines.pop().expect("pgid").trim().parse().expect("num");
    assert_eq!(pgid, pid, "leader of its own process group");
    let names: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.split('=').next())
        .filter(|n| *n != "PWD" && *n != "SHLVL" && *n != "_")
        .collect();
    assert_eq!(names, vec!["PATH", "LANG"]);
}

#[cfg(unix)]
#[test]
fn group_kill_reaches_grandchildren() {
    let rt = tokio::runtime::Runtime::new().expect("rt");
    let d = tmp("group");
    let pidf = d.join("gc");
    let spec = sh_spec(
        &d,
        &format!("sleep 300 & echo $! > {}; wait\n", pidf.display()),
    );
    let env = vec![("PATH".to_string(), "/usr/bin:/bin".to_string())];
    let mut child =
        rt.block_on(async { process::launch(&spec, &env, &d, &scan()).expect("launch") });
    let end = Instant::now() + Duration::from_secs(5);
    while std::fs::read_to_string(&pidf)
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
        && Instant::now() < end
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    let gc: i32 = std::fs::read_to_string(&pidf)
        .expect("pid")
        .trim()
        .parse()
        .expect("pid");
    process::signal_group(child.id().expect("pid"), true);
    rt.block_on(child.wait()).expect("wait");
    let end = Instant::now() + Duration::from_secs(5);
    let gone = |p: i32| unsafe { libc::kill(p, 0) } != 0 || std::fs::read_to_string(format!("/proc/{p}/stat")).map(|s| s.contains(") Z")).unwrap_or(true);
    while !gone(gc) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(gone(gc), "grandchild {gc} killed with the group");
}

#[test]
fn stderr_ring_keeps_only_the_newest_bytes() {
    let mut r = StderrRing::default();
    r.push(&vec![b'a'; STDERR_CAP]);
    r.push(b"tail");
    let t = r.text();
    assert_eq!(t.len(), STDERR_CAP);
    assert!(t.ends_with("aaatail"));
    r.push(&vec![b'z'; STDERR_CAP * 3]);
    assert_eq!(r.text(), "z".repeat(STDERR_CAP));
}

#[test]
fn scanned_writer_forwards_clean_lines_and_refuses_a_flagged_one() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let s2 = seen.clone();
    let tap: WireTap = Arc::new(move |d, l: &str| {
        assert_eq!(d, Direction::ToAgent);
        s2.lock().expect("tap").push(l.to_string())
    });
    let mut w = ScannedWriter::new(Vec::<u8>::new(), scan(), Some(tap));
    futures::executor::block_on(async {
        w.write_all(b"{\"a\":1}\n{\"b\":").await.expect("clean");
        w.write_all(b"2}\n").await.expect("split line");
        let e = w
            .write_all(b"{\"k\":\"sk-citrate-test-9\"}\n")
            .await
            .expect_err("refused");
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
        w.flush().await.expect("flush");
    });
    assert_eq!(*seen.lock().expect("tap"), vec!["{\"a\":1}", "{\"b\":2}"]);
}

#[test]
fn tapped_reader_passes_bytes_through_and_shows_lines() {
    let seen: Arc<Mutex<Vec<(Direction, String)>>> = Arc::default();
    let s2 = seen.clone();
    let tap: WireTap = Arc::new(move |d, l: &str| s2.lock().expect("tap").push((d, l.to_string())));
    let src = futures::io::Cursor::new(b"one\ntwo\nthr".to_vec());
    let mut r = TappedReader::new(src, Some(tap));
    let mut all = String::new();
    futures::executor::block_on(r.read_to_string(&mut all)).expect("read");
    assert_eq!(all, "one\ntwo\nthr");
    let got = seen.lock().expect("tap").clone();
    assert_eq!(
        got,
        vec![
            (Direction::FromAgent, "one".into()),
            (Direction::FromAgent, "two".into())
        ]
    );
}

#[test]
fn event_log_is_sequenced_bounded_and_maps_updates() {
    let log = EventLog::default();
    assert_eq!(log.push_update(json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hi"}})), 1);
    log.push_update(
        json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "q"}}),
    );
    log.push_update(json!({"sessionUpdate": "tool_call", "toolCallId": "t"}));
    log.push_update(json!({"sessionUpdate": "available_commands_update", "availableCommands": []}));
    log.push_update(json!({"sessionUpdate": "something_new"}));
    let (evs, last) = log.after(0, Duration::ZERO);
    let kinds: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        vec![
            "message_chunk",
            "message_chunk",
            "tool_call",
            "commands",
            "update"
        ]
    );
    assert_eq!(
        (evs[0].body["role"].as_str(), evs[1].body["role"].as_str()),
        (Some("agent"), Some("user"))
    );
    assert_eq!(last, 5);
    for _ in 0..EVENT_CAP + 10 {
        log.push("x", json!(null));
    }
    let (evs, last) = log.after(0, Duration::ZERO);
    assert_eq!(evs.len(), EVENT_CAP);
    assert_eq!(
        evs[0].seq,
        last - EVENT_CAP as u64 + 1,
        "the oldest fall off; seq never repeats"
    );
}

#[test]
fn event_long_poll_times_out_empty() {
    let log = EventLog::default();
    let t = Instant::now();
    let (evs, last) = log.after(0, Duration::from_millis(150));
    assert!(evs.is_empty() && last == 0 && t.elapsed() >= Duration::from_millis(140));
}

fn ask(kind: &str, opts: &[(&str, &str)]) -> PermissionAsk {
    PermissionAsk::from_request(&json!({
        "sessionId": "s", "toolCall": {"toolCallId": "t1", "kind": kind, "title": "x"},
        "options": opts.iter().map(|(id, k)| json!({"optionId": id, "name": id, "kind": k})).collect::<Vec<_>>()
    }))
}

#[test]
fn default_policy_denies_every_kind() {
    for kind in [
        "edit", "delete", "move", "execute", "fetch", "read", "search", "think", "other", "unknown",
    ] {
        assert!(
            matches!(DenyByDefault.decide(&ask(kind, &[])), Verdict::Deny(_)),
            "{kind}"
        );
    }
}

#[test]
fn outcome_never_selects_allow_always_and_prefers_reject_once() {
    let all = ask(
        "edit",
        &[
            ("aa", "allow_always"),
            ("ao", "allow_once"),
            ("rj", "reject_once"),
            ("ra", "reject_always"),
        ],
    );
    assert_eq!(
        outcome(&Verdict::Deny("d".into()), &all.options),
        json!({"outcome": "selected", "optionId": "rj"})
    );
    assert_eq!(
        outcome(&Verdict::Allow("a".into()), &all.options),
        json!({"outcome": "selected", "optionId": "ao"})
    );
    let only_always = ask("edit", &[("aa", "allow_always"), ("ra", "reject_always")]);
    assert_eq!(
        outcome(&Verdict::Allow("a".into()), &only_always.options),
        json!({"outcome": "cancelled"})
    );
    assert_eq!(
        outcome(&Verdict::Deny("d".into()), &only_always.options),
        json!({"outcome": "selected", "optionId": "ra"})
    );
    assert_eq!(
        outcome(&Verdict::Deny("d".into()), &[]),
        json!({"outcome": "cancelled"})
    );
    assert_eq!(all.tool_kind.as_deref(), Some("edit"));
    assert_eq!(all.tool_call_id, "t1");
}

// Review findings on 5922bd03 (Codex static review, P1 and P2s).

#[test]
fn a_valid_pin_for_another_file_does_not_vouch_for_the_launch() {
    let d = tmp("bind");
    let pinned = d.join("reviewed");
    let other = d.join("other");
    std::fs::write(&pinned, b"#!/bin/sh\n").expect("write");
    std::fs::write(&other, b"#!/bin/sh\necho other\n").expect("write");
    let sha256 = sha256_file(&pinned).expect("hash");
    // Native form: the command must be the pinned file.
    let native = AgentSpec {
        id: "t".into(),
        command: other.clone(),
        args: vec![],
        pinned_file: pinned.clone(),
        sha256,
        runtime: None,
    };
    let e = verify_pin(&native).unwrap_err();
    assert!(
        e.contains("the pin covers") && e.contains("not started"),
        "{e}"
    );
    // Interpreter form: the entry script (first argument) must be the pinned file.
    let script = AgentSpec {
        id: "t".into(),
        command: PathBuf::from("/bin/sh"),
        args: vec![other.display().to_string()],
        pinned_file: pinned.clone(),
        sha256,
        runtime: sh_runtime(),
    };
    assert!(verify_pin(&script).unwrap_err().contains("the pin covers"));
    // A relative first argument is never taken as the entry script.
    let relative = AgentSpec {
        args: vec!["reviewed".into()],
        ..script.clone()
    };
    assert!(verify_pin(&relative).is_err());
    let bound = AgentSpec {
        args: vec![pinned.display().to_string()],
        ..script
    };
    verify_pin(&bound).expect("the entry script is the pinned file");
}

#[cfg(unix)]
#[test]
fn launch_refuses_a_mismatch_or_a_credential_before_anything_runs() {
    let rt = tokio::runtime::Runtime::new().expect("rt");
    let d = tmp("launch-refuse");
    let marker = d.join("ran");
    let mut spec = sh_spec(&d, &format!("touch {}\n", marker.display()));
    let env = vec![("PATH".to_string(), "/usr/bin:/bin".to_string())];
    let _rt = rt.enter();
    let mut wrong = spec.clone();
    wrong.sha256 = [0u8; 32];
    assert!(process::launch(&wrong, &env, &d, &scan())
        .unwrap_err()
        .contains("does not match"));
    let keyed = vec![("K".to_string(), "sk-citrate-test-1".to_string())];
    assert!(process::launch(&spec, &keyed, &d, &scan())
        .unwrap_err()
        .contains("credential"));
    spec.args.push("--k=sk-citrate-test-2".into());
    assert!(process::launch(&spec, &env, &d, &scan()).is_err());
    std::thread::sleep(Duration::from_millis(200));
    assert!(!marker.exists(), "nothing was spawned");
}

#[test]
fn a_credential_shaped_variable_name_is_never_echoed() {
    let e = process::check_launch(&[("sk-citrate-test-NAME".into(), "v".into())], &[], &scan())
        .unwrap_err();
    assert!(
        e.contains("name") && !e.contains("sk-citrate"),
        "the refusal never repeats the name: {e}"
    );
}

#[test]
fn a_write_with_a_clean_frame_then_a_flagged_one_delivers_nothing() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let s2 = seen.clone();
    let tap: WireTap = Arc::new(move |_, l: &str| s2.lock().expect("tap").push(l.to_string()));
    let sink: Arc<Mutex<Vec<u8>>> = Arc::default();
    let mut w = ScannedWriter::new(SharedSink(sink.clone()), scan(), Some(tap));
    futures::executor::block_on(async {
        w.write_all(b"{\"a\":").await.expect("partial");
        let e = w
            .write_all(b"1}\n{\"k\":\"sk-citrate-test-9\"}\n")
            .await
            .expect_err("refused");
        assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
        w.flush().await.expect("flush");
        assert!(
            sink.lock().expect("sink").is_empty(),
            "nothing reached the agent"
        );
        // The refused write was not taken: the earlier partial frame is still open and finishes.
        w.write_all(b"2}\n").await.expect("finish");
        w.flush().await.expect("flush");
    });
    assert_eq!(*sink.lock().expect("sink"), b"{\"a\":2}\n".to_vec());
    assert_eq!(*seen.lock().expect("tap"), vec!["{\"a\":2}"]);
}

/// A writer into shared bytes, so the test can read what reached "the agent" mid-stream.
struct SharedSink(Arc<Mutex<Vec<u8>>>);

impl futures::io::AsyncWrite for SharedSink {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        self.0.lock().expect("sink").extend_from_slice(buf);
        std::task::Poll::Ready(Ok(buf.len()))
    }
    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn poll_close(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}

#[test]
fn malformed_lock_rows_are_refused_not_reshaped() {
    let lock = |row: &str| format!(r#"{{"version":1,"agents":[{row}]}}"#);
    for (row, what) in [
        (
            r#"{"id":"a","version":"1","runtime":"native","launch":{"cmd":"x","args":["acp",7]}}"#,
            "launch.args",
        ),
        (
            r#"{"id":"a","version":"1","runtime":"native","launch":{"cmd":"x","args":"acp"}}"#,
            "launch.args",
        ),
        (
            r#"{"id":"a","version":"1","runtime":"native","launch":{"cmd":"x","env":{"K":1}}}"#,
            "launch.env",
        ),
        (
            r#"{"id":"a","version":"1","runtime":"native","launch":{"cmd":"x","env":["K"]}}"#,
            "launch.env",
        ),
        (
            r#"{"id":"a","runtime":"native","launch":{"cmd":"x"}}"#,
            "version",
        ),
        (
            r#"{"id":"a","version":"","runtime":"native","launch":{"cmd":"x"}}"#,
            "version",
        ),
        (
            r#"{"id":"a","version":"1","runtime":"native","launch":[]}"#,
            "launch",
        ),
    ] {
        let e = locked_launch(&lock(row), "a").unwrap_err();
        assert!(e.contains(what), "{row}: {e}");
    }
    let ok = locked_launch(
        &lock(r#"{"id":"a","version":"1","runtime":"native","launch":{"cmd":"x"}}"#),
        "a",
    )
    .expect("args and env may be absent");
    assert!(ok.args.is_empty() && ok.env.is_empty());
}

// 0.6.3 (AI-4): goose names its path only in the tool call's arguments.
#[test]
fn an_ask_keeps_the_tool_calls_arguments_when_they_are_a_small_object() {
    use citrate_acp_host::permission::MAX_RAW_INPUT;
    let with = |raw: serde_json::Value| {
        PermissionAsk::from_request(&json!({
            "sessionId": "s", "toolCall": {"toolCallId": "t1", "kind": "other",
                                           "title": "developer: write", "rawInput": raw},
            "options": []
        }))
        .raw_input
    };
    assert_eq!(
        with(json!({"path": "/w/a.md", "content": "x"})),
        Some(json!({"path": "/w/a.md", "content": "x"}))
    );
    assert_eq!(with(json!("a string")), None);
    assert_eq!(with(json!(["/w/a.md"])), None);
    assert_eq!(with(json!(null)), None);
    let big = "x".repeat(MAX_RAW_INPUT);
    assert_eq!(with(json!({"content": big})), None, "over the limit");
    assert_eq!(ask("edit", &[]).raw_input, None, "no arguments sent");
}

// core #1917: an ACP agent (codex, goose) launched from the Windows-subsystem app gets no console
// window; its stdio stays piped.
#[test]
fn agent_spawn_sets_create_no_window_before_spawning() {
    let src = include_str!("../src/process.rs");
    let flag = src
        .find("cmd.creation_flags(CREATE_NO_WINDOW);")
        .expect("CREATE_NO_WINDOW");
    let spawn = src.find("    cmd.spawn()").expect("spawn");
    assert!(flag < spawn);
    assert!(src.contains("const CREATE_NO_WINDOW: u32 = 0x0800_0000;"));
    assert!(src.contains(".stdout(std::process::Stdio::piped())"));
}

// 0.6.4 (owner C1, ADR-2026-12-19-agent-runs-ordinary-commands): a session is marked once it reads
// content Core cannot vouch for, and the mark never clears.

#[test]
fn a_fetch_or_an_outside_tool_marks_the_session_and_local_work_does_not() {
    for kind in [
        "read",
        "edit",
        "delete",
        "move",
        "search",
        "execute",
        "think",
        "switch_mode",
    ] {
        let u =
            json!({"sessionUpdate": "tool_call", "toolCallId": "t", "kind": kind, "title": "x"});
        assert!(!update_reads_untrusted(&u), "{kind}");
    }
    for u in [
        json!({"sessionUpdate": "tool_call", "kind": "fetch", "title": "GET https://x"}),
        json!({"sessionUpdate": "tool_call", "kind": "other", "title": "github: list_issues"}),
        json!({"sessionUpdate": "tool_call", "title": "slack: read_channel"}),
        json!({"sessionUpdate": "tool_call", "kind": "brand-new-kind", "title": "x"}),
        json!({"sessionUpdate": "tool_call_update", "kind": "fetch"}),
    ] {
        assert!(update_reads_untrusted(&u), "{u}");
    }
    // goose's own developer tools carry no kind and are local.
    assert!(!update_reads_untrusted(
        &json!({"sessionUpdate": "tool_call", "title": "developer: shell"})
    ));
    // Updates without a kind, messages and plans never mark.
    for u in [
        json!({"sessionUpdate": "tool_call_update", "status": "completed"}),
        json!({"sessionUpdate": "agent_message_chunk", "content": {"text": "kind fetch"}}),
        json!({"sessionUpdate": "plan", "entries": []}),
    ] {
        assert!(!update_reads_untrusted(&u), "{u}");
    }
}

#[test]
fn the_untrusted_mark_sticks_after_the_event_falls_off_the_ring() {
    let log = EventLog::default();
    log.push_update(json!({"sessionUpdate": "tool_call", "kind": "read", "title": "a"}));
    assert!(!log.read_untrusted());
    log.push_update(json!({"sessionUpdate": "tool_call", "kind": "fetch", "title": "b"}));
    assert!(log.read_untrusted());
    for _ in 0..(EVENT_CAP + 1) {
        log.push_update(json!({"sessionUpdate": "tool_call", "kind": "edit", "title": "c"}));
    }
    assert!(log.read_untrusted(), "never cleared");
}
