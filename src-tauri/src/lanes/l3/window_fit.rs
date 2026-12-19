//! WP-064 (0.6.4): the main window's first size on a smaller screen.
//!
//! tauri.conf.json opens the main window at [`WANT`] (logical px) with the minimum [`MIN`],
//! centred. On a screen whose work area (the monitor minus the menu bar, dock or task bar) has no
//! room for that, the L3 setup hook shrinks the window to [`FRACTION`] of the work area and centres
//! it again. When even that is under the minimum, the minimum follows the window down, so the
//! window always fits the screen it opens on. Nothing is saved: the next launch fits again.
//!
//! Data source: the window's `current_monitor()` work area and scale factor, read from the OS by
//! Tauri at start-up. No IPC command; nothing crosses to the frontend.

use tauri::{AppHandle, LogicalSize, Manager, Runtime};

/// The main window's size in tauri.conf.json (logical px). A tripwire pins the two together.
pub(crate) const WANT: (f64, f64) = (1440.0, 960.0);
/// The main window's minimum size in tauri.conf.json (logical px).
pub(crate) const MIN: (f64, f64) = (1024.0, 700.0);
/// The share of the work area a shrunk window may take.
pub(crate) const FRACTION: f64 = 0.9;

/// The main window's label (tauri.conf.json sets no label, so Tauri names it "main").
const MAIN_LABEL: &str = "main";

/// A fitted size and minimum (logical px).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fit {
    pub width: f64,
    pub height: f64,
    pub min_width: f64,
    pub min_height: f64,
}

/// The size the window should take in a `work` area (logical px), or `None` when the wish already
/// fits in [`FRACTION`] of it or the work area is unusable (not finite, or not positive).
pub(crate) fn fit(want: (f64, f64), min: (f64, f64), work: (f64, f64)) -> Option<Fit> {
    let (ww, wh) = work;
    if !(ww.is_finite() && wh.is_finite() && ww > 0.0 && wh > 0.0) {
        return None;
    }
    let width = want.0.min((ww * FRACTION).floor());
    let height = want.1.min((wh * FRACTION).floor());
    if width >= want.0 && height >= want.1 {
        return None;
    }
    Some(Fit {
        width,
        height,
        min_width: min.0.min(width),
        min_height: min.1.min(height),
    })
}

/// A monitor work area in physical px, converted to logical px by its scale factor, or `None` for
/// a scale factor that is not a positive finite number.
pub(crate) fn logical_work_area(width_px: u32, height_px: u32, scale: f64) -> Option<(f64, f64)> {
    if !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    Some((f64::from(width_px) / scale, f64::from(height_px) / scale))
}

/// Fit the main window to the screen it opened on. Best effort: a window or monitor Tauri cannot
/// report leaves the configured size, which is what every earlier version did.
pub(crate) fn fit_main_window<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        return;
    };
    let monitor = match window.current_monitor() {
        Ok(Some(m)) => m,
        Ok(None) => return,
        Err(e) => {
            eprintln!("[window] could not read the screen size, keeping the default size: {e}");
            return;
        }
    };
    let area = monitor.work_area();
    let Some(work) = logical_work_area(area.size.width, area.size.height, monitor.scale_factor())
    else {
        return;
    };
    let Some(f) = fit(WANT, MIN, work) else {
        return;
    };
    if f.min_width < MIN.0 || f.min_height < MIN.1 {
        if let Err(e) = window.set_min_size(Some(LogicalSize::new(f.min_width, f.min_height))) {
            eprintln!("[window] could not lower the minimum size for this screen: {e}");
        }
    }
    if let Err(e) = window.set_size(LogicalSize::new(f.width, f.height)) {
        eprintln!("[window] could not fit the window to this screen: {e}");
        return;
    }
    if let Err(e) = window.center() {
        eprintln!("[window] could not centre the window: {e}");
    }
}
