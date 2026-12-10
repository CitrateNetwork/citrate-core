//! L1-WP09 tests: chat over ACP. The picker rows and the run gate come from the real
//! `release/agents.lock.json`; the session registry is the real one.

use super::*;

const LOCK: &str = rt::AGENTS_LOCK_JSON;

#[test]
fn the_picker_lists_every_lock_row_from_core_not_from_constants() {
    let rows = runtimes_from_lock(LOCK, Ok(())).unwrap();
    let lock: Value = serde_json::from_str(LOCK).unwrap();
    let ids: Vec<&str> = lock["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ids);
    for r in &rows {
        assert!(!r.label.is_empty() && !r.version.is_empty(), "{r:?}");
        assert_eq!(
            r.runnable,
            r.reason.is_none(),
            "{r:?}: a reason exactly when it cannot run"
        );
    }
}

#[test]
fn only_the_bundled_hermes_runs_and_every_other_agent_says_why_not() {
    let rows = runtimes_from_lock(LOCK, Ok(())).unwrap();
    for r in &rows {
        if r.id == HERMES {
            assert!(r.runnable, "Hermes runs from the bundle: {r:?}");
            assert_eq!(r.delivery, "bundled");
            assert_eq!(r.acp, "supported");
        } else {
            assert!(!r.runnable, "{}: nothing else runs in this build", r.id);
            let why = r.reason.as_deref().unwrap();
            assert!(
                why.contains("not installable in this build"),
                "{}: {why}",
                r.id
            );
        }
    }
    assert!(check_runnable(LOCK, HERMES, Ok(())).is_ok());
    assert!(check_runnable(LOCK, "codex", Ok(()))
        .unwrap_err()
        .contains("not installable"));
    assert!(check_runnable(LOCK, "nope", Ok(()))
        .unwrap_err()
        .contains("not an agent this build knows"));
}

#[test]
fn hermes_does_not_run_when_its_bundled_binary_is_missing() {
    let rows = runtimes_from_lock(LOCK, Err("hermes not found next to the app".into())).unwrap();
    let h = rows.iter().find(|r| r.id == HERMES).unwrap();
    assert!(!h.runnable);
    assert!(
        h.reason
            .as_deref()
            .unwrap()
            .contains("bundled binary is missing"),
        "{h:?}"
    );
    assert!(check_runnable(LOCK, HERMES, Err("gone".into())).is_err());
}

#[test]
fn hermes_does_not_run_from_a_lock_that_says_it_does_not_speak_acp() {
    let mut lock: Value = serde_json::from_str(LOCK).unwrap();
    for a in lock["agents"].as_array_mut().unwrap() {
        if a["id"] == HERMES {
            a["acp"] = json!("pending");
        }
    }
    let e = check_runnable(&lock.to_string(), HERMES, Ok(())).unwrap_err();
    assert!(e.contains("does not speak ACP"), "{e}");
}

#[test]
fn a_prompt_is_one_bounded_text_block() {
    let b = prompt_blocks("what is the node height?").unwrap();
    assert_eq!(
        b,
        vec![json!({"type": "text", "text": "what is the node height?"})]
    );
    assert!(prompt_blocks("  \n").unwrap_err().contains("empty"));
    let big = "x".repeat(MAX_PROMPT_TEXT_BYTES + 1);
    assert!(prompt_blocks(&big).unwrap_err().contains("larger than"));
    assert!(prompt_blocks(&"x".repeat(MAX_PROMPT_TEXT_BYTES)).is_ok());
}

#[test]
fn an_events_read_waits_at_most_the_bound() {
    assert_eq!(clamp_wait(0), Duration::ZERO);
    assert_eq!(clamp_wait(1_500), Duration::from_millis(1_500));
    assert_eq!(
        clamp_wait(u64::MAX),
        Duration::from_millis(MAX_EVENTS_WAIT_MS)
    );
}

#[test]
fn only_sessions_this_module_opened_are_reachable_and_closing_forgets_them() {
    let key = "hermes:acp-chat-test-session-1";
    assert!(opened_session(key)
        .unwrap_err()
        .contains("no such agent session"));
    remember_for_test(
        key,
        Opened {
            route_label: "ag:hermes:00000000000000aa".into(),
            cloud: true,
        },
    );
    assert!(opened_session(key).unwrap().cloud);
    assert!(forget(key, None).is_some());
    assert!(opened_session(key).is_err());
    assert!(forget(key, None).is_none(), "forgetting twice is harmless");
}

#[test]
fn route_labels_are_agent_routes_so_sign_out_revokes_them_too() {
    let id = AgentId::parse(HERMES).unwrap();
    let a = new_route_label().unwrap();
    let b = new_route_label().unwrap();
    assert!(a.starts_with(&agent_auth::agent_route_prefix(&id)), "{a}");
    assert_ne!(a, b, "one route per session");
}

#[test]
fn a_session_without_a_workspace_says_where_it_works_and_why() {
    let home = std::path::Path::new("/data/agents/hermes/home");
    let (path, branch, why) = work_of(None, home);
    assert_eq!(path, home.display().to_string());
    assert!(branch.is_none());
    assert!(why.unwrap().contains("no granted workspace"));
    let wt = WorkDir::Worktree(citrate_acp_host::worktree::Worktree {
        repo_root: "/w".into(),
        path: "/w/.citrate/worktrees/s1".into(),
        branch: "agent/hermes/s1".into(),
        base_rev: "abc".into(),
    });
    let (path, branch, why) = work_of(Some(&wt), home);
    assert_eq!(path, "/w/.citrate/worktrees/s1");
    assert_eq!(branch.as_deref(), Some("agent/hermes/s1"));
    assert!(why.is_none());
}

#[test]
fn a_failed_start_names_the_reason_and_a_bounded_redacted_tail() {
    let f = citrate_acp_host::StartFailure {
        reason: "initialize failed: CITRATE_ROUTE_MODEL is required for --acp".into(),
        initialize: None,
        auth_required: false,
        stderr_tail: "y".repeat(5_000),
    };
    let d = describe_failure(&f);
    assert!(d.starts_with("initialize failed"));
    assert!(
        d.len() < 5_000 && d.ends_with(&"y".repeat(600)),
        "bounded tail"
    );
}

// --- REVIEWER-T on #1636 (review 6271742367), non-blocking notes done in #1642. ---

/// The six commands the webview can reach, by name.
const COMMANDS: [&str; 6] = [
    "agent_runtimes_list",
    "agent_session_new",
    "agent_session_prompt",
    "agent_session_cancel",
    "agent_session_events",
    "agent_session_close",
];

/// Whether `stmt` is exactly `acp_chat_on()?;`.
fn is_flag_check(stmt: &syn::Stmt) -> bool {
    let syn::Stmt::Expr(syn::Expr::Try(t), Some(_)) = stmt else {
        return false;
    };
    let syn::Expr::Call(c) = &*t.expr else {
        return false;
    };
    let syn::Expr::Path(p) = &*c.func else {
        return false;
    };
    c.args.is_empty() && p.qself.is_none() && p.path.is_ident("acp_chat_on")
}

#[test]
fn every_acp_command_checks_the_flag_before_anything_else() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lanes/l1/acp_chat.rs");
    let src = std::fs::read_to_string(path).expect("read acp_chat.rs");
    let file = syn::parse_file(&src).expect("acp_chat.rs parses");
    let mut seen: Vec<String> = Vec::new();
    for item in &file.items {
        let syn::Item::Fn(f) = item else { continue };
        let is_command = f.attrs.iter().any(|a| {
            let segs: Vec<String> = a
                .path()
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect();
            segs == ["tauri", "command"]
        });
        if !is_command {
            continue;
        }
        let name = f.sig.ident.to_string();
        let first = f.block.stmts.first();
        assert!(
            first.is_some_and(is_flag_check),
            "{name}: the first statement must be `acp_chat_on()?;`, so the webview cannot reach \
             it while ACP_CHAT is off"
        );
        seen.push(name);
    }
    seen.sort();
    let mut want: Vec<String> = COMMANDS.iter().map(|c| c.to_string()).collect();
    want.sort();
    assert_eq!(seen, want, "every registered ACP command is checked");
}

#[test]
fn with_acp_chat_off_the_commands_refuse_and_say_why() {
    // A session key this module opened, so only the flag can refuse it.
    let key = "hermes:flag-off-probe";
    remember_for_test(
        key,
        Opened {
            route_label: "ag:hermes:0000000000000000".into(),
            cloud: false,
        },
    );
    let cancel = tauri::async_runtime::block_on(agent_session_cancel(key.into()));
    let events = tauri::async_runtime::block_on(agent_session_events(key.into(), 0, 0));
    forget(key, None);
    for (what, r) in [("cancel", cancel.err()), ("events", events.err())] {
        let why = r.unwrap_or_else(|| panic!("{what}: refused while ACP_CHAT is off"));
        assert!(why.contains("ACP_CHAT"), "{what}: {why}");
    }
}

#[test]
fn a_route_ends_at_once_when_the_session_is_gone_before_its_exit_hook() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let ended = Arc::new(AtomicUsize::new(0));
    let e = ended.clone();
    let r = end_with_agent(
        None::<fn(Box<dyn FnOnce() + Send>)>,
        Box::new(move || {
            e.fetch_add(1, SeqCst);
        }),
    );
    assert_eq!(
        ended.load(SeqCst),
        1,
        "the route is revoked now, not at close"
    );
    let why = r.expect_err("the start is refused: the agent is already gone");
    assert!(why.contains("stopped while starting"), "{why}");
}

#[test]
fn a_route_ends_when_the_agent_exits_and_not_before() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    type Hook = Box<dyn FnOnce() + Send>;
    let ended = Arc::new(AtomicUsize::new(0));
    let e = ended.clone();
    let held: Arc<Mutex<Option<Hook>>> = Arc::new(Mutex::new(None));
    let h = held.clone();
    end_with_agent(
        Some(move |f: Hook| {
            *h.lock().unwrap() = Some(f);
        }),
        Box::new(move || {
            e.fetch_add(1, SeqCst);
        }),
    )
    .expect("a live session keeps its route");
    assert_eq!(ended.load(SeqCst), 0, "live: the route stays");
    let hook = held
        .lock()
        .unwrap()
        .take()
        .expect("the hook was registered");
    hook();
    assert_eq!(ended.load(SeqCst), 1, "exited: the route is revoked once");
}

#[test]
fn the_chat_gate_opens_only_when_the_flag_is_on() {
    assert_eq!(chat_gate(true), Ok(()));
    let why = chat_gate(false).expect_err("off refuses");
    assert!(why.contains("ACP_CHAT"), "{why}");
    assert_eq!(
        acp_chat_on(),
        chat_gate(ACP_CHAT),
        "the commands read the const"
    );
}
