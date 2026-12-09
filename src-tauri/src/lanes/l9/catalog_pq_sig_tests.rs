//! L9-WP18 part 5: the catalog PQ check. Keys and signatures come from citrate-pqc's `sign`
//! feature (dev-dependency only) and from the frozen citrate-pqc golden.
use super::catalog_pq_sig::*;
use super::update_pq_sig::{FeedPq, PqCheck, ReleaseKeys, ALG};
use base64::Engine;
use citrate_pqc::sig::{ed25519_public_key, sign_dual, PqSigAlg, PqSigningKey};
use rand::rngs::OsRng;

const ED_SEED: [u8; 32] = [0x6b; 32];
const CATALOG: &[u8] = br#"{"sequence":3,"listings":[]}"#;

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

fn keys_and_signer() -> (ReleaseKeys, PqSigningKey) {
    let (pq, pk) = PqSigningKey::generate(PqSigAlg::MlDsa65, &mut OsRng).expect("keygen");
    (
        ReleaseKeys {
            ed25519: ed25519_public_key(&ED_SEED),
            ml_dsa_65: pk,
        },
        pq,
    )
}

fn entry(pq: &PqSigningKey, name: &str, bytes: &[u8]) -> FeedPq {
    let digest = catalog_sha512(bytes);
    let sig = sign_dual(&ED_SEED, pq, &signed_message(name, &digest), &mut OsRng).expect("sign");
    FeedPq {
        alg: ALG.into(),
        ed25519: b64(&sig.classical_ed25519),
        sig: b64(&sig.pq),
        sha512: hex::encode(digest),
    }
}

#[test]
fn both_required_once_pinned_and_minisign_alone_before() {
    let (keys, pq) = keys_and_signer();
    let d = catalog_sha512(CATALOG);
    let e = entry(&pq, "store", CATALOG);
    assert_eq!(
        check(Some(&keys), "store", Some(&e), &d),
        Ok(PqCheck::Verified)
    );
    assert_eq!(check(None, "store", None, &d), Ok(PqCheck::NotPinned));
    assert_eq!(
        check(Some(&keys), "store", None, &d),
        Err("pq signature missing".to_string())
    );
}

#[test]
fn a_store_signature_never_passes_as_the_component_catalog() {
    let (keys, pq) = keys_and_signer();
    let d = catalog_sha512(CATALOG);
    let e = entry(&pq, "store", CATALOG);
    assert!(check(Some(&keys), "components", Some(&e), &d).is_err());
    assert!(
        check(Some(&keys), "updates", Some(&e), &d).is_err(),
        "unknown catalog"
    );
}

#[test]
fn a_changed_catalog_or_a_bad_half_is_refused() {
    let (keys, pq) = keys_and_signer();
    let e = entry(&pq, "components", CATALOG);
    let other = catalog_sha512(br#"{"sequence":4,"listings":[]}"#);
    assert!(check(Some(&keys), "components", Some(&e), &other).is_err());
    let d = catalog_sha512(CATALOG);
    let mut bad = e.clone();
    bad.sig = b64(&[0u8; 3309]);
    assert!(check(Some(&keys), "components", Some(&bad), &d).is_err());
    let mut wrong_alg = e.clone();
    wrong_alg.alg = "slh-dsa-sha2-128s".into();
    assert!(check(Some(&keys), "components", Some(&wrong_alg), &d).is_err());
    let (other_keys, _) = keys_and_signer();
    assert!(check(Some(&other_keys), "components", Some(&e), &d).is_err());
}

#[test]
fn catalog_keys_must_differ_from_the_updater_keys() {
    let (update, _) = keys_and_signer();
    let (catalog, _) = keys_and_signer();
    assert!(!keys_are_separate(&update, &update.clone()));
    let mut same_ed = catalog.clone();
    same_ed.ed25519 = update.ed25519;
    let separate = ReleaseKeys {
        ed25519: ed25519_public_key(&[0x7c; 32]),
        ml_dsa_65: catalog.ml_dsa_65.clone(),
    };
    assert!(keys_are_separate(&update, &separate));
    assert!(
        !keys_are_separate(&update, &same_ed),
        "the shared test Ed25519 seed is refused"
    );
}

/// `fixtures/release-catalog-v1.json` is a byte copy of citrate-pqc `golden/release-catalog-v1.json`
/// (FIXED TEST keys, never release keys): signer and verifier agree byte for byte.
#[test]
fn the_citrate_pqc_catalog_golden_verifies_here() {
    let g: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/release-catalog-v1.json")).expect("golden");
    let s = |k: &str| g[k].as_str().expect(k).to_string();
    let unhex = |k: &str| hex::decode(s(k)).expect(k);
    assert_eq!(unhex("domain"), CATALOG_DOMAIN);
    let digest = catalog_sha512(&unhex("bytes"));
    assert_eq!(hex::encode(digest), s("sha512"));
    assert_eq!(signed_message(&s("catalog"), &digest), unhex("msg"));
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
        check(Some(&keys), &s("catalog"), Some(&feed), &digest),
        Ok(PqCheck::Verified)
    );
}
