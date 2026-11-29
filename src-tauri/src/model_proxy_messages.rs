//! L1-WP12 (v060) — `POST /v1/messages` on the loopback model proxy, for agents that speak the
//! Anthropic Messages API (Claude Agent with a key the member keeps on the device; owner answer
//! L1-Q4, 2026-11-27). Planset v060 `lanes/L1_AGENT_RUNTIME.md` WP12.
//!
//! The Messages body is translated to the proxy's internal [`ChatRequest`] and runs the same seven
//! steps as `/v1/chat/completions`. The route binds provider and model; a body may only repeat the
//! route's model. The route token may arrive as `Authorization: Bearer` or `x-api-key` (Anthropic
//! clients send the latter); a vendor key in either is not a route. The wire is the
//! `anthropic-version` the Anthropic adapter is pinned to; a request naming another is refused.
//! Carried: system text (top-level and `system` turns), text, `tool_use`, `tool_result`, custom
//! tools. Dropped: `thinking` blocks and the `thinking` setting (a vendor's opaque state, like
//! Responses reasoning), and request options the internal request has no field for
//! (`output_config`, `context_management`, an empty `safeguards`, `metadata`). Refused by name:
//! images and documents, server tools (`web_search_*`, `bash_*`, ...), `stop_sequences`, a
//! `tool_choice` other than `auto` or `none` (`none` sends no tools upstream), and a missing or
//! non-positive `max_tokens`. `disable_parallel_tool_use` keeps only the model's first call. A
//! `tool_result` with `is_error: true` reaches the vendor with its content marked as an error
//! (the internal request has no error flag), so the failure signal is never lost.
//!
//! Usage on the stream: `message_start` is written before the vendor reports usage, so its counts
//! are zero; the final `message_delta` carries both input and output tokens, as Anthropic's own
//! `message_delta` usage does.
//!
//! A streamed answer is the Messages SSE sequence (`message_start`, `content_block_*`,
//! `message_delta`); `message_stop` is written only after the call's usage end record is.

use crate::model_provider::{
    ChatMessage, ChatRequest, ChatResponse, FinishReason, ProviderError, Role, ToolCall, ToolDef,
};
use crate::model_proxy::{ModelProxy, ProxyError};
use crate::model_proxy_http::{write_json, HttpReq};
use serde_json::{json, Value};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The Messages wire version this path speaks (the Anthropic adapter's pin).
pub const ANTHROPIC_VERSION: &str = crate::provider_anthropic::ANTHROPIC_VERSION;

fn msg(role: Role, content: String) -> ChatMessage {
    ChatMessage {
        role,
        content,
        tool_calls: vec![],
        tool_call_id: None,
    }
}

fn text_blocks(v: Option<&Value>) -> Result<String, String> {
    match v {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Array(blocks)) => {
            let mut out = String::new();
            for b in blocks {
                match (
                    b.get("type").and_then(Value::as_str),
                    b.get("text").and_then(Value::as_str),
                ) {
                    (Some("text"), Some(t)) => out.push_str(t),
                    (Some(other), _) => return Err(format!("{other} content is not supported")),
                    _ => return Err("a content block needs a type".into()),
                }
            }
            Ok(out)
        }
        Some(_) => Err("content must be text or an array of blocks".into()),
    }
}

/// The marker a failed tool's result carries upstream, since the internal request has no flag.
pub const TOOL_ERROR_MARK: &str = "[tool error]";

/// A `tool_result` block's content, marked when the tool reported failure (`is_error: true`).
fn tool_result_text(b: &Value) -> Result<String, String> {
    let text = text_blocks(b.get("content"))?;
    if b.get("is_error") != Some(&json!(true)) {
        return Ok(text);
    }
    Ok(if text.is_empty() {
        TOOL_ERROR_MARK.to_string()
    } else {
        format!("{TOOL_ERROR_MARK} {text}")
    })
}

/// Whether the body's `tool_choice` lets the model call tools: `auto` (or absent) yes, `none` no.
/// `any` and a named tool cannot be carried to every vendor, so they are refused, not ignored.
fn tools_allowed(v: &Value) -> Result<bool, String> {
    match v.get("tool_choice") {
        None | Some(Value::Null) => Ok(true),
        Some(c) => match c.get("type").and_then(Value::as_str) {
            Some("auto") => Ok(true),
            Some("none") => Ok(false),
            _ => Err(format!(
                "tool_choice {c} is not supported: use type auto or none"
            )),
        },
    }
}

/// Tool selection enforced on the answer, not only on the request: with `tool_choice` type `none`
/// no tool_use reaches the agent even if a vendor returns one; `disable_parallel_tool_use: true`
/// keeps at most one call per turn.
pub fn enforce_tool_policy(v: &Value, r: &mut ChatResponse) {
    if v.pointer("/tool_choice/type") == Some(&json!("none")) {
        r.tool_calls.clear();
        if r.finish == FinishReason::ToolCalls {
            r.finish = FinishReason::Stop;
        }
    }
    if v.pointer("/tool_choice/disable_parallel_tool_use") == Some(&json!(true)) {
        r.tool_calls.truncate(1);
    }
}

/// One Messages turn → internal messages (a user turn's tool results come first, as tool messages).
fn turn(messages: &mut Vec<ChatMessage>, m: &Value) -> Result<(), String> {
    let role = match m.get("role").and_then(Value::as_str) {
        Some("user") => Role::User,
        Some("assistant") => Role::Assistant,
        // Claude Code sends system turns inside `messages`; they carry text only.
        Some("system") => Role::System,
        _ => return Err("each message needs a role of user, assistant or system".into()),
    };
    let blocks = match m.get("content") {
        Some(Value::String(s)) => {
            messages.push(msg(role, s.clone()));
            return Ok(());
        }
        Some(Value::Array(b)) => b,
        _ => return Err("message content must be text or an array of blocks".into()),
    };
    let mut text = String::new();
    let mut calls = Vec::new();
    for b in blocks {
        let s = |k: &str| b.get(k).and_then(Value::as_str);
        match s("type") {
            Some("text") => text.push_str(s("text").unwrap_or("")),
            Some("thinking" | "redacted_thinking") => {}
            Some("tool_use") if role == Role::Assistant => calls.push(ToolCall {
                id: s("id").ok_or("a tool_use needs an id")?.to_string(),
                name: s("name").ok_or("a tool_use needs a name")?.to_string(),
                arguments: b
                    .get("input")
                    .cloned()
                    .unwrap_or_else(|| json!({}))
                    .to_string(),
            }),
            Some("tool_result") if role == Role::User => messages.push(ChatMessage {
                role: Role::Tool,
                content: tool_result_text(b)?,
                tool_calls: vec![],
                tool_call_id: Some(
                    s("tool_use_id")
                        .ok_or("a tool_result needs a tool_use_id")?
                        .to_string(),
                ),
            }),
            Some(other) => return Err(format!("{other} content is not supported here")),
            None => return Err("a content block needs a type".into()),
        }
    }
    if !text.is_empty() || !calls.is_empty() {
        messages.push(ChatMessage {
            role,
            content: text,
            tool_calls: calls,
            tool_call_id: None,
        });
    }
    Ok(())
}

/// A Messages API body → the internal request.
pub fn from_messages_body(v: &Value) -> Result<ChatRequest, String> {
    if v.get("stop_sequences")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
    {
        return Err("stop_sequences are not supported by this proxy".into());
    }
    // An empty list is what Claude Code sends; a requested safeguard would be dropped silently.
    if v.get("safeguards")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
        || v.get("safeguards")
            .is_some_and(|x| !x.is_null() && !x.is_array())
    {
        return Err("safeguards are not supported by this proxy".into());
    }
    let allow_tools = tools_allowed(v)?;
    let max_tokens = v
        .get("max_tokens")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .ok_or("max_tokens must be a positive integer")?;
    let mut messages = Vec::new();
    let system = text_blocks(v.get("system"))?;
    if !system.is_empty() {
        messages.push(msg(Role::System, system));
    }
    let turns = v
        .get("messages")
        .and_then(Value::as_array)
        .ok_or("messages must be an array")?;
    if turns.is_empty() || turns.len() > 4096 {
        return Err("messages must hold 1 to 4096 entries".into());
    }
    for m in turns {
        turn(&mut messages, m)?;
    }
    let mut tools = Vec::new();
    for t in v
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match t.get("type").and_then(Value::as_str) {
            None | Some("custom") => tools.push(ToolDef {
                name: t
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or("a tool needs a name")?
                    .to_string(),
                description: t
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                parameters: t
                    .get("input_schema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object"})),
            }),
            Some(other) => {
                return Err(format!(
                    "server tool {other} is not supported; only custom tools"
                ))
            }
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
        max_tokens: max_tokens.min(u64::from(crate::model_proxy::MAX_OUTPUT_TOKENS)) as u32,
        stream: v.get("stream").and_then(Value::as_bool).unwrap_or(false),
    })
}

fn stop_reason(f: FinishReason) -> &'static str {
    match f {
        FinishReason::ToolCalls => "tool_use",
        FinishReason::Length => "max_tokens",
        FinishReason::ContentFilter => "refusal",
        FinishReason::Stop | FinishReason::Other => "end_turn",
    }
}

fn tool_input(arguments: &str) -> Value {
    serde_json::from_str::<Value>(arguments)
        .ok()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// The whole answer as a Messages API `message`.
pub fn message_json(id: &str, model: &str, r: &ChatResponse) -> Value {
    let mut content = Vec::new();
    if !r.content.is_empty() {
        content.push(json!({"type": "text", "text": r.content}));
    }
    for c in &r.tool_calls {
        content.push(json!({"type": "tool_use", "id": c.id, "name": c.name, "input": tool_input(&c.arguments)}));
    }
    let u = r.usage.unwrap_or_default();
    json!({"id": id, "type": "message", "role": "assistant", "model": model, "content": content,
           "stop_reason": stop_reason(r.finish), "stop_sequence": null,
           "usage": {"input_tokens": u.input_tokens, "output_tokens": u.output_tokens}})
}

/// The Anthropic error type for an HTTP status (the names Anthropic clients dispatch on).
fn anthropic_error_type(status: u16) -> &'static str {
    match status {
        400 | 409 | 422 => "invalid_request_error",
        401 => "authentication_error",
        403 | 423 => "permission_error",
        404 => "not_found_error",
        413 => "request_too_large",
        429 => "rate_limit_error",
        503 | 529 => "overloaded_error",
        _ => "api_error",
    }
}

/// The Anthropic error shape, used for every failure on this path (the dispatcher's too). `type`
/// is Anthropic's name; `code` keeps the proxy's own reason (`provider_halted`, ...).
pub(crate) fn error_json(e: &ProxyError) -> Value {
    let (status, code) = e.http();
    json!({"type": "error", "error": {"type": anthropic_error_type(status), "code": code,
           "message": e.to_string()}})
}

/// What a streamed answer has written so far.
#[derive(Default)]
pub struct StreamState {
    blocks: usize,
    text_open: bool,
    text: String,
}

fn event(out: &mut dyn Write, kind: &str, mut data: Value) -> std::io::Result<()> {
    data["type"] = json!(kind);
    write!(out, "event: {kind}\ndata: {data}\n\n")?;
    out.flush()
}

fn stream_head(out: &mut dyn Write, id: &str, model: &str) -> std::io::Result<()> {
    write!(out, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
    event(
        out,
        "message_start",
        json!({"message": {"id": id, "type": "message", "role": "assistant", "model": model,
        "content": [], "stop_reason": null, "stop_sequence": null, "usage": {"input_tokens": 0, "output_tokens": 0}}}),
    )
}

fn text_delta(out: &mut dyn Write, st: &mut StreamState, t: &str) -> std::io::Result<()> {
    if t.is_empty() {
        return Ok(());
    }
    st.text.push_str(t);
    if !st.text_open {
        st.text_open = true;
        event(
            out,
            "content_block_start",
            json!({"index": st.blocks, "content_block": {"type": "text", "text": ""}}),
        )?;
    }
    event(
        out,
        "content_block_delta",
        json!({"index": st.blocks, "delta": {"type": "text_delta", "text": t}}),
    )
}

/// Everything after the streamed text: any text the adapter returned without streaming it (a
/// non-streaming upstream answer, say), the text block's stop, each tool_use block,
/// `message_delta`, then `message_stop` (the caller writes this only once the usage end record
/// exists).
pub fn write_stream_tail(
    out: &mut dyn Write,
    st: &mut StreamState,
    r: &ChatResponse,
) -> std::io::Result<()> {
    // Whatever the adapter added without streaming it, even between streamed fragments, is
    // appended, so the deltas carry all of the answer's text.
    let rest = crate::model_proxy_http::responses::unstreamed_part(&r.content, &st.text)
        .unwrap_or_default();
    if !rest.is_empty() {
        text_delta(out, st, &rest)?;
    }
    if st.text_open {
        event(out, "content_block_stop", json!({"index": st.blocks}))?;
        st.text_open = false;
        st.blocks += 1;
    }
    for c in &r.tool_calls {
        let i = st.blocks;
        event(
            out,
            "content_block_start",
            json!({"index": i, "content_block": {"type": "tool_use", "id": c.id, "name": c.name, "input": {}}}),
        )?;
        event(
            out,
            "content_block_delta",
            // The same input the plain answer carries: a JSON object, `{}` for unparseable text.
            json!({"index": i, "delta": {"type": "input_json_delta",
                   "partial_json": tool_input(&c.arguments).to_string()}}),
        )?;
        event(out, "content_block_stop", json!({"index": i}))?;
        st.blocks += 1;
    }
    let u = r.usage.unwrap_or_default();
    event(
        out,
        "message_delta",
        json!({"delta": {"stop_reason": stop_reason(r.finish), "stop_sequence": null},
        "usage": {"input_tokens": u.input_tokens, "output_tokens": u.output_tokens}}),
    )?;
    event(out, "message_stop", json!({}))
}

/// Whether an answer can be delivered as a Messages reply. Refused (an error, never a reply or a
/// `message_stop`): a tool call whose arguments are not a complete JSON object (truncated at the
/// token limit, say), since an agent could run it with input the model never finished; and, on a
/// stream, text that does not contain what was already streamed.
pub fn usable(r: &ChatResponse, streamed: &str) -> Result<(), ProxyError> {
    let bad = |m| Err(ProxyError::Provider(ProviderError::BadResponse(m)));
    if r.tool_calls.iter().any(|c| {
        serde_json::from_str::<Value>(&c.arguments)
            .map(|v| !v.is_object())
            .unwrap_or(true)
    }) {
        return bad("a tool call's arguments are not a complete JSON object");
    }
    if !streamed.is_empty()
        && crate::model_proxy_http::responses::unstreamed_part(&r.content, streamed).is_none()
    {
        return bad("the streamed text does not match the provider's answer");
    }
    Ok(())
}

/// The route token of a Messages request: `Authorization: Bearer` (scheme in any case, as on the
/// other paths) or `x-api-key`.
pub fn route_token(req: &HttpReq) -> Option<&str> {
    crate::model_proxy_http::bearer(req).or_else(|| req.header("x-api-key").map(str::trim))
}

/// Serve one `/v1/messages` call whose guards, route and JSON body the caller has checked.
pub fn serve(
    proxy: &ModelProxy,
    req: &HttpReq,
    token: &str,
    model: &str,
    body: &Value,
    conversation: Option<String>,
    out: &mut dyn Write,
) {
    if let Some(v) = req
        .header("anthropic-version")
        .filter(|v| *v != ANTHROPIC_VERSION)
    {
        let e = ProxyError::BadRequest(format!(
            "anthropic-version {v} is not served; this proxy speaks {ANTHROPIC_VERSION}"
        ));
        return write_json(out, 400, &error_json(&e));
    }
    let chat = match from_messages_body(body) {
        Ok(c) => c,
        Err(m) => return write_json(out, 400, &error_json(&ProxyError::BadRequest(m))),
    };
    let id = format!("msg_{:016x}", rand::random::<u64>());
    if !chat.stream {
        match proxy.call_routed_until(
            token,
            chat,
            conversation,
            Arc::new(AtomicBool::new(false)),
            &mut |_| {},
        ) {
            Ok(mut r) => {
                enforce_tool_policy(body, &mut r);
                match usable(&r, "") {
                    Ok(()) => write_json(out, 200, &message_json(&id, model, &r)),
                    Err(e) => write_json(out, e.http().0, &error_json(&e)),
                }
            }
            Err(e) => write_json(out, e.http().0, &error_json(&e)),
        }
        return;
    }
    let mut st = StreamState::default();
    let (mut started, mut broken) = (false, false);
    let gone = Arc::new(AtomicBool::new(false));
    let result = proxy.call_routed_until(token, chat, conversation, gone.clone(), &mut |t| {
        if broken {
            return;
        }
        let wrote = (|| {
            if !started {
                started = true;
                stream_head(out, &id, model)?;
            }
            text_delta(out, &mut st, t)
        })();
        if wrote.is_err() {
            broken = true;
            gone.store(true, Ordering::SeqCst);
        }
    });
    match result {
        Err(e) if !started => write_json(out, e.http().0, &error_json(&e)),
        // Mid-stream failure (or no usage record): an error event and no message_stop.
        Err(e) => drop(event(out, "error", error_json(&e))),
        Ok(mut r) => {
            enforce_tool_policy(body, &mut r);
            match usable(&r, &st.text) {
                Err(e) if !started => write_json(out, e.http().0, &error_json(&e)),
                Err(e) => drop(event(out, "error", error_json(&e))),
                Ok(()) => {
                    if !started {
                        let _ = stream_head(out, &id, model);
                    }
                    let _ = write_stream_tail(out, &mut st, &r);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    include!("model_proxy_messages_tests.rs");
}
