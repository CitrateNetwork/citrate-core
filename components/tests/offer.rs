//! L2-WP19: the "Install the contract toolchain" offer (lanes/L2_HIC_SANDBOX_DEPLOY.md WP19 RED
//! list: `install_offer_shows_size_and_source`, `guidance_is_fallback_only_when_unavailable`).
//! The offer is made only when every tool it needs is measured for this platform and the
//! component key is set; otherwise it says why, and the app shows its install guidance.

use citrate_components::bundle::Bundle;
use citrate_components::offer::{install_offer, InstallOffer, DEVNET_TOOLS, GATE_TOOLS, SOURCE};
use citrate_components::platform::Platform;

const BUNDLE: &str = include_str!("../toolchain-bundle.json");

fn bundle() -> Bundle {
    Bundle::parse(BUNDLE).unwrap()
}

fn reasons(o: &InstallOffer) -> Vec<String> {
    match o {
        InstallOffer::Unavailable { reasons } => reasons.clone(),
        InstallOffer::Offer { .. } => panic!("expected no offer, got {o:?}"),
    }
}

#[test]
fn install_offer_shows_size_and_source() {
    let o = install_offer(&bundle(), Some(Platform::MacosArm64), true, DEVNET_TOOLS);
    let InstallOffer::Offer {
        items,
        total_bytes,
        source,
    } = o
    else {
        panic!("macos-arm64 has solc and foundry measured: {o:?}");
    };
    let names: Vec<(&str, &str)> = items
        .iter()
        .map(|i| (i.name.as_str(), i.version.as_str()))
        .collect();
    assert_eq!(names, vec![("solc", "0.8.36"), ("foundry", "1.5.1")]);
    // The sizes are the measured ones from the bundle, summed.
    assert_eq!(items[0].size_bytes, 34_001_520);
    assert_eq!(total_bytes, 34_001_520 + 71_587_260);
    assert_eq!(source, SOURCE);
    assert!(source.contains("signed"), "{source}");
}

#[test]
fn guidance_is_fallback_only_when_unavailable() {
    let b = bundle();
    // Before the component key ceremony nothing is offered, whatever is measured.
    let r = reasons(&install_offer(
        &b,
        Some(Platform::MacosArm64),
        false,
        DEVNET_TOOLS,
    ));
    assert!(r.iter().any(|x| x.contains("component key")), "{r:?}");
    // A platform where a needed tool is not measured yet: each such tool is named with its state.
    let r = reasons(&install_offer(
        &b,
        Some(Platform::LinuxX64),
        true,
        DEVNET_TOOLS,
    ));
    assert!(
        r.iter()
            .any(|x| x.contains("solc") && x.contains("to_be_measured")),
        "{r:?}"
    );
    assert!(r.iter().any(|x| x.contains("foundry")), "{r:?}");
    // The gate needs slither, which Citrate has not packed yet: no partial offer.
    let r = reasons(&install_offer(
        &b,
        Some(Platform::MacosArm64),
        true,
        GATE_TOOLS,
    ));
    assert!(
        r.iter()
            .any(|x| x.contains("slither") && x.contains("to_be_built")),
        "{r:?}"
    );
    // No platform (an OS the store has no builds for).
    let r = reasons(&install_offer(&b, None, true, DEVNET_TOOLS));
    assert!(r.iter().any(|x| x.contains("platform")), "{r:?}");
    // A name the bundle does not carry is never offered.
    let r = reasons(&install_offer(
        &b,
        Some(Platform::MacosArm64),
        true,
        &["anvil-x"],
    ));
    assert!(r.iter().any(|x| x.contains("anvil-x")), "{r:?}");
}

#[test]
fn the_offer_serializes_with_a_state_tag_for_the_app() {
    let o = install_offer(&bundle(), Some(Platform::MacosArm64), true, DEVNET_TOOLS);
    let v = serde_json::to_value(&o).unwrap();
    assert_eq!(v["state"], "offer");
    assert_eq!(v["items"][1]["sizeBytes"], 71_587_260);
    assert!(v["totalBytes"].is_u64());
    let u = install_offer(&bundle(), None, false, DEVNET_TOOLS);
    assert_eq!(serde_json::to_value(&u).unwrap()["state"], "unavailable");
}

#[test]
fn the_sets_name_only_bundle_tools() {
    let b = bundle();
    for name in DEVNET_TOOLS.iter().chain(GATE_TOOLS) {
        assert!(b.tools.iter().any(|t| t.name == *name), "{name}");
    }
    // Foundry carries anvil, the devnet.
    let foundry = b.tools.iter().find(|t| t.name == "foundry").unwrap();
    assert!(foundry.entrypoints.iter().any(|e| e == "anvil"));
}
