//! CX-S6.4 (lane s6), revised by L2-WP03: the Hermes code-task routing surface, under the HIC model.
//!
//! HIC (Human In Control) is the federation-wide, normative standard: citrate-federation
//! `.agentile/planset/2026-07-22-citrate-quorum/04_HIC_MODEL.md` as amended by
//! `ADR-2026-11-27-hic3-sandboxed-autonomy.md`. HIC-0 observes (read only, propose nothing),
//! **HIC-1 pauses every action for the human**, HIC-2 is budgeted autonomy inside an envelope,
//! HIC-3 is sandboxed autonomy (free inside the OS sandbox and the session worktree; nothing leaves
//! until the human reviews it), and HIC-X is a quarantine Core detects, never a setting.
//!
//! The policy engine that decides by level is `crate::lanes::l2::hic` (L2-WP03). It is implemented
//! but not wired: until the level store (L2-WP04) and its callers land, a Hermes agent is keyless
//! and runs each effect at **HIC-1**, the human deciding every one. The two effect shapes differ
//! only in the MECHANISM of that HIC-1 decision:
//!
//! - a **chain effect** (carries `to` + `data`) goes to the [`SignatureCeremony`](crate::ceremony)
//!   (S6.3): the decision is a real signature the human makes; the agent holds no key. That stays
//!   true at every level (04 L-1): the engine never allows a chain effect.
//! - a **code / shell task** (a WASM-capsule skill or an `agent-code` tool: file ops, shell_exec)
//!   is an HIC-1 **control decision** (`/approvals/approve|reject`): the human lets it proceed or
//!   aborts it. No signature is involved and, today, nothing auto-runs. The capsule sandbox
//!   (wasmtime 64 MiB + the armed epoch deadline) is the isolation; HIC-1 is the authorization.
//!
//! This module classifies an approval into the frozen `AgentHarnessDomain` kind
//! (`"chain" | "code" | "shell"`), which the UI reads to pick its HIC-1 control, and maps that kind
//! to the engine's `ActionClass` ([`action_class`]).
//!
//! NOTE FOR FUTURE DEVELOPERS: terminology. **HIC-1 is this federation's standard for what the
//! wider industry (and some upstream or vendored code, e.g. agent-core's `hitl` module) calls
//! "human-in-the-loop".** We use **HIC (Human In Control)** deliberately: it centers the human's
//! authority over the action, not a "loop" the human is a cog in. When you see the other term
//! anywhere, read it as HIC-1 and prefer HIC in new code, docs and UI.

use super::PendingApproval;
use crate::lanes::l2::hic::action::ActionClass;

/// The `AgentHarnessDomain` kind for an approval — and, by that kind, its HIC-1 route:
///
/// - `"chain"` (carries `to`+`data`) → the human's HIC-1 decision is a **signature** in the
///   SignatureCeremony (S6.3).
/// - `"shell"` / `"code"` → the human's HIC-1 decision is an explicit **approve/reject** (no
///   signature); a task naming a shell tool is surfaced as `shell` so the UI can warn louder
///   (shell_exec is the highest-risk `agent-code` tool). Nothing auto-runs today: the engine's
///   HIC-2 envelope and HIC-3 sandbox paths are not wired yet (L2-WP04 onward).
///
/// The UI reads this single string to pick the right HIC-1 control; the route is derivable from it,
/// so it is the one source of truth. The engine's class is derived from it ([`action_class`]),
/// never stored beside it.
pub fn classify_kind(a: &PendingApproval) -> &'static str {
    if a.to.is_some() && a.data.is_some() {
        return "chain";
    }
    let name = a.id.to_ascii_lowercase();
    if name.contains("shell") || name.contains("exec") || name.contains("bash") {
        "shell"
    } else {
        "code"
    }
}

/// The engine's class for an approval's kind: `chain` is a chain transaction proposal (always the
/// ceremony), `shell` a shell command, and `code` any other agent tool, judged as an MCP write
/// because the kind does not say what the tool touches (the strictest non-chain class: it is never
/// free at HIC-3). Not called by the running app yet (the engine is not wired).
#[cfg_attr(not(test), allow(dead_code))]
pub fn action_class(a: &PendingApproval) -> ActionClass {
    match classify_kind(a) {
        "chain" => ActionClass::ChainTxPropose,
        "shell" => ActionClass::ShellExec,
        _ => ActionClass::McpWrite,
    }
}

/// Normalize a batch of approvals to the domain kind vocabulary (`chain|code|shell`) in place — the
/// sidecar surfaces a coarse risk level; the UI needs the domain kind to pick the HIC-1 control.
pub fn normalize_kinds(approvals: &mut [PendingApproval]) {
    for a in approvals.iter_mut() {
        a.kind = classify_kind(a).to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approval(id: &str, to: Option<&str>, data: Option<&str>) -> PendingApproval {
        PendingApproval {
            id: id.to_string(),
            kind: "high".to_string(), // the coarse sidecar risk level, to be normalized
            summary: String::new(),
            to: to.map(str::to_string),
            data: data.map(str::to_string),
        }
    }

    #[test]
    fn a_chain_effect_is_classified_chain() {
        let a = approval("cap::eth-send", Some("0xabc"), Some("0x01"));
        assert_eq!(
            classify_kind(&a),
            "chain",
            "signed in the ceremony (HIC-1 by signature)"
        );
    }

    #[test]
    fn a_shell_task_is_flagged_shell() {
        let a = approval("shell_exec", None, None);
        assert_eq!(
            classify_kind(&a),
            "shell",
            "HIC-1 control decision; UI warns louder"
        );
    }

    #[test]
    fn a_plain_code_task_is_classified_code() {
        let a = approval("file_write", None, None);
        assert_eq!(
            classify_kind(&a),
            "code",
            "HIC-1 control decision (approve/reject)"
        );
    }

    #[test]
    fn each_kind_maps_to_the_engine_class() {
        let chain = approval("cap::eth-send", Some("0xabc"), Some("0x01"));
        assert_eq!(action_class(&chain), ActionClass::ChainTxPropose);
        assert_eq!(
            action_class(&approval("shell_exec", None, None)),
            ActionClass::ShellExec
        );
        assert_eq!(
            action_class(&approval("file_write", None, None)),
            ActionClass::McpWrite
        );
        // A `to` without `data` is not a chain effect by kind; it stays the strict code class.
        let half = approval("cap::eth-send", Some("0xabc"), None);
        assert_eq!(action_class(&half), ActionClass::McpWrite);
    }

    #[test]
    fn normalize_rewrites_the_coarse_risk_level_to_the_domain_kind() {
        let mut batch = vec![
            approval("cap::eth-send", Some("0xabc"), Some("0x01")),
            approval("shell_exec", None, None),
            approval("summarize", None, None),
        ];
        normalize_kinds(&mut batch);
        assert_eq!(batch[0].kind, "chain");
        assert_eq!(batch[1].kind, "shell");
        assert_eq!(batch[2].kind, "code");
    }
}
