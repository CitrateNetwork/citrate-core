// L5-WP02 (planset v060, L5 section 4): the pure capability derivation. Every input is a value
// (GGUF headers from `gguf_fixture`, HF and vendor facts as structs); nothing touches the network,
// a model file or llama-server.
//
// The property test is an exhaustive sweep over a finite input space instead of `proptest`:
// proptest is not a dev-dependency of citrate-core and `src-tauri/Cargo.toml` is L0's file, so
// adding it needs an L0 seam plus a supply-chain review. Every combination of the input variants
// below is checked, which is stronger than sampling for a domain this small.

use super::gguf_fixture::{gemma4_mmproj, gemma4_weights, gguf, V};
use super::gguf_meta::{read_from, GgufMeta};
use super::model_caps::{
    derive, Acceptance, CapInputs, CapMap, CapName, CapSource, CapState, HfModelInfo,
    ModelCapabilities, ModelOrigin, NeedAction, ServedFacts, VendorCaps,
};

const NOW: u64 = 1_764_300_000_000;
/// `mmproj-gemma-4-E4B-it-Q8_0.gguf` at the pinned commit (E5).
const E4B_MMPROJ_BYTES: u64 = 559_874_848;

fn meta(bytes: &[u8]) -> GgufMeta {
    read_from(&mut &bytes[..]).expect("fixture header parses")
}

fn bare_weights() -> GgufMeta {
    meta(&gguf(3, &[("general.architecture", V::s("llama"))]))
}

fn local(gguf: GgufMeta) -> CapInputs {
    CapInputs {
        id: "local:gemma-4-E4B-it-Q4_0.gguf".into(),
        origin: ModelOrigin::Local,
        as_of_ms: NOW,
        gguf: Some(gguf),
        ..CapInputs::default()
    }
}

fn served(ctx: u32, mmproj: bool) -> ServedFacts {
    ServedFacts {
        model_file: "gemma-4-E4B-it-Q4_0.gguf".into(),
        ctx_size: ctx,
        mmproj,
    }
}

fn gemma_hf() -> HfModelInfo {
    HfModelInfo {
        repo: "ggml-org/gemma-4-E4B-it-GGUF".into(),
        commit: Some("8903cb408c7df39cde2ed15fac397e6d7be92951".into()),
        pipeline_tag: Some("any-to-any".into()),
        license: Some("apache-2.0".into()),
        gated: Some(false),
        context_length: Some(131_072),
        companion_mmproj_bytes: Some(E4B_MMPROJ_BYTES),
        ..HfModelInfo::default()
    }
}

fn sources(c: &ModelCapabilities, key: &str) -> Vec<CapSource> {
    c.evidence_for(key).iter().map(|e| e.source).collect()
}

#[test]
fn unknown_is_never_reported_as_no() {
    let c = derive(&local(bare_weights()));
    assert_eq!(c.caps.get(CapName::Text), CapState::Yes);
    for cap in [
        CapName::Vision,
        CapName::AudioIn,
        CapName::AudioOut,
        CapName::ImageGen,
        CapName::Tools,
        CapName::Reasoning,
    ] {
        assert_eq!(
            c.caps.get(cap),
            CapState::Unknown,
            "{cap:?} has no evidence either way"
        );
    }
}

// Gherkin 1: a template that references tools, no mmproj attached.
#[test]
fn tools_from_the_template_and_vision_unknown_without_a_projector() {
    let c = derive(&local(meta(&gemma4_weights())));
    assert_eq!(c.caps.get(CapName::Tools), CapState::Yes);
    let src = sources(&c, "tools");
    assert!(
        src.contains(&CapSource::Gguf) || src.contains(&CapSource::HfTemplate),
        "tools evidence: {src:?}"
    );
    assert_eq!(
        c.caps.get(CapName::Vision),
        CapState::Unknown,
        "a template marker alone is not vision"
    );
    assert!(!c.usable.get(CapName::Vision));
}

#[test]
fn tools_from_the_hf_template_when_no_header_is_read() {
    let hf = HfModelInfo {
        chat_template: Some("{%- if tools %}...{%- endif %}".into()),
        pipeline_tag: Some("text-generation".into()),
        ..HfModelInfo::default()
    };
    let c = derive(&CapInputs {
        id: "hf:org/repo/m.gguf@abc".into(),
        origin: ModelOrigin::Catalog,
        as_of_ms: NOW,
        hf: Some(hf),
        ..CapInputs::default()
    });
    assert_eq!(c.caps.get(CapName::Tools), CapState::Yes);
    assert_eq!(sources(&c, "tools"), vec![CapSource::HfTemplate]);
    assert_eq!(c.caps.get(CapName::Text), CapState::Yes);
    assert_eq!(sources(&c, "text"), vec![CapSource::HfTags]);
}

// Gherkin 2: Gemma 4 E4B with its projector, served with --mmproj.
#[test]
fn gemma4_with_its_projector_served_sees_and_hears() {
    let c = derive(&CapInputs {
        mmproj: Some(meta(&gemma4_mmproj())),
        served: Some(served(16_384, true)),
        hf: Some(gemma_hf()),
        ..local(meta(&gemma4_weights()))
    });
    assert_eq!(c.caps.get(CapName::Vision), CapState::Yes);
    assert!(c.usable.get(CapName::Vision));
    assert_eq!(c.caps.get(CapName::AudioIn), CapState::Yes);
    assert!(c.usable.get(CapName::AudioIn));
    assert!(sources(&c, "vision").contains(&CapSource::Mmproj));
    assert!(c.usable.get(CapName::Text));
    assert!(c.usable.get(CapName::Tools));
    assert!(!c.usable.get(CapName::ImageGen), "no local image engine");
    assert!(c.needs.is_empty(), "nothing left to fetch: {:?}", c.needs);
}

#[test]
fn usable_requires_served() {
    let base = CapInputs {
        mmproj: Some(meta(&gemma4_mmproj())),
        ..local(meta(&gemma4_weights()))
    };
    let c = derive(&base);
    assert_eq!(c.caps.get(CapName::Vision), CapState::Yes);
    for cap in CapName::ALL {
        assert!(
            !c.usable.get(cap),
            "{cap:?} is not usable while nothing serves the model"
        );
    }

    // Served, but started without --mmproj: text and tools work, seeing does not.
    let c = derive(&CapInputs {
        served: Some(served(8192, false)),
        ..base
    });
    assert!(c.usable.get(CapName::Text));
    assert!(c.usable.get(CapName::Tools));
    assert!(!c.usable.get(CapName::Vision));
    assert!(!c.usable.get(CapName::AudioIn));
}

#[test]
fn context_prefers_served_over_trained() {
    let c = derive(&CapInputs {
        served: Some(served(16_384, false)),
        ..local(meta(&gemma4_weights()))
    });
    assert_eq!(c.context.trained_tokens, Some(131_072));
    assert_eq!(c.context.served_tokens, Some(16_384));
    assert_eq!(c.context.effective(), Some(16_384));
    assert_eq!(sources(&c, "context").first(), Some(&CapSource::Served));

    let c = derive(&local(meta(&gemma4_weights())));
    assert_eq!(c.context.served_tokens, None);
    assert_eq!(c.context.effective(), Some(131_072));
    assert_eq!(sources(&c, "context"), vec![CapSource::Gguf]);

    let c = derive(&CapInputs {
        hf: Some(gemma_hf()),
        ..local(bare_weights())
    });
    assert_eq!(
        c.context.trained_tokens,
        Some(131_072),
        "HF gguf.context_length when the header has none"
    );
}

#[test]
fn license_other_needs_acceptance() {
    let hf = HfModelInfo {
        license: Some("other".into()),
        license_name: Some("gemma".into()),
        license_link: Some("https://ai.google.dev/gemma/terms".into()),
        ..HfModelInfo::default()
    };
    let inputs = CapInputs {
        hf: Some(hf),
        ..local(bare_weights())
    };
    let c = derive(&inputs);
    assert_eq!(c.license.spdx, None);
    assert_eq!(c.license.name.as_deref(), Some("gemma"));
    assert_eq!(
        c.license.url.as_deref(),
        Some("https://ai.google.dev/gemma/terms")
    );
    assert_eq!(c.license.acceptance, Acceptance::Needed);
    assert!(c
        .needs
        .iter()
        .any(|n| n.action == NeedAction::AcceptLicense));

    let c = derive(&CapInputs {
        license_accepted: true,
        ..inputs
    });
    assert_eq!(c.license.acceptance, Acceptance::Accepted);
    assert!(c
        .needs
        .iter()
        .all(|n| n.action != NeedAction::AcceptLicense));
}

#[test]
fn an_open_licence_needs_no_acceptance_and_a_missing_one_does() {
    let c = derive(&local(meta(&gemma4_weights())));
    assert_eq!(c.license.spdx.as_deref(), Some("Apache-2.0"));
    assert_eq!(c.license.acceptance, Acceptance::NotNeeded);
    assert_eq!(sources(&c, "license"), vec![CapSource::Gguf]);

    let c = derive(&local(bare_weights()));
    assert_eq!(c.license.spdx, None);
    assert_eq!(
        c.license.acceptance,
        Acceptance::Needed,
        "an unknown licence is never assumed open"
    );

    let gated = HfModelInfo {
        gated: Some(true),
        ..gemma_hf()
    };
    let c = derive(&CapInputs {
        hf: Some(gated),
        ..local(bare_weights())
    });
    assert_eq!(c.license.gated, Some(true));
    assert_eq!(
        c.license.acceptance,
        Acceptance::Needed,
        "a gated repo needs its terms accepted"
    );
}

#[test]
fn an_hf_companion_says_vision_and_names_the_download() {
    let c = derive(&CapInputs {
        hf: Some(gemma_hf()),
        served: Some(served(8192, false)),
        ..local(meta(&gemma4_weights()))
    });
    assert_eq!(c.caps.get(CapName::Vision), CapState::Yes);
    assert_eq!(sources(&c, "vision"), vec![CapSource::HfTags]);
    assert!(!c.usable.get(CapName::Vision));
    let need = c
        .needs
        .iter()
        .find(|n| n.cap == CapName::Vision)
        .expect("a vision need");
    assert_eq!(need.action, NeedAction::DownloadCompanion);
    assert_eq!(need.bytes, Some(E4B_MMPROJ_BYTES));

    // The pipeline tag without a projector in the repo is not enough.
    let no_companion = HfModelInfo {
        pipeline_tag: Some("image-text-to-text".into()),
        companion_mmproj_bytes: None,
        ..gemma_hf()
    };
    let c = derive(&CapInputs {
        hf: Some(no_companion),
        ..local(bare_weights())
    });
    assert_eq!(c.caps.get(CapName::Vision), CapState::Unknown);
}

#[test]
fn a_projector_or_adapter_file_is_not_a_chat_model() {
    let c = derive(&local(meta(&gemma4_mmproj())));
    assert_eq!(c.caps.get(CapName::Text), CapState::No);
    assert!(!c.usable.get(CapName::Text));
    let adapter = gguf(
        3,
        &[
            ("general.architecture", V::s("gemma4")),
            ("general.type", V::s("adapter")),
            ("adapter.type", V::s("lora")),
        ],
    );
    let c = derive(&CapInputs {
        served: Some(served(8192, false)),
        ..local(meta(&adapter))
    });
    assert_eq!(c.caps.get(CapName::Text), CapState::No);
    assert!(!c.usable.get(CapName::Text));
}

/// A projector written by llama.cpp's older `convert_image_encoder_to_gguf.py`: a clip
/// architecture and the encoder flag, no `general.type`.
fn legacy_clip() -> Vec<u8> {
    gguf(
        3,
        &[
            ("general.architecture", V::s("clip")),
            ("clip.has_vision_encoder", V::Bool(true)),
            ("clip.has_text_encoder", V::Bool(false)),
            ("clip.projector_type", V::s("mlp")),
        ],
    )
}

/// A LoRA adapter that records `adapter.type` but no `general.type`.
fn bare_lora() -> Vec<u8> {
    gguf(
        3,
        &[
            ("general.architecture", V::s("llama")),
            ("adapter.type", V::s("lora")),
        ],
    )
}

/// An embedding model's weights (an encoder-only architecture): not chat weights.
fn embedding_weights() -> Vec<u8> {
    gguf(
        3,
        &[
            ("general.architecture", V::s("nomic-bert")),
            ("nomic-bert.context_length", V::U32(2048)),
            ("nomic-bert.pooling_type", V::U32(1)),
        ],
    )
}

// Review of #928 (blocking): a legacy projector or an adapter without general.type.
#[test]
fn a_projector_or_adapter_without_general_type_is_not_a_chat_model() {
    for (name, bytes) in [("legacy clip", legacy_clip()), ("bare lora", bare_lora())] {
        let c = derive(&CapInputs {
            served: Some(served(8192, false)),
            ..local(meta(&bytes))
        });
        for cap in CapName::ALL {
            assert_eq!(c.caps.get(cap), CapState::No, "{name}: {cap:?}");
            assert!(!c.usable.get(cap), "{name}: {cap:?} usable");
        }
        assert!(
            !c.evidence_for("text").is_empty(),
            "{name}: the no has evidence"
        );
    }
}

// Review of #928 (non-blocking): text is for chat-capable weights, not an embedding model.
#[test]
fn an_embedding_architecture_is_not_claimed_as_text() {
    let c = derive(&CapInputs {
        served: Some(served(2048, false)),
        ..local(meta(&embedding_weights()))
    });
    assert_eq!(c.caps.get(CapName::Text), CapState::Unknown);
    assert!(!c.usable.get(CapName::Text));
    assert_eq!(c.context.trained_tokens, Some(2048));
}

// Review of #928 (blocking): the loaded projector's header beats the HF pipeline tag.
#[test]
fn the_projector_header_overrules_the_hf_pipeline_tag() {
    let flags = |v: bool, a: bool| {
        meta(&gguf(
            3,
            &[
                ("general.architecture", V::s("clip")),
                ("general.type", V::s("mmproj")),
                ("clip.has_vision_encoder", V::Bool(v)),
                ("clip.has_audio_encoder", V::Bool(a)),
            ],
        ))
    };
    let c = derive(&CapInputs {
        mmproj: Some(flags(true, false)),
        served: Some(served(8192, true)),
        hf: Some(gemma_hf()),
        ..local(meta(&gemma4_weights()))
    });
    assert_eq!(c.caps.get(CapName::Vision), CapState::Yes);
    assert!(c.usable.get(CapName::Vision));
    assert_eq!(
        c.caps.get(CapName::AudioIn),
        CapState::Unknown,
        "the projector has no audio encoder; any-to-any does not add one"
    );
    assert!(!c.usable.get(CapName::AudioIn));
    assert!(c.needs.iter().all(|n| n.cap != CapName::AudioIn));

    let c = derive(&CapInputs {
        mmproj: Some(flags(false, false)),
        served: Some(served(8192, true)),
        hf: Some(gemma_hf()),
        ..local(meta(&gemma4_weights()))
    });
    assert_eq!(c.caps.get(CapName::Vision), CapState::Unknown);
    assert!(!c.usable.get(CapName::Vision));

    // Served with --mmproj but no projector header passed in: the HF claim stays a yes, but it
    // is not usable until the projector's own header says so.
    let c = derive(&CapInputs {
        served: Some(served(8192, true)),
        hf: Some(gemma_hf()),
        ..local(meta(&gemma4_weights()))
    });
    assert_eq!(c.caps.get(CapName::AudioIn), CapState::Yes);
    assert!(!c.usable.get(CapName::AudioIn));
    assert!(!c.usable.get(CapName::Vision));
}

// Review of #928 (follow-up): the card's license_link is author-controlled; only https passes.
#[test]
fn a_licence_link_that_is_not_https_is_dropped() {
    for bad in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "tauri://localhost",
        "http://x.y",
    ] {
        let hf = HfModelInfo {
            license: Some("other".into()),
            license_name: Some("custom".into()),
            license_link: Some(bad.into()),
            ..HfModelInfo::default()
        };
        let c = derive(&CapInputs {
            hf: Some(hf),
            ..local(bare_weights())
        });
        assert_eq!(c.license.url, None, "{bad}");
    }
    let hf = HfModelInfo {
        license: Some("mit".into()),
        license_link: Some("javascript:alert(1)".into()),
        ..HfModelInfo::default()
    };
    let c = derive(&CapInputs {
        hf: Some(hf),
        ..local(bare_weights())
    });
    assert_eq!(
        c.license.url.as_deref(),
        Some("https://spdx.org/licenses/MIT.html"),
        "the SPDX page replaces a dropped link"
    );
}

// Review of #928 (follow-up): a real SPDX id that is not open is still reported as SPDX.
#[test]
fn a_known_spdx_id_that_is_not_open_keeps_its_id_and_needs_acceptance() {
    for (card, spdx) in [
        ("cc-by-nc-4.0", "CC-BY-NC-4.0"),
        ("gpl-3.0", "GPL-3.0-only"),
        ("agpl-3.0", "AGPL-3.0-only"),
    ] {
        let hf = HfModelInfo {
            license: Some(card.into()),
            ..HfModelInfo::default()
        };
        let c = derive(&CapInputs {
            hf: Some(hf),
            ..local(bare_weights())
        });
        assert_eq!(c.license.spdx.as_deref(), Some(spdx), "{card}");
        assert_eq!(c.license.acceptance, Acceptance::Needed, "{card}");
    }
}

fn vendor(connected: bool) -> VendorCaps {
    VendorCaps {
        caps: CapMap {
            text: CapState::Yes,
            vision: CapState::Yes,
            audio_in: CapState::No,
            audio_out: CapState::No,
            image_gen: CapState::No,
            tools: CapState::Yes,
            reasoning: CapState::Yes,
        },
        context_tokens: Some(200_000),
        source: CapSource::VendorTable,
        detail: "anthropic claude table".into(),
        url: Some("https://platform.claude.com/docs/en/models/overview".into()),
        connected,
    }
}

#[test]
fn a_cloud_model_is_usable_only_with_a_connected_key() {
    let cloud = |connected| CapInputs {
        id: "cloud:anthropic/claude".into(),
        origin: ModelOrigin::Cloud,
        as_of_ms: NOW,
        vendor: Some(vendor(connected)),
        ..CapInputs::default()
    };
    let c = derive(&cloud(true));
    assert_eq!(c.caps.get(CapName::Vision), CapState::Yes);
    assert_eq!(
        c.caps.get(CapName::ImageGen),
        CapState::No,
        "the vendor table says no"
    );
    assert!(c.usable.get(CapName::Vision));
    assert!(c.usable.get(CapName::Reasoning));
    assert!(!c.usable.get(CapName::ImageGen));
    assert_eq!(c.context.trained_tokens, Some(200_000));
    assert_eq!(c.license.acceptance, Acceptance::NotNeeded);
    assert!(c.needs.is_empty());

    let c = derive(&cloud(false));
    assert_eq!(c.caps.get(CapName::Vision), CapState::Yes);
    assert!(CapName::ALL.iter().all(|cap| !c.usable.get(*cap)));
    assert!(c.needs.iter().any(|n| n.action == NeedAction::ConnectKey));
}

#[test]
fn evidence_lists_every_yes() {
    let c = derive(&CapInputs {
        mmproj: Some(meta(&gemma4_mmproj())),
        served: Some(served(16_384, true)),
        hf: Some(gemma_hf()),
        vendor: Some(vendor(true)),
        ..local(meta(&gemma4_weights()))
    });
    for cap in CapName::ALL {
        if c.caps.get(cap) == CapState::Yes {
            let ev = c.evidence_for(cap.key());
            assert!(!ev.is_empty(), "{cap:?} is yes with no evidence");
            assert!(ev.iter().all(|e| e.as_of_ms == NOW && !e.detail.is_empty()));
        }
    }
    assert!(!c.evidence_for("license").is_empty());
    assert!(!c.evidence_for("context").is_empty());
}

#[test]
fn json_shape_matches_the_frozen_ts_interface() {
    let c = derive(&CapInputs {
        hf: Some(gemma_hf()),
        ..local(meta(&gemma4_weights()))
    });
    let j = serde_json::to_value(&c).expect("serializes");
    assert_eq!(j["schema"], 1);
    assert_eq!(j["id"], "local:gemma-4-E4B-it-Q4_0.gguf");
    assert_eq!(j["origin"], "local");
    for key in [
        "text",
        "vision",
        "audioIn",
        "audioOut",
        "imageGen",
        "tools",
        "reasoning",
    ] {
        assert!(j["caps"][key].is_string(), "caps.{key}");
        assert!(j["usable"][key].is_boolean(), "usable.{key}");
    }
    assert_eq!(j["caps"]["vision"], "yes");
    assert_eq!(j["caps"]["imageGen"], "unknown");
    assert_eq!(j["context"]["trainedTokens"], 131_072);
    assert!(j["context"]["servedTokens"].is_null());
    assert_eq!(j["license"]["spdx"], "Apache-2.0");
    assert_eq!(j["license"]["acceptance"], "not_needed");
    assert_eq!(j["license"]["gated"], false);
    assert_eq!(j["needs"][0]["action"], "download_companion");
    assert_eq!(j["needs"][0]["cap"], "vision");
    assert_eq!(j["evidence"]["vision"][0]["source"], "hf_tags");
    assert_eq!(j["evidence"]["vision"][0]["asOfMs"], NOW);
    assert!(
        j["evidence"]["imageGen"].is_null(),
        "no evidence key for an unknown cap"
    );
}

// ---------------------------------------------------------------------------
// Property: an exhaustive sweep over every combination of the input variants.
// ---------------------------------------------------------------------------

fn gguf_variants() -> Vec<Option<GgufMeta>> {
    let adapter = gguf(
        3,
        &[
            ("general.architecture", V::s("llama")),
            ("general.type", V::s("adapter")),
        ],
    );
    vec![
        None,
        Some(bare_weights()),
        Some(meta(&gemma4_weights())),
        Some(meta(&gemma4_mmproj())),
        Some(meta(&adapter)),
        Some(meta(&legacy_clip())),
        Some(meta(&bare_lora())),
        Some(meta(&embedding_weights())),
    ]
}

fn mmproj_variants() -> Vec<Option<GgufMeta>> {
    let flags = |v: bool, a: bool| {
        meta(&gguf(
            3,
            &[
                ("general.architecture", V::s("clip")),
                ("clip.has_vision_encoder", V::Bool(v)),
                ("clip.has_audio_encoder", V::Bool(a)),
            ],
        ))
    };
    vec![
        None,
        Some(flags(true, false)),
        Some(flags(false, true)),
        Some(flags(true, true)),
        Some(flags(false, false)),
    ]
}

fn hf_variants() -> Vec<Option<HfModelInfo>> {
    vec![
        None,
        Some(gemma_hf()),
        Some(HfModelInfo {
            pipeline_tag: Some("image-text-to-text".into()),
            companion_mmproj_bytes: None,
            ..gemma_hf()
        }),
        Some(HfModelInfo {
            pipeline_tag: Some("text-generation".into()),
            chat_template: Some("{% if tools %}".into()),
            license: Some("other".into()),
            gated: Some(true),
            ..HfModelInfo::default()
        }),
        Some(HfModelInfo {
            pipeline_tag: Some("audio-text-to-text".into()),
            license_link: Some("javascript:alert(1)".into()),
            ..gemma_hf()
        }),
    ]
}

fn state(i: u32) -> CapState {
    [CapState::Yes, CapState::No, CapState::Unknown][(i % 3) as usize]
}

/// Vendor tables: none, plus a spread of mixed rows (a base-3 walk over the seven caps).
fn vendor_variants() -> Vec<Option<VendorCaps>> {
    let mut out = vec![None];
    for seed in [0u32, 1, 2, 5, 13, 40, 121, 364, 1093, 2186] {
        for connected in [false, true] {
            let digit = |k: u32| state(seed / 3u32.pow(k));
            out.push(Some(VendorCaps {
                caps: CapMap {
                    text: digit(0),
                    vision: digit(1),
                    audio_in: digit(2),
                    audio_out: digit(3),
                    image_gen: digit(4),
                    tools: digit(5),
                    reasoning: digit(6),
                },
                context_tokens: if seed % 2 == 0 { Some(32_768) } else { None },
                source: if seed % 2 == 0 {
                    CapSource::VendorTable
                } else {
                    CapSource::VendorList
                },
                detail: format!("vendor row {seed}"),
                url: None,
                connected,
            }));
        }
    }
    out
}

fn served_variants() -> Vec<Option<ServedFacts>> {
    vec![None, Some(served(8192, false)), Some(served(32_768, true))]
}

#[test]
fn derive_never_yields_usable_without_yes_exhaustively() {
    let mut checked = 0u32;
    for g in gguf_variants() {
        for m in mmproj_variants() {
            for h in hf_variants() {
                for v in vendor_variants() {
                    for s in served_variants() {
                        for accepted in [false, true] {
                            let inputs = CapInputs {
                                id: "local:m.gguf".into(),
                                origin: if v.is_some() && g.is_none() {
                                    ModelOrigin::Cloud
                                } else {
                                    ModelOrigin::Local
                                },
                                as_of_ms: NOW,
                                hf: h.clone(),
                                gguf: g.clone(),
                                mmproj: m.clone(),
                                vendor: v.clone(),
                                served: s.clone(),
                                onchain: None,
                                license_accepted: accepted,
                            };
                            let c = derive(&inputs);
                            check_invariants(&inputs, &c);
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(checked, 8 * 5 * 5 * 21 * 3 * 2);
}

/// Written apart from `derive`: a projector or adapter by any of the header facts that mark one.
fn is_non_model(g: &GgufMeta) -> bool {
    matches!(g.general_type.as_deref(), Some("mmproj" | "adapter"))
        || g.architecture.as_deref() == Some("clip")
        || g.has_vision_encoder
        || g.has_audio_encoder
        || g.adapter_type.is_some()
}

fn check_invariants(i: &CapInputs, c: &ModelCapabilities) {
    let non_model = i.gguf.as_ref().is_some_and(is_non_model);
    if non_model {
        for cap in CapName::ALL {
            let vendor_yes = i
                .vendor
                .as_ref()
                .is_some_and(|v| v.caps.get(cap) == CapState::Yes);
            if !vendor_yes {
                assert_eq!(
                    c.caps.get(cap),
                    CapState::No,
                    "{cap:?} of a non-model: {i:?}"
                );
            }
        }
    }
    // Once the projector header is read it decides local vision and audio in; usable seeing or
    // hearing on the local route needs that header's flag and a server started with --mmproj.
    for (cap, flag) in [
        (
            CapName::Vision,
            i.mmproj.as_ref().map(|p| p.has_vision_encoder),
        ),
        (
            CapName::AudioIn,
            i.mmproj.as_ref().map(|p| p.has_audio_encoder),
        ),
    ] {
        let vendor_yes = i
            .vendor
            .as_ref()
            .is_some_and(|v| v.caps.get(cap) == CapState::Yes);
        if flag == Some(false) && !vendor_yes {
            assert_ne!(
                c.caps.get(cap),
                CapState::Yes,
                "{cap:?} against the projector: {i:?}"
            );
        }
        let cloud = i
            .vendor
            .as_ref()
            .is_some_and(|v| v.connected && v.caps.get(cap) == CapState::Yes);
        if c.usable.get(cap) && !cloud {
            let served_mmproj = i.served.as_ref().is_some_and(|s| s.mmproj);
            assert!(
                flag == Some(true) && served_mmproj,
                "{cap:?} usable locally without a loaded projector that has it: {i:?}"
            );
        }
    }
    // A licence link is rendered as a link: https only.
    if let Some(url) = &c.license.url {
        assert!(url.starts_with("https://"), "licence url {url}: {i:?}");
    }
    for cap in CapName::ALL {
        let st = c.caps.get(cap);
        // usable implies yes.
        assert!(
            !c.usable.get(cap) || st == CapState::Yes,
            "{cap:?} usable but {st:?}: {i:?}"
        );
        // every yes has evidence.
        if st == CapState::Yes {
            assert!(
                !c.evidence_for(cap.key()).is_empty(),
                "{cap:?} yes with no evidence: {i:?}"
            );
        }
        // "no" comes only from a vendor row that says no, or from a file that is not a model.
        if st == CapState::No {
            let vendor_no = i
                .vendor
                .as_ref()
                .is_some_and(|v| v.caps.get(cap) == CapState::No);
            assert!(vendor_no || non_model, "{cap:?} no without a source: {i:?}");
        }
        // usable needs a live route: served now, or a connected key whose row says yes.
        if c.usable.get(cap) {
            let cloud = i
                .vendor
                .as_ref()
                .is_some_and(|v| v.connected && v.caps.get(cap) == CapState::Yes);
            assert!(
                cloud || i.served.is_some(),
                "{cap:?} usable with nothing serving: {i:?}"
            );
        }
    }
    if c.license.acceptance == Acceptance::Needed && !i.license_accepted {
        assert!(c
            .needs
            .iter()
            .any(|n| n.action == NeedAction::AcceptLicense));
    }
    if i.license_accepted {
        assert_ne!(c.license.acceptance, Acceptance::Needed);
    }
    assert_eq!(c.schema, 1);
    assert_eq!(
        c.context.served_tokens,
        i.served.as_ref().map(|s| u64::from(s.ctx_size))
    );
}

#[test]
fn an_onchain_entry_alone_adds_no_claim() {
    let entry = crate::model_registry::RegistryModel {
        id: format!("0x{}", "ab".repeat(32)),
        name: "gemma-4-E4B".into(),
        owner: format!("0x{}", "11".repeat(20)),
        ipfs_cid: "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi".into(),
    };
    let base = CapInputs {
        id: format!("registry:{}", entry.id),
        origin: ModelOrigin::Registry,
        as_of_ms: NOW,
        ..CapInputs::default()
    };
    let with = CapInputs {
        onchain: Some(entry),
        ..base.clone()
    };
    assert!(with.onchain.is_some());
    let c = derive(&with);
    assert_eq!(
        c,
        derive(&base),
        "the registry stores a name, owner and CID only"
    );
    assert!(CapName::ALL
        .iter()
        .all(|cap| c.caps.get(*cap) == CapState::Unknown));
    assert_eq!(c.origin, ModelOrigin::Registry);
}

// L5-WP08m (0.6.2 MEDIA): an image or video diffusion header is not a chat model. Its
// architecture used to count as text evidence, so the owner's Ideogram GGUF read as a text model.
#[test]
fn an_image_model_header_is_not_text_and_makes_images_not_usable_here() {
    let ideogram = meta(&gguf(
        3,
        &[
            ("general.architecture", V::s("ideogram")),
            ("general.name", V::s("Ideogram-4.6-dev-Q4_K_M")),
        ],
    ));
    let c = derive(&CapInputs {
        served: Some(served(4096, false)),
        ..local(ideogram)
    });
    assert_eq!(c.caps.get(CapName::Text), CapState::No);
    assert!(!c.usable.get(CapName::Text));
    let text_ev = c.evidence_for("text");
    assert_eq!(sources(&c, "text"), vec![CapSource::Gguf]);
    assert!(
        text_ev[0].detail.contains("ideogram"),
        "{:?}",
        text_ev[0].detail
    );
    assert!(
        text_ev[0].detail.contains("image model"),
        "{:?}",
        text_ev[0].detail
    );
    assert_eq!(c.caps.get(CapName::ImageGen), CapState::Yes);
    assert!(
        !c.usable.get(CapName::ImageGen),
        "no local image engine ships in this build"
    );
    assert_eq!(c.caps.get(CapName::Tools), CapState::Unknown);
}

#[test]
fn a_video_model_header_is_not_text_and_claims_no_image() {
    let wan = meta(&gguf(3, &[("general.architecture", V::s("wan"))]));
    let c = derive(&local(wan));
    assert_eq!(c.caps.get(CapName::Text), CapState::No);
    assert!(c.evidence_for("text")[0].detail.contains("video model"));
    assert_eq!(c.caps.get(CapName::ImageGen), CapState::Unknown);
}

#[test]
fn a_text_to_image_pipeline_tag_is_image_generation_not_text() {
    let hf = HfModelInfo {
        repo: "Abiray/Ideogram-4.6-dev-GGUF".into(),
        pipeline_tag: Some("text-to-image".into()),
        ..HfModelInfo::default()
    };
    let c = derive(&CapInputs {
        id: "hf:Abiray/Ideogram-4.6-dev-GGUF/Ideogram-4.6-dev-Q4_K_M.gguf@abc".into(),
        origin: ModelOrigin::Catalog,
        as_of_ms: NOW,
        hf: Some(hf),
        ..CapInputs::default()
    });
    assert_eq!(c.caps.get(CapName::Text), CapState::No);
    assert_eq!(sources(&c, "text"), vec![CapSource::HfTags]);
    assert_eq!(c.caps.get(CapName::ImageGen), CapState::Yes);
    assert_eq!(sources(&c, "imageGen"), vec![CapSource::HfTags]);
    assert!(!c.usable.get(CapName::ImageGen));
}

#[test]
fn a_chat_header_still_reads_as_text() {
    let c = derive(&local(meta(&gemma4_weights())));
    assert_eq!(c.caps.get(CapName::Text), CapState::Yes);
    assert_eq!(c.caps.get(CapName::ImageGen), CapState::Unknown);
}

#[test]
fn a_text_to_video_pipeline_tag_is_not_text_and_claims_no_image() {
    // cargo-mutants (2026-12-16): deleting the video arm of `media_pipeline_kind` was not caught.
    for p in ["text-to-video", "image-to-video"] {
        let hf = HfModelInfo {
            repo: "acme/clip-GGUF".into(),
            pipeline_tag: Some(p.into()),
            ..HfModelInfo::default()
        };
        let c = derive(&CapInputs {
            id: "hf:acme/clip-GGUF/clip-Q4_K_M.gguf@abc".into(),
            origin: ModelOrigin::Catalog,
            as_of_ms: NOW,
            hf: Some(hf),
            ..CapInputs::default()
        });
        assert_eq!(c.caps.get(CapName::Text), CapState::No, "{p}");
        assert_eq!(
            c.caps.get(CapName::ImageGen),
            CapState::Unknown,
            "{p}: a video model is not an image model"
        );
    }
}

#[test]
fn with_no_pipeline_tag_the_repo_tags_decide() {
    // cargo-mutants (2026-12-16): the tag fallback's `||`s were not pinned.
    let derive_tags = |tags: &[&str]| {
        derive(&CapInputs {
            id: "hf:acme/x-GGUF/x-Q4_K_M.gguf@abc".into(),
            origin: ModelOrigin::Catalog,
            as_of_ms: NOW,
            hf: Some(HfModelInfo {
                repo: "acme/x-GGUF".into(),
                tags: tags.iter().map(|t| t.to_string()).collect(),
                ..HfModelInfo::default()
            }),
            ..CapInputs::default()
        })
    };
    let text = derive_tags(&["gguf", "text-generation"]);
    assert_eq!(text.caps.get(CapName::Text), CapState::Yes);
    let image = derive_tags(&["gguf", "text-to-image"]);
    assert_eq!(image.caps.get(CapName::Text), CapState::No);
    assert_eq!(image.caps.get(CapName::ImageGen), CapState::Yes);
}
