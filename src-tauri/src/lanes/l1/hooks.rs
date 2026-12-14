//! Lane L1's start-up and quit hooks (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L1.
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
//! Each is a registration point; L1's work in them is named on each. `setup` also installs the
//! ACP permission policy (L1-WP06).

use tauri::{App, AppHandle, Builder, Runtime};

/// L1's Tauri plugins, registered after the existing ones.
pub(crate) fn plugins<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
}

/// L1's start-up step. An error aborts start-up; `lanes::setup_all` names this lane in it.
/// L1-WP16a: sets up the Core MCP gateway over the node MCP core (nothing listens until the first
/// ACP session).
pub(crate) fn setup<R: Runtime>(app: &App<R>) -> Result<(), Box<dyn std::error::Error>> {
    super::gateway_sessions::install_from_app(app.handle());
    // L1-WP06: the ACP host's permission policy. A failure leaves the host denying every request
    // (never aborts start-up: no agent can run without the policy, which is the safe side).
    if let Err(e) = super::acp_permission::install(app.handle()) {
        eprintln!("[l1] ACP permission policy not installed: {e}");
    }
    Ok(())
}

/// L1's quit step. Runs after the sidecars are stopped, possibly twice per quit.
/// L1-WP16a: stops the gateway for good and revokes every session bearer (idempotent).
/// Under any other runtime than the app's own it does nothing, as `setup` installs nothing there.
pub(crate) fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    super::gateway_sessions::shutdown_from_app(app);
}
