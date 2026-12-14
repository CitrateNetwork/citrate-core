// Tests for the per-wallet nonce allocator (ADR-2026-11-27 D2 #13, owner rules O-7 and O-8).

use super::*;

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "citrate-nonce-alloc-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&p).expect("tmp");
        Tmp(p)
    }
    fn file(&self) -> PathBuf {
        self.0.join(HOLDS_FILE)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const G1: &str = "0x00000000000000000000000000000000000000000000000000000000000000a1";
const G2: &str = "0x00000000000000000000000000000000000000000000000000000000000000b2";
const W: &str = "0x00000000000000000000000000000000000000aa";
const OTHER: &str = "0x00000000000000000000000000000000000000bb";

fn sign_at(a: &NonceAllocator, nonce: u64, hash: &str) {
    let mut h = a.lock();
    h.reserve(W, nonce, SignPath::Member, "c1")
        .expect("reserve");
    h.signed(W, nonce, hash).expect("signed");
}

#[test]
fn fresh_wallet_takes_the_node_pending_nonce() {
    let a = NonceAllocator::in_memory(G1);
    assert_eq!(
        a.lock().next(W, 4, 4),
        Ok(NonceChoice {
            nonce: 4,
            confirm: false
        })
    );
}

#[test]
fn unbroadcast_signed_call_keeps_its_nonce() {
    // Signed and parked, the node has not seen it: its nonce is never offered again.
    let a = NonceAllocator::in_memory(G1);
    sign_at(&a, 4, "0x01");
    assert_eq!(a.lock().next(W, 4, 4).expect("next").nonce, 5);
}

#[test]
fn allocator_takes_max_of_local_and_node_pending() {
    let a = NonceAllocator::in_memory(G1);
    sign_at(&a, 4, "0x01");
    // The node counts 9 pending (sends this allocator never saw): never reuse below them.
    assert_eq!(a.lock().next(W, 9, 4).expect("next").nonce, 9);
    // Local holds ahead of the node: the next free one above the holds.
    sign_at(&a, 5, "0x02");
    assert_eq!(a.lock().next(W, 4, 4).expect("next").nonce, 6);
}

#[test]
fn never_accepted_nonce_is_released_and_gap_filled() {
    let a = NonceAllocator::in_memory(G1);
    sign_at(&a, 4, "0x01");
    sign_at(&a, 5, "0x02");
    sign_at(&a, 6, "0x03");
    // Nonce 5's bytes were refused by every node: released. The node's pending nonce stops at the
    // hole (5), so the next transaction fills it, not 7.
    assert_eq!(a.lock().release(W, 5), Ok(true));
    assert_eq!(a.lock().next(W, 5, 4).expect("next").nonce, 5);
    assert_eq!(
        a.lock().release(W, 5),
        Ok(false),
        "a second release is a no-op"
    );
}

#[test]
fn final_holds_end_and_are_not_offered_again() {
    let a = NonceAllocator::in_memory(G1);
    sign_at(&a, 4, "0x01");
    sign_at(&a, 5, "0x02");
    let mut h = a.lock();
    assert_eq!(h.next(W, 6, 6).expect("next").nonce, 6);
    assert!(
        h.holds(W).is_empty(),
        "both below the final nonce: final, dropped"
    );
}

#[test]
fn member_approval_and_budgeted_call_never_share_a_nonce() {
    let a = NonceAllocator::in_memory(G1);
    let mut h = a.lock();
    let n = h.next(W, 4, 4).expect("next").nonce;
    h.reserve(W, n, SignPath::Budgeted, "b1").expect("budgeted");
    assert!(h.reserve(W, n, SignPath::Member, "c1").is_err());
    assert_eq!(h.next(W, 4, 4).expect("next").nonce, n + 1);
    // Another wallet's nonces are its own.
    assert_eq!(h.next(OTHER, 4, 4).expect("next").nonce, 4);
}

#[test]
fn page_supplied_nonce_other_than_next_is_refused_on_every_wallet() {
    let a = NonceAllocator::in_memory(G1);
    sign_at(&a, 4, "0x01");
    let mut h = a.lock();
    // Lower (would compete with the held 4), higher (would leave a gap) and equal.
    assert_eq!(
        h.check_supplied(W, 4, 4, 4),
        Err(NonceRefused::NotNext { expected: 5 })
    );
    assert_eq!(
        h.check_supplied(W, 9, 4, 4),
        Err(NonceRefused::NotNext { expected: 5 })
    );
    assert_eq!(h.check_supplied(W, 5, 4, 4).map(|c| c.nonce), Ok(5));
    // A wallet with no holds at all gets the same rule.
    assert_eq!(
        h.check_supplied(OTHER, 0, 3, 3),
        Err(NonceRefused::NotNext { expected: 3 })
    );
}

#[test]
fn allocator_rebuilt_from_reservations_on_start() {
    let t = Tmp::new("rebuild");
    {
        let a = NonceAllocator::open(t.file(), G1);
        sign_at(&a, 4, "0x01");
        sign_at(&a, 5, "0x02");
    }
    let a = NonceAllocator::open(t.file(), G1);
    // Nonce 4 was sent, nonce 5 never was (no submitted record): only 5 is released.
    let released = a
        .recover(|w, n, hash| {
            assert_eq!(w, W);
            n == 4 && hash == Some("0x01")
        })
        .expect("recover");
    assert_eq!(released, 1);
    assert_eq!(a.lock().next(W, 4, 4).expect("next").nonce, 5);
    // The release is durable.
    let again = NonceAllocator::open(t.file(), G1);
    assert_eq!(
        again.lock().holds(W).keys().copied().collect::<Vec<_>>(),
        vec![4]
    );
}

#[test]
fn reservation_is_on_disk_before_reserve_returns() {
    let t = Tmp::new("durable");
    let a = NonceAllocator::open(t.file(), G1);
    a.lock()
        .reserve(W, 7, SignPath::Member, "c9")
        .expect("reserve");
    let disk = std::fs::read_to_string(t.file()).expect("file");
    assert!(disk.contains("\"c9\""), "{disk}");
    let other = NonceAllocator::open(t.file(), G1);
    assert!(other.lock().holds(W).contains_key(&7));
}

#[test]
fn archived_reservations_never_hold_on_a_new_genesis() {
    let t = Tmp::new("archive-low");
    {
        let a = NonceAllocator::open(t.file(), G1);
        sign_at(&a, 3, "0x01");
    }
    // A reroll: the node on the new genesis already counts 10 for the wallet (its floor), so the
    // archived 3 can never land there and holds nothing.
    let a = NonceAllocator::open(t.file(), G2);
    let mut h = a.lock();
    assert_eq!(h.next(W, 10, 10).expect("next").nonce, 10);
    assert!(h.holds(W).is_empty());
    assert!(h.settled(W, 10, 10));
}

#[test]
fn archived_entry_at_or_above_floor_keeps_wallet_on_hic1() {
    let t = Tmp::new("archive-high");
    {
        let a = NonceAllocator::open(t.file(), G1);
        sign_at(&a, 12, "0x01");
    }
    let a = NonceAllocator::open(t.file(), G2);
    let mut h = a.lock();
    // The archived 12 is at or above the new node nonce 10: its bytes could land here.
    assert_eq!(h.next(W, 10, 10).expect("next").nonce, 13);
    assert!(!h.settled(W, 10, 10));
    // Once the node's nonce passes it, it holds nothing.
    assert_eq!(h.next(W, 13, 13).expect("next").nonce, 13);
    assert!(h.settled(W, 13, 13));
    drop(h);
    // Switching back makes the first network's section current again, as it was.
    drop(a);
    let back = NonceAllocator::open(t.file(), G1);
    assert!(back.lock().holds(W).contains_key(&12));
}

#[test]
fn settled_only_when_nothing_of_the_wallet_is_open() {
    let a = NonceAllocator::in_memory(G1);
    assert!(a.lock().settled(W, 4, 4));
    assert!(!a.lock().settled(W, 5, 4), "the node holds a pending tx");
    sign_at(&a, 4, "0x01");
    assert!(!a.lock().settled(W, 4, 4), "a held, not yet final tx");
    assert!(a.lock().settled(W, 5, 5), "final");
}

#[test]
fn damaged_record_is_set_aside_and_member_confirms_the_nonce() {
    let t = Tmp::new("damaged");
    std::fs::write(t.file(), b"{not json").expect("write");
    let a = NonceAllocator::open(t.file(), G1);
    assert!(
        t.0.join(format!("{HOLDS_FILE}.unreadable")).exists(),
        "kept, not deleted"
    );
    let mut h = a.lock();
    assert_eq!(
        h.next(W, 4, 4),
        Ok(NonceChoice {
            nonce: 4,
            confirm: true
        })
    );
    assert!(!h.settled(W, 4, 4), "no budgeted calls while uncertain");
    h.reserve(W, 4, SignPath::Member, "c1")
        .expect("the member path still reserves");
    drop(h);
    // Uncertainty survives a restart.
    assert!(
        NonceAllocator::open(t.file(), G1)
            .lock()
            .next(W, 5, 5)
            .expect("next")
            .confirm
    );
}

#[test]
fn unknown_format_is_unreadable_not_misread() {
    let t = Tmp::new("format");
    std::fs::write(
        t.file(),
        br#"{"format":2,"current":{"genesis":"0xa1","wallets":{}},"uncertain":false}"#,
    )
    .expect("write");
    let a = NonceAllocator::open(t.file(), G1);
    assert!(a.lock().next(W, 0, 0).expect("next").confirm);
}

#[test]
fn nothing_is_reserved_when_the_record_cannot_be_written() {
    let t = Tmp::new("blocked");
    // The record's folder is a regular file: it can be neither read, set aside nor written.
    let not_a_dir = t.0.join("plain-file");
    std::fs::write(&not_a_dir, b"x").expect("write");
    let a = NonceAllocator::open(not_a_dir.join(HOLDS_FILE), G1);
    let mut h = a.lock();
    assert!(h.reserve(W, 4, SignPath::Member, "c1").is_err());
    assert!(h.holds(W).is_empty(), "a failed reservation holds nothing");
}

#[test]
fn next_is_never_a_held_nonce_and_never_below_the_floor() {
    // Property over a small grid: for any hold set and node view, the choice is unheld and at or
    // above both the pending and the final nonce.
    for mask in 0u32..256 {
        for pending in 0u64..6 {
            for final_nonce in 0..=pending {
                let a = NonceAllocator::in_memory(G1);
                let mut h = a.lock();
                for n in 0u64..8 {
                    if mask & (1 << n) != 0 {
                        h.reserve(W, n, SignPath::Member, "c").expect("reserve");
                    }
                }
                let c = h.next(W, pending, final_nonce).expect("next").nonce;
                assert!(
                    c >= pending && c >= final_nonce,
                    "{mask} {pending} {final_nonce} -> {c}"
                );
                assert!(
                    !h.holds(W).contains_key(&c),
                    "{mask} {pending} {final_nonce} -> {c}"
                );
                // Lowest such: every nonce between the floor and the choice is held.
                for k in pending.max(final_nonce)..c {
                    assert!(
                        h.holds(W).contains_key(&k),
                        "{mask} {pending} {final_nonce}: {k}"
                    );
                }
            }
        }
    }
}

#[test]
fn node_reporting_the_last_nonce_is_refused_and_the_lock_is_released() {
    // EIP-2681: no transaction can carry nonce 2^64 - 1. A node reporting it (or a hold set that
    // reaches it) is refused, never looped on, and the lock is free for other signers after.
    let a = NonceAllocator::in_memory(G1);
    assert_eq!(a.lock().next(W, u64::MAX, 0), Err(NonceRefused::Exhausted));
    assert_eq!(a.lock().next(W, 0, u64::MAX), Err(NonceRefused::Exhausted));
    {
        let mut h = a.lock();
        h.reserve(W, u64::MAX - 1, SignPath::Member, "c1")
            .expect("reserve");
        assert_eq!(h.next(W, u64::MAX - 1, 0), Err(NonceRefused::Exhausted));
        assert_eq!(
            h.check_supplied(W, u64::MAX - 1, u64::MAX - 1, 0),
            Err(NonceRefused::Exhausted)
        );
    }
    // The same allocator still serves this and other wallets.
    let mut h = a.lock();
    assert_eq!(h.next(OTHER, 4, 4).map(|c| c.nonce), Ok(4));
    assert_eq!(h.next(W, 3, 3).map(|c| c.nonce), Ok(3));
}

#[test]
fn archived_hold_at_the_last_nonce_is_refused_not_wrapped() {
    let t = Tmp::new("archive-max");
    {
        let a = NonceAllocator::open(t.file(), G1);
        a.lock()
            .reserve(W, u64::MAX - 1, SignPath::Member, "c1")
            .expect("reserve");
    }
    let a = NonceAllocator::open(t.file(), G2);
    assert_eq!(a.lock().next(W, 10, 10), Err(NonceRefused::Exhausted));
}
