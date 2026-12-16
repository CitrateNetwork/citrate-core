//! L5-WP02 (planset v060, AR-E7.2): the bounded GGUF metadata reader for the model capability
//! registry. Data source: the header bytes of a GGUF file in the models dir (or a projector or
//! adapter file next to it). Tensors are never touched.
//!
//! It has its own reader, with the bounds of `serve_plan::read_gguf_facts` (which stays exactly
//! as it is: the serve plan's behaviour is pinned by L5-ARGV). Unlike that reader it keeps a few
//! short strings (`general.type`, `general.license`, `adapter.type`), the projector's encoder
//! flags and the chat template's markers. Every length is checked against a bound before it is
//! read, and a string is read only as far as the bytes that actually arrive, so a hostile length
//! fails the parse instead of reserving memory. A chat template is scanned only in its first
//! [`TEMPLATE_SCAN_BYTES`]; the rest is skipped.

// Read by the capability IPC (L5-WP06); until then only the tests call it.
#![cfg_attr(not(test), allow(dead_code))]

use std::io::Read;
use std::path::Path;

/// How much of `tokenizer.chat_template` is scanned for markers.
pub const TEMPLATE_SCAN_BYTES: usize = 256 * 1024;
/// The serve plan reader's bounds (`serve_plan.rs`), kept equal.
const MAX_HEADER_BYTES: u64 = 64 * 1024 * 1024;
const MAX_KV: u64 = 65_536;
const MAX_KEY_LEN: u64 = 1024;
const MAX_STR_LEN: u64 = 16 * 1024 * 1024;
const MAX_ARRAY_LEN: u64 = 16 * 1024 * 1024;
/// Longest kept short string (an architecture, type or licence id); a longer one is skipped.
const MAX_SHORT_STR: u64 = 256;

/// What a chat template mentions. A marker is a hint for the capability rules, never proof that
/// the model can see or hear (that needs a projector).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TemplateMarkers {
    pub tools: bool,
    pub image: bool,
    pub audio: bool,
}

/// The header facts the capability registry uses. `None` / `false` = absent from the header.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GgufMeta {
    pub architecture: Option<String>,
    /// `<arch>.context_length` (the trained context).
    pub context_length: Option<u64>,
    /// `general.type`: `model`, `mmproj`, `adapter`, ...
    pub general_type: Option<String>,
    pub general_license: Option<String>,
    /// `adapter.type` (`lora`).
    pub adapter_type: Option<String>,
    /// `clip.has_vision_encoder` (a projector).
    pub has_vision_encoder: bool,
    /// `clip.has_audio_encoder` (a projector).
    pub has_audio_encoder: bool,
    pub has_chat_template: bool,
    pub chat_template_markers: TemplateMarkers,
    /// L5-WP08m: any `tokenizer.ggml.*` key is present (every llama.cpp text model has one; an
    /// image or video diffusion GGUF has none).
    pub has_tokenizer: bool,
}

/// Read a GGUF file's header. `None` when the file is missing, is not a v2/v3 GGUF, or the header
/// is malformed or exceeds a bound. Blocking file I/O: call it off the main thread.
pub fn read(path: &Path) -> Option<GgufMeta> {
    let f = std::fs::File::open(path).ok()?;
    read_from(std::io::BufReader::new(f))
}

/// [`read`] over any reader. The header bound applies here, so every caller gets it.
pub fn read_from<R: Read>(r: R) -> Option<GgufMeta> {
    parse(&mut r.take(MAX_HEADER_BYTES))
}

fn parse<R: Read>(r: &mut R) -> Option<GgufMeta> {
    if read_n::<4, _>(r)? != crate::model::GGUF_MAGIC {
        return None;
    }
    if !(2..=3).contains(&read_u32(r)?) {
        return None;
    }
    let _tensor_count = read_u64(r)?;
    let kv_count = read_u64(r)?;
    if kv_count > MAX_KV {
        return None;
    }
    let mut m = GgufMeta::default();
    let mut contexts: Vec<(String, u64)> = Vec::new();
    for _ in 0..kv_count {
        let key = read_key(r)?;
        let ty = read_u32(r)?;
        match (key.as_str(), ty) {
            ("general.architecture", T_STRING) => m.architecture = read_short(r)?,
            ("general.type", T_STRING) => m.general_type = read_short(r)?,
            ("general.license", T_STRING) => m.general_license = read_short(r)?,
            ("adapter.type", T_STRING) => m.adapter_type = read_short(r)?,
            ("clip.has_vision_encoder", T_BOOL) => {
                m.has_vision_encoder = read_n::<1, _>(r)?[0] != 0
            }
            ("clip.has_audio_encoder", T_BOOL) => m.has_audio_encoder = read_n::<1, _>(r)?[0] != 0,
            ("tokenizer.chat_template", T_STRING) => {
                m.has_chat_template = true;
                m.chat_template_markers = scan_template(r)?;
            }
            (k, _) if k.ends_with(".context_length") => {
                if let Some(v) = read_int(r, ty)? {
                    contexts.push((k.to_owned(), v));
                }
            }
            (k, _) if k.starts_with("tokenizer.ggml.") => {
                m.has_tokenizer = true;
                skip_value(r, ty, 0)?
            }
            _ => skip_value(r, ty, 0)?,
        }
    }
    if let Some(arch) = &m.architecture {
        let want = format!("{arch}.context_length");
        m.context_length = contexts.iter().find(|(k, _)| *k == want).map(|(_, v)| *v);
    }
    Some(m)
}

/// The markers in (the first [`TEMPLATE_SCAN_BYTES`] of) a chat template. Also used for a
/// template that arrives as text (the HF API's `gguf.chat_template`). `tools` is a reference to
/// the Jinja variable `tools` inside a `{% %}` or `{{ }}` tag (outside quotes); `image` and
/// `audio` are case-insensitive words anywhere, hints only.
pub fn template_markers(template: &[u8]) -> TemplateMarkers {
    let t = &template[..template.len().min(TEMPLATE_SCAN_BYTES)];
    let has = |word: &[u8]| t.windows(word.len()).any(|w| w.eq_ignore_ascii_case(word));
    TemplateMarkers {
        tools: jinja_references(t, b"tools"),
        image: has(b"image"),
        audio: has(b"audio"),
    }
}

/// `name` appears as a whole identifier in the code of a Jinja tag, not in a quoted string. A tag
/// still open at the end of `t` is scanned to the end.
fn jinja_references(t: &[u8], name: &[u8]) -> bool {
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut i = 0;
    while i + 1 < t.len() {
        let close: &[u8] = match &t[i..i + 2] {
            b"{%" => b"%}",
            b"{{" => b"}}",
            _ => {
                i += 1;
                continue;
            }
        };
        i += 2;
        let mut quote: Option<u8> = None;
        while i < t.len() {
            let b = t[i];
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None if b == b'\'' || b == b'"' => quote = Some(b),
                None if t[i..].starts_with(close) => {
                    i += 2;
                    break;
                }
                None if t[i..].starts_with(name)
                    && (i == 0 || !ident(t[i - 1]))
                    && t.get(i + name.len()).is_none_or(|n| !ident(*n)) =>
                {
                    return true;
                }
                None => {}
            }
            i += 1;
        }
    }
    false
}

const T_U8: u32 = 0;
const T_I8: u32 = 1;
const T_U16: u32 = 2;
const T_I16: u32 = 3;
const T_U32: u32 = 4;
const T_I32: u32 = 5;
const T_F32: u32 = 6;
const T_BOOL: u32 = 7;
const T_STRING: u32 = 8;
const T_ARRAY: u32 = 9;
const T_U64: u32 = 10;
const T_I64: u32 = 11;
const T_F64: u32 = 12;

fn scalar_width(ty: u32) -> Option<u64> {
    match ty {
        T_U8 | T_I8 | T_BOOL => Some(1),
        T_U16 | T_I16 => Some(2),
        T_U32 | T_I32 | T_F32 => Some(4),
        T_U64 | T_I64 | T_F64 => Some(8),
        _ => None,
    }
}

/// A string's declared length, refused above `max` before anything is read.
fn read_len<R: Read>(r: &mut R, max: u64) -> Option<u64> {
    let n = read_u64(r)?;
    (n <= max).then_some(n)
}

/// Exactly `n` bytes, allocated only as they arrive.
fn read_bytes<R: Read>(r: &mut R, n: u64) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    r.take(n).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 == n).then_some(buf)
}

fn read_key<R: Read>(r: &mut R) -> Option<String> {
    let n = read_len(r, MAX_KEY_LEN)?;
    String::from_utf8(read_bytes(r, n)?).ok()
}

/// Outer `None` = malformed; inner `None` = longer than [`MAX_SHORT_STR`] or not UTF-8 (dropped).
fn read_short<R: Read>(r: &mut R) -> Option<Option<String>> {
    let n = read_len(r, MAX_STR_LEN)?;
    if n > MAX_SHORT_STR {
        skip(r, n)?;
        return Some(None);
    }
    Some(String::from_utf8(read_bytes(r, n)?).ok())
}

fn scan_template<R: Read>(r: &mut R) -> Option<TemplateMarkers> {
    let n = read_len(r, MAX_STR_LEN)?;
    let keep = n.min(TEMPLATE_SCAN_BYTES as u64);
    let head = read_bytes(r, keep)?;
    skip(r, n - keep)?;
    Some(template_markers(&head))
}

/// Outer `None` = malformed; inner `Some(n)` = a non-negative integer scalar, inner `None` = any
/// other value (skipped).
fn read_int<R: Read>(r: &mut R, ty: u32) -> Option<Option<u64>> {
    Some(match ty {
        T_U8 => Some(u64::from(read_n::<1, _>(r)?[0])),
        T_U16 => Some(u64::from(u16::from_le_bytes(read_n::<2, _>(r)?))),
        T_U32 => Some(u64::from(read_u32(r)?)),
        T_U64 => Some(read_u64(r)?),
        T_I8 => u64::try_from(i8::from_le_bytes(read_n::<1, _>(r)?)).ok(),
        T_I16 => u64::try_from(i16::from_le_bytes(read_n::<2, _>(r)?)).ok(),
        T_I32 => u64::try_from(i32::from_le_bytes(read_n::<4, _>(r)?)).ok(),
        T_I64 => u64::try_from(i64::from_le_bytes(read_n::<8, _>(r)?)).ok(),
        _ => {
            skip_value(r, ty, 0)?;
            None
        }
    })
}

/// Skip one value of type `ty`. `None` = malformed or over a bound.
fn skip_value<R: Read>(r: &mut R, ty: u32, depth: u8) -> Option<()> {
    if let Some(w) = scalar_width(ty) {
        return skip(r, w);
    }
    match ty {
        T_STRING => {
            let n = read_len(r, MAX_STR_LEN)?;
            skip(r, n)
        }
        T_ARRAY if depth <= 1 => {
            let ety = read_u32(r)?;
            let n = read_len(r, MAX_ARRAY_LEN)?;
            if let Some(w) = scalar_width(ety) {
                return skip(r, n.checked_mul(w)?);
            }
            (0..n).try_for_each(|_| skip_value(r, ety, depth + 1))
        }
        _ => None,
    }
}

fn skip<R: Read>(r: &mut R, n: u64) -> Option<()> {
    let copied = std::io::copy(&mut r.take(n), &mut std::io::sink()).ok()?;
    (copied == n).then_some(())
}

fn read_n<const N: usize, R: Read>(r: &mut R) -> Option<[u8; N]> {
    let mut b = [0u8; N];
    r.read_exact(&mut b).ok()?;
    Some(b)
}

fn read_u32<R: Read>(r: &mut R) -> Option<u32> {
    Some(u32::from_le_bytes(read_n::<4, _>(r)?))
}

fn read_u64<R: Read>(r: &mut R) -> Option<u64> {
    Some(u64::from_le_bytes(read_n::<8, _>(r)?))
}
