//! Tests for the pending-mint book (`membership_pq_mint`): a prepared mint is consumed once, never
//! outlives its approval window, and at most MAX_PENDING are held.

use super::*;
use crate::lanes::l0::pq_member_account::member_config;

fn stack() -> AaStack {
    AaStack {
        chain_id: 40204,
        entry_point: [0xe0; 20],
        factory: [0xfa; 20],
        implementation: [0x1a; 20],
        paymaster: [0x9a; 20],
        bundler_url: "https://bundler.example/rpc".into(),
        sponsor_url: "https://bundler.example/paymaster".into(),
    }
}

fn mint(tag: u8, age: Duration) -> PendingMint {
    let config = member_config([tag; 32], [0x77; 20]).expect("config");
    PendingMint {
        op: UserOp {
            sender: [tag; 20],
            nonce: [0u8; 32],
            factory: None,
            factory_data: vec![],
            call_data: vec![tag],
            call_gas_limit: 1,
            verification_gas_limit: 1,
            pre_verification_gas: 1,
            max_fee_per_gas: 1,
            max_priority_fee_per_gas: 1,
            paymaster: None,
            signature: vec![],
        },
        hash: [tag; 32],
        account: MemberAccount {
            address: [tag; 20],
            config,
            factory_data: vec![],
        },
        stack: stack(),
        created: Instant::now()
            .checked_sub(age)
            .expect("monotonic clock far enough from boot"),
    }
}

// One test drives the shared book in order (it is process-global, like the ceremony's).
#[test]
fn the_pending_book_consumes_once_expires_and_caps() {
    *PENDING.lock().expect("lock") = None;

    // Held, then taken exactly once.
    hold("a".into(), mint(1, Duration::ZERO)).expect("hold");
    assert_eq!(take("a").expect("first take").hash, [1; 32]);
    assert!(matches!(take("a"), Err(e) if e.contains("no longer pending")));
    assert!(take("never").is_err());

    // An expired one is refused (and nothing is sent).
    hold("old".into(), mint(2, PENDING_TTL + Duration::from_secs(1))).expect("hold");
    assert!(matches!(take("old"), Err(e) if e.contains("expired")));

    // The cap drops the oldest.
    hold("x".into(), mint(3, Duration::from_secs(30))).expect("hold");
    hold("y".into(), mint(4, Duration::from_secs(20))).expect("hold");
    hold("z".into(), mint(5, Duration::from_secs(10))).expect("hold");
    assert!(take("x").is_err(), "the oldest was dropped at the cap");
    assert_eq!(take("y").expect("y").hash, [4; 32]);
    assert_eq!(take("z").expect("z").hash, [5; 32]);

    // Cancel is a take that ignores the outcome.
    *PENDING.lock().expect("lock") = None;
}
