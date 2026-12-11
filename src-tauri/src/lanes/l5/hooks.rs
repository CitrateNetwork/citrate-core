//! Lane L5's start-up and quit hooks (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L5.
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
//! Each is a registration point; L5's work in them is commented where it is added.

use tauri::{App, AppHandle, Builder, Runtime};

/// L5's Tauri plugins, registered after the existing ones.
pub(crate) fn plugins<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
}

/// L5's start-up step. An error aborts start-up; `lanes::setup_all` names this lane in it.
pub(crate) fn setup<R: Runtime>(app: &App<R>) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::Manager;
    // L5-WP16b: the one eval-only llama-server slot.
    app.manage(super::lora_eval_serve::EvalSessions::default());
    // L5-WP12: the system-voice speaker (read aloud).
    app.manage(super::voice_tts::TtsState::default());
    Ok(())
}

/// L5's quit step. Runs after the sidecars are stopped, possibly twice per quit.
pub(crate) fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    use tauri::Manager;
    // L5-WP16b: an eval server never outlives the app (safe to run twice).
    if let Some(st) = app.try_state::<super::lora_eval_serve::EvalSessions>() {
        st.stop_all();
    }
    // L5-WP12: nothing keeps reading aloud after the app quits (safe to run twice).
    if let Some(st) = app.try_state::<super::voice_tts::TtsState>() {
        let stop = super::voice_tts::stop_invocation(&super::voice_tts::this_backend());
        let _ = st.speaker.stop(stop.as_ref());
    }
}
