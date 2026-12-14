//! 0.6.0 L3-WP14 part b (planset v060 L3 sections 3.1 and 4, E10.2, F-13): **L3's agent tools.**
//! L3 provides the handlers; L1 registers them in the gateway with their HIC policy (L3 3.1 row;
//! L1 lead's 04:54Z proposal, agreed). This file holds the frozen specs ([`L3_AGENT_TOOLS`]) and
//! the dispatcher ([`call_l3_tool`]); it holds no `ToolKind`, so L1 maps each spec into its own
//! catalog entry (a `Notify` kind, no approval card: the router below is the limit).
//!
//! `notify_member { title <= 64, body <= 180, route? }` returns `{ outcome: NotifyOutcome }`. The
//! call goes through the part a router (`notify_router::agent_ping_at`): the attribution prefix,
//! agent routes only, the member's choices, quiet hours in local time, the agent's sliding hour,
//! then permission and focus. Every accepted call reaches the in-app inbox (event
//! [`AGENT_PING_EVENT`], the "agent" inbox source); an OS notification shows only when the outcome
//! is `shown`, and this build has no OS notification plugin yet (L0 #1197), so it answers
//! `unsupported` rather than pretend.
//!
//! Local time: the webview reports its UTC offset (`notify_set_utc_offset`, from the OS time zone
//! as the webview sees it) because core has no time-zone dependency; until it does, the offset is
//! 0 (UTC), which only shifts the quiet-hours window.
//!
//! Rule 7, data sources: the agent's call (the gateway passes the caller's label), the member's
//! choices (`notify/prefs.json`), the clock, the reported UTC offset, the main window's focus.
// L1 calls `call_l3_tool` and reads `L3_AGENT_TOOLS` from the gateway (its stacked PR); until then
// only the tests and the offset command reach this module (in test builds too, call_l3_tool is unused).
#![allow(dead_code)]

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use super::notify::{
    NotifyOutcome, NotifyPermission, NotifyPrefs, NotifyRequest, BODY_MAX, TITLE_MAX,
};
use super::notify_router::{agent_ping_at, AgentLimiter, AgentNotify};

/// The event the "agent" inbox source listens to: `{ request, outcome }`.
pub(crate) const AGENT_PING_EVENT: &str = "notify://agent-ping";
const MAX_OFFSET_SECS: i32 = 14 * 3600;

/// One L3 agent tool, without a kind (L1 assigns it).
pub(crate) struct L3ToolSpec {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub input_schema: fn() -> Value,
}

fn notify_member_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "title": { "type": "string", "maxLength": TITLE_MAX },
            "body": { "type": "string", "maxLength": BODY_MAX },
            "route": { "type": "string", "description": "agent/<...> or inbox; defaults to agent/chat" },
        },
        "required": ["title", "body"],
        "additionalProperties": false,
    })
}

/// L3's agent tools (FROZEN schemas, L3 section 3.1).
pub(crate) static L3_AGENT_TOOLS: &[L3ToolSpec] = &[L3ToolSpec {
    name: "notify_member",
    title: "Notify the member",
    description: "Send the member a short plain-text notification from you. It names you, opens Agent or the inbox only, and respects their quiet hours and your hourly limit. No links, markup or buttons.",
    input_schema: notify_member_schema,
}];

/// The call's arguments, exactly the frozen schema (caps in characters).
pub(crate) fn parse_notify_args(args: &Value) -> Result<AgentNotify, String> {
    let o = args.as_object().ok_or("notify_member takes an object")?;
    if let Some(k) = o
        .keys()
        .find(|k| !matches!(k.as_str(), "title" | "body" | "route"))
    {
        return Err(format!("notify_member has no argument {k}"));
    }
    let text = |k: &str, max: usize| -> Result<String, String> {
        let v = o
            .get(k)
            .and_then(Value::as_str)
            .ok_or(format!("notify_member needs {k} as text"))?;
        if v.chars().count() > max {
            return Err(format!("notify_member {k} is longer than {max} characters"));
        }
        Ok(v.to_string())
    };
    let route = match o.get("route") {
        None | Some(Value::Null) => None,
        Some(Value::String(r)) => Some(r.clone()),
        Some(_) => return Err("notify_member route must be text".into()),
    };
    Ok(AgentNotify {
        title: text("title", TITLE_MAX)?,
        body: text("body", BODY_MAX)?,
        route,
    })
}

/// Route one `notify_member` call: the tool's answer and the request the inbox keeps (none when
/// refused). Pure: every input is a parameter.
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_notify_member(
    prefs: &NotifyPrefs,
    permission: NotifyPermission,
    window_focused: bool,
    limiter: &mut AgentLimiter,
    now_ms: u64,
    offset_secs: i32,
    caller: &str,
    args: &Value,
) -> (Value, Option<NotifyRequest>) {
    let call = match parse_notify_args(args) {
        Ok(c) => c,
        Err(reason) => {
            let outcome = NotifyOutcome::Rejected { reason };
            return (json!({ "outcome": outcome }), None);
        }
    };
    let routed = agent_ping_at(
        prefs,
        permission,
        window_focused,
        limiter,
        now_ms,
        offset_secs,
        caller,
        caller,
        &call,
    );
    (json!({ "outcome": routed.outcome }), routed.request)
}

/// Seconds east of UTC for a reported offset in minutes, within +-14 hours.
pub(crate) fn clamp_offset_minutes(minutes: i32) -> i32 {
    minutes
        .saturating_mul(60)
        .clamp(-MAX_OFFSET_SECS, MAX_OFFSET_SECS)
}

fn utc_offset() -> &'static AtomicI32 {
    static O: AtomicI32 = AtomicI32::new(0);
    &O
}

fn limiter() -> &'static Mutex<AgentLimiter> {
    static L: OnceLock<Mutex<AgentLimiter>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(AgentLimiter::default()))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// For L1's gateway dispatch: `None` when `name` is not an L3 tool; otherwise the tool's answer.
/// `caller` is the agent label core already has (the per-agent hour and the attribution).
pub(crate) fn call_l3_tool<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    caller: &str,
    name: &str,
    args: &Value,
) -> Option<Result<Value, String>> {
    if name != "notify_member" {
        return None;
    }
    let prefs = match super::notify::notify_dir(app).and_then(|d| super::notify::load_prefs(&d)) {
        Ok(p) => p,
        Err(e) => return Some(Err(e)),
    };
    let (answer, request) = {
        let mut lim = limiter().lock().unwrap_or_else(|e| e.into_inner());
        handle_notify_member(
            &prefs,
            super::notify::os_permission(app),
            super::notify::main_window_focused(app),
            &mut lim,
            now_ms(),
            utc_offset().load(Ordering::Relaxed),
            caller,
            args,
        )
    };
    if let Some(req) = request {
        use tauri::Emitter;
        // The inbox keeps every accepted ping, shown or held; a failed emit leaves the answer true.
        let _ = app.emit(
            AGENT_PING_EVENT,
            json!({ "request": req, "outcome": answer["outcome"] }),
        );
    }
    Some(Ok(answer))
}

/// **notify_set_utc_offset**: the webview reports its UTC offset in minutes east of UTC (from the
/// OS time zone), so quiet hours are judged in the member's local time. Bounded to +-14 hours.
/// Data source: the webview's `Date` time-zone offset.
#[tauri::command]
pub async fn notify_set_utc_offset(offset_minutes: i32) -> Result<(), String> {
    utc_offset().store(clamp_offset_minutes(offset_minutes), Ordering::Relaxed);
    Ok(())
}

#[cfg(test)]
#[path = "agent_tools_tests.rs"]
mod tests;
