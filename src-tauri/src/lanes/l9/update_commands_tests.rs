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

/// The soak key sitting (2026-12-10, `ceremony_kind` soak) pinned both roles. Source:
/// `release.core_pq_release_keys` of the sitting's outputs file (POST-import sha256
/// baeb62b99b77c92d78b72b88ea59296efe4f9664bd98d937ef21bcc4159c81af). Replaces the pre-ceremony
/// tripwire `no_release_keys_are_pinned_before_the_ceremony`: the shipped keys are exactly the
/// sitting's public halves (SHA-256 of each key's bytes), and the updater and catalog keys are
/// separate. Rotating any key fails this test on purpose.
#[test]
fn the_soak_sitting_release_keys_are_pinned() {
    use sha2::{Digest, Sha256};
    let d = |b: &[u8]| hex::encode(Sha256::digest(b));
    let updater = pinned_release_keys().expect("updater keys pinned");
    let catalog = super::catalog_pq_sig::pinned_catalog_keys().expect("catalog keys pinned");
    assert_eq!(
        d(&updater.ed25519),
        "b8e8e85f028c4379241699c87eef8505c649dfc7307addf7af275e5f7d02fd62"
    );
    assert_eq!(
        d(&updater.ml_dsa_65),
        "358c342ea88612f29adf2a98cd1e97cf65539290b045fbf150a76f0520438302"
    );
    assert_eq!(
        d(&catalog.ed25519),
        "81dda94d291771a07a070fd6b189de7b970a3d96c91cd3d657fa4a455d60c0a5"
    );
    assert_eq!(
        d(&catalog.ml_dsa_65),
        "a079bb088b442a86c87a291a873dd2aea26d1bb57e67b5bef2d160aedce997b9"
    );
    assert!(super::catalog_pq_sig::keys_are_separate(&updater, &catalog));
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

/// Replaces `before_the_ceremony_a_download_stages_as_not_pinned_whatever_the_feed_says`: with
/// the sitting's keys compiled in, there is no minisign-only path. A feed entry without its pq
/// half is refused for the update, and a catalog without its detached pq object is refused.
#[test]
fn with_the_pinned_keys_a_download_or_catalog_without_its_pq_half_is_refused() {
    let raw = json!({"version": "0.6.1", "platforms": {"darwin-aarch64": {"url": "https://x/a", "signature": "m"}}});
    let err = StagedUpdate::verify_for_url(
        pinned_release_keys().as_ref(),
        &raw,
        "0.6.1",
        "https://x/a",
        b"bytes".to_vec(),
    )
    .unwrap_err();
    assert_eq!(err, "pq signature missing");
    let catalog = super::catalog_pq_sig::pinned_catalog_keys();
    let err =
        super::catalog_pq_sig::check_detached(catalog.as_ref(), "store", b"{}", None).unwrap_err();
    assert_eq!(err, "pq signature missing");
}
