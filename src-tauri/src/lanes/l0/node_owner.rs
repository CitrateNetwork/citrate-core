//! V60 SVC-1 (review finding M1): exactly one process owns the node's data dir and its block
//! production, the app in-process or the background service.
//!
//! The owner holds an exclusive `flock(2)` on `<app data>/svc/node.owner` from its first node
//! start until it hands the node over ([`crate::node::NodeManager::release_owner`]) or exits. A
//! stop followed by a start (arming or disarming the producer, a liveness restart) keeps the
//! lock, so the other process can never start a second node in the gap. The lock is released by
//! the kernel when the holder dies, so a crashed owner never wedges the other one. The file is
//! opened close-on-exec: the node child does not inherit it.
//!
//! `flock` locks belong to the open file description, so two acquisitions in one process conflict
//! too (the tests rely on that). Windows has no background service yet (see
//! [`crate::lanes::l0::svc`]), so there the app is the only owner and the lock always succeeds.

use std::path::Path;

/// Why the owner lock was not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnerError {
    /// Another process (the app or the background service) runs the node.
    HeldElsewhere,
    /// The lock file could not be opened or locked.
    Io(String),
}

impl std::fmt::Display for OwnerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OwnerError::HeldElsewhere => write!(
                f,
                "the node was not started: another Citrate Core process (the app or the \
                 background service) runs it"
            ),
            OwnerError::Io(e) => write!(f, "the node was not started: node owner lock: {e}"),
        }
    }
}

/// A held owner lock. Dropping it releases the lock.
#[derive(Debug)]
pub struct OwnerLock {
    #[cfg(unix)]
    _lock: nix::fcntl::Flock<std::fs::File>,
}

impl OwnerLock {
    /// Take the lock without waiting. The parent directory is created private (see
    /// [`crate::lanes::l0::svc::ensure_svc_dir`]); a link at the lock path is refused.
    #[cfg(unix)]
    pub fn try_acquire(path: &Path) -> Result<OwnerLock, OwnerError> {
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(dir) = path.parent() {
            crate::lanes::l0::svc::ensure_svc_dir(dir)
                .map_err(|e| OwnerError::Io(format!("directory: {e}")))?;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(|e| OwnerError::Io(format!("open: {}", e.kind())))?;
        match nix::fcntl::Flock::lock(file, nix::fcntl::FlockArg::LockExclusiveNonblock) {
            Ok(lock) => Ok(OwnerLock { _lock: lock }),
            Err((_file, nix::errno::Errno::EWOULDBLOCK)) => Err(OwnerError::HeldElsewhere),
            Err((_file, e)) => Err(OwnerError::Io(format!("lock: {e}"))),
        }
    }

    /// Windows: the app is the only owner (no background service there yet).
    #[cfg(not(unix))]
    pub fn try_acquire(_path: &Path) -> Result<OwnerLock, OwnerError> {
        Ok(OwnerLock {})
    }

    /// [`Self::try_acquire`], tried again for a moment while the lock is held. A lock its holder
    /// has just released can stay held briefly by a child that holder forked before the child's
    /// close-on-exec ran (the forked copy shares the lock), so a handover's next owner waits for
    /// that instead of failing. A lock that is really held still fails within [`ACQUIRE_WAIT`].
    pub fn acquire(path: &Path) -> Result<OwnerLock, OwnerError> {
        let t0 = std::time::Instant::now();
        loop {
            match Self::try_acquire(path) {
                Err(OwnerError::HeldElsewhere) if t0.elapsed() < ACQUIRE_WAIT => {
                    std::thread::sleep(ACQUIRE_RETRY);
                }
                other => return other,
            }
        }
    }
}

/// The longest [`OwnerLock::acquire`] waits for a held lock.
pub const ACQUIRE_WAIT: std::time::Duration = std::time::Duration::from_millis(100);
/// How often it tries again.
const ACQUIRE_RETRY: std::time::Duration = std::time::Duration::from_millis(10);

#[cfg(all(test, unix))]
#[path = "node_owner_tests.rs"]
mod tests;
