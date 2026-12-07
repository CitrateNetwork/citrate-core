//! L5-WP06 (planset v060, L5 section 3.1, AR-E7.2): what every reachable model can do, as WP02's
//! `model_caps::derive` records, for L4's badges and L1's routing.
//!
//! Data sources (Rule 7):
//! - local: the verified GGUFs in the models dir (`model_catalog::read_local_models`) and their
//!   headers (`gguf_meta::read`, bounded);
//! - served: `ServeState` (the running llama-server's model file and context window);
//! - cloud: `providers_status` (each provider with a key, and the models its key test listed),
//!   joined with the pinned vendor table (`model_caps_vendor::vendor_caps`);
//! - registry: the on-chain ModelRegistry read (`model_registry::read_registry_models`), which
//!   stores a name, owner and CID only, so it adds no capability claim.
//!
//! [`list`] and [`get`] are pure over [`CapSources`]; the commands gather the sources. An id that
//! is not in the list is an error, never a default record.

use super::gguf_meta::GgufMeta;
use super::model_caps::{self, CapInputs, ModelCapabilities, ModelOrigin, ServedFacts};
use super::model_caps_vendor::vendor_caps;
use crate::model_provider::ProviderId;
use crate::model_registry::RegistryModel;

/// Emitted when what a model can do may have changed (a model switch, a companion download).
pub const CAPS_CHANGED_EVENT: &str = "model://capabilities-changed";

/// One verified local model and its headers.
#[derive(Debug, Clone)]
pub struct LocalModelFacts {
    pub id: String,
    pub file: String,
    pub gguf: Option<GgufMeta>,
    pub mmproj: Option<GgufMeta>,
}

/// One model behind a provider the member connected.
#[derive(Debug, Clone)]
pub struct CloudModelFacts {
    pub provider: ProviderId,
    pub model: String,
    pub listed: Vec<String>,
    pub connected: bool,
}

/// Everything the list is derived from, read at `as_of_ms`.
#[derive(Debug, Clone, Default)]
pub struct CapSources {
    pub as_of_ms: u64,
    pub local: Vec<LocalModelFacts>,
    pub served: Option<ServedFacts>,
    pub cloud: Vec<CloudModelFacts>,
    pub registry: Vec<RegistryModel>,
}

/// The id of a cloud model: `cloud:<provider id>:<model>` (provider ids contain no `:`).
pub fn cloud_id(provider: &ProviderId, model: &str) -> String {
    format!("cloud:{}:{model}", provider.as_str())
}

/// The capability record of every model in `s`: local first, then cloud, then registry.
pub fn list(s: &CapSources) -> Vec<ModelCapabilities> {
    let local = s.local.iter().map(|m| {
        model_caps::derive(&CapInputs {
            id: m.id.clone(),
            origin: ModelOrigin::Local,
            as_of_ms: s.as_of_ms,
            gguf: m.gguf.clone(),
            mmproj: m.mmproj.clone(),
            served: s.served.clone().filter(|v| v.model_file == m.file),
            ..CapInputs::default()
        })
    });
    let cloud = s.cloud.iter().map(|c| {
        model_caps::derive(&CapInputs {
            id: cloud_id(&c.provider, &c.model),
            origin: ModelOrigin::Cloud,
            as_of_ms: s.as_of_ms,
            vendor: vendor_caps(&c.provider, &c.model, &c.listed, c.connected, s.as_of_ms),
            ..CapInputs::default()
        })
    });
    let registry = s.registry.iter().map(|r| {
        model_caps::derive(&CapInputs {
            id: format!("registry:{}", r.id),
            origin: ModelOrigin::Registry,
            as_of_ms: s.as_of_ms,
            onchain: Some(r.clone()),
            ..CapInputs::default()
        })
    });
    local.chain(cloud).chain(registry).collect()
}

/// The record of `id`; an id that is not reachable now is an error.
pub fn get(s: &CapSources, id: &str) -> Result<ModelCapabilities, String> {
    list(s)
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| format!("no model with id '{id}' is reachable now"))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Gather the sources from the running app. A source that cannot be read (no proxy state yet,
/// the chain unreachable) contributes no models; the others are still listed.
fn gather(app: &tauri::AppHandle) -> CapSources {
    use tauri::Manager;
    let models_dir = app.path().app_data_dir().ok().map(|d| d.join("models"));
    let local = models_dir
        .as_deref()
        .and_then(|d| {
            crate::model_catalog::read_local_models(d)
                .ok()
                .map(|m| (d.to_path_buf(), m))
        })
        .map(|(dir, models)| {
            models
                .into_iter()
                .map(|m| LocalModelFacts {
                    gguf: super::gguf_meta::read(&dir.join(&m.file)),
                    mmproj: None,
                    id: m.id,
                    file: m.file,
                })
                .collect()
        })
        .unwrap_or_default();
    let served = app
        .try_state::<crate::serve::ServeState>()
        .filter(|st| st.0.is_running())
        .and_then(|st| {
            let path = st.0.current_model_path();
            let file = path.file_name()?.to_string_lossy().into_owned();
            Some(ServedFacts {
                model_file: file,
                ctx_size: st.0.ctx_size(),
                mmproj: false,
            })
        });
    let cloud = app
        .try_state::<crate::providers_ipc::ModelProxyState>()
        .and_then(|st| st.get(app).ok())
        .map(|proxy| crate::providers_ipc::status(&proxy))
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.key_configured)
        .filter_map(|p| ProviderId::parse(&p.id).map(|id| (id, p)))
        .flat_map(|(id, p)| {
            let mut models = p.approved_models.clone();
            models.extend(p.listed_models.iter().cloned());
            models.sort();
            models.dedup();
            models.into_iter().map(move |model| CloudModelFacts {
                provider: id.clone(),
                model,
                listed: p.listed_models.clone(),
                connected: p.key_configured,
            })
        })
        .collect();
    let registry = crate::model_registry::read_registry_models(&crate::rpc::RpcClient::citrate())
        .unwrap_or_default();
    CapSources {
        as_of_ms: now_ms(),
        local,
        served,
        cloud,
        registry,
    }
}

/// **Command, model_capabilities_list.** Every reachable model's capability record.
/// Data source: the models dir and GGUF headers, `ServeState`, `providers_status` with the vendor
/// table, and the ModelRegistry read.
#[tauri::command]
pub async fn model_capabilities_list(
    app: tauri::AppHandle,
) -> Result<Vec<ModelCapabilities>, String> {
    crate::blocking::off_main(move || Ok(list(&gather(&app)))).await
}

/// **Command, model_capabilities_get.** One model's record; an unknown id is an error.
/// Data source: the same sources as `model_capabilities_list`.
#[tauri::command]
pub async fn model_capabilities_get(
    app: tauri::AppHandle,
    id: String,
) -> Result<ModelCapabilities, String> {
    crate::blocking::off_main(move || get(&gather(&app), &id)).await
}
