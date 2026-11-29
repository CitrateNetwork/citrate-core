//! V60 SVC-2: the member's background-service choice, the power rules, and the commands the
//! onboarding step and Settings › Node use.
//!
//! Planset: fed `.agentile/planset/2026-11-07-v060/02_ARCHITECTURE.md` §9 (Setup, Power),
//! `03_UX.md` §3.5, `04_FEATURES_BDD.md` F-B1. Owner decision 2026-11-07: on by default, with an
//! opt-out at setup that says a closed app won't produce blocks.
//!
//! - **Choice:** `<app data>/svc/settings.json` holds `enabled` (absent until the member's first
//!   setup; the onboarding step then applies the default, on) and the power rules. Turning it on
//!   writes and loads the unit ([`crate::lanes::l0::svc_units`]) and hands the node and kubo over
//!   from the app to the service; turning it off drains the service, removes the unit, waits for
//!   it to stop answering, and runs what the service ran (node, kubo) in the app again.
//! - **Power** (Settings › Node › Power): training only on AC power (default), pause on battery
//!   below 30 %, an optional nightly window. [`training_allowed`] is the one decision; its power
//!   reading comes from `pmset -g batt` (macOS) or `/sys/class/power_supply` (Linux). Today no
//!   training runs from the app (the device worker is not bundled, see `fl_rounds`), so the
//!   decision is shown in Settings and the rules are saved in `settings.json`; it gates nothing
//!   yet. Elsewhere the power state is unknown (never a guessed "on AC").

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The exact opt-out sentence (planset 02 §9, 03 §3.5, F-B1). The webview has the same string in
/// `src/shell/svcCopy.ts`; `src/node/backgroundService.test.tsx` and `opt_out_copy_exact` pin
/// both.
pub const OPT_OUT_COPY: &str =
    "If the app is closed and the service is off, your node won't produce blocks.";

/// The settings file inside the service directory.
pub const SETTINGS_FILE: &str = "settings.json";

/// A nightly window in local hours, `from` inclusive, `to` exclusive; wraps midnight when
/// `from > to` (23 → 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub from: u8,
    pub to: u8,
}

impl Window {
    pub fn contains(&self, hour: u8) -> bool {
        if self.from == self.to {
            return true;
        }
        if self.from < self.to {
            hour >= self.from && hour < self.to
        } else {
            hour >= self.from || hour < self.to
        }
    }
}

/// Settings › Node › Power.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerPolicy {
    /// Train on battery at all. Off by default: training only on AC.
    pub train_on_battery: bool,
    /// When training on battery is allowed, pause below this charge.
    pub pause_below_pct: u8,
    /// Train only inside this window (optional).
    pub nightly: Option<Window>,
}

impl Default for PowerPolicy {
    fn default() -> Self {
        PowerPolicy {
            train_on_battery: false,
            pause_below_pct: 30,
            nightly: None,
        }
    }
}

/// What is in `settings.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SvcSettings {
    /// `None` until the member's first setup.
    pub enabled: Option<bool>,
    #[serde(default)]
    pub power: PowerPolicy,
}

/// Owner decision 2026-11-29: the service is on for every member. A member who finished
/// onboarding before 0.6.0 and never chose gets it turned on once at upgrade
/// ([`svc_upgrade_default`]); an explicit "off" (or "on") is the member's and is kept.
pub fn upgrade_default_due(s: &SvcSettings) -> bool {
    s.enabled.is_none()
}

pub fn settings_path(svc_dir: &Path) -> PathBuf {
    svc_dir.join(SETTINGS_FILE)
}

/// Read the settings; a missing or unreadable file is the default (undecided, default power).
pub fn load(svc_dir: &Path) -> SvcSettings {
    std::fs::read_to_string(settings_path(svc_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(svc_dir: &Path, s: &SvcSettings) -> Result<(), String> {
    // The same private-directory check as the service (a link or another user's dir is refused).
    #[cfg(unix)]
    crate::lanes::l0::svc::ensure_svc_dir(svc_dir)
        .map_err(|e| format!("service directory: {e}"))?;
    #[cfg(not(unix))]
    citrate_core_kit::fsutil::ensure_private_dir(svc_dir)
        .map_err(|e| format!("service directory: {}", e.kind()))?;
    let body = serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?;
    crate::atomic_file::replace(&settings_path(svc_dir), &body)
        .map_err(|e| format!("cannot save the service settings: {}", e.kind()))
}

/// Validate a policy from the webview.
pub fn check_policy(p: &PowerPolicy) -> Result<(), String> {
    if p.pause_below_pct > 100 {
        return Err("the battery threshold is a percentage (0 to 100)".to_string());
    }
    if let Some(w) = p.nightly {
        if w.from > 23 || w.to > 23 {
            return Err("the nightly window uses hours 0 to 23".to_string());
        }
    }
    Ok(())
}

/// The machine's power state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerState {
    /// `None` when it could not be read.
    pub on_ac: Option<bool>,
    pub battery_pct: Option<u8>,
    pub has_battery: bool,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
/// Parse `pmset -g batt`: "Now drawing from 'AC Power'" or "'Battery Power'", and the first
/// "NN%" on the battery line.
pub fn parse_pmset(out: &str) -> PowerState {
    let on_ac = if out.contains("'AC Power'") {
        Some(true)
    } else if out.contains("'Battery Power'") {
        Some(false)
    } else {
        None
    };
    let battery_line = out.lines().find(|l| l.contains("InternalBattery"));
    let battery_pct = battery_line.and_then(|l| {
        let i = l.find('%')?;
        let digits: String = l[..i]
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        digits.parse::<u8>().ok().filter(|p| *p <= 100)
    });
    PowerState {
        // A desktop Mac has no battery line and draws from AC.
        on_ac,
        battery_pct,
        has_battery: battery_line.is_some(),
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
/// Read `/sys/class/power_supply`: a `Mains`/`USB` supply that is `online` means AC; a
/// `Battery` supply's `capacity` is the charge. No battery and no supply files: a desktop.
pub fn read_sysfs(root: &Path) -> PowerState {
    let mut mains_online: Option<bool> = None;
    let mut battery_pct = None;
    let mut has_battery = false;
    let mut discharging = false;
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
            match kind.trim() {
                "Mains" | "USB" => {
                    let online = std::fs::read_to_string(p.join("online"))
                        .map(|s| s.trim() == "1")
                        .unwrap_or(false);
                    mains_online = Some(mains_online.unwrap_or(false) || online);
                }
                // A peripheral's battery (a wireless mouse) is not this machine's supply.
                "Battery"
                    if std::fs::read_to_string(p.join("scope"))
                        .map(|s| s.trim() == "Device")
                        .unwrap_or(false) => {}
                "Battery" => {
                    has_battery = true;
                    battery_pct = std::fs::read_to_string(p.join("capacity"))
                        .ok()
                        .and_then(|s| s.trim().parse::<u8>().ok())
                        .filter(|v| *v <= 100);
                    discharging |= std::fs::read_to_string(p.join("status"))
                        .map(|s| s.trim() == "Discharging")
                        .unwrap_or(false);
                }
                _ => {}
            }
        }
    }
    let on_ac = match (mains_online, has_battery) {
        (Some(m), _) => Some(m),
        // A battery with no mains supply listed: AC unless it is discharging.
        (None, true) => Some(!discharging),
        // No supplies at all: a desktop or a server, always on AC.
        (None, false) => Some(true),
    };
    PowerState {
        on_ac,
        battery_pct,
        has_battery,
    }
}

/// This machine's power state, read now.
pub fn read_power() -> PowerState {
    #[cfg(target_os = "macos")]
    {
        match std::process::Command::new("/usr/bin/pmset")
            .args(["-g", "batt"])
            .stdin(std::process::Stdio::null())
            .output()
        {
            Ok(o) if o.status.success() => parse_pmset(&String::from_utf8_lossy(&o.stdout)),
            _ => PowerState {
                on_ac: None,
                battery_pct: None,
                has_battery: false,
            },
        }
    }
    #[cfg(target_os = "linux")]
    {
        read_sysfs(Path::new("/sys/class/power_supply"))
    }
    // No reader here (Windows): unknown, never a guessed "on AC" (#627 review P2).
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        PowerState {
            on_ac: None,
            battery_pct: None,
            has_battery: false,
        }
    }
}

/// Whether training may run now under `policy`, and why not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainingVerdict {
    pub allowed: bool,
    pub reason: String,
}

/// The one decision. An unreadable power state holds training (it is not known to be on AC).
pub fn training_allowed(
    policy: &PowerPolicy,
    power: &PowerState,
    local_hour: u8,
) -> TrainingVerdict {
    let no = |r: &str| TrainingVerdict {
        allowed: false,
        reason: r.to_string(),
    };
    if let Some(w) = policy.nightly {
        if !w.contains(local_hour) {
            return no(&format!(
                "outside the training window ({:02}:00 to {:02}:00)",
                w.from, w.to
            ));
        }
    }
    match power.on_ac {
        None => no("the power state could not be read"),
        Some(true) => TrainingVerdict {
            allowed: true,
            reason: "on AC power".to_string(),
        },
        Some(false) if !policy.train_on_battery => no("on battery; training runs only on AC power"),
        Some(false) => match power.battery_pct {
            Some(p) if p < policy.pause_below_pct => no(&format!(
                "on battery at {p} %, below {} %",
                policy.pause_below_pct
            )),
            Some(_) => TrainingVerdict {
                allowed: true,
                reason: "on battery, above the threshold".to_string(),
            },
            None => no("on battery and the charge could not be read"),
        },
    }
}

/// The local hour (0 to 23) in the system time zone (chrono, already in the tree: no `unsafe`,
/// #627 review P1).
pub(crate) fn local_hour_now() -> u8 {
    use chrono::Timelike;
    u8::try_from(chrono::Local::now().hour())
        .unwrap_or(0)
        .min(23)
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// What Settings › Node and the onboarding step show.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SvcView {
    /// macOS and Linux; false elsewhere (the app is always in-process there).
    pub supported: bool,
    /// The member's choice; `None` before the first setup.
    pub enabled: Option<bool>,
    pub unit_installed: bool,
    /// The app is talking to a running service.
    pub attached: bool,
    /// Why the app is in-process (when not attached).
    pub in_process_reason: Option<String>,
    /// The service's own status, when attached.
    pub service: Option<crate::lanes::l0::svc::SvcStatus>,
    /// From the last install: whether it also runs while logged out (Linux lingering).
    pub runs_logged_out: Option<bool>,
    pub notes: Vec<String>,
    pub opt_out_copy: &'static str,
    pub power: PowerPolicy,
}

fn data_root<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    app.path().app_data_dir().map_err(|e| e.to_string())
}

/// The unit plan for this machine.
fn plan<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<crate::lanes::l0::svc_units::UnitPlan, String> {
    let exe = crate::lanes::l0::svc_units::service_exe(
        std::env::var_os("APPIMAGE").map(PathBuf::from),
        std::env::current_exe().ok(),
    )
    .ok_or("cannot find this app's executable")?;
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        let home = dirs::home_dir().ok_or("no home directory")?;
        let log = home
            .join("Library/Logs")
            .join(crate::lanes::l0::svc::APP_IDENTIFIER)
            .join("svc.log");
        crate::lanes::l0::svc_units::macos_plan(&home, crate::lanes::l0::svc::euid(), &exe, &log)
    }
    #[cfg(target_os = "linux")]
    {
        let _ = app;
        let cfg = dirs::config_dir().ok_or("no config directory")?;
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .map_err(|_| "cannot tell the user name for lingering".to_string())?;
        crate::lanes::l0::svc_units::linux_plan(&cfg, &user, &exe)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (app, exe);
        Err("the background service is not available on this platform yet".to_string())
    }
}

fn supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "linux"))
}

fn view<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    runs_logged_out: Option<bool>,
    notes: Vec<String>,
) -> Result<SvcView, String> {
    let root = data_root(app)?;
    let paths = crate::lanes::l0::svc::SvcPaths::under(&root);
    let settings = load(&paths.dir);
    crate::lanes::l0::svc::invalidate_link(app);
    let link = tauri::Manager::try_state::<crate::lanes::l0::svc::SvcLinkState>(app)
        .map(|s| s.link())
        .unwrap_or_else(|| crate::lanes::l0::svc::Link::InProcess("no link state".to_string()));
    let (attached, reason, service) = match link {
        crate::lanes::l0::svc::Link::Attached(c) => (true, None, c.status().ok()),
        crate::lanes::l0::svc::Link::InProcess(r) => (false, Some(r), None),
    };
    Ok(SvcView {
        supported: supported(),
        enabled: settings.enabled,
        unit_installed: plan(app)
            .map(|p| crate::lanes::l0::svc_units::installed(&p))
            .unwrap_or(false),
        attached,
        in_process_reason: reason,
        service,
        runs_logged_out,
        notes,
        opt_out_copy: OPT_OUT_COPY,
        power: settings.power,
    })
}

/// **svc_status** — the service's state for Settings › Node and the onboarding step.
/// Data source: `svc/settings.json`, the unit file's presence, and the service's own `status` over
/// its socket.
#[tauri::command]
pub async fn svc_status(app_h: tauri::AppHandle) -> Result<SvcView, String> {
    crate::blocking::off_main(move || view(&app_h, None, Vec::new())).await
}

/// Wait up to `within` for the service to answer.
fn wait_attached<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    within: std::time::Duration,
) -> Option<crate::lanes::l0::svc::SvcClient> {
    let t0 = std::time::Instant::now();
    loop {
        crate::lanes::l0::svc::invalidate_link(app);
        if let Some(c) = crate::lanes::l0::svc::attached_client(app) {
            return Some(c);
        }
        if t0.elapsed() >= within {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// Wait up to `within` until the service no longer answers its socket.
fn wait_gone<R: tauri::Runtime>(app: &tauri::AppHandle<R>, within: std::time::Duration) -> bool {
    let t0 = std::time::Instant::now();
    loop {
        crate::lanes::l0::svc::invalidate_link(app);
        if crate::lanes::l0::svc::live_client(app).is_none() {
            return true;
        }
        if t0.elapsed() >= within {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// After the service is gone: run in the app what the service ran (#627 review P2). The node gets
/// the coinbase the wallet resolves to (as `node_start` does) and starts as a follower; the mining
/// gate arms it once it has caught up. A failure is a note in the view, never swallowed.
fn run_in_app_again<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    node: bool,
    ipfs: bool,
    notes: &mut Vec<String>,
) {
    use tauri::Manager;
    if node {
        if let Some(n) = app.try_state::<crate::node::NodeState>() {
            match app
                .try_state::<crate::custody::CustodyState>()
                .and_then(|c| crate::node::resolve_coinbase(&c.0))
            {
                Some(cb) => n.0.set_coinbase(cb),
                // No wallet to mine to: no older coinbase is kept (review round 2, P3-1).
                None => n.0.clear_coinbase(),
            }
            match n.0.start() {
                Ok(()) | Err(crate::node::NodeError::AlreadyRunning) => {}
                Err(e) => notes.push(format!("The node did not start in the app: {e}")),
            }
        }
    }
    if ipfs {
        if let Some(i) = app.try_state::<crate::ipfs::IpfsState>() {
            match i.0.start() {
                Ok(()) | Err(crate::ipfs::IpfsError::AlreadyRunning) => {}
                Err(e) => notes.push(format!("IPFS did not start in the app: {e}")),
            }
        }
    }
}

/// **svc_set_enabled** — the member's choice (onboarding or Settings › Node). The choice is saved
/// only once its install or removal succeeded, so a failed install leaves the member undecided and
/// the default is offered again.
/// - on: write and load the unit, wait for the service and hand the app's node and kubo over to
///   it (the coinbase, or a clear, goes first);
/// - off: drain the service and tell it to exit, remove the unit, wait until it no longer answers,
///   give the node back to the app (SVC-1 `reclaim`) and run in the app what the service ran.
///
/// Data source: `<app data>/svc/settings.json`, the unit manager (launchctl / systemctl), the
/// service's status over its socket, and the app's node and kubo managers.
#[tauri::command]
pub async fn svc_set_enabled(app_h: tauri::AppHandle, enabled: bool) -> Result<SvcView, String> {
    crate::blocking::off_main(move || {
        if !supported() {
            return Err("the background service is not available on this platform yet".to_string());
        }
        let root = data_root(&app_h)?;
        let paths = crate::lanes::l0::svc::SvcPaths::under(&root);
        let plan = plan(&app_h)?;
        let runner = crate::lanes::l0::svc_units::SystemRunner;
        let mut settings = load(&paths.dir);
        if enabled {
            turn_on(&app_h, &paths, &plan, &runner, &mut settings)
        } else {
            let mut notes = Vec::new();
            // What the service runs, so the app runs the same again. With no service answering,
            // the app's own node is brought back (it may have been handed over earlier).
            let (mut node, mut ipfs) = (true, false);
            // The answering service without a handover (#627 review P3): it is about to exit.
            if let Some(client) = crate::lanes::l0::svc::live_client(&app_h) {
                if let Ok(st) = client.status() {
                    node = st.node.state != "stopped" || st.node_hold.is_some();
                    ipfs = st.ipfs_running;
                }
                // Drain and exit 0: the unit manager does not restart a requested stop.
                if let Err(e) = client.call(crate::lanes::l0::svc::SvcOp::Shutdown) {
                    notes.push(format!("The service did not confirm its stop: {e}"));
                }
            }
            crate::lanes::l0::svc_units::uninstall(&plan, &runner)?;
            settings.enabled = Some(false);
            save(&paths.dir, &settings)?;
            if wait_gone(&app_h, std::time::Duration::from_secs(20)) {
                // Forget the service the node was handed to and let the app run its own again.
                crate::lanes::l0::svc::forget_service(&app_h);
                run_in_app_again(&app_h, node, ipfs, &mut notes);
            } else {
                // Still answering (review round 2, P2): the link keeps it as the service the node
                // was handed to, so nothing hands the node back to it. Once it is gone the app
                // takes the node back (`attached_client` reclaims it) and Start runs it here.
                notes.push(
                    "The service has not exited yet. Once it has, start the node from Node; it runs in the app."
                        .to_string(),
                );
            }
            view(&app_h, None, notes)
        }
    })
    .await
}

/// Install and load the unit, save the choice, and wait for the service; the first
/// `attached_client` call hands the node over (SVC-1 `svc::hand_over`).
fn turn_on<R: tauri::Runtime>(
    app_h: &tauri::AppHandle<R>,
    paths: &crate::lanes::l0::svc::SvcPaths,
    plan: &crate::lanes::l0::svc_units::UnitPlan,
    runner: &crate::lanes::l0::svc_units::SystemRunner,
    settings: &mut SvcSettings,
) -> Result<SvcView, String> {
    let report = crate::lanes::l0::svc_units::install(plan, runner)?;
    settings.enabled = Some(true);
    save(&paths.dir, settings)?;
    let mut notes = report.notes.clone();
    match wait_attached(app_h, std::time::Duration::from_secs(15)) {
        // `attached_client` handed the node over (`svc::hand_over`, #626 review M1): the coinbase
        // (or a clear) first, then the app's node and kubo stopped and gave up the owner lock,
        // then the service started them. A start the service holds (a locked keyring) is retried
        // by its tick and shown in its status.
        Some(_client) => {}
        None => notes.push(
            "The service was installed but did not answer yet; the node keeps running in the app until it does."
                .to_string(),
        ),
    }
    view(app_h, Some(report.runs_logged_out), notes)
}

/// **svc_upgrade_default** — owner decision 2026-11-29: at the first start after the upgrade, a
/// member who finished onboarding before 0.6.0 and never chose gets the service turned on once.
/// Returns the view when it was turned on now (the app then shows the exact opt-out sentence
/// once), `None` when nothing was due (a choice already made, an explicit "off" included, or a
/// platform without the service). A failed install saves nothing, so it is tried again at the
/// next start.
/// Data source: `<app data>/svc/settings.json`, then the unit and the socket.
#[tauri::command]
pub async fn svc_upgrade_default(app_h: tauri::AppHandle) -> Result<Option<SvcView>, String> {
    crate::blocking::off_main(move || {
        if !supported() {
            return Ok(None);
        }
        let paths = crate::lanes::l0::svc::SvcPaths::under(data_root(&app_h)?);
        let mut settings = load(&paths.dir);
        if !upgrade_default_due(&settings) {
            return Ok(None);
        }
        let plan = plan(&app_h)?;
        let runner = crate::lanes::l0::svc_units::SystemRunner;
        turn_on(&app_h, &paths, &plan, &runner, &mut settings).map(Some)
    })
    .await
}

/// **svc_power_set** — save Settings › Node › Power.
/// Data source: `<app data>/svc/settings.json` (the saved policy).
#[tauri::command]
pub async fn svc_power_set(
    app_h: tauri::AppHandle,
    policy: PowerPolicy,
) -> Result<SvcView, String> {
    crate::blocking::off_main(move || {
        check_policy(&policy)?;
        let paths = crate::lanes::l0::svc::SvcPaths::under(data_root(&app_h)?);
        let mut settings = load(&paths.dir);
        settings.power = policy;
        save(&paths.dir, &settings)?;
        view(&app_h, None, Vec::new())
    })
    .await
}

/// What Settings › Node › Power shows: the power state read now and the training decision.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerView {
    pub state: PowerState,
    pub training: TrainingVerdict,
    /// Where the state was read from.
    pub source: &'static str,
}

/// **svc_power_status** — the power state now and the training decision.
/// Data source: `pmset -g batt` (macOS) or `/sys/class/power_supply` (Linux), and the saved
/// policy in `<app data>/svc/settings.json`.
#[tauri::command]
pub async fn svc_power_status(app_h: tauri::AppHandle) -> Result<PowerView, String> {
    crate::blocking::off_main(move || {
        let paths = crate::lanes::l0::svc::SvcPaths::under(data_root(&app_h)?);
        let policy = load(&paths.dir).power;
        let state = read_power();
        Ok(PowerView {
            training: training_allowed(&policy, &state, local_hour_now()),
            state,
            source: if cfg!(target_os = "macos") {
                "pmset -g batt"
            } else {
                "/sys/class/power_supply"
            },
        })
    })
    .await
}

#[cfg(test)]
#[path = "svc_settings_tests.rs"]
mod tests;
