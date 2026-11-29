//! L2-WP09 HIC-X detection: a sign that a session's sandbox did not hold moves the session to
//! quarantine at once (H-3: stopped, every effectful class denied, never settable by anyone).
//!
//! The sign used here: an agent reports (in a tool call, an ACP location or a file event) a write
//! to a path outside every folder its sandbox lets it write. The OS sandbox should have refused
//! that write, so reporting it means the containment failed or the agent runs outside it. A launch
//! whose sandbox is not enforced is not a sign of escape: it caps the session at HIC-1 instead
//! (`sandbox_launch::level_cap`), so a machine without a working sandbox never quarantines every
//! session.
//!
//! Data source (Rule 7): the session's [`SessionSandboxSpec`] (what Core asked the sandbox for)
//! and the path the agent reported.

use super::sandbox_launch::SessionSandboxSpec;
use super::store::{ChangeRecorder, LevelStore, StoreError};
use std::path::{Component, Path, PathBuf};

/// Why Core quarantined a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EscapeSignal {
    /// The agent reported a write outside every folder it may write.
    WriteOutside(PathBuf),
}

impl EscapeSignal {
    /// The reason kept with the quarantine and in its record.
    pub fn reason(&self) -> String {
        match self {
            EscapeSignal::WriteOutside(p) => format!(
                "the agent reported a write outside its sandbox ({}); the sandbox did not hold",
                p.display()
            ),
        }
    }
}

/// `path` with `.` and `..` resolved by name only (a reported path need not exist), relative
/// paths taken from `cwd`. `None` when `..` climbs above the root.
fn lexical(cwd: &Path, path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Some(out)
}

/// The escape a reported write shows, if any.
pub fn check_write(spec: &SessionSandboxSpec, reported: &Path) -> Option<EscapeSignal> {
    let inside = lexical(&spec.cwd, reported)
        .is_some_and(|p| spec.write_roots().iter().any(|w| p.starts_with(w)));
    (!inside).then(|| EscapeSignal::WriteOutside(reported.to_path_buf()))
}

/// Quarantines `session` for `signal`. Returns the record error, if the change held but its
/// record did not (the session stays quarantined either way).
pub fn quarantine_for(
    store: &LevelStore,
    session: &str,
    signal: &EscapeSignal,
    now_ms: u64,
    rec: &dyn ChangeRecorder,
) -> Result<Option<String>, StoreError> {
    store.quarantine(session, &signal.reason(), now_ms, rec)
}
