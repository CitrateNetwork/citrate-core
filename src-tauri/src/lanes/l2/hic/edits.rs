//! 0.6.4 (lead decision on owner A1, 2026-12-19): when each agent session began, so Core can tell
//! whether a file a command runs was changed during the session.
//!
//! A command that runs a file (a script, `package.json` and the scripts it names, a Makefile, a
//! `build.rs`) is ordinary only while that file is as it was before the session began. A file
//! changed since then may have been written by the agent, so such a command is never
//! `command_checked` and asks ([`super::command_check::checked`]). Changes by the member during the
//! session count too: that only ever asks more.
//!
//! When a session's start is not known (a session from before Core started, or one Core did not
//! open), a command that runs a file asks.
//!
//! Data source (Rule 7): process memory, written when Core opens the session (the ACP chat's
//! session record, `acp_chat`; Hermes's `Manager::session_open`); the file's modification time
//! from the file system.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// A file modified up to this long before the session began still counts as changed in it (file
/// time stamps are coarse on some file systems).
pub const SLACK_MS: u64 = 2_000;

fn starts() -> std::sync::MutexGuard<'static, HashMap<String, u64>> {
    static M: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    M.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// The wall clock in milliseconds (file times are compared with it).
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Session `key` began at `now_ms`. The first start is kept.
pub fn begin(key: &str, now_ms: u64) {
    if key.is_empty() {
        return;
    }
    starts().entry(key.to_string()).or_insert(now_ms);
}

/// When session `key` began, if Core opened it. A Hermes session is also looked up under its
/// `hermes:` key.
pub fn began(key: &str) -> Option<u64> {
    let s = starts();
    s.get(key)
        .or_else(|| s.get(&format!("hermes:{key}")))
        .or_else(|| key.strip_prefix("hermes:").and_then(|k| s.get(k)))
        .copied()
}

/// The session ended.
pub fn forget(key: &str) {
    starts().remove(key);
}

/// Whether `path` changed at or after `began_ms` (less [`SLACK_MS`]). A file that does not exist
/// has not changed; one whose time cannot be read counts as changed.
pub fn changed_since(path: &Path, began_ms: u64) -> bool {
    match std::fs::metadata(path) {
        Ok(m) => match m.modified() {
            Ok(t) => {
                let ms = t
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                ms.max(change_ms(&m)) >= began_ms.saturating_sub(SLACK_MS)
            }
            Err(_) => true,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

/// When the file's inode last changed (unix `st_ctime`): a writer can set the modification time
/// back, but not this. 0 where there is none.
#[cfg(unix)]
fn change_ms(m: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let s = u64::try_from(m.ctime()).unwrap_or(0);
    let ns = u64::try_from(m.ctime_nsec()).unwrap_or(0);
    s.saturating_mul(1000).saturating_add(ns / 1_000_000)
}

#[cfg(not(unix))]
fn change_ms(_: &std::fs::Metadata) -> u64 {
    0
}

/// Folders a tree search never enters (build output, dependencies, version control).
const SKIP_DIRS: &[&str] = &["target", "node_modules", ".git"];
/// The most entries a tree search reads; past it, the tree counts as changed.
const MAX_ENTRIES: usize = 50_000;
const MAX_DEPTH: usize = 12;

/// Whether any file named one of `names` under `dir` changed since `began_ms`. Links to folders
/// are not followed. A tree too large to search, or a folder that cannot be read, counts as
/// changed.
pub fn tree_changed_since(dir: &Path, names: &[&str], began_ms: u64) -> bool {
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    let mut seen = 0usize;
    while let Some((d, depth)) = stack.pop() {
        let rd = match std::fs::read_dir(&d) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && d == dir => return false,
            Err(_) => return true,
        };
        for entry in rd {
            let Ok(entry) = entry else { return true };
            seen += 1;
            if seen > MAX_ENTRIES {
                return true;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Ok(ft) = entry.file_type() else {
                return true;
            };
            if ft.is_dir() {
                if depth + 1 > MAX_DEPTH {
                    return true;
                }
                if !SKIP_DIRS.contains(&name.as_ref()) {
                    stack.push((entry.path(), depth + 1));
                }
            } else if names.contains(&name.as_ref()) && changed_since(&entry.path(), began_ms) {
                return true;
            }
        }
    }
    false
}
