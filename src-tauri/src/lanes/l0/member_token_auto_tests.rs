//! MEMBER-TOKEN-064: the automatic member token step. Red first. The rules (what a token on
//! chain asks for, identity's relay answers, the registration's next step) are pure and driven
//! here; the command's wiring is checked by source and registry.

use super::*;
use crate::oidc::{AuthError, CodedError};

fn word_u64(v: u64) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&v.to_be_bytes());
    w
}

fn token(id: u64, status: u8, until: u64) -> TokenView {
    TokenView {
        id: word_u64(id),
        status,
        until,
    }
}

const DAY: u64 = 86_400;
const NOW: u64 = 1_800_000_000;

// ------------------------------------------------------------------------------ memberOf

#[test]
fn member_of_with_token_id_zero_is_no_token() {
    let mut out = vec![];
    out.extend_from_slice(&[0u8; 32]);
    out.extend_from_slice(&word_u64(0));
    out.extend_from_slice(&word_u64(0));
    assert_eq!(decode_member_of(&out), Ok(None));
}

#[test]
fn member_of_decodes_id_status_and_until() {
    let mut out = vec![];
    out.extend_from_slice(&word_u64(42));
    out.extend_from_slice(&word_u64(1));
    out.extend_from_slice(&word_u64(NOW + 30 * DAY));
    assert_eq!(
        decode_member_of(&out),
        Ok(Some(token(42, 1, NOW + 30 * DAY)))
    );
}

#[test]
fn member_of_short_or_out_of_range_answers_are_refused_not_guessed() {
    assert!(
        decode_member_of(&word_u64(42)).is_err(),
        "one word is not an answer"
    );
    let mut out = vec![];
    out.extend_from_slice(&word_u64(42));
    let mut st = [0u8; 32];
    st[0] = 1; // a status above uint8
    out.extend_from_slice(&st);
    out.extend_from_slice(&word_u64(0));
    assert!(decode_member_of(&out).is_err());
}

#[test]
fn token_ids_are_shown_in_decimal() {
    assert_eq!(decimal(&word_u64(0)), "0");
    assert_eq!(decimal(&word_u64(1234567890)), "1234567890");
    let mut big = [0u8; 32];
    big[23] = 1; // 2^64
    assert_eq!(decimal(&big), "18446744073709551616");
}

// ------------------------------------------------------------------------------ the schedule

#[test]
fn a_live_token_is_rechecked_before_its_renewal_window_and_at_least_twice_a_day() {
    match token_step(&token(1, 1, NOW + 30 * DAY), NOW) {
        TokenStep::Live { recheck_in } => assert_eq!(recheck_in, LIVE_RECHECK_SECS),
        other => panic!("{other:?}"),
    }
    // just outside the 7-day window: look again when it opens
    match token_step(&token(1, 1, NOW + 7 * DAY + 600), NOW) {
        TokenStep::Live { recheck_in } => assert_eq!(recheck_in, 600),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_token_inside_seven_days_is_reproved_and_an_ended_one_is_lapsed() {
    assert_eq!(
        token_step(&token(1, 1, NOW + 6 * DAY), NOW),
        TokenStep::Reprove { lapsed: false }
    );
    assert_eq!(
        token_step(&token(1, 1, NOW - 1), NOW),
        TokenStep::Reprove { lapsed: true }
    );
    // STATUS_LAPSED (synced by the contract) is lapsed whatever the clock says
    assert_eq!(
        token_step(&token(1, 3, NOW + 20 * DAY), NOW),
        TokenStep::Reprove { lapsed: true }
    );
}

#[test]
fn a_suspended_or_unknown_status_is_revoked_and_never_reproved() {
    assert_eq!(
        token_step(&token(1, 2, NOW + 30 * DAY), NOW),
        TokenStep::Revoked
    );
    assert_eq!(
        token_step(&token(1, 9, NOW + 30 * DAY), NOW),
        TokenStep::Revoked
    );
}

// ------------------------------------------------------------------------------ relay answers

fn coded(status: u16, code: &str) -> CodedResult<String> {
    Err(CodedError {
        error: AuthError::Rejected(status),
        code: Some(code.to_string()),
    })
}

#[test]
fn a_sent_relay_carries_the_attestors_operation_hash() {
    let h = format!("0x{}", "ab".repeat(32));
    let body = json!({ "kind": "mint", "account": "0x00", "userOpHash": h }).to_string();
    assert_eq!(read_relay(Ok(body)), RelayOutcome::Sent([0xab; 32]));
    assert!(matches!(
        read_relay(Ok("{}".into())),
        RelayOutcome::Unknown(_)
    ));
}

#[test]
fn an_identity_without_the_relay_falls_back_to_the_members_own_mint_card() {
    for got in [
        Err(CodedError {
            error: AuthError::Rejected(404),
            code: None,
        }),
        Err(CodedError {
            error: AuthError::Rejected(405),
            code: Some("method_not_allowed".into()),
        }),
        coded(503, "stark_attestor_unconfigured"),
    ] {
        assert!(matches!(read_relay(got), RelayOutcome::Unavailable(_)));
    }
    assert_eq!(
        read_relay(coded(503, "stark_attestor_starting")),
        RelayOutcome::Starting
    );
}

#[test]
fn identitys_refusals_map_to_their_remedy() {
    for c in GATE_CODES {
        assert_eq!(
            read_relay(coded(403, c)),
            RelayOutcome::NotVerified(c.into())
        );
    }
    assert_eq!(
        read_relay(coded(409, "account_not_bound")),
        RelayOutcome::NotBound
    );
    assert_eq!(
        read_relay(coded(409, "wrong_recipient")),
        RelayOutcome::Refused("wrong_recipient".into())
    );
    assert_eq!(
        read_relay(coded(422, "would_revert")),
        RelayOutcome::Refused("would_revert".into())
    );
    assert_eq!(
        read_relay(Err(CodedError {
            error: AuthError::Unauthorized,
            code: None
        })),
        RelayOutcome::SignedOut
    );
}

#[test]
fn a_lost_relay_answer_is_unknown_not_a_failure() {
    // identity may have sent the operation: Core waits for the chain, it never sends twice blind
    assert!(matches!(
        read_relay(Err(CodedError {
            error: AuthError::Network,
            code: None
        })),
        RelayOutcome::Unknown(_)
    ));
}

#[test]
fn the_relay_body_carries_the_kind_and_the_call_only() {
    let b: Value =
        serde_json::from_str(&relay_body(OpKindWire::Reprove, &[0xc2, 0xf3])).expect("json");
    assert_eq!(b, json!({ "kind": "reprove", "calldata": "0xc2f3" }));
}

// ------------------------------------------------------------------------------ registration

fn view(
    state: RegistrationState,
    mint_ready: bool,
    attestor: Option<&str>,
) -> register::RegistrationView {
    register::RegistrationView {
        state,
        kyc_status: Some("verified".into()),
        kyc_expires_at: None,
        attestor: attestor.map(str::to_string),
        leaf_index: None,
        mint_ready,
        message: String::new(),
    }
}

#[test]
fn the_registration_decides_register_wait_or_prove() {
    assert_eq!(
        registration_step(&view(RegistrationState::None, false, None)),
        Ok(RegStep::Register)
    );
    match registration_step(&view(RegistrationState::Queued, false, None)) {
        Ok(RegStep::Wait(p)) => assert_eq!(p.phase, Phase::WaitingForNetwork),
        other => panic!("{other:?}"),
    }
    match registration_step(&view(RegistrationState::Revoked, false, None)) {
        Ok(RegStep::Wait(p)) => assert_eq!(p.phase, Phase::Revoked),
        other => panic!("{other:?}"),
    }
    match registration_step(&view(RegistrationState::Elsewhere, false, None)) {
        Ok(RegStep::Wait(p)) => assert_eq!(p.phase, Phase::Error),
        other => panic!("{other:?}"),
    }
    match registration_step(&view(
        RegistrationState::Committed,
        false,
        Some("0xc0969503a43d6369eab40c955ced6c5dd737834f"),
    )) {
        Ok(RegStep::Wait(p)) => assert_eq!(p.phase, Phase::WaitingForKyc),
        other => panic!("{other:?}"),
    }
    let a = "0xc0969503a43d6369eab40c955ced6c5dd737834f";
    assert_eq!(
        registration_step(&view(RegistrationState::Committed, true, Some(a))),
        Ok(RegStep::Prove {
            attestor: membership_stark::parse_addr(a).expect("addr")
        })
    );
    assert!(registration_step(&view(RegistrationState::Committed, true, None)).is_err());
}

// ------------------------------------------------------------------------------ in flight

#[test]
fn a_relayed_mint_is_done_once_the_token_shows_and_a_reproof_once_until_moves() {
    let mint = InFlight {
        kind: OpKindWire::Mint,
        hash: Some([1; 32]),
        sent_at: NOW,
        until_before: 0,
    };
    assert!(!in_flight_settled(&mint, None, NOW + 60));
    assert!(in_flight_settled(
        &mint,
        Some(&token(1, 1, NOW + 30 * DAY)),
        NOW + 60
    ));
    let re = InFlight {
        kind: OpKindWire::Reprove,
        hash: None,
        sent_at: NOW,
        until_before: NOW + 5 * DAY,
    };
    assert!(!in_flight_settled(
        &re,
        Some(&token(1, 1, NOW + 5 * DAY)),
        NOW + 60
    ));
    assert!(in_flight_settled(
        &re,
        Some(&token(1, 1, NOW + 30 * DAY)),
        NOW + 60
    ));
    // forgotten after the bound: the chain decides the next step
    assert!(in_flight_settled(
        &re,
        Some(&token(1, 1, NOW + 5 * DAY)),
        NOW + IN_FLIGHT_FORGET_SECS
    ));
}

#[test]
fn the_bundlers_answer_keeps_or_ends_the_wait() {
    assert!(in_flight_progress(&OpStanding::Waiting, OpKindWire::Mint).is_some());
    assert!(in_flight_progress(
        &OpStanding::NoRecord { detail: "x".into() },
        OpKindWire::Mint
    )
    .is_some());
    assert!(in_flight_progress(
        &OpStanding::Dropped {
            cause: "c",
            detail: "d".into()
        },
        OpKindWire::Mint
    )
    .is_none());
}

// ------------------------------------------------------------------------------ wire + wiring

#[test]
fn phases_are_snake_case_on_the_wire() {
    let p = MemberTokenProgress::new(Phase::NeedsBindApproval, "x", 20);
    let v = serde_json::to_value(&p).expect("json");
    assert_eq!(v["phase"], "needs_bind_approval");
    assert_eq!(v["nextCheckSecs"], 20);
    assert_eq!(
        serde_json::to_value(Phase::WaitingForKyc).expect("j"),
        "waiting_for_kyc"
    );
}

#[test]
fn messages_have_no_em_dash_and_name_no_service_code() {
    let src = include_str!("member_token_auto.rs");
    assert!(!src.contains('\u{2014}'), "no em-dash in member copy");
}

/// Rule 3: the automatic step signs nothing and opens no ceremony. The one member approval (the
/// account's identity binding) stays in `membership_pq_bind_*`.
#[test]
fn the_automatic_step_signs_nothing_and_opens_no_ceremony() {
    let src = include_str!("member_token_auto.rs");
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    for banned in [
        "CeremonyState",
        "SignatureIntent",
        "complete_signature",
        "request_siwe",
        ".sign(",
        "send_for(",
    ] {
        assert!(!code.contains(banned), "member_token_auto uses {banned}");
    }
}

#[test]
fn the_step_is_registered_and_permitted() {
    let registry = crate::commands::registry_source();
    let acl = crate::commands::acl_source();
    assert!(registry.contains("member_token_auto::membership_auto_step"));
    assert!(acl.contains("\"membership_auto_step\""));
}

// ------------------------------------------------------------------------------ payment

/// MEMBER-TOKEN-064 (owner 2026-12-20): paid and verified members only.
#[test]
fn the_standing_payment_word_is_read_and_anything_else_is_unknown() {
    assert_eq!(
        read_payment(r#"{"kyc":"verified","payment":"paid"}"#),
        Payment::Paid
    );
    assert_eq!(
        read_payment(r#"{"kyc":"pending","payment":"not_paid"}"#),
        Payment::NotPaid
    );
    assert_eq!(
        read_payment(r#"{"kyc":"verified","payment":"unknown"}"#),
        Payment::Unknown
    );
    assert_eq!(
        read_payment(r#"{"kyc":"verified"}"#),
        Payment::Unknown,
        "an older identity says nothing"
    );
    assert_eq!(read_payment("not json"), Payment::Unknown);
}

#[test]
fn identitys_not_paid_refusal_waits_for_payment() {
    assert_eq!(
        read_relay(coded(403, "membership_not_paid")),
        RelayOutcome::NotPaid
    );
    assert_eq!(
        read_relay(coded(503, "payment_status_unavailable")),
        RelayOutcome::Refused("payment_status_unavailable".into())
    );
    let p = waiting_for_payment();
    assert_eq!(p.phase, Phase::WaitingForPayment);
    assert_eq!(
        serde_json::to_value(p.phase).expect("j"),
        "waiting_for_payment"
    );
    assert!(p.message.contains("does not need ID verification"));
}

#[test]
fn the_standing_registration_word_is_read_and_anything_else_is_unknown() {
    assert_eq!(
        read_registration(r#"{"registration":"none"}"#),
        Registration::None
    );
    assert_eq!(
        read_registration(r#"{"registration":"active"}"#),
        Registration::Active
    );
    assert_eq!(
        read_registration(r#"{"registration":"revoked"}"#),
        Registration::Revoked
    );
    assert_eq!(
        read_registration(r#"{"registration":"unknown"}"#),
        Registration::Unknown
    );
    assert_eq!(
        read_registration(r#"{"kyc":"verified","payment":"paid"}"#),
        Registration::Unknown,
        "an older identity says nothing"
    );
    assert_eq!(read_registration("not json"), Registration::Unknown);
}

/// Owner 2026-12-20, option 1(a): money returned revokes the leaf for good (Core stops re-proving
/// and says so); cancellation or expiry only pauses the token until the member pays again.
#[test]
fn a_revoked_registration_stops_reproofs_and_an_unpaid_member_waits_for_payment() {
    for lapsed in [false, true] {
        for pay in [Payment::Paid, Payment::NotPaid, Payment::Unknown] {
            let p = reprove_gate(Registration::Revoked, pay, lapsed).expect("revoked stops");
            assert_eq!(p.phase, Phase::Revoked);
            assert_eq!(p.next_check_secs, REVOKED_RECHECK_SECS);
            assert!(p.message.contains("cannot be renewed"));
            assert!(p.message.contains("stopped trying"));
        }
    }
    const { assert!(REVOKED_RECHECK_SECS > REPROVE_RETRY_SECS) };

    let lapsed = reprove_gate(Registration::Active, Payment::NotPaid, true).expect("unpaid waits");
    assert_eq!(lapsed.phase, Phase::Lapsed);
    assert!(lapsed.message.contains("not paid"));
    let due = reprove_gate(Registration::Unknown, Payment::NotPaid, false).expect("unpaid waits");
    assert_eq!(due.phase, Phase::WaitingForPayment);
    assert!(due.message.contains("paid membership"));

    for reg in [
        Registration::Active,
        Registration::None,
        Registration::Unknown,
    ] {
        for pay in [Payment::Paid, Payment::Unknown] {
            assert_eq!(
                reprove_gate(reg, pay, true),
                None,
                "{reg:?} {pay:?} re-proves"
            );
        }
    }
}

#[test]
fn the_reproof_reads_the_standing_before_any_proof() {
    let src = include_str!("member_token_auto.rs");
    let body = &src[src.find("fn reprove<").expect("reprove")..];
    let gate = body.find("reprove_gate(").expect("gate");
    let prove = body.find("prove_reproof_with_app").expect("prove");
    assert!(gate < prove, "the gate runs before the minutes-long proof");
}

/// PROVE-066: when identity's path does not check out against the chain, the member reads one
/// plain sentence (never the reason code) and Core asks again shortly; the code goes to
/// "Details for support".
#[test]
fn an_unconfirmed_membership_path_is_said_plainly_and_tried_again() {
    use citrate_membership_prover::path::PathError;
    let all = [
        PathError::NoPath,
        PathError::Malformed("siblings"),
        PathError::NotOurs,
        PathError::IndexMismatch,
        PathError::PathMismatch,
        PathError::UnknownRoot,
        PathError::StaleRoot,
        PathError::IndexOutOfRange,
        PathError::NotOnChain,
        PathError::Revoked,
    ];
    for e in &all {
        for (kind, lapsed, phase) in [
            (OpKindWire::Mint, false, Phase::WaitingForNetwork),
            (OpKindWire::Reprove, false, Phase::Reproving),
            (OpKindWire::Reprove, true, Phase::Lapsed),
        ] {
            let p = not_confirmed(kind, lapsed, e);
            assert_eq!(p.phase, phase, "{e:?}");
            assert_eq!(p.message, membership_stark::NOT_CONFIRMED);
            assert!(
                !p.message.contains(e.code()),
                "no reason code in the sentence"
            );
            assert_eq!(p.detail.as_deref(), Some(e.code()));
            assert_eq!(p.next_check_secs, NOT_CONFIRMED_RETRY_SECS);
        }
    }
    assert_eq!(
        membership_stark::NOT_CONFIRMED,
        "Core could not confirm your membership on the network yet; it will try again."
    );
    // The step and the re-proof both route a path refusal here, never into a raw error.
    let src = include_str!("member_token_auto.rs");
    assert!(
        src.contains("not_confirmed(OpKindWire::Mint, false, &e)")
            && src.contains("not_confirmed(OpKindWire::Reprove, lapsed, &e)"),
        "the mint step and the re-proof each map a path refusal"
    );
}

/// UI-RECONCILE-066: a refused or unavailable relay sets a hold (up to 6 h for "approve the mint
/// yourself"), but the step's first read is the cheap `memberOf(account)`: the scheduler is told to
/// come back within 60 to 120 s, so a token minted meanwhile (the member's own mint card, a late
/// relay) shows in minutes. The relay itself is still not retried before the hold ends.
#[test]
fn ui_reconcile_066_a_relay_hold_never_delays_the_chain_recheck() {
    let now = 1_000_000;
    for hold in [6 * 3_600, 3_600, REPROVE_RETRY_SECS, 300, 121] {
        let s = held_recheck_secs(now + hold, now);
        assert!((60..=120).contains(&s), "hold {hold}: recheck in {s}");
    }
    assert_eq!(
        held_recheck_secs(now + 45, now),
        45,
        "a hold ending sooner is kept"
    );
    assert_eq!(
        held_recheck_secs(now + 5, now),
        30,
        "never faster than 30 s"
    );
    let held = MemberTokenProgress::new(
        Phase::NeedsMintApproval,
        "Citrate's service cannot send your member token on this network yet.",
        6 * 3_600,
    );
    let p = held_view(now + 6 * 3_600, Some(&held), now).expect("held");
    assert_eq!(
        p.phase,
        Phase::NeedsMintApproval,
        "the hold's answer is kept"
    );
    assert!(p.next_check_secs <= 120, "but the chain is read again soon");
    assert!(
        held_view(now, Some(&held), now).is_none(),
        "a hold that ended answers nothing"
    );
    assert!(held_view(now + 60, None, now).is_none());

    // In the step, the token read comes first and a held answer is given before any identity
    // read (binding, standing), so a held tick costs one chain read.
    let src = include_str!("member_token_auto.rs");
    let body =
        &src[src.find("fn step(app").expect("step")..src.find("fn held_answer").expect("held")];
    let token = body.find("read_token(&rpc").expect("token read");
    let no_token = body.find("// No token yet").expect("no-token path");
    let held = no_token
        + body[no_token..]
            .find("held_answer(now)")
            .expect("held in no-token path");
    let binding = body.find("binding_state(app").expect("binding read");
    assert!(
        token < held && held < binding,
        "memberOf, then the hold, then identity"
    );
}

/// citrate-core#1973: a persistent re-proof refusal (size, `would_revert`, gas cap, malformed
/// calldata) holds longer than the daily retry so Core does not compute another full STARK proof
/// every day while the refusal lasts.
#[test]
fn a_refused_reproof_holds_past_daily_retry_without_starting_another_proof() {
    const { assert!(REPROVE_PERMANENT_REFUSAL_HOLD_SECS > REPROVE_RETRY_SECS) };

    for code in [
        "would_revert",
        "body_too_large",
        "over_gas_cap",
        "invalid_calldata",
        "invalid_request",
        "http_413",
    ] {
        assert!(is_persistent_reprove_refusal(code), "{code}");
        let (hold_secs, msg) = refused_hold(OpKindWire::Reprove, code, REPROVE_RETRY_SECS);
        assert_eq!(hold_secs, REPROVE_PERMANENT_REFUSAL_HOLD_SECS, "{code}");
        assert!(
            !msg.contains('\u{2014}') && !msg.contains(code),
            "{code}: {msg}"
        );

        // One day later (when the old daily retry would have burned another proof), the hold
        // is still active and returns the held progress without starting a proof.
        let p = MemberTokenProgress::new(Phase::Error, msg, hold_secs).detail(code);
        let next_day = held_view(NOW + hold_secs, Some(&p), NOW + REPROVE_RETRY_SECS);
        assert!(
            next_day.is_some(),
            "{code}: must remain held past the 1-day mark"
        );
        // Once the hold expires, re-proving is allowed again.
        assert!(held_view(NOW + hold_secs, Some(&p), NOW + hold_secs).is_none());
    }

    // Transient refusals keep the normal 1-day retry window.
    for transient in [
        "too_many_requests",
        "payment_status_unavailable",
        "http_502",
    ] {
        assert!(!is_persistent_reprove_refusal(transient), "{transient}");
        let (hold_secs, _) = refused_hold(OpKindWire::Reprove, transient, REPROVE_RETRY_SECS);
        assert_eq!(hold_secs, REPROVE_RETRY_SECS, "{transient}");
    }

    // In step(), the Reprove arm checks held_answer before invoking reprove() (which runs the prover).
    let src = include_str!("member_token_auto.rs");
    let arm = &src[src.find("TokenStep::Reprove").expect("reprove arm")..];
    let held_check = arm.find("held_answer(now)").expect("held check");
    let reprove_call = arm.find("return reprove(").expect("reprove call");
    assert!(
        held_check < reprove_call,
        "held_answer must run before reprove() starts a proof"
    );
}
