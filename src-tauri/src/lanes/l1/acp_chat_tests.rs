//! L1-WP09 tests: chat over ACP. The picker rows and the run gate come from the real
//! `release/agents.lock.json`; the session registry is the real one.

use super::*;

const LOCK: &str = rt::AGENTS_LOCK_JSON;

#[test]
fn the_picker_lists_every_lock_row_from_core_not_from_constants() {
    let rows = runtimes_from_lock(LOCK, &|_| Ok(())).unwrap();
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

// The name predates the launch table (Rule 2 keeps it): every bundled row runs, Hermes among them.
#[test]
fn only_the_bundled_hermes_runs_and_every_other_agent_says_why_not() {
    let rows = runtimes_from_lock(LOCK, &|_| Ok(())).unwrap();
    for r in &rows {
        if r.delivery == "bundled" {
            assert!(
                bundled_launch(&r.id).is_some(),
                "{}: a bundled row has a launch",
                r.id
            );
            if std::env::consts::OS != "windows" || bundled_launch(&r.id).unwrap().windows {
                assert!(r.runnable, "{} runs from the bundle: {r:?}", r.id);
            }
            continue;
        }
        assert!(!r.runnable, "{}: nothing else runs in this build", r.id);
        let why = r.reason.as_deref().unwrap();
        assert!(
            why.contains("not installable in this build"),
            "{}: {why}",
            r.id
        );
    }
    let h = rows.iter().find(|r| r.id == HERMES).unwrap();
    assert!(
        h.runnable && h.delivery == "bundled" && h.acp == "supported",
        "{h:?}"
    );
    assert!(check_runnable(LOCK, HERMES, &|_| Ok(())).is_ok());
    assert!(check_runnable(LOCK, "gemini", &|_| Ok(()))
        .unwrap_err()
        .contains("not installable"));
    assert!(check_runnable(LOCK, "nope", &|_| Ok(()))
        .unwrap_err()
        .contains("not an agent this build knows"));
}

#[test]
fn hermes_does_not_run_when_its_bundled_binary_is_missing() {
    let rows =
        runtimes_from_lock(LOCK, &|_| Err("hermes not found next to the app".into())).unwrap();
    let h = rows.iter().find(|r| r.id == HERMES).unwrap();
    assert!(!h.runnable);
    assert!(
        h.reason
            .as_deref()
            .unwrap()
            .contains("bundled binary is missing"),
        "{h:?}"
    );
    assert!(check_runnable(LOCK, HERMES, &|_| Err("gone".into())).is_err());
}

#[test]
fn hermes_does_not_run_from_a_lock_that_says_it_does_not_speak_acp() {
    let mut lock: Value = serde_json::from_str(LOCK).unwrap();
    for a in lock["agents"].as_array_mut().unwrap() {
        if a["id"] == HERMES {
            a["acp"] = json!("pending");
        }
    }
    let e = check_runnable(&lock.to_string(), HERMES, &|_| Ok(())).unwrap_err();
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
    let a = new_route_label(HERMES).unwrap();
    let b = new_route_label(HERMES).unwrap();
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
const COMMANDS: [&str; 8] = [
    "agent_runtimes_list",
    "agent_session_list",
    "agent_session_new",
    "agent_session_prompt",
    "agent_session_cancel",
    "agent_session_events",
    "agent_session_close",
    "agent_session_tool_result",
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
    if !ACP_CHAT {
        for (what, r) in [("cancel", cancel.err()), ("events", events.err())] {
            let why = r.unwrap_or_else(|| panic!("{what}: refused while ACP_CHAT is off"));
            assert!(why.contains("ACP_CHAT"), "{what}: {why}");
        }
        return;
    }
    // ACP-061: on in 0.6.1. The flag no longer refuses; the session itself answers (it has no
    // live agent: cancel is a no-op, events say it ended).
    assert_eq!(cancel, Ok(()));
    let why = events.expect_err("no live agent behind the key");
    assert!(
        why.contains("has ended") && !why.contains("ACP_CHAT"),
        "{why}"
    );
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

// --- ACP-061 (A61-2): the bundled launch table. ---

/// The lock with goose and Codex delivered in Core's bundle, as A61-1a writes them: goose runs the
/// native `goose-acp` (no ACP argument), Codex the codex-acp entry on Node.
fn lock_with_bundled_externals() -> String {
    let mut v: Value = serde_json::from_str(LOCK).unwrap();
    for a in v["agents"].as_array_mut().unwrap() {
        match a["id"].as_str().unwrap() {
            "goose" => {
                a["delivery"] = json!("bundled");
                a["launch"]["cmd"] = json!("goose-acp");
                a["launch"]["args"] = json!([]);
            }
            "codex" => a["delivery"] = json!("bundled"),
            _ => {}
        }
    }
    v.to_string()
}

#[test]
fn every_launch_table_row_has_a_lock_row_with_its_wire() {
    let lock: Value = serde_json::from_str(LOCK).unwrap();
    for b in BUNDLED {
        let row = lock["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == b.id)
            .unwrap_or_else(|| panic!("{}: no lock row", b.id));
        assert_eq!(row["wire"].as_str(), Some(b.wire), "{}", b.id);
        assert!(
            AgentId::parse(b.id).is_ok(),
            "{}: an agent id Core knows",
            b.id
        );
    }
    assert_eq!(bundled_launch("goose").unwrap().wire, "chat");
    assert_eq!(bundled_launch("codex").unwrap().wire, "responses");
    assert_eq!(bundled_launch(HERMES).unwrap().args, &["--acp"]);
    assert!(bundled_launch("gemini").is_none());
}

#[test]
fn goose_and_codex_run_from_the_bundle_on_macos_and_linux_when_the_lock_bundles_them() {
    let lock = lock_with_bundled_externals();
    let rows = runtimes_from_lock_on(&lock, false, &|_| Ok(())).unwrap();
    for id in [HERMES, "goose", "codex"] {
        let r = rows.iter().find(|r| r.id == id).unwrap();
        assert!(r.runnable, "{r:?}");
    }
    for id in ["claude", "gemini", "grok", "muse"] {
        let r = rows.iter().find(|r| r.id == id).unwrap();
        assert!(!r.runnable, "{id} is not bundled");
    }
    assert!(check_runnable_on(&lock, "goose", false, &|_| Ok(())).is_ok());
    assert!(check_runnable_on(&lock, "codex", false, &|_| Ok(())).is_ok());
}

#[test]
fn on_windows_only_hermes_runs_and_the_others_name_the_sandbox() {
    let lock = lock_with_bundled_externals();
    let rows = runtimes_from_lock_on(&lock, true, &|_| Ok(())).unwrap();
    assert!(rows.iter().find(|r| r.id == HERMES).unwrap().runnable);
    for id in ["goose", "codex"] {
        let r = rows.iter().find(|r| r.id == id).unwrap();
        assert!(!r.runnable, "{id} does not run on Windows");
        let why = r.reason.as_deref().unwrap();
        assert!(
            why.contains("not on Windows yet") && why.contains("L2-WP09"),
            "{why}"
        );
        let e = check_runnable_on(&lock, id, true, &|_| Ok(())).unwrap_err();
        assert!(e.contains("L2-WP09"), "{e}");
    }
}

#[test]
fn a_bundled_agent_whose_files_are_missing_says_so() {
    let lock = lock_with_bundled_externals();
    let found = |b: &BundledLaunch| -> Result<(), String> {
        if b.id == "codex" {
            Err("bundled sidecar 'codex' not found".into())
        } else {
            Ok(())
        }
    };
    let rows = runtimes_from_lock_on(&lock, false, &found).unwrap();
    let c = rows.iter().find(|r| r.id == "codex").unwrap();
    assert!(!c.runnable);
    assert!(
        c.reason
            .as_deref()
            .unwrap()
            .contains("bundled binary is missing"),
        "{c:?}"
    );
    assert!(rows.iter().find(|r| r.id == "goose").unwrap().runnable);
}

#[test]
fn a_lock_row_that_disagrees_with_the_launch_table_is_refused() {
    for (id, field, value, why) in [
        ("goose", "wire", json!("responses"), "wire"),
        ("codex", "wire", json!("chat"), "wire"),
        ("codex", "runtime", json!("native"), "runtime"),
        (HERMES, "args", json!([]), "args"),
        ("goose", "args", json!(["acp"]), "args"),
    ] {
        let mut v: Value = serde_json::from_str(&lock_with_bundled_externals()).unwrap();
        for a in v["agents"].as_array_mut().unwrap() {
            if a["id"] == id {
                if field == "args" {
                    a["launch"]["args"] = value.clone();
                } else {
                    a[field] = value.clone();
                }
            }
        }
        let e = check_runnable_on(&v.to_string(), id, false, &|_| Ok(())).unwrap_err();
        assert!(
            e.contains("disagree") && e.contains(why),
            "{id} {field}: {e}"
        );
    }
}

#[test]
fn route_labels_are_per_agent_so_each_agents_sign_out_revokes_its_own() {
    for id in [HERMES, "goose", "codex"] {
        let a = AgentId::parse(id).unwrap();
        let l = new_route_label(id).unwrap();
        assert!(l.starts_with(&agent_auth::agent_route_prefix(&a)), "{l}");
    }
    assert!(new_route_label("Not An Id").is_err());
}

#[test]
fn the_shipped_lock_runs_hermes_goose_and_codex_on_macos_and_linux_and_only_hermes_on_windows() {
    let unix = runtimes_from_lock_on(LOCK, false, &|_| Ok(())).unwrap();
    let win = runtimes_from_lock_on(LOCK, true, &|_| Ok(())).unwrap();
    for id in [HERMES, "goose", "codex"] {
        assert!(
            unix.iter().find(|r| r.id == id).unwrap().runnable,
            "{id} on macOS/Linux"
        );
        assert_eq!(
            win.iter().find(|r| r.id == id).unwrap().runnable,
            id == HERMES,
            "{id} on Windows"
        );
    }
}

// --- ACP-061 (A61-3a): Hermes over ACP by default only once parity is proven. ---

#[test]
fn hermes_runs_over_acp_by_default_only_once_parity_is_proven_and_others_only_when_picked() {
    assert!(!acp_by_default(HERMES, false));
    assert!(acp_by_default(HERMES, true));
    for id in ["goose", "codex", "claude", "nope"] {
        assert!(
            !acp_by_default(id, true),
            "{id} runs over ACP only when picked"
        );
    }
    let rows = runtimes_from_lock(LOCK, &|_| Ok(())).unwrap();
    for r in &rows {
        assert_eq!(
            r.acp_default,
            r.id == HERMES && HERMES_ACP_PARITY,
            "{}: ACP by default only for Hermes, and only with parity",
            r.id
        );
    }
    let v = serde_json::to_value(&rows[0]).unwrap();
    assert!(
        v.get("acpDefault").is_some(),
        "the webview reads acpDefault: {v}"
    );
}

// --- ACP-061 (A61-3b): the chat's tools for Hermes over ACP. ---

#[test]
fn only_hermes_takes_the_chats_tools_and_an_empty_list_is_none() {
    let tools = json!([{
        "type": "function",
        "function": {"name": "journal_read", "description": "read", "parameters": {"type": "object", "properties": {}}},
        "annotations": {"effect": "none", "trust": "trusted"},
    }]);
    let t = chat_tools_for(HERMES, Some(&tools), true).unwrap().unwrap();
    assert_eq!(t[0].name, "journal_read");
    for id in ["goose", "codex"] {
        let e = chat_tools_for(id, Some(&tools), true).unwrap_err();
        assert!(e.contains("Hermes only"), "{e}");
        assert!(
            chat_tools_for(id, None, true).unwrap().is_none(),
            "{id} without tools starts"
        );
    }
    assert!(chat_tools_for(HERMES, None, true).unwrap().is_none());
    assert!(chat_tools_for(HERMES, Some(&json!([])), true)
        .unwrap()
        .is_none());
    assert!(chat_tools_for(HERMES, Some(&Value::Null), true)
        .unwrap()
        .is_none());
    let unannotated =
        json!([{"type": "function", "function": {"name": "x", "parameters": {"type": "object"}}}]);
    assert!(chat_tools_for(HERMES, Some(&unannotated), true).is_err());
}

// --- ACP-061 hardening (REVIEWER-E on #1720): Core refuses Hermes over ACP, and every chat tool
// registration, while HERMES_ACP_PARITY is off. ---

#[test]
fn hermes_over_acp_and_chat_tools_are_refused_in_rust_until_parity() {
    let tools = json!([{
        "type": "function",
        "function": {"name": "journal_read", "description": "read", "parameters": {"type": "object", "properties": {}}},
        "annotations": {"effect": "none", "trust": "trusted"},
    }]);
    // Hermes: refused without parity, allowed with it. goose and Codex are unaffected.
    let e = hermes_acp_gate(HERMES, false).unwrap_err();
    assert!(e.contains("HERMES_ACP_PARITY"), "{e}");
    assert_eq!(hermes_acp_gate(HERMES, true), Ok(()));
    for id in ["goose", "codex"] {
        assert_eq!(hermes_acp_gate(id, false), Ok(()), "{id}");
    }
    // A tool list: refused without parity even for Hermes; nothing to refuse when there is none.
    let e = chat_tools_for(HERMES, Some(&tools), false).unwrap_err();
    assert!(e.contains("HERMES_ACP_PARITY"), "{e}");
    assert!(chat_tools_for(HERMES, Some(&tools), true)
        .unwrap()
        .is_some());
    assert!(chat_tools_for(HERMES, None, false).unwrap().is_none());
    assert!(chat_tools_for("goose", None, false).unwrap().is_none());
    assert!(chat_tools_gate(false).is_err());
    assert_eq!(chat_tools_gate(true), Ok(()));
}

/// The gates are wired where a webview invoke lands: `open_agent` (behind `agent_session_new`)
/// checks Hermes first and passes the build's parity to `chat_tools_for`, and the gateway checks
/// again before it registers any `chat__*` tool.
#[test]
fn the_parity_gates_are_wired_into_the_session_start_and_the_gateway_registration() {
    let src = include_str!("acp_chat.rs");
    let open = src
        .split("fn open_agent<")
        .nth(1)
        .and_then(|s| s.split("\n}\n").next())
        .expect("open_agent");
    let gate = open
        .find("hermes_acp_gate(id, HERMES_ACP_PARITY)?;")
        .expect("open_agent refuses Hermes without parity");
    let launch = open
        .find("bundled_launch(id)")
        .expect("open_agent launches");
    assert!(gate < launch, "the Hermes gate runs before anything else");
    assert!(open.contains("chat_tools_for(id, tools, HERMES_ACP_PARITY)?"));
    let gw = include_str!("gateway_sessions.rs");
    let reg = gw
        .split("fn register_chat_tools(")
        .nth(1)
        .and_then(|s| s.split("\n}\n").next())
        .expect("register_chat_tools");
    assert!(
        reg.contains("chat_tools_gate(super::acp_chat::HERMES_ACP_PARITY)?;"),
        "the gateway registers no chat tool without parity"
    );
    let at = reg.find("chat_tools_gate").unwrap();
    assert!(
        at < reg.find(".register(").expect("registers"),
        "checked before registering"
    );
}

#[test]
fn the_switcher_rows_name_each_live_session_and_its_agent() {
    let rows = live_session_rows(vec!["codex:acp-2".into(), "goose:acp-1:x".into()]);
    assert_eq!(
        rows,
        vec![
            LiveSession {
                session_id: "codex:acp-2".into(),
                runtime_id: "codex".into()
            },
            LiveSession {
                session_id: "goose:acp-1:x".into(),
                runtime_id: "goose".into()
            },
        ]
    );
    // No host yet (a test process): no live session, and no panic.
    assert!(crate::hermes::agent_runtime::live_session_keys()
        .iter()
        .all(|k| k.contains(':')));
}

// ---------------------------------------------------------------------------------------------
// 0.6.3 (HERMES-CODEX): Hermes's `codex_task`. The folder a task works in must be one the member
// granted; it must be named by its real path. Folder validation does not launch Codex.

mod codex_task {
    use super::*;
    use crate::agent_grants::{Access, Grant, GrantKind, GrantState};

    const T0: u64 = 1_800_000_000;

    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Dir {
            let p = std::env::temp_dir().join(format!(
                "core-codex-task-{tag}-{}-{}",
                std::process::id(),
                rand::random::<u32>()
            ));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(p.join("repo/src")).unwrap();
            Dir(p.canonicalize().unwrap())
        }
        fn repo(&self) -> PathBuf {
            self.0.join("repo")
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn grant(root: &std::path::Path, access: Access) -> Grant {
        Grant {
            id: format!("g-{}", rand::random::<u32>()),
            kind: GrantKind::Folder,
            root: root.display().to_string(),
            access,
            scope: "subtree".into(),
            granted_at: T0,
            expires_at: None,
            granted_by: "member".into(),
            reason: "Granted in Settings".into(),
            revoked_at: None,
        }
    }

    fn state(grants: Vec<Grant>) -> GrantState {
        GrantState {
            grants,
            ..GrantState::default()
        }
    }

    #[test]
    fn a_folder_the_member_never_granted_is_refused() {
        let d = Dir::new("ungranted");
        let e = task_folder(
            &state(vec![]),
            &d.repo().display().to_string(),
            false,
            T0 + 1,
        )
        .unwrap_err();
        assert!(
            e.contains("not inside a folder you granted for reading"),
            "{e}"
        );
    }

    #[test]
    fn a_read_grant_allows_a_read_only_task_in_the_folder_and_below_it() {
        let d = Dir::new("read");
        let st = state(vec![grant(&d.repo(), Access::Read)]);
        for p in [d.repo(), d.repo().join("src")] {
            let got = task_folder(&st, &p.display().to_string(), false, T0 + 1).unwrap();
            assert_eq!(got, p.canonicalize().unwrap());
        }
        // The folder above the grant is not covered.
        let e = task_folder(&st, &d.0.display().to_string(), false, T0 + 1).unwrap_err();
        assert!(e.contains("granted for reading"), "{e}");
    }

    #[test]
    fn a_writing_task_needs_the_write_grant_too() {
        let d = Dir::new("write");
        let st = state(vec![grant(&d.repo(), Access::Read)]);
        let e = task_folder(&st, &d.repo().display().to_string(), true, T0 + 1).unwrap_err();
        assert!(e.contains("granted for writing"), "{e}");
        let st = state(vec![
            grant(&d.repo(), Access::Read),
            grant(&d.repo(), Access::Write),
        ]);
        assert!(task_folder(&st, &d.repo().display().to_string(), true, T0 + 1).is_ok());
    }

    #[test]
    fn revoked_expired_future_and_full_access_grants_do_not_count() {
        let d = Dir::new("dead");
        let p = d.repo().display().to_string();
        let mut revoked = grant(&d.repo(), Access::Read);
        revoked.revoked_at = Some(T0 + 1);
        let mut expired = grant(&d.repo(), Access::Read);
        expired.expires_at = Some(T0 + 5);
        let mut later = grant(&d.repo(), Access::Read);
        later.granted_at = T0 + 100;
        let mut full = grant(&d.0, Access::Read);
        full.kind = GrantKind::FullAccess;
        for (what, g) in [
            ("revoked", revoked),
            ("expired", expired),
            ("not yet", later),
            ("full access", full),
        ] {
            assert!(
                task_folder(&state(vec![g]), &p, false, T0 + 10).is_err(),
                "{what}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn drive_paths_match_the_canonical_grant_and_recheck_without_admitting_aliases() {
        let d = Dir::new("drive path");
        let repo = d.repo();
        let st = state(vec![grant(&repo, Access::Read)]);
        let plain = repo.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
        let src = repo.join("src");
        for input in [
            format!(r"{plain}\src"),
            format!("{}/src/", plain.replace('\\', "/")),
            src.display().to_string(),
        ] {
            let resolved = task_folder(&st, &input, false, T0 + 1).unwrap();
            assert_eq!(resolved, src);
            assert!(task_folder(&st, &input, true, T0 + 1).is_err());
        }
        for input in [
            format!(r"{plain}\src\.."),
            format!(r"{plain}\.\src"),
            format!(r"{plain}\\src"),
            format!(r"{plain}other"),
        ] {
            assert!(task_folder(&st, &input, false, T0 + 1).is_err(), "{input}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_relative_or_missing_path_is_refused_and_a_link_is_judged_where_it_leads() {
        let d = Dir::new("paths");
        let st = state(vec![grant(&d.repo(), Access::Read)]);
        for p in ["", "repo", "./repo"] {
            let e = task_folder(&st, p, false, T0 + 1).unwrap_err();
            assert!(e.contains("not an absolute folder path"), "{p:?}: {e}");
        }
        let gone = d.0.join("gone").display().to_string();
        assert!(task_folder(&st, &gone, false, T0 + 1)
            .unwrap_err()
            .contains("cannot be opened"));
        // A link inside the grant that leads outside it is refused (the link is followed first).
        let outside = d.0.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let link = d.repo().join("escape");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let e = task_folder(&st, &link.display().to_string(), false, T0 + 1).unwrap_err();
        assert!(
            e.contains("granted for reading") || e.contains("real path"),
            "{e}"
        );
    }

    #[test]
    fn a_closed_session_is_no_longer_read_only() {
        let key = format!("codex:ro-{}", rand::random::<u32>());
        read_only_sessions().insert(key.clone());
        assert!(is_read_only_session(&key));
        forget(&key, None);
        assert!(!is_read_only_session(&key));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_the_folders_real_path_is_refused_so_the_card_names_where_codex_runs() {
        let d = Dir::new("canon");
        let st = state(vec![grant(&d.repo(), Access::Read)]);
        let real = d.repo().display().to_string();
        assert!(task_folder(&st, &real, false, T0 + 1).is_ok());
        assert!(
            task_folder(&st, &format!("{real}/"), false, T0 + 1).is_ok(),
            "a trailing / is the same folder"
        );
        for p in [
            format!("{real}/src/.."),
            format!("{real}//src"),
            format!("{real}/./src"),
        ] {
            let e = task_folder(&st, &p, false, T0 + 1).unwrap_err();
            assert!(e.contains("not the folder's real path"), "{p}: {e}");
        }
        // A link that stays inside the grant is refused too: the card would name the link.
        let link = d.repo().join("alias");
        std::os::unix::fs::symlink(d.repo().join("src"), &link).unwrap();
        let e = task_folder(&st, &link.display().to_string(), false, T0 + 1).unwrap_err();
        assert!(e.contains("not the folder's real path"), "{e}");
    }

    // Behaviour (replaces a source-order check): an ungranted folder is refused by the grant check
    // itself, before the launch table, a route or an agent is touched. In a mock app Codex's
    // bundled files are absent, so any later step would answer with a different error.
    #[cfg(unix)]
    #[test]
    fn open_agent_refuses_an_ungranted_folder_before_anything_starts() {
        let d = Dir::new("open");
        let app = tauri::test::mock_app();
        let before = crate::hermes::agent_runtime::live_session_keys();
        let place = Placement {
            folder: Some(d.repo().display().to_string()),
            read_only: true,
        };
        let e = open_agent(app.handle(), "codex", "x", false, false, None, &place).unwrap_err();
        assert!(
            e.contains("not inside a folder you granted for reading"),
            "{e}"
        );
        assert_eq!(
            crate::hermes::agent_runtime::live_session_keys(),
            before,
            "nothing started"
        );
        // Without a folder the same call goes on to the launch checks (and fails there instead).
        let e = open_agent(
            app.handle(),
            "codex",
            "x",
            false,
            false,
            None,
            &Placement::default(),
        )
        .unwrap_err();
        assert!(!e.contains("granted"), "{e}");
    }

    // 0.6.3 (#1872 follow-up): a writing task takes its write access from the signed profile.

    use crate::lanes::l2::runtime_profile::{default_terms, ProfileRead, ProfileVersion};

    fn signed(rt: &str, roots: &[String]) -> ProfileRead {
        let terms = default_terms(rt, roots);
        ProfileRead::Signed(Box::new(ProfileVersion {
            version: 1,
            terms_hash: "0x".to_string() + &"a".repeat(64),
            terms,
            signed_at_ms: T0 * 1000,
            signed_by: "local-member".into(),
            device_id: "unknown-device".into(),
            supersedes: None,
            revoked_at_ms: None,
            pending: false,
        }))
    }

    #[test]
    fn a_writing_task_without_a_signed_profile_is_refused_and_read_only_is_not() {
        let d = Dir::new("noprofile");
        for read in [
            ProfileRead::None,
            ProfileRead::Unreadable("sealed file edited".into()),
        ] {
            let e = task_profile_check(&read, "codex", &d.repo(), false, true).unwrap_err();
            assert!(e.contains("read-only task"), "{e}");
            assert!(task_profile_check(&read, "codex", &d.repo(), true, false).is_ok());
        }
        // "Ask each time" lets nothing run without asking: no write access from it.
        let mut ask = signed("codex", &[]);
        if let ProfileRead::Signed(v) = &mut ask {
            v.terms.mode = crate::lanes::l2::runtime_profile::ProfileMode::AskEachTime;
        }
        assert!(task_profile_check(&ask, "codex", &d.repo(), false, true).is_err());
        // A revoked version is no write access either.
        let mut revoked = signed("codex", &[]);
        if let ProfileRead::Signed(v) = &mut revoked {
            v.revoked_at_ms = Some(T0 * 1000 + 1);
        }
        assert!(task_profile_check(&revoked, "codex", &d.repo(), false, true).is_err());
    }

    #[test]
    fn codex_writes_only_in_its_worktree_as_its_profile_says() {
        let d = Dir::new("worktree");
        let p = signed("codex", &[]);
        assert!(task_profile_check(&p, "codex", &d.repo(), false, true).is_ok());
        let e = task_profile_check(&p, "codex", &d.repo(), false, false).unwrap_err();
        assert!(e.contains("worktree"), "{e}");
    }

    #[test]
    fn a_granted_folder_profile_writes_only_inside_its_roots() {
        let d = Dir::new("roots");
        let inside = d.repo().display().to_string();
        let p = signed("goose", &[inside]);
        assert!(task_profile_check(&p, "goose", &d.repo().join("src"), false, false).is_ok());
        let e = task_profile_check(&p, "goose", &d.0, false, false).unwrap_err();
        assert!(e.contains("not a folder"), "{e}");
    }

    #[test]
    fn a_grant_revoked_mid_session_is_seen_at_once() {
        let d = Dir::new("midsession");
        let key = format!("codex:mid-{}", rand::random::<u32>());
        let write = grant(&d.repo(), Access::Write);
        let read = grant(&d.repo(), Access::Read);
        remember_task(
            &key,
            TaskPlace {
                dir: d.repo(),
                write: true,
            },
        );
        let live = state(vec![read.clone(), write.clone()]);
        assert_eq!(task_grant_lost(Some(&live), &key, T0 + 1), None);
        let mut gone = write;
        gone.revoked_at = Some(T0 + 2);
        let after = state(vec![read, gone]);
        let why = task_grant_lost(Some(&after), &key, T0 + 3).unwrap();
        assert!(why.contains("lost its grant"), "{why}");
        // Grants that cannot be read count as lost (fail closed).
        assert!(task_grant_lost(None, &key, T0 + 3).is_some());
        // A session that is not a task is never touched.
        assert_eq!(task_grant_lost(None, "codex:not-a-task", T0 + 3), None);
        forget(&key, None);
        assert_eq!(task_place(&key), None);
        assert_eq!(task_grant_lost(None, &key, T0 + 3), None);
    }
}
