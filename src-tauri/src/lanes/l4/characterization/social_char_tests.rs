// 0.6.0 L4-WP01 characterization of the social face seam used by group chat, replaced by the
// stricter L4-WP08b checks (suite L4-CH-3, `supersededBy` L4-WP08; the replaced names are in
// docs/adr/ADR-2026-11-30-l4-social-link-char.md). Included into `social::char_tests`.
//
// Ingest: the sender gate (the binding's wallet, or a group identity whose verified link names
// that wallet) still runs before the signature check and before anything is stored. Resolve: the
// only address mapping is the verified link lookup.
use super::*;

#[test]
fn ingest_refuses_unless_sender_is_binding_wallet_or_linked_comms() {
    // Replaces char_ingest_refuses_sender_not_equal_binding_address: the sender gate still runs
    // before the signature check and before anything is stored, and refusals are Ok(false).
    let src = include_str!("../../../social.rs");
    let start = src
        .find("pub fn social_ingest_binding_sync(")
        .expect("ingest body");
    let body = &src[start..start + src[start..].find("\n}\n").expect("end")];
    let gate = body
        .find("if !sender_may_share(&sender, &binding.address,")
        .expect("gate");
    let recover = body
        .find("crate::wallet::recover_personal_hex(")
        .expect("recover");
    let store = body.find("save_foreign(&app, &foreign)?;").expect("store");
    assert!(gate < recover && recover < store, "{body}");
    assert_eq!(body.matches("return Ok(false);").count(), 2, "{body}");
    assert_eq!(body.matches("Ok(true)").count(), 1, "{body}");
    // The only link lookup is the verified link store.
    assert!(
        body.contains("crate::lanes::l4::comms_link::linked_wallet(&app, c)"),
        "{body}"
    );
}

#[test]
fn resolve_maps_comms_addresses_only_through_a_verified_link() {
    // Replaces char_resolve_matches_wallet_addresses_only: the only mapping is the link lookup;
    // no roster, directory or network read.
    let src = include_str!("../../../social.rs");
    let start = src.find("fn resolve_faces(").expect("resolve core");
    let body = &src[start..start + src[start..].find("\n}\n").expect("end")];
    for absent in ["roster", "directory", "http", "load_"] {
        assert!(
            !body.contains(absent),
            "resolve_faces mentions {absent:?}:\n{body}"
        );
    }
    let sync_start = src
        .find("pub fn social_resolve_sync(")
        .expect("resolve body");
    let sync = &src[sync_start..sync_start + src[sync_start..].find("\n}\n").expect("end")];
    assert!(
        sync.contains("let b = l.binding.as_ref()?;"),
        "verified only (D3)"
    );
    assert!(
        sync.contains("(l.visibility == \"groups\")"),
        "group-visible only (D2)"
    );
    for absent in ["roster", "directory", "http"] {
        assert!(
            !sync.contains(absent),
            "resolve mentions {absent:?}:\n{sync}"
        );
    }
    // Junk never matches anything.
    let foreign = [Face {
        address: "0x9858EfFD232B4033E47d90003D41EC34EcaEda94".into(),
        network: "x".into(),
        handle: "maya".into(),
    }];
    assert!(
        resolve_faces(&["".into(), "zz".into()], &[], &foreign, |_| Some(
            String::new()
        ))
        .is_empty()
    );
}
