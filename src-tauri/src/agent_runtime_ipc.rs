//! L1-WP03c (v060) — the ACP host inside Core: one [`AcpHost`] for the app, the live sessions, and
//! the launch of a pinned agent in its own home with at most one route. Planset v060
//! `lanes/L1_AGENT_RUNTIME.md` WP03 (session manager in the app) and WP14 step 2 (the route written
//! into the agent's own config inside its home).
//!
//! Data sources (Rule 7): `release/agents.lock.json` (launch rows and the pinned Node runtime),
//! the install folder `<app data>/agent-installs/` (`citrate_acp_host::install`), the agent's home under
//! `<app data>/agents/<id>/home` (`agent_auth::AgentHomes`), the in-process model proxy (route
//! tokens, `agent_auth::mint_agent_route`), the agent process's own ACP stdio, and (L1-WP04) the
//! member's workspace repository, where each session gets its own git worktree
//! (`citrate_acp_host::worktree`), and (L1-WP16a) the Core MCP gateway, the one MCP server of
//! every session, with a bearer of its own revoked on every way the session closes
//! (`lanes::l1::gateway_sessions`).
//!
//! Reached from the `agent_session_*` commands (`lanes::l1::acp_chat`, L1-WP09) for the agents
//! Core ships in its own bundle (Hermes, goose, Codex), and from sign-out and removal, which stop
//! an agent's sessions. The install-folder launch (`Installed::Native`, `Installed::FromLock`) has
//! no caller outside its tests until the component updater installs a signed agent (L1-WP13),
//! hence the dead-code allowance below (the same one `agent_auth.rs` carries for the same reason).
#![cfg_attr(not(test), allow(dead_code))]

use crate::hermes::agent_auth::{self, AgentHomes, AgentId, ROUTE_TOKEN_ENV};
use crate::lanes::l1::gateway_sessions;
use crate::model_proxy::ProxyGrant;
use citrate_acp_host::install::{node_preload_sha256, InstallLayout, NODE_PRELOAD_PATH};
use citrate_acp_host::registry::{
    host_platform, locked_launch, locked_runtime, AgentSpec, PinnedFile, RuntimePin,
};
use citrate_acp_host::worktree::{new_worktree_id, Closed, Found, WorkDir, WorktreeManager};
use citrate_acp_host::{AcpHost, HostConfig, Session, SessionStart, StartFailure};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Condvar, LazyLock, Mutex, OnceLock};
use std::time::Duration;

/// The reviewed agents lock, compiled in (the same file `agent_auth::locked_agent` reads).
pub const AGENTS_LOCK_JSON: &str = include_str!("../../release/agents.lock.json");

/// The command Claude Code runs to read its key: it prints the route token from the environment,
/// so the token sits in one variable and in no file.
pub const PRINTENV: &str = "/usr/bin/printenv";

/// What the installer (WP13) reports for an agent in `<app data>/agent-installs/agents/<id>/<version>/`;
/// the pins are checked again at spawn, and what runs is never the caller's choice.
#[derive(Debug, Clone)]
pub enum Installed {
    /// A native agent: its binary there and the sha256 the installer recorded for it (the lock
    /// pins native agents' archives, not their binaries).
    Native { binary: PathBuf, sha256: [u8; 32] },
    /// A Node agent: its entry script path and sha256 come from the lock row's `entry`, and it
    /// runs on Core's pinned Node with Core's preload.
    FromLock,
    /// L1-WP09: an agent that ships inside Core's signed app bundle (lock `delivery: "bundled"`,
    /// today only Hermes, the `hermes` externalBin next to Core's own executable). Its trust root
    /// is the bundle signature, the same as the HTTP sidecar Core already runs from that file; the
    /// launch hashes the file when it is prepared and the host checks that hash again just before
    /// the spawn, so a file swapped in between is refused.
    Bundled { binary: PathBuf },
    /// ACP-061 (A61-2): a Node agent that ships inside Core's signed app bundle (lock
    /// `delivery: "bundled"`, runtime `node`): Core's bundled Node (`runtime`, an externalBin),
    /// Core's preload and the agent's entry script (bundle resources), and optionally one native
    /// tool the script drives, named to it by an environment variable (Codex: the `codex` CLI as
    /// `CODEX_PATH`). The entry and the preload are pinned (the lock's entry sha256, the
    /// compiled-in preload text); the runtime and the tool are hashed when the launch is prepared
    /// and checked again just before the spawn (their trust root is the bundle signature, which
    /// re-signs them on macOS, so their bytes differ from the upstream pins).
    BundledNode {
        runtime: PathBuf,
        preload: PathBuf,
        entry: PathBuf,
        tool: Option<(String, PathBuf)>,
    },
}

/// The variable naming the model Hermes's route is bound to (agent-runtime `acp_main::ROUTE_MODEL_ENV`).
pub const ROUTE_MODEL_ENV: &str = "CITRATE_ROUTE_MODEL";
/// The variable naming the file that holds Hermes's ACP system prompt (agent-runtime
/// `acp_main::PROMPT_FILE_ENV`); Core writes the file inside the agent's home.
pub const PROMPT_FILE_ENV: &str = "CITRATE_HERMES_ACP_PROMPT_FILE";
/// The largest system prompt Hermes reads over ACP (agent-runtime `acp_main::MAX_PROMPT_BYTES`).
pub const MAX_PROMPT_BYTES: usize = 64 * 1024;
/// Where the prompt file sits inside the agent's home.
const PROMPT_DIR: &str = ".citrate";
const PROMPT_FILE: &str = "acp-system-prompt.md";

/// ACP-061: the folder inside goose's home that `GOOSE_PATH_ROOT` names (its config, data and
/// state live under it), and the id of the provider Core writes there.
pub const GOOSE_ROOT_DIR: &str = ".goose";
pub const GOOSE_PROVIDER_ID: &str = "citrate";
/// goose 1.63.0's permission map inside its config folder (`config/permission.rs`).
pub const GOOSE_PERMISSION_FILE: &str = "permission.yaml";
/// The lock row's `delivery` for `id` (`bundled`, `signed_component`, ...).
pub fn lock_delivery(lock_json: &str, id: &str) -> Result<String, String> {
    let lock: Value =
        serde_json::from_str(lock_json).map_err(|e| format!("agents.lock.json: {e}"))?;
    lock["agents"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"].as_str() == Some(id)))
        .and_then(|r| r["delivery"].as_str())
        .map(String::from)
        .ok_or_else(|| format!("\"{id}\" has no delivery in agents.lock.json"))
}

/// The model route of one session: the proxy grant and the model it is bound to.
pub struct Route<'a> {
    pub grant: &'a ProxyGrant,
    pub model: &'a str,
}

/// Everything a session needs to start. Only [`prepare_launch`] makes one, so every launch has
/// passed the install-folder checks, and [`start_session`] runs them again just before the spawn.
#[derive(Debug)]
pub struct Launch {
    spec: AgentSpec,
    env: Vec<(String, String)>,
    /// The process's folder and the ACP `session/new` `cwd`: the agent's home from
    /// [`prepare_launch`], the session's worktree or workspace after [`place_launch`].
    cwd: PathBuf,
    confine: Confine,
    /// ACP-061 (A61-3b): the chat tools this session offers through the gateway (`chat__*`),
    /// registered under its lease before the agent starts.
    chat_tools: Option<Vec<crate::lanes::l1::chat_tools::ChatTool>>,

    /// ACP-061: the ACP session mode Core sets right after `session/new` (the HIC cell's,
    /// `harness_map::check_acp_mode`-checked; Codex only). The start is refused if it cannot be set.
    acp_mode: Option<String>,
    /// 0.6.4: one plain line for the member when the launch differs from their level's
    /// ([`CODEX_NO_SANDBOX_NOTICE`]).
    notice: Option<String>,
}

/// The install-folder check of one launch, kept so it runs again at start.
#[derive(Debug)]
struct Confine {
    layout: InstallLayout,
    agent_dir: PathBuf,
    runtime_dir: Option<PathBuf>,
    /// The agent's home (the launch folder is the launch's current `cwd`, read at each check).
    home: PathBuf,
    /// L1-WP09: the pinned file is Core's own bundled binary, not a file in the install folder.
    bundled: bool,
    /// ACP-061: bundled files the agent runs that the host's pin does not cover (Codex's `codex`
    /// CLI, which the Node adapter spawns): each must still be a regular file outside the home and
    /// the launch folder, with the sha256 it had when the launch was prepared.
    extra: Vec<PinnedFile>,
}

/// A bundled agent's binary must be an absolute path to a regular file (never a link) that is not
/// inside the agent's home or the folder the launch runs in.
fn check_bundled_binary(id: &str, binary: &Path, deny: &[(&str, &Path)]) -> Result<(), String> {
    if !binary.is_absolute() {
        return Err(format!(
            "{id}: the bundled binary {} is not an absolute path; not started",
            binary.display()
        ));
    }
    let meta = std::fs::symlink_metadata(binary)
        .map_err(|e| format!("{id}: the bundled binary {}: {e}", binary.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!(
            "{id}: the bundled binary {} is not a regular file; not started",
            binary.display()
        ));
    }
    for (what, dir) in deny {
        let inside = |d: &Path| binary.starts_with(d);
        let canon = dir.canonicalize().ok();
        if inside(dir) || canon.as_deref().is_some_and(inside) {
            return Err(format!(
                "{id}: the bundled binary {} is inside {what}; not started",
                binary.display()
            ));
        }
    }
    Ok(())
}

impl Launch {
    /// Refuses unless the pinned file is in the agent's own install folder and the runtime and
    /// its preload (if any) in the runtime folder, sealed, with no symlink, and outside the agent's
    /// home and the folder the launch runs in now (`cwd`, which a worktree may have replaced).
    fn check_confined(&self) -> Result<(), String> {
        let c = &self.confine;
        let deny = [
            ("the agent's home", c.home.as_path()),
            ("the launch folder", self.cwd.as_path()),
        ];
        if c.bundled {
            let id = &self.spec.id;
            if c.runtime_dir.is_some() {
                return Err(format!(
                    "{id}: a bundled agent runs nothing from the install folder; not started"
                ));
            }
            check_bundled_binary(id, &self.spec.pinned_file, &deny)?;
            if let Some(rt) = &self.spec.runtime {
                check_bundled_binary(id, &rt.path, &deny)?;
                match &rt.preload {
                    Some(p) => check_bundled_binary(id, &p.path, &deny)?,
                    None => return Err(format!("{id}: no Node preload; not started")),
                }
            }
            for p in &c.extra {
                check_bundled_binary(id, &p.path, &deny)?;
                let got = citrate_acp_host::registry::sha256_file(&p.path)
                    .map_err(|e| format!("{id}: cannot read {}: {e}", p.path.display()))?;
                if got != p.sha256 {
                    return Err(format!(
                        "{id}: {} changed after the launch was prepared; not started",
                        p.path.display()
                    ));
                }
            }
            return Ok(());
        }
        if !c.extra.is_empty() {
            return Err(format!(
                "{}: only a bundled launch carries extra bundled files; not started",
                self.spec.id
            ));
        }
        c.layout
            .check_launchable(&c.agent_dir, &self.spec.pinned_file, &deny)?;
        match (&c.runtime_dir, &self.spec.runtime) {
            (Some(dir), Some(rt)) => {
                c.layout.check_launchable(dir, &rt.path, &deny)?;
                match &rt.preload {
                    Some(p) => c.layout.check_launchable(dir, &p.path, &deny),
                    None => Err(format!("{}: no Node preload; not started", self.spec.id)),
                }
            }
            (None, None) => Ok(()),
            _ => Err(format!(
                "{}: the launch and its lock row disagree on the runtime; not started",
                self.spec.id
            )),
        }
    }
}

/// Refuses a `NODE_*` variable (any case) for a Node agent other than Core's own `NODE_OPTIONS`
/// (`ours`; `None` refuses every one): `NODE_OPTIONS`, `NODE_PATH` and the rest steer what the
/// pinned runtime loads.
fn check_node_env(id: &str, env: &[(String, String)], ours: Option<&str>) -> Result<(), String> {
    match env.iter().find(|(k, v)| {
        k.to_ascii_uppercase().starts_with("NODE_")
            && !(k == "NODE_OPTIONS" && Some(v.as_str()) == ours)
    }) {
        Some((k, _)) => Err(format!(
            "{id}: {k} would steer the pinned Node runtime; NODE_* variables are refused"
        )),
        None => Ok(()),
    }
}

/// The host configuration Core runs with: Core's vendor-key check on every outbound frame, prompt,
/// argument and env value; `CITRATE_ROUTE_TOKEN` as the one route variable (guarded by exact match
/// per session); every permission request decided by L2's HIC engine once L1's start-up hook has
/// installed it (L1-WP06), and denied before that.
pub fn host_config() -> HostConfig {
    HostConfig {
        client_name: "citrate-core".into(),
        client_version: env!("CARGO_PKG_VERSION").into(),
        scan: Arc::new(crate::telemetry::has_vendor_key_shape),
        policy: Arc::new(crate::lanes::l1::acp_permission::AppPolicy),
        tap: None,
        init_timeout: Duration::from_secs(90),
        cancel_grace: Duration::from_secs(5),
        route_env: Some(ROUTE_TOKEN_ENV.into()),
        kill_hold: None,
    }
}

/// The route written into the agent's own config inside its home (never the token itself), and the
/// extra variables that point the agent at the proxy.
/// Every config read and write goes through [`AgentHomes::read_in_home`] and
/// [`AgentHomes::write_in_home`], which open each folder relative to its parent's handle without
/// following a link, so an agent that swaps a folder for a link cannot redirect the write.
fn wire_route(
    homes: &AgentHomes,
    agent: &AgentId,
    route: &Route<'_>,
) -> Result<Vec<(String, String)>, String> {
    match agent.as_str() {
        "claude" => {
            let mut s: Value = homes
                .read_in_home(agent, &[".claude"], "settings.json")
                .map_err(|e| e.to_string())?
                .and_then(|t| serde_json::from_str(&t).ok())
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            // The agent may have written its own `env` block (for example ANTHROPIC_BASE_URL) that
            // would send the route token elsewhere; Core's launch environment decides that.
            if let Some(m) = s.as_object_mut() {
                m.remove("env");
            }
            s["apiKeyHelper"] = json!(format!("{PRINTENV} {ROUTE_TOKEN_ENV}"));
            let text = serde_json::to_string_pretty(&s).map_err(|e| e.to_string())?;
            homes
                .write_in_home(agent, &[".claude"], "settings.json", text.as_bytes())
                .map_err(|e| e.to_string())?;
            let base = route.grant.base_url.trim_end_matches("/v1").to_string();
            let mut env = vec![("ANTHROPIC_BASE_URL".to_string(), base)];
            for k in [
                "ANTHROPIC_MODEL",
                "ANTHROPIC_SMALL_FAST_MODEL",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL",
            ] {
                env.push((k.to_string(), route.model.to_string()));
            }
            Ok(env)
        }
        // Codex's route is written into its config.toml together with its HIC policy
        // ([`codex_config`], every launch), so nothing is written here.
        "codex" => Ok(vec![]),
        // ACP-061 (A61-2): goose reaches its model through a declarative provider written into
        // its home (goose v1.63.0 `oi-kit-providers` DeclarativeProviderConfig: engine openai,
        // the key read from `api_key_env`, so the token stays in CITRATE_ROUTE_TOKEN only), with
        // its config root pinned to the home (`GOOSE_PATH_ROOT`) and the provider and model
        // chosen by name (`GOOSE_PROVIDER`, `GOOSE_MODEL`).
        "goose" => {
            let model = route.model.trim();
            if model.is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
                return Err("goose: the route's model is not a model id".into());
            }
            let provider = json!({
                "name": GOOSE_PROVIDER_ID,
                "engine": "openai",
                "display_name": "Citrate Core",
                "description": "Written by Citrate Core: goose reaches its model through the Core proxy.",
                "api_key_env": ROUTE_TOKEN_ENV,
                "base_url": route.grant.base_url,
                "models": [{"name": model, "context_limit": null}],
                "headers": null,
                "timeout_seconds": null,
                "supports_streaming": true,
                "dynamic_models": false,
            });
            let text = serde_json::to_string_pretty(&provider).map_err(|e| e.to_string())?;
            homes
                .write_in_home(
                    agent,
                    &[GOOSE_ROOT_DIR, "config", "custom_providers"],
                    &format!("{GOOSE_PROVIDER_ID}.json"),
                    text.as_bytes(),
                )
                .map_err(|e| e.to_string())?;
            let root = homes.home(agent).join(GOOSE_ROOT_DIR);
            Ok(vec![
                ("GOOSE_PATH_ROOT".to_string(), root.display().to_string()),
                ("GOOSE_PROVIDER".to_string(), GOOSE_PROVIDER_ID.to_string()),
                ("GOOSE_MODEL".to_string(), model.to_string()),
            ])
        }
        // L1-WP09: Hermes reads its route from the launch environment only (agent-runtime
        // `acp_main::route_from`): the base URL and token come from `launch_env`, the model here.
        // Nothing is written into its home.
        "hermes" => {
            let model = route.model.trim();
            if model.is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
                return Err("hermes: the route's model is not a model id".into());
            }
            Ok(vec![(ROUTE_MODEL_ENV.to_string(), model.to_string())])
        }
        other => Err(format!(
            "{other} has no proxy wiring yet; it can use only its own sign-in"
        )),
    }
}

/// ACP-061 (REVIEWER-E on #1707): the HIC launch policy of the bundled external harnesses, from
/// L2's table (`harness_map::launch_policy`), for the member's level. Core has no enforced OS
/// sandbox on macOS or Linux yet (L2-WP09), so `in_sandbox` is false: no free-rein (HIC-3) cell, and
/// every unverified cell falls back to HIC-1 (HIC-0 keeps its own). Codex gets its cell's
/// `config.toml` keys ([`codex_config`]); goose its `GOOSE_MODE`, set after the lock row's env so no
/// lock edit or inherited variable can weaken it. Other agents keep their launch: their cells are
/// CLI flags not yet checked against their ACP adapters, and none is launchable in this build.
/// Hermes's ACP launch is its HIC-1 cell (no flags). `None` for an agent without one.
pub fn harness_policy(
    id: &str,
    level: crate::lanes::l2::hic::level::HicLevel,
) -> Result<Option<crate::lanes::l2::hic::harness_map::HarnessLaunchPolicy>, String> {
    Ok(harness_policy_on(id, level, codex_sandbox_usable())?.0)
}

/// 0.6.4 (lead decision (a)): the line a member sees when Codex starts read-only because this
/// computer's Linux does not let it start its own sandbox.
pub const CODEX_NO_SANDBOX_NOTICE: &str = "Codex starts read-only on this computer: Linux here does not let it start its own sandbox, so each change it wants to make comes to Core first.";

/// [`harness_policy`] given whether Codex can start its own sandbox here (`codex_sandbox`), and
/// the line to show when that changed the launch. Codex's workspace-write cell (HIC-2) relies on
/// Codex's own sandbox to keep its writes in the session folder and its commands off the network;
/// without it, Codex starts in its HIC-1 cell, read-only, so each change it makes asks.
pub fn harness_policy_on(
    id: &str,
    level: crate::lanes::l2::hic::level::HicLevel,
    codex_sandbox: bool,
) -> Result<
    (
        Option<crate::lanes::l2::hic::harness_map::HarnessLaunchPolicy>,
        Option<&'static str>,
    ),
    String,
> {
    if !matches!(id, "codex" | "goose") {
        return Ok((None, None));
    }
    let harness = crate::lanes::l1::acp_permission::harness_of(id);
    let mut p = crate::lanes::l2::hic::harness_map::launch_policy(&harness, level, false)?;
    let mut notice = None;
    if id == "codex" && !codex_sandbox && p.acp_mode.as_deref() == Some("workspace-write") {
        p = crate::lanes::l2::hic::harness_map::launch_policy(
            &harness,
            crate::lanes::l2::hic::level::HicLevel::ApproveEach,
            false,
        )?;
        notice = Some(CODEX_NO_SANDBOX_NOTICE);
    }
    // 0.6.3 (AI-1): Codex's only variable is codex-acp's starting mode, and it must be the mode
    // Core sets; goose's only file is its permission map.
    use crate::lanes::l2::hic::harness_map::CODEX_INITIAL_MODE_ENV;
    let supported = match id {
        "codex" => {
            p.args.is_empty()
                && p.goose_permissions.is_none()
                && p.env.iter().all(|(k, v)| {
                    k == CODEX_INITIAL_MODE_ENV && p.acp_mode.as_deref() == Some(v.as_str())
                })
        }
        _ => p.args.is_empty() && p.config_overrides.is_empty(),
    };
    if !supported {
        return Err(format!(
            "{id}: Core cannot apply this HIC launch policy ({p:?}); not started"
        ));
    }
    Ok((Some(p), notice))
}

/// Whether the Linux settings read say unprivileged user namespaces are restricted
/// (`/proc/sys/kernel/apparmor_restrict_unprivileged_userns`,
/// `/proc/sys/kernel/unprivileged_userns_clone`, `/proc/sys/user/max_user_namespaces`). Codex's
/// Linux sandbox (bubblewrap) needs them for an ordinary user.
pub fn userns_restricted(apparmor: Option<&str>, clone: Option<&str>, max: Option<&str>) -> bool {
    apparmor.map(str::trim) == Some("1")
        || clone.map(str::trim) == Some("0")
        || max.map(str::trim) == Some("0")
}

/// Whether Codex can start its own sandbox on this computer. Not Linux: yes (macOS Seatbelt).
/// Linux: yes when the user namespace settings do not restrict it; when they do, only if a probe
/// of the system's bubblewrap (what Codex 0.177.3 uses) succeeds. Read once per run of Core.
/// Data source (Rule 7): the kernel settings above and the probe's exit status.
#[cfg(not(test))]
fn codex_sandbox_usable() -> bool {
    static USABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *USABLE.get_or_init(probe_codex_sandbox)
}

#[cfg(test)]
thread_local! {
    static CODEX_SANDBOX_FOR_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Tests: what [`codex_sandbox_usable`] answers on this thread (yes unless set).
#[cfg(test)]
fn codex_sandbox_usable() -> bool {
    CODEX_SANDBOX_FOR_TEST.with(|c| c.get())
}

/// Tests: run `f` with [`codex_sandbox_usable`] answering `usable` on this thread.
#[cfg(test)]
pub(crate) fn with_codex_sandbox<T>(usable: bool, f: impl FnOnce() -> T) -> T {
    let before = CODEX_SANDBOX_FOR_TEST.with(|c| c.replace(usable));
    let out = f();
    CODEX_SANDBOX_FOR_TEST.with(|c| c.set(before));
    out
}

#[cfg(all(target_os = "linux", not(test)))]
fn probe_codex_sandbox() -> bool {
    let read = |p: &str| std::fs::read_to_string(p).ok();
    let restricted = userns_restricted(
        read("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").as_deref(),
        read("/proc/sys/kernel/unprivileged_userns_clone").as_deref(),
        read("/proc/sys/user/max_user_namespaces").as_deref(),
    );
    if !restricted {
        return true;
    }
    let Some(bwrap) = ["/usr/bin/bwrap", "/bin/bwrap", "/usr/local/bin/bwrap"]
        .into_iter()
        .map(std::path::Path::new)
        .find(|p| p.is_file())
    else {
        return false;
    };
    let child = std::process::Command::new(bwrap)
        .args([
            "--unshare-user",
            "--unshare-net",
            "--ro-bind",
            "/",
            "/",
            "true",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if std::time::Instant::now() < end => {
                std::thread::sleep(std::time::Duration::from_millis(25))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(all(not(target_os = "linux"), not(test)))]
fn probe_codex_sandbox() -> bool {
    true
}

/// Codex's `CODEX_HOME/config.toml`: its HIC policy keys (`approval_policy`, `sandbox_mode`), its
/// hosted web search tool off (Core's proxy carries function tools only and refuses a request
/// that holds a hosted one), its analytics off (VET-AGT-2026-12-12-codex), its plugins feature off
/// (0.6.4: `[features] plugins = false` stops Codex 0.177.3 cloning its curated plugins repository
/// into `CODEX_HOME/.tmp/plugins` at start-up; checked on build host 2), and, with a route, the
/// Core proxy as its model provider (the route token named by `env_key`, never written).
///
/// 0.6.3 (HERMES-CODEX): with a route on Core's local model, `context_window` is the running
/// llama-server's `--ctx-size` (`serve::ServeState::ctx_size`), written as Codex's
/// `model_context_window` (a top-level `ConfigToml` key in codex-rs 0.177.3,
/// `config/src/config_toml.rs`; applied by `models-manager` `with_config_overrides`), so Codex
/// plans and compacts for the window the server really has instead of its 272k fallback. Codex
/// 0.177.3 has no max-output key, and this key does not change its "Model metadata ... not found"
/// warning (that one depends only on the slug being in Codex's own catalog).
fn codex_config(
    route: Option<&Route<'_>>,
    policy: &crate::lanes::l2::hic::harness_map::HarnessLaunchPolicy,
    context_window: Option<u32>,
) -> String {
    let mut out = String::from(
        "# Written by Citrate Core at every launch: Codex's HIC policy and its model route.\n",
    );
    if let Some(r) = route {
        out.push_str(&format!(
            "model = {}\nmodel_provider = \"citrate\"\n",
            toml_str(r.model)
        ));
        if let Some(n) = context_window.filter(|n| *n > 0) {
            out.push_str(&format!("model_context_window = {n}\n"));
        }
    }
    for (k, v) in &policy.config_overrides {
        out.push_str(&format!("{k} = {}\n", toml_str(v)));
    }
    out.push_str("web_search = \"disabled\"\n");
    out.push_str("\n[analytics]\nenabled = false\n");
    out.push_str("\n[features]\nplugins = false\n");
    if let Some(r) = route {
        out.push_str(&format!(
            "\n[model_providers.citrate]\nname = \"Citrate Core\"\nbase_url = {}\nenv_key = \"{ROUTE_TOKEN_ENV}\"\nwire_api = \"responses\"\n",
            toml_str(&r.grant.base_url)
        ));
    }
    out
}

/// The model wire each routed agent speaks, and the proxy path it calls.
fn route_path(id: &str) -> Option<&'static str> {
    match id {
        "claude" => Some("/v1/messages"),
        "codex" => Some("/v1/responses"),
        // L1-WP09: Hermes speaks Chat Completions (lock `wire: "chat"`); so does goose's
        // openai engine (ACP-061).
        "hermes" | "goose" => Some("/v1/chat/completions"),
        _ => None,
    }
}

/// The paths the in-process proxy serves (`model_proxy_http::serve_one`): Chat Completions,
/// Responses (L1-WP10) and Messages (L1-WP12).
const PROXY_SERVES: &[&str] = &[
    crate::model_proxy_http::CHAT_PATH,
    crate::model_proxy_http::RESPONSES_PATH,
    crate::model_proxy_http::MESSAGES_PATH,
];

/// The paths a local model route serves (`lanes::l1::local_forward`): Chat Completions, and
/// Responses answered from the local server's chat wire. Not Messages.
const LOCAL_ROUTE_SERVES: &[&str] = &[
    crate::model_proxy_http::CHAT_PATH,
    crate::model_proxy_http::RESPONSES_PATH,
];

/// Refuses a routed launch whose agent would call a proxy path Core does not serve yet, rather
/// than start an agent whose every model call fails. L6's sign-in records (`lanes/l6/agent_signin`)
/// ask the same question before they report a proxy-key sign-in as usable.
pub(crate) fn check_route_served(id: &str) -> Result<(), String> {
    match route_path(id) {
        Some(p) if PROXY_SERVES.contains(&p) => Ok(()),
        Some(p) => Err(format!(
            "{id} reaches its model at {p}, which the Core proxy does not serve yet; it can use only its own sign-in"
        )),
        None => Err(format!(
            "{id} has no proxy wiring yet; it can use only its own sign-in"
        )),
    }
}

/// [`check_route_served`] for a session on the local model: refuses an agent whose wire a local
/// model route does not serve, before a route is minted or an agent started.
pub(crate) fn check_local_route_served(id: &str) -> Result<(), String> {
    match route_path(id) {
        Some(p) if LOCAL_ROUTE_SERVES.contains(&p) => Ok(()),
        Some(p) => Err(format!(
            "{id} reaches its model at {p}, which Core does not serve for the local model yet; it can use a cloud model or its own sign-in"
        )),
        None => Err(format!(
            "{id} has no proxy wiring yet; it can use only its own sign-in"
        )),
    }
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The launch of `id` from its lock row: its home-only environment (`AgentHomes::launch_env`), the
/// lock row's fixed variables, and, with a route, the route wired into the agent's own config.
pub fn prepare_launch(
    homes: &AgentHomes,
    id: &str,
    installed: &Installed,
    lock_json: &str,
    inherited: impl Iterator<Item = (String, String)>,
    route: Option<Route<'_>>,
) -> Result<Launch, String> {
    prepare_launch_at(
        homes,
        id,
        installed,
        lock_json,
        inherited,
        route,
        crate::lanes::l2::hic::level::HicLevel::ApproveEach,
    )
}

/// [`prepare_launch`] for a session at the member's HIC `level` (ACP-061): Codex and goose start
/// with that level's launch policy ([`harness_policy`]); a quarantined level is refused.
pub fn prepare_launch_at(
    homes: &AgentHomes,
    id: &str,
    installed: &Installed,
    lock_json: &str,
    inherited: impl Iterator<Item = (String, String)>,
    route: Option<Route<'_>>,
    level: crate::lanes::l2::hic::level::HicLevel,
) -> Result<Launch, String> {
    prepare_launch_tuned(
        homes, id, installed, lock_json, inherited, route, level, None,
    )
}

/// 0.6.3 (HERMES-CODEX): a read-only task never launches wider than HIC-1 (Codex's read-only
/// cell). Observe stays Observe and a quarantined level stays refused; only a wider level narrows.
pub fn read_only_level(
    level: crate::lanes::l2::hic::level::HicLevel,
) -> crate::lanes::l2::hic::level::HicLevel {
    use crate::lanes::l2::hic::level::HicLevel;
    match level {
        HicLevel::Envelope | HicLevel::Sandboxed => HicLevel::ApproveEach,
        other => other,
    }
}

/// [`prepare_launch_at`] with Codex's real context window on Core's local model
/// (`codex_context_window`, [`codex_config`]); `None` writes no window.
#[allow(clippy::too_many_arguments)]
pub fn prepare_launch_tuned(
    homes: &AgentHomes,
    id: &str,
    installed: &Installed,
    lock_json: &str,
    inherited: impl Iterator<Item = (String, String)>,
    route: Option<Route<'_>>,
    level: crate::lanes::l2::hic::level::HicLevel,
    codex_context_window: Option<u32>,
) -> Result<Launch, String> {
    if route.is_some() {
        check_route_served(id)?;
    }
    prepare_launch_unchecked_at(
        homes,
        id,
        installed,
        lock_json,
        inherited,
        route,
        level,
        codex_context_window,
    )
}

/// [`prepare_launch`] without the served-path check: the wiring itself, for its tests and the
/// build-host live run against a proxy that serves the agent's path.
fn prepare_launch_unchecked(
    homes: &AgentHomes,
    id: &str,
    installed: &Installed,
    lock_json: &str,
    inherited: impl Iterator<Item = (String, String)>,
    route: Option<Route<'_>>,
) -> Result<Launch, String> {
    prepare_launch_unchecked_at(
        homes,
        id,
        installed,
        lock_json,
        inherited,
        route,
        crate::lanes::l2::hic::level::HicLevel::ApproveEach,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn prepare_launch_unchecked_at(
    homes: &AgentHomes,
    id: &str,
    installed: &Installed,
    lock_json: &str,
    inherited: impl Iterator<Item = (String, String)>,
    route: Option<Route<'_>>,
    level: crate::lanes::l2::hic::level::HicLevel,
    codex_context_window: Option<u32>,
) -> Result<Launch, String> {
    // Before anything is written: a quarantined session or a policy Core cannot apply is refused.
    let (policy, notice) = harness_policy_on(id, level, codex_sandbox_usable())?;
    let row = locked_launch(lock_json, id)?;
    let agent = AgentId::parse(id).map_err(|e| e.to_string())?;
    let home = homes.home(&agent);
    // The install-folder checks come first: nothing is written (route config) for a launch that
    // would be refused.
    let layout = InstallLayout::new(homes.app_data());
    let agent_dir = layout.agent_dir(id, &row.version)?;
    // Node agents: Core's Node first on PATH (an adapter that starts `node` by name gets it) and
    // Core's preload in NODE_OPTIONS (every Node process it starts drops the home's global
    // module folders).
    // (the folder put first on PATH, if any; NODE_OPTIONS)
    let mut node_env: Option<(Option<PathBuf>, String)> = None;
    // ACP-061: a bundled Node agent's tool (its variable, path and pin).
    let mut extra: Vec<PinnedFile> = vec![];
    let mut tool_env: Option<(String, String)> = None;
    let (command, pinned_file, sha256, runtime, runtime_dir, mut args) =
        match (row.runtime.as_str(), installed) {
            ("native", Installed::Native { binary, sha256 }) => {
                (binary.clone(), binary.clone(), *sha256, None, None, vec![])
            }
            ("native", Installed::Bundled { binary }) => {
                if lock_delivery(lock_json, id)? != "bundled" {
                    return Err(format!(
                        "{id}: the lock does not deliver this agent in Core's bundle; not started"
                    ));
                }
                check_bundled_binary(id, binary, &[("the agent's home", home.as_path())])?;
                let sha256 = citrate_acp_host::registry::sha256_file(binary)
                    .map_err(|e| format!("{id}: cannot read {}: {e}", binary.display()))?;
                (binary.clone(), binary.clone(), sha256, None, None, vec![])
            }
            (_, Installed::Bundled { .. }) => {
                return Err(format!(
                    "{id}: only a native agent ships in Core's bundle as one binary; not started"
                ))
            }
            ("native", Installed::BundledNode { .. }) => {
                return Err(format!(
                    "{id}: a native agent does not run on Core's bundled Node; not started"
                ))
            }
            (
                rt_id,
                Installed::BundledNode {
                    runtime,
                    preload,
                    entry,
                    tool,
                },
            ) => {
                if lock_delivery(lock_json, id)? != "bundled" {
                    return Err(format!(
                        "{id}: the lock does not deliver this agent in Core's bundle; not started"
                    ));
                }
                let locked = row
                    .entry
                    .clone()
                    .ok_or_else(|| format!("{id}: the lock pins no entry script; not started"))?;
                if !entry.ends_with(&locked.path) {
                    return Err(format!(
                        "{id}: the bundled entry {} is not the lock's entry {}; not started",
                        entry.display(),
                        locked.path
                    ));
                }
                if !preload.ends_with(NODE_PRELOAD_PATH) {
                    return Err(format!(
                    "{id}: the bundled preload {} is not Core's {NODE_PRELOAD_PATH}; not started",
                    preload.display()
                ));
                }
                let deny = [("the agent's home", home.as_path())];
                for f in [runtime, preload, entry] {
                    check_bundled_binary(id, f, &deny)?;
                }
                let pre = preload.display().to_string();
                if pre.contains(['"', '\\']) {
                    return Err(format!(
                        "{id}: the bundled preload {pre} cannot be quoted in NODE_OPTIONS"
                    ));
                }
                if let Some((var, path)) = tool {
                    let ok = !var.is_empty()
                        && var
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                        && !var.starts_with("NODE_");
                    if !ok {
                        return Err(format!(
                            "{id}: {var} cannot name the bundled tool; not started"
                        ));
                    }
                    check_bundled_binary(id, path, &deny)?;
                    let sha256 = citrate_acp_host::registry::sha256_file(path)
                        .map_err(|e| format!("{id}: cannot read {}: {e}", path.display()))?;
                    extra.push(PinnedFile {
                        path: path.clone(),
                        sha256,
                    });
                    tool_env = Some((var.clone(), path.display().to_string()));
                }
                let rt_sha = citrate_acp_host::registry::sha256_file(runtime)
                    .map_err(|e| format!("{id}: cannot read {}: {e}", runtime.display()))?;
                // V8 keeps its JIT: `--jitless` also removes WebAssembly, which Node's fetch (undici)
                // needs at start-up, so codex-acp 2.14.1 exits under it (build host 2, 2026-12-12).
                // On macOS it needs the allow-jit entitlement: #1713 (A61-1b) adds
                // src-tauri/entitlements-node.plist and re-signs agent-node alone with it.
                node_env = Some((None, format!("--require \"{pre}\"")));
                let pin = RuntimePin {
                    id: rt_id.to_string(),
                    path: runtime.clone(),
                    sha256: rt_sha,
                    preload: Some(PinnedFile {
                        path: preload.clone(),
                        sha256: node_preload_sha256(),
                    }),
                };
                let args = vec!["--require".into(), pre, entry.display().to_string()];
                (
                    runtime.clone(),
                    entry.clone(),
                    locked.sha256,
                    Some(pin),
                    None,
                    args,
                )
            }
            ("native", Installed::FromLock) => {
                return Err(format!(
                    "{id}: a native agent needs its installed binary; not started"
                ))
            }
            (_, Installed::Native { .. }) => {
                return Err(format!(
                    "{id}: a {} agent runs its locked entry script, not a binary; not started",
                    row.runtime
                ))
            }
            (rt_id, Installed::FromLock) => {
                let entry = row
                    .entry
                    .clone()
                    .ok_or_else(|| format!("{id}: the lock pins no entry script; not started"))?;
                let platform = host_platform().ok_or_else(|| {
                    format!("{id}: no {rt_id} runtime is pinned for this platform")
                })?;
                let rt = locked_runtime(lock_json, rt_id, platform)?;
                let dir = layout.runtime_dir(&rt.id, &rt.version)?;
                let path = dir.join(&rt.binary);
                let preload = dir.join(NODE_PRELOAD_PATH);
                let pre = preload.display().to_string();
                if pre.contains(['"', '\\']) {
                    return Err(format!(
                        "{id}: the runtime folder {pre} cannot be quoted in NODE_OPTIONS"
                    ));
                }
                let bin = path
                    .parent()
                    .ok_or_else(|| format!("{id}: the runtime binary has no folder"))?;
                node_env = Some((Some(bin.to_path_buf()), format!("--require \"{pre}\"")));
                let file = agent_dir.join(&entry.path);
                let pin = RuntimePin {
                    id: rt.id,
                    path: path.clone(),
                    sha256: rt.sha256,
                    preload: Some(PinnedFile {
                        path: preload,
                        sha256: node_preload_sha256(),
                    }),
                };
                let args = vec!["--require".into(), pre, file.display().to_string()];
                (path, file, entry.sha256, Some(pin), Some(dir), args)
            }
        };
    if node_env.is_some() {
        check_node_env(id, &row.env, None)?;
    }
    args.extend(row.args.clone());
    let spec = AgentSpec {
        id: id.to_string(),
        command,
        args,
        pinned_file,
        sha256,
        runtime,
    };
    let confine = Confine {
        layout,
        agent_dir,
        runtime_dir,
        home: home.clone(),
        bundled: matches!(
            installed,
            Installed::Bundled { .. } | Installed::BundledNode { .. }
        ),
        extra,
    };
    let mut launch = Launch {
        spec,
        env: vec![],
        cwd: home,
        confine,
        chat_tools: None,

        acp_mode: None,
        notice: notice.map(str::to_string),
    };
    launch.check_confined()?;
    let mut env = homes
        .launch_env(&agent, inherited, route.as_ref().map(|r| r.grant))
        .map_err(|e| e.to_string())?;
    let mut set = |k: String, v: String| {
        env.retain(|(n, _)| !n.eq_ignore_ascii_case(&k));
        env.push((k, v));
    };
    for (k, v) in row.env {
        set(k, v);
    }
    if let Some(r) = &route {
        for (k, v) in wire_route(homes, &agent, r)? {
            set(k, v);
        }
    }
    // ACP-061: the HIC policy last, so neither the lock row's env nor the route can weaken it.
    if let Some(p) = &policy {
        if id == "codex" {
            let cfg = codex_config(route.as_ref(), p, codex_context_window);
            homes
                .write_in_home(&agent, &[".codex"], "config.toml", cfg.as_bytes())
                .map_err(|e| e.to_string())?;
        }
        for (k, v) in &p.env {
            set(k.clone(), v.clone());
        }
    }
    // 0.6.3 (AI-1): goose's permission map is Core's at every launch, so nothing goose was told to
    // always allow earlier survives (goose reads `<GOOSE_PATH_ROOT>/config/permission.yaml`).
    if let Some(perms) = policy.as_ref().and_then(|p| p.goose_permissions.as_ref()) {
        let text = perms.to_yaml()?;
        homes
            .write_in_home(
                &agent,
                &[GOOSE_ROOT_DIR, "config"],
                GOOSE_PERMISSION_FILE,
                text.as_bytes(),
            )
            .map_err(|e| e.to_string())?;
    }
    if let Some((var, path)) = tool_env {
        env.retain(|(n, _)| !n.eq_ignore_ascii_case(&var));
        env.push((var, path));
    }
    if let Some((bin, opts)) = &node_env {
        // A bundled Node is not put on PATH: it sits next to every other sidecar, and the
        // adapters Core bundles start their tool by its absolute path.
        let path = bin
            .as_ref()
            .map(|bin| match env.iter().find(|(k, _)| k == "PATH") {
                Some((_, p)) if !p.is_empty() => format!("{}:{p}", bin.display()),
                _ => bin.display().to_string(),
            });
        let sets = path
            .map(|p| ("PATH", p))
            .into_iter()
            .chain([("NODE_OPTIONS", opts.clone())]);
        for (k, v) in sets {
            env.retain(|(n, _)| !n.eq_ignore_ascii_case(k));
            env.push((k.to_string(), v));
        }
        check_node_env(id, &env, Some(opts))?;
    }
    agent_auth::check_env(&env).map_err(|e| e.to_string())?;
    agent_auth::check_argv(&launch.spec.args).map_err(|e| e.to_string())?;
    // ACP-061: the mode codex-acp runs in is Core's, never its own default.
    if let Some(p) = &policy {
        crate::lanes::l2::hic::harness_map::check_acp_mode(
            &crate::lanes::l1::acp_permission::harness_of(id),
            p.acp_mode.as_deref(),
        )?;
        if id == "codex" && p.acp_mode.is_none() {
            return Err("codex: its HIC policy names no ACP session mode; not started".into());
        }
        launch.acp_mode = p.acp_mode.clone();
    }
    // Fail closed: the launch carries exactly the policy's variables (one each), and Codex reads
    // the config Core just wrote (CODEX_HOME is its home's `.codex`, whatever a lock row says).
    if policy.is_some() && id == "codex" {
        let want = homes.home(&agent).join(".codex").display().to_string();
        let held: Vec<&str> = env
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("CODEX_HOME"))
            .map(|(_, x)| x.as_str())
            .collect();
        if held != [want.as_str()] {
            return Err(format!(
                "codex: CODEX_HOME must be {want}, where Core writes its HIC policy; not started"
            ));
        }
    }
    if let Some(p) = &policy {
        for (k, v) in &p.env {
            let held: Vec<&str> = env
                .iter()
                .filter(|(n, _)| n.eq_ignore_ascii_case(k))
                .map(|(_, x)| x.as_str())
                .collect();
            if held != [v.as_str()] {
                return Err(format!(
                    "{id}: the launch does not carry its HIC policy {k}={v}; not started"
                ));
            }
        }
    }
    launch.env = env;
    Ok(launch)
}

struct Registry {
    host: AcpHost,
    live: Mutex<HashMap<String, Arc<Session>>>,
    /// Starts in flight and agents being cleaned up. A start registers (or is refused because its
    /// agent is closing) and publishes its session (or finds it aborted) under this lock; sign-out
    /// and removal mark the agent closing and set the pending starts' abort flags under it.
    starting: Mutex<Starts>,
    /// Signalled whenever a start leaves `starting`.
    started: Condvar,
}

#[derive(Default)]
struct Starts {
    /// The abort flag of every start still in `initialize`/`session/new`, per agent id.
    pending: HashMap<String, Vec<Arc<AtomicBool>>>,
    /// Agents whose sign-out or removal is running (a count: two may overlap). No start of a
    /// closing agent registers.
    closing: HashMap<String, usize>,
}

/// One registered start; dropping it (also on a panic in the host) takes its flag out and wakes a
/// waiting sign-out, so no flag is ever left behind.
struct PendingStart {
    reg: &'static Registry,
    agent: String,
    flag: Arc<AtomicBool>,
}

impl Drop for PendingStart {
    fn drop(&mut self) {
        let mut st = lock(&self.reg.starting);
        if let Some(v) = st.pending.get_mut(&self.agent) {
            v.retain(|a| !Arc::ptr_eq(a, &self.flag));
            if v.is_empty() {
                st.pending.remove(&self.agent);
            }
        }
        drop(st);
        self.reg.started.notify_all();
    }
}

/// How long sign-out and removal wait for the agent's pending starts to stop.
const PENDING_START_WAIT: Duration = Duration::from_secs(10);

static REGISTRY: OnceLock<Result<Registry, String>> = OnceLock::new();

fn registry() -> Result<&'static Registry, String> {
    REGISTRY
        .get_or_init(|| {
            Ok(Registry {
                host: AcpHost::new(host_config()).map_err(|e| format!("acp host: {e}"))?,
                live: Mutex::new(HashMap::new()),
                starting: Mutex::new(Starts::default()),
                started: Condvar::new(),
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn live() -> Option<&'static Mutex<HashMap<String, Arc<Session>>>> {
    REGISTRY
        .get()
        .and_then(|r| r.as_ref().ok())
        .map(|r| &r.live)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Start a session; answers its key (`<agent id>:<ACP session id>`). Blocks until the agent has
/// answered `initialize` and `session/new`, so it runs off the main thread.
pub fn start_session(l: Launch) -> Result<String, Box<StartFailure>> {
    let reg = registry().map_err(|reason| {
        Box::new(StartFailure {
            reason,
            initialize: None,
            auth_required: false,
            stderr_tail: String::new(),
        })
    })?;
    let agent = l.spec.id.clone();
    // Again just before the spawn: the tree may have changed since the launch was prepared, and a
    // worktree may now be the launch folder. The host then hashes the pinned file, runtime and
    // preload and spawns by path; a same-user process could still swap a file in that window,
    // which the L2-WP09 sandbox closes (not on main yet).
    l.check_confined().map_err(|reason| {
        Box::new(StartFailure {
            reason,
            initialize: None,
            auth_required: false,
            stderr_tail: String::new(),
        })
    })?;
    let stopped = |agent: &str| {
        Box::new(StartFailure {
            reason: format!(
                "{agent}: stopped while starting (the agent was signed out or removed)"
            ),
            initialize: None,
            auth_required: false,
            stderr_tail: String::new(),
        })
    };
    let pending = {
        let mut st = lock(&reg.starting);
        if st.closing.get(&agent).is_some_and(|n| *n > 0) {
            return Err(Box::new(StartFailure {
                reason: format!("{agent}: is being signed out or removed; not started"),
                initialize: None,
                auth_required: false,
                stderr_tail: String::new(),
            }));
        }
        let flag = Arc::new(AtomicBool::new(false));
        st.pending
            .entry(agent.clone())
            .or_default()
            .push(flag.clone());
        PendingStart {
            reg,
            agent: agent.clone(),
            flag,
        }
    };
    // The session's gateway bearer: revoked when `lease` drops (a failed or aborted start).
    let (lease, gateway) = gateway_sessions::lease(&agent).map_err(|reason| {
        Box::new(StartFailure {
            reason,
            initialize: None,
            auth_required: false,
            stderr_tail: String::new(),
        })
    })?;
    // ACP-061 (A61-3b): before the agent starts, so its first `tools/list` has them; they go with
    // the lease (a failed start drops it and them).
    if let Some(tools) = l.chat_tools {
        gateway_sessions::register_chat_tools(&lease, tools).map_err(|reason| {
            Box::new(StartFailure {
                reason,
                initialize: None,
                auth_required: false,
                stderr_tail: String::new(),
            })
        })?;
    }
    let started = reg.host.start(SessionStart {
        spec: l.spec,
        env: l.env,
        cwd: l.cwd,
        mcp_servers: vec![gateway],
        authenticate: None,
        abort: Some(pending.flag.clone()),
        mode: l.acp_mode,
    })?;
    // An agent that exits on its own loses its bearer then, not only at end_session; if it has
    // exited already, the bearer is revoked here.
    started.on_exit(lease.revoker());
    // Publish, or find the start aborted, under the same lock sign-out marks the agent under; the
    // session and its lease are published together (end_session removes both under this lock).
    let key = format!("{}:{}", started.runtime_id(), started.acp_session_id());
    let (s, why) = {
        let st = lock(&reg.starting);
        if pending.flag.load(SeqCst) {
            (started, stopped(&agent))
        } else if lock(&reg.live).contains_key(&key) {
            // The ACP id as shown (redacted) is the key: a second session under one key would
            // replace the first and revoke its bearer.
            (
                started,
                Box::new(StartFailure {
                    reason: format!(
                        "{agent}: the agent answered a session id that is already in use; not started"
                    ),
                    initialize: None,
                    auth_required: false,
                    stderr_tail: String::new(),
                }),
            )
        } else {
            // 0.6.3 (AI-6, owner D6): the session's approval cards wait with no deadline, so
            // they close when its agent exits (on its own, at end_session or at stop-all): the
            // agent's waiting request is answered cancelled and the card leaves the app's list.
            let closing = key.clone();
            started.on_exit(Box::new(move || {
                crate::lanes::l1::acp_permission::cards().close_session(&closing);
            }));
            lock(&reg.live).insert(key.clone(), Arc::new(started));
            gateway_sessions::keep(&key, lease);
            drop(st);
            drop(pending);
            return Ok(key);
        }
    };
    // Signed out or removed after the agent answered but before the session was published, or a
    // duplicate key. Stop it before the flag goes, so a waiting sign-out resumes only once it is
    // gone. The lease drops with this frame (its bearer is revoked).
    s.shutdown();
    drop(pending);
    Err(why)
}

/// Where a placed session works, and the manager that made its worktree.
#[derive(Debug)]
pub struct Placed {
    pub work: WorkDir,
    mgr: WorktreeManager,
}

impl Placed {
    /// Closes the worktree (kept when it holds work); `None` for a session in the plain folder.
    pub fn close(&self) -> Option<Result<Closed, String>> {
        match &self.work {
            WorkDir::Worktree(wt) => Some(self.mgr.close(wt)),
            WorkDir::Folder { .. } => None,
        }
    }
}

/// The worktree of every session [`open_session`] started, by session key.
static WORK: LazyLock<Mutex<HashMap<String, Placed>>> = LazyLock::new(Default::default);

/// The git worktree live session `key` works in (L1-WP06: the HIC engine's session worktree).
/// `None` for a session in the plain workspace folder or an unknown key.
pub fn session_worktree(key: &str) -> Option<PathBuf> {
    let work = lock(&WORK);
    match &work.get(key)?.work {
        w @ WorkDir::Worktree(_) => Some(w.path().to_path_buf()),
        WorkDir::Folder { .. } => None,
    }
}

/// 0.6.3 (AI-4): the folder session `key` works in, worktree or workspace folder (its agent's
/// working directory), for placing a permission ask that names no path (a goose shell command).
pub fn session_workdir(key: &str) -> Option<PathBuf> {
    Some(lock(&WORK).get(key)?.work.path().to_path_buf())
}

/// What closing one session's worktree did, for the member (#1018): a sign-out, a removal or a
/// failed start answers it instead of dropping it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeClose {
    pub session: String,
    pub outcome: WorktreeOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorktreeOutcome {
    /// Clean and on other branches: the worktree and its branch are gone.
    Removed,
    /// Kept, with the branch that holds the work and why.
    Kept {
        branch: String,
        path: String,
        reason: String,
    },
    /// The close failed; the worktree is where it was.
    Failed { error: String },
}

impl WorktreeOutcome {
    pub(crate) fn of(r: Result<Closed, String>) -> Self {
        match r {
            Ok(Closed::Removed) => WorktreeOutcome::Removed,
            Ok(Closed::Kept {
                branch,
                path,
                reason,
            }) => WorktreeOutcome::Kept {
                branch,
                path: path.display().to_string(),
                reason,
            },
            Err(error) => WorktreeOutcome::Failed { error },
        }
    }

    /// One clause for a failure reason.
    fn describe(&self) -> String {
        match self {
            WorktreeOutcome::Removed => "worktree: removed (it was clean)".into(),
            WorktreeOutcome::Kept {
                branch,
                path,
                reason,
            } => format!("worktree: kept on {branch} at {path} ({reason})"),
            WorktreeOutcome::Failed { error } => format!("worktree: not closed ({error})"),
        }
    }
}

/// Closes a placed worktree and says what happened; `None` for a session in the plain folder.
fn close_report(session: &str, p: &Placed) -> Option<WorktreeClose> {
    p.close().map(|r| WorktreeClose {
        session: session.to_string(),
        outcome: WorktreeOutcome::of(r),
    })
}

/// L1-WP09: checks Hermes's ACP system prompt (non-empty, at most [`MAX_PROMPT_BYTES`], no
/// credential shape) before anything is written.
pub fn check_system_prompt(prompt: &str) -> Result<(), String> {
    if prompt.trim().is_empty() {
        return Err("the system prompt is empty".into());
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err(format!(
            "the system prompt is larger than {MAX_PROMPT_BYTES} bytes"
        ));
    }
    if crate::telemetry::has_vendor_key_shape(prompt) {
        return Err("refused: the system prompt carries a credential shape".into());
    }
    Ok(())
}

/// L1-WP09: the launch of the bundled Hermes over ACP (`hermes --acp`, lock row `hermes`) with
/// its route and its system prompt. The prompt is written to `<home>/.citrate/` (no-follow, inside
/// the agent's own home) and named by [`PROMPT_FILE_ENV`]; the route's model by
/// [`ROUTE_MODEL_ENV`]; the base URL and route token by `launch_env`.
pub fn prepare_hermes_launch(
    homes: &AgentHomes,
    binary: &Path,
    lock_json: &str,
    inherited: impl Iterator<Item = (String, String)>,
    route: Route<'_>,
    system_prompt: &str,
) -> Result<Launch, String> {
    check_system_prompt(system_prompt)?;
    let mut l = prepare_launch(
        homes,
        "hermes",
        &Installed::Bundled {
            binary: binary.to_path_buf(),
        },
        lock_json,
        inherited,
        Some(route),
    )?;
    let agent = AgentId::parse("hermes").map_err(|e| e.to_string())?;
    homes
        .write_in_home(&agent, &[PROMPT_DIR], PROMPT_FILE, system_prompt.as_bytes())
        .map_err(|e| e.to_string())?;
    let file = homes.home(&agent).join(PROMPT_DIR).join(PROMPT_FILE);
    l.env
        .retain(|(k, _)| !k.eq_ignore_ascii_case(PROMPT_FILE_ENV));
    l.env
        .push((PROMPT_FILE_ENV.to_string(), file.display().to_string()));
    agent_auth::check_env(&l.env).map_err(|e| e.to_string())?;
    Ok(l)
}

impl Launch {
    /// The id of the agent a launch runs (its lock row id).
    pub fn agent_id(&self) -> &str {
        &self.spec.id
    }

    /// ACP-061 (A61-3b): the session offers `tools` as `chat__*` gateway tools.
    pub fn with_chat_tools(mut self, tools: Vec<crate::lanes::l1::chat_tools::ChatTool>) -> Self {
        self.chat_tools = Some(tools);
        self
    }

    /// ACP-061: the ACP session mode the start sets right after `session/new`.
    pub fn acp_mode(&self) -> Option<&str> {
        self.acp_mode.as_deref()
    }

    /// 0.6.4: the line the member is shown about this launch, if any.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }
}

/// Moves a prepared launch from the agent's home into the member's workspace (L1-WP04): with
/// `worktree`, a new worktree on `agent/<id>/<session>` when the workspace is a git repository
/// with a commit; otherwise the workspace folder itself. `HOME` and the agent's config stay in its
/// home. Refused when the workspace is, holds, or sits inside Core's app data folder (the agent
/// homes live there).
pub fn place_launch(
    homes: &AgentHomes,
    mut l: Launch,
    workspace: &Path,
    worktree: bool,
) -> Result<(Launch, Placed), String> {
    let agent = AgentId::parse(&l.spec.id).map_err(|e| e.to_string())?;
    let ws = workspace
        .canonicalize()
        .map_err(|e| format!("workspace {}: {e}", workspace.display()))?;
    // `<app data>/agents/<id>` is two levels below the app data folder.
    // Fails closed: an app data folder that cannot be resolved is not compared by its raw path
    // (on macOS `/var` and `/private/var` would never match).
    let app = homes
        .agent_dir(&agent)
        .parent()
        .and_then(Path::parent)
        .and_then(|a| a.canonicalize().ok())
        .ok_or("Core's data folder cannot be resolved; not started")?;
    if ws.starts_with(&app) || app.starts_with(&ws) {
        return Err(format!(
            "the workspace {} overlaps Core's data folder; not started",
            ws.display()
        ));
    }
    let mgr = WorktreeManager::open(&ws)?;
    let work = if worktree {
        mgr.create(agent.as_str(), &new_worktree_id())?
    } else {
        WorkDir::Folder {
            path: mgr.workspace().to_path_buf(),
            reason: "no worktree was asked for".into(),
        }
    };
    l.cwd = work.path().to_path_buf();
    Ok((l, Placed { work, mgr }))
}

/// [`place_launch`], then [`start_session`]. A start that fails closes its worktree again (a clean
/// one is removed). Answers the session key and where it works.
pub fn open_session(
    homes: &AgentHomes,
    l: Launch,
    workspace: &Path,
    worktree: bool,
) -> Result<(String, WorkDir), Box<StartFailure>> {
    let l_id = l.spec.id.clone();
    let (l, placed) = place_launch(homes, l, workspace, worktree).map_err(|reason| {
        Box::new(StartFailure {
            reason,
            initialize: None,
            auth_required: false,
            stderr_tail: String::new(),
        })
    })?;
    let key = match start_session(l) {
        Ok(key) => key,
        Err(mut e) => {
            if let Some(c) = close_report(&l_id, &placed) {
                e.reason = format!("{}; {}", e.reason, c.outcome.describe());
            }
            return Err(e);
        }
    };
    let work = placed.work.clone();
    lock(&*WORK).insert(key.clone(), placed);
    // Signed out or removed between the start and the line above: close what close_agent missed,
    // once that sign-out has stopped the agent (it holds the agent closing until then), and answer
    // a failure that says so (the session is gone).
    if session(&key).is_none() {
        wait_not_closing(&key);
        let p = lock(&*WORK).remove(&key);
        let mut reason =
            format!("{l_id}: stopped while starting (the agent was signed out or removed)");
        if let Some(c) = p.as_ref().and_then(|p| close_report(&key, p)) {
            reason = format!("{reason}; {}", c.outcome.describe());
        }
        return Err(Box::new(StartFailure {
            reason,
            initialize: None,
            auth_required: false,
            stderr_tail: String::new(),
        }));
    }
    Ok((key, work))
}

/// Stops session `key` and closes its worktree. `None` when no such session is known;
/// `Some(Ok(None))` for a session that worked in the plain folder.
pub fn end_session(key: &str) -> Option<Result<Option<Closed>, String>> {
    // Under the lock a start publishes its session and lease under: either both are published
    // and both go here, or neither is yet and this session is unknown.
    let s = REGISTRY
        .get()
        .and_then(|r| r.as_ref().ok())
        .and_then(|reg| {
            let _st = lock(&reg.starting);
            let s = lock(&reg.live).remove(key);
            gateway_sessions::release(key);
            s
        });
    if let Some(s) = &s {
        s.shutdown();
    }
    // The map's lock is released before git runs.
    let placed = lock(&*WORK).remove(key);
    match placed {
        Some(p) => Some(p.close().transpose()),
        None => s.map(|_| Ok(None)),
    }
}

/// Waits (up to [`PENDING_START_WAIT`] plus the stop grace) while the agent of session `key` is
/// being signed out or removed.
fn wait_not_closing(key: &str) {
    let Ok(reg) = registry() else { return };
    let agent = key.split(':').next().unwrap_or(key);
    let end = std::time::Instant::now() + PENDING_START_WAIT + Duration::from_secs(5);
    while lock(&reg.starting)
        .closing
        .get(agent)
        .is_some_and(|n| *n > 0)
        && std::time::Instant::now() < end
    {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The keys (`<agent id>:<ACP session id>`) of every live session, sorted. For the app's session
/// switcher: core holds many sessions at once.
pub fn live_session_keys() -> Vec<String> {
    let mut keys: Vec<String> = live()
        .map(|m| lock(m).keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

pub fn session(key: &str) -> Option<Arc<Session>> {
    live()?
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(key)
        .cloned()
}

/// Held by sign-out and removal across their cleanup: while it lives no start of the agent
/// registers, so nothing starts between the sessions stopping and the routes and home going.
pub struct Closing {
    reg: Option<&'static Registry>,
    agent: String,
}

impl Drop for Closing {
    fn drop(&mut self) {
        let Some(reg) = self.reg else { return };
        let mut st = lock(&reg.starting);
        if let Some(n) = st.closing.get_mut(&self.agent) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                st.closing.remove(&self.agent);
            }
        }
    }
}

/// What [`close_agent`] stopped and closed.
#[derive(Debug, Default)]
pub struct AgentStopped {
    /// Live sessions stopped.
    pub sessions: usize,
    /// Their session keys (`<agent id>:<session id>`), for the kill switch to mark X.
    pub keys: Vec<String>,
    /// Each worktree closed, and what happened to it.
    pub worktrees: Vec<WorktreeClose>,
}

/// Stop every session of one agent (sign-out, removal) and keep new ones from starting until the
/// returned [`Closing`] is dropped. The agent is marked closing, its pending starts' abort flags
/// are set, and this waits (up to [`PENDING_START_WAIT`]) until each has stopped its agent's
/// process group; then its live sessions are stopped and their worktrees closed. Answers how many
/// live sessions were stopped and what each worktree close did.
pub fn close_agent(id: &str) -> (AgentStopped, Closing) {
    // Get or create: a first start may be creating the registry right now, and its agent must be
    // marked closing before that start can register.
    let Ok(reg) = registry() else {
        return (
            AgentStopped::default(),
            Closing {
                reg: None,
                agent: id.to_string(),
            },
        );
    };
    {
        let mut st = lock(&reg.starting);
        *st.closing.entry(id.to_string()).or_default() += 1;
        for a in st.pending.get(id).into_iter().flatten() {
            a.store(true, SeqCst);
        }
        let end = std::time::Instant::now() + PENDING_START_WAIT;
        while st.pending.get(id).is_some_and(|v| !v.is_empty()) {
            let left = end.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            st = reg
                .started
                .wait_timeout(st, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }
    let closing = Closing {
        reg: Some(reg),
        agent: id.to_string(),
    };
    let prefix = format!("{id}:");
    let (gone_keys, gone): (Vec<String>, Vec<Arc<Session>>) = {
        let mut map = lock(&reg.live);
        let keys: Vec<String> = map
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        keys.into_iter()
            .filter_map(|k| map.remove(&k).map(|s| (k, s)))
            .unzip()
    };
    gateway_sessions::release_agent(id);
    for s in &gone {
        s.shutdown();
    }
    // Their worktrees close after the agents stop (a worktree holding work is kept).
    let placed: Vec<(String, Placed)> = {
        let mut w = lock(&*WORK);
        let keys: Vec<String> = w
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        keys.into_iter()
            .filter_map(|k| w.remove(&k).map(|p| (k, p)))
            .collect()
    };
    let worktrees = placed
        .iter()
        .filter_map(|(k, p)| close_report(k, p))
        .collect();
    let stopped = AgentStopped {
        sessions: gone.len(),
        keys: gone_keys,
        worktrees,
    };
    (stopped, closing)
}

/// [`close_agent`] without holding the agent closed afterwards.
pub fn close_agent_sessions(id: &str) -> usize {
    close_agent(id).0.sessions
}

/// The kill switch's ACP half (`hic_stop_all`, L2): stop every live ACP session of every agent,
/// and every start in flight, revoking each session's Core MCP gateway bearer and closing its
/// worktree as sign-out does ([`close_agent`]). A stop, not a ban: the agents may start again
/// afterwards. Answers each agent stopped (an agent with only a start in flight included) with the
/// session keys it stopped. Called by L2's `AcpStopper` (lanes/l2/hic/ipc.rs).
pub fn stop_all_agent_sessions() -> Vec<(String, Vec<String>)> {
    stop_agent_sessions_where(|_| true)
}

/// [`stop_all_agent_sessions`] for the agents `pick` selects (tests share one registry).
pub(crate) fn stop_agent_sessions_where(pick: impl Fn(&str) -> bool) -> Vec<(String, Vec<String>)> {
    let Some(reg) = REGISTRY.get().and_then(|r| r.as_ref().ok()) else {
        return vec![];
    };
    let mut agents: std::collections::BTreeSet<String> = lock(&reg.live)
        .keys()
        .filter_map(|k| k.split(':').next())
        .map(str::to_string)
        .collect();
    agents.extend(
        lock(&reg.starting)
            .pending
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(a, _)| a.clone()),
    );
    agents
        .into_iter()
        .filter(|a| pick(a))
        .map(|a| {
            let keys = close_agent(&a).0.keys;
            (a, keys)
        })
        .collect()
}

/// Worktrees found again after a restart, by path, each with the manager of its workspace.
static RECOVERED: LazyLock<Mutex<HashMap<PathBuf, Placed>>> = LazyLock::new(Default::default);

/// Rebuilds Core's worktree list for `workspace` after a restart (#1018). Data source: the
/// workspace's git repository (`WorktreeManager::recover`: `git worktree list --porcelain -z`,
/// stale entries pruned first). Recoverable worktrees not held by a live session join Core's list
/// ([`recovered_worktrees`], [`close_recovered`]); every find, orphans included, is answered for
/// the member to see. Nothing is started or changed.
pub fn recover_worktrees(workspace: &Path) -> Result<Vec<Found>, String> {
    let mgr = WorktreeManager::open(workspace)?;
    let found = mgr.recover()?;
    let held: Vec<PathBuf> = lock(&*WORK)
        .values()
        .map(|p| p.work.path().to_path_buf())
        .collect();
    let mut rec = lock(&*RECOVERED);
    for f in &found {
        if let Found::Recoverable(wt) = f {
            if !held.contains(&wt.path) {
                rec.entry(wt.path.clone()).or_insert_with(|| Placed {
                    work: WorkDir::Worktree(wt.clone()),
                    mgr: mgr.clone(),
                });
            }
        }
    }
    Ok(found)
}

/// The recovered worktrees of `workspace` in Core's list.
pub fn recovered_worktrees(workspace: &Path) -> Vec<PathBuf> {
    let ws = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    lock(&*RECOVERED)
        .values()
        .filter(|p| p.mgr.workspace() == ws)
        .map(|p| p.work.path().to_path_buf())
        .collect()
}

/// Closes a recovered worktree (kept when it holds work); `None` when Core does not list it.
pub fn close_recovered(path: &Path) -> Option<Result<Closed, String>> {
    let p = lock(&*RECOVERED).remove(path)?;
    p.close()
}

#[cfg(test)]
mod tests {
    include!("agent_runtime_ipc_tests.rs");
}
