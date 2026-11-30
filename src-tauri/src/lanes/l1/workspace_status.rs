//! L1-WP21 part c: the default workspace folder's status, read only (planset v060 L1-WP21 b2).
//!
//! The terminal switch for a fresh install follows the workspace grant: it is on only when first
//! run granted `~/Citrate Workspace` on a new install, and off again when that grant is revoked.
//! The app reads this status for that ([`workspace_default_status`]), and the upgrade checklist
//! card reads it to offer the folder (nothing is granted on an upgrade). This module writes
//! nothing.
//!
//! Data source (Rule 7): the member's home folder from the path resolver, the grant document
//! (`agent_grants.rs`), and the first-run marker of the Hermes data folder
//! (`hermes_setup::read_marker`).

use std::path::Path;

use crate::agent_grants::{Access, GrantStore, Loaded};
use crate::hermes_setup::InstallKind;

/// The folder's name in the member's home (the same as `workspace_default::WORKSPACE_DIR_NAME`,
/// which is built on unix only).
pub const WORKSPACE_DIR_NAME: &str = "Citrate Workspace";

/// What the app knows about the default workspace.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceStatus {
    /// `<home>/Citrate Workspace` (the home canonicalized when it exists).
    pub path: String,
    /// A live read grant and a live write grant name exactly this folder.
    pub granted: bool,
    /// This install is new (first-run marker `New`) and the folder is granted, so the terminal
    /// default is on. Always false on an upgrade, on a damaged or missing marker, and on Windows,
    /// where first run grants nothing.
    pub fresh_default: bool,
}

/// The status for `home`, from the grant document in `store` and the install kind first run
/// recorded (`None` when no readable marker exists).
pub(crate) fn status(
    home: &Path,
    store: &GrantStore,
    install: Option<InstallKind>,
) -> WorkspaceStatus {
    let home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let ws = home.join(WORKSPACE_DIR_NAME);
    let root = ws.display().to_string();
    let granted = match store.load() {
        Loaded::Ok(st) => {
            let live = |a: Access| {
                st.grants
                    .iter()
                    .any(|g| g.revoked_at.is_none() && g.root == root && g.access == a)
            };
            live(Access::Read) && live(Access::Write)
        }
        // A missing, damaged or unreadable document grants nothing.
        _ => false,
    };
    WorkspaceStatus {
        path: root,
        granted,
        fresh_default: cfg!(unix) && granted && install == Some(InstallKind::New),
    }
}

/// `workspace_default_status`: the default workspace's status for the terminal default and the
/// upgrade checklist card. Read only.
/// Data source: the grant document (`<app data>/agent/agent-grants.json`), the member's home
/// folder from the path resolver, and the Hermes data folder's first-run marker.
#[tauri::command]
pub async fn workspace_default_status(app: tauri::AppHandle) -> Result<WorkspaceStatus, String> {
    use tauri::Manager;
    let home = app.path().home_dir().map_err(|e| e.to_string())?;
    let store = GrantStore::for_app(&app)?;
    let install = crate::hermes_setup::hermes_dir(&app)
        .ok()
        .and_then(|d| crate::hermes_setup::read_marker(&d));
    Ok(status(&home, &store, install))
}

#[cfg(test)]
#[path = "workspace_status_tests.rs"]
mod tests;
