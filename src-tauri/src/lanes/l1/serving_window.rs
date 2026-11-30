//! L1-WP17 part b (planset v060, lanes/L1_AGENT_RUNTIME.md WP17): the local model server's serving
//! window, so the webview can give a small local model the compact Hermes prompt.
//!
//! Data source (Rule 7): the running `llama-server`'s plan (`ServeState::ctx_size`, the
//! `--ctx-size` it was started with, `serve_plan.rs`), which is the same value
//! `hermes_session_open` puts in the session body as `contextTokens`. While the server is not
//! running no window is reported (`ctxTokens: null`), so the webview keeps the full prompt.

use serde::Serialize;

/// What `hermes_serving_window` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServingWindow {
    pub running: bool,
    /// The server's planned context window in tokens; `None` while it is not running.
    pub ctx_tokens: Option<u32>,
}

/// The window to report: the plan's window only while the server runs.
pub fn serving_window(running: bool, ctx_tokens: u32) -> ServingWindow {
    ServingWindow {
        running,
        ctx_tokens: running.then_some(ctx_tokens),
    }
}

/// **hermes_serving_window**: the local model server's serving window (read only).
/// Data source: the running llama-server's plan in `ServeState` (`ctx_size`, `is_running`).
#[tauri::command]
pub async fn hermes_serving_window(
    app: tauri::AppHandle,
) -> std::result::Result<ServingWindow, String> {
    crate::blocking::off_main(move || {
        let serve = tauri::Manager::try_state::<crate::serve::ServeState>(&app)
            .ok_or("internal: serve state unavailable")?;
        Ok(serving_window(serve.0.is_running(), serve.0.ctx_size()))
    })
    .await
}

#[cfg(test)]
#[path = "serving_window_tests.rs"]
mod tests;
