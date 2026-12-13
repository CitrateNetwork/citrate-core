//! ACP-061 (A61-3b, L1-WP09 parity): the chat's own tools for an ACP session, served through the
//! Core MCP gateway as `chat__<tool>`.
//!
//! Over HTTP, Hermes gets the chat's tool list (`annotatedAgentTools()`, run in the webview: memory,
//! journal, groups, proposals, lane tools) and every call comes back to the webview's tool handler
//! (`sidecarProvider` `tool_call` with host "core"). Over ACP, Hermes reaches tools only through
//! MCP servers, so before this the ACP session had only the gateway's node read tools (ACP-MUX §3).
//!
//! **How a call runs.**
//! 1. The webview sends the session's tool list with `agent_session_new`; Core checks it
//!    ([`parse_tools`]) and registers it under the session's gateway lease before the agent starts,
//!    so the agent sees `chat__*` in its first `tools/list`.
//! 2. The agent calls `chat__<tool>`. The gateway checks the arguments against the tool's schema,
//!    then [`ChatTools::call`] adds a `core_tool_call` event to the session's ACP event log
//!    (`Session::push_core_event`) and waits, bounded ([`CALL_WAIT`]), for the answer.
//! 3. The webview's ACP provider reads the event with the agent's own, runs the tool through the
//!    same handler the HTTP chat uses (`callbacks.onToolCall`, which holds a call marked
//!    `hic: "required"` for the member's decision), and answers with `agent_session_tool_result`
//!    ([`ChatTools::answer`]).
//!
//! **Taint (the sidecar's rule, kept here).** Each tool carries the reviewed annotations
//! (`src/agent/toolAnnotations.ts`): `effect` none | write | spend | sign and `trust` trusted |
//! untrusted. Once a call to an untrusted tool has been answered in this session (its output, and
//! also its error or denied text, which can carry what others wrote), every later
//! effectful call is sent with `hic: "required"`, so the webview's handler asks the member before it
//! runs. Spend and sign tools go through their own ceremonies in the handler whatever the taint.
//!
//! **Bounds.** At most [`MAX_TOOLS`] tools and [`MAX_TOOLS_JSON`] bytes per list, [`MAX_PENDING`]
//! calls waiting per session, [`MAX_RESULT_BYTES`] per answer. A call nobody answers within
//! [`CALL_WAIT`] is answered to the agent as an error that says the result is unknown (the webview
//! may still run it: its late answer is refused, as the sidecar's 409). Closing the session (its
//! lease is revoked) wakes every waiting call with an error.
//!
//! **Not served** (the reviewed difference from the HTTP chat, recorded in the sprint file): ACP
//! `fs/*` and `terminal/*` client methods (L1-WP05; `initialize` keeps advertising neither), the
//! sidecar's own `shell_run`, workflows and the escalation and delegation tools that the HTTP chat
//! adds from the store's state.
//!
//! Data sources (Rule 7): the tool list the webview sends (`annotatedAgentTools()`), the gateway's
//! lease registry (`gateway_sessions`), the session's ACP event log, and the webview's answers.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::mcp_gateway::{namespaced, valid_tool_name};

/// The gateway server of the chat's tools.
pub(crate) const CHAT_SERVER: &str = "chat";
/// The event kind a call adds to the session's log.
pub(crate) const CALL_EVENT: &str = "core_tool_call";
/// The most tools one session offers.
pub(crate) const MAX_TOOLS: usize = 256;
/// The largest tool list (its JSON), in bytes.
pub(crate) const MAX_TOOLS_JSON: usize = 512 * 1024;
/// The longest tool description.
const MAX_DESCRIPTION: usize = 8 * 1024;
/// The most calls one session has waiting at once.
pub(crate) const MAX_PENDING: usize = 8;
/// The largest answer, in bytes.
pub(crate) const MAX_RESULT_BYTES: usize = 1024 * 1024;
/// How long a call waits for the webview (a member's card can take a while).
pub(crate) const CALL_WAIT: Duration = Duration::from_secs(300);

/// What running a tool can change (`toolAnnotations.ts` `ToolEffect`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    None,
    Write,
    Spend,
    Sign,
}

/// Whether a tool's output may carry someone else's instructions (`ToolTrust`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trust {
    Trusted,
    Untrusted,
}

/// One chat tool as Core serves it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChatTool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub effect: Effect,
    pub trust: Trust,
}

impl ChatTool {
    /// Its `tools/list` entry under the gateway's `chat` server.
    pub(crate) fn listing(&self) -> Option<Value> {
        Some(json!({
            "name": namespaced(CHAT_SERVER, &self.name)?,
            "title": self.name,
            "description": self.description,
            "inputSchema": self.parameters,
            "annotations": {
                "title": self.name,
                "readOnlyHint": self.effect == Effect::None,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": self.trust == Trust::Untrusted,
            },
        }))
    }
}

/// The webview's tool list (`annotatedAgentTools()`: `[{type: "function", function: {name,
/// description, parameters}, annotations: {effect, trust}}]`), checked: every tool needs both
/// annotations (as `build_session_body` refuses for the sidecar), a gateway-valid name, an object
/// schema, and no name twice.
pub(crate) fn parse_tools(v: &Value) -> Result<Vec<ChatTool>, String> {
    let list = v.as_array().ok_or("the chat tools must be a list")?;
    if list.len() > MAX_TOOLS {
        return Err(format!("more than {MAX_TOOLS} chat tools"));
    }
    if v.to_string().len() > MAX_TOOLS_JSON {
        return Err(format!(
            "the chat tool list is larger than {MAX_TOOLS_JSON} bytes"
        ));
    }
    let mut out: Vec<ChatTool> = Vec::with_capacity(list.len());
    for (i, t) in list.iter().enumerate() {
        let f = &t["function"];
        let name = f["name"]
            .as_str()
            .ok_or_else(|| format!("chat tool {i}: no name"))?;
        if !valid_tool_name(name) || namespaced(CHAT_SERVER, name).is_none() {
            return Err(format!(
                "chat tool {i}: {name:?} is not a gateway tool name"
            ));
        }
        if out.iter().any(|o| o.name == name) {
            return Err(format!("chat tool {name} is listed twice"));
        }
        let description = f["description"].as_str().unwrap_or_default();
        if description.len() > MAX_DESCRIPTION {
            return Err(format!("chat tool {name}: the description is too long"));
        }
        let parameters = f["parameters"].clone();
        if parameters["type"].as_str() != Some("object") {
            return Err(format!(
                "chat tool {name}: parameters must be an object schema"
            ));
        }
        let effect = match t["annotations"]["effect"].as_str() {
            Some("none") => Effect::None,
            Some("write") => Effect::Write,
            Some("spend") => Effect::Spend,
            Some("sign") => Effect::Sign,
            _ => return Err(format!("chat tool {name}: no reviewed effect annotation")),
        };
        let trust = match t["annotations"]["trust"].as_str() {
            Some("trusted") => Trust::Trusted,
            Some("untrusted") => Trust::Untrusted,
            _ => return Err(format!("chat tool {name}: no reviewed trust annotation")),
        };
        out.push(ChatTool {
            name: name.to_string(),
            description: description.to_string(),
            parameters,
            effect,
            trust,
        });
    }
    Ok(out)
}

/// The webview's answer to one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub status: String,
    pub content: String,
}

/// Adds one call to the session's event log: `(published session key, event body)`.
pub(crate) type Notify = Arc<dyn Fn(&str, Value) -> Result<(), String> + Send + Sync>;

struct SessionTools {
    tools: Vec<ChatTool>,
    tainted: bool,
    next: u64,
    pending: HashMap<String, Option<Answer>>,
}

/// Every session's chat tools, by gateway lease key.
pub(crate) struct ChatTools {
    sessions: Mutex<HashMap<String, SessionTools>>,
    cv: Condvar,
    notify: Mutex<Option<Notify>>,
    wait: Duration,
}

impl Default for ChatTools {
    fn default() -> Self {
        Self::with_wait(CALL_WAIT)
    }
}

/// A tool result in the MCP shape.
fn result(text: &str, error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": error})
}

impl ChatTools {
    pub(crate) fn with_wait(wait: Duration) -> Self {
        ChatTools {
            sessions: Mutex::new(HashMap::new()),
            cv: Condvar::new(),
            notify: Mutex::new(None),
            wait,
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, SessionTools>> {
        self.sessions.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Installs how a call reaches the webview (the app: the session's ACP event log).
    pub(crate) fn set_notify(&self, n: Notify) {
        *self.notify.lock().unwrap_or_else(|p| p.into_inner()) = Some(n);
    }

    /// Registers `lease`'s tools (replacing any it had).
    pub(crate) fn register(&self, lease: &str, tools: Vec<ChatTool>) {
        self.lock().insert(
            lease.to_string(),
            SessionTools {
                tools,
                tainted: false,
                next: 0,
                pending: HashMap::new(),
            },
        );
    }

    /// Forgets `lease`'s tools; every call it has waiting ends with an error.
    pub(crate) fn remove(&self, lease: &str) {
        let gone = self.lock().remove(lease);
        if gone.is_some() {
            self.cv.notify_all();
        }
    }

    /// `lease`'s `tools/list` entries (none for a session without chat tools).
    pub(crate) fn list(&self, lease: &str) -> Vec<Value> {
        self.lock()
            .get(lease)
            .map(|s| s.tools.iter().filter_map(ChatTool::listing).collect())
            .unwrap_or_default()
    }

    /// Whether `lease`'s session is tainted (a test read).
    #[cfg(test)]
    pub(crate) fn tainted(&self, lease: &str) -> bool {
        self.lock().get(lease).is_some_and(|s| s.tainted)
    }

    /// One call of `tool` (the name after `chat__`) from `lease`'s agent, `published` being the
    /// session's core key once it is published. Answers the MCP tool result.
    pub(crate) fn call(
        &self,
        lease: &str,
        published: Option<&str>,
        tool: &str,
        args: &Value,
    ) -> Value {
        let mut g = self.lock();
        let Some(s) = g.get_mut(lease) else {
            return result("unknown tool", true);
        };
        let Some(t) = s.tools.iter().find(|t| t.name == tool).cloned() else {
            return result("unknown tool", true);
        };
        if let Err(e) = crate::node_mcp_tools::reject_unknown(args, &t.parameters) {
            return result(&e, true);
        }
        let Some(published) = published else {
            return result(
                "this agent session is not published yet, so no chat tool runs",
                true,
            );
        };
        if s.pending.len() >= MAX_PENDING {
            return result(
                "too many chat tool calls are waiting in this session; retry",
                true,
            );
        }
        s.next += 1;
        let call_id = format!("cw-{}", s.next);
        let hic = t.effect != Effect::None && s.tainted;
        s.pending.insert(call_id.clone(), None);
        drop(g);
        let mut body = json!({
            "callId": call_id,
            "name": t.name,
            "arguments": args.to_string(),
            "hic": if hic { "required" } else { "none" },
        });
        if hic {
            body["hicReason"] = json!("this session has read output other people can write; an effectful call needs the member's decision");
        }
        let notify = self
            .notify
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let sent = match notify {
            Some(n) => n(published, body),
            None => Err("the chat tools are not connected to the app".into()),
        };
        if let Err(e) = sent {
            if let Some(s) = self.lock().get_mut(lease) {
                s.pending.remove(&call_id);
            }
            return result(&format!("{tool} could not reach the app: {e}"), true);
        }
        let end = Instant::now() + self.wait;
        let mut g = self.lock();
        loop {
            let Some(s) = g.get_mut(lease) else {
                return result(
                    &format!("{tool}: the session closed before the app answered"),
                    true,
                );
            };
            if let Some(Some(a)) = s.pending.get(&call_id).cloned() {
                s.pending.remove(&call_id);
                let ok = a.status == "ok";
                // ACP-061 hardening (REVIEWER-E on #1720): an untrusted tool's error or denied
                // answer reaches the agent too, so any answer taints, not only a success.
                if t.trust == Trust::Untrusted {
                    s.tainted = true;
                }
                return result(&a.content, !ok);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                s.pending.remove(&call_id);
                return result(
                    &format!(
                        "{tool}: the app did not answer within {} s, so its result is unknown (it may still run)",
                        self.wait.as_secs()
                    ),
                    true,
                );
            }
            g = self
                .cv
                .wait_timeout(g, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }

    /// The webview's answer to call `call_id` of `lease`. Refused for a call that is not waiting
    /// (answered already, timed out, or never made), a status other than ok, denied or error, or
    /// an answer over [`MAX_RESULT_BYTES`].
    pub(crate) fn answer(
        &self,
        lease: &str,
        call_id: &str,
        status: &str,
        content: &str,
    ) -> Result<(), String> {
        if !matches!(status, "ok" | "denied" | "error") {
            return Err(format!("{status:?} is not a tool result status"));
        }
        if content.len() > MAX_RESULT_BYTES {
            return Err(format!(
                "the result is larger than {MAX_RESULT_BYTES} bytes"
            ));
        }
        let mut g = self.lock();
        let slot = g
            .get_mut(lease)
            .and_then(|s| s.pending.get_mut(call_id))
            .filter(|a| a.is_none())
            .ok_or(
                "no such chat tool call is waiting (it was answered, timed out or never made)",
            )?;
        *slot = Some(Answer {
            status: status.to_string(),
            content: content.to_string(),
        });
        drop(g);
        self.cv.notify_all();
        Ok(())
    }
}

#[cfg(test)]
#[path = "chat_tools_tests.rs"]
mod tests;
