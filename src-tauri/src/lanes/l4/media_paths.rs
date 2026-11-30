//! 0.6.0 L4-WP18d (planset v060 L4 section 4, AR-E7.1; core #1170 seam item 3): **media intake
//! reads only a file the member chose.** `media_intake_put(path)` takes a path from the webview;
//! without this, any script in the webview could name any readable file and have it sealed and
//! read back. Now Rust itself records the paths the member picked or dropped, and `put` accepts a
//! path only when it matches one of those, once, within [`OFFER_TTL_MS`].
//!
//! Two sources record a path, both outside the webview's reach:
//! - [`media_pick`], which opens the OS file picker from Rust (tauri-plugin-dialog) and returns
//!   the chosen paths; the webview never builds a path itself;
//! - the main window's drag-and-drop event, observed in Rust ([`record_drops`], from L4's setup
//!   hook), for files dropped on the window.
//!
//! Every recorded path is canonicalized at once (symlinks resolved); a lookup canonicalizes the
//! asked path and compares. A symlink re-pointed after the offer resolves elsewhere and does not
//! match. A path that does not exist is never recorded. At most [`MAX_OFFERED`] offers are kept;
//! the oldest go first. Pasted bytes carry no path and are unaffected.
//!
//! Rule 7, data sources: the OS file picker's result and the OS drag-and-drop event; the clock.
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// How long a picked or dropped path stays usable.
pub(crate) const OFFER_TTL_MS: u64 = 10 * 60 * 1000;
/// Offers kept at once.
pub(crate) const MAX_OFFERED: usize = 256;

/// Paths the member picked or dropped, canonical, with when.
#[derive(Default)]
pub(crate) struct OfferedPaths(Mutex<Vec<(PathBuf, u64)>>);

impl OfferedPaths {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(PathBuf, u64)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Record paths the member chose at `now_ms`. Paths that do not resolve are skipped.
    pub(crate) fn offer(&self, paths: impl IntoIterator<Item = PathBuf>, now_ms: u64) {
        let mut v = self.lock();
        v.retain(|(_, at)| now_ms.saturating_sub(*at) <= OFFER_TTL_MS);
        for p in paths {
            if let Ok(c) = std::fs::canonicalize(&p) {
                v.push((c, now_ms));
            }
        }
        let over = v.len().saturating_sub(MAX_OFFERED);
        v.drain(..over);
    }

    /// Whether `path` is an unexpired offer; the offer is used up.
    pub(crate) fn take(&self, path: &Path, now_ms: u64) -> bool {
        let Ok(c) = std::fs::canonicalize(path) else {
            return false;
        };
        let mut v = self.lock();
        let hit = v
            .iter()
            .position(|(p, at)| *p == c && now_ms.saturating_sub(*at) <= OFFER_TTL_MS);
        match hit {
            Some(i) => {
                v.remove(i);
                true
            }
            None => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.lock().len()
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// The process's offers.
pub(crate) fn offered() -> &'static OfferedPaths {
    static O: OnceLock<OfferedPaths> = OnceLock::new();
    O.get_or_init(OfferedPaths::default)
}

/// Record files dropped on the main window. Called once from L4's setup hook; a missing main
/// window (a test build) records nothing.
pub(crate) fn record_drops<R: tauri::Runtime>(app: &tauri::App<R>) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("main") {
        w.on_window_event(|e| {
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = e {
                offered().offer(paths.iter().cloned(), now_ms());
            }
        });
    }
}

/// **media_pick**: open the OS file picker from Rust and return the chosen paths (none when
/// cancelled). Each is recorded so `media_intake_put` may read it in the next ten minutes.
/// Data source: the OS file picker (tauri-plugin-dialog).
#[tauri::command]
pub async fn media_pick(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    crate::blocking::off_main(move || {
        use tauri_plugin_dialog::DialogExt;
        let picked = app
            .dialog()
            .file()
            .blocking_pick_files()
            .unwrap_or_default();
        let paths: Vec<PathBuf> = picked
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .collect();
        offered().offer(paths.iter().cloned(), now_ms());
        Ok(paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect())
    })
    .await
}

#[cfg(test)]
#[path = "media_paths_tests.rs"]
mod tests;
