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

/// A prepared mint that was made `age` before `now`.
fn mint(tag: u8, now: Instant, age: Duration) -> PendingMint {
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
        created: now - age,
    }
}

/// A moment far enough from the clock's start to make mints older than the approval window. The
/// rules take the moment as an argument, so no test waits and none reads the process's book.
fn later() -> Instant {
    Instant::now() + PENDING_TTL + PENDING_TTL
}

// Each test drives a book of its own at a moment of its own: the process's book (`PENDING`) is
// shared by every thread of the test run and holds at most MAX_PENDING mints, so two tests that
// used it could drop each other's entries.
#[test]
fn the_pending_book_consumes_once_expires_and_caps() {
    let now = later();
    let mut book = HashMap::new();

    // Held, then taken exactly once.
    hold_in(&mut book, "a".into(), mint(1, now, Duration::ZERO), now);
    assert_eq!(
        take_in(&mut book, "a", now).expect("first take").hash,
        [1; 32]
    );
    assert!(matches!(take_in(&mut book, "a", now), Err(e) if e.contains("no longer pending")));
    assert!(take_in(&mut book, "never", now).is_err());

    // An expired one is refused (and nothing is sent).
    hold_in(
        &mut book,
        "old".into(),
        mint(2, now, PENDING_TTL + Duration::from_secs(1)),
        now,
    );
    assert!(matches!(take_in(&mut book, "old", now), Err(e) if e.contains("expired")));

    // The cap drops the oldest.
    hold_in(
        &mut book,
        "x".into(),
        mint(3, now, Duration::from_secs(30)),
        now,
    );
    hold_in(
        &mut book,
        "y".into(),
        mint(4, now, Duration::from_secs(20)),
        now,
    );
    hold_in(
        &mut book,
        "z".into(),
        mint(5, now, Duration::from_secs(10)),
        now,
    );
    assert!(
        take_in(&mut book, "x", now).is_err(),
        "the oldest was dropped at the cap"
    );
    assert_eq!(take_in(&mut book, "y", now).expect("y").hash, [4; 32]);
    assert_eq!(take_in(&mut book, "z", now).expect("z").hash, [5; 32]);
    assert!(book.is_empty());
}

/// Holding drops what has already expired, so an expired mint never counts toward the cap.
#[test]
fn an_expired_mint_makes_room_instead_of_pushing_out_a_live_one() {
    let now = later();
    let mut book = HashMap::new();
    hold_in(
        &mut book,
        "live".into(),
        mint(1, now, Duration::from_secs(5)),
        now,
    );
    hold_in(&mut book, "stale".into(), mint(2, now, PENDING_TTL), now);
    hold_in(&mut book, "new".into(), mint(3, now, Duration::ZERO), now);
    assert!(take_in(&mut book, "stale", now).is_err());
    assert_eq!(take_in(&mut book, "live", now).expect("live").hash, [1; 32]);
    assert_eq!(take_in(&mut book, "new", now).expect("new").hash, [3; 32]);
}

/// The commands' own book: what is held is taken once, under an id no other test uses.
#[test]
fn the_process_book_holds_and_takes_through_the_same_rules() {
    let id = "the_process_book_holds_and_takes_through_the_same_rules";
    hold(id.into(), mint(9, Instant::now(), Duration::ZERO)).expect("hold");
    assert_eq!(take(id).expect("take").hash, [9; 32]);
    assert!(matches!(take(id), Err(e) if e.contains("no longer pending")));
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
    let now = later();
    let mut book = HashMap::new();
    hold_in(
        &mut book,
        "fresh".into(),
        mint(6, now, Duration::from_secs(530)),
        now,
    );
    assert!(
        take_in(&mut book, "fresh", now).is_ok(),
        "530 s old: still approvable"
    );
    // Held 5 s before the window ends, approved 10 s later.
    hold_in(
        &mut book,
        "late".into(),
        mint(7, now, Duration::from_secs(535)),
        now,
    );
    let e = take_in(&mut book, "late", now + Duration::from_secs(10))
        .err()
        .expect("545 s old: expired");
    assert!(e.contains("expired"), "{e}");
    assert_eq!(PENDING_TTL, Duration::from_secs(SPONSOR_VALIDITY_SECS - 60));
}

/// After the op was handed to the bundler, a transport failure does not say nothing is on chain:
/// the bundler may have accepted it, so Core watches for it (never asks the member to check a hash). A refusal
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
        let text = send_error(e, &hash).message;
        assert!(!text.contains("Nothing is on chain"), "{text}");
        assert!(text.contains("may have been accepted"), "{text}");
        // UI-RECONCILE-066 (#1989): the member is never asked to check an operation hash.
        assert!(!text.contains(&hx), "{text}");
        assert!(!text.contains("check the status"), "{text}");
    }
    let refused = send_error(
        AaError::Rpc {
            service: Service::Bundler,
            code: -32602,
            message: "invalid op".into(),
            retry_after_sec: None,
        },
        &hash,
    )
    .message;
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

/// The service's own code and text travel with the sentence as its detail (the card records it
/// in the diagnostics ring), and the gate's "lost the bundler behind it" answer is not a refusal.
#[test]
fn a_mint_refusal_carries_the_service_code_as_its_detail() {
    use crate::lanes::l0::aa_client::Service;
    let hash = [0xcd; 32];
    let refused = send_error(
        AaError::Rpc {
            service: Service::Bundler,
            code: -32521,
            message: "the op's inner call reverts in simulation".into(),
            retry_after_sec: None,
        },
        &hash,
    );
    assert_eq!(
        refused.detail.as_deref(),
        Some("bundler: -32521 the op's inner call reverts in simulation")
    );
    let upstream = send_error(
        AaError::Rpc {
            service: Service::Bundler,
            code: -32003,
            message: "upstream unreachable".into(),
            retry_after_sec: None,
        },
        &hash,
    );
    assert!(
        !upstream.message.contains("Nothing is on chain"),
        "{upstream}"
    );
    assert!(
        upstream.message.contains("may have been accepted"),
        "{upstream}"
    );

    let unread = status_error(AaError::BadResponse(Service::Bundler, "not json".into()));
    assert!(
        unread.message.contains("could not read the mint's status"),
        "{unread}"
    );
    assert!(
        unread
            .message
            .contains("says nothing about the mint itself"),
        "{unread}"
    );
    assert!(!unread.message.contains("not json"), "{unread}");
    assert_eq!(
        unread.detail.as_deref(),
        Some("bundler: unreadable answer: not json")
    );
}

/// A sent mint tells the card when the sponsor's approval ends (the first 6 bytes of the
/// paymaster data), so the card can say when the operation can no longer be included.
#[test]
fn a_sent_mint_carries_the_sponsor_approvals_end() {
    use crate::lanes::l0::aa_userop::PaymasterFields;
    let mut m = mint(8, Instant::now(), Duration::ZERO);
    assert_eq!(sponsor_valid_until(&m.op), 0, "no paymaster data: not read");
    let mut data = vec![0x00, 0x00, 0x6b, 0x49, 0xd2, 0x00];
    data.extend_from_slice(&[0u8; 6]);
    m.op.paymaster = Some(PaymasterFields {
        address: [0x9a; 20],
        verification_gas_limit: 1,
        post_op_gas_limit: 0,
        data,
    });
    assert_eq!(sponsor_valid_until(&m.op), 0x6b49_d200);
    let sent = serde_json::to_value(PqMintSent {
        user_op_hash: "0xcd".into(),
        valid_until_secs: sponsor_valid_until(&m.op),
        outcome_unknown: false,
        detail: None,
    })
    .expect("json");
    assert_eq!(sent["validUntilSecs"], serde_json::json!(0x6b49_d200u64));
}

// ------------------------------------------------------------------ a sent mint with no receipt (0.6.2)

use serde_json::json;

fn status_json(s: OpStanding) -> serde_json::Value {
    serde_json::to_value(mint_status(s, &[7; 32]).expect("a status")).expect("json")
}

/// What the card is told for each thing the bundler can say about a mint with no receipt. None of
/// them is an error (the card would read that as a failed read), none is `included`, and a
/// service's own words travel as `detail`, apart from the reason the member reads.
#[test]
fn a_mint_with_no_receipt_is_told_to_the_card_as_what_the_bundler_knows() {
    assert_eq!(
        status_json(OpStanding::Waiting),
        json!({ "state": "pending" })
    );
    assert_eq!(
        status_json(OpStanding::NoRecord {
            detail: "bundler: -32004 op_unknown: x".into()
        }),
        json!({ "state": "noRecord", "detail": "bundler: -32004 op_unknown: x" })
    );
    assert_eq!(
        status_json(OpStanding::SendRefused {
            cause: "the network's entry point refused it",
            detail: "bundler: -32004 bundle_refused: AA25".into()
        }),
        json!({
            "state": "retrying",
            "reason": "the network's entry point refused it",
            "detail": "bundler: -32004 bundle_refused: AA25"
        })
    );
    assert_eq!(
        status_json(OpStanding::Dropped {
            cause: "the network did not accept it",
            detail: "bundler: -32004 op_dropped: y".into()
        }),
        json!({
            "state": "dropped",
            "reason": "the network did not accept it",
            "detail": "bundler: -32004 op_dropped: y"
        })
    );
    assert_eq!(
        status_json(OpStanding::Unexplained {
            detail: "bundler: -32004 op_parked: z".into()
        }),
        json!({ "state": "unexplained", "detail": "bundler: -32004 op_parked: z" })
    );
}

/// The mint's status is read through the reading that knows the bundler's words, never through
/// the bare receipt (which would report them as a failed read).
#[test]
fn the_mint_status_command_reads_the_operations_standing() {
    let src = include_str!("membership_pq_mint.rs");
    assert!(src.contains(&["bundler", ".standing(&h)"].concat()));
    assert!(!src.contains(&["bundler", ".receipt(&h)"].concat()));
}

/// PROVE-066: the member's own mint card says a path refusal plainly (its code only in "Details
/// for support"), keeps other refusals' sentences, and the prepare step reads identity's path and
/// never scans the registry's events.
#[test]
fn a_path_refusal_reads_plainly_on_the_mint_card() {
    use crate::lanes::l0::membership_stark::PathError;
    let r = prove_refusal(ProveError::NotConfirmed(PathError::StaleRoot));
    assert_eq!(r.message, CARD_NOT_CONFIRMED);
    assert_eq!(r.detail.as_deref(), Some("root_superseded"));
    assert!(!r.message.contains("root_superseded"));
    let r = prove_refusal(ProveError::Failed("the chain did not answer".into()));
    assert_eq!(r.message, "the chain did not answer");
    assert_eq!(r.detail, None);
    let src = include_str!("membership_pq_mint.rs");
    assert!(src.contains("get_json_from_authority_coded(COMMITMENT_PATH)"));
    assert!(src.contains("hint_from_identity(got)"));
    assert!(!src.contains("get_logs"));
}

// ------------------------------------------------------------------ unclear sends (UI-RECONCILE-066, #1989)

/// An unclear send (the answer was lost, the gate lost the bundler behind it, or the gate says
/// this exact operation was already sent) is not an error: the card is told "sent, outcome
/// unknown" with the operation hash, and follows the receipt and the chain itself. A refusal the
/// bundler answered is still an error that says nothing is on chain.
#[test]
fn ui_reconcile_066_an_unclear_send_is_sent_with_its_outcome_unknown() {
    use crate::lanes::l0::aa_client::Service;
    let hash = [0xcd; 32];
    let hx = format!("0x{}", "cd".repeat(32));
    for e in [
        AaError::Unreachable(Service::Bundler, "timed out".into()),
        AaError::Http(Service::Bundler, 502),
        AaError::BadResponse(Service::Bundler, "not json".into()),
        AaError::Rpc {
            service: Service::Bundler,
            code: -32003,
            message: "upstream unreachable".into(),
            retry_after_sec: None,
        },
    ] {
        let detail = e.detail();
        let sent = submit_outcome(Err(e), &hash, 77).expect("sent, outcome unknown");
        assert_eq!(sent.user_op_hash, hx);
        assert!(sent.outcome_unknown);
        assert_eq!(sent.valid_until_secs, 77);
        assert_eq!(sent.detail.as_deref(), Some(detail.as_str()));
    }
    let refused = submit_outcome(
        Err(AaError::Rpc {
            service: Service::Bundler,
            code: -32602,
            message: "invalid op".into(),
            retry_after_sec: None,
        }),
        &hash,
        77,
    )
    .expect_err("a refusal is an error");
    assert!(refused.message.contains("Nothing is on chain"), "{refused}");

    let clear = submit_outcome(Ok(hash), &hash, 77).expect("sent");
    assert!(!clear.outcome_unknown);
    assert_eq!(clear.detail, None);
    // The bundler named another hash: Core does not know which operation it holds, so the card
    // follows the chain (the approved hash is the one it asks about).
    let other = submit_outcome(Ok([0xee; 32]), &hash, 77).expect("sent, outcome unknown");
    assert!(other.outcome_unknown);
    assert_eq!(other.user_op_hash, hx);
    assert!(other
        .detail
        .as_deref()
        .unwrap_or("")
        .contains(&"ee".repeat(32)));

    let json = serde_json::to_value(&other).expect("json");
    assert_eq!(json["outcomeUnknown"], serde_json::json!(true));
    assert_eq!(json["userOpHash"], serde_json::json!(hx));

    // The submit command routes its send through this one rule.
    let src = include_str!("membership_pq_mint.rs");
    let body = &src[src
        .find("pub async fn membership_pq_mint_submit")
        .expect("submit")..];
    assert!(
        body.contains("submit_outcome("),
        "submit uses submit_outcome"
    );
    assert!(
        !body[..body
            .find("pub async fn membership_pq_mint_cancel")
            .expect("cancel")]
            .contains("check its status"),
        "no member is asked to check a status by hand"
    );
}
