//! L1-WP21 (part a): the default workspace folder, `~/Citrate Workspace` (owner answer L1-Q5).
//!
//! On a fresh install, first run creates the folder (mode 0700) when it does not exist and grants
//! it to the agent for reading and writing, once, through the same path as a grant made in
//! Settings ([`crate::agent_grants::apply_change`]): the change is recorded in the HIC outbox, and
//! a grant whose record cannot be written is not kept. Anything outside the folder still asks
//! under HIC. On an upgrade nothing is created or granted; the checklist offers the workspace
//! instead (part b, with the first-run hook, the terminal default derived from the grant, and the
//! `git init` default).
//!
//! The folder must be a real folder directly in the member's home, owned by the home's owner: a
//! link in its place, a file, a relative home or the root folder is refused, never followed. A
//! folder the member already has is granted as it is (its mode is not changed), unless other
//! users can write to it (group or world write): then it is offered on the checklist instead.
//!
//! Data source (Rule 7): the member's home folder from the path resolver, the folder on disk, and
//! the grant document (`agent_grants.rs`).
//!
//! Called once, on the launch that decides the install kind (`hermes_setup::workspace_step`).

use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use crate::agent_grants::{added_event, apply_change, Access, GrantStore, GrantsError, Loaded};

/// The folder's name in the member's home: one constant shared with the status the terminal
/// default reads, so a rename cannot make that status miss the grant.
pub use super::workspace_status::WORKSPACE_DIR_NAME;

/// Whether this first run follows a fresh install or an upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Install {
    Fresh,
    Upgrade,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceOutcome {
    /// The folder is granted read and write (now, or by an earlier run).
    Granted(PathBuf),
    /// Upgrade: nothing granted; the checklist offers it.
    Offered,
}

/// The workspace path for `home`, checked: a real folder (or nothing yet) directly in a real,
/// absolute home that is not the root folder.
fn workspace_path(home: &Path) -> Result<PathBuf, String> {
    if !home.is_absolute() || home.parent().is_none() {
        return Err("the home folder must be an absolute folder, not the root".into());
    }
    let home = std::fs::canonicalize(home).map_err(|_| "the home folder does not exist")?;
    if home.parent().is_none() {
        return Err("the home folder must not be the root folder".into());
    }
    let ws = home.join(WORKSPACE_DIR_NAME);
    match std::fs::symlink_metadata(&ws) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ws),
        Err(_) => Err(format!("{} cannot be read", ws.display())),
        Ok(m) if m.file_type().is_symlink() => Err(format!(
            "{} is a link; the workspace must be a real folder",
            ws.display()
        )),
        Ok(m) if !m.is_dir() => Err(format!("{} is not a folder", ws.display())),
        Ok(m) => {
            let owner = std::fs::metadata(&home).map_err(|_| "the home folder cannot be read")?;
            if m.uid() != owner.uid() {
                return Err(format!(
                    "{} belongs to another user and is not granted",
                    ws.display()
                ));
            }
            Ok(ws)
        }
    }
}

fn granted_read_write(store: &GrantStore, root: &Path) -> bool {
    let Loaded::Ok(st) = store.load() else {
        return false;
    };
    let root = root.display().to_string();
    let live = |a: Access| {
        st.grants
            .iter()
            .any(|g| g.revoked_at.is_none() && g.root == root && g.access == a)
    };
    live(Access::Read) && live(Access::Write)
}

/// L1-WP09: the default workspace when it exists as a real folder and is granted read and write
/// (never created or granted here: read only). `None` otherwise; an ACP chat session then runs in
/// the agent's own home with no worktree.
pub(crate) fn granted_workspace(home: &Path, store: &GrantStore) -> Option<PathBuf> {
    let ws = workspace_path(home).ok()?;
    if !ws.is_dir() {
        return None;
    }
    granted_read_write(store, &ws).then_some(ws)
}

/// First run's workspace step. `record` writes the HIC outbox record and `push` sends the new
/// grant document to open sessions (the app passes the same functions Settings uses).
pub(crate) fn ensure_workspace(
    home: &Path,
    store: &GrantStore,
    install: Install,
    record: impl FnOnce(crate::hic_records::HicEvent) -> Result<(), String>,
    push: impl FnOnce(&crate::agent_grants::GrantState) -> crate::hermes::GrantsPushOutcome,
) -> Result<WorkspaceOutcome, String> {
    if install == Install::Upgrade {
        return Ok(WorkspaceOutcome::Offered);
    }
    let ws = workspace_path(home)?;
    // A folder the member already has that other users can write to (group or world write) is
    // offered, not granted: other accounts could place files or links where the agent works.
    if let Ok(m) = std::fs::symlink_metadata(&ws) {
        if m.mode() & 0o022 != 0 {
            return Ok(WorkspaceOutcome::Offered);
        }
    }
    if !ws.exists() {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&ws)
            .map_err(|e| format!("could not create {}: {e}", ws.display()))?;
    }
    if granted_read_write(store, &ws) {
        return Ok(WorkspaceOutcome::Granted(ws));
    }
    apply_change(
        store,
        |s, now| {
            // Checked again under the grant lock, right before the grant: still a real folder
            // that resolves to itself (not swapped for a link since it was created).
            let again = workspace_path(home).map_err(GrantsError::Invalid)?;
            if again != ws || std::fs::canonicalize(&ws).ok().as_ref() != Some(&ws) {
                return Err(GrantsError::Invalid(format!(
                    "{} changed while it was being granted",
                    ws.display()
                )));
            }
            let ids = s.add_folder(&ws, true, true, now)?;
            Ok::<_, GrantsError>(added_event(s, &ids))
        },
        record,
        push,
    )?;
    Ok(WorkspaceOutcome::Granted(ws))
}

#[cfg(test)]
#[path = "workspace_default_tests.rs"]
mod tests;
