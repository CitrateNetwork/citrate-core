//! Lane L2's start-up and quit hooks (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L2.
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
//! Each is a registration point; `setup` restores the D-4 gate records (L2-WP12).

use tauri::{App, AppHandle, Builder, Runtime};

/// L2's Tauri plugins, registered after the existing ones.
pub(crate) fn plugins<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
}

/// L2's start-up step. An error aborts start-up; `lanes::setup_all` names this lane in it.
///
/// L2-WP12: attach persistence to the D-4 gate store lib.rs manages and restore the saved gate
/// records. It never fails start-up: every problem leaves the store memory only, as before.
///
/// L2-WP15: manage the local devnet (nothing starts until the member or agent asks).
pub(crate) fn setup<R: Runtime>(app: &App<R>) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::Manager;
    crate::deploy_gate::persist::attach_at_startup(app.handle());
    app.manage(super::devnet_process::Devnet::default());
    Ok(())
}

/// L2's quit step. Runs after the sidecars are stopped, possibly twice per quit.
///
/// L2-WP15: the devnet stops with the app (stop is safe to call twice).
pub(crate) fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager;
    if let Some(devnet) = app.try_state::<super::devnet_process::Devnet>() {
        devnet.stop();
    }
}
