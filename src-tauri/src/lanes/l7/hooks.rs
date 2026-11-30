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
//! Each is a registration point (Rule 1). `setup` resumes an open pairing link's listener
//! (L7-WP05b).

use tauri::{App, AppHandle, Builder, Runtime};

/// L7's Tauri plugins, registered after the existing ones.
pub(crate) fn plugins<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
}

/// L7's start-up step. An error aborts start-up; `lanes::setup_all` names this lane in it.
/// L7-WP05b: listens again for a pairing link that is still open after a restart (off the main
/// thread; a failure is logged, never fatal).
pub(crate) fn setup<R: Runtime>(app: &App<R>) -> Result<(), Box<dyn std::error::Error>> {
    resume_pairing(app.handle());
    Ok(())
}

/// The pairing commands run on the app's own runtime (`tauri::AppHandle`); the hook is generic,
/// so it checks the runtime and does nothing on any other (the test mock runtime).
fn resume_pairing<R: Runtime>(app: &AppHandle<R>) {
    let any: &dyn std::any::Any = app;
    let Some(app) = any.downcast_ref::<tauri::AppHandle>().cloned() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("l7-pair-resume".into())
        .spawn(move || match crate::fleet::resume_pairing_at_launch(&app) {
            Ok(true) => eprintln!("[fleet] an open pairing link was found; listening for it again"),
            Ok(false) => {}
            Err(e) => eprintln!("[fleet] pairing listener not resumed: {e}"),
        });
    if let Err(e) = spawned {
        eprintln!("[fleet] pairing resume thread: {e}");
    }
}

/// L7's quit step. Runs after the sidecars are stopped, possibly twice per quit.
pub(crate) fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}
