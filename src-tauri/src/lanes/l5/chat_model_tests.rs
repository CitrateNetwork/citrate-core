// L5-WP08m (0.6.2 MEDIA lane): a downloaded image or video model is never served as the chat
// model. Owner report 2026-12-15: an Ideogram GGUF from Hugging Face downloaded and verified, was
// selected, and llama-server exited on every start ("unknown model architecture: 'ideogram'"), so
// chat said "model transport error: could not connect". Pure: synthetic headers from
// `gguf_fixture`; the file tests write tiny headers to a temp folder, never a real model.

use super::chat_model::{
    is_media_pipeline, media_arch, not_chat, refusal, MediaKind, NotChat, IMAGE_ARCHS, VIDEO_ARCHS,
};
use super::gguf_fixture::{gemma4_mmproj, gemma4_weights, gguf, V};
use super::gguf_meta::{read_from, GgufMeta};

fn meta(bytes: &[u8]) -> GgufMeta {
    read_from(&mut &bytes[..]).expect("fixture header parses")
}

/// The owner's file's whole header (Ideogram-4.6-dev-Q4_K_M.gguf, read 2026-12-15): four keys, no
/// tokenizer, no context length.
fn ideogram() -> GgufMeta {
    meta(&gguf(
        3,
        &[
            ("general.architecture", V::s("ideogram")),
            ("general.quantization_version", V::U32(2)),
            ("general.file_type", V::U32(15)),
            ("general.name", V::s("Ideogram-4.6-dev-Q4_K_M")),
        ],
    ))
}

fn llama_with_tokenizer() -> GgufMeta {
    meta(&gguf(
        3,
        &[
            ("general.architecture", V::s("llama")),
            ("llama.context_length", V::U32(4096)),
            ("tokenizer.ggml.model", V::s("llama")),
        ],
    ))
}

#[test]
fn the_owners_ideogram_header_is_an_image_model_and_is_refused_for_chat() {
    let g = ideogram();
    assert!(!g.has_tokenizer, "a diffusion header carries no tokenizer");
    assert_eq!(
        not_chat(&g),
        Some(NotChat::Media {
            kind: MediaKind::Image,
            arch: "ideogram".into()
        })
    );
    let err = refusal("Ideogram-4.6-dev-Q4_K_M.gguf", Some(&g)).expect_err("refused");
    for want in [
        "'Ideogram-4.6-dev-Q4_K_M.gguf'",
        "an image model",
        "general.architecture = ideogram",
        "Chat needs a text model",
        "Models",
        "The file is kept",
    ] {
        assert!(err.contains(want), "missing {want:?} in {err}");
    }
    assert!(!err.contains("could not connect"));
}

#[test]
fn every_listed_image_and_video_architecture_is_refused_with_its_kind() {
    for (list, kind, word) in [
        (&IMAGE_ARCHS[..], MediaKind::Image, "an image model"),
        (&VIDEO_ARCHS[..], MediaKind::Video, "a video model"),
    ] {
        assert!(!list.is_empty());
        for arch in list {
            assert_eq!(media_arch(arch), Some(kind), "{arch}");
            // Even with tokenizer keys, a diffusion architecture is never a chat model.
            let g = meta(&gguf(
                3,
                &[
                    ("general.architecture", V::s(arch)),
                    ("tokenizer.ggml.model", V::s("t5")),
                ],
            ));
            let err = refusal("m.gguf", Some(&g)).expect_err(arch);
            assert!(err.contains(word), "{arch}: {err}");
            assert!(
                err.contains(&format!("general.architecture = {arch}")),
                "{err}"
            );
        }
    }
    assert!(IMAGE_ARCHS.iter().all(|a| !VIDEO_ARCHS.contains(a)));
}

#[test]
fn chat_architectures_are_not_media() {
    for arch in [
        "llama", "gemma4", "qwen3", "mistral", "phi3", "clip", "bert", "",
    ] {
        assert_eq!(media_arch(arch), None, "{arch}");
    }
    // Exact names only: a chat model whose name merely contains a media word is not caught.
    assert_eq!(media_arch("wanderer"), None);
    assert_eq!(
        media_arch("FLUX"),
        None,
        "GGUF architecture ids are lower case"
    );
}

#[test]
fn text_models_pass() {
    assert_eq!(not_chat(&llama_with_tokenizer()), None);
    assert!(refusal("llama.gguf", Some(&llama_with_tokenizer())).is_ok());
    let gemma = meta(&gemma4_weights());
    assert!(
        gemma.has_tokenizer,
        "tokenizer.ggml.tokens counts as a tokenizer"
    );
    assert!(refusal("gemma.gguf", Some(&gemma)).is_ok());
}

#[test]
fn a_header_with_no_tokenizer_is_refused_and_says_why() {
    let g = meta(&gguf(3, &[("general.architecture", V::s("mystery"))]));
    assert_eq!(
        not_chat(&g),
        Some(NotChat::NoTokenizer {
            arch: Some("mystery".into())
        })
    );
    let err = refusal("x.gguf", Some(&g)).expect_err("refused");
    assert!(err.contains("no text tokenizer"), "{err}");
    assert!(err.contains("general.architecture = mystery"), "{err}");
    assert!(err.contains("Chat needs a text model"), "{err}");

    let bare = meta(&gguf(3, &[("general.name", V::s("anon"))]));
    assert_eq!(not_chat(&bare), Some(NotChat::NoTokenizer { arch: None }));
    let err = refusal("y.gguf", Some(&bare)).expect_err("refused");
    assert!(err.contains("no general.architecture"), "{err}");
}

#[test]
fn an_unreadable_header_is_left_to_the_serve_path() {
    // Same rule as `refuse_non_base`: a header that cannot be read is not judged here.
    assert!(refusal("u.gguf", None).is_ok());
}

#[test]
fn a_projector_is_not_called_an_image_model() {
    // A projector (clip) has no tokenizer; select refuses it first with its own words
    // (`refuse_non_base`). Here it is only "not a chat model", never an image generator.
    let p = meta(&gemma4_mmproj());
    assert_eq!(
        not_chat(&p),
        Some(NotChat::NoTokenizer {
            arch: Some("clip".into())
        })
    );
}

#[test]
fn media_pipelines_are_image_and_video_generation_only() {
    for p in [
        "text-to-image",
        "image-to-image",
        "unconditional-image-generation",
        "text-to-video",
        "image-to-video",
    ] {
        assert!(is_media_pipeline(p), "{p}");
    }
    for p in [
        "text-generation",
        "image-text-to-text",
        "any-to-any",
        "conversational",
        "feature-extraction",
        "",
    ] {
        assert!(!is_media_pipeline(p), "{p}");
    }
}

#[test]
fn pipeline_kinds_name_image_and_video() {
    use super::chat_model::media_pipeline_kind;
    assert_eq!(media_pipeline_kind("text-to-video"), Some(MediaKind::Video));
    assert_eq!(
        media_pipeline_kind("image-to-video"),
        Some(MediaKind::Video)
    );
    assert_eq!(media_pipeline_kind("text-to-image"), Some(MediaKind::Image));
    assert_eq!(
        media_pipeline_kind("unconditional-image-generation"),
        Some(MediaKind::Image)
    );
    assert_eq!(media_pipeline_kind("text-generation"), None);
}
