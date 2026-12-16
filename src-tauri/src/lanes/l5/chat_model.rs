//! L5-WP08m (0.6.2 MEDIA lane): an image or video model is never served as the chat model.
//!
//! The model catalog lists every GGUF on Hugging Face, and image and video diffusion models are
//! published as GGUF too (ComfyUI-style files: a `general.architecture` such as `flux` or
//! `ideogram`, no tokenizer). llama-server cannot load one: it exits with "unknown model
//! architecture", the supervisor restarts it, and chat reads a refused connection. This module
//! names such a file from its own header so select and start refuse it in words the member can
//! act on, and so the capability record does not call it a text model.
//!
//! The rule, from header facts only:
//! - a listed image or video architecture is never a chat model (even with tokenizer keys);
//! - a header with no `tokenizer.ggml.*` key cannot be a llama.cpp chat model (every converted
//!   text model, embedding model included, carries its tokenizer);
//! - a header that cannot be read is not judged here (the serve path reports it, as
//!   `refuse_non_base` already does).
//!
//! Data source (Rule 7): the GGUF header bytes of a file in the models folder, read by
//! [`super::gguf_meta::read`]. No network, no key; nothing here deletes a file.

use super::gguf_meta::GgufMeta;

/// What a diffusion model makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
}

/// Why a header is not a chat model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotChat {
    /// A listed image or video diffusion architecture.
    Media { kind: MediaKind, arch: String },
    /// No tokenizer in the header; `arch` is `general.architecture` when present.
    NoTokenizer { arch: Option<String> },
}

/// Image diffusion architectures as GGUF writers name them (ComfyUI-GGUF and stable-diffusion.cpp
/// conversions; `ideogram` from the owner's file, 2026-12-15).
pub const IMAGE_ARCHS: [&str; 11] = [
    "flux",
    "sd1",
    "sd2",
    "sdxl",
    "sd3",
    "aura",
    "hidream",
    "chroma",
    "lumina2",
    "qwen_image",
    "ideogram",
];

/// Video diffusion architectures.
pub const VIDEO_ARCHS: [&str; 5] = ["ltxv", "hyvid", "wan", "cosmos", "mochi"];

/// Hugging Face pipeline tags of image and video generation models.
const MEDIA_PIPELINES: [&str; 5] = [
    "text-to-image",
    "image-to-image",
    "unconditional-image-generation",
    "text-to-video",
    "image-to-video",
];

/// The media kind of a GGUF architecture id (exact, lower case), if it is a diffusion one.
pub fn media_arch(arch: &str) -> Option<MediaKind> {
    if IMAGE_ARCHS.contains(&arch) {
        Some(MediaKind::Image)
    } else if VIDEO_ARCHS.contains(&arch) {
        Some(MediaKind::Video)
    } else {
        None
    }
}

/// Whether a Hugging Face pipeline tag names an image or video generation model.
pub fn is_media_pipeline(tag: &str) -> bool {
    MEDIA_PIPELINES.contains(&tag)
}

/// The media kind a pipeline tag names, if any.
pub fn media_pipeline_kind(tag: &str) -> Option<MediaKind> {
    match tag {
        "text-to-video" | "image-to-video" => Some(MediaKind::Video),
        t if is_media_pipeline(t) => Some(MediaKind::Image),
        _ => None,
    }
}

/// Why this header is not a chat model, or `None` when it may be one.
pub fn not_chat(g: &GgufMeta) -> Option<NotChat> {
    if let Some((arch, kind)) = g
        .architecture
        .as_deref()
        .and_then(|a| media_arch(a).map(|k| (a, k)))
    {
        return Some(NotChat::Media {
            kind,
            arch: arch.to_string(),
        });
    }
    if !g.has_tokenizer {
        return Some(NotChat::NoTokenizer {
            arch: g.architecture.clone(),
        });
    }
    None
}

/// The capability evidence line for a media architecture ("general.architecture = flux (an
/// image model)").
pub fn media_detail(kind: MediaKind, arch: &str) -> String {
    format!("general.architecture = {arch} ({})", kind_words(kind))
}

fn kind_words(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "an image model",
        MediaKind::Video => "a video model",
    }
}

const FIX: &str =
    "Chat needs a text model: pick one in Hermes › Controls › Models. The file is kept.";

/// Refuse `file` as the chat model when its header (`None` = unreadable) says it is not one.
pub fn refusal(file: &str, header: Option<&GgufMeta>) -> Result<(), String> {
    let Some(why) = header.and_then(not_chat) else {
        return Ok(());
    };
    Err(match why {
        NotChat::Media { kind, arch } => format!(
            "'{file}' is {} (its GGUF header says general.architecture = {arch}), not a chat model, so the local chat server cannot run it. {FIX}",
            kind_words(kind)
        ),
        NotChat::NoTokenizer { arch } => {
            let arch = arch.map_or_else(
                || "it has no general.architecture".to_string(),
                |a| format!("general.architecture = {a}"),
            );
            format!(
                "'{file}' has no text tokenizer in its GGUF header ({arch}), so the local chat server cannot load it as a chat model. {FIX}"
            )
        }
    })
}
