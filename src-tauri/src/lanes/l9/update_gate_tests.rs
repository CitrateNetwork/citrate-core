//! L9-WP18 part 2a: the update gate over a feed response, using the frozen citrate-pqc release
//! golden (FIXED TEST keys) so the signer, the feed object and the gate agree byte for byte.
use super::update_gate::*;
use super::update_pq_sig::{PqCheck, ReleaseKeys};
use base64::Engine;
use serde_json::{json, Value};

struct Golden {
    keys: ReleaseKeys,
    version: String,
    target: String,
    artifact: Vec<u8>,
    pq: Value,
}

fn golden() -> Golden {
    let g: Value =
        serde_json::from_str(include_str!("fixtures/release-update-v1.json")).expect("golden");
    let s = |k: &str| g[k].as_str().expect(k).to_string();
    let unhex = |k: &str| hex::decode(s(k)).expect(k);
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    Golden {
        keys: ReleaseKeys {
            ed25519: unhex("ed25519_pk").try_into().expect("32 bytes"),
            ml_dsa_65: unhex("ml_dsa_65_pk"),
        },
        version: s("version"),
        target: s("target"),
        artifact: unhex("artifact"),
        pq: json!({
            "alg": s("alg"),
            "ed25519": b64(&unhex("classical_ed25519")),
            "sig": b64(&unhex("pq")),
            "sha512": s("sha512"),
        }),
    }
}

/// A tauri latest.json response with `pq` on `pq_target` (and a plain entry on `target`).
fn feed(version: &str, target: &str, pq_target: &str, pq: Option<Value>) -> Value {
    let mut platforms = serde_json::Map::new();
    platforms.insert(
        target.into(),
        json!({"signature": "minisign", "url": "https://x/a"}),
    );
    if let Some(pq) = pq {
        platforms
            .entry(pq_target.to_string())
            .or_insert_with(|| json!({"signature": "minisign", "url": "https://x/b"}))["pq"] = pq;
    }
    json!({ "version": version, "platforms": platforms })
}

#[test]
fn the_golden_feed_entry_passes_and_the_staged_bytes_are_the_downloaded_bytes() {
    let g = golden();
    let raw = feed(&g.version, &g.target, &g.target, Some(g.pq.clone()));
    let staged = StagedUpdate::verify(
        Some(&g.keys),
        &raw,
        &g.version,
        &g.target,
        g.artifact.clone(),
    )
    .expect("verified");
    assert_eq!(staged.outcome(), PqCheck::Verified);
    assert_eq!(staged.bytes(), g.artifact.as_slice());
    assert_eq!(
        (staged.version(), staged.target()),
        (g.version.as_str(), g.target.as_str())
    );
}

#[test]
fn before_keys_are_pinned_the_gate_is_todays_behaviour() {
    // Nothing about pq is read: no entry, a malformed one, or another version all pass as
    // NotPinned (minisign alone decides, as today).
    let g = golden();
    for raw in [
        feed(&g.version, &g.target, &g.target, None),
        feed(&g.version, &g.target, &g.target, Some(json!({"alg": 1}))),
        feed("9.9.9", &g.target, &g.target, Some(g.pq.clone())),
    ] {
        let s = StagedUpdate::verify(None, &raw, &g.version, &g.target, b"x".to_vec()).unwrap();
        assert_eq!(s.outcome(), PqCheck::NotPinned);
    }
}

#[test]
fn once_pinned_the_gate_refuses() {
    let g = golden();
    let k = Some(&g.keys);
    let v = g.version.as_str();
    let t = g.target.as_str();
    // Bytes other than the signed ones (a second download that differs).
    let raw = feed(v, t, t, Some(g.pq.clone()));
    assert!(StagedUpdate::verify(k, &raw, v, t, b"other bytes".to_vec()).is_err());
    // No pq object on this target (it sits on another platform's entry).
    let raw = feed(v, t, "windows-x86_64", Some(g.pq.clone()));
    assert_eq!(
        StagedUpdate::verify(k, &raw, v, t, g.artifact.clone()).unwrap_err(),
        "pq signature missing"
    );
    // A malformed pq object, an unknown field, or a feed for another version.
    let mut extra = g.pq.clone();
    extra["note"] = json!("x");
    for raw in [
        feed(v, t, t, Some(json!({"alg": 1}))),
        feed(v, t, t, Some(extra)),
        feed("0.6.1", t, t, Some(g.pq.clone())),
    ] {
        assert!(StagedUpdate::verify(k, &raw, v, t, g.artifact.clone()).is_err());
    }
    // A feed with no entry for this target at all.
    let raw = json!({"version": v, "platforms": {}});
    assert!(StagedUpdate::verify(k, &raw, v, t, g.artifact.clone()).is_err());
}

#[test]
fn feed_pq_reads_only_the_named_target() {
    let g = golden();
    let raw = feed(&g.version, &g.target, &g.target, Some(g.pq.clone()));
    assert!(feed_pq(&raw, &g.target).unwrap().is_some());
    assert!(feed_pq(&raw, "linux-x86_64").is_err(), "no such entry");
    let plain = feed(&g.version, &g.target, &g.target, None);
    assert!(feed_pq(&plain, &g.target).unwrap().is_none());
}

/// L9-WP18 part 2b (red first): tauri-plugin-updater's `Update::target` is the OS name ("darwin",
/// "linux", "windows"), not the feed key it picked (`darwin-aarch64-app` or `darwin-aarch64`).
/// So the gate finds the feed entry by the download URL the plugin chose, and every entry that
/// names that artifact must carry a PQ half that verifies for its own key.
#[test]
fn the_gate_finds_the_feed_entry_by_the_download_url() {
    let g = golden();
    let k = Some(&g.keys);
    let v = g.version.as_str();
    let raw = feed(v, &g.target, &g.target, Some(g.pq.clone()));
    let url = raw["platforms"][g.target.as_str()]["url"]
        .as_str()
        .expect("url")
        .to_string();
    assert_eq!(
        platform_keys_for_url(&raw, &url).unwrap(),
        vec![g.target.clone()]
    );
    let s = StagedUpdate::verify_for_url(k, &raw, v, &url, g.artifact.clone()).expect("verified");
    assert_eq!(s.outcome(), PqCheck::Verified);
    assert_eq!(s.target(), g.target.as_str());

    // The OS name the plugin reports is not a feed key: looking it up directly fails.
    assert!(StagedUpdate::verify(k, &raw, v, "darwin", g.artifact.clone()).is_err());

    // A URL no entry names is refused once pinned, and ignored before.
    assert!(
        StagedUpdate::verify_for_url(k, &raw, v, "https://x/none", g.artifact.clone()).is_err()
    );
    let before = StagedUpdate::verify_for_url(None, &raw, v, "https://x/none", b"x".to_vec())
        .expect("not pinned");
    assert_eq!(before.outcome(), PqCheck::NotPinned);

    // Two keys name the same artifact (`<os>-<arch>-app` and `<os>-<arch>`): both must verify.
    let mut two = raw.clone();
    two["platforms"]["darwin-aarch64-app"] = json!({"signature": "minisign", "url": url});
    assert_eq!(platform_keys_for_url(&two, &url).unwrap().len(), 2);
    assert_eq!(
        StagedUpdate::verify_for_url(k, &two, v, &url, g.artifact.clone()).unwrap_err(),
        "pq signature missing"
    );
}
