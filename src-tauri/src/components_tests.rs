// HUP-S5.5 core wiring: status is honest about the empty key slot, and update / rollback refuse
// before touching the network or the disk while the key is not configured.
use super::*;

fn tmp(tag: &str) -> std::path::PathBuf {
    let n: u64 = rand::random();
    std::env::temp_dir().join(format!("citrate-core-components-{tag}-{n:016x}"))
}

#[test]
fn status_reports_the_empty_key_slot_and_changes_nothing_on_disk() {
    let root = tmp("status");
    let st = components_status_sync(&root, 1_790_000_000).expect("status");
    assert!(!st.key_configured);
    assert!(st.key_fingerprint.is_none());
    assert!(st.key_note.contains("not configured"), "{}", st.key_note);
    assert_eq!(st.freshness, "never_checked");
    assert!(!st.browser_may_open_web);
    assert!(st.installed.is_empty());
    assert!(st.sla.pending_owner_signoff);
    assert!(!root.exists(), "reading status must not create the store");
}

#[test]
fn status_lists_the_toolchain_bundle_with_honest_per_platform_states() {
    let st = components_status_sync(&tmp("bundle"), 1_790_000_000).expect("status");
    let names: Vec<&str> = st.bundle.iter().map(|t| t.name.as_str()).collect();
    for want in [
        "solc", "foundry", "slither", "aderyn", "medusa", "node", "python",
    ] {
        assert!(names.contains(&want), "{want} missing: {names:?}");
    }
    let slither = st
        .bundle
        .iter()
        .find(|t| t.name == "slither")
        .expect("slither");
    assert!(
        slither.measured_platforms.is_empty(),
        "slither is not built yet"
    );
    let foundry = st
        .bundle
        .iter()
        .find(|t| t.name == "foundry")
        .expect("foundry");
    assert_eq!(foundry.measured_platforms, vec!["macos-arm64".to_string()]);
    assert_eq!(st.libraries.len(), 3);
}

#[test]
fn update_refuses_without_the_key_and_creates_nothing() {
    let root = tmp("update");
    let err = components_update_sync(&root, "foundry", 1_790_000_000).unwrap_err();
    assert!(err.contains("not configured"), "{err}");
    assert!(!root.exists(), "no store, no staging, no download");
}

#[test]
fn update_refuses_an_invalid_component_name_first() {
    let err = components_update_sync(&tmp("name"), "../foundry", 1_790_000_000).unwrap_err();
    assert!(err.contains("component name"), "{err}");
}

#[test]
fn rollback_with_nothing_installed_is_an_honest_error() {
    let root = tmp("rollback");
    let err = components_rollback_sync(&root, "foundry").unwrap_err();
    assert!(err.contains("no previous version"), "{err}");
    assert!(!root.exists());
}

#[test]
fn the_manifest_urls_are_https_and_separate_from_the_app_updater() {
    assert!(COMPONENT_MANIFEST_URL.starts_with("https://"));
    assert!(COMPONENT_MANIFEST_SIG_URL.starts_with(COMPONENT_MANIFEST_URL));
    assert!(
        !COMPONENT_MANIFEST_URL.contains("/updater/"),
        "component manifests live apart from the app updater feed"
    );
}

#[test]
fn store_writes_are_serialized_and_a_second_one_is_refused_while_one_runs() {
    // An update runs `recover()` (which clears staging) and rewrites state.json; a second
    // update or a rollback running at the same time would delete the first one's staging tree
    // or lose its state write. Only one store writer at a time.
    let first = with_store_lock(|| {
        let second = with_store_lock(|| Ok("ran".to_string()));
        assert!(second.unwrap_err().contains("already running"));
        Ok("first".to_string())
    });
    assert_eq!(first.as_deref(), Ok("first"));
    assert_eq!(
        with_store_lock(|| Ok("again".to_string())).as_deref(),
        Ok("again")
    );
}

// HUP-S5.1: the managed Chromium is found only when the signed `chromium` component is installed
// and its executable for this platform exists; otherwise "not installed" (None).
#[test]
fn the_managed_chromium_is_found_only_when_installed() {
    use citrate_components::install::{InstalledComponent, InstalledVersion, StoreState};
    let root = tmp("chromium");
    assert_eq!(managed_chromium(&root), None, "no store");
    assert!(!root.exists(), "looking must not create the store");
    let Some(platform) = Platform::current() else {
        return;
    };
    std::fs::create_dir_all(&root).expect("root");
    let mut st = StoreState::default();
    let write = |st: &StoreState| {
        std::fs::write(
            root.join("state.json"),
            serde_json::to_vec_pretty(st).expect("json"),
        )
        .expect("state")
    };
    write(&st);
    assert_eq!(managed_chromium(&root), None, "nothing installed");
    st.components.insert(
        CHROMIUM_COMPONENT.to_string(),
        InstalledComponent {
            current: InstalledVersion {
                version: "154.0.8037.92".into(),
                sha256: "ab".repeat(32),
                dir: "154.0.8037.92-ab".into(),
                platform,
                installed_at: 1_790_000_000,
                manifest_sequence: 1,
            },
            previous: None,
        },
    );
    write(&st);
    assert_eq!(
        managed_chromium(&root),
        None,
        "recorded but the executable is missing"
    );
    let bundle = Bundle::parse(BUNDLE_JSON).expect("bundle");
    let tool = bundle
        .tools
        .iter()
        .find(|t| t.name == CHROMIUM_COMPONENT)
        .expect("chromium is in the bundle");
    let ep = tool
        .artifacts
        .get(platform.as_str())
        .and_then(|a| a.entrypoints.clone())
        .unwrap_or_else(|| tool.entrypoints.clone());
    let exe = root
        .join(CHROMIUM_COMPONENT)
        .join("154.0.8037.92-ab")
        .join(&ep[0]);
    std::fs::create_dir_all(exe.parent().expect("parent")).expect("dirs");
    std::fs::write(&exe, b"#!/bin/sh\n").expect("exe");
    assert_eq!(managed_chromium(&root), Some(exe));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_bundle_lists_the_browser_and_search_components_honestly() {
    let st = components_status_sync(&tmp("web"), 1_790_000_000).expect("status");
    let chromium = st
        .bundle
        .iter()
        .find(|t| t.name == "chromium")
        .expect("chromium");
    assert_eq!(chromium.version, "154.0.8037.92");
    assert_eq!(chromium.measured_platforms, vec!["macos-arm64".to_string()]);
    let searxng = st
        .bundle
        .iter()
        .find(|t| t.name == "searxng")
        .expect("searxng");
    assert_eq!(searxng.license, "AGPL-3.0-or-later");
    assert!(
        searxng.measured_platforms.is_empty(),
        "assembled on the member's computer from upstream parts (0.6.4), never a Citrate artifact"
    );
}

// HUP-S5.5: the open-web rule follows the installed managed Chromium and the last verified
// manifest: never checked or expired keeps it off the open web, fresh or stale lets it open.
#[test]
fn the_managed_browser_carries_the_open_web_rule_of_the_last_manifest() {
    use citrate_components::install::{InstalledComponent, InstalledVersion, StoreState};
    use citrate_components::manifest::SeenManifest;
    let root = tmp("open-web");
    let now = 1_790_000_000u64;
    assert_eq!(
        managed_browser(&root, now),
        None,
        "no store: no managed browser"
    );
    let Some(platform) = Platform::current() else {
        return;
    };
    std::fs::create_dir_all(&root).expect("root");
    let bundle = Bundle::parse(BUNDLE_JSON).expect("bundle");
    let tool = bundle
        .tools
        .iter()
        .find(|t| t.name == CHROMIUM_COMPONENT)
        .expect("chromium is in the bundle");
    let ep = tool
        .artifacts
        .get(platform.as_str())
        .and_then(|a| a.entrypoints.clone())
        .unwrap_or_else(|| tool.entrypoints.clone());
    let exe = root.join(CHROMIUM_COMPONENT).join("154-ab").join(&ep[0]);
    std::fs::create_dir_all(exe.parent().expect("parent")).expect("dirs");
    std::fs::write(&exe, b"#!/bin/sh\n").expect("exe");
    let mut st = StoreState::default();
    st.components.insert(
        CHROMIUM_COMPONENT.to_string(),
        InstalledComponent {
            current: InstalledVersion {
                version: "154.0.8037.92".into(),
                sha256: "ab".repeat(32),
                dir: "154-ab".into(),
                platform,
                installed_at: now - 100,
                manifest_sequence: 1,
            },
            previous: None,
        },
    );
    let write = |st: &StoreState| {
        std::fs::write(
            root.join("state.json"),
            serde_json::to_vec_pretty(st).expect("json"),
        )
        .expect("state")
    };
    let seen = |verified_at: u64, expires_at: u64| SeenManifest {
        sequence: 1,
        digest_hex: "cd".repeat(32),
        verified_at,
        expires_at,
    };
    write(&st);
    let m = managed_browser(&root, now).expect("installed");
    assert_eq!(m.exe, exe);
    assert!(!m.may_open_web, "never checked: off the open web");
    st.last_manifest = Some(seen(now - 60, now + 86_400));
    write(&st);
    assert!(
        managed_browser(&root, now).expect("installed").may_open_web,
        "fresh"
    );
    st.last_manifest = Some(seen(now - 5 * 86_400, now + 86_400));
    write(&st);
    assert!(
        managed_browser(&root, now).expect("installed").may_open_web,
        "stale is a warning"
    );
    st.last_manifest = Some(seen(now - 20 * 86_400, now - 1));
    write(&st);
    assert!(
        !managed_browser(&root, now).expect("installed").may_open_web,
        "expired: off the open web"
    );
    let _ = std::fs::remove_dir_all(&root);
}

// ---- L9-WP18 (owner decision 2026-12-07): once catalog keys are pinned, the component manifest
// (the Component catalog) needs both halves (Ed25519 + ML-DSA-65, `release-sign catalog --name
// components`) as well as its minisign signature. Red first: no PQ check existed.

fn components_pq_fixture() -> (
    crate::lanes::l9::update_pq_sig::ReleaseKeys,
    [u8; 32],
    citrate_pqc::sig::PqSigningKey,
) {
    use citrate_pqc::sig::{ed25519_public_key, PqSigAlg, PqSigningKey};
    let mut ed = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut ed);
    let (pq, pk) =
        PqSigningKey::generate(PqSigAlg::MlDsa65, &mut rand::rngs::OsRng).expect("keygen");
    (
        crate::lanes::l9::update_pq_sig::ReleaseKeys {
            ed25519: ed25519_public_key(&ed),
            ml_dsa_65: pk,
        },
        ed,
        pq,
    )
}

fn components_pq_object(
    ed: &[u8; 32],
    pq: &citrate_pqc::sig::PqSigningKey,
    name: &str,
    bytes: &[u8],
) -> Vec<u8> {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD;
    let digest = crate::lanes::l9::catalog_pq_sig::catalog_sha512(bytes);
    let msg = crate::lanes::l9::catalog_pq_sig::signed_message(name, &digest);
    let sig = citrate_pqc::sig::sign_dual(ed, pq, &msg, &mut rand::rngs::OsRng).expect("sign");
    serde_json::json!({"alg": "ml-dsa-65", "ed25519": b64.encode(sig.classical_ed25519), "sig": b64.encode(&sig.pq), "sha512": hex::encode(digest)})
        .to_string()
        .into_bytes()
}

#[test]
fn pinned_keys_require_the_manifest_pq_half() {
    let (keys, ed, pq) = components_pq_fixture();
    let manifest = br#"{"schema":1}"#;
    // Missing: refused, never minisign alone.
    assert!(manifest_pq_check(Some(&keys), manifest, || Err("HTTP 404".into())).is_err());
    // Good: both halves over these bytes.
    let good = components_pq_object(&ed, &pq, "components", manifest);
    manifest_pq_check(Some(&keys), manifest, || Ok(good.clone())).expect("both halves");
    // Made for other bytes, or for the Store catalog name: refused.
    let other = components_pq_object(&ed, &pq, "components", b"another manifest");
    assert!(manifest_pq_check(Some(&keys), manifest, || Ok(other)).is_err());
    let store = components_pq_object(&ed, &pq, "store", manifest);
    assert!(manifest_pq_check(Some(&keys), manifest, || Ok(store)).is_err());
}

#[test]
fn before_keys_are_pinned_no_pq_object_is_fetched() {
    let mut fetched = false;
    manifest_pq_check(None, b"{}", || {
        fetched = true;
        Ok(Vec::new())
    })
    .expect("not pinned");
    assert!(!fetched);
}

// L0 seam for L2-WP19 (#1282): components_status carries the toolchain install offer, devnet
// (solc + foundry) and gate (the six gate tools), from citrate_components::offer::install_offer
// over the same bundle, platform and key state the status reports. With the key slot empty both
// are Unavailable and say why; the status never invents an offer.
#[test]
fn status_carries_the_devnet_and_gate_install_offers_from_the_components_crate() {
    use citrate_components::offer::{install_offer, InstallOffer, DEVNET_TOOLS, GATE_TOOLS};
    let st = components_status_sync(&tmp("offer"), 1_790_000_000).expect("status");
    let bundle = Bundle::parse(BUNDLE_JSON).expect("bundle");
    let platform = Platform::current();
    assert_eq!(st.toolchain_offer.devnet, install_offer(&bundle, platform, st.key_configured, DEVNET_TOOLS));
    assert_eq!(st.toolchain_offer.gate, install_offer(&bundle, platform, st.key_configured, GATE_TOOLS));
    assert!(!st.key_configured);
    match &st.toolchain_offer.devnet {
        InstallOffer::Unavailable { reasons } => assert!(reasons.iter().any(|r| r.contains("component key")), "{reasons:?}"),
        other => panic!("no offer may be made while the key slot is empty: {other:?}"),
    }
    let v = serde_json::to_value(&st).expect("json");
    assert_eq!(v["toolchainOffer"]["devnet"]["state"], "unavailable");
    assert_eq!(v["toolchainOffer"]["gate"]["state"], "unavailable");
}
