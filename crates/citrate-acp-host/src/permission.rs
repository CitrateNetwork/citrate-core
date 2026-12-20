//! `session/request_permission` answers (L1-WP03; the HIC mapping is L1-WP06, in Core on L2's
//! policy engine). Core decides; the agent's options only say how to express the decision. An allow
//! is only ever `allow_once` (no standing grant from an agent's menu); a deny prefers `reject_once`.
//!
//! A policy answers at once ([`Answer::Now`]) or opens a card the member answers later
//! ([`Answer::Later`]). A later answer is awaited off the connection's message loop, so the
//! session's other traffic keeps flowing while the card is open; a card that closes without an
//! answer (its sender dropped) or is not answered within its expiry answers `cancelled`, never an
//! allow. A parked card ([`Answer::Parked`]) has no expiry: it waits for the member's answer, its
//! close, or the end of the session.

use serde_json::{json, Value};

/// What the agent asked for, read from its `RequestPermissionRequest`.
#[derive(Debug, Clone)]
pub struct PermissionAsk {
    pub session_id: String,
    pub tool_call_id: String,
    /// ACP tool kind: read, edit, delete, move, search, execute, think, fetch, other.
    pub tool_kind: Option<String>,
    pub title: Option<String>,
    /// `(optionId, kind)` pairs as offered.
    pub options: Vec<(String, String)>,
    /// The paths the tool call names (`toolCall.locations[].path`), as the agent wrote them; the
    /// policy canonicalizes them before any check.
    pub locations: Vec<String>,
    /// The host's id for the agent this session runs (its spec id), set by the host, never read
    /// from the agent's request.
    pub runtime_id: String,
    /// 0.6.3 (AI-4): the tool call's arguments as the agent sent them (`toolCall.rawInput`), when
    /// they are an object of at most [`MAX_RAW_INPUT`] bytes. goose 1.63.0 names no kind and no
    /// location on its asks; its arguments carry the path.
    pub raw_input: Option<Value>,
}

/// The largest `rawInput` an ask keeps (serialized bytes); a larger one is dropped, so the policy
/// judges the ask without it.
pub const MAX_RAW_INPUT: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow(String),
    Deny(String),
    /// No decision was made (the card expired or closed): the agent receives `cancelled`.
    Cancelled(String),
}

/// The channel a card's answer arrives on (re-exported so the app needs no tokio feature of its own).
pub use tokio::sync::oneshot;

/// A policy's answer: now, or once the member answers card `card_id`. For [`Answer::Later`] the
/// host waits at most `expires_in`; then the agent receives `cancelled` and the card's sender finds
/// no receiver.
pub enum Answer {
    Now(Verdict),
    Later {
        card_id: String,
        decided: oneshot::Receiver<Verdict>,
        expires_in: std::time::Duration,
    },
    /// 0.6.3 (AI-6, owner D6): the run is parked on card `card_id` with no deadline. The host
    /// waits until the member answers, the card closes without an answer (its sender dropped:
    /// `cancelled`), or the session is ended. A member who steps away comes back to a run that
    /// is still waiting, not to a declined call.
    Parked {
        card_id: String,
        decided: oneshot::Receiver<Verdict>,
    },
}

/// The decision maker. Implementations must be fail-closed: anything they do not recognise is a
/// deny.
pub trait PermissionPolicy: Send + Sync {
    fn decide(&self, ask: &PermissionAsk) -> Verdict;
    /// The host calls this; a policy that opens cards overrides it. Must not block.
    fn answer(&self, ask: &PermissionAsk) -> Answer {
        Answer::Now(self.decide(ask))
    }
}

impl Verdict {
    /// The event word and the reason.
    pub fn parts(&self) -> (&'static str, &str) {
        match self {
            Verdict::Allow(r) => ("allow", r),
            Verdict::Deny(r) => ("deny", r),
            Verdict::Cancelled(r) => ("cancelled", r),
        }
    }
}

/// The default until L2's HIC policy and approval inbox land: every request is denied, writes and
/// reads alike, because no member decision can be collected yet.
pub struct DenyByDefault;

impl PermissionPolicy for DenyByDefault {
    fn decide(&self, ask: &PermissionAsk) -> Verdict {
        Verdict::Deny(format!(
            "no HIC policy is installed yet; {} denied",
            ask.tool_kind.as_deref().unwrap_or("tool")
        ))
    }
}

impl PermissionAsk {
    /// Reads the request's JSON form (`toolCall.{toolCallId,kind,title}`, `options[]`).
    pub fn from_request(v: &Value) -> PermissionAsk {
        let s = |p: &str| v.pointer(p).and_then(Value::as_str).map(String::from);
        let options = v["options"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|o| {
                        Some((
                            o["optionId"].as_str()?.to_string(),
                            o["kind"].as_str()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        PermissionAsk {
            session_id: s("/sessionId").unwrap_or_default(),
            tool_call_id: s("/toolCall/toolCallId").unwrap_or_default(),
            tool_kind: s("/toolCall/kind"),
            title: s("/toolCall/title"),
            options,
            locations: v
                .pointer("/toolCall/locations")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|l| l["path"].as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default(),
            runtime_id: String::new(),
            raw_input: v
                .pointer("/toolCall/rawInput")
                .filter(|r| r.is_object())
                .filter(|r| serde_json::to_vec(r).is_ok_and(|b| b.len() <= MAX_RAW_INPUT))
                .cloned(),
        }
    }
}

/// The ACP outcome for a verdict: `{"outcome":"selected","optionId":..}` or `cancelled` when the
/// agent offered no option of the needed kind, or offered one option id under more than one kind
/// (the id would not say which kind Core chose).
pub fn outcome(verdict: &Verdict, options: &[(String, String)]) -> Value {
    let ambiguous = options
        .iter()
        .enumerate()
        .any(|(i, (id, _))| options[..i].iter().any(|(other, _)| other == id));
    if ambiguous {
        return json!({"outcome": "cancelled"});
    }
    let pick = |kinds: &[&str]| {
        kinds.iter().find_map(|k| {
            options
                .iter()
                .find(|(_, kind)| kind == k)
                .map(|(id, _)| id.clone())
        })
    };
    let chosen = match verdict {
        Verdict::Allow(_) => pick(&["allow_once"]),
        Verdict::Deny(_) => pick(&["reject_once", "reject_always"]),
        Verdict::Cancelled(_) => None,
    };
    match chosen {
        Some(id) => json!({"outcome": "selected", "optionId": id}),
        None => json!({"outcome": "cancelled"}),
    }
}
