//! L1-WP10 (v060) — `POST /v1/responses` on the loopback model proxy, for agents that speak the
//! OpenAI Responses API (Codex). Planset v060 `lanes/L1_AGENT_RUNTIME.md` WP10.
//!
//! The Responses body is translated to the proxy's internal [`ChatRequest`] and runs the same
//! seven steps as `/v1/chat/completions` (resolve, egress, guard, begin, key, call, end). The route
//! binds provider and model; a body may only repeat the route's model. The proxy is stateless:
//! `previous_response_id`, `conversation` and `store: true` are refused, so an agent sends its full
//! input each turn. `reasoning` input items (a vendor's opaque state) are dropped for the same
//! reason. Only `function` tools and text content are carried; function tools grouped under a
//! tool namespace (Codex) are carried too, each under one flat name ([`ToolNames`]), and a call of
//! one goes back with its namespace. A hosted tool is refused. Tool selection is honoured or
//! refused, never dropped: `tool_choice: "none"` sends no tools upstream, `"auto"` is the default,
//! and any other choice (or a `strict: true` schema) is a 400. `parallel_tool_calls: false` keeps
//! only the model's first call.
//!
//! Which path reaches the vendor: always this translation. For OpenAI the adapter then calls the
//! vendor's own Responses endpoint on its pinned host (`provider_openai.rs`); every other vendor
//! gets its own wire from its adapter.
//!
//! A local model route (`RouteScope::LocalAgent`) is answered by the same translation
//! ([`serve_with`]): `lanes::l1::local_forward` makes the call on the chat-completions wire every
//! local server speaks, with no spend guard and no usage record (nothing leaves the device).
//!
//! A streamed answer is server-sent events typed as the Responses API types them; the final
//! `response.completed` is written only after the call's usage end record is.

use crate::model_provider::{
    ChatMessage, ChatRequest, ChatResponse, FinishReason, ProviderError, Role, ToolCall, ToolDef,
};
use crate::model_proxy::{ModelProxy, ProxyError};
use crate::model_proxy_http::{error_body, write_json};
use serde_json::{json, Value};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const STATELESS: &str = "stateless proxy: send full input";

fn text_of(content: Option<&Value>) -> Result<String, String> {
    match content {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Array(parts)) => {
            let mut out = String::new();
            for p in parts {
                match (
                    p.get("type").and_then(Value::as_str),
                    p.get("text").and_then(Value::as_str),
                ) {
                    (Some("input_text" | "output_text" | "text"), Some(t)) => out.push_str(t),
                    _ => return Err("only text content parts are supported".into()),
                }
            }
            Ok(out)
        }
        Some(_) => Err("content must be text".into()),
    }
}

fn input_item(messages: &mut Vec<ChatMessage>, item: &Value) -> Result<(), String> {
    let s = |k: &str| item.get(k).and_then(Value::as_str);
    match s("type").unwrap_or("message") {
        "message" => messages.push(ChatMessage {
            role: s("role")
                .and_then(Role::parse)
                .ok_or("a message needs a role of system, developer, user or assistant")?,
            content: text_of(item.get("content"))?,
            tool_calls: vec![],
            tool_call_id: None,
        }),
        "function_call" => {
            let name = s("name").ok_or("a function_call needs a name")?;
            let call = ToolCall {
                id: s("call_id")
                    .ok_or("a function_call needs a call_id")?
                    .to_string(),
                // A call of a namespaced tool is replayed under the name the model saw.
                name: match s("namespace") {
                    Some(ns) => flat_name(ns, name),
                    None => name.to_string(),
                },
                arguments: s("arguments").unwrap_or("{}").to_string(),
            };
            match messages.last_mut() {
                Some(m) if m.role == Role::Assistant && m.tool_call_id.is_none() => {
                    m.tool_calls.push(call)
                }
                _ => messages.push(ChatMessage {
                    role: Role::Assistant,
                    content: String::new(),
                    tool_calls: vec![call],
                    tool_call_id: None,
                }),
            }
        }
        "function_call_output" => messages.push(ChatMessage {
            role: Role::Tool,
            content: text_of(item.get("output"))?,
            tool_calls: vec![],
            tool_call_id: Some(
                s("call_id")
                    .ok_or("a function_call_output needs a call_id")?
                    .to_string(),
            ),
        }),
        "reasoning" => {}
        other => return Err(format!("input items of type {other} are not supported")),
    }
    Ok(())
}

/// The one name a namespaced function tool has for the model: `<namespace>__<name>`.
fn flat_name(namespace: &str, name: &str) -> String {
    if namespace.ends_with("__") {
        format!("{namespace}{name}")
    } else {
        format!("{namespace}__{name}")
    }
}

/// The namespaced function tools of one request: the flat name each has for the model, with the
/// namespace and name the agent knows it by. A model's call is matched against this list only, so
/// a plain function whose name happens to hold `__` is never split.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ToolNames(Vec<(String, String, String)>);

impl ToolNames {
    /// The namespaced tools of a Responses body (none for a body without tool namespaces).
    pub fn of(v: &Value) -> ToolNames {
        let mut out = Vec::new();
        for t in v
            .get("tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).map(str::to_string);
            if s(t, "type").as_deref() != Some("namespace") {
                continue;
            }
            let Some(ns) = s(t, "name") else { continue };
            for inner in t
                .get("tools")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(name) = s(inner, "name") {
                    out.push((flat_name(&ns, &name), ns.clone(), name));
                }
            }
        }
        ToolNames(out)
    }

    /// The namespace (if any) and name the agent knows the model's tool `flat` by.
    fn agent_name<'a>(&'a self, flat: &'a str) -> (Option<&'a str>, &'a str) {
        match self.0.iter().find(|(f, _, _)| f == flat) {
            Some((_, ns, name)) => (Some(ns.as_str()), name.as_str()),
            None => (None, flat),
        }
    }
}

/// One function tool of a Responses body, under `namespace` when it sits in one.
fn function_tool(t: &Value, namespace: Option<&str>) -> Result<ToolDef, String> {
    if t.get("strict") == Some(&json!(true)) {
        return Err("strict function schemas are not supported: send strict false".into());
    }
    let name = t
        .get("name")
        .and_then(Value::as_str)
        .ok_or("a tool needs a name")?;
    Ok(ToolDef {
        name: match namespace {
            Some(ns) => flat_name(ns, name),
            None => name.to_string(),
        },
        description: t
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        parameters: t
            .get("parameters")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object"})),
    })
}

/// Whether the body's `tool_choice` lets the model call tools: `auto` (or absent) yes, `none` no.
/// Any other choice cannot be carried to every vendor, so it is refused rather than ignored.
fn tools_allowed(v: &Value) -> Result<bool, String> {
    match v.get("tool_choice") {
        None | Some(Value::Null) => Ok(true),
        Some(Value::String(c)) if c == "auto" => Ok(true),
        Some(Value::String(c)) if c == "none" => Ok(false),
        Some(other) => Err(format!(
            "tool_choice {other} is not supported: use \"auto\" or \"none\""
        )),
    }
}

/// Tool selection enforced on the answer, not only on the request: with `tool_choice: "none"` no
/// call reaches the agent even if a vendor returns one; `parallel_tool_calls: false` keeps at most
/// one call per turn.
pub fn enforce_tool_policy(v: &Value, r: &mut ChatResponse) {
    if v.get("tool_choice") == Some(&json!("none")) {
        r.tool_calls.clear();
    }
    if v.get("parallel_tool_calls") == Some(&json!(false)) {
        r.tool_calls.truncate(1);
    }
}

/// `max_output_tokens`: absent means the proxy's default; when present it must be a positive
/// integer (capped at the proxy's maximum), never silently replaced by the default.
fn max_output_tokens(v: &Value) -> Result<u32, String> {
    match v.get("max_output_tokens") {
        None | Some(Value::Null) => Ok(0),
        Some(n) => n
            .as_u64()
            .filter(|n| *n > 0)
            .map(|n| n.min(u64::from(crate::model_proxy::MAX_OUTPUT_TOKENS)) as u32)
            .ok_or_else(|| "max_output_tokens must be a positive integer".to_string()),
    }
}

/// What the adapter added after the streamed text without streaming it: `full` past `streamed`
/// when `streamed` is an exact prefix of it. `None` otherwise (text added between streamed
/// fragments, a refusal interleaved with output, say), which the caller treats as an error rather
/// than guess where the fragments went.
pub(crate) fn unstreamed_part(full: &str, streamed: &str) -> Option<String> {
    full.strip_prefix(streamed).map(str::to_string)
}

/// Whether a streamed answer can end as a reply: its final text continues what was streamed.
pub(crate) fn stream_consistent(r: &ChatResponse, streamed: &str) -> bool {
    streamed.is_empty() || unstreamed_part(&r.content, streamed).is_some()
}

/// A Responses API body → the internal request.
pub fn from_responses_body(v: &Value) -> Result<ChatRequest, String> {
    let set = |k: &str| v.get(k).is_some_and(|x| !x.is_null());
    if set("previous_response_id") || set("conversation") || v.get("store") == Some(&json!(true)) {
        return Err(STATELESS.into());
    }
    let allow_tools = tools_allowed(v)?;
    let mut messages = Vec::new();
    if let Some(i) = v
        .get("instructions")
        .and_then(Value::as_str)
        .filter(|i| !i.is_empty())
    {
        messages.push(ChatMessage {
            role: Role::System,
            content: i.to_string(),
            tool_calls: vec![],
            tool_call_id: None,
        });
    }
    match v.get("input") {
        Some(Value::String(t)) => messages.push(ChatMessage {
            role: Role::User,
            content: t.clone(),
            tool_calls: vec![],
            tool_call_id: None,
        }),
        Some(Value::Array(items)) if !items.is_empty() && items.len() <= 4096 => {
            for item in items {
                input_item(&mut messages, item)?;
            }
        }
        _ => return Err("input must be text or an array of 1 to 4096 items".into()),
    }
    if messages.is_empty() {
        return Err("input holds no message".into());
    }
    let mut tools = Vec::new();
    for t in v
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if t.get("strict") == Some(&json!(true)) {
            return Err("strict function schemas are not supported: send strict false".into());
        }
        match t.get("type").and_then(Value::as_str) {
            Some("function") => tools.push(function_tool(t, None)?),
            // A group of function tools (Codex): each reaches the model under one flat name.
            Some("namespace") => {
                let ns = t
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|n| !n.is_empty())
                    .ok_or("a tool namespace needs a name")?;
                for inner in t
                    .get("tools")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if inner.get("type").and_then(Value::as_str) != Some("function") {
                        return Err(format!(
                            "only function tools are supported inside the tool namespace {ns}"
                        ));
                    }
                    tools.push(function_tool(inner, Some(ns))?);
                }
            }
            other => {
                return Err(format!(
                    "only function tools are supported, not {}",
                    other.unwrap_or("untyped")
                ))
            }
        }
    }
    for (i, t) in tools.iter().enumerate() {
        if tools[..i].iter().any(|u| u.name == t.name) {
            return Err(format!("two tools share the name {}", t.name));
        }
    }
    Ok(ChatRequest {
        model: v
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        messages,
        tools: if allow_tools { tools } else { Vec::new() },
        max_tokens: max_output_tokens(v)?,
        stream: v.get("stream").and_then(Value::as_bool).unwrap_or(false),
    })
}

fn message_item(text: &str, status: &str) -> Value {
    json!({"type": "message", "id": "msg_0", "role": "assistant", "status": status,
           "content": [{"type": "output_text", "text": text, "annotations": []}]})
}

fn call_item(i: usize, c: &ToolCall, status: &str, arguments: &str, names: &ToolNames) -> Value {
    let (namespace, name) = names.agent_name(&c.name);
    let mut item = json!({"type": "function_call", "id": format!("fc_{i}"), "call_id": c.id,
                          "name": name, "arguments": arguments, "status": status});
    if let Some(ns) = namespace {
        item["namespace"] = json!(ns);
    }
    item
}

/// Why the answer stopped short (a token limit or a content filter), if it did.
fn incomplete_reason(r: &ChatResponse) -> Option<&'static str> {
    match r.finish {
        FinishReason::Length => Some("max_output_tokens"),
        FinishReason::ContentFilter => Some("content_filter"),
        _ => None,
    }
}

/// The status every output item of `r` carries: a truncated answer's items are `incomplete`.
fn item_status(r: &ChatResponse) -> &'static str {
    if incomplete_reason(r).is_some() {
        "incomplete"
    } else {
        "completed"
    }
}

/// Whether the answer has a message item (always at output index 0 when it does).
fn has_message(r: &ChatResponse) -> bool {
    !r.content.is_empty() || r.tool_calls.is_empty()
}

/// The whole answer as a Responses API `response` object.
#[cfg(test)]
pub fn response_json(id: &str, model: &str, r: &ChatResponse) -> Value {
    response_json_with(id, model, r, &ToolNames::default())
}

/// [`response_json`] for a request with namespaced tools: a call of one names its namespace.
pub fn response_json_with(id: &str, model: &str, r: &ChatResponse, names: &ToolNames) -> Value {
    let mut output = Vec::new();
    let status = item_status(r);
    if has_message(r) {
        output.push(message_item(&r.content, status));
    }
    for (i, c) in r.tool_calls.iter().enumerate() {
        output.push(call_item(i, c, status, &c.arguments, names));
    }
    let incomplete = incomplete_reason(r);
    let created = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    json!({
        "id": id, "object": "response", "created_at": created, "model": model,
        "status": if incomplete.is_some() { "incomplete" } else { "completed" },
        "incomplete_details": incomplete.map(|reason| json!({"reason": reason})),
        "output": output,
        "usage": r.usage.map(|u| json!({"input_tokens": u.input_tokens, "output_tokens": u.output_tokens, "total_tokens": u.total()})),
    })
}

/// What a streamed answer has written so far.
#[derive(Default)]
pub struct StreamState {
    seq: u64,
    text_open: bool,
    text: String,
}

fn event(
    out: &mut dyn Write,
    st: &mut StreamState,
    kind: &str,
    mut data: Value,
) -> std::io::Result<()> {
    data["type"] = json!(kind);
    data["sequence_number"] = json!(st.seq);
    st.seq += 1;
    write!(out, "event: {kind}\ndata: {data}\n\n")?;
    out.flush()
}

fn stream_head(
    out: &mut dyn Write,
    st: &mut StreamState,
    id: &str,
    model: &str,
) -> std::io::Result<()> {
    write!(out, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
    let r = json!({"id": id, "object": "response", "model": model, "status": "in_progress", "output": []});
    event(out, st, "response.created", json!({"response": r}))
}

fn open_text(out: &mut dyn Write, st: &mut StreamState) -> std::io::Result<()> {
    if st.text_open {
        return Ok(());
    }
    st.text_open = true;
    event(
        out,
        st,
        "response.output_item.added",
        json!({"output_index": 0, "item": message_item("", "in_progress")}),
    )?;
    event(
        out,
        st,
        "response.content_part.added",
        json!({"item_id": "msg_0", "output_index": 0, "content_index": 0,
        "part": {"type": "output_text", "text": "", "annotations": []}}),
    )
}

fn text_delta(out: &mut dyn Write, st: &mut StreamState, t: &str) -> std::io::Result<()> {
    if t.is_empty() {
        return Ok(());
    }
    open_text(out, st)?;
    st.text.push_str(t);
    event(
        out,
        st,
        "response.output_text.delta",
        json!({"item_id": "msg_0", "output_index": 0, "content_index": 0, "delta": t,
               "logprobs": []}),
    )
}

/// Everything after the streamed text: any text the adapter returned without streaming it (a
/// refusal, say), the message's done events, each function call, then the terminal event. The
/// terminal event is `response.completed`, or `response.incomplete` when a token limit or a
/// content filter cut the answer short; the caller writes it only once the usage end record
/// exists. The items streamed here are exactly the final response's output, at the same indexes.
#[cfg(test)]
pub fn write_stream_tail(
    out: &mut dyn Write,
    st: &mut StreamState,
    id: &str,
    model: &str,
    r: &ChatResponse,
) -> std::io::Result<()> {
    write_stream_tail_with(out, st, id, model, r, &ToolNames::default())
}

/// [`write_stream_tail`] for a request with namespaced tools ([`response_json_with`]).
pub fn write_stream_tail_with(
    out: &mut dyn Write,
    st: &mut StreamState,
    id: &str,
    model: &str,
    r: &ChatResponse,
    names: &ToolNames,
) -> std::io::Result<()> {
    let mut fin = r.clone();
    // The text clients assemble from the deltas is the text of the done events and the terminal
    // response: the streamed text, then whatever the adapter added after it without streaming it.
    // (`serve` refuses an answer whose text does not continue the streamed text.)
    let rest = unstreamed_part(&fin.content, &st.text).unwrap_or_default();
    fin.content = format!("{}{rest}", st.text);
    let status = item_status(&fin);
    let mut index = 0;
    if has_message(&fin) {
        open_text(out, st)?;
        if !rest.is_empty() {
            text_delta(out, st, &rest)?;
        }
        st.text.clear();
        let text = fin.content.clone();
        event(
            out,
            st,
            "response.output_text.done",
            json!({"item_id": "msg_0", "output_index": 0, "content_index": 0, "text": text,
                   "logprobs": []}),
        )?;
        event(
            out,
            st,
            "response.content_part.done",
            json!({"item_id": "msg_0", "output_index": 0, "content_index": 0,
            "part": {"type": "output_text", "text": text, "annotations": []}}),
        )?;
        event(
            out,
            st,
            "response.output_item.done",
            json!({"output_index": 0, "item": message_item(&text, status)}),
        )?;
        index = 1;
    }
    for (i, c) in fin.tool_calls.iter().enumerate() {
        let (oi, item_id) = (index + i, format!("fc_{i}"));
        event(
            out,
            st,
            "response.output_item.added",
            json!({"output_index": oi, "item": call_item(i, c, "in_progress", "", names)}),
        )?;
        event(
            out,
            st,
            "response.function_call_arguments.delta",
            json!({"item_id": item_id, "output_index": oi, "delta": c.arguments}),
        )?;
        // A truncated call's arguments are not ready to run: no arguments.done, and the item
        // closes as incomplete.
        if status == "completed" {
            event(
                out,
                st,
                "response.function_call_arguments.done",
                json!({"item_id": item_id, "output_index": oi, "name": names.agent_name(&c.name).1,
                       "arguments": c.arguments}),
            )?;
        }
        event(
            out,
            st,
            "response.output_item.done",
            json!({"output_index": oi, "item": call_item(i, c, status, &c.arguments, names)}),
        )?;
    }
    let terminal = if status == "completed" {
        "response.completed"
    } else {
        "response.incomplete"
    };
    event(
        out,
        st,
        terminal,
        json!({"response": response_json_with(id, model, &fin, names)}),
    )
}

/// Serve one `/v1/responses` call whose guards, route and JSON body the caller has checked.
pub fn serve(
    proxy: &ModelProxy,
    token: &str,
    model: &str,
    body: &Value,
    conversation: Option<String>,
    out: &mut dyn Write,
) {
    let req = match from_responses_body(body) {
        Ok(r) => r,
        Err(m) => return write_json(out, 400, &error_body(&ProxyError::BadRequest(m))),
    };
    serve_with(model, body, req, out, &mut |req: ChatRequest,
                                            gone: Arc<AtomicBool>,
                                            on_text: &mut dyn FnMut(
        &str,
    )| {
        proxy.call_routed_until(token, req, conversation.clone(), gone, on_text)
    })
}

/// One model call for [`serve_with`]: the translated request, the flag the server sets when the
/// agent's socket breaks, and where text goes as it arrives.
pub(crate) type ModelCall<'a> = &'a mut dyn FnMut(
    ChatRequest,
    Arc<AtomicBool>,
    &mut dyn FnMut(&str),
) -> Result<ChatResponse, ProxyError>;

/// Answer one translated `/v1/responses` request (`req`, from [`from_responses_body`] of `body`)
/// in the Responses shape, whoever makes the model call: the proxy's routed vendor call
/// ([`serve`]) or a local model server (`lanes::l1::local_forward`).
pub(crate) fn serve_with(
    model: &str,
    body: &Value,
    req: ChatRequest,
    out: &mut dyn Write,
    call: ModelCall<'_>,
) {
    let id = format!("resp_{:016x}", rand::random::<u64>());
    let names = ToolNames::of(body);
    if !req.stream {
        match call(req, Arc::new(AtomicBool::new(false)), &mut |_| {}) {
            Ok(mut r) => {
                enforce_tool_policy(body, &mut r);
                write_json(out, 200, &response_json_with(&id, model, &r, &names))
            }
            Err(e) => write_json(out, e.http().0, &error_body(&e)),
        }
        return;
    }
    let mut st = StreamState::default();
    let (mut started, mut broken) = (false, false);
    let gone = Arc::new(AtomicBool::new(false));
    let result = call(req, gone.clone(), &mut |t| {
        if broken {
            return;
        }
        let wrote = (|| {
            if !started {
                started = true;
                stream_head(out, &mut st, &id, model)?;
            }
            text_delta(out, &mut st, t)
        })();
        if wrote.is_err() {
            broken = true;
            gone.store(true, Ordering::SeqCst);
        }
    });
    match result {
        Err(e) if !started => write_json(out, e.http().0, &error_body(&e)),
        Err(e) => {
            // Mid-stream failure (or the usage record could not be written): an error event and no
            // response.completed, so the agent cannot take a partial answer for a whole one.
            let (_, kind) = e.http();
            let _ = event(
                out,
                &mut st,
                "error",
                json!({"code": kind, "message": e.to_string()}),
            );
        }
        Ok(r) if !stream_consistent(&r, &st.text) => {
            // The final text does not continue what was streamed: an error event and no
            // response.completed, rather than an answer whose views disagree.
            let e = ProxyError::Provider(ProviderError::BadResponse(
                "the streamed text does not match the provider's answer",
            ));
            let _ = event(
                out,
                &mut st,
                "error",
                json!({"code": e.http().1, "message": e.to_string()}),
            );
        }
        Ok(mut r) => {
            enforce_tool_policy(body, &mut r);
            if !started {
                let _ = stream_head(out, &mut st, &id, model);
            }
            let _ = write_stream_tail_with(out, &mut st, &id, model, &r, &names);
        }
    }
}

#[cfg(test)]
mod tests {
    include!("model_proxy_responses_tests.rs");
}
