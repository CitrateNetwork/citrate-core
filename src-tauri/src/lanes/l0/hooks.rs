//! Lane L0's start-up and quit hooks (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L0.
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
//! L0's work here: V60 SVC-1 manages the link to the background service in `setup` and decides it
//! once at start (`svc::attach_at_start`).

use tauri::{App, AppHandle, Builder, Runtime};

/// L0's Tauri plugins, registered after the existing ones.
pub(crate) fn plugins<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
}

/// L0's start-up step. An error aborts start-up; `lanes::setup_all` names this lane in it.
pub(crate) fn setup<R: Runtime>(app: &App<R>) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::Manager;
    // V60 SVC-1: the link to the background service. While it answers, the node and kubo
    // commands go to it and the in-process supervisors stay idle; otherwise in-process.
    app.manage(super::svc::build_link_state(app.handle()));
    super::svc::attach_at_start(app.handle().clone());
    Ok(())
}

/// L0's quit step. Runs after the sidecars are stopped, possibly twice per quit.
pub(crate) fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}
