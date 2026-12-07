//! L9-WP18 part 2b: the pure parts of the Rust-owned update commands. The Tauri glue
//! (resource table, plugin download/install) is covered by the packaged updater acceptance.
use super::update_commands::*;
use super::update_gate::StagedUpdate;
use super::update_pq_sig::pinned_release_keys;
use serde_json::json;

#[test]
fn progress_events_match_the_plugins_own_shape() {
    let mut seen = Vec::new();
    {
        let mut p = Progress::new(|e| seen.push(serde_json::to_value(e).expect("json")));
        p.chunk(10, Some(30));
        p.chunk(20, Some(30));
    }
    assert_eq!(
        seen,
        vec![
            json!({"event": "Started", "data": {"contentLength": 30}}),
            json!({"event": "Progress", "data": {"chunkLength": 10}}),
            json!({"event": "Progress", "data": {"chunkLength": 20}}),
        ]
    );
    assert_eq!(
        serde_json::to_value(DownloadEvent::Finished).expect("json"),
        json!({"event": "Finished"})
    );
}

#[test]
fn the_handle_must_be_the_offered_version() {
    assert!(same_version("0.6.1", "0.6.1").is_ok());
    assert!(same_version("0.6.1", "0.6.2").is_err());
}

/// Tripwire: no release key is pinned before the owner's key ceremony (E3.2). Pinning is a
/// reviewed change that also replaces this test, after a both-halves feed entry verifies live
/// (SIGNING_AND_REROLL_RUNBOOK_0.6.0 section 7).
#[test]
fn no_release_keys_are_pinned_before_the_ceremony() {
    // Replaced by the pinning PR after the ceremony (with a test that the pinned set verifies the
    // ceremony's both-halves feed entry).
    assert!(pinned_release_keys().is_none());
}

/// Owner decision 2026-12-07: the shipped key file parses, and each role is all-or-nothing and
/// well-formed, so a pinned build can never silently fall back to minisign alone.
#[test]
fn the_shipped_key_file_is_well_formed() {
    let json = include_str!("pq_release_keys.json");
    for role in ["updater", "catalog"] {
        super::update_pq_sig::keys_from_json(json, role).expect(role);
    }
}

#[test]
fn a_pinned_key_file_enforces_both_halves_through_the_gate() {
    use citrate_pqc::sig::{ed25519_public_key, PqSigAlg, PqSigningKey};
    let (_, pq_pk) = PqSigningKey::generate(PqSigAlg::MlDsa65, &mut rand::rngs::OsRng).unwrap();
    let json = serde_json::json!({
        "format": "citrate-core pq release keys v1",
        "updater": { "ed25519": hex::encode(ed25519_public_key(&[3u8; 32])), "ml_dsa_65": hex::encode(&pq_pk) },
        "catalog": { "ed25519": "", "ml_dsa_65": "" },
    })
    .to_string();
    let keys = super::update_pq_sig::keys_from_json(&json, "updater")
        .unwrap()
        .expect("pinned");
    // Pinned: a feed with no pq object is refused (no minisign-only path).
    let raw = json!({"version": "0.6.1", "platforms": {"darwin-aarch64": {"url": "https://x/a", "signature": "m"}}});
    let err =
        StagedUpdate::verify_for_url(Some(&keys), &raw, "0.6.1", "https://x/a", b"bytes".to_vec())
            .unwrap_err();
    assert_eq!(err, "pq signature missing");
    // Half-pinned and malformed files are errors, never "unpinned".
    let half = json.replace(&hex::encode(&pq_pk), "");
    assert!(super::update_pq_sig::keys_from_json(&half, "updater").is_err());
    let short = json.replace(&hex::encode(&pq_pk), "abcd");
    assert!(super::update_pq_sig::keys_from_json(&short, "updater").is_err());
}

#[test]
fn before_the_ceremony_a_download_stages_as_not_pinned_whatever_the_feed_says() {
    let raw = json!({"version": "0.6.1", "platforms": {}});
    let g = StagedUpdate::verify_for_url(
        pinned_release_keys().as_ref(),
        &raw,
        "0.6.1",
        "https://x/a",
        b"bytes".to_vec(),
    )
    .expect("not pinned");
    assert_eq!(
        view(&g),
        StagedView {
            version: "0.6.1".into(),
            pq: "notPinned"
        }
    );
    assert_eq!(g.bytes(), b"bytes");
}
