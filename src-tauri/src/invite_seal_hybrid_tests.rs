//! L9-WP14 part 4a: hybrid (X-Wing = ML-KEM-768 + X25519) invite keys, next to the legacy
//! secp256k1 ECIES path. Written red first: none of these names exist in the ECIES-only module.
use super::*;

const CLAIM: &[u8] = br#"{"group":"g1","token":"abc","address":"0xAA"}"#;

#[test]
fn hybrid_seal_open_roundtrip() {
    let k = new_hybrid_invite_keypair();
    let sealed = seal_to_hybrid(&k.xwing_pub, &k.xwing_digest_hex, CLAIM).expect("seal");
    assert_eq!(&sealed[..4], b"CPE1", "a CPE-1 object (X-Wing)");
    assert_eq!(&sealed[8..16], b"CITRINV\0", "the invite domain");
    assert_eq!(open_with(&k.priv_key, &sealed).expect("open"), CLAIM);
}

#[test]
fn a_hybrid_key_still_opens_a_legacy_ecies_seal() {
    // A requester on 0.5.x seals to the link's secp256k1 key; the 0.6.0 inviter still opens it.
    let k = new_hybrid_invite_keypair();
    let sealed = seal_to(&k.ecies_pub_hex, CLAIM).expect("legacy seal");
    assert_eq!(open_with(&k.priv_key, &sealed).expect("open"), CLAIM);
}

#[test]
fn a_legacy_key_refuses_a_hybrid_seal_and_still_opens_ecies() {
    let (legacy, pub_hex) = new_invite_keypair();
    let k = new_hybrid_invite_keypair();
    let sealed = seal_to_hybrid(&k.xwing_pub, &k.xwing_digest_hex, CLAIM).expect("seal");
    assert!(open_with(&legacy, &sealed).is_err());
    assert_eq!(
        open_with(&legacy, &seal_to(&pub_hex, CLAIM).unwrap()).unwrap(),
        CLAIM
    );
}

#[test]
fn the_link_carries_a_digest_and_a_substituted_key_is_refused() {
    let k = new_hybrid_invite_keypair();
    let other = new_hybrid_invite_keypair();
    assert_eq!(
        k.xwing_digest_hex.len(),
        64,
        "a SHA-256 digest, not the 1216-byte key"
    );
    assert_eq!(k.xwing_pub.len(), 1216);
    // A relay that swaps in its own key is caught by the digest from the link.
    assert!(seal_to_hybrid(&other.xwing_pub, &k.xwing_digest_hex, CLAIM).is_err());
    assert!(seal_to_hybrid(&k.xwing_pub[..100], &k.xwing_digest_hex, CLAIM).is_err());
}

#[test]
fn a_hybrid_seal_opens_only_with_its_own_key_and_not_after_tamper() {
    let k = new_hybrid_invite_keypair();
    let other = new_hybrid_invite_keypair();
    let mut sealed = seal_to_hybrid(&k.xwing_pub, &k.xwing_digest_hex, CLAIM).expect("seal");
    assert!(open_with(&other.priv_key, &sealed).is_err());
    let last = sealed.len() - 1;
    sealed[last] ^= 1;
    assert!(open_with(&k.priv_key, &sealed).is_err());
}

#[test]
fn the_hybrid_private_key_persists_as_one_string_and_debug_is_redacted() {
    let k = new_hybrid_invite_keypair();
    let json = serde_json::to_string(&k.priv_key).expect("ser");
    let back: InvitePrivKey = serde_json::from_str(&json).expect("de");
    let sealed = seal_to_hybrid(&k.xwing_pub, &k.xwing_digest_hex, CLAIM).expect("seal");
    assert_eq!(open_with(&back, &sealed).expect("open"), CLAIM);
    assert_eq!(format!("{:?}", k.priv_key), "InvitePrivKey(\"redacted\")");
    // The public digest is derived from the stored private key, so it never needs storing.
    assert_eq!(
        hybrid_digest_hex_of(&back).expect("hybrid"),
        k.xwing_digest_hex
    );
}
