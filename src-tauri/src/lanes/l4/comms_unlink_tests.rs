//! 0.6.0 L4-WP08d: the signed unlink (owner picked wording B, OQ-1 on the private packet).
//! Red first: written before the unlink code in `comms_link.rs`.
use super::tests::{key, sign, tmp_dir as tmp, vault};
use super::*;

/// The tests' clock: this machine's time, read once per test process, so every test in the file
/// sees one "now" and no fixed value is written into a nonce. Every check below is relative to it.
fn now() -> u64 {
    static T: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *T.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .expect("the clock is after 1970")
    })
}

fn payload(wallet_seed: u8, comms: &str, at: u64, unlink: bool) -> CommsLinkPayload {
    let (sk, wallet) = key(wallet_seed);
    // The production constructor: the issue time and fresh random bytes.
    let nonce = fresh_nonce(at);
    let stmt = if unlink {
        unlink_statement(&wallet, comms, CHAIN_ID, &nonce)
    } else {
        link_statement(&wallet, comms, CHAIN_ID, &nonce)
    };
    CommsLinkPayload {
        wallet: format!("0x{wallet}"),
        comms: format!("0x{comms}"),
        chain_id: CHAIN_ID,
        nonce,
        issued_at_ms: at,
        signature: sign(&sk, &stmt),
    }
}
#[test]
fn the_unlink_statement_is_the_owner_approved_text() {
    let (_, w) = key(1);
    let (_, c) = key(2);
    let nonce = fresh_nonce(now());
    let s = unlink_statement(&w, &c, CHAIN_ID, &nonce);
    assert_eq!(
        s,
        format!(
            "Citrate group identity unlink\nWallet: 0x{w}\nGroup identity: 0x{c}\nChain: 40204\nNonce: {nonce}\n\nSigning ends the link between this wallet and this group identity. Your groups remove it and stop showing your verified handles for it. It moves nothing and is shared only with your groups."
        )
    );
}

#[test]
fn link_and_unlink_differ_in_their_first_line_and_never_cross_verify() {
    let (_, w) = key(1);
    let (_, c) = key(2);
    let nonce = fresh_nonce(now());
    let link = link_statement(&w, &c, CHAIN_ID, &nonce);
    let unlink = unlink_statement(&w, &c, CHAIN_ID, &nonce);
    assert_eq!(link.lines().next(), Some("Citrate group identity link"));
    assert_eq!(unlink.lines().next(), Some("Citrate group identity unlink"));
    assert_eq!(
        link.lines().skip(1).take(4).collect::<Vec<_>>(),
        unlink.lines().skip(1).take(4).collect::<Vec<_>>()
    );

    let (_, comms) = key(2);
    let store = LinkStore::new(tmp("cross"));
    let as_link = payload(1, &comms, now(), false);
    let as_unlink = payload(1, &comms, now() + 1, true);
    // A link signature is refused as an unlink, and an unlink signature as a link.
    assert_eq!(store.ingest_unlink(&comms, &as_link, now()), Ok(false));
    assert_eq!(store.ingest(&comms, &as_unlink, now() + 1), Ok(false));
    assert_eq!(store.wallet_for(&comms), None);
}

#[test]
fn a_verified_unlink_removes_the_link_and_refuses_older_links() {
    let (_, comms) = key(2);
    let store = LinkStore::new(tmp("remove"));
    let link = payload(1, &comms, now(), false);
    assert_eq!(store.ingest(&comms, &link, now()), Ok(true));
    let (_, wallet) = key(1);
    assert_eq!(store.wallet_for(&comms).as_deref(), Some(wallet.as_str()));

    let unlink = payload(1, &comms, now() + 10, true);
    assert_eq!(store.ingest_unlink(&comms, &unlink, now() + 10), Ok(true));
    assert_eq!(store.wallet_for(&comms), None, "the link is removed");
    // The same link again, or any link issued at or before the unlink, is refused.
    assert_eq!(store.ingest(&comms, &link, now() + 11), Ok(false));
    assert_eq!(
        store.ingest(&comms, &payload(1, &comms, now() + 10, false), now() + 11),
        Ok(false)
    );
    // A newer link (a deliberate re-link) is accepted again.
    assert_eq!(
        store.ingest(&comms, &payload(1, &comms, now() + 20, false), now() + 20),
        Ok(true)
    );
    assert!(store.wallet_for(&comms).is_some());
}

#[test]
fn an_unlink_older_than_the_held_link_changes_nothing() {
    let (_, comms) = key(2);
    let store = LinkStore::new(tmp("older"));
    assert_eq!(
        store.ingest(&comms, &payload(1, &comms, now() + 50, false), now() + 50),
        Ok(true)
    );
    assert_eq!(
        store.ingest_unlink(&comms, &payload(1, &comms, now(), true), now() + 51),
        Ok(true)
    );
    assert!(store.wallet_for(&comms).is_some(), "the newer link stands");
}

#[test]
fn an_unlink_must_come_from_its_group_identity_and_recover_its_wallet() {
    let (_, comms) = key(2);
    let (_, other) = key(3);
    let store = LinkStore::new(tmp("checks"));
    assert_eq!(
        store.ingest(&comms, &payload(1, &comms, now(), false), now()),
        Ok(true)
    );
    let unlink = payload(1, &comms, now() + 10, true);
    assert_eq!(
        store.ingest_unlink(&other, &unlink, now() + 10),
        Ok(false),
        "sender must be the group identity"
    );
    let mut forged = unlink.clone();
    forged.wallet = format!("0x{}", key(4).1);
    assert_eq!(
        store.ingest_unlink(&comms, &forged, now() + 10),
        Ok(false),
        "signature must recover the wallet"
    );
    let mut far = payload(1, &comms, now() + FUTURE_BOUND_MS + 60_000, true);
    far.chain_id = CHAIN_ID;
    assert_eq!(
        store.ingest_unlink(&comms, &far, now()),
        Ok(false),
        "future bound"
    );
    assert!(store.wallet_for(&comms).is_some(), "nothing changed");
}

#[test]
fn the_member_signs_an_unlink_through_the_ceremony_and_stops_sharing_the_link() {
    let (v, _d) = vault();
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let store = LinkStore::new(tmp("own"));
    let (_, comms) = key(2);
    let wallet = crate::wallet::address(&v).unwrap().address;
    let view = request_link(&ceremony, &pending, &wallet, &comms, now()).unwrap();
    approve_link(&ceremony, &v, &pending, &store, &view.id, false).unwrap();

    let uv = request_unlink(&ceremony, &pending, &wallet, &comms, now() + 5).unwrap();
    let shown = pending.statement(&uv.id).unwrap();
    assert!(
        shown.starts_with("Citrate group identity unlink\n"),
        "the UI shows the unlink text in full"
    );
    approve_unlink(&ceremony, &v, &pending, &store, &uv.id, false).unwrap();

    let canon = canonical_address(&wallet).unwrap();
    assert_eq!(
        store.export(&canon, &comms),
        Ok(None),
        "the link is no longer shared"
    );
    let u = store
        .export_unlink(&canon, &comms)
        .unwrap()
        .expect("the unlink is shared instead");
    // A peer that held the link drops it on the unlink.
    let peer = LinkStore::new(tmp("peer"));
    assert_eq!(store.own_unlink().unwrap(), Some(u.clone()));
    assert_eq!(peer.ingest_unlink(&comms, &u, now() + 6), Ok(true));
    // A link approval id is not an unlink approval id, and the reverse.
    assert!(approve_unlink(&ceremony, &v, &pending, &store, &view.id, false).is_err());
}

#[test]
fn erase_removes_the_unlink_files_too() {
    let dir = tmp("erase");
    let store = LinkStore::new(&dir);
    let (_, comms) = key(2);
    assert_eq!(
        store.ingest_unlink(&comms, &payload(1, &comms, now(), true), now()),
        Ok(true)
    );
    store.erase().unwrap();
    assert!(!dir.join(UNLINKED_FILE).exists() && !dir.join(OWN_UNLINK_FILE).exists());
}

// Review note N1 on WP08c (citrate-security#213): an approval that finishes after sign-out keeps
// nothing. Sign-out clears the open requests and deletes the files under one lock; an approve
// re-takes its request under that lock after signing and stores only if it is still open.
#[test]
fn sign_out_closes_open_requests_under_the_files_lock() {
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let store = LinkStore::new(tmp("signout"));
    let (_, comms) = key(2);
    let (_, wallet) = key(1);
    let a = request_link(&ceremony, &pending, &wallet, &comms, now()).unwrap();
    let b = request_unlink(&ceremony, &pending, &wallet, &comms, now()).unwrap();
    assert!(pending.take(&a.id), "an open request is taken once");
    assert!(!pending.take(&a.id));
    store.erase_signed_out(&pending).unwrap();
    assert!(
        !pending.take(&b.id),
        "sign-out closed it: a late approve stores nothing"
    );
    assert_eq!(pending.statement(&b.id), None);
}

#[test]
fn an_approval_whose_request_was_closed_keeps_nothing() {
    let (v, _d) = vault();
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let store = LinkStore::new(tmp("late"));
    let (_, comms) = key(2);
    let wallet = crate::wallet::address(&v).unwrap().address;
    let view = request_link(&ceremony, &pending, &wallet, &comms, now()).unwrap();
    store.erase_signed_out(&pending).unwrap();
    assert!(approve_link(&ceremony, &v, &pending, &store, &view.id, false).is_err());
    assert_eq!(store.own(), Ok(None));
}

// L4-WP08f (review note N1 on #1382): the thread history still holds a peer's old link message,
// so a tombstone that is evicted past the cap must not let that link back in. The newest evicted
// unlink time is kept as a floor: a link at or before it, for an address with no tombstone and no
// held link, is refused (fail closed). Red first.
fn addr(seed: u8) -> String {
    key(seed).1
}

#[test]
fn an_evicted_tombstone_still_refuses_the_old_link() {
    let store = LinkStore::with_cap(tmp("floor-evict"), 2);
    let (a, b, c) = (addr(11), addr(12), addr(13));
    let old_link = payload(1, &a, now(), false);
    assert_eq!(store.ingest(&a, &old_link, now()), Ok(true));
    assert_eq!(
        store.ingest_unlink(&a, &payload(1, &a, now() + 10, true), now() + 10),
        Ok(true)
    );
    // Two newer unlinks from other group identities push A's tombstone out of the capped map.
    assert_eq!(
        store.ingest_unlink(&b, &payload(2, &b, now() + 20, true), now() + 20),
        Ok(true)
    );
    assert_eq!(
        store.ingest_unlink(&c, &payload(3, &c, now() + 30, true), now() + 30),
        Ok(true)
    );
    let held: HashMap<String, u64> =
        serde_json::from_slice(&std::fs::read(store.dir.join(UNLINKED_FILE)).unwrap()).unwrap();
    assert!(
        !held.contains_key(&canonical_address(&a).unwrap()),
        "A's tombstone was evicted"
    );
    // The history re-pass offers the old link again: still refused.
    assert_eq!(store.ingest(&a, &old_link, now() + 40), Ok(false));
    assert_eq!(store.wallet_for(&a), None);
}

#[test]
fn a_relink_newer_than_the_floor_is_accepted() {
    let store = LinkStore::with_cap(tmp("floor-relink"), 2);
    let (a, b, c) = (addr(11), addr(12), addr(13));
    assert_eq!(
        store.ingest_unlink(&a, &payload(1, &a, now() + 10, true), now() + 10),
        Ok(true)
    );
    assert_eq!(
        store.ingest_unlink(&b, &payload(2, &b, now() + 20, true), now() + 20),
        Ok(true)
    );
    assert_eq!(
        store.ingest_unlink(&c, &payload(3, &c, now() + 30, true), now() + 30),
        Ok(true)
    );
    assert_eq!(
        store.ingest(&a, &payload(1, &a, now() + 50, false), now() + 50),
        Ok(true)
    );
    assert!(store.wallet_for(&a).is_some());
}

#[test]
fn the_floor_is_not_an_address_and_the_cap_still_holds() {
    let store = LinkStore::with_cap(tmp("floor-cap"), 2);
    let d = addr(14);
    // A link held before any eviction stays held, and the same payload again is still accepted.
    let held_link = payload(4, &d, now(), false);
    assert_eq!(store.ingest(&d, &held_link, now()), Ok(true));
    for (i, seed) in [11u8, 12, 13, 15].into_iter().enumerate() {
        let x = addr(seed);
        let at = now() + 10 * (i as u64 + 1);
        assert_eq!(
            store.ingest_unlink(&x, &payload(seed, &x, at, true), at),
            Ok(true)
        );
    }
    let raw: HashMap<String, u64> =
        serde_json::from_slice(&std::fs::read(store.dir.join(UNLINKED_FILE)).unwrap()).unwrap();
    // Addresses are stored canonical (no 0x); the floor is the one key "*".
    let addresses = raw.keys().filter(|k| k.as_str() != "*").count();
    assert_eq!(addresses, 2, "at most cap tombstones");
    assert_eq!(raw.len(), 3, "plus the floor");
    assert_eq!(store.ingest(&d, &held_link, now() + 60), Ok(true));
    assert!(store.wallet_for(&d).is_some());
    // A first-seen link at or before the floor from an address never unlinked is refused (fail
    // closed: only reachable after more than `cap` unlinks on this device).
    let e = addr(16);
    assert_eq!(
        store.ingest(&e, &payload(6, &e, now() + 5, false), now() + 60),
        Ok(false)
    );
}
