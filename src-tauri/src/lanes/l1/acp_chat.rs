//! L1-WP09 (planset v060, lanes/L1_AGENT_RUNTIME.md WP09): chat over ACP. The `agent_session_*`
//! commands a conversation runs through when its provider kind is `"acp"` (src/agent/acpProvider.ts),
//! and `agent_runtimes_list` for the harness picker (L1-WP20 part b).
//!
//! What runs in this build: the agents in [`BUNDLED`], Core's launch table (ACP-061, A61-2), whose
//! lock row says `delivery: "bundled"` and `acp: "supported"` and whose files Core finds in its own
//! bundle: Hermes (`hermes --acp`), goose (`goose-acp`) and Codex (codex-acp on Core's bundled Node,
//! driving the bundled `codex` CLI). Every other lock row is listed honestly with the reason it
//! does not run here (its signed component waits on the signing ceremony, L1-WP13), and
//! `agent_session_new` refuses it with that reason. On Windows only Hermes runs: the external
//! agents wait on the L2-WP09 sandbox.
//!
//! One session:
//! - a model route minted for it alone (label `ag:<id>:<16 hex>`): the member's chosen cloud
//!   model through the proxy when the chat asks for the cloud (only while remote sends are allowed,
//!   checked again before every turn), else Core's own llama-server (the agent holds only its
//!   route token; the proxy presents the server's key, `lanes::l1::local_forward`); revoked when
//!   the session closes and when the agent exits for any reason;
//! - for Hermes, the system prompt the chat gives, written into the agent's own home (goose and
//!   Codex keep their own);
//! - with a granted default workspace (L1-WP21) and `worktree`, its own git worktree there
//!   (L1-WP04, `agent_runtime::open_session`); otherwise it runs in the agent's home;
//! - the Core MCP gateway as its one MCP server (L1-WP16a, in `agent_runtime::start_session`);
//! - every `session/request_permission` decided by the HIC engine, with an approval card the member
//!   answers in the chat (L1-WP06, `lanes::l1::acp_permission`).
//!
//! Only sessions this module opened are reachable from the webview (by their key).
//!
//! Data sources (Rule 7): `release/agents.lock.json`; Core's bundled `hermes` binary; the model
//! proxy (route tokens) with the member's stored cloud choice (`provider_preferred`) or the local
//! llama-server (`serve`); the grant store and `~/Citrate Workspace`; the agent process's ACP stdio
//! (`citrate_acp_host`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use crate::hermes::agent_auth::{self, AgentHomes, AgentId};
use crate::hermes::agent_runtime::{self as rt, Route, WorktreeClose, WorktreeOutcome};
use crate::model_proxy::{LocalSource, ModelProxy, ProxyGrant, ProxyRoute};
use citrate_acp_host::worktree::WorkDir;

/// The default agent, and the one whose system prompt Core writes.
pub const HERMES: &str = "hermes";

/// How a bundled agent's process starts (ACP-061, A61-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundledKind {
    /// The externalBin `bin` (next to Core's executable) speaks ACP itself.
    Native { bin: &'static str },
    /// The lock row's entry script, shipped as a bundle resource under `dir`, runs on Core's
    /// bundled Node (externalBin `runtime_bin`) with Core's preload (resource `preload`); the
    /// script drives the externalBin `tool_bin`, named to it by `tool_env`.
    NodeEntry {
        runtime_bin: &'static str,
        preload: &'static str,
        dir: &'static str,
        tool_bin: &'static str,
        tool_env: &'static str,
    },
}

/// One row of Core's bundled launch table. The ACP arguments and the wire are checked against the
/// agent's lock row, so the table and the reviewed lock can never disagree at launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BundledLaunch {
    pub id: &'static str,
    pub kind: BundledKind,
    /// The arguments that put the agent in ACP mode (the lock row's `launch.args`).
    pub args: &'static [&'static str],
    /// The model wire it speaks through Core's proxy (the lock row's `wire`).
    pub wire: &'static str,
    /// Whether it runs on Windows in this build.
    pub windows: bool,
}

/// Why the external agents do not run on Windows yet.
pub const WINDOWS_REASON: &str =
    "external agents run on Windows once the Windows agent sandbox (L2-WP09) lands";

/// Core's bundled launch table: every agent that can run over ACP from Core's own bundle.
pub const BUNDLED: &[BundledLaunch] = &[
    BundledLaunch {
        id: HERMES,
        kind: BundledKind::Native { bin: "hermes" },
        args: &["--acp"],
        wire: "chat",
        windows: true,
    },
    BundledLaunch {
        id: "goose",
        kind: BundledKind::Native { bin: "goose-acp" },
        args: &[],
        wire: "chat",
        windows: false,
    },
    BundledLaunch {
        id: "codex",
        kind: BundledKind::NodeEntry {
            runtime_bin: "agent-node",
            preload: "agents/node/citrate/preload.cjs",
            dir: "agents/codex-acp",
            tool_bin: "codex",
            tool_env: "CODEX_PATH",
        },
        args: &[],
        wire: "responses",
        windows: false,
    },
];

/// Whether this build runs on Windows (a runtime constant: the flag table refuses the cfg macro in a file
/// that carries a `// @flag` const).
fn on_windows() -> bool {
    std::env::consts::OS == "windows"
}

/// The launch table row of `id`.
pub fn bundled_launch(id: &str) -> Option<&'static BundledLaunch> {
    BUNDLED.iter().find(|b| b.id == id)
}
/// The largest member message sent as one ACP prompt.
pub const MAX_PROMPT_TEXT_BYTES: usize = 256 * 1024;
/// The longest an events read waits for a new event.
pub const MAX_EVENTS_WAIT_MS: u64 = 25_000;

/// L0 flag table (release/flags.json): chat over ACP. Off, every command in this module refuses,
/// so the webview cannot start (or reach) an ACP session. ACP-061 (A61-6): on in Core 0.6.1 (owner
/// sequencing 2026-12-12, the F-2/L1-Q2 fallback), with Hermes still on the HTTP sidecar until its
/// ACP tool parity is proven (`HERMES_ACP_PARITY`), so ACP serves the harness the member picks
/// (goose, Codex). The row needs the owner's sign-off record (release/signoffs/ACP_CHAT.json): the
/// flag-table test refuses an on value without it.
// @flag ACP_CHAT
pub(crate) const ACP_CHAT: bool = true;

/// ACP-061 (A61-3a): whether chat runs Hermes, the default harness, over ACP without the member
/// picking it. Off until Hermes over ACP has the HTTP chat's tools (A61-3b) and the parity eval over
/// ACP (L1-WP22, `scripts/eval-sidecar.mjs`) scores within the HTTP run; until then Hermes stays on
/// the HTTP sidecar and only a harness the member picks (goose, Codex) runs over ACP. Row in
/// `release/flags.json` (L0-WP09i): lane L1, default false, sign-off required. It flips only in
/// the PR that carries the parity evidence and the verified record
/// `release/signoffs/HERMES_ACP_PARITY.json` (`flags_tests` refuses a true value without it).
// @flag HERMES_ACP_PARITY
pub const HERMES_ACP_PARITY: bool = false;

/// Whether chat uses agent `id` over ACP by default: Hermes only once [`HERMES_ACP_PARITY`]
/// (`parity`) holds; every other agent only when the member picks it.
pub fn acp_by_default(id: &str, parity: bool) -> bool {
    id == HERMES && parity
}

/// ACP-061 hardening (REVIEWER-E on #1720): while Hermes's tool parity is not proven
/// ([`HERMES_ACP_PARITY`] off), Core itself refuses a Hermes ACP session, so a direct webview invoke
/// of `agent_session_new` cannot start one whatever the webview's own choice says.
pub fn hermes_acp_gate(id: &str, parity: bool) -> Result<(), String> {
    if id == HERMES && !parity {
        return Err(
            "hermes: Hermes runs over ACP only once its tool parity is proven (HERMES_ACP_PARITY \
             is off in this build); chat uses the Hermes sidecar"
                .into(),
        );
    }
    Ok(())
}

/// ACP-061 hardening (REVIEWER-E on #1720): no `chat__*` tool is registered for any session while
/// [`HERMES_ACP_PARITY`] is off. Checked when the list is read ([`chat_tools_for`]) and again where
/// the gateway registers it (`gateway_sessions::register_chat_tools`).
pub fn chat_tools_gate(parity: bool) -> Result<(), String> {
    if parity {
        Ok(())
    } else {
        Err(
            "the chat's tools are offered over ACP only once Hermes's tool parity is proven \
             (HERMES_ACP_PARITY is off in this build)"
                .into(),
        )
    }
}

/// Refuses unless chat over ACP is on (`on` is [`ACP_CHAT`] outside tests).
pub fn chat_gate(on: bool) -> Result<(), String> {
    if on {
        Ok(())
    } else {
        Err("chat over ACP is off in this build (flag ACP_CHAT)".into())
    }
}

/// The first statement of every command here.
fn acp_chat_on() -> Result<(), String> {
    chat_gate(ACP_CHAT)
}

/// One row of the harness picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub id: String,
    pub label: String,
    pub version: String,
    pub license: String,
    pub wire: String,
    pub vetted: String,
    pub delivery: String,
    pub acp: String,
    /// Whether a session can start with this agent in this build.
    pub runnable: bool,
    /// Whether chat uses it over ACP without the member picking it ([`acp_by_default`]).
    pub acp_default: bool,
    /// Why not, when it cannot.
    pub reason: Option<String>,
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

/// Whether `row` runs in this build: a bundled agent with plain ACP support, in Core's launch
/// table, allowed on this OS (`windows`), whose lock row agrees with the table and whose files
/// Core found (`found` is that lookup).
fn runnable(
    row: &Value,
    windows: bool,
    found: &dyn Fn(&BundledLaunch) -> Result<(), String>,
) -> Result<(), String> {
    let id = s(row, "id");
    if s(row, "delivery") != "bundled" {
        let why = row["installable_reason"]
            .as_str()
            .filter(|r| !r.is_empty())
            .unwrap_or("its signed download is not available in this build");
        return Err(format!(
            "{}: not installable in this build ({why})",
            s(row, "label")
        ));
    }
    if s(row, "acp") != "supported" {
        return Err(format!(
            "{}: this build's {id} does not speak ACP",
            s(row, "label")
        ));
    }
    let Some(b) = bundled_launch(&id) else {
        return Err(format!(
            "{}: no bundled launch for {id} in this build",
            s(row, "label")
        ));
    };
    if windows && !b.windows {
        return Err(format!(
            "{}: not on Windows yet ({WINDOWS_REASON})",
            s(row, "label")
        ));
    }
    agrees_with_lock(b, row)?;
    found(b).map_err(|e| format!("{}: the bundled binary is missing ({e})", s(row, "label")))
}

/// Refuses unless the lock row's ACP arguments, wire and runtime are the launch table's.
pub fn agrees_with_lock(b: &BundledLaunch, row: &Value) -> Result<(), String> {
    let args: Vec<&str> = row["launch"]["args"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let runtime = s(row, "runtime");
    let node = matches!(b.kind, BundledKind::NodeEntry { .. });
    if args != b.args || s(row, "wire") != b.wire || (runtime == "node") != node {
        return Err(format!(
            "{}: the lock row and Core's launch table disagree (args {args:?} vs {:?}, wire {} vs {}, runtime {runtime}); not started",
            b.id,
            b.args,
            s(row, "wire"),
            b.wire
        ));
    }
    Ok(())
}

/// The harness picker's rows, from the lock (never from constants in the webview), on this OS.
pub fn runtimes_from_lock(
    lock_json: &str,
    found: &dyn Fn(&BundledLaunch) -> Result<(), String>,
) -> Result<Vec<RuntimeInfo>, String> {
    runtimes_from_lock_on(lock_json, on_windows(), found)
}

/// [`runtimes_from_lock`] for a given OS (`windows`).
pub fn runtimes_from_lock_on(
    lock_json: &str,
    windows: bool,
    found: &dyn Fn(&BundledLaunch) -> Result<(), String>,
) -> Result<Vec<RuntimeInfo>, String> {
    let lock: Value =
        serde_json::from_str(lock_json).map_err(|e| format!("agents.lock.json: {e}"))?;
    let rows = lock["agents"]
        .as_array()
        .ok_or("agents.lock.json: no agents list")?;
    Ok(rows
        .iter()
        .map(|r| {
            let ok = runnable(r, windows, found);
            RuntimeInfo {
                id: s(r, "id"),
                label: s(r, "label"),
                version: s(r, "version"),
                license: s(r, "license"),
                wire: s(r, "wire"),
                vetted: s(r, "vetted"),
                delivery: s(r, "delivery"),
                acp: s(r, "acp"),
                runnable: ok.is_ok(),
                acp_default: acp_by_default(&s(r, "id"), HERMES_ACP_PARITY),
                reason: ok.err(),
            }
        })
        .collect())
}

/// Refuses unless `id` runs in this build on this OS (the reason says why not).
pub fn check_runnable(
    lock_json: &str,
    id: &str,
    found: &dyn Fn(&BundledLaunch) -> Result<(), String>,
) -> Result<(), String> {
    check_runnable_on(lock_json, id, on_windows(), found)
}

/// [`check_runnable`] for a given OS (`windows`).
pub fn check_runnable_on(
    lock_json: &str,
    id: &str,
    windows: bool,
    found: &dyn Fn(&BundledLaunch) -> Result<(), String>,
) -> Result<(), String> {
    let lock: Value =
        serde_json::from_str(lock_json).map_err(|e| format!("agents.lock.json: {e}"))?;
    let row = lock["agents"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"].as_str() == Some(id)))
        .ok_or_else(|| format!("\"{id}\" is not an agent this build knows"))?;
    runnable(row, windows, found)
}

/// The ACP prompt for one member message: a single text block, non-empty and bounded.
pub fn prompt_blocks(text: &str) -> Result<Vec<Value>, String> {
    if text.trim().is_empty() {
        return Err("the message is empty".into());
    }
    if text.len() > MAX_PROMPT_TEXT_BYTES {
        return Err(format!(
            "the message is larger than {MAX_PROMPT_TEXT_BYTES} bytes"
        ));
    }
    Ok(vec![json!({"type": "text", "text": text})])
}

/// An events read's wait, bounded.
pub fn clamp_wait(ms: u64) -> Duration {
    Duration::from_millis(ms.min(MAX_EVENTS_WAIT_MS))
}

/// A session this module opened: its route label and whether the route is a cloud one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub route_label: String,
    pub cloud: bool,
}

static OPENED: LazyLock<Mutex<HashMap<String, Opened>>> = LazyLock::new(Default::default);

fn opened() -> std::sync::MutexGuard<'static, HashMap<String, Opened>> {
    OPENED.lock().unwrap_or_else(|p| p.into_inner())
}

/// The session `key` this module opened, or why it cannot be used.
pub fn opened_session(key: &str) -> Result<Opened, String> {
    opened()
        .get(key)
        .cloned()
        .ok_or_else(|| "no such agent session (it was closed or never opened)".into())
}

/// 0.6.3 (HERMES-CODEX): the sessions opened as read-only tasks (Hermes's `codex_task` with
/// `readOnly`). Core's permission policy refuses every ask of theirs that is not a plain read
/// (`acp_permission::read_only_refusal`, default deny), whatever the webview answers.
static READ_ONLY: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

fn read_only_sessions() -> std::sync::MutexGuard<'static, HashSet<String>> {
    READ_ONLY.lock().unwrap_or_else(|p| p.into_inner())
}

/// Whether session `key` was opened as a read-only task.
pub fn is_read_only_session(key: &str) -> bool {
    read_only_sessions().contains(key)
}

/// Marks session `key` read-only (before it is reachable from the webview).
pub(crate) fn remember_read_only(key: &str) {
    read_only_sessions().insert(key.to_string());
}

/// 0.6.3 (HERMES-CODEX): the folder a task session works in, checked against the member's grant
/// document (`agent_grants.rs`) at `now`: `path` must be absolute and resolve (links followed) to
/// a folder inside an active folder grant for reading, and for writing too when `write`. The
/// read-only full-access window does not count (as for datasets, `fl_datasets::folder_read_granted`).
/// Answers the resolved folder.
pub fn task_folder(
    st: &crate::agent_grants::GrantState,
    path: &str,
    write: bool,
    now: u64,
) -> Result<PathBuf, String> {
    use crate::agent_grants::{Access, GrantKind};
    let p = std::path::Path::new(path);
    if path.trim().is_empty() || !p.is_absolute() {
        return Err(format!(
            "{path:?} is not an absolute folder path; name a folder you granted in Settings"
        ));
    }
    let real = p
        .canonicalize()
        .map_err(|e| format!("{path}: the folder cannot be opened ({e})"))?;
    if !real.is_dir() {
        return Err(format!("{} is not a folder", real.display()));
    }
    // The card names the path Hermes gave; Codex must run exactly there, so a path that is not
    // the folder's own real path (a link, `..`, a doubled `/`) is refused, never followed.
    #[cfg(not(windows))]
    let matches_card = {
        let given = path.trim_end_matches('/');
        real.as_os_str() == std::ffi::OsStr::new(if given.is_empty() { "/" } else { given })
    };
    #[cfg(windows)]
    let matches_card = {
        // Keep the verbatim canonical path for grants, placement and later rechecks.
        // For a drive path only, compare its ordinary spelling without collapsing
        // components (Path equality would silently accept `.` and doubled separators).
        let drive = matches!(
            path.as_bytes(),
            [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\' | b'/', ..]
        );
        if drive {
            let mut given = path.replace('/', "\\");
            given[..1].make_ascii_uppercase();
            if given.len() > 3 && given.ends_with('\\') {
                given.pop();
            }
            real.to_str()
                .and_then(|s| s.strip_prefix(r"\\?\"))
                .is_some_and(|s| s == given)
        } else {
            real.as_os_str() == std::ffi::OsStr::new(path)
        }
    };
    if !matches_card {
        return Err(format!(
            "{path} is not the folder's real path ({}); ask again with the real path, so the card names where Codex runs",
            real.display()
        ));
    }
    let live = |a: Access| {
        st.grants.iter().any(|g| {
            g.kind == GrantKind::Folder
                && g.access == a
                && g.revoked_at.is_none()
                && now >= g.granted_at
                && !matches!(g.expires_at, Some(t) if now >= t)
                && real.starts_with(std::path::Path::new(&g.root))
        })
    };
    if !live(Access::Read) {
        return Err(format!(
            "{} is not inside a folder you granted for reading (Settings, Grants); nothing was started",
            real.display()
        ));
    }
    if write && !live(Access::Write) {
        return Err(format!(
            "{} is not inside a folder you granted for writing (Settings, Grants); ask for a read-only task, or grant writing first",
            real.display()
        ));
    }
    Ok(real)
}

/// 0.6.3 (#1872 follow-up): where a task session works, and whether it may write, kept so its
/// grant can be checked again while it runs ([`task_grant_lost`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPlace {
    pub dir: PathBuf,
    pub write: bool,
}

static TASKS: LazyLock<Mutex<HashMap<String, TaskPlace>>> = LazyLock::new(Default::default);

fn task_sessions() -> std::sync::MutexGuard<'static, HashMap<String, TaskPlace>> {
    TASKS.lock().unwrap_or_else(|p| p.into_inner())
}

/// Records the task session `key` works in `place` (before it is reachable from the webview).
pub(crate) fn remember_task(key: &str, place: TaskPlace) {
    task_sessions().insert(key.to_string(), place);
}

/// The task session `key`'s place, if `key` is a task session.
pub fn task_place(key: &str) -> Option<TaskPlace> {
    task_sessions().get(key).cloned()
}

/// Why task session `key` may no longer work in its folder, or `None` when it may (or `key` is
/// not a task). `st` is the member's grant document of now, `None` when it cannot be read: a
/// task whose grant cannot be read has lost it (fail closed).
pub fn task_grant_lost(
    st: Option<&crate::agent_grants::GrantState>,
    key: &str,
    now: u64,
) -> Option<String> {
    let place = task_place(key)?;
    let Some(st) = st else {
        return Some(
            "the folder grants cannot be read, so the task's folder is no longer granted".into(),
        );
    };
    task_folder(st, &place.dir.display().to_string(), place.write, now)
        .err()
        .map(|e| format!("the task's folder lost its grant: {e}"))
}

/// 0.6.3 (#1872 follow-up): a writing task takes its write access from the runtime's signed
/// profile. Default deny: with no signed profile that lets the runtime work without asking (none,
/// "ask each time", revoked, unreadable), a writing task is refused and a read-only one offered.
/// A profile whose folder is the session's worktree (Codex, "Coding in a repo") writes only in
/// its own worktree, so `worktree` must be asked for; a profile with granted folders writes only
/// inside one of them. A read-only task needs no profile.
pub fn task_profile_check(
    read: &crate::lanes::l2::runtime_profile::ProfileRead,
    runtime_id: &str,
    dir: &std::path::Path,
    read_only: bool,
    worktree: bool,
) -> Result<(), String> {
    use crate::lanes::l2::runtime_profile::{FolderKind, ProfileMode, ProfileRead};
    if read_only {
        return Ok(());
    }
    let name = if runtime_id == "codex" {
        "Codex"
    } else {
        runtime_id
    };
    let v = match read {
        ProfileRead::Signed(v) if v.terms.mode == ProfileMode::AutoSafe && v.revoked_at_ms.is_none() => v,
        ProfileRead::Unreadable(e) => {
            return Err(format!(
                "{name}'s saved profile could not be read ({e}), so it cannot write; ask for a read-only task"
            ))
        }
        _ => {
            return Err(format!(
                "{name} has no signed profile that lets it write. Sign its profile in Settings, Agent, Runtimes, or ask for a read-only task; nothing was started"
            ))
        }
    };
    match v.terms.folders.kind {
        FolderKind::SessionWorktree if worktree => Ok(()),
        FolderKind::SessionWorktree => Err(format!(
            "{name}'s signed profile lets it write only in its own copy of the repository; ask for the task with a worktree"
        )),
        FolderKind::Granted
            if v.terms.folders.roots.iter().any(|r| dir.starts_with(std::path::Path::new(r))) =>
        {
            Ok(())
        }
        FolderKind::Granted => Err(format!(
            "{} is not a folder {name}'s signed profile names for writing; ask for a read-only task",
            dir.display()
        )),
        FolderKind::None => Err(format!(
            "{name}'s signed profile names no folder it may write in; ask for a read-only task"
        )),
    }
}

/// Reads the member's grant document for the permission policy (set by `acp_permission::install`).
static GRANT_READER: std::sync::OnceLock<
    Box<dyn Fn() -> Option<crate::agent_grants::GrantState> + Send + Sync>,
> = std::sync::OnceLock::new();

pub(crate) fn set_grant_reader(
    f: Box<dyn Fn() -> Option<crate::agent_grants::GrantState> + Send + Sync>,
) {
    let _ = GRANT_READER.set(f);
}

/// Whether task session `key` lost its folder's grant now, read through the installed reader
/// (no reader: the grants cannot be read, so a task has lost it).
pub fn task_grant_lost_now(key: &str) -> Option<String> {
    task_place(key)?;
    let st = GRANT_READER.get().and_then(|f| f());
    task_grant_lost(st.as_ref(), key, now_secs())
}

/// Ends every task session whose folder lost its grant (the member revoked or reset a grant).
/// Returns the keys ended.
pub fn end_tasks_without_grant(proxy: Option<&ModelProxy>) -> Vec<String> {
    let keys: Vec<String> = task_sessions().keys().cloned().collect();
    let mut ended = Vec::new();
    for key in keys {
        if task_grant_lost_now(&key).is_some() {
            let _ = rt::end_session(&key);
            forget(&key, proxy);
            ended.push(key);
        }
    }
    ended
}

/// Forgets `key` and revokes its route (idempotent).
pub fn forget(key: &str, proxy: Option<&ModelProxy>) -> Option<Opened> {
    read_only_sessions().remove(key);
    // 0.6.4 (owner C1): the session's untrusted-content mark ends with it.
    crate::lanes::l2::hic::taint::forget(key);
    crate::lanes::l2::hic::edits::forget(key);
    task_sessions().remove(key);
    let o = opened().remove(key);
    if let (Some(o), Some(p)) = (&o, proxy) {
        p.revoke_session(&o.route_label);
    }
    o
}

#[cfg(test)]
pub(crate) fn remember_for_test(key: &str, o: Opened) {
    opened().insert(key.to_string(), o);
}

/// A route label for one ACP session of agent `agent` (revoked with the agent's routes on
/// sign-out too).
pub fn new_route_label(agent: &str) -> Result<String, String> {
    let id = AgentId::parse(agent).map_err(|e| e.to_string())?;
    Ok(format!(
        "{}{:016x}",
        agent_auth::agent_route_prefix(&id),
        rand::random::<u64>()
    ))
}

/// What `agent_session_new` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionOpened {
    pub session_id: String,
    pub runtime_id: String,
    pub model: String,
    pub cloud: bool,
    /// The folder the agent works in.
    pub work_path: String,
    /// The session's own branch when it has a worktree.
    pub branch: Option<String>,
    /// Why the session has no worktree, when it has none.
    pub work_reason: Option<String>,
    /// 0.6.4: one plain line about how the agent was started, when it differs from the member's
    /// level (Codex read-only where Linux will not let it sandbox). Data source: the launch.
    pub notice: Option<String>,
}

/// The work description of a session from where it was placed (`None`: the agent's home).
pub fn work_of(
    work: Option<&WorkDir>,
    home: &std::path::Path,
) -> (String, Option<String>, Option<String>) {
    match work {
        Some(WorkDir::Worktree(w)) => (w.path.display().to_string(), Some(w.branch.clone()), None),
        Some(WorkDir::Folder { path, reason }) => {
            (path.display().to_string(), None, Some(reason.clone()))
        }
        None => (
            home.display().to_string(),
            None,
            Some("no granted workspace; the agent works in its own folder".into()),
        ),
    }
}

/// The member-facing reason of a failed start: the host's reason, whether the agent wants a
/// sign-in, and the agent's newest stderr (already redacted by the host), bounded.
pub fn describe_failure(f: &citrate_acp_host::StartFailure) -> String {
    let mut out = f.reason.clone();
    if f.auth_required {
        out.push_str(" (the agent asks for a sign-in)");
    }
    let tail = f.stderr_tail.trim();
    if !tail.is_empty() {
        let cut: String = tail
            .chars()
            .rev()
            .take(600)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        out.push_str(&format!("; the agent said: {cut}"));
    }
    out
}

/// Ties `end` (the route's revocation) to the agent's life through `register` (the session's
/// `on_exit`, which runs it at once when the agent has exited already). With no session to
/// register on (it was signed out or removed between the start and here), `end` runs now and the
/// start is refused, so no route outlives its agent until a close that never comes.
pub fn end_with_agent<F>(register: Option<F>, end: Box<dyn FnOnce() + Send>) -> Result<(), String>
where
    F: FnOnce(Box<dyn FnOnce() + Send>),
{
    match register {
        Some(r) => {
            r(end);
            Ok(())
        }
        None => {
            end();
            Err("the agent was stopped while starting (signed out or removed)".into())
        }
    }
}

fn homes_for_app<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<AgentHomes, String> {
    use tauri::Manager;
    let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(AgentHomes::new(&data))
}

#[cfg(unix)]
fn granted_workspace<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<PathBuf> {
    use tauri::Manager;
    let home = app.path().home_dir().ok()?;
    let store = crate::agent_grants::GrantStore::for_app(app).ok()?;
    super::workspace_default::granted_workspace(&home, &store)
}

#[cfg(not(unix))]
fn granted_workspace<R: tauri::Runtime>(_app: &tauri::AppHandle<R>) -> Option<PathBuf> {
    None
}

/// Mints the session's route: the member's cloud choice (only while remote sends are allowed), or
/// Core's running llama-server. Answers the grant, the model it is bound to, and for the local
/// model the server's real context window (its `--ctx-size`; `None` for a cloud route).
fn mint_route<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    proxy: &ModelProxy,
    label: &str,
    cloud: bool,
) -> Result<(ProxyGrant, String, Option<u32>), String> {
    if cloud {
        let route_dir = crate::chat_route::route_dir(app)?;
        crate::chat_route::remote_chat_allowed(&route_dir)?;
        let pref = crate::provider_preferred::route(proxy.dir(), label)?;
        let model = pref.model.clone();
        let grant = proxy
            .mint_route(
                ProxyRoute {
                    provider: pref.provider,
                    model: pref.model,
                    session_id: label.to_string(),
                },
                route_dir,
            )
            .map_err(|e| e.to_string())?;
        return Ok((grant, model, None));
    }
    let serve = tauri::Manager::try_state::<crate::serve::ServeState>(app)
        .ok_or("internal: serve state unavailable")?;
    if !serve.0.is_running() {
        return Err(
            "the local model isn't running yet: start it from Models, then try again".into(),
        );
    }
    // Core's llama-server takes a per-session key (PBA-L7b-001). The agent never holds it: the
    // proxy asks the serve state at every call on this route and presents the key itself, only
    // while the server Core started is running (`lanes::l1::local_forward`).
    let handle = app.clone();
    proxy.set_core_llama(std::sync::Arc::new(move || {
        let serve = tauri::Manager::try_state::<crate::serve::ServeState>(&handle)?;
        let (port, key) = serve.0.live_key()?;
        Some(crate::model_proxy::CoreLlamaLive { port, key })
    }));
    let model = serve.0.current_model_file();
    let ctx = serve.0.ctx_size();
    let grant = proxy
        .mint_local_route(label, &model, LocalSource::CoreLlama)
        .map_err(|e| e.to_string())?;
    Ok((grant, model, Some(ctx)))
}

/// The files of bundled agent `b` in this app: its externalBins next to Core's executable and
/// its resources in Core's resource folder.
fn bundled_files<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    b: &BundledLaunch,
) -> Result<rt::Installed, String> {
    use tauri::Manager;
    match b.kind {
        BundledKind::Native { bin } => {
            let binary = if b.id == HERMES {
                crate::hermes::resolve_hermes_bin(app)?
            } else {
                crate::supervisor::resolve_external_bin(app, bin)?
            };
            Ok(rt::Installed::Bundled { binary })
        }
        BundledKind::NodeEntry {
            runtime_bin,
            preload,
            dir,
            tool_bin,
            tool_env,
        } => {
            let row = citrate_acp_host::registry::locked_launch(rt::AGENTS_LOCK_JSON, b.id)?;
            let entry = row
                .entry
                .ok_or_else(|| format!("{}: the lock pins no entry script", b.id))?;
            let res = app.path().resource_dir().map_err(|e| e.to_string())?;
            let existing = |p: PathBuf| -> Result<PathBuf, String> {
                if p.is_file() {
                    Ok(p)
                } else {
                    Err(format!("{} not found in the app bundle", p.display()))
                }
            };
            Ok(rt::Installed::BundledNode {
                runtime: crate::supervisor::resolve_external_bin(app, runtime_bin)?,
                preload: existing(res.join(preload))?,
                entry: existing(res.join(dir).join(&entry.path))?,
                tool: Some((
                    tool_env.to_string(),
                    crate::supervisor::resolve_external_bin(app, tool_bin)?,
                )),
            })
        }
    }
}

/// Whether bundled agent `b`'s files are in this app.
fn found_in_app<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    b: &BundledLaunch,
) -> Result<(), String> {
    bundled_files(app, b).map(|_| ())
}

/// ACP-061 (A61-3b): the chat tools a session of `id` offers: the list the webview sent, checked
/// (`chat_tools::parse_tools`). Only Hermes takes them: the other agents' access to the member's
/// app tools is an owner decision that has not been made. `None`, null or an empty list: none.
/// A list is refused while Hermes's tool parity (`parity`, [`HERMES_ACP_PARITY`]) is not proven.
pub fn chat_tools_for(
    id: &str,
    tools: Option<&Value>,
    parity: bool,
) -> Result<Option<Vec<super::chat_tools::ChatTool>>, String> {
    let Some(v) = tools.filter(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
    else {
        return Ok(None);
    };
    if id != HERMES {
        return Err(format!(
            "{id}: the chat's tools are offered to Hermes only in this build"
        ));
    }
    chat_tools_gate(parity)?;
    super::chat_tools::parse_tools(v).map(Some)
}

/// ACP-061: the HIC level a new session of an external agent launches at: the member's level for
/// a new session (`LevelStore::read(None)`, their setup default). With the level store off, no
/// answer or an unreadable store, HIC-1 (fail closed: never a wider launch). A quarantined level is
/// refused by the launch policy.
fn launch_level<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> crate::lanes::l2::hic::level::HicLevel {
    use crate::lanes::l2::hic::level::{HicLevel, LevelRead};
    use crate::lanes::l2::hic::store::LevelStore;
    match LevelStore::for_app(app).map(|s| s.read(None).0) {
        Ok(LevelRead::Set(l)) => l,
        _ => HicLevel::ApproveEach,
    }
}

/// 0.6.3 (HERMES-CODEX): where a task session works and whether it may write. `folder` (checked
/// with [`task_folder`] before anything starts) replaces the default workspace; `read_only` caps
/// the launch level ([`rt::read_only_level`]) and refuses every ask that is not a read (`acp_permission::read_only_refusal`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placement {
    pub folder: Option<String>,
    pub read_only: bool,
}

/// The member's grant document, read now; a corrupted one grants nothing.
fn grant_state<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<crate::agent_grants::GrantState, String> {
    match crate::agent_grants::GrantStore::for_app(app)?.load() {
        crate::agent_grants::Loaded::Ok(st) => Ok(st),
        crate::agent_grants::Loaded::Corrupted(e) => Err(format!(
            "the saved folder grants could not be read ({e}), so no folder is granted; reset them in Settings"
        )),
    }
}

/// The signed profile of runtime `id` now (the sealed `<app data>/agent/runtime-profiles.json`);
/// a store that cannot be opened reads as unreadable (default deny).
fn profile_read<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    id: &str,
) -> crate::lanes::l2::runtime_profile::ProfileRead {
    use tauri::Manager;
    match app.path().app_data_dir() {
        Ok(d) => crate::lanes::l2::runtime_profile::ProfileStore::open(
            d.join("agent"),
            Arc::new(crate::ai::OsAiKeyring),
        )
        .current(id),
        Err(e) => crate::lanes::l2::runtime_profile::ProfileRead::Unreadable(e.to_string()),
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn open_agent<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    id: &str,
    system_prompt: &str,
    cloud: bool,
    worktree: bool,
    tools: Option<&Value>,
    place: &Placement,
) -> Result<SessionOpened, String> {
    hermes_acp_gate(id, HERMES_ACP_PARITY)?;
    // Before anything starts or a route is minted: the task's folder must be one the member granted.
    let task_dir = match &place.folder {
        Some(f) => Some(task_folder(
            &grant_state(app)?,
            f,
            !place.read_only,
            now_secs(),
        )?),
        None => None,
    };
    // 0.6.3 (#1872 follow-up): a writing task's write access comes from the runtime's signed
    // profile (default deny without one); read at start, the engine reads it again at every ask.
    if let Some(dir) = &task_dir {
        task_profile_check(&profile_read(app, id), id, dir, place.read_only, worktree)?;
    }
    let b = bundled_launch(id).ok_or_else(|| {
        match check_runnable(rt::AGENTS_LOCK_JSON, id, &|_| Err("not bundled".into())) {
            Err(why) => why,
            Ok(()) => format!("{id}: no ACP launch for it in this build"),
        }
    })?;
    check_runnable(rt::AGENTS_LOCK_JSON, id, &|b| found_in_app(app, b))?;
    if !cloud {
        // Before a route is minted: the local model route must serve this agent's wire.
        rt::check_local_route_served(id)?;
    }
    let chat_tools = chat_tools_for(id, tools, HERMES_ACP_PARITY)?;
    let installed = bundled_files(app, b)?;
    if id == HERMES {
        rt::check_system_prompt(system_prompt)?;
    }
    let homes = homes_for_app(app)?;
    let proxy = crate::ai::proxy_for_app(app)?;
    let label = new_route_label(id)?;
    let (grant, model, local_ctx) = mint_route(app, &proxy, &label, cloud)?;
    let level = if place.read_only {
        rt::read_only_level(launch_level(app))
    } else {
        launch_level(app)
    };
    let revoke = |e: String| {
        proxy.revoke_session(&label);
        e
    };
    let route = Route {
        grant: &grant,
        model: &model,
    };
    let launch = match &installed {
        rt::Installed::Bundled { binary } if id == HERMES => rt::prepare_hermes_launch(
            &homes,
            binary,
            rt::AGENTS_LOCK_JSON,
            std::env::vars(),
            route,
            system_prompt,
        ),
        _ => rt::prepare_launch_tuned(
            &homes,
            id,
            &installed,
            rt::AGENTS_LOCK_JSON,
            std::env::vars(),
            Some(route),
            level,
            local_ctx,
        ),
    }
    .map_err(revoke)?;
    let launch = match chat_tools {
        Some(t) => launch.with_chat_tools(t),
        None => launch,
    };
    let notice = launch.notice().map(str::to_string);
    drop(grant);
    let home = homes.home(&AgentId::parse(id).map_err(|e| e.to_string())?);
    // A task's granted folder (a worktree in it when asked and it is a repository), else the
    // default workspace only with a worktree, as before.
    let (workspace, in_worktree) = match task_dir.clone() {
        Some(dir) => (Some(dir), worktree),
        None if worktree => (granted_workspace(app), true),
        None => (None, false),
    };
    let (key, work) = match workspace {
        Some(ws) => rt::open_session(&homes, launch, &ws, in_worktree)
            .map(|(k, w)| (k, Some(w)))
            .map_err(|f| revoke(describe_failure(&f)))?,
        None => rt::start_session(launch)
            .map(|k| (k, None))
            .map_err(|f| revoke(describe_failure(&f)))?,
    };
    // The route ends with the agent, whatever ends it.
    let p: Arc<ModelProxy> = proxy.clone();
    let l = label.clone();
    end_with_agent(
        rt::session(&key).map(|s| move |f| s.on_exit(f)),
        Box::new(move || p.revoke_session(&l)),
    )?;
    // Before the session is reachable from the webview: its asks are judged read-only from the first.
    if place.read_only {
        remember_read_only(&key);
    }
    // A writing task whose profile writes only in a worktree must have got one (a folder that is
    // not a repository gets none): otherwise it ends here, before any prompt.
    if task_dir.is_some()
        && !place.read_only
        && worktree
        && !matches!(work, Some(WorkDir::Worktree(_)))
    {
        let _ = rt::end_session(&key);
        forget(&key, Some(proxy.as_ref()));
        return Err("the profile lets Codex write only in its own copy of a git repository, and this folder is not one; ask for a read-only task".into());
    }
    if let Some(dir) = &task_dir {
        remember_task(
            &key,
            TaskPlace {
                dir: dir.clone(),
                write: !place.read_only,
            },
        );
    }
    // The folder was resolved once, before the start. Placing the session resolved it again: if a
    // component was swapped in between, or the grant was revoked meanwhile, the session is ended
    // here, before any prompt can reach it.
    if let Some(dir) = &task_dir {
        let again = std::fs::canonicalize(dir).ok();
        let regrant = grant_state(app).and_then(|st| {
            task_folder(
                &st,
                &dir.display().to_string(),
                !place.read_only,
                now_secs(),
            )
        });
        let inside = match work.as_ref() {
            Some(WorkDir::Worktree(w)) => w.repo_root == *dir && w.path.starts_with(dir),
            Some(WorkDir::Folder { path, .. }) => path.as_path() == dir.as_path(),
            None => false,
        };
        if again.as_deref() != Some(dir.as_path()) || regrant.is_err() || !inside {
            let _ = rt::end_session(&key);
            forget(&key, Some(proxy.as_ref()));
            return Err(format!(
                "{} changed or lost its grant while Codex was starting; the session was ended{}",
                dir.display(),
                regrant.err().map(|e| format!(" ({e})")).unwrap_or_default()
            ));
        }
    }
    // 0.6.4 (lead decision 1a): when the session began, so a command that runs a file changed
    // since then asks (`hic::edits`).
    crate::lanes::l2::hic::edits::begin(&key, crate::lanes::l2::hic::edits::now_ms());
    opened().insert(
        key.clone(),
        Opened {
            route_label: label.clone(),
            cloud,
        },
    );
    let (work_path, branch, work_reason) = work_of(work.as_ref(), &home);
    Ok(SessionOpened {
        session_id: key,
        runtime_id: id.into(),
        model,
        cloud,
        work_path,
        branch,
        work_reason,
        notice,
    })
}

/// `agent_runtimes_list`: the harness picker's rows. Data source: `release/agents.lock.json` and
/// whether Core's bundled agent files are present.
/// Data source: `release/agents.lock.json` (compiled in), Core's launch table (`BUNDLED`) and the
/// bundled agents' files in the app (externalBins and resources).
#[tauri::command]
pub async fn agent_runtimes_list(app: tauri::AppHandle) -> Result<Vec<RuntimeInfo>, String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        runtimes_from_lock(rt::AGENTS_LOCK_JSON, &|b| found_in_app(&app, b))
    })
    .await
}

/// `agent_session_new { runtimeId, systemPrompt, cloud, worktree, tools }`: start an ACP session
/// with a bundled runtime from Core's launch table (`BUNDLED`). Blocks until the agent answered
/// `initialize` and `session/new`. `systemPrompt` is Hermes's; goose and Codex keep their own.
/// `tools` (Hermes only, ACP-061 A61-3b): the chat's tool list, offered as `chat__*` gateway tools.
/// `folder` and `readOnly` (0.6.3, Hermes's `codex_task`): the session works in that folder, which
/// must be inside the member's active folder grant (for writing too unless `readOnly`), and a
/// read-only session launches at HIC-1 at most with every write ask refused by Core.
/// Data source: the agent process's ACP stdio through Core's host, the model proxy, the grant store,
/// and the chat's tool list from the webview (`annotatedAgentTools()`).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn agent_session_new(
    app: tauri::AppHandle,
    runtime_id: String,
    system_prompt: String,
    cloud: bool,
    worktree: bool,
    tools: Option<Value>,
    folder: Option<String>,
    read_only: Option<bool>,
) -> Result<SessionOpened, String> {
    acp_chat_on()?;
    let place = Placement {
        folder,
        read_only: read_only.unwrap_or(false),
    };
    crate::blocking::off_main(move || {
        open_agent(
            &app,
            &runtime_id,
            &system_prompt,
            cloud,
            worktree,
            tools.as_ref(),
            &place,
        )
    })
    .await
}

/// `agent_session_tool_result { sessionId, callId, status, content }` (ACP-061 A61-3b): the
/// webview's answer to a `core_tool_call` event of a session this module opened; `status` is ok,
/// denied or error. Refused for a call that is not waiting.
/// Data source: the webview's run of the chat tool; the gateway's waiting call (`chat_tools.rs`).
#[tauri::command]
pub async fn agent_session_tool_result(
    session_id: String,
    call_id: String,
    status: String,
    content: String,
) -> Result<(), String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        opened_session(&session_id)?;
        super::gateway_sessions::answer_chat_tool(&session_id, &call_id, &status, &content)
    })
    .await
}

/// `agent_session_prompt { sessionId, text }`: one member turn; resolves with its stop reason
/// (`end_turn`, `cancelled`, ...). A cloud session's turn starts only while remote sends are allowed.
/// Data source: the agent process's ACP stdio (`session/prompt`) through Core's host.
#[tauri::command]
pub async fn agent_session_prompt(
    app: tauri::AppHandle,
    session_id: String,
    text: String,
) -> Result<Value, String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        let o = opened_session(&session_id)?;
        // 0.6.3 (#1872 follow-up): a task whose folder lost its grant ends before another turn.
        if let Some(why) = task_grant_lost_now(&session_id) {
            let _ = rt::end_session(&session_id);
            forget(&session_id, crate::ai::proxy_for_app(&app).ok().as_deref());
            return Err(format!("{why}; the session was ended"));
        }
        if o.cloud {
            let route_dir = crate::chat_route::route_dir(&app)?;
            crate::chat_route::remote_chat_allowed(&route_dir)?;
        }
        let blocks = prompt_blocks(&text)?;
        let s = rt::session(&session_id).ok_or("the agent session has ended")?;
        let stop = s.prompt(blocks)?;
        Ok(json!({ "stopReason": stop }))
    })
    .await
}

/// 0.6.3 (AI-6): Stop for one session. `cancel` sends `session/cancel` (when the session is
/// live); then every approval card the session still has open is closed, whatever `cancel`
/// returned, so the agent's waiting requests are answered `cancelled` (ACP: a client that sends
/// `session/cancel` answers every pending permission request `cancelled`) and a later Approve
/// finds no card. Returns `cancel`'s result.
pub(crate) fn stop_session_turn(
    session_id: &str,
    cards: &super::acp_permission::Cards,
    cancel: Option<Box<dyn FnOnce() -> Result<(), String> + '_>>,
) -> Result<(), String> {
    let sent = cancel.map_or(Ok(()), |c| c());
    cards.close_session(session_id);
    sent
}

/// `agent_session_cancel { sessionId }`: Stop. `session/cancel`, then the agent's process group is
/// killed if the turn has not ended within the grace. The session's open approval cards close
/// (0.6.3 AI-6, [`stop_session_turn`]).
/// Data source: the agent process's ACP stdio (`session/cancel`), its process group, and Core's
/// in-memory card list (`acp_permission::Cards`).
#[tauri::command]
pub async fn agent_session_cancel(session_id: String) -> Result<(), String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        opened_session(&session_id)?;
        let live = rt::session(&session_id);
        stop_session_turn(
            &session_id,
            &super::acp_permission::cards(),
            live.map(|s| -> Box<dyn FnOnce() -> Result<(), String>> {
                Box::new(move || s.cancel())
            }),
        )
    })
    .await
}

/// `agent_session_events { sessionId, after, waitMs }`: the events after `after` (long-poll, the
/// same contract as `hermes_session_events`), and the newest sequence number.
/// Data source: the session's event log in Core's ACP host (the agent's `session/update`).
#[tauri::command]
pub async fn agent_session_events(
    session_id: String,
    after: u64,
    wait_ms: u64,
) -> Result<Value, String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        opened_session(&session_id)?;
        let s = rt::session(&session_id).ok_or("the agent session has ended")?;
        let (events, last) = s.events(after, clamp_wait(wait_ms));
        Ok(json!({ "events": events, "lastSeq": last }))
    })
    .await
}

/// What closing a session did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionClosed {
    pub closed: bool,
    pub worktree: Option<WorktreeClose>,
}

/// One live ACP session, for the app's session switcher.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSession {
    /// The id every `agent_session_*` command takes.
    pub session_id: String,
    /// The agent that runs it (`goose`, `codex`, `hermes`, ...).
    pub runtime_id: String,
}

/// The switcher's rows for live session keys: the agent id is the key up to its first `:`.
pub fn live_session_rows(keys: Vec<String>) -> Vec<LiveSession> {
    keys.into_iter()
        .map(|k| LiveSession {
            runtime_id: k.split(':').next().unwrap_or_default().to_string(),
            session_id: k,
        })
        .collect()
}

/// `agent_session_list`: the live ACP sessions core holds (many at once), sorted by id.
/// Data source: Core's ACP host (its in-memory session table).
#[tauri::command]
pub fn agent_session_list() -> Result<Vec<LiveSession>, String> {
    acp_chat_on()?;
    Ok(live_session_rows(rt::live_session_keys()))
}

/// `agent_session_close { sessionId }`: stop the agent, revoke the route, and close the worktree
/// (kept, with its branch named, when it holds work).
/// Data source: Core's ACP host, the model proxy and the session's git worktree.
#[tauri::command]
pub async fn agent_session_close(
    app: tauri::AppHandle,
    session_id: String,
) -> Result<SessionClosed, String> {
    acp_chat_on()?;
    crate::blocking::off_main(move || {
        opened_session(&session_id)?;
        let proxy = crate::ai::proxy_for_app(&app).ok();
        let ended = rt::end_session(&session_id);
        forget(&session_id, proxy.as_deref());
        let worktree = match &ended {
            Some(Ok(Some(c))) => Some(WorktreeClose {
                session: session_id.clone(),
                outcome: WorktreeOutcome::of(Ok(c.clone())),
            }),
            Some(Err(e)) => Some(WorktreeClose {
                session: session_id.clone(),
                outcome: WorktreeOutcome::of(Err(e.clone())),
            }),
            _ => None,
        };
        Ok(SessionClosed {
            closed: ended.is_some(),
            worktree,
        })
    })
    .await
}

#[cfg(test)]
#[path = "acp_chat_tests.rs"]
mod tests;
