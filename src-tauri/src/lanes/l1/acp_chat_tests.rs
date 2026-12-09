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
