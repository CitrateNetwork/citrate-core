//! Lane L7's start-up and quit hooks (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L7.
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
//! `setup` starts the network status watcher (`net://status-changed`, L7 section 3.5) and
//! `on_exit` stops it (`fleet::net::status`).

use tauri::{App, AppHandle, Builder, Runtime};

/// L7's Tauri plugins, registered after the existing ones.
pub(crate) fn plugins<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
}

/// L7's start-up step. An error aborts start-up; `lanes::setup_all` names this lane in it.
/// Starts the network status watcher; a watcher that cannot start is logged, never fatal.
pub(crate) fn setup<R: Runtime>(app: &App<R>) -> Result<(), Box<dyn std::error::Error>> {
    crate::fleet::net::status::start_watch(app.handle().clone());
    Ok(())
}

/// L7's quit step. Runs after the sidecars are stopped, possibly twice per quit.
/// Stops the network status watcher (idempotent).
pub(crate) fn on_exit<R: Runtime>(_app: &AppHandle<R>) {
    crate::fleet::net::status::stop_watch();
}
