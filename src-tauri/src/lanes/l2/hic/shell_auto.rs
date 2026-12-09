//! L2-WP07 core part 2 (RED stub): session-bound wiring of the auto-decider. Replaced in the next
//! commit; the tests in `shell_auto_tests.rs` fail against it.
#![cfg_attr(not(test), allow(dead_code))]

use serde::Serialize;

use super::engine::HicEngine;

pub const FLAG: &str = "CITRATE_HIC_AUTO_DECIDE";

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Allowed,
    Declined,
    Card,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutoDecideView {
    pub outcome: Outcome,
    pub reason: String,
    pub record_id: Option<String>,
}

pub fn enabled(_v: Option<&str>) -> bool {
    false
}

pub fn held_taint(_item: &serde_json::Value) -> bool {
    false
}

pub fn auto_decide_held<F>(
    _enabled: bool,
    _engine: &HicEngine,
    _session_id: &str,
    _pending: &serde_json::Value,
    _id: &str,
    _now_ms: u64,
    _post: F,
) -> AutoDecideView
where
    F: FnOnce(&str, bool, &[String], &str) -> Result<(), String>,
{
    AutoDecideView {
        outcome: Outcome::Allowed,
        reason: String::new(),
        record_id: None,
    }
}
