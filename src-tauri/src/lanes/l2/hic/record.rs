//! Record before effect (H-8): the engine's records in core's HIC outbox (`hic_records`).
//!
//! Three new record kinds: `hic.decision` (an `Allow` the engine gave, with decision
//! `auto_read_only`, `auto_within_budget` or `auto_in_sandbox`), `hic.level_changed` and
//! `hic.quarantine` (`approved`). The outbox's validator (`hic_records::validate`, L0) and the
//! sidecar's `POST /records/core` (citrate-agent-runtime) do not accept these kinds yet, so today
//! every write here is refused and the engine answers `Deny{RecordFailed}`: it fails closed. The
//! kinds become writable through an L0 seam that adds them to the validator together with the
//! sidecar change, so an export never stalls on a kind the sidecar refuses.

use super::action::ActionRequest;
use super::engine::{AllowBasis, DecisionRecorder};
use super::level::HicLevel;
use crate::hic_records::{fit, HicEvent, HicOutbox};

/// An `Allow` the engine gave.
pub const KIND_DECISION: &str = "hic.decision";
/// A session's level changed.
pub const KIND_LEVEL_CHANGED: &str = "hic.level_changed";
/// A session was quarantined.
pub const KIND_QUARANTINE: &str = "hic.quarantine";

/// The outbox event for an `Allow`. No outcome: the effect has not run when this is written.
pub fn decision_event(req: &ActionRequest, level: HicLevel, basis: &AllowBasis) -> HicEvent {
    let (decision, why) = match basis {
        AllowBasis::ReadOnly => ("auto_read_only", "a read".to_string()),
        AllowBasis::Envelope { id, remaining } => (
            "auto_within_budget",
            format!("inside envelope {id}, {remaining} operations left"),
        ),
        AllowBasis::Sandbox => (
            "auto_in_sandbox",
            "inside the sandbox and the session worktree".to_string(),
        ),
    };
    HicEvent {
        kind: KIND_DECISION.to_string(),
        decision: decision.to_string(),
        subject: fit(
            &format!(
                "{:?} in session {} by {}: {}",
                req.class, req.session_id, req.agent_id, req.summary
            ),
            300,
        ),
        reason: fit(&format!("HIC-{}: {why}", level.as_str()), 400),
        outcome: None,
        outcome_detail: None,
        evidence: Vec::new(),
    }
}

/// The outbox event for a level change the member made or confirmed.
pub fn level_changed_event(session_id: &str, from: HicLevel, to: HicLevel, by: &str) -> HicEvent {
    HicEvent {
        kind: KIND_LEVEL_CHANGED.to_string(),
        decision: "approved".to_string(),
        subject: fit(&format!("session {session_id}"), 300),
        reason: fit(
            &format!("HIC-{} to HIC-{} by {by}", from.as_str(), to.as_str()),
            400,
        ),
        outcome: Some("completed".to_string()),
        outcome_detail: None,
        evidence: Vec::new(),
    }
}

/// The outbox event for a quarantine Core entered.
pub fn quarantine_event(session_id: &str, reason: &str) -> HicEvent {
    HicEvent {
        kind: KIND_QUARANTINE.to_string(),
        decision: "approved".to_string(),
        subject: fit(&format!("session {session_id}"), 300),
        reason: fit(reason, 400),
        outcome: Some("completed".to_string()),
        outcome_detail: None,
        evidence: Vec::new(),
    }
}

impl DecisionRecorder for HicOutbox {
    fn record_allow(
        &self,
        req: &ActionRequest,
        level: HicLevel,
        basis: &AllowBasis,
        now_ms: u64,
    ) -> Result<String, String> {
        let rec = self.append(decision_event(req, level, basis), now_ms)?;
        Ok(format!("core-hic-{}", rec.record_id))
    }
}
