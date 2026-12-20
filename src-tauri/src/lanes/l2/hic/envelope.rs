//! The HIC-2 envelope as the engine reads it (L2 section 3.3 `HicEnvelopeTerms` plus what the
//! envelope store has used so far), the pure coverage check, and (L2-WP05) the terms a member may
//! grant ([`validate_terms`]). The store, its records and IPC follow in the next part.
//!
//! Data sources (Rule 7): the member's folder grants (`agent_grants::GrantState`, read only:
//! scope roots must sit inside an active grant, and a write class inside a write grant) and the
//! escalation ledger's daily cap (`escalation::BudgetView::cap_micros`, read only).

use std::path::PathBuf;

use serde::Deserialize;

use super::action::{is_inside, ActionClass, ActionRequest};
use crate::agent_grants::{Access, GrantKind, GrantState};

/// The longest an envelope (and its wall time) may run: 24 h, a placeholder pending owner sign-off
/// (L2 open question Q-1).
pub const MAX_ENVELOPE_MS: u64 = 24 * 3_600_000;

/// The classes an envelope may name, by their wire names (spec L2-WP05). Never a chain effect, a
/// key operation, a grant or level change, a push, or a chain read.
pub const ENVELOPE_CLASSES: [(&str, ActionClass); 13] = [
    ("FsRead", ActionClass::FsRead),
    ("FsWrite", ActionClass::FsWrite),
    ("FsDelete", ActionClass::FsDelete),
    ("ShellExec", ActionClass::ShellExec),
    ("GitLocal", ActionClass::GitLocal),
    ("PackageInstall", ActionClass::PackageInstall),
    ("NetEgress", ActionClass::NetEgress),
    ("McpRead", ActionClass::McpRead),
    ("McpWrite", ActionClass::McpWrite),
    ("ModelSpend", ActionClass::ModelSpend),
    ("DevnetDeploy", ActionClass::DevnetDeploy),
    ("DevnetTx", ActionClass::DevnetTx),
    ("FaucetRequest", ActionClass::FaucetRequest),
];

/// `HicEnvelopeTerms` (section 3.3, frozen) as the member asked for it.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvelopeTerms {
    pub action_classes: Vec<String>,
    pub scope_roots: Vec<String>,
    pub max_ops: u32,
    pub max_wall_ms: u64,
    pub expires_at_ms: u64,
    pub model_spend_micro_usd: u64,
    pub faucet: bool,
}

/// A folder an active grant covers, and whether it may be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantedRoot {
    pub root: PathBuf,
    pub write: bool,
}

/// The folders the member's grants cover now (`now_s`: Unix seconds, the grants' unit). Revoked,
/// expired and not-yet-active grants cover nothing; the full-access window never makes a scope
/// (it is read only and at most 24 h on its own).
pub fn active_roots(doc: &GrantState, now_s: u64) -> Vec<GrantedRoot> {
    doc.grants
        .iter()
        .filter(|g| g.kind == GrantKind::Folder && g.revoked_at.is_none())
        .filter(|g| now_s >= g.granted_at && g.expires_at.is_none_or(|t| now_s < t))
        .map(|g| GrantedRoot {
            root: PathBuf::from(&g.root),
            write: g.access == Access::Write,
        })
        .collect()
}

/// Classes that act on a path and so need a scope root.
fn writes_a_path(c: ActionClass) -> bool {
    c.needs_path() && !c.is_read_only()
}

/// Checks the member's terms and makes a fresh envelope with id `id`. Refuses: an unknown,
/// excluded or repeated class; no class; a scope root that is not absolute and clean or not inside
/// an active grant (a write grant for any class that writes); a path class with no scope root;
/// no operations; wall time or expiry beyond [`MAX_ENVELOPE_MS`], or an expiry already past; model
/// spend above the escalation daily cap, or spend and the `ModelSpend` class not given together;
/// the faucet switch and the `FaucetRequest` class not given together.
pub fn validate_terms(
    t: &EnvelopeTerms,
    grants: &[GrantedRoot],
    model_daily_cap_micros: u64,
    now_ms: u64,
    id: &str,
) -> Result<Envelope, String> {
    let mut classes = Vec::new();
    for name in &t.action_classes {
        let class = ENVELOPE_CLASSES
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, c)| *c)
            .ok_or_else(|| format!("{name:?} cannot be part of an envelope"))?;
        if classes.contains(&class) {
            return Err(format!("{name} is listed twice"));
        }
        classes.push(class);
    }
    if classes.is_empty() {
        return Err("an envelope needs at least one action class".into());
    }
    let writes = classes.iter().any(|c| writes_a_path(*c));
    let mut roots = Vec::new();
    for r in &t.scope_roots {
        let root = PathBuf::from(r);
        let covered = grants
            .iter()
            .any(|g| is_inside(&g.root, &root, false) && (g.write || !writes));
        if !covered {
            return Err(format!(
                "{r} is not inside a folder the member granted{}",
                if writes { " for writing" } else { "" }
            ));
        }
        roots.push(root);
    }
    if roots.is_empty() && classes.iter().any(|c| c.needs_path()) {
        return Err("an envelope that acts on files needs a granted folder".into());
    }
    if t.max_ops == 0 || t.max_wall_ms == 0 || t.max_wall_ms > MAX_ENVELOPE_MS {
        return Err(
            "operations and wall time must be above zero and wall time at most 24 h".into(),
        );
    }
    if t.expires_at_ms <= now_ms || t.expires_at_ms - now_ms > MAX_ENVELOPE_MS {
        return Err("an envelope expires within the next 24 h".into());
    }
    let spends = classes.contains(&ActionClass::ModelSpend);
    if spends != (t.model_spend_micro_usd > 0) {
        return Err("model spend and the ModelSpend class go together".into());
    }
    if t.model_spend_micro_usd > model_daily_cap_micros {
        return Err("model spend cannot exceed the escalation daily cap".into());
    }
    if t.faucet != classes.contains(&ActionClass::FaucetRequest) {
        return Err("the faucet switch and the FaucetRequest class go together".into());
    }
    Ok(Envelope {
        id: id.to_string(),
        action_classes: classes,
        scope_roots: roots,
        max_ops: t.max_ops,
        ops_used: 0,
        max_wall_ms: t.max_wall_ms,
        wall_used_ms: 0,
        expires_at_ms: t.expires_at_ms,
        model_spend_micro_usd: t.model_spend_micro_usd,
        model_spent_micro_usd: 0,
        faucet: t.faucet,
        taint: TaintRule::Strict,
    })
}

/// How an envelope treats a session whose context holds untrusted content (owner D2, 0.6.3).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TaintRule {
    /// HGW-1 as decided 2026-10-15: after untrusted content every effect asks. Every envelope the
    /// member grants through `hic_envelope_grant_*` keeps this rule.
    #[default]
    Strict,
    /// "Auto for safe actions" (D2): effects that stay on this computer and can be undone keep
    /// running inside the envelope: file writes and deletes, local git, and a command when Core's
    /// sandbox holds the session or, with `shell_unsandboxed`, without it (goose until Core's
    /// sandbox lands, D14). Anything that leaves the computer asks.
    LocalUndoable { shell_unsandboxed: bool },
    /// 0.6.4 "Auto for safe actions" and "Allow for this session" (owner A1, 2026-12-18): after
    /// untrusted content, as `LocalUndoable { shell_unsandboxed: false }`. Before it, a command
    /// Core read and checked ([`ActionRequest::command_checked`]) also runs outside Core's sandbox
    /// inside the envelope's folders; [`TaintRule::runs_unsandboxed`] says when.
    SafeCommands,
    /// "Approve the plan" and "Full autonomy" (D2): everything the envelope covers.
    Waived,
}

impl TaintRule {
    /// Whether a tainted session may still run `class` under this rule (the envelope must also
    /// cover it).
    pub fn runs_tainted(self, class: ActionClass, in_sandbox: bool) -> bool {
        match self {
            TaintRule::Strict => false,
            TaintRule::LocalUndoable { shell_unsandboxed } => match class {
                ActionClass::FsWrite | ActionClass::FsDelete | ActionClass::GitLocal => true,
                ActionClass::ShellExec => in_sandbox || shell_unsandboxed,
                _ => false,
            },
            TaintRule::SafeCommands => TaintRule::LocalUndoable {
                shell_unsandboxed: false,
            }
            .runs_tainted(class, in_sandbox),
            TaintRule::Waived => true,
        }
    }

    /// Whether a command outside Core's sandbox may run under an envelope with this rule (the
    /// envelope must also cover it). Only the safe-commands rule, only for a session that has not
    /// read untrusted content, and only for a command Core read and checked (owner A1). Every
    /// other rule keeps #1887: outside the sandbox a command asks.
    pub fn runs_unsandboxed(self, req: &ActionRequest) -> bool {
        self == TaintRule::SafeCommands && req.command_checked && !req.tainted
    }
}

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
    /// What still runs after the session read untrusted content (D2).
    pub taint: TaintRule,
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
