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

// ------------------------------------------------------------------ identity binding (bundler#25)

// The sponsor (citrate-bundler#25) pays for a member mint only when identity#95 resolves the
// sender PQAccount from the account's OWN signed binding (POST /aa/pq-account) or its own wallet
// link; co-signers do not count. Core binds the account (one ceremony) before the first mint and
// refuses to prove until identity shows the binding.

fn bind(tag: u8, expires_at: u64) -> PendingBind {
    let config = member_config([tag; 32], [0x77; 20]).expect("config");
    PendingBind {
        account: MemberAccount {
            address: [tag; 20],
            config,
            factory_data: vec![],
        },
        sub: format!("sub-{tag}"),
        chain_id: 40204,
        expires_at,
        digest: [tag; 32],
    }
}

// One test drives the shared bind book in order (process-global, like the mint book).
#[test]
fn the_pending_bind_book_consumes_once_and_refuses_near_expiry() {
    *PENDING_BINDS.lock().expect("lock") = None;
    let now = 1_796_900_000;

    hold_bind("b".into(), bind(1, now + 300), now).expect("hold");
    assert_eq!(
        take_bind_at("b", now + 10).expect("first take").digest,
        [1; 32]
    );
    assert!(matches!(take_bind_at("b", now + 10), Err(e) if e.contains("no longer pending")));
    assert!(take_bind_at("never", now).is_err());

    // Too close to identity's expiry to be accepted: refused here, nothing signed.
    hold_bind("late".into(), bind(2, now + 300), now).expect("hold");
    let e = take_bind_at("late", now + 300 - BIND_SUBMIT_MARGIN_SECS).expect_err("late");
    assert!(e.contains("expired"), "{e}");

    // At most MAX_PENDING binds are held; the oldest (soonest to expire) goes first.
    hold_bind("x".into(), bind(3, now + 100), now).expect("hold");
    hold_bind("y".into(), bind(4, now + 200), now).expect("hold");
    hold_bind("z".into(), bind(5, now + 300), now).expect("hold");
    assert!(
        take_bind_at("x", now).is_err(),
        "the oldest was dropped at the cap"
    );
    assert_eq!(take_bind_at("y", now).expect("y").digest, [4; 32]);
    assert_eq!(take_bind_at("z", now).expect("z").digest, [5; 32]);
    *PENDING_BINDS.lock().expect("lock") = None;
}

#[test]
fn mint_prepare_refuses_until_identity_shows_the_binding() {
    use crate::lanes::l0::pq_account_binding::BindState;
    require_bound(Ok(BindState::Bound)).expect("bound");
    let e = require_bound(Ok(BindState::Unbound)).expect_err("unbound");
    assert!(e.contains("Register your member account"), "{e}");
    assert!(e.contains("nothing was proved or sent"), "{e}");
    let e = require_bound(Err("Sign in first".into())).expect_err("passes the cause on");
    assert_eq!(e, "Sign in first");
}

// ------------------------------------------------------------------ PQ-only mint (B-1, lead 12-10)

/// LEAD DECISION 2026-12-10 (PQ-mandatory; owner R3.1): the only membership mint the app can make
/// is the member PQAccount's sponsored UserOp. Its commands are registered and permitted; no
/// wallet-EOA mint command is, and the webview calls none.
#[test]
fn the_only_membership_mint_over_ipc_is_the_pq_accounts_userop() {
    let registry = crate::commands::registry_source();
    let acl = crate::commands::acl_source();
    for c in [
        "membership_pq_account",
        "membership_pq_bind_prepare",
        "membership_pq_bind_submit",
        "membership_pq_mint_prepare",
        "membership_pq_mint_submit",
        "membership_pq_mint_cancel",
        "membership_pq_mint_status",
    ] {
        assert!(registry.contains(c), "{c} is not registered");
        assert!(acl.contains(&format!("\"{c}\"")), "{c} is not permitted");
    }
    assert!(
        !registry.contains("membership_stark_mint"),
        "a wallet-EOA mint command is registered"
    );
    assert!(
        !acl.contains("\"membership_stark_mint\""),
        "a wallet-EOA mint command is permitted"
    );
    for ts in [
        include_str!("../../../../src/identity/starkMembership.ts"),
        include_str!("../../../../src/identity/pqMint.ts"),
        include_str!("../../../../src/identity/StarkMembershipCard.tsx"),
    ] {
        assert!(
            !ts.contains("membership_stark_mint"),
            "the webview still calls a wallet-EOA mint"
        );
    }
}

/// The PQAccount mint reads the chain (registry events and roots, the verifier's message and
/// scope, the account's code and EntryPoint nonce) through the ACTIVE network profile's RPC
/// (membership_stark::chain_rpc), never the fixed default RPC.
#[test]
fn the_pq_mint_reads_the_chain_through_the_active_profiles_rpc() {
    let src = include_str!("membership_pq_mint.rs");
    assert!(
        !src.contains(&["RpcClient", "::citrate()"].concat()),
        "the mint reads the fixed default RPC"
    );
    assert!(
        src.contains("membership_stark::chain_rpc(profile)"),
        "the mint does not read the active profile's RPC"
    );
}

// ------------------------------------------------------------------ C3 on #1645 @d1b7e090

/// The sponsor's paymaster signature is valid for SPONSOR_VALIDITY_SEC (600 s) from prepare; a
/// prepared mint expires about 60 s sooner, so an approval near the end is refused here (nothing
/// signed) instead of by the gate or the EntryPoint.
#[test]
fn a_prepared_mint_expires_a_minute_before_the_sponsors_signature() {
    *PENDING.lock().expect("lock") = None;
    hold("fresh".into(), mint(6, Duration::from_secs(530))).expect("hold");
    assert!(take("fresh").is_ok(), "530 s old: still approvable");
    hold("late".into(), mint(7, Duration::from_secs(545))).expect("hold");
    let e = take("late").err().expect("545 s old: expired");
    assert!(e.contains("expired"), "{e}");
    *PENDING.lock().expect("lock") = None;
}

/// After the op was handed to the bundler, a transport failure does not say nothing is on chain:
/// the bundler may have accepted it, so the member is told to check its status by hash. A refusal
/// the bundler answered (JSON-RPC error) still says nothing is on chain.
#[test]
fn a_lost_send_answer_never_claims_nothing_is_on_chain() {
    use crate::lanes::l0::aa_client::Service;
    let hash = [0xcd; 32];
    let hx = format!("0x{}", "cd".repeat(32));
    for e in [
        AaError::Unreachable(Service::Bundler, "timed out".into()),
        AaError::Http(Service::Bundler, 502),
        AaError::BadResponse(Service::Bundler, "not json".into()),
    ] {
        let text = send_error(e, &hash);
        assert!(!text.contains("Nothing is on chain"), "{text}");
        assert!(text.contains("may have been accepted"), "{text}");
        assert!(text.contains(&hx), "{text}");
    }
    let refused = send_error(
        AaError::Rpc {
            service: Service::Bundler,
            code: -32602,
            message: "invalid op".into(),
            retry_after_sec: None,
        },
        &hash,
    );
    assert!(refused.contains("Nothing is on chain"), "{refused}");
}

// ------------------------------------------------------------------ plain sentences on the card (0.6.2)

/// The mint card shows one line. A service's refusal reads as a sentence there; the service's own
/// code and text are kept apart from it (the details the diagnostics ring keeps).
#[test]
fn a_refused_mint_reads_as_a_sentence_without_the_service_code() {
    use crate::lanes::l0::aa_client::Service;
    let hash = [0xcd; 32];
    for (code, message) in [
        (-32521, "the op's inner call reverts in simulation"),
        (-32500, "verificationGas should have extra 2000 gas"),
        (-32602, "sponsored op gas 30000000 is above the per-op cap"),
    ] {
        let text = send_error(
            AaError::Rpc {
                service: Service::Bundler,
                code,
                message: message.into(),
                retry_after_sec: None,
            },
            &hash,
        )
        .to_string();
        assert!(!text.contains(&code.to_string()), "{text}");
        assert!(!text.contains("bundler:"), "{text}");
        assert!(!text.contains(message), "{text}");
        assert!(text.contains("Nothing is on chain"), "{text}");
    }
    let lost = send_error(
        AaError::Unreachable(Service::Bundler, "tls handshake eof".into()),
        &hash,
    )
    .to_string();
    assert!(!lost.contains("tls handshake eof"), "{lost}");
    assert!(lost.contains("may have been accepted"), "{lost}");
}

/// No mint command builds its error from the one-line form that carries the service code.
#[test]
fn the_mint_commands_never_put_a_service_code_in_the_members_sentence() {
    let src = include_str!("membership_pq_mint.rs");
    assert!(
        !src.contains(&[".expl", "ain()"].concat()),
        "a mint error is built from the sentence-and-code form"
    );
}
