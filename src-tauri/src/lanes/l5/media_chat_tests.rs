// L5-WP08: the chat-image contract over the existing media routes (L5_MODELS_MULTIMODAL_LORA 4).
//
// BDD map:
// - "the file is saved only in the workspace folder grant": `a_missing_grant_picks_the_only_write_folder`,
//   `no_write_folder_is_an_honest_refusal`, `several_write_folders_need_a_choice`.
// - "the reply shows the image inline with its route and cost line": `chat_result_carries_route_host_and_cost_line`,
//   `image_dims_read_from_the_bytes`.
// - "No route": the tool picks the route from media_options and passes its reason on
//   (src/models/imageTool.test.ts `no route is an honest refusal`).
// - Spec RED names: `tool_prompt_is_capped`, `provider_route_respects_local_only`,
//   `generate_for_chat_returns_gallery_item_and_cost_line`.

use super::media_chat::*;
use crate::media::{GalleryItem, MediaKind, Target, MAX_PROMPT_CHARS};

fn target(id: &str, root: &str) -> Target {
    Target {
        grant_id: id.into(),
        root: root.into(),
    }
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
    v.extend_from_slice(&13u32.to_be_bytes());
    v.extend_from_slice(b"IHDR");
    v.extend_from_slice(&w.to_be_bytes());
    v.extend_from_slice(&h.to_be_bytes());
    v.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    v
}

fn item() -> GalleryItem {
    GalleryItem {
        id: "m1-abcd".into(),
        kind: MediaKind::Image,
        path: "/x/image.png".into(),
        grant_id: "g1".into(),
        prompt: "a lemon".into(),
        route: "remote".into(),
        destination: "api.openai.com".into(),
        model: "gpt-image-1".into(),
        created_at: 1,
        bytes: 10,
        mime: "image/png".into(),
        cost:
            "Billed by api.openai.com to your key; the price is set by the provider, not by Citrate"
                .into(),
        usage: Some(serde_json::json!({"total_tokens": 7})),
    }
}

#[test]
fn a_missing_grant_picks_the_only_write_folder() {
    assert_eq!(pick_grant(&[target("g1", "/a")], None).unwrap(), "g1");
    // An explicit id is passed through: core's target_root re-checks it before anything runs.
    assert_eq!(pick_grant(&[], Some("g9")).unwrap(), "g9");
}

#[test]
fn no_write_folder_is_an_honest_refusal() {
    let e = pick_grant(&[], None).unwrap_err();
    assert!(e.contains("no folder"), "{e}");
    assert!(e.contains("Settings"), "{e}");
}

#[test]
fn several_write_folders_need_a_choice() {
    let e = pick_grant(&[target("g1", "/a/Pictures"), target("g2", "/b/Out")], None).unwrap_err();
    assert!(e.contains("/a/Pictures") && e.contains("/b/Out"), "{e}");
}

#[test]
fn image_dims_read_from_the_bytes() {
    assert_eq!(image_dims(&png(1024, 1536)), Some((1024, 1536)));
    // JPEG: SOI, an APP0 segment, then SOF0 with height 300 and width 200.
    let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
    j.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0x2C, 0x00, 0xC8, 0x03]);
    assert_eq!(image_dims(&j), Some((200, 300)));
    // WebP VP8X: 24-bit width-1 and height-1.
    let mut w = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
    w.extend_from_slice(&[10, 0, 0, 0, 0, 0, 0, 0]);
    w.extend_from_slice(&[0xFF, 0x01, 0x00, 0xFF, 0x03, 0x00]);
    assert_eq!(image_dims(&w), Some((512, 1024)));
    // Truncated or unknown bytes give no size, never a guess.
    assert_eq!(image_dims(&png(1, 1)[..20]), None);
    assert_eq!(image_dims(b"GIF89a"), None);
}

#[test]
fn chat_result_carries_route_host_and_cost_line() {
    let r = chat_result(&item(), Some((1024, 1024)));
    assert_eq!(r.gallery_id, "m1-abcd");
    assert_eq!(r.route, "remote");
    assert_eq!(r.host, "api.openai.com");
    assert!(r.cost_line.starts_with("Billed by api.openai.com"));
    assert_eq!((r.width, r.height), (Some(1024), Some(1024)));
    let v = serde_json::to_value(&r).unwrap();
    // The frozen v1 field names (L5 section 3.1, ChatImageResult).
    for k in [
        "galleryId",
        "mime",
        "width",
        "height",
        "route",
        "host",
        "costLine",
        "usage",
    ] {
        assert!(v.get(k).is_some(), "missing {k}: {v}");
    }
}

#[test]
fn generate_for_chat_returns_gallery_item_and_cost_line() {
    // The command result is the gallery item core saved, never a value the webview supplied.
    let src = include_str!("media_chat.rs");
    let cmd = &src[src
        .find("pub async fn media_generate_for_chat(")
        .expect("command")..];
    let gen = cmd
        .find("crate::media::media_generate_image(")
        .expect("delegates to the media command");
    let res = cmd
        .find("chat_result(&item,")
        .expect("result from the saved item");
    assert!(gen < res);
    assert!(
        cmd.contains("\"media://generated\""),
        "emits the frozen event"
    );
}

#[test]
fn tool_prompt_is_capped() {
    assert!(check_prompt("a lemon").is_ok());
    assert!(check_prompt("   ").is_err());
    let long = "x".repeat(MAX_PROMPT_CHARS + 1);
    assert!(check_prompt(&long)
        .unwrap_err()
        .contains(&MAX_PROMPT_CHARS.to_string()));
    // Checked before anything else runs (no grant read, no backend).
    let src = include_str!("media_chat.rs");
    let cmd = &src[src
        .find("pub async fn media_generate_for_chat(")
        .expect("command")..];
    assert!(
        cmd.find("check_prompt(&prompt)?").expect("cap")
            < cmd.find("media_options(").expect("options")
    );
}

#[test]
fn provider_route_respects_local_only() {
    // K2: the chat command never posts to a provider itself. It goes through
    // media_generate_image, whose remote post takes core's one-time consent and checks Local
    // model only first (media_tests::media_commands_check_local_model_only_before_anything_remote).
    let src = include_str!("media_chat.rs");
    for banned in [
        "post_to_provider",
        "remote_image_post",
        "authorize_once",
        "ureq::",
    ] {
        assert!(!src.contains(banned), "{banned} in media_chat.rs");
    }
}
