//! Agent pings and waiting items, routed (L3-WP14 part a; lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md
//! 3.1 and L3-WP14). Owned by L3.
//!
//! An agent's `notify_member` call becomes a notification request here, under four rules:
//! - **Attribution.** The title starts with "<agent name> says: ", so a member never mistakes the
//!   agent's words for Citrate's. The text is plain and capped (`notify::plain_text`).
//! - **Agent routes only.** An agent may open `agent/...` or `inbox`, nothing else (no wallet, no
//!   settings, no waiting list). Its category is always `AgentPing`: only core posts waiting items.
//! - **Quiet hours** (the member's, in local time) hold the ping for the inbox; a held ping uses the
//!   hour's allowance like any other, so quiet hours never lift the limit (review, #1383).
//! - **A sliding hour per agent** of `agent_pings_per_hour` (default 4, at most 12). Extra tries
//!   become one inbox line: "Your agent tried to notify you N more times". Agent pings the member
//!   turned off reach nothing, not even the inbox.
//!
//! Waiting items (a Signature Ceremony or an agent permission request) are never limited, and they
//! coalesce: one notification when the waiting set gains an item, naming only how many wait.
//!
//! Part b registers the in-process `notify::agent_ping` that L1's `notify_member` tool calls, with
//! the OS offset from `chrono` (core #1197) and the process-wide limiter. Until then nothing outside
//! the tests calls this module, hence the `dead_code` allowance below, which part b removes.
//!
//! **Data sources** (Rule 7): every input is a parameter: the member's choices (`notify/prefs.json`
//! via `notify::load_prefs`), the OS permission, window focus, the clock and UTC offset, the agent's
//! id and display name (L1), and the set of waiting item ids (ceremony queue and agent permission
//! requests). No file, network or OS call here.
#![cfg_attr(not(test), allow(dead_code))]

use std::collections::{BTreeSet, HashMap, VecDeque};

use super::notify::{
    check_request, decide, plain_text, NotifyCategory, NotifyOutcome, NotifyPermission,
    NotifyPrefs, NotifyRequest, QuietHours, TITLE_MAX,
};

/// Agents the limiter remembers; past it the one idle longest is forgotten.
pub(crate) const MAX_AGENTS: usize = 64;
const HOUR_MS: u64 = 3_600_000;
/// An agent display name in the attribution, at most this many characters.
const NAME_MAX: usize = 24;
const DEFAULT_ROUTE: &str = "agent/chat";

/// What an agent's `notify_member` call carries (FROZEN schema, lanes/L3 3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentNotify {
    pub title: String,
    pub body: String,
    pub route: Option<String>,
}

/// The outcome, and the request the inbox keeps (absent when the call was refused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Routed {
    pub outcome: NotifyOutcome,
    pub request: Option<NotifyRequest>,
}

/// Minutes after midnight for "HH:MM", or `None`.
fn minute_of(t: &str) -> Option<u32> {
    let (h, m) = t.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Whether `local_minute` (minutes after local midnight) falls in the quiet hours. The window
/// starts at `start` and ends before `end`, wrapping midnight when `end` is earlier. Off, equal
/// ends or a malformed time hold nothing.
pub(crate) fn in_quiet_hours(q: &QuietHours, local_minute: u32) -> bool {
    let (Some(s), Some(e)) = (minute_of(&q.start), minute_of(&q.end)) else {
        return false;
    };
    if !q.enabled || s == e {
        return false;
    }
    if s < e {
        (s..e).contains(&local_minute)
    } else {
        local_minute >= s || local_minute < e
    }
}

/// Minutes after local midnight at `utc_ms`, for a UTC offset in seconds (east positive).
pub(crate) fn local_minute(utc_ms: u64, offset_secs: i32) -> u32 {
    const DAY_SECS: i64 = 24 * 3600;
    let secs = i64::try_from(utc_ms / 1000).unwrap_or(i64::MAX) + i64::from(offset_secs);
    // rem_euclid keeps it in 0..DAY_SECS for negative offsets, so the cast cannot truncate.
    u32::try_from(secs.rem_euclid(DAY_SECS) / 60).unwrap_or(0)
}

/// Per-agent sliding hour of shown pings, and the extra tries since the member last saw them.
#[derive(Debug, Default)]
pub(crate) struct AgentLimiter {
    shown: HashMap<String, VecDeque<u64>>,
    extra: HashMap<String, u32>,
    last_seen: HashMap<String, u64>,
}

impl AgentLimiter {
    fn prune(&mut self, agent: &str, now_ms: u64) {
        if let Some(q) = self.shown.get_mut(agent) {
            while q
                .front()
                .is_some_and(|t| now_ms.saturating_sub(*t) >= HOUR_MS)
            {
                q.pop_front();
            }
        }
    }

    /// Shown pings of `agent` in the hour before `now_ms`.
    pub(crate) fn used(&mut self, agent: &str, now_ms: u64) -> usize {
        self.prune(agent, now_ms);
        self.shown.get(agent).map_or(0, VecDeque::len)
    }

    /// Take one from the hour, or count an extra try.
    fn take(&mut self, agent: &str, cap: u8, now_ms: u64) -> bool {
        self.remember(agent, now_ms);
        if self.used(agent, now_ms) < usize::from(cap) {
            self.shown
                .entry(agent.to_string())
                .or_default()
                .push_back(now_ms);
            true
        } else {
            *self.extra.entry(agent.to_string()).or_default() += 1;
            false
        }
    }

    fn remember(&mut self, agent: &str, now_ms: u64) {
        self.last_seen.insert(agent.to_string(), now_ms);
        while self.last_seen.len() > MAX_AGENTS {
            let idle = self
                .last_seen
                .iter()
                .min_by_key(|(k, t)| (**t, (*k).clone()))
                .map(|(k, _)| k.clone());
            let Some(k) = idle else { break };
            self.last_seen.remove(&k);
            self.shown.remove(&k);
            self.extra.remove(&k);
        }
    }

    /// The inbox line for `agent`'s extra tries since the last call, once.
    pub(crate) fn take_extra(&mut self, agent: &str) -> Option<String> {
        let n = self.extra.remove(agent).filter(|n| *n > 0)?;
        Some(if n == 1 {
            "Your agent tried to notify you 1 more time".to_string()
        } else {
            format!("Your agent tried to notify you {n} more times")
        })
    }

    pub(crate) fn agents(&self) -> usize {
        self.last_seen.len()
    }
}

/// The request for an agent's call, or why it is refused: attribution, agent routes only,
/// category `AgentPing`, then `notify::check_request` (plain text, caps, route shape).
fn agent_request(
    agent_name: &str,
    call: &AgentNotify,
    now_ms: u64,
) -> Result<NotifyRequest, NotifyOutcome> {
    let route = call.route.as_deref().unwrap_or(DEFAULT_ROUTE);
    let first = route.split('/').next().unwrap_or("");
    if !(route == "inbox" || first == "agent") {
        return Err(NotifyOutcome::Rejected {
            reason: "an agent may open only Agent or the inbox".to_string(),
        });
    }
    let name = plain_text(agent_name, NAME_MAX).replace(':', " ");
    let name = name.trim();
    let name = if name.is_empty() { "Your agent" } else { name };
    let title = plain_text(
        &format!("{name} says: {}", plain_text(&call.title, TITLE_MAX)),
        TITLE_MAX,
    );
    check_request(&NotifyRequest {
        category: NotifyCategory::AgentPing,
        title,
        body: call.body.clone(),
        route: route.to_string(),
        item_id: format!("agent-ping:{now_ms}"),
    })
}

/// Route one agent ping at `now_ms` (local offset `offset_secs`). Order: the request's rules, the
/// member's choices (off: nothing at all), the agent's hour, quiet hours, then permission and focus
/// (`notify::decide`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn agent_ping_at(
    prefs: &NotifyPrefs,
    permission: NotifyPermission,
    window_focused: bool,
    limiter: &mut AgentLimiter,
    now_ms: u64,
    offset_secs: i32,
    agent_id: &str,
    agent_name: &str,
    call: &AgentNotify,
) -> Routed {
    let req = match agent_request(agent_name, call, now_ms) {
        Ok(r) => r,
        Err(outcome) => {
            return Routed {
                outcome,
                request: None,
            }
        }
    };
    let category_on = prefs
        .categories
        .get(&NotifyCategory::AgentPing)
        .copied()
        .unwrap_or(true);
    // Agent pings the member turned off reach nothing, not even the inbox (review, #1383).
    if !prefs.enabled || !category_on {
        return Routed {
            outcome: NotifyOutcome::CategoryOff,
            request: None,
        };
    }
    // The hourly limit is taken for every other well-formed call before quiet hours are read, so
    // quiet hours never lift it: each held ping is an inbox item too (review, #1383).
    let outcome = if !limiter.take(agent_id, prefs.agent_pings_per_hour, now_ms) {
        NotifyOutcome::RateLimited
    } else if in_quiet_hours(&prefs.quiet_hours, local_minute(now_ms, offset_secs)) {
        NotifyOutcome::QueuedQuietHours
    } else {
        decide(prefs, permission, window_focused, &req)
    };
    Routed {
        outcome,
        request: Some(req),
    }
}

/// Waiting items, coalesced: one notification when the set gains an item.
#[derive(Debug, Default)]
pub(crate) struct WaitingCoalescer {
    last: BTreeSet<String>,
}

impl WaitingCoalescer {
    /// The notification for the current waiting set, when it holds an id the last one did not.
    /// It names only how many wait, never what (item titles stay in the app).
    pub(crate) fn update(&mut self, pending: &BTreeSet<String>) -> Option<NotifyRequest> {
        let grew = pending.iter().any(|id| !self.last.contains(id));
        self.last = pending.clone();
        if !grew {
            return None;
        }
        let n = pending.len();
        let title = if n == 1 {
            "1 thing waits for you".to_string()
        } else {
            format!("{n} things wait for you")
        };
        Some(NotifyRequest {
            category: NotifyCategory::AgentTask,
            title,
            body: "Open Citrate to review it in the inbox.".to_string(),
            route: "inbox".to_string(),
            item_id: "waiting".to_string(),
        })
    }
}

#[cfg(test)]
#[path = "notify_router_tests.rs"]
mod tests;
