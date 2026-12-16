//! L5-WP08 (planset v060, L5_MODELS_MULTIMODAL_LORA 4): an image made for the chat.
//!
//! `media_generate_for_chat` is the agent's `image_generate` tool body in core. It adds nothing
//! new to how an image is made: it runs the existing `media_generate_image` command (route check,
//! Local model only, the one-time consent for a provider route, the write folder grant, the
//! base64-only reply, the gallery record) and then shapes the saved gallery item into the frozen
//! `ChatImageResult` the chat renders, and emits `media://generated`.
//!
//! What it adds: when the caller names no folder, the image goes to the member's only live write
//! folder grant; with none, or with several, it refuses and says why (it never picks one of
//! several for the member). The prompt cap is checked before anything else is read.
//!
//! Data sources (Rule 7): the routes, grants and gallery of `crate::media` (`media.json` settings,
//! `agent_grants` folder grants, `<app data>/media/gallery.json`); the width and height are read
//! from the saved file's own header bytes (PNG IHDR, JPEG SOF, WebP VP8/VP8L/VP8X), never from
//! the requested size. L5-WP08n: the bytes of the saved file are also sealed into the media store
//! (`lanes::l4::media_intake`, the same at-rest envelope as chat history: a per-file AES-256-GCM key
//! wrapped under ML-KEM-768), so the reply shows the image from its sealed copy and the copy
//! follows the chat's retention. Nothing here signs or holds a wallet key; the store's media key
//! never leaves the store.

use serde::Serialize;
use serde_json::Value;

use crate::lanes::l4::media_intake;
use crate::media::{GalleryItem, Target, MAX_PROMPT_CHARS};

/// The size asked for when the caller names none (one of `media::SIZES`).
pub const DEFAULT_SIZE: &str = "1024x1024";

/// What the chat shows for one generated image (frozen v1, L5 section 3.1). The bytes are read
/// with the existing `media_read(galleryId)`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatImageResult {
    pub gallery_id: String,
    pub mime: String,
    /// From the file's header; `None` when the header could not be read.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// `local` or `remote`.
    pub route: String,
    /// Where the prompt went (the route's destination).
    pub host: String,
    /// The route's cost line, as shown before the image was made.
    pub cost_line: String,
    /// The provider's reported usage, when it sent one.
    pub usage: Option<Value>,
    /// L5-WP08n: the sealed copy in the media store (`lanes::l4::media_intake`), read with
    /// `media_intake_get`. Additive: absent when no copy was kept, so v1 readers see v1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blob_id: Option<String>,
    /// The copy's sha256 (lower-case hex), with `blob_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// The copy's size in bytes, with `blob_id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// Why no sealed copy was kept (the image itself was still saved in the folder).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept_error: Option<String>,
}

/// The `media://generated` event payload (frozen v1).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GeneratedEvent {
    gallery_id: String,
    conversation_id: Option<String>,
    message_id: Option<String>,
}

/// The prompt must be non-empty and within [`MAX_PROMPT_CHARS`].
pub fn check_prompt(prompt: &str) -> Result<(), String> {
    let p = prompt.trim();
    if p.is_empty() {
        return Err("describe the image first".into());
    }
    if p.chars().count() > MAX_PROMPT_CHARS {
        return Err(format!(
            "the description is longer than {MAX_PROMPT_CHARS} characters"
        ));
    }
    Ok(())
}

/// The folder grant to save into: the one named, else the only live write folder.
pub fn pick_grant(targets: &[Target], requested: Option<&str>) -> Result<String, String> {
    if let Some(id) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(id.to_string());
    }
    match targets {
        [] => Err("There is no folder to save the image into. Grant a folder with write access in Settings > App > Hermes folder access first.".into()),
        [only] => Ok(only.grant_id.clone()),
        several => Err(format!(
            "Several folders can take the image ({}); say which one.",
            several
                .iter()
                .map(|t| t.root.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

fn be16(b: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as u32)
}

fn le24(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at + 3)?;
    Some(s[0] as u32 | (s[1] as u32) << 8 | (s[2] as u32) << 16)
}

/// Width and height from a PNG, JPEG or WebP header. `None` for anything else or a short file.
pub fn image_dims(b: &[u8]) -> Option<(u32, u32)> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        if b.get(12..16)? != b"IHDR" {
            return None;
        }
        let w = u32::from_be_bytes(b.get(16..20)?.try_into().ok()?);
        let h = u32::from_be_bytes(b.get(20..24)?.try_into().ok()?);
        return Some((w, h));
    }
    if b.starts_with(b"\xff\xd8") {
        let mut i = 2;
        while i + 4 <= b.len() {
            if b[i] != 0xFF {
                return None;
            }
            let m = b[i + 1];
            // SOF0..SOF15, except DHT (C4), JPG (C8) and DAC (CC).
            if (0xC0..=0xCF).contains(&m) && ![0xC4, 0xC8, 0xCC].contains(&m) {
                let h = be16(b, i + 5)?;
                let w = be16(b, i + 7)?;
                return Some((w, h));
            }
            i += 2 + be16(b, i + 2)? as usize;
        }
        return None;
    }
    if b.len() >= 16 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return match b.get(12..16)? {
            b"VP8X" => Some((le24(b, 24)? + 1, le24(b, 27)? + 1)),
            b"VP8 " => {
                let w = u16::from_le_bytes(b.get(26..28)?.try_into().ok()?) & 0x3FFF;
                let h = u16::from_le_bytes(b.get(28..30)?.try_into().ok()?) & 0x3FFF;
                Some((w as u32, h as u32))
            }
            b"VP8L" => {
                let v = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
                Some(((v & 0x3FFF) + 1, ((v >> 14) & 0x3FFF) + 1))
            }
            _ => None,
        };
    }
    None
}

/// The chat record of a saved gallery item.
pub fn chat_result(item: &GalleryItem, dims: Option<(u32, u32)>) -> ChatImageResult {
    ChatImageResult {
        gallery_id: item.id.clone(),
        mime: item.mime.clone(),
        width: dims.map(|d| d.0),
        height: dims.map(|d| d.1),
        route: item.route.clone(),
        host: item.destination.clone(),
        cost_line: item.cost.clone(),
        usage: item.usage.clone(),
        blob_id: None,
        sha256: None,
        bytes: None,
        kept_error: None,
    }
}

/// L5-WP08n: seal a copy of the saved image (`bytes`, `None` when the file could not be read
/// back) into the media store, under the store's own flag (`flag`: the value of
/// [`media_intake::FLAG`]). Data source: the bytes of the file core just saved.
pub fn seal_copy(
    store: &media_intake::MediaStore<'_>,
    flag: Option<&str>,
    item: &GalleryItem,
    bytes: Option<&[u8]>,
) -> Result<media_intake::MediaRef, String> {
    if !media_intake::flag_on(flag) {
        return Err(format!(
            "media keeping is off on this device ({})",
            media_intake::FLAG
        ));
    }
    let bytes = bytes.ok_or_else(|| "the saved image could not be read back".to_string())?;
    let name = std::path::Path::new(&item.path)
        .file_name()
        .map_or_else(|| "image".to_string(), |n| n.to_string_lossy().into_owned());
    store.put(&name, &item.mime, None, Some(bytes.to_vec()))
}

/// The chat record with the sealed copy, or the reason there is none.
pub fn with_copy(
    mut r: ChatImageResult,
    copy: Result<media_intake::MediaRef, String>,
) -> ChatImageResult {
    match copy {
        Ok(c) => {
            r.blob_id = Some(c.blob_id);
            r.sha256 = Some(c.sha256);
            r.bytes = Some(c.bytes);
        }
        Err(e) => r.kept_error = Some(e),
    }
    r
}

/// **media_generate_for_chat**: make one image on `route` for the chat and save it into
/// `grant_id` (or the only write folder). A provider route needs `consent_id` from
/// `media_consent_prepare`, exactly like the Media view. `size` (default [`DEFAULT_SIZE`]) is checked
/// against `media::SIZES` by `media_generate_image`, before any backend is asked.
/// Data source: the image route's backend reply (base64 bytes only), written into the folder grant
/// and recorded in `<app data>/media/gallery.json`.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn media_generate_for_chat(
    app: tauri::AppHandle,
    prompt: String,
    size: Option<String>,
    route: String,
    grant_id: Option<String>,
    consent_id: Option<String>,
    conversation_id: Option<String>,
    message_id: Option<String>,
) -> Result<ChatImageResult, String> {
    check_prompt(&prompt)?;
    let grant = match grant_id {
        Some(g) => pick_grant(&[], Some(&g))?,
        None => {
            let opts = crate::media::media_options(app.clone()).await?;
            if let Some(e) = opts.targets_error {
                return Err(e);
            }
            pick_grant(&opts.targets, None)?
        }
    };
    let size = size.unwrap_or_else(|| DEFAULT_SIZE.to_string());
    let item =
        crate::media::media_generate_image(app.clone(), route, prompt, size, grant, consent_id)
            .await?;
    let path = item.path.clone();
    let saved = item.clone();
    let dir = media_intake::media_dir(&app);
    let (dims, copy) = crate::blocking::off_main(move || {
        let bytes = crate::media::read_gallery_file(std::path::Path::new(&path)).ok();
        let dims = bytes.as_deref().and_then(image_dims);
        // L5-WP08n: a sealed copy for the chat (the member's folder keeps its own copy).
        let copy = dir.and_then(|d| {
            let keyring = crate::custody::OsKeyring::legacy();
            let store = media_intake::MediaStore::new(d, &keyring);
            let flag = std::env::var(media_intake::FLAG).ok();
            seal_copy(&store, flag.as_deref(), &saved, bytes.as_deref())
        });
        Ok::<_, String>((dims, copy))
    })
    .await?;
    let result = with_copy(chat_result(&item, dims), copy);
    use tauri::Emitter;
    let _ = app.emit(
        "media://generated",
        GeneratedEvent {
            gallery_id: item.id.clone(),
            conversation_id,
            message_id,
        },
    );
    Ok(result)
}
