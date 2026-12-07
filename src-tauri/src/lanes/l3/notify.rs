//! OS notifications, the core (L3-WP13 part a; lanes/L3_SHELL_ONBOARDING_NAV_NOTIFY.md 3.1 and
//! L3-WP13). Owned by L3.
//!
//! This part has no OS plugin yet: it checks and cleans a request, decides whether a notification
//! would show and why not (`notify_post` answers `Unsupported` in this build), and keeps the
//! member's choices. Part b adds the plugin (an L0 dependency PR) and the permission commands;
//! L3-WP14 adds quiet hours and the per-agent rate limit to the decision.
//!
//! A notification only ever says something and opens the app on its route. It never carries an
//! action (approve, sign, reply): this module has no field or call for one, and `notify_tests`
//! scans it for one.
//!
//! **Data sources** (Rule 7): the member's choices in `<app local data>/notify/prefs.json`, written
//! with `atomic_file::replace`; the OS permission state and window focus are inputs to `decide`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Plain-text caps (lanes/L3 3.1, the `notify_member` schema): 64 and 180 characters.
pub(crate) const TITLE_MAX: usize = 64;
pub(crate) const BODY_MAX: usize = 180;
pub(crate) const AGENT_PINGS_DEFAULT: u8 = 4;
pub(crate) const AGENT_PINGS_MAX: u8 = 12;
pub(crate) const PREFS_FILE: &str = "prefs.json";

/// The first route segments a notification may open: the app's places (the 0.5.9 ids and the
/// four-place ids, both resolved by `resolveRoute` in src/shell/places.ts) and the inbox.
const ROUTE_PLACES: &[&str] = &[
    "agent",
    "hermes",
    "groups",
    "node",
    "marketplace",
    "store",
    "wallet",
    "settings",
    "inbox",
];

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

/// A route a notification may open: lower-case segments of `a-z`, `0-9` and `-`, joined by `/`,
/// at most three, starting with a place or the inbox. No scheme, query, dot segment or empty one.
pub(crate) fn validate_route(route: &str) -> Result<String, String> {
    let segments: Vec<&str> = route.split('/').collect();
    let well_formed = !route.is_empty()
        && route.len() <= 64
        && segments.len() <= 3
        && segments.iter().all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    if !well_formed {
        return Err("the route is not an app route".to_string());
    }
    if !ROUTE_PLACES.contains(&segments[0]) {
        return Err(format!(
            "the route does not start with an app place: {}",
            segments[0]
        ));
    }
    Ok(route.to_string())
}

/// Plain text for the OS: control characters (including new lines and tabs), zero-width and
/// bidirectional-override characters become spaces, runs of spaces collapse, and text past `max`
/// characters is cut with an ellipsis so the cut is visible.
pub(crate) fn plain_text(input: &str, max: usize) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in input.chars() {
        let hidden = c.is_control()
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}');
        if hidden || c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    if out.chars().count() > max {
        let mut cut: String = out.chars().take(max.saturating_sub(1)).collect();
        cut = cut.trim_end().to_string();
        cut.push('\u{2026}');
        return cut;
    }
    out
}

fn item_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// The request as it may reach the OS, or `Rejected` with the reason.
pub(crate) fn check_request(req: &NotifyRequest) -> Result<NotifyRequest, NotifyOutcome> {
    let reject = |reason: String| NotifyOutcome::Rejected { reason };
    let route = validate_route(&req.route).map_err(reject)?;
    if !item_id_ok(&req.item_id) {
        return Err(reject("the item id is not a plain source key".to_string()));
    }
    let title = plain_text(&req.title, TITLE_MAX);
    if title.is_empty() {
        return Err(reject("the title is empty".to_string()));
    }
    Ok(NotifyRequest {
        category: req.category,
        title,
        body: plain_text(&req.body, BODY_MAX),
        route,
        item_id: req.item_id.clone(),
    })
}

/// Whether a checked request would show now, and if not, why. Order: the member's choices, then
/// the OS permission, then focus (the app is in front, so the inbox already shows it).
pub(crate) fn decide(
    prefs: &NotifyPrefs,
    permission: NotifyPermission,
    window_focused: bool,
    req: &NotifyRequest,
) -> NotifyOutcome {
    let category_on = prefs.categories.get(&req.category).copied().unwrap_or(true);
    if !prefs.enabled || !category_on {
        return NotifyOutcome::CategoryOff;
    }
    match permission {
        NotifyPermission::Granted => {}
        // Never asked is not granted. The prompt comes only from the member's Allow in the app.
        NotifyPermission::Denied | NotifyPermission::NotAsked => {
            return NotifyOutcome::PermissionDenied
        }
        NotifyPermission::Unsupported => return NotifyOutcome::Unsupported,
    }
    if window_focused {
        return NotifyOutcome::SuppressedFocused;
    }
    NotifyOutcome::Shown
}

fn hh_mm_ok(t: &str) -> bool {
    let b = t.as_bytes();
    if b.len() != 5
        || b[2] != b':'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| i == 2 || c.is_ascii_digit())
    {
        return false;
    }
    let h = u32::from(b[0] - b'0') * 10 + u32::from(b[1] - b'0');
    let m = u32::from(b[3] - b'0') * 10 + u32::from(b[4] - b'0');
    h < 24 && m < 60
}

/// The member's choices as stored: quiet hours must be "HH:MM", the agent ping cap is held to
/// 1..=12, and every category has an entry.
fn normalized(mut p: NotifyPrefs) -> Result<NotifyPrefs, String> {
    if !hh_mm_ok(&p.quiet_hours.start) || !hh_mm_ok(&p.quiet_hours.end) {
        return Err("quiet hours must be HH:MM, for example 22:00".to_string());
    }
    p.agent_pings_per_hour = p.agent_pings_per_hour.clamp(1, AGENT_PINGS_MAX);
    for c in CATEGORIES {
        p.categories.entry(c).or_insert(true);
    }
    Ok(p)
}

/// Saved choices, or the defaults when none were saved. A damaged file is an error, never a
/// silent reset.
pub(crate) fn load_prefs(dir: &Path) -> Result<NotifyPrefs, String> {
    match std::fs::read(dir.join(PREFS_FILE)) {
        Ok(bytes) => serde_json::from_slice::<NotifyPrefs>(&bytes)
            .map_err(|e| format!("the notification settings file could not be read: {e}"))
            .and_then(normalized),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(NotifyPrefs::default()),
        Err(e) => Err(format!(
            "the notification settings file could not be read: {e}"
        )),
    }
}

pub(crate) fn save_prefs(dir: &Path, prefs: NotifyPrefs) -> Result<NotifyPrefs, String> {
    let p = normalized(prefs)?;
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("could not create the settings folder: {e}"))?;
    let bytes = serde_json::to_vec_pretty(&p).map_err(|e| e.to_string())?;
    crate::atomic_file::replace(&dir.join(PREFS_FILE), &bytes)
        .map_err(|e| format!("could not save the notification settings: {e}"))?;
    Ok(p)
}

pub(crate) fn notify_dir<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    app.path()
        .app_local_data_dir()
        .map(|d| d.join("notify"))
        .map_err(|e| e.to_string())
}

/// **notify_prefs_get**: the member's notification choices.
/// Data source: `<app local data>/notify/prefs.json` (defaults when absent).
#[tauri::command]
pub async fn notify_prefs_get(app: tauri::AppHandle) -> Result<NotifyPrefs, String> {
    crate::blocking::off_main(move || load_prefs(&notify_dir(&app)?)).await
}

/// **notify_prefs_set**: save the member's notification choices (Settings, Notifications).
/// Data source: writes `<app local data>/notify/prefs.json` with `atomic_file::replace`.
#[tauri::command]
pub async fn notify_prefs_set(
    app: tauri::AppHandle,
    prefs: NotifyPrefs,
) -> Result<NotifyPrefs, String> {
    crate::blocking::off_main(move || save_prefs(&notify_dir(&app)?, prefs)).await
}

/// The OS permission in this build. It has no OS notification plugin yet (part b adds
/// tauri-plugin-notification through an L0 dependency PR), so it cannot show one: `Unsupported`.
pub(crate) fn os_permission() -> NotifyPermission {
    NotifyPermission::Unsupported
}

pub(crate) fn main_window_focused<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    use tauri::Manager;
    app.get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false)
}

/// Check, clean and decide one notification. Nothing reaches the OS in this build: the outcome
/// says why (`Unsupported` until part b), and the caller keeps the item in the inbox.
pub(crate) fn post<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    req: &NotifyRequest,
) -> NotifyOutcome {
    let req = match check_request(req) {
        Ok(r) => r,
        Err(outcome) => return outcome,
    };
    let prefs = match notify_dir(app).and_then(|d| load_prefs(&d)) {
        Ok(p) => p,
        Err(reason) => return NotifyOutcome::Rejected { reason },
    };
    decide(&prefs, os_permission(), main_window_focused(app), &req)
}

/// **notify_post**: ask for one OS notification (an agent task finished, a setup step, a node
/// alert). Returns why it did or did not show; the inbox keeps the item either way.
/// Data source: the request, `<app local data>/notify/prefs.json`, the main window's focus and
/// the OS permission (none in this build: `Unsupported`).
#[tauri::command]
pub async fn notify_post(
    app: tauri::AppHandle,
    request: NotifyRequest,
) -> Result<NotifyOutcome, String> {
    crate::blocking::off_main(move || Ok(post(&app, &request))).await
}

#[cfg(test)]
#[path = "notify_tests.rs"]
mod tests;
