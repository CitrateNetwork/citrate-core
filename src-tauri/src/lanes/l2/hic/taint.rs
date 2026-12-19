//! 0.6.4 (owner C1, 2026-12-18): Core's own record of which agent sessions read untrusted content.
//!
//! Before 0.6.4 every ACP session counted as tainted, always. The owner decided that taint is
//! tracked for real instead, because a command Core checked may now run outside Core's sandbox
//! only in a session that has not read untrusted content (owner A1). This module is where Core
//! marks a session the moment it learns of such a read; a mark is never removed while the session
//! lives (it ends with the session, [`forget`]).
//!
//! What marks a session (Core's own observations, never the agent's word):
//! - an ACP tool call that fetches from the web or runs a tool whose output Core cannot vouch for
//!   (the ACP host's sticky flag, `citrate_acp_host::events::update_reads_untrusted`, read with
//!   [`tainted`] by `acp_permission`);
//! - an ACP permission ask to fetch (class `NetEgress`);
//! - a command Core reads that downloads or reads from the network (`curl`, `wget`, `git fetch`,
//!   ...), for ACP and Hermes sessions alike ([`super::command_check::CommandReading`]);
//! - a connected app's tool result (L1-WP26a gateway tools).
//!
//! Hermes keeps its own record too (the sidecar's `taintSources` on a held command); Core's is
//! added to it, never subtracted.
//!
//! Data source (Rule 7): process memory only. A session that outlives the app does not exist
//! (sessions end with Core), so nothing is persisted.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

fn marks() -> std::sync::MutexGuard<'static, HashMap<String, &'static str>> {
    static M: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    M.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Mark session `key` as having read untrusted content (`why`, for the reason a card shows). The
/// first reason is kept.
pub fn mark(key: &str, why: &'static str) {
    if key.is_empty() {
        return;
    }
    marks().entry(key.to_string()).or_insert(why);
}

/// Why session `key` counts as tainted, if Core marked it.
pub fn tainted(key: &str) -> Option<&'static str> {
    marks().get(key).copied()
}

/// The session ended: its mark goes with it.
pub fn forget(key: &str) {
    marks().remove(key);
}
