//! L2-WP15 part 2a (planset v060, lanes/L2_HIC_SANDBOX_DEPLOY.md WP15, AR-E3.1, F-6): **the anvil
//! process Core starts** for the local devnet, and the `devnet_status`, `devnet_start`,
//! `devnet_stop` and `devnet_reset` commands. Part 1 (`devnet.rs`, #1254) holds the guard rails;
//! part 2b adds `devnet_deploy` / `devnet_call` as commands and agent tools.
//!
//! **Data source (Rule 7):** the anvil binary found on the contract toolchain's search path
//! (`forge_toolchain::search_path`: installed components first, then the member's Foundry folder,
//! then the system folders; "not found" is said as it is), the process this module starts, and its
//! JSON-RPC (`eth_chainId`) for readiness.
//!
//! What starts: `anvil --host 127.0.0.1 --port <free port> --chain-id 31337 --state
//! <app data>/devnet/state.json`. Never a fork URL, never another host, never another chain id, so
//! the devnet cannot reach or impersonate chain 40204. It is ready when `eth_chainId` answers 31337
//! through `devnet::check_devnet_chain` (which refuses 40204 and anything else); anything else stops
//! it again. Core holds no key: anvil's own unlocked dev accounts send (part 1).
//!
//! Stop is SIGTERM, then SIGKILL after a grace (`supervisor::terminate_unsupervised`), so anvil can
//! write its state file; reset stops it and removes that file. App quit stops it (L2's `on_exit`
//! hook), and stop is safe to call twice. Precompile-using contracts do not run on anvil (part 1).
#![cfg_attr(not(test), allow(dead_code))]

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::devnet::{
    check_devnet_chain, find_anvil, parse_devnet_url, AnvilState, DevnetRpc, DevnetUrl,
    UreqDevnetRpc, DEVNET_CHAIN_ID,
};

/// The folder under app data that holds the devnet's state and log.
pub const DEVNET_DIR: &str = "devnet";
pub const STATE_FILE: &str = "state.json";
/// L0-WP04b: the pid of the running anvil, for the startup sweep of a crash leftover
/// (`owned_cleanup::sweep_devnet_anvil`). Written at start, removed at stop and on a failed start.
pub const PID_FILE: &str = "anvil.pid";
const LOG_FILE: &str = "anvil.log";
/// How long anvil may take to answer `eth_chainId` after it starts. With a failed start's
/// SIGTERM grace this stays inside the webview's 12 s invoke deadline for most starts (review
/// R1 on #1423); anvil answers in well under a second.
pub const READY_WAIT: Duration = Duration::from_secs(6);
const READY_POLL: Duration = Duration::from_millis(150);
/// How long anvil gets to write its state after SIGTERM.
pub const STOP_GRACE: Duration = Duration::from_secs(4);
/// The only environment anvil gets (review R1 on #1423): nothing of the app's own, so no token or
/// key variable reaches it. The OS's home and temp folder variables only, when set
/// ([`ANVIL_ENV_UNIX`], [`ANVIL_ENV_WINDOWS`]).
#[cfg(not(windows))]
pub const ANVIL_ENV: &[&str] = ANVIL_ENV_UNIX;
#[cfg(windows)]
pub const ANVIL_ENV: &[&str] = ANVIL_ENV_WINDOWS;
/// Unix: HOME and TMPDIR.
pub const ANVIL_ENV_UNIX: &[&str] = &["HOME", "TMPDIR"];
/// Windows (review J2 on #1441): a child with no `SystemRoot` cannot start Winsock, so anvil could
/// not bind its RPC; TEMP, TMP and USERPROFILE are Windows' names for the folders anvil uses.
pub const ANVIL_ENV_WINDOWS: &[&str] = &["SystemRoot", "TEMP", "TMP", "USERPROFILE"];

/// anvil's arguments. Only loopback, only 31337, no fork.
pub fn anvil_args(port: u16, state_file: &Path) -> Vec<OsString> {
    vec![
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string().into(),
        "--chain-id".into(),
        DEVNET_CHAIN_ID.to_string().into(),
        "--state".into(),
        state_file.as_os_str().to_owned(),
    ]
}

/// A loopback port nothing listens on right now.
pub fn free_loopback_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("no free loopback port for the devnet: {e}"))?;
    l.local_addr()
        .map(|a| a.port())
        .map_err(|e| format!("no free loopback port for the devnet: {e}"))
}

/// What the devnet is doing, for Settings and the agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevnetStatus {
    pub anvil_found: bool,
    /// Where anvil is, or why the devnet cannot start.
    pub anvil: String,
    pub running: bool,
    /// The devnet's RPC while it runs.
    pub url: Option<String>,
    pub chain_id: u64,
}

struct Running {
    child: Child,
    url: DevnetUrl,
    pid_file: PathBuf,
}

/// The one devnet this app runs (managed state).
#[derive(Default)]
pub struct Devnet {
    running: Mutex<Option<Running>>,
}

fn lock(m: &Mutex<Option<Running>>) -> std::sync::MutexGuard<'_, Option<Running>> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Devnet {
    fn status_of(anvil: &AnvilState, running: &mut Option<Running>) -> DevnetStatus {
        if let Some(r) = running.as_mut() {
            if !matches!(r.child.try_wait(), Ok(None)) {
                *running = None;
            }
        }
        DevnetStatus {
            anvil_found: matches!(anvil, AnvilState::Found(_)),
            anvil: anvil.label(),
            running: running.is_some(),
            url: running.as_ref().map(|r| r.url.as_str().to_string()),
            chain_id: DEVNET_CHAIN_ID,
        }
    }

    /// The status, and whether the process this app started is still alive.
    pub fn status(&self, anvil: &AnvilState) -> DevnetStatus {
        Self::status_of(anvil, &mut lock(&self.running))
    }

    /// The running devnet's RPC (for part 2b's deploy and call).
    pub fn url(&self) -> Option<DevnetUrl> {
        let mut g = lock(&self.running);
        if let Some(r) = g.as_mut() {
            if !matches!(r.child.try_wait(), Ok(None)) {
                *g = None;
            }
        }
        g.as_ref().map(|r| r.url.clone())
    }

    /// Start anvil in `dir` unless it already runs. Ready means `eth_chainId` answered 31337
    /// within `ready_wait`; otherwise the process is stopped and the reason returned.
    pub fn start(
        &self,
        anvil: &AnvilState,
        dir: &Path,
        rpc: &dyn DevnetRpc,
        ready_wait: Duration,
    ) -> Result<DevnetStatus, String> {
        let mut g = lock(&self.running);
        let now = Self::status_of(anvil, &mut g);
        if now.running {
            return Ok(now);
        }
        let AnvilState::Found(bin) = anvil else {
            return Err(anvil.label());
        };
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("could not create the devnet folder: {e}"))?;
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(LOG_FILE))
            .map_err(|e| format!("could not open the devnet log: {e}"))?;
        let log2 = log
            .try_clone()
            .map_err(|e| format!("could not open the devnet log: {e}"))?;
        let port = free_loopback_port()?;
        let url = parse_devnet_url(&format!("http://127.0.0.1:{port}"))?;
        let mut cmd = Command::new(bin);
        cmd.env_clear();
        for k in ANVIL_ENV {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        cmd.args(anvil_args(port, &dir.join(STATE_FILE)))
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log2);
        crate::subprocess::no_console_window(&mut cmd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("anvil did not start: {e}"))?;
        // Best effort: without the file a crash leftover is not swept, nothing else changes.
        let pid_file = dir.join(PID_FILE);
        let _ = std::fs::write(&pid_file, child.id().to_string());
        let deadline = Instant::now() + ready_wait;
        let ready = loop {
            if !matches!(child.try_wait(), Ok(None)) {
                break Err(format!(
                    "anvil stopped while starting; see {}",
                    dir.join(LOG_FILE).display()
                ));
            }
            match rpc.request(&url, "eth_chainId", serde_json::json!([])) {
                // It answers: the part 1 guard decides (31337 only, never 40204). A wrong chain
                // is final: something else answered on this port.
                Ok(_) => break check_devnet_chain(rpc, &url).map(|_| ()),
                Err(e) if Instant::now() >= deadline => {
                    break Err(format!("anvil did not answer in time: {e}"))
                }
                Err(_) => std::thread::sleep(READY_POLL),
            }
        };
        if let Err(e) = ready {
            crate::supervisor::terminate_unsupervised(&mut child, STOP_GRACE);
            let _ = std::fs::remove_file(&pid_file);
            return Err(e);
        }
        *g = Some(Running {
            child,
            url,
            pid_file,
        });
        Ok(Self::status_of(anvil, &mut g))
    }

    /// Stop the devnet if it runs. Safe to call twice. Returns whether a process was stopped.
    pub fn stop(&self) -> bool {
        let taken = lock(&self.running).take();
        match taken {
            Some(mut r) => {
                crate::supervisor::terminate_unsupervised(&mut r.child, STOP_GRACE);
                let _ = std::fs::remove_file(&r.pid_file);
                true
            }
            None => false,
        }
    }

    /// Stop the devnet and remove its saved state, so the next start is a fresh chain.
    pub fn reset(&self, dir: &Path) -> Result<(), String> {
        self.stop();
        match std::fs::remove_file(dir.join(STATE_FILE)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("could not remove the devnet state: {e}")),
        }
    }
}

impl Drop for Devnet {
    fn drop(&mut self) {
        self.stop();
    }
}

fn devnet_dir<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    app.path()
        .app_data_dir()
        .map(|d| d.join(DEVNET_DIR))
        .map_err(|e| e.to_string())
}

fn anvil_for<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<AnvilState, String> {
    let places = crate::forge_toolchain::places_for(app)?;
    Ok(find_anvil(&crate::forge_toolchain::search_path(&places)))
}

fn devnet_of<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<tauri::State<'_, Devnet>, String> {
    use tauri::Manager;
    app.try_state::<Devnet>()
        .ok_or_else(|| "the devnet is not available in this build".to_string())
}

/// **devnet_status**: whether anvil was found and whether the devnet runs.
/// Data source: the toolchain search path (`forge_toolchain::search_path`) and the anvil process
/// this app started.
#[tauri::command]
pub async fn devnet_status(app: tauri::AppHandle) -> Result<DevnetStatus, String> {
    crate::blocking::off_main(move || Ok(devnet_of(&app)?.status(&anvil_for(&app)?))).await
}

/// **devnet_start**: start the local devnet (chain 31337, loopback, no key).
/// Data source: the anvil binary on the toolchain search path, the process it starts, and its
/// `eth_chainId` answer.
#[tauri::command]
pub async fn devnet_start(app: tauri::AppHandle) -> Result<DevnetStatus, String> {
    crate::blocking::off_main(move || {
        let anvil = anvil_for(&app)?;
        devnet_of(&app)?.start(&anvil, &devnet_dir(&app)?, &UreqDevnetRpc, READY_WAIT)
    })
    .await
}

/// **devnet_stop**: stop the local devnet (its state is kept).
/// Data source: the anvil process this app started.
#[tauri::command]
pub async fn devnet_stop(app: tauri::AppHandle) -> Result<DevnetStatus, String> {
    crate::blocking::off_main(move || {
        let d = devnet_of(&app)?;
        d.stop();
        Ok(d.status(&anvil_for(&app)?))
    })
    .await
}

/// **devnet_reset**: stop the local devnet and remove its saved state.
/// Data source: the anvil process this app started and `<app data>/devnet/state.json`.
#[tauri::command]
pub async fn devnet_reset(app: tauri::AppHandle) -> Result<DevnetStatus, String> {
    crate::blocking::off_main(move || {
        let d = devnet_of(&app)?;
        d.reset(&devnet_dir(&app)?)?;
        Ok(d.status(&anvil_for(&app)?))
    })
    .await
}
