//! 0.6.2 L4-WP08h: an unlink is never issued earlier than the link it ends, whatever this device's
//! clock says when the member unlinks, so it ends the link at every peer that holds it.
//! Red first: written before `unlink_issue_time` in `comms_link.rs`.
use super::tests::{key, sign, tmp_dir as tmp, vault};
use super::*;

/// The tests' clock: this machine's time, read once per test process. No fixed value reaches a nonce.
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
fn an_unlink_is_issued_after_the_link_it_ends_even_when_the_clock_stepped_back() {
    let own = LinkStore::new(tmp("time-own"));
    let (_, comms) = key(2);
    let ahead = now() + 5 * 60_000;
    own.save_own(&payload(1, &comms, ahead, false)).unwrap();
    // The clock was corrected: "now" is earlier than the link's own time.
    assert_eq!(unlink_issue_time(&own, now() + 60_000), Ok(ahead + 1));
    // A clock that moved on as usual is used as it is.
    assert_eq!(unlink_issue_time(&own, ahead + 9), Ok(ahead + 9));
    assert_eq!(unlink_issue_time(&own, ahead), Ok(ahead + 1));
}

#[test]
fn with_no_link_held_the_unlink_takes_the_clock() {
    let own = LinkStore::new(tmp("time-none"));
    assert_eq!(unlink_issue_time(&own, now()), Ok(now()));
}

#[test]
fn an_unlink_signed_after_the_clock_stepped_back_ends_the_link_at_peers() {
    let (v, _d) = vault();
    let ceremony = crate::ceremony::SignatureCeremony::new();
    let pending = PendingLinks::default();
    let own = LinkStore::new(tmp("time-e2e-own"));
    let peer = LinkStore::new(tmp("time-e2e-peer"));
    let (_, comms) = key(2);
    let wallet = crate::wallet::address(&v).unwrap().address;
    // The link is signed while this device's clock runs 5 minutes ahead (inside the peers' bound).
    let lv = request_link(&ceremony, &pending, &wallet, &comms, now() + 5 * 60_000).unwrap();
    approve_link(&ceremony, &v, &pending, &own, &lv.id, false).unwrap();
    let link = own.export(&wallet, &comms).unwrap().unwrap();
    assert_eq!(peer.ingest(&comms, &link, now()), Ok(true));
    assert!(peer.wallet_for(&comms).is_some());
    // The clock is corrected; the member unlinks a minute later, the way the command does.
    let at = unlink_issue_time(&own, now() + 60_000).unwrap();
    let uv = request_unlink(&ceremony, &pending, &wallet, &comms, at).unwrap();
    approve_unlink(&ceremony, &v, &pending, &own, &uv.id, false).unwrap();
    let unlink = own.export_unlink(&wallet, &comms).unwrap().unwrap();
    assert_eq!(unlink.issued_at_ms, link.issued_at_ms + 1);
    assert_eq!(
        peer.ingest_unlink(&comms, &unlink, now() + 61_000),
        Ok(true)
    );
    assert_eq!(
        peer.wallet_for(&comms),
        None,
        "the link is ended at the peer"
    );
    // And the old link does not come back.
    assert_eq!(peer.ingest(&comms, &link, now() + 62_000), Ok(false));
}

#[test]
fn the_holder_of_the_group_identity_ends_whatever_link_a_peer_holds_for_it() {
    // A peer may have missed a newer link. An unlink from the group identity, for any wallet,
    // ends the link the peer holds for that identity (the module says so).
    let (_, comms) = key(2);
    let peer = LinkStore::new(tmp("time-any-wallet"));
    assert_eq!(
        peer.ingest(&comms, &payload(1, &comms, now(), false), now()),
        Ok(true)
    );
    let unlink = payload(7, &comms, now() + 10, true);
    assert_eq!(peer.ingest_unlink(&comms, &unlink, now() + 10), Ok(true));
    assert_eq!(peer.wallet_for(&comms), None);
    // Only the group identity itself can deliver it.
    let (_, other) = key(3);
    let peer2 = LinkStore::new(tmp("time-any-wallet-2"));
    assert_eq!(
        peer2.ingest(&comms, &payload(1, &comms, now(), false), now()),
        Ok(true)
    );
    assert_eq!(peer2.ingest_unlink(&other, &unlink, now() + 10), Ok(false));
    assert!(peer2.wallet_for(&comms).is_some());
}
