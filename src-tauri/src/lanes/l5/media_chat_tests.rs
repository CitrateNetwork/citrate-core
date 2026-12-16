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

// ---------------------------------------------------------------------------------------------
// L5-WP08n (0.6.2 MEDIA): every image made for the chat is also sealed into the media store
// (`lanes::l4::media_intake`: ML-KEM-768-wrapped AES-256-GCM per file), so the reply can show it
// from the sealed copy and it follows the chat's retention. The copy in the granted folder stays
// as the member asked.
// ---------------------------------------------------------------------------------------------

use crate::custody::{CustodyError, Keyring};
use crate::lanes::l4::media_intake::{MediaRef, MediaStore};

#[derive(Default)]
struct MemKeyring(std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>);

impl Keyring for MemKeyring {
    fn get(&self, a: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.0.lock().unwrap().get(a).cloned())
    }
    fn set(&self, a: &str, s: &[u8]) -> std::result::Result<(), CustodyError> {
        self.0.lock().unwrap().insert(a.to_string(), s.to_vec());
        Ok(())
    }
    fn delete(&self, a: &str) -> std::result::Result<(), CustodyError> {
        self.0.lock().unwrap().remove(a);
        Ok(())
    }
}

struct DeadKeyring;

impl Keyring for DeadKeyring {
    fn get(&self, _a: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn set(&self, _a: &str, _s: &[u8]) -> std::result::Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn delete(&self, _a: &str) -> std::result::Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
}

fn media_tmp(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!(
        "citrate-l5-wp08n-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn a_generated_image_is_sealed_and_opens_to_the_same_bytes() {
    let dir = media_tmp("seal");
    let kr = MemKeyring::default();
    let store = MediaStore::new(&dir, &kr);
    let bytes = png(512, 512);
    let copy = seal_copy(&store, None, &item(), Some(&bytes)).expect("sealed");
    assert_eq!(copy.bytes, bytes.len() as u64);
    assert!(!copy.by_reference);
    assert_eq!(&store.get(&copy.blob_id).expect("opens")[..], &bytes[..]);
    // Sealed on disk: the PNG signature is not in any file of the store.
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let raw = std::fs::read(e.path()).unwrap();
        assert!(
            !raw.windows(4).any(|w| w == b"IHDR"),
            "{:?} holds plaintext",
            e.path()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_copy_is_refused_honestly_and_the_image_is_still_returned() {
    let dir = media_tmp("refuse");
    let kr = MemKeyring::default();
    let store = MediaStore::new(&dir, &kr);
    let off = seal_copy(&store, Some("off"), &item(), Some(&png(1, 1))).unwrap_err();
    assert!(off.contains("CITRATE_MEDIA_INTAKE"), "{off}");
    let unread = seal_copy(&store, None, &item(), None).unwrap_err();
    assert!(unread.contains("could not be read"), "{unread}");
    let dead = DeadKeyring;
    let closed = seal_copy(
        &MediaStore::new(&dir, &dead),
        None,
        &item(),
        Some(&png(1, 1)),
    )
    .unwrap_err();
    assert!(closed.contains("keychain"), "{closed}");

    let r = with_copy(chat_result(&item(), Some((1, 1))), Err(closed.clone()));
    assert_eq!(r.blob_id, None);
    assert_eq!(r.kept_error.as_deref(), Some(closed.as_str()));
    assert_eq!(
        r.gallery_id, "m1-abcd",
        "the image itself is still reported"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_result_carries_the_sealed_copy_and_keeps_the_frozen_shape_without_one() {
    let plain = serde_json::to_value(chat_result(&item(), None)).unwrap();
    for k in ["blobId", "sha256", "bytes", "keptError"] {
        assert!(
            plain.get(k).is_none(),
            "{k} must be absent with no copy: {plain}"
        );
    }
    // Built from its wire form, so a later additive field of the store's answer needs no edit here.
    let copy: MediaRef = serde_json::from_value(serde_json::json!({
        "blobId": "0123456789abcdef0123456789abcdef",
        "sha256": "ab".repeat(32),
        "bytes": 42
    }))
    .expect("a MediaRef");
    let r = with_copy(chat_result(&item(), None), Ok(copy));
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["blobId"], "0123456789abcdef0123456789abcdef");
    assert_eq!(v["sha256"], "ab".repeat(32));
    assert_eq!(v["bytes"], 42);
    assert!(v.get("keptError").is_none());
}

#[test]
fn tripwire_the_command_seals_the_saved_bytes_before_it_answers() {
    let src = include_str!("media_chat.rs");
    let cmd = &src[src
        .find("pub async fn media_generate_for_chat(")
        .expect("command")..];
    let read = cmd
        .find("read_gallery_file(")
        .expect("reads the saved file");
    let seal = cmd.find("seal_copy(").expect("seals a copy");
    let answer = cmd.find("with_copy(").expect("puts the copy in the result");
    let emit = cmd.find("\"media://generated\"").expect("emits");
    assert!(read < seal && seal < answer && answer < emit);
    assert!(
        cmd.contains("media_intake::media_dir(&app)"),
        "the store's own folder"
    );
    assert!(
        cmd.contains("media_intake::FLAG"),
        "the store's flag is honoured"
    );
}
