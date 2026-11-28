// L5-WP02 (planset v060, L5 section 4): the bounded GGUF metadata reader for the capability
// registry. Pure: synthetic headers from `gguf_fixture`, no real model file. The serve plan's own
// reader (`serve_plan::read_gguf_facts`) is not changed by this WP; the last test proves both
// readers agree on the facts they share.

use super::gguf_fixture::{gemma4_mmproj, gemma4_weights, gguf, put_str, V};
use super::gguf_meta::{read, read_from, GgufMeta, TEMPLATE_SCAN_BYTES};

fn meta(bytes: &[u8]) -> Option<GgufMeta> {
    read_from(&mut &bytes[..])
}

#[test]
fn reads_license_type_and_template_markers() {
    let m = meta(&gemma4_weights()).expect("a valid header");
    assert_eq!(m.architecture.as_deref(), Some("gemma4"));
    assert_eq!(m.context_length, Some(131_072));
    assert_eq!(m.general_type.as_deref(), Some("model"));
    assert_eq!(m.general_license.as_deref(), Some("apache-2.0"));
    assert_eq!(m.adapter_type, None);
    assert!(m.has_chat_template);
    assert!(
        m.chat_template_markers.tools,
        "the template has a tools block"
    );
    assert!(m.chat_template_markers.image);
    assert!(m.chat_template_markers.audio);
    assert!(!m.has_vision_encoder, "weights carry no vision encoder");
    assert!(!m.has_audio_encoder);
}

#[test]
fn a_template_without_markers_reports_none() {
    let bytes = gguf(
        3,
        &[
            ("general.architecture", V::s("llama")),
            (
                "tokenizer.chat_template",
                V::s("{{ bos }}{% for m in messages %}{{ m.content }}{% endfor %}"),
            ),
        ],
    );
    let m = meta(&bytes).expect("valid");
    assert!(m.has_chat_template);
    assert!(!m.chat_template_markers.tools);
    assert!(!m.chat_template_markers.image);
    assert!(!m.chat_template_markers.audio);
}

#[test]
fn mmproj_flags_vision_and_audio_encoders() {
    let m = meta(&gemma4_mmproj()).expect("valid");
    assert_eq!(m.architecture.as_deref(), Some("clip"));
    assert_eq!(m.general_type.as_deref(), Some("mmproj"));
    assert!(m.has_vision_encoder);
    assert!(m.has_audio_encoder);
    assert!(!m.has_chat_template);

    let vision_only = gguf(
        3,
        &[
            ("general.architecture", V::s("clip")),
            ("clip.has_vision_encoder", V::Bool(true)),
            ("clip.has_audio_encoder", V::Bool(false)),
        ],
    );
    let m = meta(&vision_only).expect("valid");
    assert!(m.has_vision_encoder);
    assert!(!m.has_audio_encoder);
}

#[test]
fn adapter_header_reports_lora() {
    let bytes = gguf(
        3,
        &[
            ("general.architecture", V::s("gemma4")),
            ("general.type", V::s("adapter")),
            ("adapter.type", V::s("lora")),
            ("adapter.lora.alpha", V::F32(16.0)),
        ],
    );
    let m = meta(&bytes).expect("valid");
    assert_eq!(m.general_type.as_deref(), Some("adapter"));
    assert_eq!(m.adapter_type.as_deref(), Some("lora"));
    assert_eq!(m.context_length, None);
}

#[test]
fn context_length_resolves_whatever_the_key_order() {
    let bytes = gguf(
        3,
        &[
            ("qwen3.context_length", V::U64(40_960)),
            ("llama.context_length", V::U32(4096)),
            ("general.architecture", V::s("qwen3")),
        ],
    );
    assert_eq!(meta(&bytes).expect("valid").context_length, Some(40_960));
}

#[test]
fn hostile_lengths_are_refused_before_allocation() {
    // A string value that claims 1 TiB: refused by the bound, nothing is reserved for it.
    let mut b = gguf(3, &[]);
    b[16..24].copy_from_slice(&1u64.to_le_bytes());
    put_str(&mut b, "general.license");
    b.extend_from_slice(&8u32.to_le_bytes());
    b.extend_from_slice(&(1u64 << 40).to_le_bytes());
    assert_eq!(meta(&b), None, "a 1 TiB string");

    // A string whose length is within the bound but longer than the bytes that remain.
    let mut b = gguf(3, &[]);
    b[16..24].copy_from_slice(&1u64.to_le_bytes());
    put_str(&mut b, "general.architecture");
    b.extend_from_slice(&8u32.to_le_bytes());
    b.extend_from_slice(&1000u64.to_le_bytes());
    b.extend_from_slice(b"gemma4");
    assert_eq!(meta(&b), None, "a string longer than the remaining bytes");

    // A key that claims more than the key bound.
    let mut b = gguf(3, &[]);
    b[16..24].copy_from_slice(&1u64.to_le_bytes());
    b.extend_from_slice(&(1u64 << 33).to_le_bytes());
    assert_eq!(meta(&b), None, "an 8 GiB key");

    // An array that claims u64::MAX elements.
    let mut b = gguf(3, &[]);
    b[16..24].copy_from_slice(&1u64.to_le_bytes());
    put_str(&mut b, "tokenizer.ggml.tokens");
    b.extend_from_slice(&9u32.to_le_bytes());
    b.extend_from_slice(&8u32.to_le_bytes());
    b.extend_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(meta(&b), None, "a u64::MAX array");

    // More metadata entries than the bound.
    let mut b = gguf(3, &[]);
    b[16..24].copy_from_slice(&(1u64 << 32).to_le_bytes());
    assert_eq!(meta(&b), None, "2^32 entries");
}

#[test]
fn not_a_gguf_or_an_unknown_version_is_none() {
    assert_eq!(meta(b"GGML\x03\0\0\0"), None);
    assert_eq!(meta(&gguf(1, &[])), None);
    assert_eq!(meta(&gguf(4, &[])), None);
    assert_eq!(meta(b"GG"), None);
    assert!(meta(&gguf(2, &[])).is_some(), "v2 is read");
}

#[test]
fn template_marker_scan_is_bounded() {
    // The markers sit past the scan window: not seen, and the header still parses after it.
    let mut late = "x".repeat(TEMPLATE_SCAN_BYTES);
    late.push_str("{% if tools %}image audio");
    let bytes = gguf(
        3,
        &[
            ("general.architecture", V::s("llama")),
            ("tokenizer.chat_template", V::Str(late)),
            ("general.license", V::s("mit")),
        ],
    );
    let m = meta(&bytes).expect("a long template is skipped, not refused");
    assert!(m.has_chat_template);
    assert!(!m.chat_template_markers.tools, "past the scan window");
    assert!(!m.chat_template_markers.image);
    assert_eq!(
        m.general_license.as_deref(),
        Some("mit"),
        "keys after the template still read"
    );

    // The same markers inside the window are seen.
    let mut early = String::from("{% if tools %}");
    early.push_str(&"x".repeat(TEMPLATE_SCAN_BYTES));
    let bytes = gguf(3, &[("tokenizer.chat_template", V::Str(early))]);
    assert!(meta(&bytes).expect("valid").chat_template_markers.tools);
    assert_eq!(TEMPLATE_SCAN_BYTES, 256 * 1024);
}

#[test]
fn an_oversized_short_field_is_dropped_not_trusted() {
    let long = "a".repeat(4096);
    let bytes = gguf(
        3,
        &[
            ("general.license", V::Str(long)),
            ("general.architecture", V::s("llama")),
            ("llama.context_length", V::I32(8192)),
        ],
    );
    let m = meta(&bytes).expect("valid");
    assert_eq!(m.general_license, None, "a 4 KiB licence id is not kept");
    assert_eq!(m.context_length, Some(8192));
}

#[test]
fn read_opens_a_file_and_a_missing_file_is_none() {
    let dir = std::env::temp_dir().join(format!(
        "citrate-l5-gguf-meta-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("w.gguf");
    std::fs::write(&path, gemma4_weights()).expect("write");
    assert_eq!(read(&path).and_then(|m| m.context_length), Some(131_072));
    assert_eq!(read(&dir.join("absent.gguf")), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_serve_plan_reader_agrees_on_shared_facts() {
    for bytes in [gemma4_weights(), gemma4_mmproj()] {
        let ours = meta(&bytes).expect("valid");
        let plan = crate::serve_plan::read_gguf_facts_from(&mut &bytes[..]).expect("valid");
        assert_eq!(ours.architecture, plan.architecture);
        assert_eq!(ours.context_length, plan.context_length);
    }
}

// Review of #928: the tools marker is a Jinja reference to `tools`, not the word anywhere.
#[test]
fn the_tools_marker_needs_a_jinja_reference_to_tools() {
    use super::gguf_meta::template_markers;
    let tools = |t: &str| template_markers(t.as_bytes()).tools;
    assert!(tools("{%- if tools %}x{%- endif %}"));
    assert!(tools("{% for tool in tools %}{{ tool }}{% endfor %}"));
    assert!(tools("{{- tools | tojson }}"));
    assert!(tools("{%- if tools is defined and tools %}"));
    assert!(!tools("You have no tools. Answer in prose."), "plain text");
    assert!(
        !tools("{{ toolset }}{% if mytools %}"),
        "a longer identifier"
    );
    assert!(
        !tools("{{ 'tools' }}"),
        "a quoted string is not the variable"
    );
    assert!(!tools("{# tools #}"), "a Jinja comment");
}

// Review of #928: `read_from` applies the 64 MiB header bound itself, not only `read`.
#[test]
fn read_from_applies_the_header_bound() {
    use std::io::Read;
    // Five 16 MiB strings (each within the string bound): 80 MiB of header in total.
    const MIB16: u64 = 16 * 1024 * 1024;
    let mut head = gguf(3, &[]);
    head[16..24].copy_from_slice(&5u64.to_le_bytes());
    let mut r: Box<dyn Read> = Box::new(std::io::Cursor::new(head));
    for k in 0..5 {
        let mut kv = Vec::new();
        put_str(&mut kv, &format!("pad.{k}"));
        kv.extend_from_slice(&8u32.to_le_bytes());
        kv.extend_from_slice(&MIB16.to_le_bytes());
        r = Box::new(
            r.chain(std::io::Cursor::new(kv))
                .chain(std::io::repeat(b'x').take(MIB16)),
        );
    }
    assert_eq!(
        read_from(&mut r),
        None,
        "an 80 MiB header is over the bound"
    );
}
