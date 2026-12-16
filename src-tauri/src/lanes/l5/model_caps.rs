//! L5-WP02 (planset v060, AR-E7.2, F-16): the model capability registry core. The frozen v1
//! types of the lane interface (L5 section 3.1, mirrored by `ModelCapabilities` in TS) and a pure
//! [`derive`] over values the caller has already read: the GGUF header and the projector's header
//! ([`super::gguf_meta`]), the Hugging Face API facts, a vendor table row, and what llama-server
//! is serving now (`LlamaServerManager::ctx_size()` and its argv). No I/O happens here; the IPC
//! commands (`model_capabilities_list`/`_get`, L5-WP06) build the inputs.
//!
//! The honesty rules:
//! - a capability is `yes` only with evidence, and every `yes` lists it;
//! - missing evidence is `unknown`, never `no`; `no` comes only from a vendor row that says no,
//!   or from a file that is not a chat model (a projector or an adapter, by any header fact that
//!   marks one: `general.type`, a `clip` architecture, an encoder flag or `adapter.type`);
//! - once the projector's header is read, it alone decides local vision and audio in;
//! - `usable` is true only for a `yes` that is served now (local; seeing and hearing also need
//!   the read projector header's flag and a server started with `--mmproj`) or behind a
//!   connected key.

// The frozen v1 interface is whole from the start (L5 section 3.1): the IPC (WP06) and the
// vendor table (WP05) are its first callers, and some variants (`ModelOrigin::StoreModel`,
// `NeedAction::InstallComponent`, ...) are first produced by later WPs.
#![allow(dead_code)]

use super::chat_model::{
    is_media_pipeline, media_arch, media_detail, media_pipeline_kind, MediaKind,
};
use super::gguf_meta::{template_markers, GgufMeta};
use crate::model_registry::RegistryModel;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CapName {
    Text,
    Vision,
    AudioIn,
    AudioOut,
    ImageGen,
    Tools,
    Reasoning,
}

impl CapName {
    pub const ALL: [CapName; 7] = [
        CapName::Text,
        CapName::Vision,
        CapName::AudioIn,
        CapName::AudioOut,
        CapName::ImageGen,
        CapName::Tools,
        CapName::Reasoning,
    ];

    /// The JSON key (`caps`, `usable` and `evidence`).
    pub fn key(self) -> &'static str {
        match self {
            CapName::Text => "text",
            CapName::Vision => "vision",
            CapName::AudioIn => "audioIn",
            CapName::AudioOut => "audioOut",
            CapName::ImageGen => "imageGen",
            CapName::Tools => "tools",
            CapName::Reasoning => "reasoning",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CapState {
    Yes,
    No,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CapSource {
    Gguf,
    Mmproj,
    HfCard,
    HfTags,
    HfConfig,
    HfTemplate,
    VendorTable,
    VendorList,
    Served,
    Onchain,
    StoreListing,
}

/// One value per capability (`Record<CapName, T>` in TS: every key present).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapMap<T> {
    pub text: T,
    pub vision: T,
    pub audio_in: T,
    pub audio_out: T,
    pub image_gen: T,
    pub tools: T,
    pub reasoning: T,
}

impl<T: Copy> CapMap<T> {
    pub fn get(&self, cap: CapName) -> T {
        match cap {
            CapName::Text => self.text,
            CapName::Vision => self.vision,
            CapName::AudioIn => self.audio_in,
            CapName::AudioOut => self.audio_out,
            CapName::ImageGen => self.image_gen,
            CapName::Tools => self.tools,
            CapName::Reasoning => self.reasoning,
        }
    }

    fn set(&mut self, cap: CapName, v: T) {
        let slot = match cap {
            CapName::Text => &mut self.text,
            CapName::Vision => &mut self.vision,
            CapName::AudioIn => &mut self.audio_in,
            CapName::AudioOut => &mut self.audio_out,
            CapName::ImageGen => &mut self.image_gen,
            CapName::Tools => &mut self.tools,
            CapName::Reasoning => &mut self.reasoning,
        };
        *slot = v;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapEvidence {
    pub source: CapSource,
    pub detail: String,
    pub as_of_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NeedAction {
    DownloadCompanion,
    InstallComponent,
    ConnectKey,
    AcceptLicense,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CapNeed {
    pub cap: CapName,
    pub action: NeedAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Acceptance {
    NotNeeded,
    Needed,
    Accepted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelLicense {
    /// An SPDX id ("Apache-2.0"), `None` when the licence is not one of the SPDX ids known here.
    pub spdx: Option<String>,
    /// The card's `license_name` (or the raw id) when it is not SPDX.
    pub name: Option<String>,
    pub url: Option<String>,
    pub gated: Option<bool>,
    pub acceptance: Acceptance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelOrigin {
    #[default]
    Local,
    Catalog,
    Cloud,
    Registry,
    /// A Store listing. Named `StoreModel`, not `Store`, because the PBA-L4-008 invoke secret scan
    /// matches type names across the crate and `invites.rs` has a secret-bearing `Store`; the
    /// wire value stays `"store"` (L5-WP03, so `model_catalog_inspect` can return capabilities).
    #[serde(rename = "store")]
    StoreModel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapContext {
    pub trained_tokens: Option<u64>,
    pub served_tokens: Option<u64>,
}

impl CapContext {
    /// The context a request gets now: the served window when serving, else the trained one.
    pub fn effective(&self) -> Option<u64> {
        self.served_tokens.or(self.trained_tokens)
    }
}

/// The v1 record (L5 section 3.1). `evidence` is keyed by a cap key, `context` or `license`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelCapabilities {
    pub schema: u8,
    pub id: String,
    pub origin: ModelOrigin,
    pub caps: CapMap<CapState>,
    pub usable: CapMap<bool>,
    pub needs: Vec<CapNeed>,
    pub context: CapContext,
    pub license: ModelLicense,
    pub evidence: BTreeMap<String, Vec<CapEvidence>>,
}

impl ModelCapabilities {
    pub fn evidence_for(&self, key: &str) -> &[CapEvidence] {
        self.evidence.get(key).map_or(&[], Vec::as_slice)
    }
}

/// The Hugging Face API facts for one repo at one commit (`/api/models/{repo}?expand[]=...` and
/// its tree; fetched by L5-WP03, passed in here).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HfModelInfo {
    pub repo: String,
    pub commit: Option<String>,
    pub pipeline_tag: Option<String>,
    pub tags: Vec<String>,
    /// `cardData.license`.
    pub license: Option<String>,
    pub license_name: Option<String>,
    /// `cardData.license_link` (author-controlled: only an `https:` link is kept).
    pub license_link: Option<String>,
    pub gated: Option<bool>,
    /// `gguf.context_length`.
    pub context_length: Option<u64>,
    /// `gguf.chat_template`.
    pub chat_template: Option<String>,
    /// Size of the projector (`mmproj-*.gguf`) in the repo at this commit, when there is one.
    pub companion_mmproj_bytes: Option<u64>,
}

/// A vendor table or listed-model row (L5-WP05).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorCaps {
    pub caps: CapMap<CapState>,
    pub context_tokens: Option<u64>,
    pub source: CapSource,
    pub detail: String,
    /// The vendor documentation page a table row cites (`None` for a listing).
    pub url: Option<String>,
    /// The member's key for this provider is connected.
    pub connected: bool,
}

/// What llama-server is serving now for this model: `--ctx-size` and whether it was started
/// with `--mmproj`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServedFacts {
    pub model_file: String,
    pub ctx_size: u32,
    pub mmproj: bool,
}

/// Everything [`derive`] reads. `onchain` carries the registry entry for a registry model; the
/// ModelRegistry stores a name, owner and CID only (lane E15), so it adds no capability claim.
/// `license_accepted` is the member's recorded acceptance for this repo and commit (L5-WP04).
#[derive(Debug, Clone, Default)]
pub struct CapInputs {
    pub id: String,
    pub origin: ModelOrigin,
    pub as_of_ms: u64,
    pub hf: Option<HfModelInfo>,
    pub gguf: Option<GgufMeta>,
    pub mmproj: Option<GgufMeta>,
    pub vendor: Option<VendorCaps>,
    pub served: Option<ServedFacts>,
    pub onchain: Option<RegistryModel>,
    pub license_accepted: bool,
}

const TEXT_PIPELINES: [&str; 5] = [
    "text-generation",
    "text2text-generation",
    "conversational",
    "image-text-to-text",
    "any-to-any",
];
const VISION_PIPELINES: [&str; 2] = ["image-text-to-text", "any-to-any"];
const AUDIO_IN_PIPELINES: [&str; 2] = ["audio-text-to-text", "any-to-any"];
/// Open licences that need no acceptance: HF card id (lowercase) to SPDX id.
const OPEN_SPDX: [(&str, &str); 8] = [
    ("apache-2.0", "Apache-2.0"),
    ("mit", "MIT"),
    ("bsd-2-clause", "BSD-2-Clause"),
    ("bsd-3-clause", "BSD-3-Clause"),
    ("cc-by-4.0", "CC-BY-4.0"),
    ("cc0-1.0", "CC0-1.0"),
    ("mpl-2.0", "MPL-2.0"),
    ("unlicense", "Unlicense"),
];

/// Other SPDX ids the HF card uses: reported as SPDX, but acceptance is still needed.
const OTHER_SPDX: [(&str, &str); 12] = [
    ("cc-by-sa-4.0", "CC-BY-SA-4.0"),
    ("cc-by-nc-4.0", "CC-BY-NC-4.0"),
    ("cc-by-nc-sa-4.0", "CC-BY-NC-SA-4.0"),
    ("cc-by-nc-nd-4.0", "CC-BY-NC-ND-4.0"),
    ("cc-by-nd-4.0", "CC-BY-ND-4.0"),
    ("gpl-2.0", "GPL-2.0-only"),
    ("gpl-3.0", "GPL-3.0-only"),
    ("lgpl-2.1", "LGPL-2.1-only"),
    ("lgpl-3.0", "LGPL-3.0-only"),
    ("agpl-3.0", "AGPL-3.0-only"),
    ("epl-2.0", "EPL-2.0"),
    ("wtfpl", "WTFPL"),
];
/// Encoder-only architectures (embedding and reranker weights): not chat weights, so the header
/// adds no `text` claim. Absence here is not proof of chat either; it is the common case.
const ENCODER_ONLY_ARCHS: [&str; 8] = [
    "bert",
    "nomic-bert",
    "nomic-bert-moe",
    "jina-bert-v2",
    "jina-bert-v3",
    "modern-bert",
    "neo-bert",
    "t5encoder",
];

/// Why a header is not a chat model: a projector or an adapter, by any fact that marks one
/// (older projectors from `convert_image_encoder_to_gguf.py` carry no `general.type`).
fn non_model_reason(g: &GgufMeta) -> Option<String> {
    if let Some(t) = g
        .general_type
        .as_deref()
        .filter(|t| *t == "mmproj" || *t == "adapter")
    {
        return Some(format!("general.type = {t}"));
    }
    if g.architecture.as_deref() == Some("clip") {
        return Some("general.architecture = clip (a projector)".into());
    }
    if g.has_vision_encoder || g.has_audio_encoder {
        return Some("clip encoder flag set (a projector)".into());
    }
    g.adapter_type
        .as_deref()
        .map(|a| format!("adapter.type = {a} (an adapter)"))
}

/// Claims collected from every source before the final state is chosen.
struct Draft {
    as_of_ms: u64,
    caps: CapMap<CapState>,
    /// A local source (header, projector, HF repo) says yes: usable once served.
    local_yes: CapMap<bool>,
    claims: Vec<(CapName, CapState, CapEvidence)>,
}

impl Draft {
    fn ev(&self, source: CapSource, detail: String, url: Option<String>) -> CapEvidence {
        let as_of_ms = self.as_of_ms;
        CapEvidence {
            source,
            detail,
            as_of_ms,
            url,
        }
    }

    /// Yes beats no and unknown; no beats only unknown.
    fn claim(&mut self, cap: CapName, st: CapState, local: bool, ev: CapEvidence) {
        if st == CapState::Yes || self.caps.get(cap) == CapState::Unknown {
            self.caps.set(cap, st);
        }
        if local && st == CapState::Yes {
            self.local_yes.set(cap, true);
        }
        self.claims.push((cap, st, ev));
    }

    /// A yes from the model's own files or repo.
    fn local(&mut self, cap: CapName, source: CapSource, why: String, url: Option<String>) {
        let ev = self.ev(source, why, url);
        self.claim(cap, CapState::Yes, true, ev);
    }
}

fn hf_url(h: &HfModelInfo) -> Option<String> {
    if h.repo.is_empty() {
        return None;
    }
    Some(match &h.commit {
        Some(c) => format!("https://huggingface.co/{}/tree/{c}", h.repo),
        None => format!("https://huggingface.co/{}", h.repo),
    })
}

/// Derive the capability record. Pure.
pub fn derive(i: &CapInputs) -> ModelCapabilities {
    let mut d = Draft {
        as_of_ms: i.as_of_ms,
        caps: CapMap::default(),
        local_yes: CapMap::default(),
        claims: Vec::new(),
    };
    match i.gguf.as_ref().and_then(non_model_reason) {
        Some(why) => {
            for cap in CapName::ALL {
                let ev = d.ev(CapSource::Gguf, format!("{why}: not a chat model"), None);
                d.claim(cap, CapState::No, false, ev);
            }
        }
        None => local_claims(&mut d, i),
    }
    if let Some(v) = &i.vendor {
        for cap in CapName::ALL
            .into_iter()
            .filter(|c| v.caps.get(*c) != CapState::Unknown)
        {
            let ev = d.ev(v.source, v.detail.clone(), v.url.clone());
            d.claim(cap, v.caps.get(cap), false, ev);
        }
    }

    let mut usable = CapMap::default();
    for cap in CapName::ALL {
        // Seeing and hearing need a projector loaded whose own header has the encoder; no local
        // engine makes images or speech yet.
        let projector = |flag: fn(&GgufMeta) -> bool| i.mmproj.as_ref().is_some_and(flag);
        let local_ok = i.served.as_ref().is_some_and(|s| match cap {
            CapName::Vision => s.mmproj && projector(|p| p.has_vision_encoder),
            CapName::AudioIn => s.mmproj && projector(|p| p.has_audio_encoder),
            CapName::AudioOut | CapName::ImageGen => false,
            _ => true,
        }) && d.local_yes.get(cap);
        let cloud_ok = i
            .vendor
            .as_ref()
            .is_some_and(|v| v.connected && v.caps.get(cap) == CapState::Yes);
        usable.set(
            cap,
            d.caps.get(cap) == CapState::Yes && (local_ok || cloud_ok),
        );
    }

    let (context, context_ev) = context(i);
    let (license, license_ev) = license(i);
    let needs = needs(i, &d, &usable, &license);
    let mut evidence: BTreeMap<String, Vec<CapEvidence>> = BTreeMap::new();
    for (cap, st, ev) in d.claims {
        // Only the evidence for the state that was chosen.
        if st == d.caps.get(cap) {
            evidence.entry(cap.key().to_string()).or_default().push(ev);
        }
    }
    for (key, ev) in [("context", context_ev), ("license", license_ev)] {
        if !ev.is_empty() {
            evidence.insert(key.to_string(), ev);
        }
    }
    let (schema, id, origin, caps) = (1, i.id.clone(), i.origin, d.caps);
    ModelCapabilities {
        schema,
        id,
        origin,
        caps,
        usable,
        needs,
        context,
        license,
        evidence,
    }
}

/// Claims from the model's own header, its projector and its HF repo.
fn local_claims(d: &mut Draft, i: &CapInputs) {
    if let Some(g) = &i.gguf {
        // L5-WP08m: an image or video diffusion architecture is not text; an image one makes images
        // (not usable here: no local image engine ships in this build).
        let media = g
            .architecture
            .as_deref()
            .and_then(|a| media_arch(a).map(|k| (a, k)));
        if let Some((arch, kind)) = media {
            let why = media_detail(kind, arch);
            let ev = d.ev(CapSource::Gguf, format!("{why}: not a chat model"), None);
            d.claim(CapName::Text, CapState::No, false, ev);
            if kind == MediaKind::Image {
                d.local(CapName::ImageGen, CapSource::Gguf, why, None);
            }
        }
        let chat_arch = g
            .architecture
            .as_ref()
            .filter(|a| !ENCODER_ONLY_ARCHS.contains(&a.as_str()))
            .filter(|_| media.is_none());
        if let Some(arch) = chat_arch {
            d.local(
                CapName::Text,
                CapSource::Gguf,
                format!("general.architecture = {arch}"),
                None,
            );
        }
        if g.chat_template_markers.tools {
            let why = "tokenizer.chat_template has a tools block".to_string();
            d.local(CapName::Tools, CapSource::Gguf, why, None);
        }
    }
    if let Some(p) = &i.mmproj {
        if p.has_vision_encoder {
            let why = "projector header: clip.has_vision_encoder = true".to_string();
            d.local(CapName::Vision, CapSource::Mmproj, why, None);
        }
        if p.has_audio_encoder {
            let why = "projector header: clip.has_audio_encoder = true".to_string();
            d.local(CapName::AudioIn, CapSource::Mmproj, why, None);
        }
    }
    let Some(h) = &i.hf else { return };
    let known = |t: &&str| {
        TEXT_PIPELINES.contains(t) || AUDIO_IN_PIPELINES.contains(t) || is_media_pipeline(t)
    };
    let tag = h.tags.iter().map(String::as_str).find(known);
    if let Some(p) = h.pipeline_tag.as_deref().or(tag) {
        // L5-WP08m: an image or video generation pipeline is not text.
        if let Some(kind) = media_pipeline_kind(p) {
            let why = format!("pipeline_tag = {p}");
            let ev = d.ev(
                CapSource::HfTags,
                format!("{why}: not a chat model"),
                hf_url(h),
            );
            d.claim(CapName::Text, CapState::No, false, ev);
            if kind == MediaKind::Image {
                d.local(CapName::ImageGen, CapSource::HfTags, why, hf_url(h));
            }
        }
        if TEXT_PIPELINES.contains(&p) {
            d.local(
                CapName::Text,
                CapSource::HfTags,
                format!("pipeline_tag = {p}"),
                hf_url(h),
            );
        }
        // A pipeline tag says vision or audio only when the repo also has the projector, and only
        // until that projector's header is read: then the header decides.
        let companion = h.companion_mmproj_bytes.filter(|_| i.mmproj.is_none());
        if let Some(bytes) = companion {
            let why = format!("pipeline_tag = {p} and the repo has a projector ({bytes} bytes)");
            if VISION_PIPELINES.contains(&p) {
                d.local(CapName::Vision, CapSource::HfTags, why.clone(), hf_url(h));
            }
            if AUDIO_IN_PIPELINES.contains(&p) {
                d.local(CapName::AudioIn, CapSource::HfTags, why, hf_url(h));
            }
        }
    }
    if h.chat_template
        .as_ref()
        .is_some_and(|t| template_markers(t.as_bytes()).tools)
    {
        let why = "gguf.chat_template has a tools block".to_string();
        d.local(CapName::Tools, CapSource::HfTemplate, why, hf_url(h));
    }
}

/// The trained context (header, then HF, then vendor) and the served one, served evidence first.
fn context(i: &CapInputs) -> (CapContext, Vec<CapEvidence>) {
    let as_of_ms = i.as_of_ms;
    let ev = |source, detail| CapEvidence {
        source,
        detail,
        as_of_ms,
        url: None,
    };
    let mut out = Vec::new();
    let served_tokens = i.served.as_ref().map(|s| u64::from(s.ctx_size));
    if let Some(s) = &i.served {
        let why = format!(
            "llama-server --ctx-size {} for {}",
            s.ctx_size, s.model_file
        );
        out.push(ev(CapSource::Served, why));
    }
    let header = i.gguf.as_ref().and_then(|g| g.context_length);
    let hf = i.hf.as_ref().and_then(|h| h.context_length);
    let vendor = i
        .vendor
        .as_ref()
        .and_then(|v| v.context_tokens.map(|n| (v.source, n)));
    let trained = header
        .map(|n| (CapSource::Gguf, "<arch>.context_length", n))
        .or(hf.map(|n| (CapSource::HfConfig, "gguf.context_length", n)))
        .or(vendor.map(|(s, n)| (s, "vendor context window", n)));
    if let Some((source, key, n)) = trained {
        out.push(ev(source, format!("{key} = {n}")));
    }
    let trained_tokens = trained.map(|(_, _, n)| n);
    (
        CapContext {
            trained_tokens,
            served_tokens,
        },
        out,
    )
}

/// The licence: the HF card first, then the header. Acceptance is needed unless the id is one
/// of the open SPDX ids above and the repo is not gated; a cloud model runs under the provider's
/// terms on the member's own key.
fn license(i: &CapInputs) -> (ModelLicense, Vec<CapEvidence>) {
    let hf = i.hf.as_ref();
    let url_of = |h: Option<&HfModelInfo>| h.and_then(hf_url);
    let as_of_ms = i.as_of_ms;
    let mut ev = Vec::new();
    let mut push = |source, detail, url| {
        ev.push(CapEvidence {
            source,
            detail,
            as_of_ms,
            url,
        })
    };
    let card = hf.and_then(|h| h.license.clone());
    if let Some(l) = &card {
        push(
            CapSource::HfCard,
            format!("cardData.license = {l}"),
            url_of(hf),
        );
    }
    let header = i.gguf.as_ref().and_then(|g| g.general_license.clone());
    if let Some(l) = &header {
        push(CapSource::Gguf, format!("general.license = {l}"), None);
    }
    let gated = hf.and_then(|h| h.gated);
    if gated == Some(true) {
        let why = "gated repo: its terms are accepted on Hugging Face".to_string();
        push(CapSource::HfCard, why, url_of(hf));
    }
    let provider_terms = i.origin == ModelOrigin::Cloud && hf.is_none() && i.gguf.is_none();
    if provider_terms {
        push(
            CapSource::VendorTable,
            "provider terms apply to the member's own key".into(),
            None,
        );
    }
    let raw = card.or(header);
    let find = |table: &[(&str, &'static str)]| {
        table
            .iter()
            .find(|(id, _)| raw.as_deref().is_some_and(|r| id.eq_ignore_ascii_case(r)))
            .map(|(_, s)| *s)
    };
    let open = find(&OPEN_SPDX);
    let spdx = open.or_else(|| find(&OTHER_SPDX)).map(str::to_string);
    let name = match spdx {
        Some(_) => None,
        None => hf
            .and_then(|h| h.license_name.clone())
            .or(raw)
            .filter(|n| n != "other"),
    };
    let spdx_page = spdx
        .as_ref()
        .map(|s| format!("https://spdx.org/licenses/{s}.html"));
    // The link is rendered as a link: an author-controlled `javascript:`/`file:`/`http:` is dropped.
    let link = hf
        .and_then(|h| h.license_link.clone())
        .filter(|l| l.starts_with("https://"));
    let url = link.or(spdx_page);
    let acceptance = match (
        !provider_terms && (open.is_none() || gated == Some(true)),
        i.license_accepted,
    ) {
        (false, _) => Acceptance::NotNeeded,
        (true, true) => Acceptance::Accepted,
        (true, false) => Acceptance::Needed,
    };
    (
        ModelLicense {
            spdx,
            name,
            url,
            gated,
            acceptance,
        },
        ev,
    )
}

/// What the member can do to make a `yes` usable: fetch the projector, connect a key, or accept
/// the licence. Never an action for an `unknown`.
fn needs(i: &CapInputs, d: &Draft, usable: &CapMap<bool>, lic: &ModelLicense) -> Vec<CapNeed> {
    let need = |cap, action, bytes, label| CapNeed {
        cap,
        action,
        bytes,
        label,
    };
    let mut out = Vec::new();
    let companion = i.hf.as_ref().and_then(|h| h.companion_mmproj_bytes);
    if let (None, Some(bytes)) = (&i.mmproj, companion) {
        for cap in [CapName::Vision, CapName::AudioIn] {
            if d.caps.get(cap) == CapState::Yes && d.local_yes.get(cap) && !usable.get(cap) {
                let label = format!("Download the projector ({} MB)", bytes.div_ceil(1_000_000));
                out.push(need(cap, NeedAction::DownloadCompanion, Some(bytes), label));
            }
        }
    }
    if let Some(v) = i.vendor.as_ref().filter(|v| !v.connected) {
        if let Some(cap) = CapName::ALL
            .into_iter()
            .find(|c| v.caps.get(*c) == CapState::Yes)
        {
            let label = "Connect your key for this provider".to_string();
            out.push(need(cap, NeedAction::ConnectKey, None, label));
        }
    }
    if lic.acceptance == Acceptance::Needed {
        let label = match lic.spdx.as_ref().or(lic.name.as_ref()) {
            Some(n) => format!("Accept the licence ({n})"),
            None => "Review the licence: none is recorded".to_string(),
        };
        out.push(need(CapName::Text, NeedAction::AcceptLicense, None, label));
    }
    out
}
