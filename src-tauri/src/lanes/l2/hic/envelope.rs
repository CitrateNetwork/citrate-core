//! The HIC-2 envelope as the engine reads it (L2 section 3.3 `HicEnvelopeTerms` plus what the
//! envelope store has used so far). The store, its IPC and its records are L2-WP05; this file is
//! the shape and the pure coverage check.

use std::path::PathBuf;

use super::action::{is_inside, ActionClass, ActionRequest};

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

impl Envelope {
    /// Whether this envelope covers `req` (judged as `class`) at `now_ms`. `Some(ops left after
    /// it)` when it does. Every bound must hold; an envelope never covers a chain effect, a key
    /// operation, a grant change or a level change, and never a request that moves value.
    pub fn covers(
        &self,
        req: &ActionRequest,
        class: ActionClass,
        caps: &SpendCaps,
        now_ms: u64,
    ) -> Option<u32> {
        if now_ms >= self.expires_at_ms
            || !class.envelope_eligible()
            || !self.action_classes.contains(&class)
            || req.cost.wei > 0
        {
            return None;
        }
        if class.needs_path() {
            let path = req.scope.path.as_deref()?;
            let strict = class.path_is_target();
            if !self.scope_roots.iter().any(|r| is_inside(r, path, strict)) {
                return None;
            }
        }
        if class == ActionClass::NetEgress
            && req
                .scope
                .host
                .as_deref()
                .is_none_or(|h| h.trim().is_empty())
        {
            return None;
        }
        let ops = self.ops_used.checked_add(req.cost.ops.max(1))?;
        let wall = self.wall_used_ms.checked_add(req.cost.wall_ms)?;
        let spent = self.model_spent_micro_usd.checked_add(req.cost.micro_usd)?;
        if ops > self.max_ops
            || wall > self.max_wall_ms
            || spent > self.model_spend_micro_usd
            || req.cost.micro_usd > caps.model_spend_remaining_micro_usd
        {
            return None;
        }
        if class == ActionClass::FaucetRequest && !(self.faucet && caps.faucet_available) {
            return None;
        }
        Some(self.max_ops - ops)
    }
}
