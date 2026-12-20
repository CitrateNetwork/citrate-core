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

/// The folder's name in the member's home. `workspace_default` (unix only) re-exports this one.
pub const WORKSPACE_DIR_NAME: &str = "Citrate Workspace";

/// What the app knows about the default workspace.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceStatus {
    /// `<home>/Citrate Workspace` (the home canonicalized when it exists).
    pub path: String,
    /// A live read grant and a live write grant name exactly this folder.
    pub granted: bool,
    /// This install is new (first-run marker `New`), the folder is granted and the member has not
    /// recorded a terminal choice yet, so the terminal default is on. Always false on an upgrade,
    /// on a damaged or missing marker, on Windows (first run grants nothing), and once
    /// `hermes/terminal-settings.json` exists (the member's own choice wins, even after the
    /// webview's storage is lost).
    pub fresh_default: bool,
}

/// The status for `home`, from the grant document in `store`, the install kind first run
/// recorded (`None` when no readable marker exists) and whether a terminal choice is on disk.
pub(crate) fn status(
    home: &Path,
    store: &GrantStore,
    install: Option<InstallKind>,
    terminal_choice_recorded: bool,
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
        fresh_default: cfg!(unix)
            && granted
            && install == Some(InstallKind::New)
            && !terminal_choice_recorded,
    }
}

/// `workspace_default_status`: the default workspace's status for the terminal default and the
/// upgrade checklist card. Read only.
/// Data source: the grant document (`<app data>/agent/agent-grants.json`), the member's home
/// folder from the path resolver, the Hermes data folder's first-run marker, and whether
/// `<app local data>/hermes/terminal-settings.json` exists (the member's recorded terminal choice).
#[tauri::command]
pub async fn workspace_default_status(app: tauri::AppHandle) -> Result<WorkspaceStatus, String> {
    use tauri::Manager;
    let home = app.path().home_dir().map_err(|e| e.to_string())?;
    let store = GrantStore::for_app(&app)?;
    let install = crate::hermes_setup::hermes_dir(&app)
        .ok()
        .and_then(|d| crate::hermes_setup::read_marker(&d));
    let choice = app
        .path()
        .app_local_data_dir()
        .map(|d| {
            d.join("hermes")
                .join(crate::hermes_terminal::SETTINGS_FILE)
                .exists()
        })
        // An unreadable path cannot show a choice; fail closed on the default (no terminal).
        .unwrap_or(true);
    Ok(status(&home, &store, install, choice))
}

/// **workspace_default_grant**: 0.6.4, the member confirmed "Auto for safe actions" on the setup
/// card (or its suggestion card), which names this folder: create `~/Citrate Workspace` when it
/// is missing and grant it for reading and writing, through first run's own path
/// (`workspace_default::ensure_workspace`, the same checks: a real folder in the home, owned by
/// the home's owner, not writable by other users; recorded in the HIC outbox, sent to open
/// sessions). Refused, with the reason, when the folder cannot be granted; on Windows, where
/// first run grants nothing, it is refused and the member grants a folder in Settings.
/// Data source: the member's home folder from the path resolver, the folder on disk and the grant
/// document (`<app data>/agent/agent-grants.json`).
#[tauri::command]
pub async fn workspace_default_grant(app: tauri::AppHandle) -> Result<WorkspaceStatus, String> {
    let for_grant = app.clone();
    crate::blocking::off_main(move || grant_for_app(&for_grant)).await?;
    workspace_default_status(app).await
}

#[cfg(unix)]
fn grant_for_app(app: &tauri::AppHandle) -> Result<(), String> {
    use super::workspace_default::{ensure_workspace, Install, WorkspaceOutcome};
    use tauri::Manager;
    let home = app.path().home_dir().map_err(|e| e.to_string())?;
    let store = GrantStore::for_app(app)?;
    match ensure_workspace(
        &home,
        &store,
        Install::Fresh,
        |ev| crate::hic_records::record_for_app(app, ev).map(|_| ()),
        crate::hermes::push_grants_to_sessions,
    )? {
        WorkspaceOutcome::Granted(_) => Ok(()),
        WorkspaceOutcome::Offered => Err(format!(
            "other users can write to ~/{WORKSPACE_DIR_NAME}, so it is not granted; grant a folder for writing in Settings, Grants"
        )),
    }
}

#[cfg(not(unix))]
fn grant_for_app(_app: &tauri::AppHandle) -> Result<(), String> {
    Err("on this system Core does not create the workspace folder; grant a folder for writing in Settings, Grants".into())
}

#[cfg(test)]
#[path = "workspace_status_tests.rs"]
mod tests;
