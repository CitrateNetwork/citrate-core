//! L9-WP18 part 1: the update's PQ signature check. Keys and signatures are made here with
//! citrate-pqc's `sign` feature (dev-dependency only; the app never signs).
use super::update_pq_sig::*;
use base64::Engine;
use citrate_pqc::sig::{ed25519_public_key, sign_dual, PqSigAlg, PqSigningKey};
use rand::rngs::OsRng;

const V: &str = "0.6.0";
const T: &str = "darwin-aarch64";
const ED_SEED: [u8; 32] = [0x5a; 32];

struct Release {
    keys: ReleaseKeys,
    pq: PqSigningKey,
}

fn release() -> Release {
    let (pq, pk) = PqSigningKey::generate(PqSigAlg::MlDsa65, &mut OsRng).expect("keygen");
    Release {
        keys: ReleaseKeys {
            ed25519: ed25519_public_key(&ED_SEED),
            ml_dsa_65: pk,
        },
        pq,
    }
}

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

/// The feed entry the release script would write for `artifact` at (version, target).
fn entry(r: &Release, version: &str, target: &str, artifact: &[u8]) -> FeedPq {
    let digest = artifact_sha512(artifact);
    let sig = sign_dual(
        &ED_SEED,
        &r.pq,
        &signed_message(version, target, &digest),
        &mut OsRng,
    )
    .expect("sign");
    FeedPq {
        alg: ALG.into(),
        ed25519: b64(&sig.classical_ed25519),
        sig: b64(&sig.pq),
        sha512: hex::encode(digest),
    }
}

const ART: &[u8] = b"Citrate Core 0.6.0 app bundle bytes";

#[test]
fn require_both_after_pin() {
    let r = release();
    let e = entry(&r, V, T, ART);
    assert_eq!(
        check(Some(&r.keys), V, T, Some(&e), &artifact_sha512(ART)),
        Ok(PqCheck::Verified)
    );
}

#[test]
fn classical_only_before_pin() {
    // 0.5.9 has no PQ key: minisign alone decides, whatever the feed carries (or not).
    let r = release();
    let e = entry(&r, V, T, ART);
    let d = artifact_sha512(ART);
    assert_eq!(check(None, V, T, Some(&e), &d), Ok(PqCheck::NotPinned));
    assert_eq!(check(None, V, T, None, &d), Ok(PqCheck::NotPinned));
}

#[test]
fn missing_pq_refused() {
    let r = release();
    assert_eq!(
        check(Some(&r.keys), V, T, None, &artifact_sha512(ART)),
        Err("pq signature missing".to_string())
    );
}

#[test]
fn bad_pq_refused() {
    let r = release();
    let d = artifact_sha512(ART);
    let good = entry(&r, V, T, ART);
    // A changed byte in the ML-DSA half.
    let mut pq = base64::engine::general_purpose::STANDARD
        .decode(&good.sig)
        .expect("b64");
    pq[100] ^= 1;
    let e = FeedPq {
        sig: b64(&pq),
        ..good.clone()
    };
    assert!(check(Some(&r.keys), V, T, Some(&e), &d).is_err(), "pq half");
    // A changed byte in the Ed25519 half.
    let mut ed = base64::engine::general_purpose::STANDARD
        .decode(&good.ed25519)
        .expect("b64");
    ed[0] ^= 1;
    let e = FeedPq {
        ed25519: b64(&ed),
        ..good.clone()
    };
    assert!(check(Some(&r.keys), V, T, Some(&e), &d).is_err(), "ed half");
    // An empty PQ half (a classical-only signer).
    let e = FeedPq {
        sig: String::new(),
        ..good.clone()
    };
    assert!(
        check(Some(&r.keys), V, T, Some(&e), &d).is_err(),
        "empty pq"
    );
    // Signed by another ML-DSA key.
    let other = release();
    let e = entry(&other, V, T, ART);
    assert!(
        check(Some(&r.keys), V, T, Some(&e), &d).is_err(),
        "other key"
    );
    // Another algorithm label, and malformed fields.
    for e in [
        FeedPq {
            alg: "slh-dsa-sha2-128s".into(),
            ..good.clone()
        },
        FeedPq {
            sig: "not base64!".into(),
            ..good.clone()
        },
        FeedPq {
            ed25519: b64(&[0u8; 63]),
            ..good.clone()
        },
        FeedPq {
            sig: "A".repeat(9000),
            ..good.clone()
        },
    ] {
        assert!(check(Some(&r.keys), V, T, Some(&e), &d).is_err(), "{e:?}");
    }
}

#[test]
fn digest_mismatch_refused() {
    let r = release();
    let e = entry(&r, V, T, ART);
    // The download is not the signed artifact.
    let other = artifact_sha512(b"a different artifact");
    assert_eq!(
        check(Some(&r.keys), V, T, Some(&e), &other),
        Err("the downloaded artifact does not match the signed digest".to_string())
    );
    let e = FeedPq {
        sha512: "zz".into(),
        ..e
    };
    assert!(check(Some(&r.keys), V, T, Some(&e), &artifact_sha512(ART)).is_err());
}

#[test]
fn a_signature_is_bound_to_its_version_and_target() {
    let r = release();
    let d = artifact_sha512(ART);
    let e = entry(&r, V, T, ART);
    assert!(
        check(Some(&r.keys), "0.5.9", T, Some(&e), &d).is_err(),
        "replayed onto another version"
    );
    assert!(
        check(Some(&r.keys), V, "windows-x86_64", Some(&e), &d).is_err(),
        "onto another target"
    );
    // The length prefixes keep ("0.6.0", "x") and ("0.6.0x", "") apart.
    assert_ne!(
        signed_message("0.6.0", "x", &d),
        signed_message("0.6.0x", "", &d)
    );
}

#[test]
fn the_feed_object_refuses_unknown_fields() {
    let r: Result<FeedPq, _> = serde_json::from_str(
        r#"{"alg":"ml-dsa-65","ed25519":"","sig":"","sha512":"","policy":"either"}"#,
    );
    assert!(r.is_err());
}

/// L9-WP18 part 3c: the release signer (citrate-pqc `release::sign_update`, the `release-sign`
/// tool) and this verifier agree byte for byte. `fixtures/release-update-v1.json` is a copy of
/// citrate-pqc `golden/release-update-v1.json` (FIXED TEST keys, never release keys; same
/// SHA-256), so a change to either side's message format fails here.
#[test]
fn the_citrate_pqc_release_golden_verifies_here() {
    let g: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/release-update-v1.json")).expect("golden");
    let s = |k: &str| g[k].as_str().expect(k).to_string();
    let unhex = |k: &str| hex::decode(s(k)).expect(k);
    assert_eq!(
        unhex("domain"),
        DOMAIN,
        "same domain as citrate-pqc release::UPDATE_DOMAIN"
    );
    assert_eq!(s("alg"), ALG);
    let artifact = unhex("artifact");
    let digest = artifact_sha512(&artifact);
    assert_eq!(hex::encode(digest), s("sha512"));
    let (version, target) = (s("version"), s("target"));
    assert_eq!(
        signed_message(&version, &target, &digest),
        unhex("msg"),
        "the signed message is byte-identical to the signer's"
    );
    let keys = ReleaseKeys {
        ed25519: unhex("ed25519_pk").try_into().expect("32 bytes"),
        ml_dsa_65: unhex("ml_dsa_65_pk"),
    };
    let feed = FeedPq {
        alg: s("alg"),
        ed25519: b64(&unhex("classical_ed25519")),
        sig: b64(&unhex("pq")),
        sha512: s("sha512"),
    };
    assert_eq!(
        check(Some(&keys), &version, &target, Some(&feed), &digest),
        Ok(PqCheck::Verified)
    );
    // The same golden entry on another platform or version is refused.
    assert!(check(
        Some(&keys),
        &version,
        "windows-x86_64",
        Some(&feed),
        &digest
    )
    .is_err());
    assert!(check(Some(&keys), "0.6.1", &target, Some(&feed), &digest).is_err());
}
