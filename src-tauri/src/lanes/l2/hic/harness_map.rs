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
//! as the planset lists them. Hermes at HIC-1 (today's launch, no flags) is marked verified, and
//! (0.6.4, owner B1) Codex at HIC-2 after its acceptance run; the rest wait for the WP08 spike.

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
    /// ACP-061: the ACP session mode Core sets with `session/set_mode` right after `session/new`
    /// (Codex only: codex-acp starts every session in its own `agent` mode, "only ask for actions
    /// detected as potentially unsafe", which overrides `approval_policy`). Always one of
    /// [`acp_modes_allowed`]; `None` for a harness Core does not set a mode for.
    pub acp_mode: Option<String>,
    /// 0.6.3 (AUTONOMY-IMPL AI-1): goose's `permission.yaml` (its `user` map), rewritten by Core at
    /// every launch so no tool is pre-allowed by goose itself: goose asks and Core's engine
    /// decides. `None` for every other harness.
    pub goose_permissions: Option<GoosePermissions>,
}

/// goose 1.63.0 `PermissionConfig` for the `user` key of `permission.yaml`
/// (`goose/src/config/permission.rs`): tool names as `<extension>__<tool>`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct GoosePermissions {
    pub always_allow: Vec<String>,
    pub ask_before: Vec<String>,
    pub never_allow: Vec<String>,
}

/// The goose developer extension's tools that change files or run commands
/// (`platform_extensions/developer/mod.rs` in goose 1.63.0).
pub const GOOSE_EFFECT_TOOLS: [&str; 3] =
    ["developer__write", "developer__edit", "developer__shell"];

impl GoosePermissions {
    /// The file's text. Only names from [`GOOSE_EFFECT_TOOLS`]-shaped ids (`[a-z0-9_]`) are
    /// written, so the YAML needs no quoting.
    pub fn to_yaml(&self) -> Result<String, String> {
        let list = |v: &[String]| -> Result<String, String> {
            if let Some(bad) = v.iter().find(|t| {
                t.is_empty()
                    || !t
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            }) {
                return Err(format!("{bad:?} is not a goose tool name Core writes"));
            }
            Ok(format!("[{}]", v.join(", ")))
        };
        Ok(format!(
            "# Written by Citrate Core at every launch. goose asks; Core decides.\nuser:\n  always_allow: {}\n  ask_before: {}\n  never_allow: {}\n",
            list(&self.always_allow)?,
            list(&self.ask_before)?,
            list(&self.never_allow)?
        ))
    }
}

/// ACP-061: the ACP session modes Core may set for `harness`. codex-acp 2.14.1 offers read-only,
/// workspace-write, agent ("Auto review") and agent-full-access; only the first two are ever used.
pub fn acp_modes_allowed(harness: &Harness) -> &'static [&'static str] {
    match harness {
        Harness::Codex => &["read-only", "workspace-write"],
        _ => &[],
    }
}

/// Refuses an ACP session mode outside [`acp_modes_allowed`] for `harness`.
pub fn check_acp_mode(harness: &Harness, mode: Option<&str>) -> Result<(), String> {
    match mode {
        None => Ok(()),
        Some(m) if acp_modes_allowed(harness).contains(&m) => Ok(()),
        Some(m) => Err(format!(
            "refused: {harness:?} may not run in the ACP session mode {m:?}"
        )),
    }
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
            acp_mode: None,
            goose_permissions: None,
        },
        needs_sandbox: level == HicLevel::Sandboxed,
        verified,
    }
}

/// A Codex cell: `approval_policy = on-request`, the sandbox and the ACP session mode from the
/// level (`mode` is both). 0.6.3 (AI-1): `approvals_reviewer = "user"`, so an escalation reaches
/// Core (Codex 0.177.3 defaults eligible sessions to `auto_review`, an AI reviewer), and
/// `INITIAL_AGENT_MODE` names the same mode, so codex-acp 2.14.1 never starts a session in its own
/// `agent` mode before Core's `session/set_mode` lands (`AgentMode.getInitialAgentMode`).
fn codex(level: HicLevel, mode: &str) -> Cell {
    let mut c = mk(
        level,
        &[],
        &[(CODEX_INITIAL_MODE_ENV, mode)],
        &[
            ("sandbox_mode", mode),
            ("approval_policy", "on-request"),
            ("approvals_reviewer", "user"),
        ],
        false,
    );
    c.policy.acp_mode = Some(mode.to_string());
    c
}

/// codex-acp's variable for the mode a new session starts in.
pub const CODEX_INITIAL_MODE_ENV: &str = "INITIAL_AGENT_MODE";

/// A goose cell. Every level runs `GOOSE_MODE=approve` ("ask before every tool call"): `chat` is a
/// retired alias that goose 1.63.0 loads as `approve` (`goose_mode.rs`), `smart_approve` lets an
/// LLM classifier decide (not a member decision) and `auto` allows everything (owner D4: never a
/// harness's own full-access mode). What differs by level is Core's engine, and at HIC-0 the
/// permission file, which never allows write, edit or shell.
fn goose(level: HicLevel) -> Cell {
    let mut c = mk(level, &[], &[("GOOSE_MODE", "approve")], &[], false);
    let effects = GOOSE_EFFECT_TOOLS.iter().map(|t| t.to_string()).collect();
    c.policy.goose_permissions = Some(if level == HicLevel::Observe {
        GoosePermissions {
            never_allow: effects,
            ..GoosePermissions::default()
        }
    } else {
        GoosePermissions {
            ask_before: effects,
            ..GoosePermissions::default()
        }
    });
    c
}

/// The table cell for `harness` at `level`, if there is one (none for X, nor for a harness outside
/// the release set).
pub fn cell(harness: &Harness, level: HicLevel) -> Option<Cell> {
    use HicLevel::{ApproveEach as L1, Envelope as L2, Observe as L0, Sandboxed as L3};
    let c = match (harness, level) {
        // Hermes reads its level from the session policy document (L2-WP07), not from flags.
        (Harness::Hermes, L1) => mk(L1, &[], &[], &[], true),
        (Harness::Hermes, l @ (L0 | L2 | L3)) => mk(l, &[], &[], &[], false),
        // ACP-061 (live check on the pinned Codex 0.177.3 / codex-acp 2.14.1, 2026-12-12): Codex
        // accepts only on-request and never (untrusted is refused at start-up), and codex-acp's own
        // session mode overrides approval_policy, so each cell also names the mode Core sets. A
        // read-only mode blocks the write and the escalation asks (session/request_permission).
        (Harness::Codex, L0) => codex(L0, "read-only"),
        (Harness::Codex, L1) => codex(L1, "read-only"),
        // 0.6.4 (owner B1, 2026-12-18; ADR-2026-12-19-agent-runs-ordinary-commands): verified by
        // one acceptance run of the pinned Codex 0.177.3 / codex-acp 2.14.1 through Core's ACP
        // host on build host 2, 2026-12-19 (evidence sha256 85aac656...): the mode is set and
        // kept, a write inside the session folder runs without a request, and a write outside it
        // or a network call is blocked unless Codex asks, and each such ask reaches Core.
        (Harness::Codex, L2) => {
            let mut c = codex(L2, "workspace-write");
            c.verified = true;
            c.policy.verified = true;
            c
        }
        // Core's OS sandbox is the boundary; the inner sandbox_mode that works nested is the spike.
        (Harness::Codex, L3) => codex(L3, "workspace-write"),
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
        (Harness::Goose, l @ (L0 | L1 | L2 | L3)) => goose(l),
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
        check_acp_mode(harness, c.policy.acp_mode.as_deref())?;
        return Ok(c.policy);
    }
    // HIC-1: the harness's own HIC-1 cell. A harness outside the table has none: with no flags
    // it would run in its own default mode, which may act without asking (and would widen HIC-0),
    // so it is not launched at all.
    let fallback = cell(harness, HicLevel::ApproveEach).map(|c| c.policy);
    if let Some(p) = &fallback {
        check_acp_mode(harness, p.acp_mode.as_deref())?;
    }
    fallback.ok_or_else(|| {
        format!(
            "refused: {harness:?} is not in the 0.6.0 harness table, so Core does not launch it"
        )
    })
}
