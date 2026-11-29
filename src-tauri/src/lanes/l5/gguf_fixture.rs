// L5-WP02 (planset v060): a tiny GGUF v3 header writer for the L5 tests (test-only). Same wire
// format as `serve_plan_tests.rs`'s writer: magic, version, tensor count 0, kv count, then each
// key with its type tag and value. Nothing here reads a real model file.

pub(crate) enum V {
    U32(u32),
    U64(u64),
    I32(i32),
    F32(f32),
    Bool(bool),
    Str(String),
    ArrU32(Vec<u32>),
    ArrStr(Vec<&'static str>),
}

impl V {
    pub(crate) fn s(text: &str) -> V {
        V::Str(text.to_string())
    }
}

pub(crate) fn put_str(b: &mut Vec<u8>, s: &str) {
    b.extend_from_slice(&(s.len() as u64).to_le_bytes());
    b.extend_from_slice(s.as_bytes());
}

fn put_tag(b: &mut Vec<u8>, tag: u32) {
    b.extend_from_slice(&tag.to_le_bytes());
}

/// The bytes of a GGUF header with these key/value pairs, in order.
pub(crate) fn gguf(version: u32, kvs: &[(&str, V)]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"GGUF");
    b.extend_from_slice(&version.to_le_bytes());
    b.extend_from_slice(&0u64.to_le_bytes());
    b.extend_from_slice(&(kvs.len() as u64).to_le_bytes());
    for (k, v) in kvs {
        put_str(&mut b, k);
        match v {
            V::U32(x) => {
                put_tag(&mut b, 4);
                b.extend_from_slice(&x.to_le_bytes());
            }
            V::U64(x) => {
                put_tag(&mut b, 10);
                b.extend_from_slice(&x.to_le_bytes());
            }
            V::I32(x) => {
                put_tag(&mut b, 5);
                b.extend_from_slice(&x.to_le_bytes());
            }
            V::F32(x) => {
                put_tag(&mut b, 6);
                b.extend_from_slice(&x.to_le_bytes());
            }
            V::Bool(x) => {
                put_tag(&mut b, 7);
                b.push(u8::from(*x));
            }
            V::Str(s) => {
                put_tag(&mut b, 8);
                put_str(&mut b, s);
            }
            V::ArrU32(xs) => {
                put_tag(&mut b, 9);
                put_tag(&mut b, 4);
                b.extend_from_slice(&(xs.len() as u64).to_le_bytes());
                for x in xs {
                    b.extend_from_slice(&x.to_le_bytes());
                }
            }
            V::ArrStr(xs) => {
                put_tag(&mut b, 9);
                put_tag(&mut b, 8);
                b.extend_from_slice(&(xs.len() as u64).to_le_bytes());
                for x in xs {
                    put_str(&mut b, x);
                }
            }
        }
    }
    b
}

/// The Gemma 4 chat template's markers as the pinned E4B file carries them (E5: the template
/// mentions tools, image and audio). A short excerpt, not the whole template.
pub(crate) const GEMMA4_TEMPLATE: &str =
    "{%- if tools %}<start_of_turn>system\nYou can call tools.\
{%- endif %}{%- for m in messages %}{%- if m.type == 'image' %}<start_of_image>{%- elif m.type == \
'audio' %}<start_of_audio>{%- endif %}{%- endfor %}";

/// A Gemma 4 E4B weights header: architecture, trained context 131072 (E5), the licence, the
/// chat template, and a tokenizer-shaped array the reader must skip.
pub(crate) fn gemma4_weights() -> Vec<u8> {
    gguf(
        3,
        &[
            ("general.architecture", V::s("gemma4")),
            ("general.type", V::s("model")),
            ("general.license", V::s("apache-2.0")),
            ("general.sampling.temp", V::F32(1.0)),
            ("gemma4.block_count", V::U32(42)),
            ("gemma4.context_length", V::U32(131_072)),
            (
                "tokenizer.ggml.tokens",
                V::ArrStr(vec!["<pad>", "<eos>", "<bos>"]),
            ),
            ("tokenizer.ggml.token_type", V::ArrU32(vec![3, 3, 3])),
            ("tokenizer.chat_template", V::s(GEMMA4_TEMPLATE)),
        ],
    )
}

/// A Gemma 4 projector header (`mmproj-gemma-4-E4B-it-Q8_0.gguf`, E5): a clip file with a vision
/// and an audio encoder.
pub(crate) fn gemma4_mmproj() -> Vec<u8> {
    gguf(
        3,
        &[
            ("general.architecture", V::s("clip")),
            ("general.type", V::s("mmproj")),
            ("general.license", V::s("apache-2.0")),
            ("clip.has_vision_encoder", V::Bool(true)),
            ("clip.has_audio_encoder", V::Bool(true)),
            ("clip.projector_type", V::s("gemma4")),
        ],
    )
}
