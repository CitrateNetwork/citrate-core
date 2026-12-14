//! 0.6.0 L3-WP16 part a (planset v060, lanes/L3 WP16, E10.3, F-13): **the menu-bar (tray) icon
//! and close-to-tray.** Owner decision 2026-11-30 01:00Z: "Keep running in the menu bar" is ON by
//! default in 0.6.0, and a setting turns it off.
//!
//! - Closing the main window while the setting is on hides it: the node, comms receive and the
//!   agent keep running, and the menu-bar icon stays. Pop-out windows close as before.
//! - The window closes (and the app quits as today, when it was the last one) when the setting is
//!   off, when the setting cannot be read (a damaged file is never read as "on"), and when no
//!   tray icon could be made (some Linux desktops have no AppIndicator): a hidden window with no
//!   icon to bring it back would leave the member nothing to click.
//! - The menu: Open Citrate, Inbox (with the waiting count, never a title), a quiet-hours
//!   toggle, and Quit. Quit calls `AppHandle::exit`, so the existing `RunEvent::ExitRequested`
//!   path in lib.rs stops every sidecar (`shutdown_all_sidecars`) exactly as a quit does today.
//! - No menu item grants a pending request or signs anything: a waiting request opens the app.
//! - Quit's label says what stops: "Quit (your node stops)" while the app runs the node itself,
//!   "Quit Citrate" while it is attached to `citrate-svc`, which keeps the node running. The
//!   tray never starts or stops the service.
//!
//! Rule 7, data sources: `<app local data>/notify/tray.json` (this setting; default on),
//! `<app local data>/notify/prefs.json` (quiet hours, through `notify`), the L0 service link
//! (`lanes::l0::svc::attached_client`), and the waiting count the webview's inbox reports
//! (`tray_set_waiting`; a number only).
//!
//! Part b wires the Settings switch and the inbox count in the webview.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::menu::MenuItem;
use tauri::{AppHandle, Runtime};

pub(crate) const TRAY_PREFS_FILE: &str = "tray.json";
/// The tray icon's id.
pub(crate) const TRAY_ID: &str = "citrate-tray";
/// The window close-to-tray applies to.
pub(crate) const MAIN_WINDOW: &str = "main";
/// Asks the webview to open the inbox (the tray's Inbox item).
pub(crate) const OPEN_INBOX_EVENT: &str = "tray://open-inbox";
/// The largest waiting count the menu shows exactly.
const WAITING_SHOWN_MAX: u32 = 99;

/// The member's tray choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrayPrefs {
    /// "Keep running in the menu bar".
    pub keep_running: bool,
}

impl Default for TrayPrefs {
    /// On by default (owner, 2026-11-30 01:00Z).
    fn default() -> Self {
        Self { keep_running: true }
    }
}

/// Saved choice, or the default when none was saved. A damaged file is an error.
pub(crate) fn load_tray_prefs(dir: &Path) -> Result<TrayPrefs, String> {
    match std::fs::read(dir.join(TRAY_PREFS_FILE)) {
        Ok(bytes) => serde_json::from_slice::<TrayPrefs>(&bytes)
            .map_err(|e| format!("the menu bar setting could not be read: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(TrayPrefs::default()),
        Err(e) => Err(format!("the menu bar setting could not be read: {e}")),
    }
}

pub(crate) fn save_tray_prefs(dir: &Path, prefs: TrayPrefs) -> Result<TrayPrefs, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("could not create the settings folder: {e}"))?;
    let bytes = serde_json::to_vec_pretty(&prefs).map_err(|e| e.to_string())?;
    crate::atomic_file::replace(&dir.join(TRAY_PREFS_FILE), &bytes)
        .map_err(|e| format!("could not save the menu bar setting: {e}"))?;
    Ok(prefs)
}

/// What a close request on a window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseAction {
    /// Hide the window; everything keeps running.
    Hide,
    /// Close as before (the last window closing quits the app).
    Close,
}

/// The close rule. Only the main window hides, only with the setting read as on, and only while
/// a tray icon exists to bring it back.
pub(crate) fn on_close_requested(
    label: &str,
    prefs: &Result<TrayPrefs, String>,
    tray_live: bool,
) -> CloseAction {
    match prefs {
        Ok(p) if p.keep_running && tray_live && label == MAIN_WINDOW => CloseAction::Hide,
        _ => CloseAction::Close,
    }
}

/// A menu item's action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MenuAction {
    Open,
    Inbox,
    ToggleQuietHours,
    Quit,
}

impl MenuAction {
    pub(crate) const ALL: [MenuAction; 4] = [
        MenuAction::Open,
        MenuAction::Inbox,
        MenuAction::ToggleQuietHours,
        MenuAction::Quit,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            MenuAction::Open => "tray-open",
            MenuAction::Inbox => "tray-inbox",
            MenuAction::ToggleQuietHours => "tray-quiet-hours",
            MenuAction::Quit => "tray-quit",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<MenuAction> {
        MenuAction::ALL.into_iter().find(|a| a.id() == id)
    }
}

/// What the menu shows. Only counts and on/off states: never an item's title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MenuFacts {
    pub waiting: u32,
    pub quiet_hours_on: bool,
    pub svc_attached: bool,
}

/// The menu's items in order, as (action, label).
pub(crate) fn menu_items(f: &MenuFacts) -> Vec<(MenuAction, String)> {
    let inbox = match f.waiting {
        0 => "Inbox".to_string(),
        n if n > WAITING_SHOWN_MAX => format!("Inbox ({WAITING_SHOWN_MAX}+ waiting)"),
        n => format!("Inbox ({n} waiting)"),
    };
    let quiet = if f.quiet_hours_on {
        "Turn quiet hours off"
    } else {
        "Turn quiet hours on"
    };
    vec![
        (MenuAction::Open, "Open Citrate".to_string()),
        (MenuAction::Inbox, inbox),
        (MenuAction::ToggleQuietHours, quiet.to_string()),
        (MenuAction::Quit, quit_label(f.svc_attached).to_string()),
    ]
}

/// Quit's label: whether the node stops with the app.
pub(crate) fn quit_label(svc_attached: bool) -> &'static str {
    if svc_attached {
        "Quit Citrate"
    } else {
        "Quit (your node stops)"
    }
}

/// The app's tray state (managed by L3's setup).
pub(crate) struct TrayState<R: Runtime> {
    /// A tray icon was made this run.
    pub live: AtomicBool,
    /// The waiting count the inbox last reported.
    pub waiting: AtomicU32,
    items: Mutex<Vec<(MenuAction, MenuItem<R>)>>,
}

impl<R: Runtime> TrayState<R> {
    pub(crate) fn new() -> Self {
        Self {
            live: AtomicBool::new(false),
            waiting: AtomicU32::new(0),
            items: Mutex::new(Vec::new()),
        }
    }
}

fn notify_dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    app.path()
        .app_local_data_dir()
        .map(|d| d.join("notify"))
        .map_err(|e| e.to_string())
}

fn facts<R: Runtime>(app: &AppHandle<R>) -> MenuFacts {
    use tauri::Manager;
    let waiting = app
        .try_state::<TrayState<R>>()
        .map_or(0, |s| s.waiting.load(Ordering::Relaxed));
    let quiet_hours_on = notify_dir(app)
        .and_then(|d| super::notify::load_prefs(&d))
        .is_ok_and(|p| p.quiet_hours.enabled);
    MenuFacts {
        waiting,
        quiet_hours_on,
        svc_attached: crate::lanes::l0::svc::attached_client(app).is_some(),
    }
}

/// Re-label the menu from the current facts (after a count, quiet-hours or service change).
pub(crate) fn refresh<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager;
    let Some(state) = app.try_state::<TrayState<R>>() else {
        return;
    };
    let labels = menu_items(&facts(app));
    let Ok(items) = state.items.lock() else {
        return;
    };
    for (action, item) in items.iter() {
        if let Some((_, text)) = labels.iter().find(|(a, _)| a == action) {
            let _ = item.set_text(text);
        }
    }
}

fn show_main<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window(MAIN_WINDOW) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn on_menu<R: Runtime>(app: &AppHandle<R>, action: MenuAction) {
    use tauri::Emitter;
    match action {
        MenuAction::Open => show_main(app),
        MenuAction::Inbox => {
            show_main(app);
            let _ = app.emit(OPEN_INBOX_EVENT, ());
        }
        MenuAction::ToggleQuietHours => {
            if let Ok(dir) = notify_dir(app) {
                if let Ok(mut p) = super::notify::load_prefs(&dir) {
                    p.quiet_hours.enabled = !p.quiet_hours.enabled;
                    let _ = super::notify::save_prefs(&dir, p);
                }
            }
            refresh(app);
        }
        // The existing quit: RunEvent::ExitRequested stops every sidecar (lib.rs).
        MenuAction::Quit => app.exit(0),
    }
}

/// Make the tray icon. A failure leaves `live` false, so closing the window quits as before.
pub(crate) fn build<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    use tauri::menu::{IsMenuItem, Menu};
    use tauri::tray::TrayIconBuilder;
    use tauri::Manager;
    let state = app
        .try_state::<TrayState<R>>()
        .ok_or("the tray state is not managed")?;
    let mut made = Vec::new();
    for (action, label) in menu_items(&facts(app)) {
        let item = MenuItem::with_id(app, action.id(), label, true, None::<&str>)
            .map_err(|e| e.to_string())?;
        made.push((action, item));
    }
    let refs: Vec<&dyn IsMenuItem<R>> = made.iter().map(|(_, i)| i as &dyn IsMenuItem<R>).collect();
    let menu = Menu::with_items(app, &refs).map_err(|e| e.to_string())?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("Citrate")
        .on_menu_event(|app, event| {
            if let Some(action) = MenuAction::from_id(event.id().as_ref()) {
                on_menu(app, action);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app).map_err(|e| e.to_string())?;
    if let Ok(mut items) = state.items.lock() {
        *items = made;
    }
    state.live.store(true, Ordering::Relaxed);
    Ok(())
}

/// L3's plugin: the close rule on the main window, and the macOS dock click shows it again.
pub(crate) fn plugin<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::<R>::new("citrate-tray")
        .on_window_ready(|window| {
            let w = window.clone();
            window.on_window_event(move |event| {
                use tauri::Manager;
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    let app = w.app_handle();
                    let live = app
                        .try_state::<TrayState<R>>()
                        .is_some_and(|s| s.live.load(Ordering::Relaxed));
                    let prefs = notify_dir(app).and_then(|d| load_tray_prefs(&d));
                    if on_close_requested(w.label(), &prefs, live) == CloseAction::Hide {
                        api.prevent_close();
                        let _ = w.hide();
                    }
                }
            });
        })
        .on_event(|_app, _event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } = _event
            {
                show_main(_app);
            }
        })
        .build()
}

/// **tray_prefs_get**: the "Keep running in the menu bar" setting.
/// Data source: `<app local data>/notify/tray.json` (default on when absent).
#[tauri::command]
pub async fn tray_prefs_get(app: tauri::AppHandle) -> Result<TrayPrefs, String> {
    crate::blocking::off_main(move || load_tray_prefs(&notify_dir(&app)?)).await
}

/// **tray_prefs_set**: save the setting (Settings, Notifications).
/// Data source: writes `<app local data>/notify/tray.json` with `atomic_file::replace`.
#[tauri::command]
pub async fn tray_prefs_set(app: tauri::AppHandle, prefs: TrayPrefs) -> Result<TrayPrefs, String> {
    crate::blocking::off_main(move || save_tray_prefs(&notify_dir(&app)?, prefs)).await
}

/// **tray_set_waiting**: the inbox's waiting count, for the menu (a number, never a title).
/// Data source: the webview inbox's "Waiting on you" filter.
#[tauri::command]
pub async fn tray_set_waiting(app: tauri::AppHandle, count: u32) {
    use tauri::Manager;
    if let Some(s) = app.try_state::<TrayState<tauri::Wry>>() {
        s.waiting.store(count, Ordering::Relaxed);
    }
    refresh(&app);
}
