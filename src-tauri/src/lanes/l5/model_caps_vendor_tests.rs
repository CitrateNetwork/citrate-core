// L5-WP05 (planset v060, AR-E7.2, L5 section 4): the vendor capability table and the
// listed-model rule. Every value is a struct or a const; nothing touches the network.
//
// The catalog tripwire reads the same `catalog()` functions the model proxy prices from, so a
// catalog that gains a model without a reviewed row fails here, and a row whose model left the
// catalog fails too.

use super::model_caps::{derive, CapInputs, CapName, CapSource, CapState, ModelOrigin};
use super::model_caps_vendor::{
    days_from_civil, is_stale, row, rows, vendor_caps, VendorRow, STALE_AFTER_DAYS,
};
use crate::model_provider::{ModelInfo, ProviderId, Vendor};

const DAY_MS: u64 = 86_400_000;

/// Every governed vendor's chat catalog, from the files the proxy prices from (E9).
fn catalogs() -> Vec<(Vendor, Vec<ModelInfo>)> {
    Vendor::ALL
        .into_iter()
        .map(|v| {
            let models = match v {
                Vendor::OpenAi => crate::provider_openai::catalog(),
                Vendor::Anthropic => crate::provider_anthropic::catalog(),
                Vendor::Gemini => crate::provider_gemini::catalog(),
                Vendor::Xai | Vendor::DeepSeek | Vendor::Meta => {
                    crate::provider_chat_vendors::catalog(v)
                }
            };
            (v, models)
        })
        .collect()
}

/// The documentation host each vendor's rows must cite.
fn doc_host(v: Vendor) -> &'static str {
    match v {
        Vendor::OpenAi => "https://developers.openai.com/",
        Vendor::Anthropic => "https://platform.claude.com/docs/",
        Vendor::Gemini => "https://aistudio.google.com/docs/",
        Vendor::Xai => "https://docs.x.ai/",
        Vendor::DeepSeek => "https://api-docs.deepseek.com/",
        Vendor::Meta => "https://dev.meta.ai/docs/",
    }
}

fn fetched_ms(r: &VendorRow) -> u64 {
    let (y, m, d) = r.fetched;
    let days = days_from_civil(y, m, d);
    assert!(days > 0, "{} fetch date before 1970", r.model);
    u64::try_from(days).expect("positive day count") * DAY_MS
}

fn now_ms() -> u64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after 1970");
    u64::try_from(since.as_millis()).expect("millis fit u64")
}

fn listed(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

#[test]
fn every_catalog_model_has_a_row_with_a_source_url() {
    let mut checked = 0;
    for (v, models) in catalogs() {
        for m in models {
            let Some(r) = row(v, &m.id) else {
                panic!(
                    "{}/{} is in the catalog but has no reviewed row in model_caps_vendor.rs",
                    v.id(),
                    m.id
                );
            };
            assert!(
                r.url.starts_with(doc_host(v)),
                "{}/{} cites {} (want the vendor's docs at {})",
                v.id(),
                m.id,
                r.url,
                doc_host(v)
            );
            assert!(!r.note.is_empty(), "{}/{} has no note", v.id(), m.id);
            checked += 1;
        }
    }
    assert!(checked >= 29, "only {checked} catalog models checked");
}

#[test]
fn every_row_is_a_catalog_model_and_unique() {
    let cats = catalogs();
    let mut seen = std::collections::BTreeSet::new();
    for r in rows() {
        assert!(
            seen.insert((r.vendor, r.model)),
            "duplicate row {}/{}",
            r.vendor.id(),
            r.model
        );
        let in_catalog = cats
            .iter()
            .any(|(v, ms)| *v == r.vendor && ms.iter().any(|m| m.id == r.model));
        assert!(
            in_catalog,
            "row {}/{} names a model no catalog serves",
            r.vendor.id(),
            r.model
        );
    }
}

#[test]
fn rows_have_a_fetch_date_within_90_days_or_are_flagged_stale() {
    let now = now_ms();
    for r in rows() {
        let (_, m, d) = r.fetched;
        assert!(
            (1..=12).contains(&m) && (1..=31).contains(&d),
            "{}",
            r.model
        );
        let at = fetched_ms(r);
        assert!(at <= now, "{} fetch date is in the future", r.model);
        let Some(c) = vendor_caps(&ProviderId::Vendor(r.vendor), r.model, &[], true, now) else {
            panic!("{} has a row but no caps", r.model);
        };
        let age_days = (now - at) / DAY_MS;
        if age_days > STALE_AFTER_DAYS {
            assert!(is_stale(r, now), "{} is {age_days} days old", r.model);
            assert!(
                c.detail.contains("stale"),
                "{} is {age_days} days old and not flagged: {}",
                r.model,
                c.detail
            );
        } else {
            assert!(!is_stale(r, now), "{}", r.model);
            assert!(!c.detail.contains("stale"), "{}: {}", r.model, c.detail);
        }
        // The boundary, independent of today's date: fresh on day 90, stale on day 91.
        let day = |n: u64| at + n * DAY_MS;
        assert!(!is_stale(r, day(STALE_AFTER_DAYS)), "{}", r.model);
        assert!(is_stale(r, day(STALE_AFTER_DAYS + 1)), "{}", r.model);
        let late = vendor_caps(
            &ProviderId::Vendor(r.vendor),
            r.model,
            &[],
            true,
            day(STALE_AFTER_DAYS + 1),
        );
        assert!(
            late.is_some_and(|c| c.detail.contains("stale")),
            "{}",
            r.model
        );
    }
}

#[test]
fn unlisted_model_is_unknown_not_no() {
    // Scenario: a connected key lists a model id the table does not know.
    let id = "gpt-7-preview-not-in-the-table";
    assert!(row(Vendor::OpenAi, id).is_none());
    let Some(v) = vendor_caps(
        &ProviderId::Vendor(Vendor::OpenAi),
        id,
        &listed(&["gpt-6-sol", id]),
        true,
        now_ms(),
    ) else {
        panic!("a listed model gets a record");
    };
    assert_eq!(v.source, CapSource::VendorList);
    assert_eq!(v.caps.get(CapName::Text), CapState::Yes);
    for cap in CapName::ALL.into_iter().filter(|c| *c != CapName::Text) {
        assert_eq!(v.caps.get(cap), CapState::Unknown, "{cap:?}");
    }
    assert_eq!(v.context_tokens, None);
    assert!(v.detail.contains("not checked"), "{}", v.detail);

    // Through derive: text is usable on the connected key, the rest stays unknown.
    let c = derive(&CapInputs {
        id: format!("cloud:openai/{id}"),
        origin: ModelOrigin::Cloud,
        as_of_ms: now_ms(),
        vendor: Some(v),
        ..CapInputs::default()
    });
    assert_eq!(c.caps.get(CapName::Text), CapState::Yes);
    assert!(c.usable.get(CapName::Text));
    for cap in CapName::ALL.into_iter().filter(|c| *c != CapName::Text) {
        assert_eq!(c.caps.get(cap), CapState::Unknown, "{cap:?}");
        assert!(!c.usable.get(cap), "{cap:?}");
    }

    // Neither in the table nor listed: nothing is claimed at all.
    let none = vendor_caps(
        &ProviderId::Vendor(Vendor::OpenAi),
        id,
        &listed(&["gpt-6-sol"]),
        true,
        now_ms(),
    );
    assert!(none.is_none());
}

#[test]
fn custom_endpoints_are_always_unknown() {
    // Unverified per D-11: even a listed id that matches a table row claims nothing.
    let Some(custom) = ProviderId::parse("custom-my-proxy") else {
        panic!("custom id parses");
    };
    for (id, listing) in [
        ("gpt-6-sol", listed(&["gpt-6-sol"])),
        ("claude-opus-5-5", listed(&[])),
        ("anything", listed(&["anything"])),
    ] {
        let Some(v) = vendor_caps(&custom, id, &listing, true, now_ms()) else {
            panic!("a custom endpoint gets an all-unknown record");
        };
        for cap in CapName::ALL {
            assert_eq!(v.caps.get(cap), CapState::Unknown, "{id} {cap:?}");
        }
        assert_eq!(v.context_tokens, None);
        assert!(v.url.is_none());
        assert!(v.detail.contains("unverified"), "{}", v.detail);
        let c = derive(&CapInputs {
            id: format!("cloud:custom-my-proxy/{id}"),
            origin: ModelOrigin::Cloud,
            as_of_ms: now_ms(),
            vendor: Some(v),
            ..CapInputs::default()
        });
        assert!(CapName::ALL.iter().all(|cap| !c.usable.get(*cap)));
        assert!(CapName::ALL
            .iter()
            .all(|cap| c.caps.get(*cap) == CapState::Unknown));
    }
}

#[test]
fn a_row_is_documentation_sourced_with_its_url() {
    let now = now_ms();
    let Some(v) = vendor_caps(
        &ProviderId::Vendor(Vendor::Anthropic),
        "claude-opus-5-5",
        &[],
        true,
        now,
    ) else {
        panic!("claude-opus-5-5 has a row");
    };
    assert_eq!(v.source, CapSource::VendorTable);
    assert!(v.detail.contains("per the vendor's docs"), "{}", v.detail);
    assert!(v
        .url
        .as_deref()
        .is_some_and(|u| u.starts_with("https://platform.claude.com/docs/")));
    assert_eq!(v.caps.get(CapName::Text), CapState::Yes);
    assert_eq!(v.caps.get(CapName::Vision), CapState::Yes);
    assert_eq!(v.caps.get(CapName::Tools), CapState::Yes);
    assert_eq!(v.context_tokens, Some(1_000_000));

    // Merged into derive: the evidence carries the row's URL.
    let c = derive(&CapInputs {
        id: "cloud:anthropic/claude-opus-5-5".into(),
        origin: ModelOrigin::Cloud,
        as_of_ms: now,
        vendor: Some(v),
        ..CapInputs::default()
    });
    let ev = c.evidence_for("vision");
    assert!(!ev.is_empty());
    assert!(ev
        .iter()
        .all(|e| e.source == CapSource::VendorTable && e.url.is_some()));
    assert_eq!(c.context.trained_tokens, Some(1_000_000));
}

#[test]
fn a_documented_no_is_no_and_undocumented_is_unknown() {
    let now = now_ms();
    let caps = |v: Vendor, id: &str| {
        vendor_caps(&ProviderId::Vendor(v), id, &[], true, now)
            .map(|c| c.caps)
            .unwrap_or_else(|| panic!("{id} has a row"))
    };
    // DeepSeek documents image input as not supported on V4 Pro, supported on Flash.
    assert_eq!(
        caps(Vendor::DeepSeek, "deepseek-v4-pro").vision,
        CapState::No
    );
    assert_eq!(
        caps(Vendor::DeepSeek, "deepseek-flash").vision,
        CapState::Yes
    );
    // xAI documents the non-reasoning variant as not reasoning.
    assert_eq!(
        caps(Vendor::Xai, "grok-4.20-0309-non-reasoning").reasoning,
        CapState::No
    );
    // Gemini documents audio input.
    assert_eq!(
        caps(Vendor::Gemini, "gemini-3.8-flash").audio_in,
        CapState::Yes
    );
    // Meta documents no reasoning mode for Muse: unknown, never no.
    assert_eq!(
        caps(Vendor::Meta, "muse-wonder-1.0").reasoning,
        CapState::Unknown
    );
    // Every row says text yes: each is a chat model in a chat catalog.
    for r in rows() {
        assert_eq!(caps(r.vendor, r.model).text, CapState::Yes, "{}", r.model);
    }
}

#[test]
fn a_catalog_row_wins_over_the_listing_and_needs_the_key_to_be_usable() {
    let now = now_ms();
    let get = |connected| {
        vendor_caps(
            &ProviderId::Vendor(Vendor::Xai),
            "grok-4.7",
            &listed(&["grok-4.7"]),
            connected,
            now,
        )
        .unwrap_or_else(|| panic!("grok-4.7 has a row"))
    };
    let on = get(true);
    assert_eq!(on.source, CapSource::VendorTable);
    assert!(on.connected);
    let off = get(false);
    assert!(!off.connected);
    let c = derive(&CapInputs {
        id: "cloud:xai/grok-4.7".into(),
        origin: ModelOrigin::Cloud,
        as_of_ms: now,
        vendor: Some(off),
        ..CapInputs::default()
    });
    assert_eq!(c.caps.get(CapName::Tools), CapState::Yes);
    assert!(CapName::ALL.iter().all(|cap| !c.usable.get(*cap)));
}

#[test]
fn gateway_and_cognition_follow_the_listing_only() {
    let now = now_ms();
    let gw = vendor_caps(
        &ProviderId::Gateway,
        "citrate-chat",
        &listed(&["citrate-chat"]),
        true,
        now,
    )
    .unwrap_or_else(|| panic!("a listed gateway model gets a record"));
    assert_eq!(gw.source, CapSource::VendorList);
    assert_eq!(gw.caps.get(CapName::Text), CapState::Yes);
    assert_eq!(gw.caps.get(CapName::Tools), CapState::Unknown);
    assert!(vendor_caps(&ProviderId::Gateway, "citrate-chat", &[], true, now).is_none());
    // Cognition is a remote-agent delegate, not a chat model: no record.
    assert!(vendor_caps(
        &ProviderId::Cognition,
        "devin",
        &listed(&["devin"]),
        true,
        now
    )
    .is_none());
}

#[test]
fn days_from_civil_matches_known_dates() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    assert_eq!(days_from_civil(2026, 11, 28), 20_785);
    assert_eq!(
        days_from_civil(2024, 2, 29) + 1,
        days_from_civil(2024, 3, 1)
    );
}
