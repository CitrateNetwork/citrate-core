//! L3-WP08 part a: data hygiene. The inventory of what the app keeps at rest that can hold
//! member data, the retention rule for each item, and the sweep that removes what has passed its
//! rule. Owned by L3.
//!
//! Data source (Rule 7): the app's own path API only (the same rule as `local_data.rs`): the
//! roots come from Tauri's `app_data_dir` and `app_log_dir`, never from the webview.
//!
//! The sweep removes two kinds of leftovers:
//! - a partial model download (`<models>/<file>.part` and its `.part.json` resume record) whose
//!   last write is older than [`PART_RETENTION`], under the same single-flight lock a download and
//!   a delete take, so a download in flight keeps its file;
//! - a rotated log file (`<name>.log.<n>`) past the count the writer keeps or older than
//!   [`LOG_RETENTION`]. The live `<name>.log` is the writer's and is never touched; the writer
//!   rotates by size and redacts every line before it reaches the disk (`sidecar_logs.rs`,
//!   `model_log.rs`).
//!
//! Safety rails (the `local_data.rs` ones):
//! - a root is walked only when its last path component is the bundle id; any other root is
//!   skipped with a note;
//! - links are removed as links and never followed, and a linked folder is not walked;
//! - the wallet vault (`custody.enc`, `custody.enc.tmp`) and any name that starts with `custody`
//!   are never collected.
//!
//! Honest limit: on SSDs and APFS, removing or overwriting a file does not guarantee its old
//! blocks are gone. What this module promises is deletion of plaintext leftovers. For sealed
//! data the stronger promise is crypto-erase (deleting the wrapping key), which is not here yet.

// Reached from tests only until the start-up hook and its flag land (part b).
#![cfg_attr(not(test), allow(dead_code))]

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The data-dir folder that holds downloaded models (as `local_data.rs`).
pub(crate) const MODELS_DIR: &str = "models";
/// A partial download untouched this long is removed (it would restart from zero anyway once the
/// source's signed URL has expired).
pub(crate) const PART_RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// A rotated log file older than this is removed.
pub(crate) const LOG_RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// The folders the sweep may walk, from the app's path API.
#[derive(Debug, Clone)]
pub(crate) struct HygieneRoots {
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
}

/// What one sweep did. Nothing is raised: a failure is listed and the rest goes on.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SweepReport {
    pub removed: Vec<PathBuf>,
    /// Partial downloads past retention that a download holds right now.
    pub kept_busy: Vec<PathBuf>,
    /// Roots or folders not walked, with the reason.
    pub skipped: Vec<(PathBuf, String)>,
    pub failed: Vec<(PathBuf, String)>,
}

/// One item of the inventory: what it is, where it lives and its rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InventoryItem {
    pub id: &'static str,
    pub what: &'static str,
    pub rule: &'static str,
}

/// What the app keeps at rest that can hold member data, and the rule for each. The webview's
/// own keys are listed in `src/shell/session/sensitiveData.ts`, which clears them at sign-out.
pub(crate) const INVENTORY: &[InventoryItem] = &[
    InventoryItem {
        id: "model-part",
        what: "partial model downloads (<data>/models/<file>.part, .part.json)",
        rule: "removed at start-up when untouched for 7 days and no download holds them",
    },
    InventoryItem {
        id: "sidecar-logs",
        what: "sidecar logs (<logs>/sidecars/<name>.log and .log.<n>)",
        rule:
            "redacted on write, rotated at 4 MiB keeping 3; rotated files past 3 or 30 days removed",
    },
    InventoryItem {
        id: "model-download-log",
        what: "model download log (<logs>/model-download.log and .log.<n>)",
        rule:
            "redacted on write, rotated at 1 MiB keeping 3; rotated files past 3 or 30 days removed",
    },
    InventoryItem {
        id: "webview-session-keys",
        what: "webview keys tied to the signed-in member (agent session, round draft, posted ids)",
        rule: "cleared at sign-out",
    },
    InventoryItem {
        id: "webview-legacy-plaintext",
        what: "0.5.x plain chat and group history left in webview storage",
        rule: "moved into the sealed store once, then removed; any remainder cleared at sign-out",
    },
    InventoryItem {
        id: "webview-join-funnel",
        what: "join-step telemetry queue (only with telemetry consent)",
        rule: "cleared at sign-out",
    },
    InventoryItem {
        id: "sealed-history",
        what: "chat and group history, sealed at rest (L9 sealed store)",
        rule: "kept sealed; removed with the app folders by delete-my-data",
    },
    InventoryItem {
        id: "oidc-session",
        what: "the sign-in refresh token (its sealed vault slot) and the in-memory session",
        rule: "revoked and cleared at sign-out (auth_logout)",
    },
    InventoryItem {
        id: "app-folders",
        what: "every app-owned folder (data, cache, logs, webview storage)",
        rule: "removed whole by delete-my-data (local_data.rs); the wallet only on its own phrase",
    },
];

/// Sweep the roots once at `now`.
pub(crate) fn sweep(roots: &HygieneRoots, now: SystemTime) -> SweepReport {
    let mut rep = SweepReport::default();
    if owned(&roots.data_dir, &mut rep) {
        sweep_parts(&roots.data_dir.join(MODELS_DIR), now, &mut rep);
    }
    if owned(&roots.log_dir, &mut rep) {
        let keep = crate::model_log::KEEP_ROTATED;
        sweep_rotated(&roots.log_dir, keep, now, &mut rep);
        let side = roots.log_dir.join(crate::sidecar_logs::LOGS_SUBDIR);
        sweep_rotated(&side, crate::sidecar_logs::KEEP_ROTATED, now, &mut rep);
    }
    rep
}

/// A root is walked only when it is absolute and named after the bundle id.
fn owned(root: &Path, rep: &mut SweepReport) -> bool {
    let ok = root.is_absolute()
        && root.file_name().and_then(|n| n.to_str()) == Some(crate::local_data::BUNDLE_ID);
    if !ok {
        rep.skipped
            .push((root.to_path_buf(), "not an app-owned folder".to_string()));
    }
    ok
}

/// The files directly in `dir`, as (path, name, metadata of the entry itself). A missing folder is
/// nothing to do; a linked or unreadable one is noted and not walked.
fn entries(dir: &Path, rep: &mut SweepReport) -> Vec<(PathBuf, String, std::fs::Metadata)> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => {
            rep.skipped
                .push((dir.to_path_buf(), "not a plain folder".to_string()));
            return Vec::new();
        }
        Err(_) => return Vec::new(),
    }
    let read = match std::fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) => {
            rep.failed.push((dir.to_path_buf(), e.to_string()));
            return Vec::new();
        }
    };
    read.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            let meta = std::fs::symlink_metadata(e.path()).ok()?;
            (!meta.is_dir()).then(|| (e.path(), name, meta))
        })
        .collect()
}

/// Whether the entry's last write is more than `keep` before `now`. A link's own time counts; an
/// unreadable time is never stale.
fn stale(meta: &std::fs::Metadata, keep: Duration, now: SystemTime) -> bool {
    meta.modified()
        .ok()
        .and_then(|m| now.duration_since(m).ok())
        .is_some_and(|age| age > keep)
}

fn vault_named(name: &str) -> bool {
    name.starts_with("custody")
}

/// Remove one entry as itself (a link as a link). A file already gone counts as removed.
fn remove(path: &Path, rep: &mut SweepReport) -> bool {
    match std::fs::remove_file(path) {
        Ok(()) => {
            rep.removed.push(path.to_path_buf());
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
            rep.failed.push((path.to_path_buf(), e.to_string()));
            false
        }
    }
}

fn sweep_parts(models: &Path, now: SystemTime, rep: &mut SweepReport) {
    for (path, name, meta) in entries(models, rep) {
        if !name.ends_with(".part") || vault_named(&name) || !stale(&meta, PART_RETENTION, now) {
            continue;
        }
        // The lock a download and a delete take: a download in flight (or waiting between passes)
        // refuses it, and none can start while it is held.
        let Ok(_lock) = crate::model::DownloadGuard::acquire_exclusive(&path) else {
            rep.kept_busy.push(path);
            continue;
        };
        if remove(&path, rep) {
            let record = models.join(format!("{name}.json"));
            if std::fs::symlink_metadata(&record).is_ok() {
                remove(&record, rep);
            }
        }
    }
}

/// `<stem>.log.<n>` with n >= 1, as the rotating writer names its older files.
fn rotation_index(name: &str) -> Option<usize> {
    let (stem, n) = name.rsplit_once('.')?;
    if !stem.ends_with(".log") || n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok().filter(|n| *n >= 1)
}

fn sweep_rotated(dir: &Path, keep: usize, now: SystemTime, rep: &mut SweepReport) {
    for (path, name, meta) in entries(dir, rep) {
        let Some(n) = rotation_index(&name) else {
            continue;
        };
        if vault_named(&name) {
            continue;
        }
        if n > keep || stale(&meta, LOG_RETENTION, now) {
            remove(&path, rep);
        }
    }
}

#[cfg(test)]
#[path = "data_hygiene_tests.rs"]
mod tests;
