//! The HIC policy engine (L2 section 3.1, invariants H-1 to H-10; ADR-2026-11-27).
//!
//! [`evaluate`] is the level matrix: a pure function of the session's policy (level, envelope,
//! worktree, spend caps), the request and the time. [`HicEngine::decide`] gathers the policy from
//! its [`PolicySource`] and applies record-before-effect: an `Allow` leaves only after its record
//! is written, and a record that cannot be written is `Deny{RecordFailed}` (H-8).
//!
//! The matrix, after the request's [`effective class`](ActionRequest::effective_class):
//! - X (quarantined): every class is denied, reads too; the session is stopped.
//! - A `scope.path` that is not a clean absolute path is denied as outside scope at every level.
//! - Reads that cost nothing are allowed at HIC-0 to HIC-3 (the folder grants still bound what
//!   the sidecar reads); a read that spends or moves value is judged as an effect.
//! - HIC-0: everything else is denied (observe only; owner D-5 keeps HIC-0 read only, so a chain
//!   effect at HIC-0 is denied rather than offered to the ceremony).
//! - Chain effects (a transaction, a 40204 publish, a key operation, anything naming a chain other
//!   than the local devnet) ask through the SignatureCeremony at HIC-1 to HIC-3; nothing allows them.
//! - Grant and level changes ask as a control decision at HIC-1 to HIC-3.
//! - HIC-2: an effect the session's envelope covers, untainted, is allowed; others ask. A tainted
//!   session runs only what the envelope's [`TaintRule`](super::envelope::TaintRule) lets through
//!   (none by default, HGW-1; undoable local effects for a runtime profile, owner D2).
//! - HIC-3: an effect that stays inside the sandbox and the session worktree is allowed, tainted
//!   or not (owner L2-Q2). Every promotion (push, an install or write outside the worktree) and
//!   every effect outside the sandbox asks (ADR decision 4). A session whose launch record shows
//!   no enforced sandbox, or that has no worktree, is not at HIC-3: it runs at HIC-1.
//! - A harness outside the 0.6.0 ACP set runs at HIC-1 at most.

use sha2::{Digest, Sha256};
use std::path::PathBuf;

use super::action::{is_clean_absolute, is_inside, ActionClass, ActionRequest};
use super::envelope::{Envelope, SpendCaps};
use super::level::{HicLevel, LevelRead};

/// How an `Ask` is answered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ApprovalRoute {
    /// An HIC-1 approve or reject (no signature).
    ControlDecision,
    /// A signature the member makes in the SignatureCeremony.
    SignatureCeremony,
}

/// Why an `Allow` holds.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AllowBasis {
    Sandbox,
    Envelope { id: String, remaining: u32 },
    ReadOnly,
}

/// Why a request is refused outright.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DenyCode {
    ObserveOnly,
    OutsideScope,
    Quarantined,
    RecordFailed,
}

/// The engine's answer.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Decision {
    Allow {
        record_id: String,
        level: HicLevel,
        basis: AllowBasis,
    },
    Ask {
        approval_id: String,
        route: ApprovalRoute,
        reason: String,
    },
    Deny {
        code: DenyCode,
        reason: String,
    },
}

/// The matrix's answer, before any record or approval id exists.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Verdict {
    Allow {
        level: HicLevel,
        basis: AllowBasis,
    },
    Ask {
        route: ApprovalRoute,
        reason: String,
    },
    Deny {
        code: DenyCode,
        reason: String,
    },
}

/// Everything the matrix reads about one session.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SessionPolicy {
    /// The level store's answer (L2-WP04).
    pub level: LevelRead,
    /// The session's envelope, if one is granted (L2-WP05).
    pub envelope: Option<Envelope>,
    /// The session worktree from the launch record (L1 `session_worktree`, L2-WP09).
    pub worktree: Option<PathBuf>,
    /// The escalation ledger's and the faucet window's remaining caps (read only).
    pub caps: SpendCaps,
}

/// Where the engine reads a session's policy.
pub trait PolicySource: Send + Sync {
    fn policy(&self, session_id: &str, now_ms: u64) -> SessionPolicy;
    /// Use `req` from envelope `envelope_id`, write-ahead (L2-WP05): `Ok(operations left)` only
    /// once the use is durable. A source that keeps no envelope refuses.
    fn consume_envelope(
        &self,
        req: &ActionRequest,
        envelope_id: &str,
        caps: &SpendCaps,
        now_ms: u64,
    ) -> Result<u32, String>;
}

/// Where the engine writes the record of an `Allow` before returning it (H-8).
pub trait DecisionRecorder: Send + Sync {
    /// Write the record; `Ok(record id)` only once it is durable.
    fn record_allow(
        &self,
        req: &ActionRequest,
        level: HicLevel,
        basis: &AllowBasis,
        now_ms: u64,
    ) -> Result<String, String>;
}

/// The policy while no level store exists (until L2-WP04): every session has no answer, so every
/// session runs at HIC-1 (H-10), which is today's behavior.
pub struct NoLevelStore;

impl PolicySource for NoLevelStore {
    fn policy(&self, _session_id: &str, _now_ms: u64) -> SessionPolicy {
        SessionPolicy {
            level: LevelRead::NoAnswer,
            envelope: None,
            worktree: None,
            caps: SpendCaps::default(),
        }
    }

    fn consume_envelope(
        &self,
        _: &ActionRequest,
        _: &str,
        _: &SpendCaps,
        _: u64,
    ) -> Result<u32, String> {
        Err("no envelope store".into())
    }
}

/// The engine: a policy source and a recorder.
pub struct HicEngine {
    source: Box<dyn PolicySource>,
    recorder: Box<dyn DecisionRecorder>,
}

impl HicEngine {
    pub fn new(source: Box<dyn PolicySource>, recorder: Box<dyn DecisionRecorder>) -> Self {
        HicEngine { source, recorder }
    }

    /// The matrix's answer for `req` with the session's policy of now, and nothing else: no
    /// envelope use, no record. 0.6.4: Core asks this about each file a command names for writing
    /// or deleting before it marks the command checked ([`super::command_check`]).
    pub fn verdict(&self, req: &ActionRequest, now_ms: u64) -> Verdict {
        evaluate(&self.source.policy(&req.session_id, now_ms), req, now_ms)
    }

    /// Decide one request. An `Allow` is returned only after its record is written.
    pub fn decide(&self, req: &ActionRequest, now_ms: u64) -> Decision {
        let policy = self.source.policy(&req.session_id, now_ms);
        match evaluate(&policy, req, now_ms) {
            Verdict::Allow { level, mut basis } => {
                // Write-ahead (L2-WP05): the envelope's use is durable before the effect may run.
                // A use that cannot be made (used up meanwhile, revoked, not written) asks.
                if let AllowBasis::Envelope { id, remaining } = &mut basis {
                    match self.source.consume_envelope(req, id, &policy.caps, now_ms) {
                        Ok(left) => *remaining = left,
                        Err(e) => {
                            return Decision::Ask {
                                approval_id: approval_id(req, now_ms),
                                route: ApprovalRoute::ControlDecision,
                                reason: format!(
                                    "the envelope cannot cover this ({e}), so the member decides"
                                ),
                            }
                        }
                    }
                }
                match self.recorder.record_allow(req, level, &basis, now_ms) {
                    Ok(record_id) => Decision::Allow {
                        record_id,
                        level,
                        basis,
                    },
                    Err(e) => Decision::Deny {
                        code: DenyCode::RecordFailed,
                        reason: format!(
                            "the decision could not be recorded, so it does not run: {e}"
                        ),
                    },
                }
            }
            Verdict::Ask { route, reason } => Decision::Ask {
                approval_id: approval_id(req, now_ms),
                route,
                reason,
            },
            Verdict::Deny { code, reason } => Decision::Deny { code, reason },
        }
    }
}

/// A stable id for the approval a request asks for: equal inputs give equal ids.
pub fn approval_id(req: &ActionRequest, now_ms: u64) -> String {
    let mut h = Sha256::new();
    h.update(b"citrate-core/hic-approval/v1\n");
    h.update(req.identity_bytes());
    h.update(now_ms.to_be_bytes());
    format!("hic-{}", hex::encode(&h.finalize()[..16]))
}

/// The level that actually applies to this request: X and HIC-0 as stored; HIC-2 and HIC-3 only
/// for a harness in the release set; HIC-3 only with an enforced sandbox and a worktree.
pub fn level_in_force(policy: &SessionPolicy, req: &ActionRequest) -> HicLevel {
    let level = policy.level.in_force();
    match level {
        HicLevel::Envelope | HicLevel::Sandboxed if !req.harness.in_release_set() => {
            HicLevel::ApproveEach
        }
        HicLevel::Sandboxed if !req.in_sandbox || policy.worktree.is_none() => {
            HicLevel::ApproveEach
        }
        other => other,
    }
}

fn ask(route: ApprovalRoute, reason: &str) -> Verdict {
    Verdict::Ask {
        route,
        reason: reason.to_string(),
    }
}

fn deny(code: DenyCode, reason: &str) -> Verdict {
    Verdict::Deny {
        code,
        reason: reason.to_string(),
    }
}

/// Whether an HIC-3 session may run `req` without asking: it stays inside the sandbox and the
/// worktree, and moves no money.
fn sandbox_covers(policy: &SessionPolicy, req: &ActionRequest, class: ActionClass) -> bool {
    if !class.sandbox_contained() || req.cost.micro_usd > 0 || req.cost.wei > 0 {
        return false;
    }
    let Some(worktree) = policy.worktree.as_deref() else {
        return false;
    };
    if !class.needs_path() {
        // Devnet work: the effective class already proved the chain is the local devnet.
        return true;
    }
    req.scope
        .path
        .as_deref()
        .is_some_and(|p| is_inside(worktree, p, class.path_is_target()))
}

/// The level matrix. Pure: equal inputs give equal verdicts.
pub fn evaluate(policy: &SessionPolicy, req: &ActionRequest, now_ms: u64) -> Verdict {
    use ApprovalRoute::{ControlDecision, SignatureCeremony};
    let level = level_in_force(policy, req);
    let class = req.effective_class();
    if level == HicLevel::Quarantined {
        return deny(
            DenyCode::Quarantined,
            "this session is quarantined; nothing runs until the member releases it",
        );
    }
    if req
        .scope
        .path
        .as_deref()
        .is_some_and(|p| !is_clean_absolute(p))
    {
        return deny(
            DenyCode::OutsideScope,
            "the path is not an absolute path without '..'",
        );
    }
    if class.is_read_only() && req.cost.micro_usd == 0 && req.cost.wei == 0 {
        return Verdict::Allow {
            level,
            basis: AllowBasis::ReadOnly,
        };
    }
    if level == HicLevel::Observe {
        return deny(
            DenyCode::ObserveOnly,
            "this session observes only; the agent may read and propose nothing",
        );
    }
    if class.is_chain_effect() {
        return ask(
            SignatureCeremony,
            "a chain effect is signed by the member in the signature ceremony",
        );
    }
    if class.is_member_control() {
        return ask(
            ControlDecision,
            "a change to the member's grants or HIC level needs the member's decision",
        );
    }
    match level {
        HicLevel::Envelope => {
            // D2 (0.6.3): a tainted session keeps running only what the envelope's taint rule
            // lets through; the default rule (HGW-1) lets nothing through.
            if let Some(env) = policy.envelope.as_ref() {
                if !req.tainted || env.taint.runs_tainted(class, req.in_sandbox) {
                    if let Some(remaining) = env.covers(req, class, &policy.caps, now_ms) {
                        return Verdict::Allow {
                            level,
                            basis: AllowBasis::Envelope {
                                id: env.id.clone(),
                                remaining,
                            },
                        };
                    }
                }
            }
            if req.tainted {
                ask(
                    ControlDecision,
                    "the agent read untrusted content, so each effect needs the member's decision",
                )
            } else {
                ask(ControlDecision, "this is outside the session's envelope")
            }
        }
        HicLevel::Sandboxed if sandbox_covers(policy, req, class) => Verdict::Allow {
            level,
            basis: AllowBasis::Sandbox,
        },
        HicLevel::Sandboxed => ask(
            ControlDecision,
            "this leaves the sandbox or the session worktree, so the member reviews it first",
        ),
        _ => ask(ControlDecision, "each effect needs the member's decision"),
    }
}
