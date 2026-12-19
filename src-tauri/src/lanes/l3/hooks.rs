//! Lane L3's start-up and quit hooks (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L3.
//!
//! `crate::lanes` calls these with every other lane's, in lane order l0 to l9:
//! - `plugins` after every plugin lib.rs registers (single-instance stays first). Add plugins only
//!   (`builder.plugin(..)`): lib.rs sets `.setup` and `.invoke_handler` after this, which would
//!   replace a lane's. A plugin's own init runs while the app is built, after the network and
//!   payouts gates but before the setup closure, so no managed state exists yet: start-up work
//!   belongs in `setup`;
//! - `setup` at the end of lib.rs's setup closure, after the network and payouts gates are
//!   installed and every existing state is managed;
//! - `on_exit` after the existing sidecar teardown, on `ExitRequested` and again on `Exit`, so
//!   it must be safe to run twice.
//!
//! L3-WP16: `plugins` adds the tray plugin (the close-to-tray rule on the main window, the macOS
//! dock click); `setup` manages the tray state and makes the menu-bar icon. WP-064: `setup` fits
//! the main window to a smaller screen (`window_fit`). L3-WP13 part b:
//! `plugins` adds the notification plugin.

use tauri::{App, AppHandle, Builder, Runtime};

/// L3's Tauri plugins, registered after the existing ones.
pub(crate) fn plugins<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    let builder = builder.plugin(super::tray::plugin());
    // L3-WP13 part b: OS notifications (permission asked only from the member's Allow).
    builder.plugin(super::notify::plugin())
}

/// L3's start-up step. An error aborts start-up; `lanes::setup_all` names this lane in it.
///
/// L3-WP16: a tray icon that cannot be made never fails start-up; closing the window then quits
/// as before (`tray::on_close_requested`). On a Linux desktop without the AppIndicator library
/// the tray crate panics while loading it, so the build runs under `catch_unwind`.
pub(crate) fn setup<R: Runtime>(app: &App<R>) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::Manager;
    app.manage(super::tray::TrayState::<R>::new());
    // L3-WP14c: the waiting set's coalescer (one OS notification per growth).
    app.manage(super::notify::WaitingState::default());
    let handle = app.handle();
    let built =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| super::tray::build(handle)));
    match built {
        Ok(Ok(())) => {}
        Ok(Err(e)) => eprintln!("[tray] no menu-bar icon this run, so closing the window quits: {e}"),
        Err(_) => eprintln!(
            "[tray] no menu-bar icon this run (the desktop's tray library is missing), so closing the window quits"
        ),
    }
    // WP-064: on a screen too small for the configured 1440x960, shrink the main window to 90% of
    // the work area and centre it (best effort; failure keeps the configured size).
    super::window_fit::fit_main_window(handle);
    // L3-WP08 part b: the data-hygiene sweep (flag SENSITIVE_GC), off the main thread, under the
    // app's own runtime only (a mock runtime has no app folders to sweep).
    if let Some(wry) = (handle as &dyn std::any::Any).downcast_ref::<tauri::AppHandle>() {
        super::data_hygiene::start(wry.clone());
    }
    Ok(())
}

/// L3's quit step. Runs after the sidecars are stopped, possibly twice per quit.
pub(crate) fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}
