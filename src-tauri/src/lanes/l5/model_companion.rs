//! L5-WP07 (planset v060, AR-E7.2 / E7.1, F-16): the vision projector (`mmproj`) of each pinned
//! onboarding model, and its download.
//!
//! Data source (Rule 7): the pinned companion constants below, read from the Hugging Face tree of
//! each model's pinned commit on 2026-11-26 (lane evidence E5): file, size, LFS sha256, repo and
//! commit. The download is the model path's own (`ModelManager::download_and_verify`): pinned
//! size, resumable `.part`, streamed sha256 verify; a file that does not match never verifies.
//! A projector is offered to llama-server only when it is verified against its pin.

use std::path::{Path, PathBuf};

/// A pinned projector of one base model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompanionPin {
    /// The base model's file name (`model::DEFAULT_PIN.file` / `SMALL_PIN.file`).
    pub base_file: &'static str,
    pub file: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
    pub hf_repo: &'static str,
    pub hf_revision: &'static str,
}

/// The projectors of the two onboarding models (E5).
pub const COMPANIONS: [CompanionPin; 2] = [
    CompanionPin {
        base_file: crate::model::DEFAULT_PIN.file,
        file: "mmproj-gemma-4-E4B-it-Q8_0.gguf",
        size_bytes: 559_874_848,
        sha256: "9257f21a0f5358204b4a612cff83fad2e56412f4f607f0049331ce60c0cf9d34",
        hf_repo: crate::model::DEFAULT_PIN.hf_repo,
        hf_revision: crate::model::DEFAULT_PIN.hf_revision,
    },
    CompanionPin {
        base_file: crate::model::SMALL_PIN.file,
        file: "mmproj-gemma-4-E2B-it-Q8_0.gguf",
        size_bytes: 557_368_096,
        sha256: "042cc2561806cd3b5cb5efb25cab76911e3100c43cc09d854904f921924b1429",
        hf_repo: crate::model::SMALL_PIN.hf_repo,
        hf_revision: crate::model::SMALL_PIN.hf_revision,
    },
];

/// The pinned projector of `base_file`, if it has one. None is ever guessed for another model.
pub fn companion_for(base_file: &str) -> Option<&'static CompanionPin> {
    COMPANIONS.iter().find(|c| c.base_file == base_file)
}

/// The download URL: the pinned commit, never a branch.
pub fn companion_url(c: &CompanionPin) -> String {
    format!(
        "https://huggingface.co/{}/resolve/{}/{}",
        c.hf_repo, c.hf_revision, c.file
    )
}

/// Download and verify `c` into `dir` through the model download path (`transport` serves the
/// bytes; production passes `UreqModelTransport::new(companion_url(c))`).
pub fn download_companion(
    dir: &Path,
    c: &CompanionPin,
    transport: Box<dyn crate::model::ModelTransport>,
    on_progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    crate::model::ModelManager::new(
        dir.to_path_buf(),
        transport,
        c.sha256.to_string(),
        c.size_bytes,
    )
    .with_file(c.file.to_string())
    .download_and_verify(
        crate::model::ExistingFile::ResumeUnverified,
        || Ok(()),
        on_progress,
    )
    .map_err(|e| e.to_string())
}

/// The projector path for `base_file` when its pinned projector is in `dir` and verified against
/// the pinned sha256; otherwise none, so an unverified file is never passed to llama-server.
pub fn verified_companion(dir: &Path, base_file: &str) -> Option<PathBuf> {
    let c = companion_for(base_file)?;
    crate::model::verified_sha256(dir, c.file)
        .filter(|h| h.eq_ignore_ascii_case(c.sha256))
        .map(|_| dir.join(c.file))
}

/// What the Local model card shows about the selected model's projector.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionStatus {
    pub base_file: String,
    /// The projector's file name; none when the model has no pinned projector.
    pub file: Option<String>,
    pub size_bytes: Option<u64>,
    /// Downloaded and verified against its pin.
    pub verified: bool,
    /// Passed to the running llama-server as `--mmproj`.
    pub in_use: bool,
}

/// The status of `base_file`'s projector in `dir`; `served` is the server's `--mmproj` path.
pub fn status_of(dir: &Path, base_file: &str, served: Option<&Path>) -> CompanionStatus {
    let c = companion_for(base_file);
    let verified = verified_companion(dir, base_file);
    CompanionStatus {
        base_file: base_file.to_string(),
        file: c.map(|c| c.file.to_string()),
        size_bytes: c.map(|c| c.size_bytes),
        in_use: verified.as_deref().is_some_and(|v| served == Some(v)),
        verified: verified.is_some(),
    }
}

fn selected(app: &tauri::AppHandle) -> Result<(PathBuf, String, Option<PathBuf>), String> {
    use tauri::Manager;
    let st = app
        .try_state::<crate::serve::ServeState>()
        .ok_or("internal: serve state unavailable")?;
    let path = st.0.current_model_path();
    let base = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("models");
    Ok((dir, base, st.0.mmproj()))
}

/// **Command, model_companion_status.** The selected model's projector: pinned file and size,
/// verified, in use.
/// Data source: `ServeState` (selected model, `--mmproj`), the pins above, the models dir.
#[tauri::command]
pub async fn model_companion_status(app: tauri::AppHandle) -> Result<CompanionStatus, String> {
    crate::blocking::off_main(move || {
        let (dir, base, served) = selected(&app)?;
        Ok(status_of(&dir, &base, served.as_deref()))
    })
    .await
}

/// **Command, model_companion_download.** Download and verify the selected model's pinned
/// projector, then restart llama-server with `--mmproj` (only for that base model).
/// Data source: Hugging Face at the pinned commit (`companion_url`), verified against the pin.
#[tauri::command]
pub async fn model_companion_download(app: tauri::AppHandle) -> Result<CompanionStatus, String> {
    crate::blocking::off_main(move || {
        use tauri::Manager;
        let (dir, base, _) = selected(&app)?;
        let c = companion_for(&base)
            .ok_or_else(|| format!("{base} has no pinned image-understanding projector"))?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let transport = Box::new(
            crate::model::UreqModelTransport::new(companion_url(c))
                .with_expected_total(c.size_bytes),
        );
        download_companion(&dir, c, transport, |_, _| {})?;
        let path = verified_companion(&dir, &base)
            .ok_or("the projector did not verify against its pinned checksum")?;
        let st = app
            .try_state::<crate::serve::ServeState>()
            .ok_or("internal: serve state unavailable")?;
        st.0.set_mmproj_for_model(path, &base)?;
        if st.0.is_running() {
            let model = st.0.current_model_path();
            let plan =
                crate::serve_plan::plan_or_unsized(crate::serve_plan::plan_for_model(&app, &model));
            st.0.select_model_planned(model, true, plan)
                .map_err(|e| e.to_string())?;
        }
        Ok(status_of(&dir, &base, st.0.mmproj().as_deref()))
    })
    .await
}
