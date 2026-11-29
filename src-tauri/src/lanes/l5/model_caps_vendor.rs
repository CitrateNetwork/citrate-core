//! L5-WP05 (planset v060, AR-E7.2): the vendor capability table and the listed-model rule. The
//! rows feed `CapInputs.vendor` ([`super::model_caps::VendorCaps`]); the capabilities IPC
//! (L5-WP06) is the first caller.
//!
//! Data source (Rule 7): one reviewed row per (vendor, model id) in the chat catalogs the model
//! proxy prices from (`provider_openai::catalog`, `provider_anthropic::catalog`,
//! `provider_gemini::catalog`, `provider_chat_vendors::catalog`), each citing the vendor's own
//! model documentation and the date it was read; plus the live `listedModels` of the member's
//! key test (`KeyTest.models`).
//!
//! The rules:
//! - a row sets only what the vendor documents. An input or output modality list counts as
//!   complete, so a modality it leaves out is `no`; anything the page does not cover is `unknown`;
//! - the values are documentation-sourced, not runtime-proven: the detail says "per the vendor's
//!   docs" and the date, and a row read more than [`STALE_AFTER_DAYS`] ago is flagged stale;
//! - a model the key lists with no row is `text` yes, everything else `unknown`, "not checked";
//! - a custom endpoint is unverified (ADR P-3, D-11): always all `unknown`, even when its id
//!   matches a row;
//! - Cognition is a remote-agent delegate, not a chat model: no record.
//!
//! A tripwire test fails when a catalog gains a model without a row, or a row outlives its model.

// Not wired yet: the capabilities IPC (L5-WP06) is the first caller outside the tests.
#![allow(dead_code)]

use super::model_caps::{CapMap, CapSource, CapState, VendorCaps};
use crate::model_provider::{ProviderId, Vendor};

/// A row read more than this many days ago is flagged stale until it is reviewed again.
pub(crate) const STALE_AFTER_DAYS: u64 = 90;

const DAY_MS: u64 = 86_400_000;

/// One reviewed row. `text` is always yes: every row is a model of a chat catalog whose page
/// documents text in and text out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VendorRow {
    pub vendor: Vendor,
    pub model: &'static str,
    pub vision: CapState,
    pub audio_in: CapState,
    pub audio_out: CapState,
    pub image_gen: CapState,
    pub tools: CapState,
    pub reasoning: CapState,
    pub context_tokens: Option<u64>,
    /// The vendor's documentation page the values come from.
    pub url: &'static str,
    /// The date the page was read (UTC year, month, day).
    pub fetched: (i32, u32, u32),
    /// What the page says, in short.
    pub note: &'static str,
}

impl VendorRow {
    fn caps(&self) -> CapMap<CapState> {
        CapMap {
            text: Y,
            vision: self.vision,
            audio_in: self.audio_in,
            audio_out: self.audio_out,
            image_gen: self.image_gen,
            tools: self.tools,
            reasoning: self.reasoning,
        }
    }
}

const Y: CapState = CapState::Yes;
const N: CapState = CapState::No;
const U: CapState = CapState::Unknown;
const READ_2026_11_28: (i32, u32, u32) = (2026, 11, 28);

/// Row constructor: vision, audio in, audio out, image out, tools, reasoning, context.
const fn r(
    vendor: Vendor,
    model: &'static str,
    [vision, audio_in, audio_out, image_gen, tools, reasoning]: [CapState; 6],
    context_tokens: Option<u64>,
    url: &'static str,
    note: &'static str,
) -> VendorRow {
    VendorRow {
        vendor,
        model,
        vision,
        audio_in,
        audio_out,
        image_gen,
        tools,
        reasoning,
        context_tokens,
        url,
        fetched: READ_2026_11_28,
        note,
    }
}

const OPENAI_NOTE: &str = "input text, image; output text; function calling; reasoning effort";
const CLAUDE_OVERVIEW: &str = "https://platform.claude.com/docs/en/models/overview";
const CLAUDE_NOTE: &str =
    "text and image input, text output, vision, tool use; adaptive thinking; 1M context";
const GEMINI_NOTE: &str =
    "inputs text, image, video, audio, PDF; output text; function calling; thinking";
const XAI_NOTE: &str = "input text, image; output text; function calling: yes";
const DEEPSEEK_PRICING: &str = "https://api-docs.deepseek.com/quick_start/pricing/";
const META_MODELS: &str = "https://dev.meta.ai/docs/models";
const META_NOTE: &str =
    "input text, image, video, audio, PDF; output text; tool calls; no reasoning mode stated";

const ROWS: [VendorRow; 29] = [
    // OpenAI: each model's page lists its modalities, function calling and reasoning effort.
    r(
        Vendor::OpenAi,
        "gpt-6-astra",
        [Y, N, N, N, Y, Y],
        Some(1_050_000),
        "https://developers.openai.com/api/docs/models/gpt-6-astra",
        OPENAI_NOTE,
    ),
    r(
        Vendor::OpenAi,
        "gpt-6.1-sol",
        [Y, N, N, N, Y, Y],
        Some(1_050_000),
        "https://developers.openai.com/api/docs/models/gpt-6.1-sol",
        OPENAI_NOTE,
    ),
    r(
        Vendor::OpenAi,
        "gpt-6.1-terra",
        [Y, N, N, N, Y, Y],
        Some(1_050_000),
        "https://developers.openai.com/api/docs/models/gpt-6.1-terra",
        OPENAI_NOTE,
    ),
    r(
        Vendor::OpenAi,
        "gpt-6-sol",
        [Y, N, N, N, Y, Y],
        Some(1_050_000),
        "https://developers.openai.com/api/docs/models/gpt-6-sol",
        OPENAI_NOTE,
    ),
    r(
        Vendor::OpenAi,
        "gpt-6-luna",
        [Y, N, N, N, Y, Y],
        Some(1_050_000),
        "https://developers.openai.com/api/docs/models/gpt-6-luna",
        OPENAI_NOTE,
    ),
    // Anthropic: the model's page says "Text and images -> text"; tool use is documented for the
    // current models only (the overview and the tool-use token table), not for Fable 5.1.
    r(
        Vendor::Anthropic,
        "claude-fable-5-1",
        [Y, N, N, N, U, Y],
        Some(1_000_000),
        "https://platform.claude.com/docs/en/models/fable-5-1/overview",
        "text and images -> text; adaptive thinking; 1M context; tool use not stated (legacy)",
    ),
    r(
        Vendor::Anthropic,
        "claude-opus-5-5",
        [Y, N, N, N, Y, Y],
        Some(1_000_000),
        CLAUDE_OVERVIEW,
        CLAUDE_NOTE,
    ),
    r(
        Vendor::Anthropic,
        "claude-sonnet-5-5",
        [Y, N, N, N, Y, Y],
        Some(1_000_000),
        CLAUDE_OVERVIEW,
        CLAUDE_NOTE,
    ),
    r(
        Vendor::Anthropic,
        "claude-haiku-5-5",
        [Y, N, N, N, Y, Y],
        Some(1_000_000),
        CLAUDE_OVERVIEW,
        CLAUDE_NOTE,
    ),
    // Gemini: each model's page lists inputs, outputs, function calling and thinking.
    r(
        Vendor::Gemini,
        "gemini-4-argon",
        [Y, Y, N, N, Y, Y],
        Some(1_048_576),
        "https://aistudio.google.com/docs/models/gemini-4-argon",
        GEMINI_NOTE,
    ),
    r(
        Vendor::Gemini,
        "gemini-3.8-flash",
        [Y, Y, N, N, Y, Y],
        Some(1_048_576),
        "https://aistudio.google.com/docs/models/gemini-3.8-flash",
        GEMINI_NOTE,
    ),
    r(
        Vendor::Gemini,
        "gemini-3.6-flash",
        [Y, Y, N, N, Y, Y],
        Some(1_048_576),
        "https://aistudio.google.com/docs/models/gemini-3.6-flash",
        GEMINI_NOTE,
    ),
    r(
        Vendor::Gemini,
        "gemini-3.5-flash-lite",
        [Y, Y, N, N, Y, Y],
        Some(1_048_576),
        "https://aistudio.google.com/docs/models/gemini-3.5-flash-lite",
        GEMINI_NOTE,
    ),
    r(
        Vendor::Gemini,
        "gemini-3.1-pro-preview",
        [Y, Y, N, N, Y, Y],
        Some(1_048_576),
        "https://aistudio.google.com/docs/models/gemini-3.1-pro-preview",
        GEMINI_NOTE,
    ),
    r(
        Vendor::Gemini,
        "gemini-2.5-pro",
        [Y, Y, N, N, Y, Y],
        Some(1_048_576),
        "https://aistudio.google.com/docs/models/gemini-2.5-pro",
        "inputs audio, images, video, text, PDF; output text; function calling; thinking; \
         deprecated: routes to Gemini 3.8 Flash from 2026-12-01",
    ),
    r(
        Vendor::Gemini,
        "gemini-2.5-flash",
        [Y, Y, N, N, Y, Y],
        Some(1_048_576),
        "https://aistudio.google.com/docs/models/gemini-2.5-flash",
        "inputs text, images, video, audio; output text; function calling; thinking; \
         deprecated: routes to Gemini 3.5 Flash-Lite from 2026-12-01",
    ),
    r(
        Vendor::Gemini,
        "gemini-2.5-flash-lite",
        [Y, Y, N, N, Y, Y],
        Some(1_048_576),
        "https://aistudio.google.com/docs/models/gemini-2.5-flash-lite",
        GEMINI_NOTE,
    ),
    // xAI: each model's page lists modalities, function calling and reasoning.
    r(
        Vendor::Xai,
        "grok-4.7",
        [Y, N, N, N, Y, Y],
        Some(500_000),
        "https://docs.x.ai/developers/models/grok-4.7",
        XAI_NOTE,
    ),
    r(
        Vendor::Xai,
        "grok-4.6",
        [Y, N, N, N, Y, Y],
        Some(500_000),
        "https://docs.x.ai/developers/models/grok-4.6",
        XAI_NOTE,
    ),
    r(
        Vendor::Xai,
        "grok-4.5",
        [Y, N, N, N, Y, Y],
        Some(500_000),
        "https://docs.x.ai/developers/models/grok-4.5",
        XAI_NOTE,
    ),
    r(
        Vendor::Xai,
        "grok-4.3",
        [Y, N, N, N, Y, Y],
        Some(1_000_000),
        "https://docs.x.ai/developers/models/grok-4.3",
        XAI_NOTE,
    ),
    r(
        Vendor::Xai,
        "grok-4.20-0309-reasoning",
        [Y, N, N, N, Y, Y],
        Some(1_000_000),
        "https://docs.x.ai/developers/models/grok-4.20-0309-reasoning",
        XAI_NOTE,
    ),
    r(
        Vendor::Xai,
        "grok-4.20-0309-non-reasoning",
        [Y, N, N, N, Y, N],
        Some(1_000_000),
        "https://docs.x.ai/developers/models/grok-4.20-0309-non-reasoning",
        "input text, image; output text; function calling: yes; reasoning: no",
    ),
    // DeepSeek: the models table states image input, tool calls and thinking mode; it lists no
    // audio or output modalities. Core turns thinking off on every request (provider_chat_vendors),
    // which changes what is served, not what the model documents.
    r(
        Vendor::DeepSeek,
        "deepseek-flash",
        [Y, U, U, U, Y, Y],
        Some(1_000_000),
        DEEPSEEK_PRICING,
        "context 1M; image input; tool calls; thinking and non-thinking modes",
    ),
    r(
        Vendor::DeepSeek,
        "deepseek-v4-pro",
        [N, U, U, U, Y, Y],
        Some(1_000_000),
        DEEPSEEK_PRICING,
        "context 1M; image input not supported; tool calls; thinking and non-thinking modes",
    ),
    // Meta: the models page lists modalities per family; tool calls are described for Wonder
    // ("calls tools in parallel") and Spark ("multi-step tool loops"); no reasoning mode is stated.
    r(
        Vendor::Meta,
        "muse-wonder-1.0",
        [Y, Y, N, N, Y, U],
        Some(1_048_576),
        META_MODELS,
        META_NOTE,
    ),
    r(
        Vendor::Meta,
        "muse-spark-1.3",
        [Y, Y, N, N, Y, U],
        Some(1_048_576),
        META_MODELS,
        META_NOTE,
    ),
    r(
        Vendor::Meta,
        "muse-spark-1.2",
        [Y, Y, N, N, Y, U],
        Some(1_048_576),
        META_MODELS,
        META_NOTE,
    ),
    r(
        Vendor::Meta,
        "muse-spark-1.1",
        [Y, Y, N, N, Y, U],
        Some(1_048_576),
        META_MODELS,
        META_NOTE,
    ),
];

/// Every reviewed row.
pub(crate) fn rows() -> &'static [VendorRow] {
    &ROWS
}

/// The row for one vendor model id (exact match).
pub(crate) fn row(vendor: Vendor, model: &str) -> Option<&'static VendorRow> {
    ROWS.iter().find(|r| r.vendor == vendor && r.model == model)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
pub(crate) fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The row was read more than [`STALE_AFTER_DAYS`] days before `as_of_ms`.
pub(crate) fn is_stale(row: &VendorRow, as_of_ms: u64) -> bool {
    let (y, m, d) = row.fetched;
    let read_day = days_from_civil(y, m, d);
    let today = i64::try_from(as_of_ms / DAY_MS).unwrap_or(i64::MAX);
    let limit = i64::try_from(STALE_AFTER_DAYS).unwrap_or(i64::MAX);
    today.saturating_sub(read_day) > limit
}

fn all_unknown() -> CapMap<CapState> {
    CapMap::default()
}

/// The vendor facts for one model behind one provider, for `CapInputs.vendor`. `listed` is the
/// key test's `listedModels`; `connected` says the member's key for this provider is set.
pub(crate) fn vendor_caps(
    provider: &ProviderId,
    model: &str,
    listed: &[String],
    connected: bool,
    as_of_ms: u64,
) -> Option<VendorCaps> {
    let is_listed = listed.iter().any(|m| m == model);
    let from_listing = || {
        let mut caps = all_unknown();
        caps.text = Y;
        VendorCaps {
            caps,
            context_tokens: None,
            source: CapSource::VendorList,
            detail: "listed by the provider for this key; not checked against the vendor's docs"
                .into(),
            url: None,
            connected,
        }
    };
    match provider {
        ProviderId::Custom(_) => Some(VendorCaps {
            caps: all_unknown(),
            context_tokens: None,
            source: CapSource::VendorList,
            detail: "custom endpoint (unverified): not checked".into(),
            url: None,
            connected,
        }),
        ProviderId::Cognition => None,
        ProviderId::Gateway => is_listed.then(from_listing),
        ProviderId::Vendor(v) => match row(*v, model) {
            Some(r) => {
                let (y, m, d) = r.fetched;
                let read = format!("{y:04}-{m:02}-{d:02}");
                let detail = if is_stale(r, as_of_ms) {
                    format!(
                        "per the vendor's docs, read {read} (stale: over {STALE_AFTER_DAYS} days, \
                         the row needs review): {}",
                        r.note
                    )
                } else {
                    format!("per the vendor's docs, read {read}: {}", r.note)
                };
                Some(VendorCaps {
                    caps: r.caps(),
                    context_tokens: r.context_tokens,
                    source: CapSource::VendorTable,
                    detail,
                    url: Some(r.url.to_string()),
                    connected,
                })
            }
            None => is_listed.then(from_listing),
        },
    }
}
