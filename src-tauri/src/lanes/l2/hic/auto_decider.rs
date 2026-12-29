//! L2-WP07 core part 1: a command Hermes holds, through the HIC engine (`lanes/L2_HIC_SANDBOX_DEPLOY.md`
//! WP07).
//!
//! Data source (Rule 7): one item of the sidecar's `GET /sessions/:id/shell/pending`
//! (`hermes_shell.rs` `shell_pending`: the exact argv, the canonical folder, the timeout and the
//! OS sandbox summary the runtime reports), and the engine ([`HicEngine::decide`], which reads the
//! session's level and envelope and writes the record of an allow before returning it).
//!
//! The sidecar keeps holding every `shell_run` call until a decision arrives (its invariant at
//! `hermes_shell.rs:3-9` stays). [`decide_pending`] turns one held command into what core does
//! with it:
//! - [`AutoDecision::Allow`]: the engine allowed it (inside the session's envelope at HIC-2, or in
//!   the enforced sandbox and the session worktree at HIC-3) and its record is written; the caller
//!   answers `shell_decide(allow = true)` with exactly this argv and folder, the ones the sidecar
//!   holds (it refuses any other).
//! - [`AutoDecision::Ask`]: the member decides on the approval card, as today.
//! - [`AutoDecision::Decline`]: the engine refuses outright (a quarantined or observe-only
//!   session); the caller answers `shell_decide(allow = false)`.
//! - [`AutoDecision::Leave`]: the item is not a well-formed `shell_run` hold, or the engine could
//!   not write its record; it is left for the card and never auto-allowed.
//!
//! The sandbox counts only when the runtime's summary says `enforced: true` (a JSON boolean); a
//! missing or other value is no sandbox, so HIC-3 asks. Taint comes from the caller (the session's
//! own record of untrusted content, never from the agent). HIC-1 never auto-decides: the engine
//! asks for every effect at HIC-1. Taint at HIC-3 (owner Q-2, recommended answer): a command in
//! the enforced sandbox and the worktree still runs without a card; outside them it asks.
//!
//! Scope: the request's path is the folder the command runs in. Its arguments may name other
//! paths; at HIC-2 the envelope's scope roots bound the folder, not what the program reads or
//! writes from there, so the runtime's OS sandbox (L2-WP09) is what bounds the reach. The record
//! names the program, the argument count and the folder, never the arguments.
//!
//! Status: implemented and unit-tested; wired for Hermes by part 2 ([`super::shell_auto`],
//! `hic_shell_auto_decide`, keyed by the session the command is held in, behind the rollback flag
//! `CITRATE_HIC_AUTO_DECIDE`; off = every command a card). Nothing here runs a command, signs or
//! holds a key.
#![cfg_attr(not(test), allow(dead_code))]

use std::path::{Path, PathBuf};

use super::action::{
    is_clean_absolute, ActionClass, ActionCost, ActionRequest, ActionScope, Harness,
};
use super::engine::{AllowBasis, Decision, DenyCode, HicEngine};
use crate::hermes::shell::{valid_approval_id, MAX_ARGS, MAX_ARG_CHARS, MAX_CWD_CHARS};

/// The session the held command belongs to, as core knows it.
pub struct Caller<'a> {
    pub session_id: &'a str,
    pub agent_id: &'a str,
    pub harness: Harness,
    /// The session's context holds untrusted content (HGW-1), from core's own record.
    pub tainted: bool,
}

/// What core does with one held command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoDecision {
    Allow {
        id: String,
        argv: Vec<String>,
        cwd: String,
        record_id: String,
        basis: AllowBasis,
    },
    Ask {
        id: String,
        approval_id: String,
        reason: String,
    },
    Decline {
        id: String,
        argv: Vec<String>,
        cwd: String,
        reason: String,
    },
    Leave {
        reason: String,
    },
}

/// The summary label of a held command Core read as a build, a test or local git.
pub const BUILD_TEST_GIT_LABEL: &str = "shell_run (build, test or local git)";

/// Whether `argv` (run without a shell) is a build, a test or a local git command: the rule of a
/// "builds, tests and local git" runtime profile (0.6.3 AI-7). Conservative: anything not named
/// here (a shell, an interpreter, a script, a network git verb, an install) is not.
pub fn build_test_or_local_git(argv: &[String]) -> bool {
    let Some(first) = argv.first() else {
        return false;
    };
    let prog = first
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let words: Vec<String> = argv[1..]
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(|a| a.to_ascii_lowercase())
        .collect();
    let sub = |n: usize| words.get(n).map(String::as_str);
    match prog.as_str() {
        "cargo" => matches!(
            sub(0),
            Some(
                "build"
                    | "b"
                    | "test"
                    | "t"
                    | "check"
                    | "c"
                    | "clippy"
                    | "fmt"
                    | "nextest"
                    | "bench"
                    | "doc"
            )
        ),
        "npm" | "pnpm" | "yarn" | "bun" => match sub(0) {
            Some("test" | "t") => true,
            Some("run") => matches!(
                sub(1),
                Some("build" | "test" | "lint" | "typecheck" | "check" | "format")
            ),
            _ => false,
        },
        "go" => matches!(sub(0), Some("build" | "test" | "vet")),
        "forge" => matches!(sub(0), Some("build" | "test" | "fmt")),
        "make" | "ninja" | "pytest" | "tsc" | "vitest" | "jest" => true,
        "git" => {
            matches!(
                sub(0),
                Some(
                    "status"
                        | "diff"
                        | "log"
                        | "show"
                        | "add"
                        | "commit"
                        | "branch"
                        | "checkout"
                        | "switch"
                        | "restore"
                        | "stash"
                        | "mv"
                        | "rm"
                        | "init"
                        | "blame"
                        | "grep"
                )
            ) && !words.iter().any(|w| {
                matches!(
                    w.as_str(),
                    "push" | "fetch" | "pull" | "clone" | "remote" | "submodule"
                )
            })
        }
        _ => false,
    }
}

struct Held {
    id: String,
    argv: Vec<String>,
    cwd: String,
    timeout_ms: u64,
    enforced: bool,
}

fn parse(item: &serde_json::Value) -> Result<Held, String> {
    if item.get("tool").and_then(|t| t.as_str()) != Some("shell_run") {
        return Err("not a shell_run hold".into());
    }
    let id = item
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or("the hold has no id")?
        .to_string();
    valid_approval_id(&id)?;
    let argv: Vec<String> = item
        .get("argv")
        .and_then(|v| v.as_array())
        .ok_or("the hold has no argv list")?
        .iter()
        .map(|a| {
            a.as_str()
                .map(str::to_string)
                .ok_or("an argument is not text")
        })
        .collect::<Result<_, _>>()?;
    if argv.is_empty() || argv[0].is_empty() || argv.len() > MAX_ARGS {
        return Err("the command has no program or too many arguments".into());
    }
    if argv
        .iter()
        .any(|a| a.contains('\0') || a.chars().count() > MAX_ARG_CHARS)
    {
        return Err("an argument is too long or holds a NUL byte".into());
    }
    let cwd = item
        .get("cwd")
        .and_then(|v| v.as_str())
        .ok_or("the hold has no folder")?
        .to_string();
    if cwd.contains('\0')
        || cwd.chars().count() > MAX_CWD_CHARS
        || !is_clean_absolute(Path::new(&cwd))
    {
        return Err("the folder is not a clean absolute path".into());
    }
    let timeout_ms = item
        .get("timeoutSecs")
        .and_then(|v| v.as_u64())
        .ok_or("the hold has no timeout")?
        .saturating_mul(1000);
    let enforced = item
        .get("sandbox")
        .and_then(|s| s.get("enforced"))
        .and_then(|e| e.as_bool())
        == Some(true);
    Ok(Held {
        id,
        argv,
        cwd,
        timeout_ms,
        enforced,
    })
}

/// One held `shell_run` command through the engine. An allow is returned only once the engine
/// wrote its record; it carries the argv and folder exactly as held.
pub fn decide_pending(
    engine: &HicEngine,
    caller: &Caller<'_>,
    item: &serde_json::Value,
    now_ms: u64,
) -> AutoDecision {
    let held = match parse(item) {
        Ok(h) => h,
        Err(reason) => return AutoDecision::Leave { reason },
    };
    // The record names the program, the argument count and the folder, never the arguments:
    // an argument may carry a secret, and records leave the app (outbox export to Hermes).
    let program = held.argv[0].rsplit(['/', '\\']).next().unwrap_or_default();
    // The label is Core's reading of the whole argv (0.6.3 AI-7): Full autonomy runs a Hermes
    // command its profile limits to builds, tests and local git only under this label.
    let label = if build_test_or_local_git(&held.argv) {
        BUILD_TEST_GIT_LABEL
    } else {
        "shell_run"
    };
    let summary: String = format!(
        "{label}: {program} with {} arguments (in {})",
        held.argv.len() - 1,
        held.cwd
    )
    .chars()
    .take(300)
    .collect();
    let mut req = ActionRequest {
        session_id: caller.session_id.to_string(),
        agent_id: caller.agent_id.to_string(),
        harness: caller.harness.clone(),
        class: ActionClass::ShellExec,
        scope: ActionScope {
            path: Some(PathBuf::from(&held.cwd)),
            host: None,
            chain_id: None,
            tool: Some("shell_run".into()),
        },
        // The timeout bounds the wall time an envelope is charged (the conservative direction).
        cost: ActionCost {
            micro_usd: 0,
            wei: 0,
            ops: 1,
            wall_ms: held.timeout_ms,
        },
        tainted: caller.tainted,
        in_sandbox: held.enforced,
        command_checked: false,
        summary,
    };
    // 0.6.4 (owner A1): Core reads the whole command. One that does something that always asks
    // (a push, an upload, an install, `sudo`, screen control, keys, signing) is judged as that
    // first, and only an allow there lets the command itself be judged. An ordinary one is marked
    // checked when every file it writes is inside the session's envelope; only then may the
    // safe-commands rule run it outside Core's sandbox.
    let reading = super::command_check::read_argv(&held.argv, Path::new(&held.cwd));
    if let super::command_check::CommandReading::Asks(c) = &reading {
        let mut first = req.clone();
        first.class = *c;
        match engine.decide(&first, now_ms) {
            Decision::Allow { .. } => {}
            Decision::Ask {
                approval_id,
                reason,
                ..
            } => {
                return AutoDecision::Ask {
                    id: held.id,
                    approval_id,
                    reason,
                }
            }
            Decision::Deny {
                code: DenyCode::RecordFailed,
                reason,
            } => return AutoDecision::Leave { reason },
            Decision::Deny { reason, .. } => {
                return AutoDecision::Decline {
                    id: held.id,
                    argv: held.argv,
                    cwd: held.cwd,
                    reason,
                }
            }
        }
    }
    req.command_checked = super::command_check::checked(engine, &req, &reading, now_ms);
    match engine.decide(&req, now_ms) {
        Decision::Allow {
            record_id, basis, ..
        } => AutoDecision::Allow {
            id: held.id,
            argv: held.argv,
            cwd: held.cwd,
            record_id,
            basis,
        },
        Decision::Ask {
            approval_id,
            reason,
            ..
        } => AutoDecision::Ask {
            id: held.id,
            approval_id,
            reason,
        },
        // A record core could not write is core's failure, not the member's refusal: the card.
        Decision::Deny {
            code: DenyCode::RecordFailed,
            reason,
        } => AutoDecision::Leave { reason },
        Decision::Deny { reason, .. } => AutoDecision::Decline {
            id: held.id,
            argv: held.argv,
            cwd: held.cwd,
            reason,
        },
    }
}
