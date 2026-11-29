// L1-WP12 — `POST /v1/messages` on the loopback model proxy (Claude Agent with a key kept on the
// device behind the proxy, owner answer L1-Q4). Same seven steps, the route binds the model, the
// route token may come as `Authorization: Bearer` or `x-api-key`, and a streamed answer says
// `message_stop` only once the usage record is written.

use super::*;
use crate::model_provider::{FinishReason, Role, ToolCall, Usage};
use crate::model_proxy::tests::{Rig, PROMPT};
use crate::model_proxy_http::{serve_one, HttpReq, MESSAGES_PATH};
use crate::provider_usage_log::log_path;

fn body(model: &str, stream: bool) -> Vec<u8> {
    json!({"model": model, "stream": stream, "max_tokens": 50,
           "system": [{"type": "text", "text": "be brief"}],
           "messages": [{"role": "user", "content": [{"type": "text", "text": PROMPT}]}]})
    .to_string()
    .into_bytes()
}

fn post_with(auth: (&str, String), body: Vec<u8>, extra: &[(&str, &str)]) -> HttpReq {
    let mut headers = vec![
        ("host".to_string(), "127.0.0.1:1".to_string()),
        (auth.0.to_string(), auth.1),
        ("content-type".to_string(), "application/json".to_string()),
        ("anthropic-version".to_string(), "2023-06-01".to_string()),
    ];
    for (k, v) in extra {
        headers.retain(|(h, _)| h != k);
        headers.push((k.to_string(), v.to_string()));
    }
    HttpReq { method: "POST".into(), path: MESSAGES_PATH.into(), headers, body }
}

fn post(bearer: &str, body: Vec<u8>, extra: &[(&str, &str)]) -> HttpReq {
    post_with(("authorization", format!("Bearer {bearer}")), body, extra)
}

fn serve(rig: &Rig, req: &HttpReq) -> String {
    let mut out = Vec::new();
    serve_one(&rig.proxy, req, 1, &mut out);
    String::from_utf8(out).unwrap()
}

fn status_of(resp: &str) -> u16 {
    resp.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn json_body(resp: &str) -> Value {
    serde_json::from_str(resp.split("\r\n\r\n").nth(1).unwrap()).unwrap()
}

#[test]
fn messages_requires_route_bearer() {
    let rig = Rig::new("msg-bearer");
    assert_eq!(status_of(&serve(&rig, &post("cmp_nope", body("gpt-known", false), &[]))), 401);
    let mut none = post("x", body("gpt-known", false), &[]);
    none.headers.retain(|(k, _)| k != "authorization");
    assert_eq!(status_of(&serve(&rig, &none)), 401);
    // A vendor key is never a route, in either header.
    assert_eq!(status_of(&serve(&rig, &post(&rig.key, body("gpt-known", false), &[]))), 401);
    let as_api_key = post_with(("x-api-key", rig.key.clone()), body("gpt-known", false), &[]);
    assert_eq!(status_of(&serve(&rig, &as_api_key)), 401);
    assert_eq!(rig.vendor.calls(), 0);
    // The route token itself may come as x-api-key (Anthropic clients' convention).
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let ok = serve(&rig, &post_with(("x-api-key", g.bearer.expose().to_string()), body("gpt-known", false), &[]));
    assert_eq!(status_of(&ok), 200, "{ok}");
    for extra in [vec![("origin", "https://evil.example")], vec![("host", "evil.example:1")]] {
        assert_eq!(status_of(&serve(&rig, &post(g.bearer.expose(), body("gpt-known", false), &extra))), 403);
    }
}

#[test]
fn messages_maps_to_chat_request_and_back() {
    let v = json!({
        "model": "m", "max_tokens": 9_999_999, "stream": true, "system": "sys",
        "thinking": {"type": "enabled", "budget_tokens": 1024},
        "messages": [
            {"role": "user", "content": "q"},
            {"role": "assistant", "content": [{"type": "thinking", "thinking": "hmm", "signature": "s"}, {"type": "text", "text": "a"}]},
            {"role": "user", "content": [{"type": "text", "text": "b"}, {"type": "text", "text": "c"}]}
        ],
        "tools": [{"name": "f", "description": "d", "input_schema": {"type": "object"}}]
    });
    let r = from_messages_body(&v).unwrap();
    let roles: Vec<Role> = r.messages.iter().map(|m| m.role).collect();
    assert_eq!(roles, vec![Role::System, Role::User, Role::Assistant, Role::User]);
    assert_eq!((r.messages[2].content.as_str(), r.messages[3].content.as_str()), ("a", "bc"));
    assert_eq!(r.tools[0].name, "f");
    assert_eq!(r.max_tokens, crate::model_proxy::MAX_OUTPUT_TOKENS);
    assert!(r.stream);
    // Each body is otherwise valid (max_tokens set), so each fails on the refusal it names.
    for (bad, why) in [
        (json!({"max_tokens": 10, "messages": []}), "1 to 4096"),
        (json!({"max_tokens": 10, "messages": [{"role": "tool", "content": "x"}]}), "role"),
        (json!({"max_tokens": 10, "messages": [{"role": "user", "content": [{"type": "image", "source": {}}]}]}), "image"),
        (json!({"max_tokens": 10, "messages": [{"role": "user", "content": "x"}], "tools": [{"type": "web_search_20250305", "name": "web_search"}]}), "server tool"),
        (json!({"max_tokens": 10, "messages": [{"role": "user", "content": "x"}], "stop_sequences": ["END"]}), "stop_sequences"),
    ] {
        let e = from_messages_body(&bad).unwrap_err();
        assert!(e.contains(why), "{bad}: {e}");
    }
    let rig = Rig::new("msg-plain");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", false), &[]));
    assert_eq!(status_of(&resp), 200, "{resp}");
    let b = json_body(&resp);
    assert_eq!((b["type"].as_str(), b["role"].as_str(), b["model"].as_str()), (Some("message"), Some("assistant"), Some("gpt-known")));
    assert_eq!(b["content"][0], json!({"type": "text", "text": "hello from the vendor"}));
    assert_eq!(b["stop_reason"], "end_turn");
    assert_eq!((b["usage"]["input_tokens"].as_u64(), b["usage"]["output_tokens"].as_u64()), (Some(12), Some(5)));
    assert!(!resp.contains(&rig.key));
}

#[test]
fn tool_use_round_trip() {
    let v = json!({"model": "gpt-known", "max_tokens": 50, "messages": [
        {"role": "user", "content": "list files"},
        {"role": "assistant", "content": [{"type": "text", "text": "looking"},
            {"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "ls"}}]},
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1",
            "content": [{"type": "text", "text": "a.txt"}]}, {"type": "text", "text": "and?"}]}
    ], "tools": [{"name": "Bash", "input_schema": {"type": "object"}}]});
    let r = from_messages_body(&v).unwrap();
    assert_eq!(r.messages[1].tool_calls[0].id, "toolu_1");
    assert_eq!(r.messages[1].tool_calls[0].arguments, "{\"command\":\"ls\"}");
    assert_eq!((r.messages[2].role, r.messages[2].tool_call_id.as_deref(), r.messages[2].content.as_str()), (Role::Tool, Some("toolu_1"), "a.txt"));
    assert_eq!((r.messages[3].role, r.messages[3].content.as_str()), (Role::User, "and?"));
    let rig = Rig::new("msg-tool");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    assert_eq!(status_of(&serve(&rig, &post(g.bearer.expose(), v.to_string().into_bytes(), &[]))), 200);
    let up = rig.vendor.seen.lock().unwrap().iter().rev().find_map(|s| s.body.clone()).unwrap().to_string();
    assert!(up.contains("toolu_1") && up.contains("a.txt") && up.contains("Bash"), "{up}");
    let answer = ChatResponse {
        content: "running it".into(),
        tool_calls: vec![ToolCall { id: "toolu_2".into(), name: "Bash".into(), arguments: "{\"command\":\"pwd\"}".into() }],
        usage: Some(Usage { input_tokens: 3, output_tokens: 4 }),
        finish: FinishReason::ToolCalls,
    };
    let j = message_json("msg_x", "gpt-known", &answer);
    assert_eq!(j["stop_reason"], "tool_use");
    assert_eq!(j["content"][1], json!({"type": "tool_use", "id": "toolu_2", "name": "Bash", "input": {"command": "pwd"}}));
    let mut out = Vec::new();
    let mut st = StreamState::default();
    write_stream_tail(&mut out, &mut st, &answer).unwrap();
    let s = String::from_utf8(out).unwrap();
    assert!(s.contains("\"type\":\"input_json_delta\""), "{s}");
    assert!(s.contains("\"partial_json\":\"{\\\"command\\\":\\\"pwd\\\"}\""), "{s}");
    assert!(s.trim_end().ends_with("event: message_stop\ndata: {\"type\":\"message_stop\"}"), "{s}");
}

#[test]
fn messages_stream_events_after_end_record() {
    let rig = Rig::new("msg-stream");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", true), &[]));
    assert_eq!(status_of(&resp), 200, "{resp}");
    let kinds: Vec<&str> = resp.lines().filter_map(|l| l.strip_prefix("event: ")).collect();
    assert_eq!(kinds.first(), Some(&"message_start"));
    assert_eq!(kinds[1], "content_block_start");
    assert!(kinds.contains(&"content_block_delta"));
    assert_eq!(&kinds[kinds.len() - 3..], &["content_block_stop", "message_delta", "message_stop"]);
    assert!(resp.contains("\"text\":\"hello \""), "{resp}");
    assert!(resp.contains("\"stop_reason\":\"end_turn\""));
    assert!(rig.log_text().contains("\"end\""));
    assert!(!resp.contains(&rig.key));
    let rig = Rig::new("msg-stream-nolog");
    let p = log_path(&rig.dir.0);
    *rig.vendor.during_call.lock().unwrap() = Some(Box::new(move || {
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::create_dir_all(&p);
    }));
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", true), &[]));
    assert!(!resp.contains("message_stop"), "{resp}");
    assert!(resp.contains("event: error") && resp.contains("usage_log_unavailable"), "{resp}");
}

#[test]
fn anthropic_version_header_pinned() {
    assert_eq!(ANTHROPIC_VERSION, crate::provider_anthropic::ANTHROPIC_VERSION, "the wire this path speaks is the adapter's pin");
    let rig = Rig::new("msg-version");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let other = serve(&rig, &post(g.bearer.expose(), body("gpt-known", false), &[("anthropic-version", "2099-01-01")]));
    assert_eq!(status_of(&other), 400, "{other}");
    assert!(other.contains("2023-06-01"), "names the pinned version: {other}");
    assert_eq!(rig.vendor.calls(), 0);
    let mut missing = post(g.bearer.expose(), body("gpt-known", false), &[]);
    missing.headers.retain(|(k, _)| k != "anthropic-version");
    assert_eq!(status_of(&serve(&rig, &missing)), 200, "no header means the pinned version");
}

#[test]
fn messages_model_and_caps_follow_the_route() {
    let rig = Rig::new("msg-route");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("claude-other", false), &[]));
    assert_eq!(status_of(&resp), 400, "{resp}");
    assert!(resp.contains("different model than its route"));
    rig.proxy.with_state(|g, _| g.member_halt("openai", 1));
    let _ = rig.proxy.with_state(|g, _| rig.proxy.save_guard(&mut *g));
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", true), &[]));
    assert_eq!(status_of(&resp), 423, "{resp}");
    assert!(!resp.contains("text/event-stream"));
    assert_eq!(rig.vendor.calls(), 0);
}

#[test]
fn messages_accepts_the_beta_query_claude_code_sends() {
    // claude-agent-acp 0.113.0 (Claude Code) posts to `/v1/messages?beta=true` (seen on the build
    // host, 2026-11-28). Only that exact query is accepted; any other query stays 404.
    let rig = Rig::new("msg-beta");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let mut req = post(g.bearer.expose(), body("gpt-known", false), &[]);
    req.path = format!("{MESSAGES_PATH}?beta=true");
    let ok = serve(&rig, &req);
    assert_eq!(status_of(&ok), 200, "{ok}");
    for q in ["?beta=false", "?x=1", "?beta=true&x=1"] {
        req.path = format!("{MESSAGES_PATH}{q}");
        assert_eq!(status_of(&serve(&rig, &req)), 404, "{q}");
    }
}

#[test]
fn messages_carries_the_system_turns_claude_code_sends() {
    // claude-agent-acp 0.113.0 sends `role: "system"` turns inside `messages` (seen on the build host
    // 2026-11-28, request shape only), plus fields this proxy does not carry (`output_config`,
    // `context_management`, `safeguards`), which are left out of the vendor call.
    let v = json!({"model": "m", "max_tokens": 10, "output_config": {"effort": "low"},
        "context_management": {"edits": []}, "safeguards": [],
        "messages": [
            {"role": "user", "content": [{"type": "text", "text": "q"}]},
            {"role": "system", "content": [{"type": "text", "text": "reminder"}]}
        ]});
    let r = from_messages_body(&v).unwrap();
    let roles: Vec<Role> = r.messages.iter().map(|m| m.role).collect();
    assert_eq!(roles, vec![Role::User, Role::System]);
    assert_eq!(r.messages[1].content, "reminder");
    let bad = json!({"messages": [{"role": "system", "content": [{"type": "tool_use", "id": "t", "name": "x", "input": {}}]}]});
    assert!(from_messages_body(&bad).is_err(), "a system turn carries text only");
}

/// The (event, data) pairs of an SSE body.
fn sse_events(s: &str) -> Vec<(String, Value)> {
    s.split("\n\n")
        .filter_map(|b| {
            let mut l = b.lines().skip_while(|l| !l.starts_with("event: "));
            let name = l.next()?.strip_prefix("event: ")?.to_string();
            let data = serde_json::from_str(l.next()?.strip_prefix("data: ")?).ok()?;
            Some((name, data))
        })
        .collect()
}

#[test]
fn unstreamed_text_reaches_the_stream() {
    // The adapter answered without calling the text callback: the text is still streamed, as a
    // text block before the tool_use block, and the stream's final usage has both counts.
    let r = ChatResponse {
        content: "done".into(),
        tool_calls: vec![ToolCall { id: "toolu_3".into(), name: "Bash".into(), arguments: "{}".into() }],
        usage: Some(Usage { input_tokens: 12, output_tokens: 5 }),
        finish: FinishReason::ToolCalls,
    };
    let mut out = Vec::new();
    write_stream_tail(&mut out, &mut StreamState::default(), &r).unwrap();
    let evs = sse_events(&String::from_utf8(out).unwrap());
    let starts: Vec<(u64, &str)> = evs
        .iter()
        .filter(|(k, _)| k == "content_block_start")
        .map(|(_, d)| (d["index"].as_u64().unwrap(), d["content_block"]["type"].as_str().unwrap()))
        .collect();
    assert_eq!(starts, vec![(0, "text"), (1, "tool_use")]);
    let text = evs.iter().find(|(k, d)| k == "content_block_delta" && d["delta"]["type"] == "text_delta").unwrap();
    assert_eq!(text.1["delta"]["text"], "done");
    let delta = &evs.iter().find(|(k, _)| k == "message_delta").unwrap().1;
    assert_eq!((delta["usage"]["input_tokens"].as_u64(), delta["usage"]["output_tokens"].as_u64()), (Some(12), Some(5)));

    // Streamed text plus an unstreamed suffix: only the suffix is added.
    let mut st = StreamState::default();
    let mut out = Vec::new();
    text_delta(&mut out, &mut st, "ab").unwrap();
    let r = ChatResponse { content: "abcd".into(), tool_calls: vec![], usage: None, finish: FinishReason::Stop };
    write_stream_tail(&mut out, &mut st, &r).unwrap();
    let evs = sse_events(&String::from_utf8(out).unwrap());
    let texts: Vec<&Value> = evs.iter().filter(|(k, _)| k == "content_block_delta").map(|(_, d)| &d["delta"]["text"]).collect();
    assert_eq!(texts, vec![&json!("ab"), &json!("cd")]);
    // A fragment the adapter added between streamed ones cannot be placed: the answer is refused.
    let r = ChatResponse { content: "aXb".into(), tool_calls: vec![], usage: None, finish: FinishReason::Stop };
    assert!(usable(&r, "ab").is_err());
    assert_eq!(evs.iter().filter(|(k, _)| k == "content_block_start").count(), 1);

    // End to end on the scripted vendor: the stream's message_delta has the logged counts.
    let rig = Rig::new("msg-usage");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", true), &[]));
    let evs = sse_events(&resp);
    let delta = &evs.iter().find(|(k, _)| k == "message_delta").unwrap().1;
    assert_eq!((delta["usage"]["input_tokens"].as_u64(), delta["usage"]["output_tokens"].as_u64()), (Some(12), Some(5)), "{resp}");
}

#[test]
fn tool_choice_is_honoured_or_refused() {
    let base = |extra: Value| {
        let mut v = json!({"max_tokens": 10, "messages": [{"role": "user", "content": "x"}],
                           "tools": [{"name": "Bash", "input_schema": {"type": "object"}}]});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    assert_eq!(from_messages_body(&base(json!({}))).unwrap().tools.len(), 1);
    assert_eq!(from_messages_body(&base(json!({"tool_choice": {"type": "auto"}}))).unwrap().tools.len(), 1);
    assert!(from_messages_body(&base(json!({"tool_choice": {"type": "none"}}))).unwrap().tools.is_empty());
    for bad in [json!({"type": "any"}), json!({"type": "tool", "name": "Bash"}), json!("auto")] {
        let e = from_messages_body(&base(json!({"tool_choice": bad.clone()}))).unwrap_err();
        assert!(e.contains("tool_choice"), "{bad}: {e}");
    }
    // none end to end: the vendor sees no tool; a refused choice never reaches the vendor.
    let rig = Rig::new("msg-toolchoice");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let mut v = base(json!({"tool_choice": {"type": "none"}}));
    v["messages"] = json!([{"role": "user", "content": PROMPT}]);
    assert_eq!(status_of(&serve(&rig, &post(g.bearer.expose(), v.to_string().into_bytes(), &[]))), 200);
    let up = rig.vendor.seen.lock().unwrap().iter().rev().find_map(|s| s.body.clone()).unwrap().to_string();
    assert!(!up.contains("Bash"), "{up}");
    let resp = serve(&rig, &post(g.bearer.expose(), base(json!({"tool_choice": {"type": "any"}})).to_string().into_bytes(), &[]));
    assert_eq!(status_of(&resp), 400);
    assert_eq!(json_body(&resp)["error"]["type"], "invalid_request_error");
    assert_eq!(rig.vendor.calls(), 1);
    // disable_parallel_tool_use: one call per turn.
    let call = |id: &str| ToolCall { id: id.into(), name: "Bash".into(), arguments: "{}".into() };
    let mut r = ChatResponse { content: String::new(), tool_calls: vec![call("a"), call("b")], usage: None, finish: FinishReason::ToolCalls };
    enforce_tool_policy(&json!({"tool_choice": {"type": "auto"}}), &mut r);
    assert_eq!(r.tool_calls.len(), 2);
    enforce_tool_policy(&json!({"tool_choice": {"type": "auto", "disable_parallel_tool_use": true}}), &mut r);
    assert_eq!(r.tool_calls.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["a"]);
    enforce_tool_policy(&json!({"tool_choice": {"type": "none"}}), &mut r);
    assert!(r.tool_calls.is_empty(), "type none holds on the answer too");
}

#[test]
fn tool_result_error_flag_and_max_tokens() {
    let v = |is_error: bool, content: Value| json!({"max_tokens": 10, "messages": [
        {"role": "assistant", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {}}]},
        {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "is_error": is_error, "content": content}]}]});
    let tool_text = |b: &Value| from_messages_body(b).unwrap().messages[1].content.clone();
    assert_eq!(tool_text(&v(false, json!("ok"))), "ok");
    assert_eq!(tool_text(&v(true, json!("exit 1"))), format!("{TOOL_ERROR_MARK} exit 1"));
    assert_eq!(tool_text(&v(true, json!(""))), TOOL_ERROR_MARK, "an empty failed result still says it failed");
    for bad in [json!(null), json!(0), json!(-5), json!(1.5), json!("10")] {
        let mut b = v(false, json!("ok"));
        b["max_tokens"] = bad.clone();
        let e = from_messages_body(&b).unwrap_err();
        assert!(e.contains("max_tokens"), "{bad}: {e}");
    }
    let mut b = v(false, json!("ok"));
    b.as_object_mut().unwrap().remove("max_tokens");
    assert!(from_messages_body(&b).is_err(), "a missing max_tokens is refused, not defaulted");
}

#[test]
fn messages_errors_use_the_anthropic_shape_and_any_bearer_case() {
    let rig = Rig::new("msg-errshape");
    let resp = serve(&rig, &post("cmp_nope", body("gpt-known", false), &[]));
    assert_eq!(status_of(&resp), 401);
    let b = json_body(&resp);
    assert_eq!((b["type"].as_str(), b["error"]["type"].as_str()), (Some("error"), Some("authentication_error")), "{b}");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), b"{not json".to_vec(), &[]));
    assert_eq!(status_of(&resp), 400);
    assert_eq!(json_body(&resp)["error"]["type"], "invalid_request_error");
    for scheme in ["bearer", "BEARER"] {
        let req = post_with(("authorization", format!("{scheme} {}", g.bearer.expose())), body("gpt-known", false), &[]);
        assert_eq!(status_of(&serve(&rig, &req)), 200, "{scheme}");
    }
}

#[test]
fn third_review_round_safeguards_stop_reason_and_tool_input() {
    let base = json!({"max_tokens": 10, "messages": [{"role": "user", "content": "x"}]});
    let with = |k: &str, x: Value| {
        let mut v = base.clone();
        v[k] = x;
        v
    };
    assert!(from_messages_body(&with("safeguards", json!([]))).is_ok(), "an empty list is what Claude Code sends");
    for bad in [json!([{"type": "x"}]), json!("strict")] {
        assert!(from_messages_body(&with("safeguards", bad.clone())).unwrap_err().contains("safeguards"), "{bad}");
    }
    // tool_choice none clears a returned call and its tool_use stop reason.
    let call = ToolCall { id: "t".into(), name: "Bash".into(), arguments: "{}".into() };
    let mut r = ChatResponse { content: "ok".into(), tool_calls: vec![call], usage: None, finish: FinishReason::ToolCalls };
    enforce_tool_policy(&json!({"tool_choice": {"type": "none"}}), &mut r);
    assert_eq!(message_json("m", "x", &r)["stop_reason"], "end_turn");
    // Truncated or non-object arguments are never delivered as a tool call, plain or streamed.
    for args in ["{\"cmd\": \"l", "[1]", "7", ""] {
        let bad = ChatResponse {
            content: String::new(),
            tool_calls: vec![ToolCall { id: "t2".into(), name: "Bash".into(), arguments: args.into() }],
            usage: None,
            finish: FinishReason::Length,
        };
        assert!(usable(&bad, "").is_err(), "{args:?}");
    }
    let ok = ChatResponse { content: "ab".into(), tool_calls: vec![], usage: None, finish: FinishReason::Stop };
    assert!(usable(&ok, "ab").is_ok() && usable(&ok, "").is_ok());
    // Streamed text the final answer does not contain: an error, not a message_stop.
    assert!(usable(&ok, "zz").is_err());
}

#[test]
fn messages_guard_and_method_refusals_use_the_anthropic_shape() {
    let rig = Rig::new("msg-guardshape");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", false), &[("origin", "https://evil.example")]));
    assert_eq!(status_of(&resp), 403);
    let b = json_body(&resp);
    assert_eq!((b["type"].as_str(), b["error"]["type"].as_str()), (Some("error"), Some("permission_error")), "{b}");
    let mut get = post(g.bearer.expose(), body("gpt-known", false), &[]);
    get.method = "GET".into();
    let resp = serve(&rig, &get);
    assert_eq!(status_of(&resp), 405);
    assert_eq!(json_body(&resp)["error"]["type"], "invalid_request_error");
    assert_eq!(rig.vendor.calls(), 0);
}

#[test]
fn messages_tool_choice_none_drops_a_vendor_call_at_the_endpoint() {
    for stream in [false, true] {
        let item = json!({"type": "function_call", "call_id": "call_v", "name": "Bash", "arguments": "{}", "status": "completed"});
        let response = json!({"object": "response", "status": "completed", "output": [item],
            "usage": {"input_tokens": 3, "output_tokens": 2}, "incomplete_details": null});
        let answer = if stream {
            format!(
                "event: response.output_item.done\ndata: {}\n\nevent: response.completed\ndata: {}\n\n",
                json!({"type": "response.output_item.done", "item": item}),
                json!({"type": "response.completed", "response": response})
            )
        } else {
            response.to_string()
        };
        for (choice, delivered) in [("none", false), ("auto", true)] {
            let rig = Rig::new("msg-none-answer");
            *rig.vendor.raw_responses.lock().unwrap() = Some(answer.clone());
            let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
            let v = json!({"max_tokens": 10, "stream": stream, "tool_choice": {"type": choice},
                           "messages": [{"role": "user", "content": PROMPT}],
                           "tools": [{"name": "Bash", "input_schema": {"type": "object"}}]});
            let resp = serve(&rig, &post(g.bearer.expose(), v.to_string().into_bytes(), &[]));
            assert_eq!(status_of(&resp), 200, "{resp}");
            assert_eq!(resp.contains("call_v"), delivered, "stream={stream} choice={choice}: {resp}");
            assert_eq!(resp.contains("tool_use"), delivered, "stream={stream} choice={choice}: {resp}");
        }
    }
}
