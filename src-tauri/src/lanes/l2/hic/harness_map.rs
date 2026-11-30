//! L2-WP08: how Core launches each ACP harness for a session's HIC level (lane file section 3.6).
//!
//! The table is data: one [`Cell`] per harness and level, each with the flags, environment and
//! config overrides Core passes, whether the cell needs Core's enforced sandbox, and whether it is
//! `verified` against the pinned harness version (L1's pin list). Until a cell is verified the
//! session runs at HIC-1 at most: [`launch_policy`] falls back to the harness's HIC-1 cell, except
//! that HIC-0 keeps its own (more restrictive) cell, because falling back would widen it. A cell
//! that gives the harness free rein (HIC-3) is used only when Core's sandbox is enforced for the
//! session (`sandbox_launch::LaunchRecord::in_sandbox`); otherwise the HIC-1 cell applies. A
//! quarantined session is never launched, and neither is a harness outside the table (Grok Build,
//! Muse Code, any other) at any level. No cell ever names Codex's `danger-full-access`.
//! Spike checklist note: verify each HIC-0 value is accepted by the pinned harness (a value it
//! rejected could drop it to a wider default), not only that the mode behaves.
//!
//! Data source (Rule 7): the harnesses' documented permission modes (Codex `approval_policy` and
//! `sandbox_mode`, Claude Agent permission modes, Gemini CLI `--approval-mode`, goose `GOOSE_MODE`)
//! as the planset lists them. None is verified against a pinned binary yet (the WP08 spike), so
//! only Hermes at HIC-1 (today's launch, no flags) is marked verified.

use super::action::Harness;
use super::level::HicLevel;

/// What Core passes when it starts the harness, and the level that launch really gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessLaunchPolicy {
    /// The level the launch gives (the asked level, or HIC-1 when that cell cannot be used). It
    /// is the level Core's engine applies to the session's requests; an unverified cell's flags
    /// are not proven to make the harness ask, so until the spike verifies a cell the launcher
    /// must route every tool the harness can run through `session/request_permission`. The
    /// launcher records this level (not the stored one) in the launch record.
    pub level: HicLevel,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub config_overrides: Vec<(String, String)>,
    /// The cell used was verified against the pinned harness version.
    pub verified: bool,
}

/// One harness at one level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub policy: HarnessLaunchPolicy,
    /// Usable only when Core's OS sandbox is enforced for the session.
    pub needs_sandbox: bool,
    pub verified: bool,
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn kv(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(k, x)| (k.to_string(), x.to_string()))
        .collect()
}

fn mk(
    level: HicLevel,
    args: &[&str],
    env: &[(&str, &str)],
    overrides: &[(&str, &str)],
    verified: bool,
) -> Cell {
    Cell {
        policy: HarnessLaunchPolicy {
            level,
            args: s(args),
            env: kv(env),
            config_overrides: kv(overrides),
            verified,
        },
        needs_sandbox: level == HicLevel::Sandboxed,
        verified,
    }
}

/// The table cell for `harness` at `level`, if there is one (none for X, nor for a harness outside
/// the release set).
pub fn cell(harness: &Harness, level: HicLevel) -> Option<Cell> {
    use HicLevel::{ApproveEach as L1, Envelope as L2, Observe as L0, Sandboxed as L3};
    let c = match (harness, level) {
        // Hermes reads its level from the session policy document (L2-WP07), not from flags.
        (Harness::Hermes, L1) => mk(L1, &[], &[], &[], true),
        (Harness::Hermes, l @ (L0 | L2 | L3)) => mk(l, &[], &[], &[], false),
        (Harness::Codex, L0) => mk(
            L0,
            &[],
            &[],
            &[
                ("sandbox_mode", "read-only"),
                ("approval_policy", "untrusted"),
            ],
            false,
        ),
        (Harness::Codex, L1) => mk(
            L1,
            &[],
            &[],
            &[
                ("sandbox_mode", "workspace-write"),
                ("approval_policy", "untrusted"),
            ],
            false,
        ),
        (Harness::Codex, L2) => mk(
            L2,
            &[],
            &[],
            &[
                ("sandbox_mode", "workspace-write"),
                ("approval_policy", "on-request"),
            ],
            false,
        ),
        // Core's OS sandbox is the boundary; the inner sandbox_mode that works nested is the spike.
        (Harness::Codex, L3) => mk(L3, &[], &[], &[("approval_policy", "never")], false),
        (Harness::ClaudeAgent, L0) => mk(L0, &["--permission-mode", "plan"], &[], &[], false),
        (Harness::ClaudeAgent, L1) => mk(L1, &["--permission-mode", "default"], &[], &[], false),
        (Harness::ClaudeAgent, L2) => {
            mk(L2, &["--permission-mode", "acceptEdits"], &[], &[], false)
        }
        (Harness::ClaudeAgent, L3) => mk(
            L3,
            &["--permission-mode", "bypassPermissions"],
            &[],
            &[],
            false,
        ),
        (Harness::GeminiCli, L0) => mk(
            L0,
            &[
                "--approval-mode",
                "default",
                "--exclude-tools",
                "write_file,replace,run_shell_command",
            ],
            &[],
            &[],
            false,
        ),
        (Harness::GeminiCli, L1) => mk(L1, &["--approval-mode", "default"], &[], &[], false),
        (Harness::GeminiCli, L2) => mk(L2, &["--approval-mode", "auto_edit"], &[], &[], false),
        (Harness::GeminiCli, L3) => mk(L3, &["--approval-mode", "yolo"], &[], &[], false),
        (Harness::Goose, L0) => mk(L0, &[], &[("GOOSE_MODE", "chat")], &[], false),
        (Harness::Goose, L1) => mk(L1, &[], &[("GOOSE_MODE", "approve")], &[], false),
        (Harness::Goose, L2) => mk(L2, &[], &[("GOOSE_MODE", "smart_approve")], &[], false),
        (Harness::Goose, L3) => mk(L3, &[], &[("GOOSE_MODE", "auto")], &[], false),
        _ => return None,
    };
    Some(c)
}

/// The cells verified against a pinned harness version (for the WP08 fixture and the report).
pub fn verified_cells() -> Vec<(Harness, HicLevel)> {
    let release = [
        Harness::Hermes,
        Harness::Codex,
        Harness::ClaudeAgent,
        Harness::GeminiCli,
        Harness::Goose,
    ];
    let levels = [
        HicLevel::Observe,
        HicLevel::ApproveEach,
        HicLevel::Envelope,
        HicLevel::Sandboxed,
    ];
    let mut out = Vec::new();
    for h in &release {
        for l in levels {
            if cell(h, l).is_some_and(|c| c.verified) {
                out.push((h.clone(), l));
            }
        }
    }
    out
}

/// How to launch `harness` for a session at `level`. `in_sandbox` is the session's launch record
/// (`LaunchRecord::in_sandbox`), never the agent's word. Refuses a quarantined session and a
/// harness outside the table.
pub fn launch_policy(
    harness: &Harness,
    level: HicLevel,
    in_sandbox: bool,
) -> Result<HarnessLaunchPolicy, String> {
    if level == HicLevel::Quarantined {
        return Err("refused: a quarantined session is not launched".into());
    }
    let wanted = cell(harness, level);
    let usable = wanted.as_ref().is_some_and(|c| {
        (c.verified || level == HicLevel::Observe) && (!c.needs_sandbox || in_sandbox)
    });
    if let (true, Some(c)) = (usable, wanted) {
        return Ok(c.policy);
    }
    // HIC-1: the harness's own HIC-1 cell. A harness outside the table has none: with no flags
    // it would run in its own default mode, which may act without asking (and would widen HIC-0),
    // so it is not launched at all.
    cell(harness, HicLevel::ApproveEach)
        .map(|c| c.policy)
        .ok_or_else(|| {
            format!("refused: {harness:?} is not in the 0.6.0 harness table, so Core does not launch it")
        })
}
