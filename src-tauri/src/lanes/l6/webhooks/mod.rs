//! L6-WP17: webhook endpoints (lanes/L6 WP17, docs/WEBHOOKS.md). 17a: the endpoints are saved
//! and their signing secrets kept in the keychain ([`store`]). 17b: signed delivery with retries
//! and a delivery log ([`deliver`]); `webhook_test` sends a ping on the member's click, and
//! [`events`] delivers node and cluster alerts automatically behind the `WEBHOOKS` flag (off).
//!
//! Data source (Rule 7): `<app local data>/webhooks/endpoints.json`, the keychain items
//! `webhook-secret:<id>` under the app's keyring service, and `<app local data>/webhooks/
//! deliveries.json` (the delivery log).

pub(crate) mod deliver;
#[cfg(test)]
mod deliver_tests;
pub(crate) mod events;
#[cfg(test)]
mod events_tests;
pub(crate) mod store;
#[cfg(test)]
mod store_tests;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use deliver::{DeliveryLog, DeliveryRecord};
use store::{WebhookAdded, WebhookEvent, WebhookStore, WebhookView};

/// The `ping` event's data fields (docs/WEBHOOKS.md): the endpoint id only.
const PING_FIELDS: &[&str] = &["endpointId"];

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

/// Send one signed `ping` to endpoint `id` now (the member's Test click) and log it.
/// Data source: the saved endpoint, its keychain secret, and the endpoint's answer.
#[tauri::command]
pub async fn webhook_test(app: tauri::AppHandle, id: String) -> Result<DeliveryRecord, String> {
    crate::blocking::off_main(move || {
        let dir = webhooks_dir(&app)?;
        let (endpoint, secret) = {
            let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let endpoint = os_store(&app)?
                .list()?
                .into_iter()
                .find(|e| e.id == id)
                .ok_or_else(|| "no such webhook endpoint".to_string())?;
            use crate::mcp_servers::SecretStore as _;
            let secret = crate::mcp_servers::OsSecretStore
                .get(&store::secret_account(&endpoint.id))
                .map_err(|_| "the system keychain could not be read; try again".to_string())?
                .ok_or_else(|| {
                    "this endpoint's signing secret is missing from the keychain; remove it and add it again"
                        .to_string()
                })?;
            (endpoint, secret)
        };
        let delivery_id = store::random_hex(16);
        let now = store::unix_now();
        let body = deliver::payload(
            "ping",
            &delivery_id,
            now,
            serde_json::json!({ "endpointId": endpoint.id }),
            PING_FIELDS,
        );
        let rec = deliver::deliver(
            &deliver::LiveTransport,
            &endpoint,
            &secret,
            "ping",
            &delivery_id,
            &body,
            now,
            std::thread::sleep,
        );
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        DeliveryLog::new(dir).push(rec.clone())?;
        Ok(rec)
    })
    .await
}

/// The delivery log, newest first (at most 50). No body, no secret, no URL.
/// Data source: `<app local data>/webhooks/deliveries.json` (the delivery log).
#[tauri::command]
pub async fn webhook_deliveries(app: tauri::AppHandle) -> Result<Vec<DeliveryRecord>, String> {
    crate::blocking::off_main(move || {
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        DeliveryLog::new(webhooks_dir(&app)?).list()
    })
    .await
}
