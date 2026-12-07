//! L9-WP18 part 2b: the updater's download and install go through Rust, so the post-quantum
//! half of an update's signature is checked over exactly the bytes that are installed.
//!
//! The webview still finds the update with the plugin's `check()` (its handle is a plugin
//! resource, `rid`). Then:
//!
//! - [`update_download_verified`] takes that same handle from the webview's resource table,
//!   downloads it in memory (`Update::download`, which verifies the minisign signature against
//!   the pinned updater key, as before), and runs the gate
//!   ([`super::update_gate::StagedUpdate::verify_for_url`]) over those bytes. Only a gated
//!   download is kept, as the one staged update.
//! - [`update_install_staged`] installs the staged bytes (`Update::install`), and only for the
//!   handle that was downloaded. There is no second download, so the verified bytes are the
//!   installed bytes.
//!
//! Before the owner's key ceremony no release keys are pinned ([`super::update_pq_sig::pinned_release_keys`]
//! is `None`): the gate reads nothing from the feed and minisign alone decides, exactly as the
//! plugin's own `download`/`install` did. Once keys are pinned, an update without a valid
//! Ed25519 + ML-DSA-65 half for every feed entry that names the artifact is refused before
//! anything is installed.
//!
//! Data source (Rule 7): the update feed the plugin read (`Update::raw_json`) and the artifact
//! bytes it downloads from the feed's URL. Progress events are the real byte counts.

use std::sync::Mutex;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{Manager as _, ResourceId, Webview};
use tauri_plugin_updater::Update;

use super::update_gate::StagedUpdate;
use super::update_pq_sig::{pinned_release_keys, PqCheck};

/// Download progress, the same shape the plugin's own `download` sends
/// (`{event: "Started", data: {contentLength}}`, `{event: "Progress", data: {chunkLength}}`,
/// `{event: "Finished"}`), so `updater.ts` keeps its progress code.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "event", content = "data")]
pub enum DownloadEvent {
    #[serde(rename_all = "camelCase")]
    Started {
        content_length: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    Progress {
        chunk_length: usize,
    },
    Finished,
}

/// What a gated download reports to the webview (no bytes, no key material).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StagedView {
    pub version: String,
    /// `"notPinned"` before the key ceremony, `"verified"` once both halves verified.
    pub pq: &'static str,
}

/// The one staged update: the plugin handle it came from and the gated bytes.
struct Staged {
    rid: ResourceId,
    update: Update,
    gated: StagedUpdate,
}

static STAGED: Mutex<Option<Staged>> = Mutex::new(None);

/// The progress events for one download: `Started` once, before the first chunk.
pub(crate) struct Progress<F: FnMut(DownloadEvent)> {
    started: bool,
    send: F,
}

impl<F: FnMut(DownloadEvent)> Progress<F> {
    pub(crate) fn new(send: F) -> Self {
        Self {
            started: false,
            send,
        }
    }

    pub(crate) fn chunk(&mut self, chunk_length: usize, content_length: Option<u64>) {
        if !self.started {
            self.started = true;
            (self.send)(DownloadEvent::Started { content_length });
        }
        (self.send)(DownloadEvent::Progress { chunk_length });
    }
}

pub(crate) fn view(gated: &StagedUpdate) -> StagedView {
    StagedView {
        version: gated.version().to_string(),
        pq: match gated.outcome() {
            PqCheck::NotPinned => "notPinned",
            PqCheck::Verified => "verified",
        },
    }
}

/// The handle `check()` gave the webview must be for the version the member was offered.
pub(crate) fn same_version(offered: &str, handle: &str) -> Result<(), String> {
    if offered == handle {
        Ok(())
    } else {
        Err(format!(
            "the update changed from {offered} to {handle} while it was offered; check again"
        ))
    }
}

/// Download the update the webview holds (`rid`, from the plugin's `check()`), gate it, and keep
/// it as the staged update. Any earlier staged update is dropped first, so a failed download
/// never leaves an older one installable.
/// Data source: the plugin's `Update` handle (`rid`) from `check()`, its `raw_json` feed and the
/// artifact bytes it downloads from the feed's URL.
#[tauri::command]
pub async fn update_download_verified(
    webview: Webview,
    rid: ResourceId,
    version: String,
    on_event: Channel<DownloadEvent>,
) -> Result<StagedView, String> {
    *STAGED.lock().unwrap_or_else(|p| p.into_inner()) = None;
    let update = (*webview
        .resources_table()
        .get::<Update>(rid)
        .map_err(|_| "the update handle is gone; check again".to_string())?)
    .clone();
    same_version(&version, &update.version)?;
    let finished = on_event.clone();
    let mut progress = Progress::new(move |e| {
        let _ = on_event.send(e);
    });
    let bytes = update
        .download(
            |chunk, total| progress.chunk(chunk, total),
            move || {
                let _ = finished.send(DownloadEvent::Finished);
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    let keys = pinned_release_keys();
    let gated = StagedUpdate::verify_for_url(
        keys.as_ref(),
        &update.raw_json,
        &update.version,
        update.download_url.as_str(),
        bytes,
    )?;
    let out = view(&gated);
    *STAGED.lock().unwrap_or_else(|p| p.into_inner()) = Some(Staged { rid, update, gated });
    Ok(out)
}

/// Install the staged update, only for the handle that was downloaded. Called by the restart
/// step after the services are drained (`update_prepare`, CORE-D6).
/// Data source: the staged, gated bytes kept by [`update_download_verified`].
#[tauri::command]
pub async fn update_install_staged(rid: ResourceId) -> Result<(), String> {
    let staged = STAGED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
        .ok_or_else(|| "No verified update is staged; check for updates again.".to_string())?;
    if staged.rid != rid {
        return Err("The staged update is not the one being installed; check again.".into());
    }
    staged
        .update
        .install(staged.gated.bytes())
        .map_err(|e| e.to_string())
}
