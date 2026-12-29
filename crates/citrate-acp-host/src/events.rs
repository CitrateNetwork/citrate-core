//! The per-session event log behind `agent_session_events` (L1-WP03 step 4): a bounded ring of
//! sequenced events with a blocking long-poll, the same contract as `hermes_session_events`.
//! `session/update` notifications become events in arrival order; the host adds `permission`,
//! `stopped`, `error` and `exited`.

use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Events kept per session; older ones fall off (a reader that far behind sees a gap in `seq`).
pub const EVENT_CAP: usize = 4096;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AgentEvent {
    pub seq: u64,
    pub kind: String,
    pub body: Value,
}

#[derive(Default)]
pub struct EventLog {
    inner: Mutex<(VecDeque<AgentEvent>, u64)>,
    cv: Condvar,
    /// Set once (never cleared) when an update shows the agent read untrusted content
    /// ([`update_reads_untrusted`]). Kept apart from the ring, so an event that fell off the ring
    /// still counts.
    untrusted: AtomicBool,
}

/// Tool kinds whose output stays on this computer and comes from the member's own files or the
/// agent's own work (ACP `ToolKind`): reading, editing, deleting, moving, searching files, running
/// a command (Core reads the command itself and marks one that reads from the network), thinking
/// and switching mode.
const LOCAL_KINDS: &[&str] = &[
    "read",
    "edit",
    "delete",
    "move",
    "search",
    "execute",
    "think",
    "switch_mode",
];

/// Whether `update` (a `session/update`, its JSON form) shows the agent reading content Core
/// cannot vouch for: a tool call of kind `fetch`, or of a kind outside [`LOCAL_KINDS`] (`other`,
/// none, an unknown kind: an MCP or connector tool whose output comes from elsewhere). A goose
/// tool call carries no kind; one of goose's own developer tools (its title starts
/// `developer: `) is local. A `tool_call_update` counts only when it names a kind.
pub fn update_reads_untrusted(update: &Value) -> bool {
    let tag = update["sessionUpdate"].as_str().unwrap_or("");
    let kind = update["kind"].as_str();
    match tag {
        "tool_call" => match kind {
            Some(k) if LOCAL_KINDS.contains(&k) => false,
            Some("fetch") => true,
            _ => !update["title"]
                .as_str()
                .is_some_and(|t| t.starts_with("developer: ")),
        },
        "tool_call_update" => kind.is_some_and(|k| !LOCAL_KINDS.contains(&k)),
        _ => false,
    }
}

impl EventLog {
    pub fn push(&self, kind: &str, body: Value) -> u64 {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.1 += 1;
        let seq = g.1;
        if g.0.len() == EVENT_CAP {
            g.0.pop_front();
        }
        g.0.push_back(AgentEvent {
            seq,
            kind: kind.to_string(),
            body,
        });
        drop(g);
        self.cv.notify_all();
        seq
    }

    /// Whether any update so far showed the agent reading untrusted content.
    pub fn read_untrusted(&self) -> bool {
        self.untrusted.load(Ordering::SeqCst)
    }

    /// One `session/update` (its JSON form, tagged by `sessionUpdate`) as an event.
    pub fn push_update(&self, update: Value) -> u64 {
        if update_reads_untrusted(&update) {
            self.untrusted.store(true, Ordering::SeqCst);
        }
        let tag = update["sessionUpdate"].as_str().unwrap_or("").to_string();
        let (kind, role) = match tag.as_str() {
            "agent_message_chunk" => ("message_chunk", Some("agent")),
            "user_message_chunk" => ("message_chunk", Some("user")),
            "agent_thought_chunk" => ("thought_chunk", None),
            "tool_call" => ("tool_call", None),
            "tool_call_update" => ("tool_call_update", None),
            "plan" => ("plan", None),
            "current_mode_update" => ("mode", None),
            "available_commands_update" => ("commands", None),
            _ => ("update", None),
        };
        let mut body = update;
        if let (Some(r), Some(m)) = (role, body.as_object_mut()) {
            m.insert("role".into(), json!(r));
        }
        self.push(kind, body)
    }

    /// The events after `after` (and the newest seq). Waits up to `wait` when there are none yet.
    pub fn after(&self, after: u64, wait: Duration) -> (Vec<AgentEvent>, u64) {
        let end = Instant::now() + wait;
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        while g.1 <= after {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            g = self
                .cv
                .wait_timeout(g, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        let evs = g.0.iter().filter(|e| e.seq > after).cloned().collect();
        (evs, g.1)
    }
}
