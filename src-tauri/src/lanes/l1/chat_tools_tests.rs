//! ACP-061 (A61-3b): the chat's tools over the gateway. A call reaches the webview as one event,
//! waits for its answer, and keeps the sidecar's taint rule.

use super::*;
use std::sync::Arc;
use std::thread;

/// The events a test's notify received: (published session key, body).
type Seen = Arc<Mutex<Vec<(String, Value)>>>;

fn tool(name: &str, effect: &str, trust: &str) -> Value {
    json!({
        "type": "function",
        "function": {"name": name, "description": format!("{name} tool"), "parameters": {"type": "object", "properties": {"q": {"type": "string"}}}},
        "annotations": {"effect": effect, "trust": trust},
    })
}

fn list() -> Value {
    json!([
        tool("journal_read", "none", "trusted"),
        tool("groups_list", "none", "untrusted"),
        tool("journal_append", "write", "trusted"),
    ])
}

/// A registry whose notify records every event it was given.
fn rig(wait: Duration) -> (Arc<ChatTools>, Seen) {
    let ct = Arc::new(ChatTools::with_wait(wait));
    ct.register("hermes:1", parse_tools(&list()).unwrap());
    let seen: Seen = Arc::default();
    let s = seen.clone();
    ct.set_notify(Arc::new(move |published: &str, body: Value| {
        s.lock().unwrap().push((published.to_string(), body));
        Ok(())
    }));
    (ct, seen)
}

/// Answers the next event `seen` gets with `(status, content)`, from another thread.
fn answer_next(
    ct: &Arc<ChatTools>,
    seen: &Seen,
    status: &'static str,
    content: &'static str,
) -> thread::JoinHandle<Value> {
    let ct = ct.clone();
    let seen = seen.clone();
    thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some((_, b)) = seen.lock().unwrap().pop() {
                let id = b["callId"].as_str().unwrap().to_string();
                ct.answer("hermes:1", &id, status, content).unwrap();
                return b;
            }
            assert!(Instant::now() < end, "no event arrived");
            thread::sleep(Duration::from_millis(5));
        }
    })
}

#[test]
fn the_tool_list_needs_both_annotations_a_gateway_name_and_an_object_schema() {
    let ok = parse_tools(&list()).unwrap();
    assert_eq!(ok.len(), 3);
    assert_eq!(ok[1].trust, Trust::Untrusted);
    assert_eq!(ok[2].effect, Effect::Write);
    let mut no_trust = tool("a", "none", "trusted");
    no_trust["annotations"] = json!({"effect": "none"});
    let mut no_effect = tool("a", "none", "trusted");
    no_effect["annotations"] = json!({"trust": "trusted"});
    let mut not_object = tool("a", "none", "trusted");
    not_object["function"]["parameters"] = json!({"type": "string"});
    let cases = [
        (json!({}), "must be a list"),
        (json!([no_trust]), "trust annotation"),
        (json!([no_effect]), "effect annotation"),
        (json!([tool("a", "burn", "trusted")]), "effect annotation"),
        (json!([not_object]), "object schema"),
        (
            json!([tool("bad name", "none", "trusted")]),
            "not a gateway tool name",
        ),
        (
            json!([tool("a", "none", "trusted"), tool("a", "none", "trusted")]),
            "listed twice",
        ),
    ];
    for (v, why) in cases {
        let e = parse_tools(&v).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
    }
    let many: Vec<Value> = (0..=MAX_TOOLS)
        .map(|i| tool(&format!("t{i}"), "none", "trusted"))
        .collect();
    assert!(parse_tools(&json!(many)).unwrap_err().contains("more than"));
}

#[test]
fn listing_is_chat_namespaced_with_hints_from_the_annotations() {
    let (ct, _) = rig(Duration::from_secs(1));
    let l = ct.list("hermes:1");
    let names: Vec<&str> = l.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "chat__journal_read",
            "chat__groups_list",
            "chat__journal_append"
        ]
    );
    assert_eq!(l[0]["annotations"]["readOnlyHint"], true);
    assert_eq!(l[1]["annotations"]["openWorldHint"], true);
    assert_eq!(l[2]["annotations"]["readOnlyHint"], false);
    assert!(
        ct.list("goose:2").is_empty(),
        "a session without chat tools lists none"
    );
}

#[test]
fn a_call_reaches_the_webview_as_one_event_and_returns_its_answer() {
    let (ct, seen) = rig(Duration::from_secs(5));
    let h = answer_next(&ct, &seen, "ok", "3 entries");
    let r = ct.call(
        "hermes:1",
        Some("hermes:acp-1"),
        "journal_read",
        &json!({"q": "x"}),
    );
    let ev = h.join().unwrap();
    assert_eq!(
        r,
        json!({"content": [{"type": "text", "text": "3 entries"}], "isError": false})
    );
    assert_eq!(ev["name"], "journal_read");
    assert_eq!(
        ev["arguments"], "{\"q\":\"x\"}",
        "a JSON string, as the sidecar sends"
    );
    assert_eq!(ev["hic"], "none");
}

#[test]
fn an_effectful_call_after_untrusted_output_needs_the_members_decision() {
    let (ct, seen) = rig(Duration::from_secs(5));
    // Before any untrusted read: no card is forced.
    let h = answer_next(&ct, &seen, "ok", "appended");
    ct.call(
        "hermes:1",
        Some("hermes:acp-1"),
        "journal_append",
        &json!({}),
    );
    assert_eq!(h.join().unwrap()["hic"], "none");
    assert!(!ct.tainted("hermes:1"));
    // A trusted read does not taint.
    let h = answer_next(&ct, &seen, "ok", "entries");
    ct.call("hermes:1", Some("hermes:acp-1"), "journal_read", &json!({}));
    h.join().unwrap();
    assert!(!ct.tainted("hermes:1"));
    // An untrusted read that returned output does.
    let h = answer_next(&ct, &seen, "ok", "group names written by others");
    ct.call("hermes:1", Some("hermes:acp-1"), "groups_list", &json!({}));
    h.join().unwrap();
    assert!(ct.tainted("hermes:1"));
    let h = answer_next(&ct, &seen, "denied", "the member declined");
    let r = ct.call(
        "hermes:1",
        Some("hermes:acp-1"),
        "journal_append",
        &json!({}),
    );
    let ev = h.join().unwrap();
    assert_eq!(ev["hic"], "required");
    assert!(ev["hicReason"]
        .as_str()
        .unwrap()
        .contains("member's decision"));
    assert_eq!(r["isError"], true, "a declined call is not a success");
    // A read stays card-free after taint.
    let h = answer_next(&ct, &seen, "ok", "entries");
    ct.call("hermes:1", Some("hermes:acp-1"), "journal_read", &json!({}));
    assert_eq!(h.join().unwrap()["hic"], "none");
}

#[test]
fn unknown_tools_bad_arguments_and_unpublished_sessions_never_reach_the_webview() {
    let (ct, seen) = rig(Duration::from_secs(1));
    let r = ct.call("hermes:1", Some("hermes:acp-1"), "wallet_send", &json!({}));
    assert_eq!(r["content"][0]["text"], "unknown tool");
    let r = ct.call(
        "hermes:1",
        Some("hermes:acp-1"),
        "journal_read",
        &json!({"evil": 1}),
    );
    assert!(r["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("unknown argument"));
    let r = ct.call(
        "hermes:1",
        Some("hermes:acp-1"),
        "journal_read",
        &json!("text"),
    );
    assert_eq!(r["isError"], true);
    let r = ct.call("hermes:1", None, "journal_read", &json!({}));
    assert!(r["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("not published"));
    let r = ct.call("goose:2", Some("goose:acp-2"), "journal_read", &json!({}));
    assert_eq!(
        r["content"][0]["text"], "unknown tool",
        "chat tools exist only where registered"
    );
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing was sent to the webview"
    );
}

#[test]
fn an_unanswered_call_times_out_and_its_late_answer_is_refused() {
    let (ct, seen) = rig(Duration::from_millis(150));
    let r = ct.call("hermes:1", Some("hermes:acp-1"), "journal_read", &json!({}));
    assert!(
        r["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("result is unknown"),
        "{r}"
    );
    let id = seen.lock().unwrap()[0].1["callId"]
        .as_str()
        .unwrap()
        .to_string();
    let e = ct.answer("hermes:1", &id, "ok", "late").unwrap_err();
    assert!(e.contains("no such chat tool call is waiting"), "{e}");
}

#[test]
fn closing_the_session_wakes_a_waiting_call_with_an_error() {
    let (ct, seen) = rig(Duration::from_secs(30));
    let c = ct.clone();
    let waiter =
        thread::spawn(move || c.call("hermes:1", Some("hermes:acp-1"), "journal_read", &json!({})));
    let end = Instant::now() + Duration::from_secs(5);
    while seen.lock().unwrap().is_empty() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(5));
    }
    ct.remove("hermes:1");
    let r = waiter.join().unwrap();
    assert!(
        r["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("session closed"),
        "{r}"
    );
    assert!(ct.list("hermes:1").is_empty());
}

#[test]
fn answers_are_checked_and_a_call_is_answered_once() {
    let (ct, seen) = rig(Duration::from_secs(5));
    let c = ct.clone();
    let waiter =
        thread::spawn(move || c.call("hermes:1", Some("hermes:acp-1"), "journal_read", &json!({})));
    let end = Instant::now() + Duration::from_secs(5);
    let id = loop {
        if let Some((_, b)) = seen.lock().unwrap().first() {
            break b["callId"].as_str().unwrap().to_string();
        }
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(5));
    };
    assert!(ct
        .answer("hermes:1", &id, "maybe", "x")
        .unwrap_err()
        .contains("not a tool result status"));
    let big = "x".repeat(MAX_RESULT_BYTES + 1);
    assert!(ct
        .answer("hermes:1", &id, "ok", &big)
        .unwrap_err()
        .contains("larger than"));
    assert!(
        ct.answer("goose:2", &id, "ok", "x").is_err(),
        "another session cannot answer it"
    );
    ct.answer("hermes:1", &id, "ok", "fine").unwrap();
    assert!(
        ct.answer("hermes:1", &id, "ok", "again").is_err(),
        "answered once"
    );
    assert_eq!(waiter.join().unwrap()["content"][0]["text"], "fine");
}

#[test]
fn a_session_holds_at_most_max_pending_calls_and_a_failed_notify_releases_its_slot() {
    let ct = Arc::new(ChatTools::with_wait(Duration::from_secs(30)));
    ct.register("hermes:1", parse_tools(&list()).unwrap());
    ct.set_notify(Arc::new(|_: &str, _: Value| {
        Err("the session has ended".into())
    }));
    let r = ct.call("hermes:1", Some("hermes:acp-1"), "journal_read", &json!({}));
    assert!(
        r["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("could not reach the app"),
        "{r}"
    );
    // The failed call left no slot behind: MAX_PENDING blocked calls still fit.
    ct.set_notify(Arc::new(|_: &str, _: Value| Ok(())));
    let waiters: Vec<_> = (0..MAX_PENDING)
        .map(|_| {
            let c = ct.clone();
            thread::spawn(move || {
                c.call("hermes:1", Some("hermes:acp-1"), "journal_read", &json!({}))
            })
        })
        .collect();
    let end = Instant::now() + Duration::from_secs(5);
    while ct.lock().get("hermes:1").map_or(0, |s| s.pending.len()) < MAX_PENDING {
        assert!(Instant::now() < end, "the calls did not all start");
        thread::sleep(Duration::from_millis(5));
    }
    let r = ct.call("hermes:1", Some("hermes:acp-1"), "journal_read", &json!({}));
    assert!(
        r["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("too many"),
        "{r}"
    );
    ct.remove("hermes:1");
    for w in waiters {
        assert_eq!(w.join().unwrap()["isError"], true);
    }
}

/// ACP-061 hardening (REVIEWER-E on #1720): an untrusted tool's error or denied answer reaches the
/// agent as text too (it can carry what others wrote), so it taints like a success.
#[test]
fn an_untrusted_tools_error_or_denied_answer_also_taints() {
    for status in ["error", "denied"] {
        let (ct, seen) = rig(Duration::from_secs(5));
        let h = answer_next(&ct, &seen, status, "text other people wrote");
        let r = ct.call("hermes:1", Some("hermes:acp-1"), "groups_list", &json!({}));
        h.join().unwrap();
        assert_eq!(r["isError"], true, "{status} is not a success");
        assert!(ct.tainted("hermes:1"), "{status} taints");
        let h = answer_next(&ct, &seen, "ok", "appended");
        ct.call(
            "hermes:1",
            Some("hermes:acp-1"),
            "journal_append",
            &json!({}),
        );
        assert_eq!(h.join().unwrap()["hic"], "required", "after {status}");
    }
    // A trusted tool's error does not taint.
    let (ct, seen) = rig(Duration::from_secs(5));
    let h = answer_next(&ct, &seen, "error", "no journal");
    ct.call("hermes:1", Some("hermes:acp-1"), "journal_read", &json!({}));
    h.join().unwrap();
    assert!(!ct.tainted("hermes:1"));
}
