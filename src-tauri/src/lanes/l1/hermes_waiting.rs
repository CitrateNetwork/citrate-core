//! 0.6.3 (AI-6 notify half, owner D6): which Hermes sessions have approval cards waiting for the
//! member, so the inbox and the OS notification can say a run is paused.
//!
//! The Hermes sidecar parks its own approval cards (action, `shell_run` and MCP cards) with no
//! deadline in an HIC-aware session and counts them per session as `waitingForMember` in
//! `GET /sessions` (citrate-agent-runtime #166). This module reads that list and keeps only the
//! sessions with at least one waiting card. It writes nothing and answers no card: the member
//! answers on the card, in the app.
//!
//! Data source (Rule 7): the bundled Hermes sidecar's control API, `GET /sessions`, through the
//! bearer-authed manager ([`crate::hermes::HermesManager::control_get_path`]). No sidecar running
//! means no Hermes card can wait, so the answer is an empty list. A sidecar older than #166 sends
//! no count, so nothing is listed for it.

use serde::Serialize;
use serde_json::Value;

use crate::hermes::{HermesError, HermesManager};

/// Most sessions listed (the sidecar holds a handful; the cap bounds a bad answer).
pub const MAX_SESSIONS: usize = 64;
/// Highest count reported per session (the sidecar caps its own queue well below this).
pub const MAX_COUNT: u32 = 99;
/// Longest session id kept (sidecar ids are short).
pub const MAX_ID_LEN: usize = 100;

/// One Hermes session with approval cards waiting for the member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HermesWaiting {
    /// The sidecar's session id.
    pub session_id: String,
    /// How many of the session's own approval cards wait (1 to [`MAX_COUNT`]).
    pub waiting: u32,
}

fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '-'))
}

/// The sessions of a `GET /sessions` answer with at least one waiting card. A session whose id
/// is not a plain key, or whose count is missing or not a whole number, is left out.
pub fn waiting_from_list(list: &Value) -> Vec<HermesWaiting> {
    let Some(sessions) = list.get("sessions").and_then(Value::as_array) else {
        return vec![];
    };
    sessions
        .iter()
        .filter_map(|s| {
            let id = s.get("id").and_then(Value::as_str)?;
            let n = s.get("waitingForMember").and_then(Value::as_u64)?;
            if n == 0 || !plain_id(id) {
                return None;
            }
            Some(HermesWaiting {
                session_id: id.to_string(),
                waiting: u32::try_from(n).unwrap_or(MAX_COUNT).min(MAX_COUNT),
            })
        })
        .take(MAX_SESSIONS)
        .collect()
}

/// Read the waiting sessions from `mgr` (`None`: no sidecar running). An error from a running
/// sidecar is returned as an error, never as an empty list, so the inbox keeps what it shows.
pub(crate) fn read(mgr: Option<&HermesManager>) -> Result<Vec<HermesWaiting>, String> {
    let Some(mgr) = mgr else {
        return Ok(vec![]);
    };
    let resp = match mgr.control_get_path("/sessions") {
        Ok(r) => r,
        Err(HermesError::NotRunning) => return Ok(vec![]),
        Err(e) => return Err(e.to_string()),
    };
    if !(200..300).contains(&resp.status) {
        return Err(format!(
            "the Hermes sidecar answered {} to its session list",
            resp.status
        ));
    }
    let list: Value = serde_json::from_str(&resp.body)
        .map_err(|e| format!("the Hermes session list could not be read: {e}"))?;
    Ok(waiting_from_list(&list))
}

/// **hermes_sessions_waiting**: the Hermes sessions whose approval cards wait for the member
/// (empty when the sidecar is not running). Read only.
/// Data source: the running Hermes sidecar's `GET /sessions` (`waitingForMember` per session).
#[tauri::command]
pub async fn hermes_sessions_waiting() -> Result<Vec<HermesWaiting>, String> {
    crate::blocking::off_main(|| read(crate::hermes::running_manager())).await
}

#[cfg(test)]
#[path = "hermes_waiting_tests.rs"]
mod tests;
