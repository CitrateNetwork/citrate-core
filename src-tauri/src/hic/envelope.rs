//! The HIC-2 envelope as the engine reads it (L2 section 3.3 `HicEnvelopeTerms` plus what the
//! envelope store has used so far). The store, its IPC and its records are L2-WP05; this file is
//! the shape.

use std::path::PathBuf;

use super::action::ActionClass;

/// One granted envelope and its use so far.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Envelope {
    pub id: String,
    pub action_classes: Vec<ActionClass>,
    pub scope_roots: Vec<PathBuf>,
    pub max_ops: u32,
    pub ops_used: u32,
    pub max_wall_ms: u64,
    pub wall_used_ms: u64,
    pub expires_at_ms: u64,
    pub model_spend_micro_usd: u64,
    pub model_spent_micro_usd: u64,
    pub faucet: bool,
}

/// Spend caps that exist outside the HIC engine and that no level can exceed (H-7): the
/// escalation ledger's remaining cap and whether the faucet window has a request left. Read
/// only; the escalation and faucet modules stay the enforcers.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct SpendCaps {
    pub model_spend_remaining_micro_usd: u64,
    pub faucet_available: bool,
}
