// L1-WP10 — `POST /v1/responses` on the loopback model proxy (Codex speaks the Responses API). The
// same seven steps as chat, the route binds provider and model, and a streamed answer says
// `response.completed` only once the usage record is written.

use super::*;
use crate::model_provider::{FinishReason, Role, ToolCall, Usage};
use crate::model_proxy::tests::{Rig, PROMPT};
use crate::model_proxy_http::{serve_one, HttpReq, RESPONSES_PATH};
use crate::provider_usage_log::log_path;

fn body(model: &str, stream: bool) -> Vec<u8> {
    json!({"model": model, "stream": stream, "store": false, "max_output_tokens": 50,
           "instructions": "be brief",
           "input": [{"type": "message", "role": "user",
                      "content": [{"type": "input_text", "text": PROMPT}]}]})
    .to_string()
    .into_bytes()
}

fn post(bearer: &str, body: Vec<u8>, extra: &[(&str, &str)]) -> HttpReq {
    let mut headers = vec![
        ("host".to_string(), "127.0.0.1:1".to_string()),
        ("authorization".to_string(), format!("Bearer {bearer}")),
        ("content-type".to_string(), "application/json".to_string()),
    ];
    for (k, v) in extra {
        headers.retain(|(h, _)| h != k);
        headers.push((k.to_string(), v.to_string()));
    }
    HttpReq { method: "POST".into(), path: RESPONSES_PATH.into(), headers, body }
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

/// The upstream request bodies the scripted vendor saw.
fn upstream(rig: &Rig) -> Vec<Value> {
    rig.vendor.seen.lock().unwrap().iter().filter_map(|s| s.body.clone()).collect()
}

#[test]
fn responses_path_requires_route_bearer() {
    let rig = Rig::new("resp-bearer");
    assert_eq!(status_of(&serve(&rig, &post("cmp_nope", body("gpt-known", false), &[]))), 401);
    let mut none = post("x", body("gpt-known", false), &[]);
    none.headers.retain(|(k, _)| k != "authorization");
    assert_eq!(status_of(&serve(&rig, &none)), 401);
    assert_eq!(status_of(&serve(&rig, &post(&rig.key, body("gpt-known", false), &[]))), 401, "a vendor key is not a route");
    assert_eq!(rig.vendor.calls(), 0);
}

#[test]
fn origin_and_host_guards_apply() {
    let rig = Rig::new("resp-guards");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    for extra in [
        vec![("origin", "https://evil.example")],
        vec![("host", "evil.example:1")],
        vec![("host", "127.0.0.1:2")],
    ] {
        let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", false), &extra));
        assert_eq!(status_of(&resp), 403, "{extra:?}: {resp}");
    }
    let mut get = post(g.bearer.expose(), body("gpt-known", false), &[]);
    get.method = "GET".into();
    assert_eq!(status_of(&serve(&rig, &get)), 405);
    assert_eq!(rig.vendor.calls(), 0);
}

#[test]
fn responses_maps_to_chat_request_and_back() {
    let v = json!({
        "model": "m", "stream": true, "max_output_tokens": 9_999_999, "instructions": "sys",
        "input": [
            {"role": "developer", "content": "dev rules"},
            {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "a"}, {"type": "input_text", "text": "b"}]},
            {"type": "reasoning", "id": "rs_1", "encrypted_content": "opaque"},
            {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "ok"}]}
        ],
        "tools": [{"type": "function", "name": "f", "description": "d", "parameters": {"type": "object"}}]
    });
    let r = from_responses_body(&v).unwrap();
    let roles: Vec<Role> = r.messages.iter().map(|m| m.role).collect();
    assert_eq!(roles, vec![Role::System, Role::System, Role::User, Role::Assistant]);
    assert_eq!((r.messages[0].content.as_str(), r.messages[2].content.as_str()), ("sys", "ab"));
    assert_eq!(r.tools[0].name, "f");
    assert_eq!(r.max_tokens, crate::model_proxy::MAX_OUTPUT_TOKENS);
    assert!(r.stream);
    assert_eq!(from_responses_body(&json!({"input": "just text"})).unwrap().messages[0].content, "just text");
    for bad in [
        json!({"input": []}),
        json!({"input": 7}),
        json!({"input": [{"type": "message", "role": "wizard", "content": "x"}]}),
        json!({"input": [{"type": "message", "role": "user", "content": [{"type": "input_image", "image_url": "x"}]}]}),
        json!({"input": "x", "tools": [{"type": "web_search"}]}),
        json!({"input": [{"type": "computer_call"}]}),
    ] {
        assert!(from_responses_body(&bad).is_err(), "{bad}");
    }

    let rig = Rig::new("resp-plain");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", false), &[]));
    assert_eq!(status_of(&resp), 200, "{resp}");
    let b = json_body(&resp);
    assert_eq!((b["object"].as_str(), b["status"].as_str(), b["model"].as_str()), (Some("response"), Some("completed"), Some("gpt-known")));
    assert_eq!(b["output"][0]["type"], "message");
    assert_eq!(b["output"][0]["content"][0]["type"], "output_text");
    assert_eq!(b["output"][0]["content"][0]["text"], "hello from the vendor");
    assert_eq!((b["usage"]["input_tokens"].as_u64(), b["usage"]["output_tokens"].as_u64()), (Some(12), Some(5)));
    assert!(!resp.contains(&rig.key));
    let up = upstream(&rig).pop().unwrap().to_string();
    assert!(up.contains(PROMPT) && up.contains("be brief"), "the input and instructions reached the vendor");
}

#[test]
fn function_call_round_trip() {
    // In: the agent replays a function call and its output; both reach the vendor as one tool turn.
    let v = json!({"model": "gpt-known", "input": [
        {"type": "message", "role": "user", "content": "list files"},
        {"type": "function_call", "call_id": "call_7", "name": "shell", "arguments": "{\"cmd\":\"ls\"}"},
        {"type": "function_call_output", "call_id": "call_7", "output": "a.txt"}
    ], "tools": [{"type": "function", "name": "shell", "parameters": {"type": "object"}}]});
    let r = from_responses_body(&v).unwrap();
    assert_eq!(r.messages[1].role, Role::Assistant);
    assert_eq!(r.messages[1].tool_calls[0].id, "call_7");
    assert_eq!(r.messages[1].tool_calls[0].arguments, "{\"cmd\":\"ls\"}");
    assert_eq!((r.messages[2].role, r.messages[2].tool_call_id.as_deref(), r.messages[2].content.as_str()), (Role::Tool, Some("call_7"), "a.txt"));
    let rig = Rig::new("resp-fc");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), v.to_string().into_bytes(), &[]));
    assert_eq!(status_of(&resp), 200, "{resp}");
    let up = upstream(&rig).pop().unwrap().to_string();
    assert!(up.contains("call_7") && up.contains("a.txt") && up.contains("shell"), "{up}");
    // Out: a model tool call becomes a function_call output item, plain and streamed.
    let answer = ChatResponse {
        content: String::new(),
        tool_calls: vec![ToolCall { id: "call_9".into(), name: "shell".into(), arguments: "{\"cmd\":\"pwd\"}".into() }],
        usage: Some(Usage { input_tokens: 3, output_tokens: 4 }),
        finish: FinishReason::ToolCalls,
    };
    let j = response_json("resp_x", "gpt-known", &answer);
    assert_eq!(j["output"][0]["type"], "function_call");
    assert_eq!((j["output"][0]["call_id"].as_str(), j["output"][0]["name"].as_str()), (Some("call_9"), Some("shell")));
    assert_eq!(j["output"][0]["arguments"], "{\"cmd\":\"pwd\"}");
    let mut out = Vec::new();
    let mut st = StreamState::default();
    write_stream_tail(&mut out, &mut st, "resp_x", "gpt-known", &answer).unwrap();
    let s = String::from_utf8(out).unwrap();
    for ev in ["response.output_item.added", "response.function_call_arguments.delta", "response.function_call_arguments.done", "response.output_item.done", "response.completed"] {
        assert!(s.contains(&format!("event: {ev}\n")), "{ev}: {s}");
    }
    assert!(s.find("function_call_arguments.done").unwrap() < s.find("response.completed").unwrap());
}

#[test]
fn stream_completed_only_after_end_record() {
    let rig = Rig::new("resp-stream");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", true), &[]));
    assert_eq!(status_of(&resp), 200, "{resp}");
    assert!(resp.contains("text/event-stream"));
    assert!(resp.contains("event: response.created\n"));
    assert!(resp.contains("event: response.output_text.delta\n"));
    assert!(resp.contains("\"delta\":\"hello \""), "{resp}");
    let last = resp.trim_end().rsplit("\n\n").next().unwrap();
    assert!(last.starts_with("event: response.completed\n"), "{last}");
    assert!(last.contains("\"input_tokens\":12"), "{last}");
    let seqs: Vec<u64> = resp.lines().filter_map(|l| l.strip_prefix("data: ")).map(|d| serde_json::from_str::<Value>(d).unwrap()["sequence_number"].as_u64().unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "sequence numbers count up: {seqs:?}");
    assert!(rig.log_text().contains("\"end\""));
    assert!(!resp.contains(&rig.key));

    // The usage log breaks during the call: no response.completed, an error event instead.
    let rig = Rig::new("resp-stream-nolog");
    let p = log_path(&rig.dir.0);
    *rig.vendor.during_call.lock().unwrap() = Some(Box::new(move || {
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::create_dir_all(&p);
    }));
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", true), &[]));
    assert!(!resp.contains("response.completed"), "{resp}");
    assert!(resp.contains("usage_log_unavailable"), "{resp}");
}

#[test]
fn previous_response_id_refused() {
    let rig = Rig::new("resp-stateless");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    for extra in [json!({"previous_response_id": "resp_1"}), json!({"store": true}), json!({"conversation": "conv_1"})] {
        let mut v: Value = serde_json::from_slice(&body("gpt-known", false)).unwrap();
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        let resp = serve(&rig, &post(g.bearer.expose(), v.to_string().into_bytes(), &[]));
        assert_eq!(status_of(&resp), 400, "{extra}: {resp}");
        assert!(resp.contains("stateless proxy: send full input"), "{resp}");
    }
    assert_eq!(rig.vendor.calls(), 0);
}

#[test]
fn model_in_body_cannot_override_route() {
    let rig = Rig::new("resp-model");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-other", false), &[]));
    assert_eq!(status_of(&resp), 400, "{resp}");
    assert!(resp.contains("different model than its route"));
    assert_eq!(rig.vendor.calls(), 0);
    let mut v: Value = serde_json::from_slice(&body("", false)).unwrap();
    v.as_object_mut().unwrap().remove("model");
    let resp = serve(&rig, &post(g.bearer.expose(), v.to_string().into_bytes(), &[]));
    assert_eq!(status_of(&resp), 200, "no model in the body means the route's");
    assert_eq!(json_body(&resp)["model"], "gpt-known");
}

#[test]
fn caps_apply_to_responses() {
    let rig = Rig::new("resp-caps");
    rig.proxy.with_state(|g, _| g.member_halt("openai", 1));
    let _ = rig.proxy.with_state(|g, _| rig.proxy.save_guard(&mut *g));
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    for stream in [false, true] {
        let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", stream), &[]));
        assert_eq!(status_of(&resp), 423, "{resp}");
        assert!(resp.contains("provider_halted") && !resp.contains("text/event-stream"));
    }
    assert_eq!(rig.vendor.calls(), 0);
}

#[test]
fn responses_usage_is_recorded_under_the_route_session() {
    // Cost attribution: every call lands in the usage log under the route's session label, which
    // for an ACP agent is `ag:<agent id>:<hex>` (agent_auth::mint_agent_route).
    let rig = Rig::new("resp-attr");
    let mut route = rig.route("gpt-known");
    route.session_id = "ag:codex:00000000000000aa".into();
    let g = rig.proxy.mint_route(route, rig.gate()).unwrap();
    assert_eq!(status_of(&serve(&rig, &post(g.bearer.expose(), body("gpt-known", false), &[]))), 200);
    let end = rig.log_text().lines().rev().find(|l| l.contains("\"end\"")).unwrap().to_string();
    assert!(end.contains("\"session\":\"ag:codex:00000000000000aa\""), "{end}");
    assert!(end.contains("\"tokensIn\":12") && end.contains("\"tokensOut\":5"), "{end}");
    assert!(!rig.log_text().contains(PROMPT), "no content in the log");
}

/// The events of a stream tail, in order, as (event name, data).
fn tail_events(st: &mut StreamState, r: &ChatResponse) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    write_stream_tail(&mut out, st, "resp_x", "gpt-known", r).unwrap();
    String::from_utf8(out)
        .unwrap()
        .split("\n\n")
        .filter(|b| !b.is_empty())
        .map(|b| {
            let mut l = b.lines();
            let name = l.next().unwrap().strip_prefix("event: ").unwrap().to_string();
            let data = serde_json::from_str(l.next().unwrap().strip_prefix("data: ").unwrap()).unwrap();
            (name, data)
        })
        .collect()
}

fn names(evs: &[(String, Value)]) -> Vec<&str> {
    evs.iter().map(|(n, _)| n.as_str()).collect()
}

#[test]
fn truncated_or_filtered_stream_ends_incomplete() {
    // A token limit hit mid function call: the call is not presented as ready to run.
    let cut = ChatResponse {
        content: String::new(),
        tool_calls: vec![ToolCall { id: "call_1".into(), name: "shell".into(), arguments: "{\"cmd\":\"rm".into() }],
        usage: Some(Usage { input_tokens: 3, output_tokens: 50 }),
        finish: FinishReason::Length,
    };
    let evs = tail_events(&mut StreamState::default(), &cut);
    let n = names(&evs);
    assert_eq!(n.last(), Some(&"response.incomplete"), "{n:?}");
    assert!(!n.contains(&"response.completed") && !n.contains(&"response.function_call_arguments.done"), "{n:?}");
    let done = &evs.iter().find(|(k, _)| k == "response.output_item.done").unwrap().1;
    assert_eq!(done["item"]["status"], "incomplete");
    let fin = &evs.last().unwrap().1["response"];
    assert_eq!((fin["status"].as_str(), fin["incomplete_details"]["reason"].as_str()), (Some("incomplete"), Some("max_output_tokens")));
    assert_eq!(fin["output"][0]["status"], "incomplete");
    assert_eq!(response_json("r", "m", &cut)["output"][0]["status"], "incomplete");

    // A content filter after some streamed text.
    let mut st = StreamState::default();
    let mut sink = Vec::new();
    text_delta(&mut sink, &mut st, "partial ").unwrap();
    let filtered = ChatResponse { content: "partial ".into(), tool_calls: vec![], usage: None, finish: FinishReason::ContentFilter };
    let evs = tail_events(&mut st, &filtered);
    assert_eq!(names(&evs).last(), Some(&"response.incomplete"));
    assert_eq!(evs.last().unwrap().1["response"]["incomplete_details"]["reason"], "content_filter");
    assert_eq!(evs.iter().find(|(k, _)| k == "response.output_item.done").unwrap().1["item"]["status"], "incomplete");
}

#[test]
fn unstreamed_text_and_indexes_match_the_final_response() {
    // The adapter returned a refusal without streaming it, plus a call: the stream carries the
    // refusal as message 0 and the call at index 1, as the terminal response does.
    let r = ChatResponse {
        content: "I can't help with that".into(),
        tool_calls: vec![ToolCall { id: "call_2".into(), name: "shell".into(), arguments: "{}".into() }],
        usage: None,
        finish: FinishReason::Stop,
    };
    let evs = tail_events(&mut StreamState::default(), &r);
    let delta = evs.iter().find(|(k, _)| k == "response.output_text.delta").expect("refusal streamed");
    assert_eq!(delta.1["delta"], "I can't help with that");
    let added: Vec<(u64, String)> = evs
        .iter()
        .filter(|(k, _)| k == "response.output_item.added")
        .map(|(_, d)| (d["output_index"].as_u64().unwrap(), d["item"]["type"].as_str().unwrap().to_string()))
        .collect();
    let fin = &evs.last().unwrap().1["response"]["output"];
    for (i, kind) in &added {
        assert_eq!(fin[*i as usize]["type"].as_str(), Some(kind.as_str()), "index {i}");
    }
    assert_eq!(added.len(), fin.as_array().unwrap().len());

    // Streamed text plus an unstreamed suffix: only the suffix is added, the done text is whole.
    let mut st = StreamState::default();
    text_delta(&mut Vec::new(), &mut st, "abc").unwrap();
    let r = ChatResponse { content: "abcdef".into(), tool_calls: vec![], usage: None, finish: FinishReason::Stop };
    let evs = tail_events(&mut st, &r);
    let deltas: Vec<&Value> = evs.iter().filter(|(k, _)| k == "response.output_text.delta").map(|(_, d)| &d["delta"]).collect();
    assert_eq!(deltas, vec![&json!("def")]);
    assert_eq!(evs.iter().find(|(k, _)| k == "response.output_text.done").unwrap().1["text"], "abcdef");
    assert_eq!(names(&evs).last(), Some(&"response.completed"));
}

#[test]
fn tool_selection_is_honoured_or_refused() {
    let tools = json!([{"type": "function", "name": "shell", "parameters": {"type": "object"}}]);
    let with = |extra: Value| {
        let mut v = json!({"input": "hi", "tools": tools});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    assert_eq!(from_responses_body(&with(json!({}))).unwrap().tools.len(), 1);
    assert_eq!(from_responses_body(&with(json!({"tool_choice": "auto"}))).unwrap().tools.len(), 1);
    assert!(from_responses_body(&with(json!({"tool_choice": "none"}))).unwrap().tools.is_empty());
    for bad in [
        json!({"tool_choice": "required"}),
        json!({"tool_choice": {"type": "function", "name": "shell"}}),
    ] {
        let e = from_responses_body(&with(bad.clone())).unwrap_err();
        assert!(e.contains("tool_choice"), "{bad}: {e}");
    }
    let strict = json!({"input": "hi", "tools": [{"type": "function", "name": "shell", "strict": true, "parameters": {"type": "object"}}]});
    assert!(from_responses_body(&strict).unwrap_err().contains("strict"));

    // tool_choice none end to end: the vendor sees no tool definition.
    let rig = Rig::new("resp-toolchoice");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let mut v = with(json!({"tool_choice": "none"}));
    v["input"] = json!(PROMPT);
    let resp = serve(&rig, &post(g.bearer.expose(), v.to_string().into_bytes(), &[]));
    assert_eq!(status_of(&resp), 200, "{resp}");
    assert!(!upstream(&rig).pop().unwrap().to_string().contains("shell"));
    let resp = serve(&rig, &post(g.bearer.expose(), with(json!({"tool_choice": "required"})).to_string().into_bytes(), &[]));
    assert_eq!(status_of(&resp), 400, "{resp}");
    assert_eq!(rig.vendor.calls(), 1, "a refused tool_choice never reaches the vendor");

    // parallel_tool_calls false: one call per turn.
    let call = |id: &str| ToolCall { id: id.into(), name: "shell".into(), arguments: "{}".into() };
    let mut r = ChatResponse { content: String::new(), tool_calls: vec![call("a"), call("b")], usage: None, finish: FinishReason::ToolCalls };
    enforce_tool_policy(&json!({"parallel_tool_calls": true}), &mut r);
    assert_eq!(r.tool_calls.len(), 2);
    enforce_tool_policy(&json!({"parallel_tool_calls": false}), &mut r);
    assert_eq!(r.tool_calls.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["a"]);
}

#[test]
fn second_review_round_payloads_limits_and_tool_choice_on_the_answer() {
    // tool_choice none holds on the answer too: a call a vendor returns anyway never reaches the agent.
    let call = ToolCall { id: "c".into(), name: "shell".into(), arguments: "{}".into() };
    let mut r = ChatResponse { content: "hi".into(), tool_calls: vec![call.clone()], usage: None, finish: FinishReason::ToolCalls };
    enforce_tool_policy(&json!({"tool_choice": "none"}), &mut r);
    assert!(r.tool_calls.is_empty());

    // An explicit max_output_tokens must be a positive integer; absent means the default.
    assert_eq!(from_responses_body(&json!({"input": "x"})).unwrap().max_tokens, 0);
    for bad in [json!(0), json!(-1), json!(2.5), json!("100")] {
        let e = from_responses_body(&json!({"input": "x", "max_output_tokens": bad.clone()})).unwrap_err();
        assert!(e.contains("max_output_tokens"), "{bad}: {e}");
    }

    // A refusal fragment the adapter added between streamed fragments cannot be placed: the
    // answer is refused (serve writes an error event), never reordered or scrambled.
    let mut st = StreamState::default();
    let mut sink = Vec::new();
    text_delta(&mut sink, &mut st, "ab").unwrap();
    text_delta(&mut sink, &mut st, "cd").unwrap();
    let interleaved = ChatResponse { content: "abXYcd".into(), tool_calls: vec![], usage: None, finish: FinishReason::Stop };
    assert!(!stream_consistent(&interleaved, &st.text));
    assert_eq!(unstreamed_part("HiNo wayok", "Hiok"), None, "no character-level guessing");
    // A suffix the adapter added after the streamed text is appended; done text equals the deltas.
    let r = ChatResponse { content: "abcdXY".into(), tool_calls: vec![call], usage: None, finish: FinishReason::Stop };
    assert!(stream_consistent(&r, &st.text));
    let evs = tail_events(&mut st, &r);
    let added: String = evs.iter().filter(|(k, _)| k == "response.output_text.delta").map(|(_, d)| d["delta"].as_str().unwrap().to_string()).collect();
    let done = evs.iter().find(|(k, _)| k == "response.output_text.done").unwrap().1["text"].as_str().unwrap().to_string();
    assert_eq!((added.as_str(), done.as_str()), ("XY", "abcdXY"));
    assert_eq!(evs.last().unwrap().1["response"]["output"][0]["content"][0]["text"], "abcdXY");

    // Event payloads carry the schema's fields: the call's name on arguments.done, logprobs on text.
    let args_done = &evs.iter().find(|(k, _)| k == "response.function_call_arguments.done").unwrap().1;
    assert_eq!(args_done["name"], "shell");
    for (k, d) in &evs {
        if k == "response.output_text.delta" || k == "response.output_text.done" {
            assert!(d["logprobs"].is_array(), "{k}: {d}");
        }
    }
}

/// A Responses answer from the scripted vendor whose only output is one function call.
fn function_call_answer(stream: bool) -> String {
    let item = json!({"type": "function_call", "call_id": "call_v", "name": "shell", "arguments": "{}", "status": "completed"});
    let response = json!({"object": "response", "status": "completed", "output": [item],
        "usage": {"input_tokens": 3, "output_tokens": 2}, "incomplete_details": null});
    if !stream {
        return response.to_string();
    }
    format!(
        "event: response.output_item.done\ndata: {}\n\nevent: response.completed\ndata: {}\n\n",
        json!({"type": "response.output_item.done", "item": item}),
        json!({"type": "response.completed", "response": response})
    )
}

#[test]
fn tool_choice_none_drops_a_vendor_call_at_the_endpoint() {
    // The vendor returns a function call although the request disabled tools: neither response
    // path hands it to the agent.
    for stream in [false, true] {
        let rig = Rig::new("resp-none-answer");
        *rig.vendor.raw_responses.lock().unwrap() = Some(function_call_answer(stream));
        let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
        let v = json!({"input": PROMPT, "stream": stream, "tool_choice": "none",
                       "tools": [{"type": "function", "name": "shell", "parameters": {"type": "object"}}]});
        let resp = serve(&rig, &post(g.bearer.expose(), v.to_string().into_bytes(), &[]));
        assert_eq!(status_of(&resp), 200, "{resp}");
        assert!(!resp.contains("call_v") && !resp.contains("function_call"), "stream={stream}: {resp}");
        // Control: with tools allowed the same vendor answer does reach the agent.
        let rig = Rig::new("resp-auto-answer");
        *rig.vendor.raw_responses.lock().unwrap() = Some(function_call_answer(stream));
        let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
        let mut v = v.clone();
        v["tool_choice"] = json!("auto");
        let resp = serve(&rig, &post(g.bearer.expose(), v.to_string().into_bytes(), &[]));
        assert!(resp.contains("call_v"), "stream={stream}: {resp}");
    }
}

#[test]
fn interleaved_refusal_ends_the_stream_with_an_error_at_the_endpoint() {
    // The vendor streams "Hi", a refusal "No way" (never passed to the text callback), then "ok":
    // the final text does not continue the streamed text, so the stream ends with an error event.
    let ev = |kind: &str, extra: Value| {
        let mut d = extra;
        d["type"] = json!(kind);
        format!("event: {kind}\ndata: {d}\n\n")
    };
    let response = json!({"object": "response", "status": "completed", "output": [],
        "usage": {"input_tokens": 3, "output_tokens": 2}, "incomplete_details": null});
    let script = [
        ev("response.output_text.delta", json!({"delta": "Hi"})),
        ev("response.refusal.delta", json!({"delta": "No way"})),
        ev("response.output_text.delta", json!({"delta": "ok"})),
        ev("response.completed", json!({"response": response})),
    ]
    .concat();
    let rig = Rig::new("resp-interleaved");
    *rig.vendor.raw_responses.lock().unwrap() = Some(script);
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), body("gpt-known", true), &[]));
    assert_eq!(status_of(&resp), 200, "{resp}");
    let last = resp.trim_end().rsplit("\n\n").next().unwrap();
    assert!(last.starts_with("event: error\n"), "{last}");
    assert!(!resp.contains("response.completed") && !resp.contains("response.incomplete"), "{resp}");
}

// ACP-LOCALFIX (0.6.2, inventory A-11): Codex 0.177.3 sends some of its function tools grouped
// under a tool namespace (`{"type": "namespace", "name": ..., "tools": [function tools]}`) and
// expects a call of one back as a function_call item that names the namespace. Seen on build host
// 2, 2026-12-14, from the bundled `codex` with the config Core writes: exec_command, write_stdin,
// view_image and list_agent_models as functions; message_user, multi_agent_v1 and goals as
// namespaces; and the hosted web_search tool. A namespace is carried (its tools reach the model
// as function tools under one flat name each); a hosted tool is still refused, and Core's Codex
// config switches web search off.

fn namespaced_body() -> Value {
    json!({"model": "gpt-known", "input": "hi", "tools": [
        {"type": "function", "name": "exec_command", "strict": false, "parameters": {"type": "object"}},
        {"type": "namespace", "name": "message_user", "description": "Ask the user questions.", "tools": [
            {"type": "function", "name": "request_user_input", "description": "ask", "strict": false,
             "parameters": {"type": "object", "properties": {"questions": {"type": "array"}}}}]},
        {"type": "namespace", "name": "goals", "tools": [
            {"type": "function", "name": "get", "parameters": {"type": "object"}},
            {"type": "function", "name": "set", "parameters": {"type": "object"}}]}]})
}

#[test]
fn namespace_tools_reach_the_model_as_function_tools() {
    let r = from_responses_body(&namespaced_body()).expect("a namespace of function tools is carried");
    let names: Vec<&str> = r.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["exec_command", "message_user__request_user_input", "goals__get", "goals__set"]);
    assert_eq!(r.tools[1].description, "ask");
    assert_eq!(r.tools[1].parameters["properties"]["questions"]["type"], "array");
    // With tool_choice none nothing is offered, namespaced or not.
    let mut none = namespaced_body();
    none["tool_choice"] = json!("none");
    assert!(from_responses_body(&none).unwrap().tools.is_empty());
}

#[test]
fn a_namespaced_call_in_the_history_keeps_the_name_the_model_saw() {
    let mut v = namespaced_body();
    v["input"] = json!([
        {"type": "message", "role": "user", "content": "ask me"},
        {"type": "function_call", "call_id": "call_1", "namespace": "message_user", "name": "request_user_input", "arguments": "{}"},
        {"type": "function_call_output", "call_id": "call_1", "output": "unavailable"}]);
    let r = from_responses_body(&v).unwrap();
    assert_eq!(r.messages[1].tool_calls[0].name, "message_user__request_user_input");
    assert_eq!(r.messages[2].tool_call_id.as_deref(), Some("call_1"));
}

#[test]
fn a_models_call_of_a_namespaced_tool_goes_back_with_its_namespace() {
    let names = ToolNames::of(&namespaced_body());
    let r = ChatResponse {
        content: String::new(),
        tool_calls: vec![
            ToolCall { id: "call_1".into(), name: "message_user__request_user_input".into(), arguments: "{}".into() },
            ToolCall { id: "call_2".into(), name: "exec_command".into(), arguments: "{\"cmd\":\"ls\"}".into() },
        ],
        usage: None,
        finish: FinishReason::ToolCalls,
    };
    let v = response_json_with("resp_1", "gpt-known", &r, &names);
    assert_eq!((v["output"][0]["namespace"].as_str(), v["output"][0]["name"].as_str()), (Some("message_user"), Some("request_user_input")));
    assert_eq!(v["output"][0]["call_id"], "call_1");
    assert_eq!(v["output"][1]["name"], "exec_command");
    assert!(v["output"][1].get("namespace").is_none(), "a plain function carries no namespace: {v}");
    // Streamed: the item events and the terminal response say the same.
    let mut out = Vec::new();
    let mut st = StreamState::default();
    write_stream_tail_with(&mut out, &mut st, "resp_1", "gpt-known", &r, &names).unwrap();
    let text = String::from_utf8(out).unwrap();
    let datas: Vec<Value> = text.lines().filter_map(|l| l.strip_prefix("data: ")).map(|d| serde_json::from_str(d).unwrap()).collect();
    let done: Vec<&Value> = datas.iter().filter(|d| d["type"] == "response.output_item.done").collect();
    assert_eq!((done[0]["item"]["namespace"].as_str(), done[0]["item"]["name"].as_str()), (Some("message_user"), Some("request_user_input")));
    assert!(done[1]["item"].get("namespace").is_none());
    let args_done: Vec<&Value> = datas.iter().filter(|d| d["type"] == "response.function_call_arguments.done").collect();
    assert_eq!(args_done[0]["name"], "request_user_input");
    let last = datas.last().unwrap();
    assert_eq!(last["type"], "response.completed");
    assert_eq!(last["response"]["output"][0]["namespace"], "message_user");
    // Without the request's namespaces a flat name is left as the model gave it.
    let plain = response_json("resp_1", "gpt-known", &r);
    assert_eq!(plain["output"][0]["name"], "message_user__request_user_input");
}

#[test]
fn a_namespace_holds_function_tools_only_and_no_name_twice() {
    let hosted = json!({"model": "m", "input": "hi", "tools": [
        {"type": "namespace", "name": "web", "tools": [{"type": "web_search"}]}]});
    assert!(from_responses_body(&hosted).unwrap_err().contains("only function tools"));
    let strict = json!({"model": "m", "input": "hi", "tools": [
        {"type": "namespace", "name": "ns", "tools": [{"type": "function", "name": "f", "strict": true}]}]});
    assert!(from_responses_body(&strict).unwrap_err().contains("strict"));
    let unnamed = json!({"model": "m", "input": "hi", "tools": [
        {"type": "namespace", "tools": [{"type": "function", "name": "f"}]}]});
    assert!(from_responses_body(&unnamed).unwrap_err().contains("namespace needs a name"));
    let twice = json!({"model": "m", "input": "hi", "tools": [
        {"type": "function", "name": "ns__f"},
        {"type": "namespace", "name": "ns", "tools": [{"type": "function", "name": "f"}]}]});
    assert!(from_responses_body(&twice).unwrap_err().contains("share the name"));
    // A hosted tool at the top level is refused as before.
    let web = json!({"model": "m", "input": "hi", "tools": [{"type": "web_search"}]});
    assert!(from_responses_body(&web).unwrap_err().contains("only function tools are supported, not web_search"));
}

#[test]
fn a_namespaced_call_round_trips_through_the_proxy() {
    let rig = Rig::new("resp-ns");
    let g = rig.proxy.mint_route(rig.route("gpt-known"), rig.gate()).unwrap();
    let resp = serve(&rig, &post(g.bearer.expose(), namespaced_body().to_string().into_bytes(), &[]));
    assert_eq!(status_of(&resp), 200, "{resp}");
    let up = upstream(&rig).pop().unwrap().to_string();
    assert!(up.contains("message_user__request_user_input") && up.contains("goals__set"), "{up}");
    assert!(!up.contains("\"namespace\""), "the vendor sees function tools only: {up}");
}
