//! L5-WP13 (AR-E7.5): adapter serving, moved out of `fl_rounds.rs` with no behaviour change.
//!
//! What lives here: which adapter llama-server may load (`authorize_load`), the app's
//! content-addressed adapter store (`<app data>/adapters/<sha256>.gguf`), the restart with or
//! without `--lora`, the re-apply before a start, and the base-switch rule. `fl_rounds.rs` keeps
//! the eval gate, its records and the three commands (`fl_adapter_gate`, `fl_adapter_load`,
//! `fl_adapter_unload`, names frozen), and re-exports these functions, so every existing caller
//! (`serve.rs`, `model_catalog.rs`, L8's `fl_adapter_fetch.rs`) keeps its `fl_rounds::…` path.
//! The model of these rules is `formal/FlRoundGate.tla` (Load, Gate/LoadedIsAccepted, Restart);
//! it is unchanged by the move.
//!
//! Data sources (Rule 7):
//! - **Gate records and the remembered adapter:** `fl_rounds.json` in app data, through the
//!   managed `FlRounds` state (L8's gate writes them; nothing here writes a gate record).
//! - **Adapter bytes:** the file the gate hashed, copied into `<app data>/adapters/` and
//!   re-hashed on every use (TOCTOU), never served from the member's own path.
//! - **What is served:** the managed `ServeState` (`LlamaServerManager`: the model path, the
//!   `--lora` setting, running or not).

use std::path::{Path, PathBuf};

use crate::fl_rounds::{
    hash_file, is_sha256_hex, model_stem, AdapterGateRecord, FlRounds, GateVerdict,
};

/// Where an accepted adapter is served from: `<store>/<sha256>.gguf`, a copy the app owns.
pub fn adapter_store_path(store: &Path, sha: &str) -> PathBuf {
    store.join(format!("{}.gguf", sha.to_ascii_lowercase()))
}

/// The adapter path llama-server may load, or why not.
///
/// llama-server re-reads `--lora` on every (crash) restart, so it is never pointed at the file the
/// member picked: the verified bytes are copied into the app's adapter store under their hash and
/// served from there. A copy already in place is re-hashed before reuse; a bad copy is removed.
pub fn authorize_load(
    fl: &FlRounds,
    sha: &str,
    current_model_file: &str,
    store: &Path,
) -> Result<PathBuf, String> {
    let sha = sha.trim().to_ascii_lowercase();
    if !is_sha256_hex(&sha) {
        return Err("the adapter hash must be a sha256 hex string (64 characters)".into());
    }
    let rec = fl
        .gate(&sha)
        .ok_or_else(|| "this adapter has not been through the eval gate".to_string())?;
    if rec.decision.verdict != GateVerdict::Accept {
        return Err(format!(
            "the eval gate rejected this adapter: {}",
            rec.decision.reasons.join("; ")
        ));
    }
    if model_stem(&rec.base_model) != model_stem(current_model_file) {
        return Err(format!(
            "the adapter was measured on base model {} but {} is selected; select that base model first",
            rec.base_model, current_model_file
        ));
    }
    let dest = adapter_store_path(store, &sha);
    if dest.exists() {
        match hash_file(&dest) {
            Ok((h, true)) if h == sha => return Ok(dest),
            _ => {
                std::fs::remove_file(&dest).map_err(|e| {
                    format!("a stored adapter copy is damaged and could not be removed ({e})")
                })?;
            }
        }
    }
    std::fs::create_dir_all(store).map_err(|e| e.to_string())?;
    let part = store.join(format!("{sha}.gguf.part"));
    std::fs::copy(&rec.adapter_path, &part)
        .map_err(|e| format!("cannot copy the adapter into the app's store ({e})"))?;
    match hash_file(&part) {
        Ok((h, true)) if h == sha => {}
        _ => {
            let _ = std::fs::remove_file(&part);
            return Err("the adapter file changed since the eval gate; run the gate again".into());
        }
    }
    std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// After a restart: the remembered adapter's served path, if it may be put back now. `None` when
/// nothing is remembered or another base is served (it stays remembered for that base). Goes
/// through [`authorize_load`], so the latest gate record must still be ACCEPT for this base and
/// the copy is re-hashed.
pub fn restore_active(
    fl: &FlRounds,
    current_model_file: &str,
    store: &Path,
) -> Result<Option<PathBuf>, String> {
    let Some(a) = fl.active() else {
        return Ok(None);
    };
    if model_stem(&a.base_model) != model_stem(current_model_file) {
        return Ok(None);
    }
    authorize_load(fl, &a.sha256, current_model_file, store).map(Some)
}

/// After a new gate record for an adapter: must the served adapter be dropped? Yes when it is this
/// adapter and the new record no longer allows it on the served base (a REJECT, or an ACCEPT
/// measured on a different base). Found by TLC (`FlRoundGate.tla`, LoadedIsAccepted).
pub fn must_unload_after_gate(
    rec: &AdapterGateRecord,
    served_lora: Option<&Path>,
    store: &Path,
    current_model_file: &str,
) -> bool {
    if served_lora != Some(adapter_store_path(store, &rec.adapter_sha256).as_path()) {
        return false;
    }
    rec.decision.verdict != GateVerdict::Accept
        || model_stem(&rec.base_model) != model_stem(current_model_file)
}

/// `<app data>/adapters`.
pub fn adapter_store(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("adapters"))
}

/// Gate decisions, adapter loads and unloads run one at a time, so a reject recorded while a load
/// is in progress is seen by that load (and a load never lands after the reject that unloaded it).
pub fn adapter_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

/// What to serve: no adapter, or one authorized for the named base model file.
pub enum LoraChoice {
    None,
    For {
        path: PathBuf,
        base_model_file: String,
    },
}

/// Set the adapter choice and, if llama-server is running, restart it on the same base model.
pub fn restart_with_lora(
    app: &tauri::AppHandle,
    serve: &tauri::State<'_, crate::serve::ServeState>,
    lora: LoraChoice,
) -> Result<(), String> {
    let previous = serve.0.lora();
    match lora {
        LoraChoice::None => serve.0.set_lora(None),
        LoraChoice::For {
            path,
            base_model_file,
        } => serve.0.set_lora_for_model(path, &base_model_file)?,
    }
    if !serve.0.is_running() {
        return Ok(());
    }
    let path = serve.0.current_model_path();
    let ready = match (path.parent(), path.file_name()) {
        (Some(dir), Some(file)) => crate::model::is_file_ready(dir, &file.to_string_lossy()),
        _ => false,
    };
    let plan = crate::serve_plan::plan_or_unsized(crate::serve_plan::plan_for_model(app, &path));
    // Same base model path, so the restart keeps the adapter just set. A refused restart (model
    // not ready) stops nothing, and the previous adapter setting is put back.
    if let Err(e) = serve.0.select_model_planned(path, ready, plan) {
        serve.0.set_lora(previous);
        return Err(e.to_string());
    }
    Ok(())
}

/// Does an unload have anything to do? Only when an adapter is served or remembered for a
/// put-back; otherwise it must not restart llama-server for nothing.
pub fn unload_needed(served: bool, remembered: bool) -> bool {
    served || remembered
}

/// Before the local model server starts: put the remembered adapter back if it still passes the
/// load checks for the base about to be served. Never fails the start; a refusal is kept for
/// `fl_overview`. Runs only while the server is stopped and no adapter is set.
pub fn reapply_before_start(app: &tauri::AppHandle) {
    let (Some(fl), Some(serve)) = (
        tauri::Manager::try_state::<FlRounds>(app),
        tauri::Manager::try_state::<crate::serve::ServeState>(app),
    ) else {
        return;
    };
    if serve.0.is_running() || serve.0.lora().is_some() {
        return;
    }
    // One at a time with gate decisions, loads and unloads.
    let _serial = adapter_lock();
    match adapter_store(app) {
        Ok(store) => reapply_into(&fl, &serve.0, &store),
        Err(e) => fl.note_restore(Some(e)),
    }
}

/// The body of [`reapply_before_start`] over an explicit server manager and adapter store.
pub fn reapply_into(fl: &FlRounds, serve: &crate::serve::LlamaServerManager, store: &Path) {
    if serve.is_running() || serve.lora().is_some() {
        return;
    }
    let base = serve.current_model_file();
    match restore_active(fl, &base, store) {
        // Bound to the base it was checked for, as a load is.
        Ok(Some(path)) => match serve.set_lora_for_model(path, &base) {
            Ok(()) => fl.note_restore(None),
            Err(e) => fl.note_restore(Some(format!(
                "The adapter you loaded earlier was not put back: {e}"
            ))),
        },
        Ok(None) => fl.note_restore(None),
        Err(e) => {
            eprintln!("citrate-core: fl_rounds: the remembered adapter was not re-applied: {e}");
            fl.note_restore(Some(format!(
                "The adapter you loaded earlier was not put back: {e}"
            )));
        }
    }
}

/// Does selecting `next` drop the served adapter? Yes when one is set and the base changes.
pub fn base_switch_drops_adapter(lora: Option<&Path>, current: &Path, next: &Path) -> bool {
    lora.is_some() && current != next
}

/// After the member switched the base model while an adapter was loaded: the adapter belongs to
/// the old base, so it is no longer remembered.
pub fn forget_after_base_switch(app: &tauri::AppHandle) {
    if let Some(fl) = tauri::Manager::try_state::<FlRounds>(app) {
        if let Err(e) = fl.forget_active() {
            eprintln!(
                "citrate-core: fl_rounds: could not forget the adapter after a base switch: {e}"
            );
        }
    }
}
