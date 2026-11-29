//! OS notifications, the core (L3-WP13 part a; lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md 3.1 and
//! L3-WP13). Owned by L3.
//!
//! This part has no OS plugin yet: it checks and cleans a request, decides whether a notification
//! would show and why not, and keeps the member's choices. Part b adds the plugin (an L0 dependency
//! PR), the permission commands and `notify_post`; L3-WP14 adds quiet hours and the per-agent rate
//! limit to the decision.
//!
//! A notification only ever says something and opens the app on its route. It never carries an
//! action (approve, sign, reply): this module has no field or call for one, and `notify_tests`
//! scans it for one.
//!
//! **Data sources** (Rule 7): the member's choices in `<app local data>/notify/prefs.json`, written
//! with `atomic_file::replace`; the OS permission state and window focus are inputs to `decide`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Plain-text caps (lanes/L3 3.1, the `notify_member` schema): 64 and 180 characters.
pub(crate) const TITLE_MAX: usize = 64;
pub(crate) const BODY_MAX: usize = 180;
pub(crate) const AGENT_PINGS_DEFAULT: u8 = 4;
pub(crate) const AGENT_PINGS_MAX: u8 = 12;
pub(crate) const PREFS_FILE: &str = "prefs.json";


#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NotifyCategory {
    AgentTask,
    AgentPing,
    Setup,
    Mention,
    Node,
}

const CATEGORIES: [NotifyCategory; 5] = [
    NotifyCategory::AgentTask,
    NotifyCategory::AgentPing,
    NotifyCategory::Setup,
    NotifyCategory::Mention,
    NotifyCategory::Node,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifyRequest {
    pub category: NotifyCategory,
    pub title: String,
    pub body: String,
    pub route: String,
    pub item_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum NotifyOutcome {
    Shown,
    QueuedQuietHours,
    RateLimited,
    SuppressedFocused,
    CategoryOff,
    PermissionDenied,
    Unsupported,
    Rejected { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuietHours {
    pub enabled: bool,
    /// Local time, "HH:MM".
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotifyPrefs {
    pub enabled: bool,
    pub categories: BTreeMap<NotifyCategory, bool>,
    pub quiet_hours: QuietHours,
    pub agent_pings_per_hour: u8,
}

impl Default for NotifyPrefs {
    fn default() -> Self {
        Self {
            enabled: true,
            categories: CATEGORIES.iter().map(|c| (*c, true)).collect(),
            quiet_hours: QuietHours {
                enabled: false,
                start: "22:00".to_string(),
                end: "07:00".to_string(),
            },
            agent_pings_per_hour: AGENT_PINGS_DEFAULT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NotifyPermission {
    Granted,
    Denied,
    NotAsked,
    Unsupported,
}

#[cfg(test)]
#[path = "notify_tests.rs"]
mod tests;
