// 0.6.0 L4-WP08b (lanes/L4 WP08, D12): verified handles for group (comms) senders, only through a
// verified wallet to group identity link. Included into `social::link_tests`. The link lookup is
// passed in, so these run without an app; `comms_link_tests` covers how a link is verified.
use super::*;

const WALLET: &str = "0x9858EfFD232B4033E47d90003D41EC34EcaEda94";
const COMMS: &str = "00000000000000000000000000000000000000c0";
const OTHER: &str = "00000000000000000000000000000000000000d1";

fn linked(c: &str) -> Option<String> {
    (crate::comms::canonical_address(c).as_deref() == Some(COMMS))
        .then(|| "9858effd232b4033e47d90003d41ec34ecaeda94".to_string())
}
fn none(_: &str) -> Option<String> {
    None
}
fn face(addr: &str, handle: &str) -> Face {
    Face {
        address: addr.into(),
        network: "x".into(),
        handle: handle.into(),
    }
}

#[test]
fn ingest_binding_accepts_comms_sender_with_verified_link() {
    assert!(sender_may_share(COMMS, WALLET, linked));
    assert!(sender_may_share(
        &format!("0x{}", COMMS.to_uppercase()),
        WALLET,
        linked
    ));
    // The wallet itself still may (today's rule).
    assert!(sender_may_share(WALLET, WALLET, none));
}

#[test]
fn ingest_binding_rejects_comms_sender_without_link() {
    assert!(!sender_may_share(COMMS, WALLET, none));
    // A linked sender sharing someone else's wallet binding is refused.
    assert!(!sender_may_share(
        COMMS,
        "0x1111111111111111111111111111111111111111",
        linked
    ));
    // Another comms address is not linked.
    assert!(!sender_may_share(OTHER, WALLET, linked));
    // A malformed binding address never matches a link.
    assert!(!sender_may_share(COMMS, "not-an-address", |_| Some(
        "not-an-address".into()
    )));
}

#[test]
fn resolve_by_comms_address_through_link() {
    let foreign = [face(WALLET, "maya")];
    let out = resolve_faces(
        &[COMMS.to_string(), OTHER.to_string()],
        &[],
        &foreign,
        linked,
    );
    assert_eq!(out.len(), 1);
    assert_eq!(
        out[0].address, COMMS,
        "the face comes back under the address asked"
    );
    assert_eq!(out[0].handle, "maya");
    // No link, no face.
    assert!(resolve_faces(&[COMMS.to_string()], &[], &foreign, none).is_empty());
    // A wallet asked directly resolves as before, under the binding's address.
    let direct = resolve_faces(&[WALLET.to_lowercase()], &[], &foreign, none);
    assert_eq!(direct.len(), 1);
    assert_eq!(direct[0].address, WALLET);
}

#[test]
fn own_comms_address_resolves_own_binding() {
    let own = [face(WALLET, "me")];
    let mine = |c: &str| (c == COMMS).then(|| WALLET.to_string());
    let out = resolve_faces(&[COMMS.to_string()], &own, &[], mine);
    assert_eq!(out.len(), 1);
    assert_eq!(
        (out[0].address.as_str(), out[0].handle.as_str()),
        (COMMS, "me")
    );
}
