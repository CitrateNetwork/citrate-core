//! L6-WP17: webhook endpoints (lanes/L6 WP17, docs/WEBHOOKS.md). 17a: the endpoints are saved
//! and their signing secrets kept in the keychain ([`store`]). Nothing is posted yet; delivery is
//! WP17b, behind the `WEBHOOKS` flag.
//!
//! Data source (Rule 7): `<app local data>/webhooks/endpoints.json` and the keychain items
//! `webhook-secret:<id>` under the app's keyring service.

pub(crate) mod store;
#[cfg(test)]
mod store_tests;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use store::{WebhookAdded, WebhookEvent, WebhookStore, WebhookView};

/// Serialises every read-modify-write of the endpoints file.
static LOCK: Mutex<()> = Mutex::new(());

/// `<app local data>/webhooks`.
fn webhooks_dir<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    use tauri::Manager;
    Ok(app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("webhooks"))
}

fn os_store<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<WebhookStore, String> {
    Ok(WebhookStore::new(
        webhooks_dir(app)?,
        Arc::new(crate::mcp_servers::OsSecretStore),
    ))
}

/// The saved endpoints. No secret.
#[tauri::command]
pub async fn webhooks_list(app: tauri::AppHandle) -> Result<Vec<WebhookView>, String> {
    crate::blocking::off_main(move || {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        os_store(&app)?.list()
    })
    .await
}

/// Save an endpoint. The result carries its signing secret this once; no command returns it again.
#[tauri::command]
pub async fn webhook_add(
    app: tauri::AppHandle,
    url: String,
    events: Vec<WebhookEvent>,
) -> Result<WebhookAdded, String> {
    crate::blocking::off_main(move || {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        os_store(&app)?.add(&url, &events, store::unix_now())
    })
    .await
}

/// Remove an endpoint and its keychain item; resolves with the endpoints left.
#[tauri::command]
pub async fn webhook_remove(app: tauri::AppHandle, id: String) -> Result<Vec<WebhookView>, String> {
    crate::blocking::off_main(move || {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let st = os_store(&app)?;
        st.remove(&id)?;
        st.list()
    })
    .await
}
