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

// ------------------------------------------------------------------ identity resolution (bundler#25)

// The sponsor (citrate-bundler#25) pays for a member mint only when identity (identity#95
// GET /membership/kyc-status) resolves the sender PQAccount to exactly one KYC-verified identity:
// through the account's binding or the linked-wallet owner of its co-signer. Core's member
// account's co-signer is this device's custody wallet, so before proving, Core requires the
// signed-in identity's wallet claim to be that wallet (it is then linked to this identity).

const COSIGNER: [u8; 20] = [
    0x98, 0x58, 0xef, 0xfd, 0x23, 0x2b, 0x40, 0x33, 0xe4, 0x7d, 0x90, 0x00, 0x3d, 0x41, 0xec, 0x34,
    0xec, 0xae, 0xda, 0x94,
];

fn signed_in(wallet: Option<&str>) -> crate::oidc::AuthStatus {
    crate::oidc::AuthStatus {
        signed_in: true,
        sub: Some("sub-1".into()),
        wallet_addr: wallet.map(str::to_string),
        ..Default::default()
    }
}

#[test]
fn a_signed_out_member_is_told_to_sign_in_before_anything_is_proved() {
    let e = identity_resolves_cosigner(&crate::oidc::AuthStatus::default(), &COSIGNER)
        .expect_err("signed out");
    assert!(e.contains("Sign in"), "{e}");
    assert!(e.contains("nothing was proved or sent"), "{e}");
}

#[test]
fn a_wallet_not_linked_to_the_identity_is_refused_with_the_link_step() {
    for claim in [
        None,
        Some("0x1111111111111111111111111111111111111111"),
        Some("not an address"),
        Some(""),
    ] {
        let e = identity_resolves_cosigner(&signed_in(claim), &COSIGNER).expect_err("unlinked");
        assert!(e.contains("Link this device's wallet"), "{claim:?}: {e}");
        assert!(e.contains("nothing was proved or sent"), "{claim:?}: {e}");
    }
}

#[test]
fn the_linked_custody_wallet_resolves_in_any_letter_case() {
    for claim in [
        "0x9858effd232b4033e47d90003d41ec34ecaeda94",
        "0x9858EfFD232B4033E47d90003D41EC34EcaEda94",
        "0X9858EFFD232B4033E47D90003D41EC34ECAEDA94",
    ] {
        identity_resolves_cosigner(&signed_in(Some(claim)), &COSIGNER)
            .unwrap_or_else(|e| panic!("{claim}: {e}"));
    }
}
