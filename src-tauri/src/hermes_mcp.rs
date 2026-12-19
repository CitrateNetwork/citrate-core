//! HUP-S4.3 — the MCP servers Hermes may use: mem-mcp (the member's local memory graph) and
//! CitrateScan (the public explorer), configured through the S4.1 MCP host's allowlist file.
//!
//! citrate-agent-runtime's `agent-mcp-host` reads the file named by `CITRATE_HERMES_MCP` once, at
//! sidecar start; unset means no MCP at all. Core owns that file: it renders it from the member's
//! settings ([`McpSettings`]), writes it `0600` next to the Hermes bearer file, and the Hermes
//! manager passes its path to the child only while it exists ([`crate::hermes`] `build_spec`).
//!
//! Servers:
//! - `scan`: CitrateScan's MCP endpoint (`{EXPLORER_BASE}/api/mcp`), HTTP, read-only tools.
//! - `mem`: the citrate-core executable itself run as [`crate::mem_mcp_bridge`] (stdio), which
//!   relays to the local mem-mcp socket and offers only the read tools.
//! - `node` (HUP-S4.1 / S4.2 / S8.5, US-4.1 AC1): this node's own MCP server ([`crate::node_mcp`])
//!   through the stdio shim (`citrate-core --mcp-stdio`), with a connect token core mints for
//!   Hermes at each start under the reserved label [`HERMES_NODE_TOKEN_LABEL`]. The token is held
//!   only as a hash, in memory ([`crate::node_mcp::NodeMcpState::hermes_token`]); its plaintext
//!   reaches the sidecar only through this 0600 file, which is rewritten at every start. Offered
//!   only while the node's MCP server is on. The server binds the token to the first shim process
//!   that presents it (a per-process value the shim keeps in memory only): any other presenter of
//!   the same token has the read tools only and is not shown as Hermes
//!   (`node_mcp_token::TokenStore::verify_held`). Every Hermes start issues a new token
//!   ([`sync_for_start`]).
//!
//! `mem` and `scan` set `allow_write_tools = false`. `node` follows [`HERMES_NODE_WRITE_TOOLS`]
//! (on, by the owner's decisions D-5, L1-Q1 and F-27 and the signed record
//! `release/signoffs/HERMES_NODE_WRITE_TOOLS.json`), which also sets the scope of Hermes's
//! connect token on the server. The write tools never act on their own: the HIC gate
//! (`lanes::l1::node_write_gate`) refuses each at HIC-0 or for a quarantined session, and
//! otherwise each becomes a request the member approves in the app, and a transaction or deploy
//! goes through the SignatureCeremony (a faucet request, once approved, still runs only under
//! the member's own faucet grant in Settings). MCP output is always
//! untrusted to the loop, so the first MCP result taints the session and every effectful call
//! after it also needs the member's decision on the sidecar's MCP approval card first.
//!
//! Every server defaults to OFF ([`McpSettings::default`]). Owner 2026-11-14: on for new installs
//! only. A real first run writes `node: true` through `hermes_setup`; an
//! upgraded install keeps everything off until the member turns it on ("Turn on node tools" on
//! the Agent page's Setup card, or Hermes › Controls). `mem` and `scan` stay off for everyone.
//! The node entry's write tools follow [`HERMES_NODE_WRITE_TOOLS`] (signed off, on).
//!
//! Keyless (Rule 3): nothing here holds a key or signs.

use crate::secret::SecretString;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The environment variable the sidecar's MCP host reads (agent-mcp-host `MCP_CONFIG_ENV`).
pub const MCP_CONFIG_ENV: &str = "CITRATE_HERMES_MCP";

/// CitrateScan's MCP endpoint, on the same pinned explorer host the wallet activity read uses.
pub const SCAN_MCP_URL: &str = "https://explorer.citrate.ai/api/mcp";

/// Per-call deadline handed to the host for both servers (ms).
const CALL_TIMEOUT_MS: u64 = 30_000;

/// The member's choices. All off by default; owner 2026-11-14: `node` on for new installs only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSettings {
    /// Offer the local memory graph's read tools to Hermes over MCP.
    #[serde(default)]
    pub mem: bool,
    /// Offer CitrateScan's read-only explorer tools to Hermes over MCP.
    #[serde(default)]
    pub scan: bool,
    /// HUP-S4.1: offer this node's own MCP server to Hermes (reads, and writes that wait for the
    /// member's approval in the app).
    #[serde(default)]
    pub node: bool,
}

/// The label of the connect token core mints for Hermes's own use of the node MCP server. Members
/// cannot issue a token with this label, so no other client can appear as Hermes on a card.
pub const HERMES_NODE_TOKEN_LABEL: &str = "Hermes (built-in)";

/// Whether Hermes is offered the node server's write tools. On: the owner's decisions D-5
/// (propose-only from HIC-1), L1-Q1 (all of them) and F-27 (agents start loose), with the record
/// `release/signoffs/HERMES_NODE_WRITE_TOOLS.json` signed by the owner and the security lead
/// (`flags_tests` refuses this value without it). This one switch drives both sides: the
/// sidecar's allowlist entry (`allow_write_tools`) and the scope of Hermes's connect token (a
/// read-only token is not offered, and may not call, any write tool, whatever the sidecar does).
// @flag HERMES_NODE_WRITE_TOOLS
pub const HERMES_NODE_WRITE_TOOLS: bool = true;

/// The name of the built-in node entry (reserved for user-added servers in agent-mcp-host).
pub const NODE_SERVER_NAME: &str = "node";
/// The environment the stdio shim reads its connect token and port from.
pub const NODE_TOKEN_ENV: &str = "CITRATE_NODE_MCP_TOKEN";
pub const NODE_PORT_ENV: &str = "CITRATE_NODE_MCP_PORT";

/// Where the node entry runs: this executable as the stdio shim, the node server's loopback port,
/// and the connect token minted for Hermes.
/// The token is a [`SecretString`]: wiped on drop, never printed by `Debug`.
#[derive(Clone, Debug)]
pub struct NodeTarget {
    pub exe: PathBuf,
    pub port: u16,
    pub token: SecretString,
}

/// Where the memory bridge runs: this executable, pointed at the mem-mcp socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemBridgeTarget {
    pub exe: PathBuf,
    pub socket: PathBuf,
    /// HUP-S3.4 (fan-out 7): the learned-memory ledger, so the bridge leaves unresolved learned
    /// memories out of what Hermes recalls.
    pub ledger: Option<PathBuf>,
}

/// The allowlist file inside the Hermes data dir.
pub fn config_path(dir: &Path) -> PathBuf {
    dir.join("mcp.json")
}

/// The persisted settings inside the Hermes data dir.
pub fn settings_path(dir: &Path) -> PathBuf {
    dir.join("mcp-settings.json")
}

/// Render the allowlist (agent-mcp-host JSON shape) or `None` when no server is configured.
pub fn render_config(
    settings: &McpSettings,
    mem: Option<&MemBridgeTarget>,
    node: Option<&NodeTarget>,
) -> Option<Value> {
    let mut servers: Vec<Value> = Vec::new();
    if settings.mem {
        if let Some(t) = mem.filter(|t| t.exe.is_absolute()) {
            servers.push(json!({
                "name": "mem",
                "transport": "stdio",
                "command": t.exe.to_string_lossy(),
                "args": mem_bridge_args(t),
                "timeout_ms": CALL_TIMEOUT_MS,
                "allow_write_tools": false,
            }));
        }
    }
    if settings.scan {
        servers.push(json!({
            "name": "scan",
            "transport": "http",
            "url": SCAN_MCP_URL,
            "timeout_ms": CALL_TIMEOUT_MS,
            "allow_write_tools": false,
        }));
    }
    if settings.node {
        if let Some(t) = node.filter(|t| t.exe.is_absolute() && !t.token.expose().is_empty()) {
            servers.push(json!({
                "name": NODE_SERVER_NAME,
                "transport": "stdio",
                "command": t.exe.to_string_lossy(),
                "args": [crate::node_mcp_http::STDIO_FLAG],
                "env": { NODE_TOKEN_ENV: t.token.expose(), NODE_PORT_ENV: t.port.to_string() },
                "timeout_ms": CALL_TIMEOUT_MS,
                // Signed off (release/signoffs/HERMES_NODE_WRITE_TOOLS.json): every write is
                // gated by HIC and becomes a request the member approves (card or ceremony).
                "allow_write_tools": HERMES_NODE_WRITE_TOOLS,
            }));
        }
    }
    (!servers.is_empty()).then(|| json!({ "servers": servers }))
}

/// #681 review: whether the allowlist `v` gives the name [`NODE_SERVER_NAME`] to exactly one
/// server, and that server is core's own node entry as [`render_config`] writes it: stdio, run as
/// `core_exe` with [`crate::node_mcp_http::STDIO_FLAG`]. A member's server can never be named
/// `node` (`mcp_servers` reserves it), but the deploy-claim check trusts the registration, not the
/// name, so a second or different `node` entry means no.
pub fn node_entry_is_core(v: &Value, core_exe: &Path) -> bool {
    let Some(servers) = v.get("servers").and_then(Value::as_array) else {
        return false;
    };
    let mut named = servers
        .iter()
        .filter(|s| s.get("name").and_then(Value::as_str) == Some(NODE_SERVER_NAME));
    let (Some(entry), None) = (named.next(), named.next()) else {
        return false;
    };
    entry.get("transport").and_then(Value::as_str) == Some("stdio")
        && entry.get("command").and_then(Value::as_str).map(Path::new) == Some(core_exe)
        && entry
            .get("args")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            == Some(crate::node_mcp_http::STDIO_FLAG)
}

/// [`node_entry_is_core`] for the allowlist file at `path` (the one Hermes is started with).
/// No file, or one that cannot be read, is no. The file can hold secrets: it is read into a
/// wiping buffer.
pub fn node_entry_in_file(path: Option<&Path>, core_exe: &Path) -> bool {
    let Some(text) = path.and_then(|p| std::fs::read_to_string(p).ok()) else {
        return false;
    };
    let text = zeroize::Zeroizing::new(text);
    serde_json::from_str::<Value>(&text).is_ok_and(|v| node_entry_is_core(&v, core_exe))
}

/// #681 review: whether the running Hermes's `node` MCP server is core's own node entry. The chat
/// view takes that server's results as deploy evidence only when this says so. Async (it only
/// reads a flag the manager set at start), so it never runs on the main thread.
#[tauri::command]
pub async fn hermes_node_mcp_trusted() -> bool {
    crate::hermes::running_manager().is_some_and(|m| m.node_server_is_core())
}

/// The temp file [`write_private`] writes before renaming it over `path`.
pub(crate) fn temp_path(path: &Path) -> PathBuf {
    path.with_extension("json.tmp")
}

/// Write `bytes` to `path` atomically: a `0600` temp file, synced, renamed over it. The temp file
/// may hold secrets, so it is removed on every error path after it was created (a kill in between
/// is covered by the sweeps of `mcp_servers::sweep_runtime_files`).
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = temp_path(path);
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    let written = f
        .write_all(bytes)
        .and_then(|()| f.sync_all())
        .and_then(|()| {
            drop(f);
            std::fs::rename(&tmp, path)
        });
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// HUP-S4.3 + S4.4: the allowlist the child gets when the member has servers on (joined with the
/// built-in ones, which come first). RC52 P-9a: it holds those servers' env values, taken from the
/// keychain, so it exists only around a spawn ([`spawn_file_watch`]).
pub const EFFECTIVE_FILE: &str = "mcp-effective.json";

/// How often the spawn-time allowlist is checked for removal while the child runs.
pub const SPAWN_FILE_CHECK: std::time::Duration = std::time::Duration::from_millis(500);

/// HUP-S4.3 + S4.4: the one allowlist the sidecar reads (its MCP host reads exactly one file).
/// No built-in file and no member server on: `None` (no MCP). Built-in servers only: that file as
/// is. Member servers on: [`EFFECTIVE_FILE`] (0600), written now with the built-in servers and the
/// members' servers with their env values from the keychain. If anything cannot be read, nothing
/// is passed (fail closed). A spawn-time file left from an earlier start is removed whenever it is
/// not needed.
pub fn effective_allowlist(
    builtin: Option<&Path>,
    user: Option<&crate::mcp_servers::McpStore>,
) -> Option<PathBuf> {
    let dir = builtin
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| user.map(|u| u.dir().to_path_buf()));
    let joined = dir.as_ref().map(|d| d.join(EFFECTIVE_FILE));
    let drop_joined = || {
        if let Some(j) = &joined {
            let _ = std::fs::remove_file(j);
        }
    };
    let members_on = match user.map(|u| u.load()) {
        None => false,
        // Only the servers the sidecar itself starts: one that signs in is the gateway's.
        Some(Ok(reg)) => crate::mcp_servers::sidecar_servers(&reg).next().is_some(),
        Some(Err(e)) => {
            eprintln!("hermes: {e}; Hermes starts without MCP servers");
            drop_joined();
            return None;
        }
    };
    let b = builtin.filter(|p| p.is_file());
    match (b, members_on, user, joined.clone()) {
        (None, false, _, _) => {
            drop_joined();
            None
        }
        (Some(only), false, _, _) => {
            drop_joined();
            Some(only.to_path_buf())
        }
        (b, true, Some(store), Some(path)) => match write_spawn_file(b, store, &path) {
            Ok(()) => Some(path),
            Err(e) => {
                eprintln!("hermes: could not write the MCP allowlist ({e}); Hermes starts without MCP servers");
                drop_joined();
                None
            }
        },
        _ => {
            drop_joined();
            None
        }
    }
}

/// Whether `path` is the spawn-time allowlist of `store` (the one that holds env values).
pub fn is_spawn_file(path: &Path, store: &crate::mcp_servers::McpStore) -> bool {
    path == store.dir().join(EFFECTIVE_FILE)
}

/// Write [`EFFECTIVE_FILE`] at `dest`: the built-in servers, then the member's enabled, reviewed
/// servers with their env values from the keychain (an empty list when none is left).
pub fn write_spawn_file(
    builtin: Option<&Path>,
    store: &crate::mcp_servers::McpStore,
    dest: &Path,
) -> Result<(), String> {
    let builtin_servers: Vec<Value> = match builtin.filter(|p| p.is_file()) {
        None => Vec::new(),
        Some(p) => std::fs::read_to_string(p)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("servers")?.as_array().cloned())
            .ok_or_else(|| "the built-in MCP allowlist could not be read".to_string())?,
    };
    let reg = store.load()?;
    let text = crate::mcp_servers::runtime_allowlist_json(&reg, store.secrets(), &builtin_servers)?
        .unwrap_or_else(|| zeroize::Zeroizing::new("{\"servers\":[]}".to_string()));
    write_private(dest, text.as_bytes()).map_err(|e| e.kind().to_string())
}

/// RC52 P-9a: the child watch for a spawn-time allowlist at `path`. All three hooks run on the
/// supervisor's monitor thread, so they never race each other:
/// - `prepare` (right before every spawn attempt) writes it, so a restart still gets the member's
///   servers;
/// - `observe` (while the child runs) removes it once `/health` answers: the sidecar loads its MCP
///   allowlist before it binds its control port, so by then it has been read;
/// - `ended` (after every end, including a failed spawn and the last crash before the supervisor
///   gives up) removes it.
///
/// `HermesManager::stop` and the app-start sweep remove it too. `browser` (the managed-browser
/// watch) keeps its own hooks.
pub fn spawn_file_watch(
    browser: Option<crate::supervisor::ChildWatch>,
    path: PathBuf,
    builtin: Option<PathBuf>,
    store: crate::mcp_servers::McpStore,
    healthy: std::sync::Arc<dyn Fn() -> bool + Send + Sync>,
) -> crate::supervisor::ChildWatch {
    let interval = browser.as_ref().map_or(SPAWN_FILE_CHECK, |b| b.interval);
    let (b_observe, b_ended) = match &browser {
        Some(b) => (Some(b.observe.clone()), Some(b.ended.clone())),
        None => (None, None),
    };
    let observe_path = path.clone();
    let ended_path = path.clone();
    crate::supervisor::ChildWatch {
        interval,
        observe: std::sync::Arc::new(move |pid| {
            if let Some(o) = &b_observe {
                o(pid);
            }
            if observe_path.exists() && healthy() {
                let _ = std::fs::remove_file(&observe_path);
            }
        }),
        ended: std::sync::Arc::new(move || {
            if let Some(e) = &b_ended {
                e();
            }
            let _ = std::fs::remove_file(&ended_path);
        }),
        prepare: Some(std::sync::Arc::new(move || {
            if let Err(e) = write_spawn_file(builtin.as_deref(), &store, &path) {
                eprintln!("hermes: could not write the MCP allowlist ({e}); Hermes starts without MCP servers");
                let _ = std::fs::remove_file(&path);
            }
        })),
    }
}

/// Write (or remove) the allowlist so it matches `settings`. Returns the path when a file exists.
pub fn sync_config_file(
    dir: &Path,
    settings: &McpSettings,
    mem: Option<&MemBridgeTarget>,
    node: Option<&NodeTarget>,
) -> std::io::Result<Option<PathBuf>> {
    let path = config_path(dir);
    match render_config(settings, mem, node) {
        Some(cfg) => {
            std::fs::create_dir_all(dir)?;
            let text = serde_json::to_vec_pretty(&cfg).map_err(std::io::Error::other)?;
            write_private(&path, &text)?;
            Ok(Some(path))
        }
        None => {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
            Ok(None)
        }
    }
}

/// Load the settings; a missing or unreadable file is the default (both off).
pub fn load_settings(dir: &Path) -> McpSettings {
    std::fs::read_to_string(settings_path(dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_settings(dir: &Path, s: &McpSettings) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let text = serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?;
    write_private(&settings_path(dir), &text)
}

/// One row of the settings view.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpServerView {
    pub name: String,
    pub label: String,
    pub transport: String,
    pub enabled: bool,
    /// Whether core can configure it on this machine right now.
    pub available: bool,
    pub detail: String,
}

/// What the Agent surface shows.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpView {
    pub settings: McpSettings,
    pub servers: Vec<McpServerView>,
    /// Whether an allowlist file is in place for the next sidecar start.
    pub config_written: bool,
    /// The sidecar is running and reads the file only at start: restart Hermes to apply.
    pub restart_required: bool,
}

/// The node token in the allowlist file Hermes was last given, if any (so a still-live token is
/// kept instead of cutting a running Hermes off).
pub fn current_node_token(dir: &Path) -> Option<SecretString> {
    // The file holds the token: read it into a wiping buffer.
    let text = zeroize::Zeroizing::new(std::fs::read_to_string(config_path(dir)).ok()?);
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("servers")?
        .as_array()?
        .iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some(NODE_SERVER_NAME))?
        .pointer(&format!("/env/{NODE_TOKEN_ENV}"))?
        .as_str()
        .map(|t| SecretString::new(t.to_string()))
}

pub fn build_view(
    settings: &McpSettings,
    mem: Option<&MemBridgeTarget>,
    node_available: bool,
    config_written: bool,
    running: bool,
) -> McpView {
    let mem_ok = mem.is_some_and(|t| t.exe.is_absolute());
    McpView {
        settings: *settings,
        servers: vec![
            McpServerView {
                name: "mem".into(),
                label: "Your memory graph".into(),
                transport: "stdio".into(),
                enabled: settings.mem,
                available: mem_ok,
                detail: if mem_ok {
                    "Read-only memory tools (recall, search, neighbors, as-of, verify, critique, analogy). Writes stay behind your approval.".into()
                } else {
                    "The memory bridge is not available on this machine right now, so it will not be configured.".into()
                },
            },
            McpServerView {
                name: "scan".into(),
                label: "CitrateScan explorer".into(),
                transport: "http".into(),
                enabled: settings.scan,
                available: true,
                detail: "Read-only public chain tools from explorer.citrate.ai, including verified contract source. Addresses Hermes looks up are sent to the explorer.".into(),
            },
            McpServerView {
                name: NODE_SERVER_NAME.into(),
                label: "This node".into(),
                transport: "stdio".into(),
                enabled: settings.node,
                available: node_available,
                detail: if node_available {
                    if HERMES_NODE_WRITE_TOOLS {
                        "Your node's MCP server: chain, wallet and cluster reads answer at once. A transaction, a deploy, a faucet top-up, a pin, a cluster or invite change waits for your approval in the app, and a transaction or deploy is signed only through the signature ceremony. The deploy-gas faucet is retired on this network, so a faucet top-up sends nothing; SALT comes from the Daily SALT card in the Wallet. Hermes gets its own connect token, renewed at each start.".into()
                    } else {
                        "Read-only tools from your node's MCP server: chain and DAG status, contract reads, precompiles, your devices, groups and clusters. Hermes gets its own read-only connect token, renewed at each start.".into()
                    }
                } else {
                    "Turn on the node's MCP server first (Settings, API endpoints & keys).".into()
                },
            },
        ],
        config_written,
        restart_required: running,
    }
}

// ---------------------------------------------------------------------------
// App wiring.
// ---------------------------------------------------------------------------

/// The Hermes data dir (the same dir `hermes.rs` keeps the bearer file in).
pub fn hermes_dir<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    Ok(app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("hermes"))
}

/// The bridge's argv: the flag, the socket, and the ledger when there is one.
fn mem_bridge_args(t: &MemBridgeTarget) -> Vec<String> {
    let mut args = vec![
        crate::mem_mcp_bridge::BRIDGE_FLAG.to_string(),
        t.socket.to_string_lossy().into_owned(),
    ];
    if let Some(l) = &t.ledger {
        args.push(l.to_string_lossy().into_owned());
    }
    args
}

/// This executable + the managed memory daemon's socket, when both resolve.
fn mem_target<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<MemBridgeTarget> {
    use tauri::Manager;
    let exe = std::env::current_exe().ok()?;
    let socket = app
        .try_state::<crate::memory::MemoryState>()?
        .0
        .socket_path()
        .clone();
    let ledger = crate::hermes_learn::ledger_path(app).ok();
    Some(MemBridgeTarget {
        exe,
        socket,
        ledger,
    })
}

/// HUP-S4.1: the node entry's target when the member turned it on and the node's MCP server is
/// on; otherwise every Hermes token is revoked and there is none.
fn node_target<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    dir: &Path,
    settings: &McpSettings,
    for_start: bool,
) -> Option<NodeTarget> {
    use tauri::Manager;
    let node = app.try_state::<crate::node_mcp::NodeMcpState>()?;
    if !(settings.node && node.enabled()) {
        node.revoke_hermes_tokens();
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    // A start gets a new token: the server binds a token to the first shim process that presents
    // it (`node_mcp_token::TokenStore::holder_scope`), and a start runs a new shim. A settings
    // change while Hermes runs keeps the live token, and with it the running shim's binding.
    let current = if for_start {
        None
    } else {
        current_node_token(dir)
    };
    match node.hermes_token(current.as_ref().map(SecretString::expose)) {
        Ok(token) => Some(NodeTarget {
            exe,
            port: node.bound_port(),
            token,
        }),
        Err(e) => {
            eprintln!("hermes: no connect token for the node entry ({e}); it is left out");
            None
        }
    }
}

fn node_available<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    use tauri::Manager;
    app.try_state::<crate::node_mcp::NodeMcpState>()
        .is_some_and(|n| n.enabled())
}

/// Bring the allowlist file in line with the saved settings while Hermes may be running (a
/// settings change): a live node token is kept, so the running Hermes is not cut off.
pub fn sync_for_app<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<Option<PathBuf>, String> {
    sync(app, false)
}

/// [`sync_for_app`] right before a Hermes start (Hermes is stopped): the node entry gets a newly
/// issued token, and every earlier one is revoked, so the shim this start runs is the token's
/// first holder.
pub fn sync_for_start<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<Option<PathBuf>, String> {
    sync(app, true)
}

fn sync<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    for_start: bool,
) -> Result<Option<PathBuf>, String> {
    let dir = hermes_dir(app)?;
    let settings = load_settings(&dir);
    let node = node_target(app, &dir, &settings, for_start);
    sync_config_file(&dir, &settings, mem_target(app).as_ref(), node.as_ref())
        .map_err(|e| e.to_string())
}

fn view_for_app<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<McpView, String> {
    let dir = hermes_dir(app)?;
    let settings = load_settings(&dir);
    let target = mem_target(app);
    Ok(build_view(
        &settings,
        target.as_ref(),
        node_available(app),
        config_path(&dir).is_file(),
        crate::hermes::sidecar_running(),
    ))
}

/// The Hermes MCP settings view.
#[tauri::command]
pub async fn hermes_mcp_settings(app_h: tauri::AppHandle) -> Result<McpView, String> {
    crate::blocking::off_main(move || hermes_mcp_settings_sync(app_h.clone())).await
}

/// Blocking body of [`hermes_mcp_settings`]; reached only through [`crate::blocking::off_main`].
pub fn hermes_mcp_settings_sync(app: tauri::AppHandle) -> Result<McpView, String> {
    view_for_app(&app)
}

/// Save the member's MCP choices and rewrite the allowlist for the next Hermes start.
#[tauri::command]
pub async fn hermes_mcp_set(
    app_h: tauri::AppHandle,
    settings: McpSettings,
) -> Result<McpView, String> {
    crate::blocking::off_main(move || hermes_mcp_set_sync(app_h.clone(), settings)).await
}

/// Blocking body of [`hermes_mcp_set`]; reached only through [`crate::blocking::off_main`].
pub fn hermes_mcp_set_sync(
    app: tauri::AppHandle,
    settings: McpSettings,
) -> Result<McpView, String> {
    let dir = hermes_dir(&app)?;
    save_settings(&dir, &settings).map_err(|e| e.to_string())?;
    sync_for_app(&app)?;
    view_for_app(&app)
}

#[cfg(test)]
mod tests {
    include!("hermes_mcp_tests.rs");
}
