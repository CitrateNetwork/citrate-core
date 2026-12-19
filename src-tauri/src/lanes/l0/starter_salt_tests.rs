//! Tests for the starter SALT claim client: identity's answers are read strictly, every state has
//! its own honest sentence, and a failed call is an error sentence, never a default state.

use super::*;
use crate::oidc::AuthError;

const AMOUNT: &str = "25000000000000000000";
const ACCOUNT: &str = "0xa000000000000000000000000000000000000001";
const TX: &str = "0x1111111111111111111111111111111111111111111111111111111111111111";

fn body(state: &str, extra: &str) -> String {
    format!(r#"{{"state":"{state}","amountWei":"{AMOUNT}"{extra}}}"#)
}

#[test]
fn salt_text_is_exact() {
    assert_eq!(salt_text(AMOUNT), "25");
    assert_eq!(salt_text("1500000000000000000"), "1.5");
    assert_eq!(salt_text("1"), "0.000000000000000001");
    assert_eq!(salt_text("110000000000000000000"), "110");
    assert_eq!(salt_text("1000000000000000000000"), "1000");
}

#[test]
fn eligible_offers_the_claim_and_names_the_amount() {
    let v = read_view(&body("eligible", "")).expect("view");
    assert_eq!(v.state, StarterState::Eligible);
    assert!(v.can_claim);
    assert_eq!(v.amount_wei.as_deref(), Some(AMOUNT));
    assert!(v.message.contains("25 SALT"));
    assert!(v.message.contains("for testing the network"));
    assert!(v.message.contains("once per verified member"));
}

#[test]
fn only_eligible_offers_the_claim() {
    for s in [
        "not_verified",
        "no_account",
        "account_not_active",
        "not_member",
        "pending",
        "refused",
        "paused",
        "empty",
    ] {
        let v = read_view(&body(s, "")).expect(s);
        assert!(!v.can_claim, "{s} must not offer the claim");
        assert!(!v.message.is_empty());
    }
    let sent = read_view(&body("sent", &format!(r#","txHash":"{TX}""#))).expect("sent");
    assert!(!sent.can_claim);
}

#[test]
fn not_a_member_yet_says_to_mint_first() {
    for s in ["no_account", "account_not_active", "not_member"] {
        let v = read_view(&body(s, &format!(r#","account":"{ACCOUNT}""#))).expect(s);
        assert!(
            v.message.contains("Mint your membership first"),
            "{s}: {}",
            v.message
        );
    }
    assert_eq!(
        read_view(&body("not_member", "")).expect("view").state,
        StarterState::NotMember
    );
}

#[test]
fn each_verification_reason_has_its_own_sentence() {
    let mut seen = std::collections::BTreeSet::new();
    for r in [
        "kyc_not_verified",
        "kyc_expired",
        "not_adult",
        "no_person",
        "person_revoked",
    ] {
        let v = read_view(&body("not_verified", &format!(r#","reason":"{r}""#))).expect(r);
        assert_eq!(v.state, StarterState::NotVerified);
        assert_eq!(v.reason.as_deref(), Some(r));
        seen.insert(v.message);
    }
    assert_eq!(seen.len(), 5);
    // An unknown reason is dropped, and the generic sentence is used.
    let v = read_view(&body("not_verified", r#","reason":"<script>""#)).expect("view");
    assert_eq!(v.reason, None);
    assert!(v.message.contains("not current"));
}

#[test]
fn pending_says_why_it_waits() {
    let plain = read_view(&body("pending", &format!(r#","account":"{ACCOUNT}""#))).expect("view");
    assert!(plain.message.contains("on its way"));
    assert_eq!(plain.account.as_deref(), Some(ACCOUNT));
    let q = |r: &str| {
        read_view(&body("pending", &format!(r#","reason":"{r}""#)))
            .expect("view")
            .message
    };
    assert!(q("daily_limit").contains("queue"));
    assert!(q("faucet_empty").contains("empty"));
    assert!(q("paused").contains("paused"));
    assert!(q("transient: Error").contains("on its way"));
}

#[test]
fn sent_names_the_amount_and_the_transaction() {
    let v = read_view(&body(
        "sent",
        &format!(r#","account":"{ACCOUNT}","txHash":"{TX}","userOpHash":"{TX}""#),
    ))
    .expect("view");
    assert_eq!(v.state, StarterState::Sent);
    assert_eq!(v.tx_hash.as_deref(), Some(TX));
    // Core says who paid and where it went; whether that is the account on this screen is the
    // Wallet's own comparison (StarterSaltCard).
    assert!(v.message.contains("Citrate sent 25 SALT"));
    assert!(v
        .message
        .contains("member account it has on record for you"));
    assert!(!v.message.contains("You received"));
    // "sent" without a transaction is not believed.
    assert!(read_view(&body("sent", "")).is_err());
}

#[test]
fn refused_already_claimed_and_manual_check_differ() {
    let other = read_view(&body("refused", r#","reason":"person_has_other_account""#)).expect("v");
    assert!(other.message.contains("already requested"));
    assert!(other.message.contains("once per verified member"));
    for r in ["reverted", "executed_unconfirmed", "too_many_attempts"] {
        let v = read_view(&body("refused", &format!(r#","reason":"{r}""#))).expect(r);
        assert!(v.message.contains("Contact support"), "{r}");
        assert!(v.message.contains("not be sent automatically"), "{r}");
    }
}

#[test]
fn paused_and_empty_are_their_own_states() {
    let p = read_view(&body("paused", "")).expect("paused");
    assert_eq!(p.state, StarterState::Paused);
    assert!(p.message.contains("paused"));
    let e = read_view(&body("empty", "")).expect("empty");
    assert_eq!(e.state, StarterState::Empty);
    assert!(e.message.contains("faucet is empty"));
}

#[test]
fn a_malformed_answer_is_an_error_not_a_guess() {
    for bad in [
        "",
        "not json",
        "{}",
        r#"{"state":"eligible"}"#,
        r#"{"state":"eligible","amountWei":25}"#,
        r#"{"state":"eligible","amountWei":"0"}"#,
        r#"{"state":"eligible","amountWei":"025"}"#,
        r#"{"state":"eligible","amountWei":"-1"}"#,
        r#"{"state":"eligible","amountWei":"2.5e19"}"#,
        r#"{"state":"eligible","amountWei":"1111111111111111111111111111111111111111"}"#,
        r#"{"state":"rich","amountWei":"1"}"#,
        r#"{"state":"pending","amountWei":"1","account":"0x1234"}"#,
        r#"{"state":"pending","amountWei":"1","account":5}"#,
        r#"{"state":"sent","amountWei":"1","txHash":"0xzz"}"#,
    ] {
        let e = read_view(bad).expect_err(bad);
        assert!(e.contains("does not understand"), "{bad}: {e}");
    }
}

#[test]
fn the_view_serialises_in_camel_case() {
    let v = read_view(&body(
        "sent",
        &format!(r#","account":"{ACCOUNT}","txHash":"{TX}""#),
    ))
    .expect("view");
    let j = serde_json::to_value(&v).expect("json");
    assert_eq!(j["state"], "sent");
    assert_eq!(j["amountWei"], AMOUNT);
    assert_eq!(j["txHash"], TX);
    assert_eq!(j["canClaim"], false);
    let n =
        serde_json::to_value(read_view(&body("account_not_active", "")).expect("v")).expect("j");
    assert_eq!(n["state"], "accountNotActive");
}

#[test]
fn status_reads_the_route_and_reports_not_offered_as_a_state() {
    let mut asked = Vec::new();
    let v = status_with(|p| {
        asked.push(p.to_string());
        Ok(body("eligible", ""))
    })
    .expect("view");
    assert_eq!(asked, vec![STARTER_PATH.to_string()]);
    assert!(v.can_claim);
    for status in [503, 404] {
        let v = status_with(|_| Err(AuthError::Rejected(status))).expect("state");
        assert_eq!(v.state, StarterState::Unavailable);
        assert!(!v.can_claim);
        assert_eq!(v.amount_wei, None);
        assert!(v.message.contains("not available"));
    }
}

#[test]
fn claim_posts_an_empty_body_and_never_an_address_or_amount() {
    let mut sent = Vec::new();
    let v = claim_with(|p, b| {
        sent.push((p.to_string(), b.to_string()));
        Ok(body("pending", &format!(r#","account":"{ACCOUNT}""#)))
    })
    .expect("view");
    assert_eq!(sent, vec![(STARTER_PATH.to_string(), "{}".to_string())]);
    assert_eq!(v.state, StarterState::Pending);
}

#[test]
fn a_claim_answer_that_recorded_nothing_is_refused() {
    let e = claim_with(|_, _| Ok(body("eligible", ""))).expect_err("not recorded");
    assert!(e.contains("did not record"));
    // Honest states pass through a claim unchanged.
    for s in ["paused", "empty", "not_member", "refused"] {
        assert!(claim_with(|_, _| Ok(body(s, ""))).is_ok(), "{s}");
    }
    assert_eq!(
        claim_with(|_, _| Err(AuthError::Rejected(503)))
            .expect("state")
            .state,
        StarterState::Unavailable
    );
}

#[test]
fn failures_are_plain_sentences_and_never_a_state() {
    let s = |e: AuthError, posted: bool| {
        if posted {
            claim_with(|_, _| Err(e)).expect_err("error")
        } else {
            status_with(|_| Err(e)).expect_err("error")
        }
    };
    assert!(s(AuthError::NotSignedIn, true).contains("Sign in to your Citrate identity first"));
    assert!(s(AuthError::Unauthorized, false).contains("sign-in has expired"));
    assert!(s(AuthError::Rejected(401), true).contains("sign-in has expired"));
    assert!(s(AuthError::Network, false).contains("could not reach"));
    assert!(s(AuthError::Rejected(403), true).contains("Update Citrate Core"));
    assert!(s(AuthError::Rejected(429), true).contains("never paid twice"));
    assert!(s(AuthError::Rejected(429), false).contains("nothing needs to be redone"));
    assert!(s(AuthError::Rejected(502), true).contains("asking again is safe"));
    assert!(!s(AuthError::Rejected(502), false).contains("asking again"));
    // Any other answer is a plain sentence; the status stays in the log.
    assert!(s(AuthError::Rejected(500), false).contains("could not answer"));
    assert!(!s(AuthError::Rejected(500), false).contains("500"));
}

#[test]
fn the_copy_makes_no_promise_about_worth_or_earnings() {
    let mut all = String::new();
    for s in [
        "eligible",
        "not_verified",
        "no_account",
        "account_not_active",
        "not_member",
        "pending",
        "refused",
        "paused",
        "empty",
    ] {
        all.push_str(&read_view(&body(s, "")).expect(s).message);
    }
    all.push_str(
        &read_view(&body("sent", &format!(r#","txHash":"{TX}""#)))
            .expect("sent")
            .message,
    );
    let lower = all.to_lowercase();
    for word in [
        "reward",
        "earn",
        "worth",
        "price",
        "value",
        "free money",
        "airdrop",
        "profit",
        "\u{2014}",
    ] {
        assert!(!lower.contains(word), "copy must not say {word:?}");
    }
}

#[test]
fn no_failure_sentence_carries_a_code() {
    let all: [fn() -> AuthError; 11] = [
        || AuthError::Rejected(400),
        || AuthError::Rejected(409),
        || AuthError::Rejected(418),
        || AuthError::Rejected(500),
        || AuthError::Rejected(504),
        || AuthError::Custody,
        || AuthError::Timeout,
        || AuthError::TokenExchange,
        || AuthError::IdTokenInvalid,
        || AuthError::StateMismatch,
        || AuthError::Unavailable,
    ];
    for posted in [false, true] {
        for make in all {
            let e = make();
            let label = format!("{e:?}");
            let m = starter_error(e, posted);
            assert!(!m.bytes().any(|b| b.is_ascii_digit()), "{label}: {m}");
            for raw in ["auth:", "HTTP", "internal", "authority", "id_token"] {
                assert!(!m.contains(raw), "{label} says {raw:?}: {m}");
            }
            assert!(m.ends_with('.'), "{label}: {m}");
            assert_eq!(
                m.contains("never paid twice"),
                posted,
                "{label}: a claim that failed says a repeat is safe"
            );
        }
    }
}

#[test]
fn a_refusal_for_a_member_side_reason_gets_the_member_side_sentence() {
    let refused = |r: &str| read_view(&body("refused", &format!(r#","reason":"{r}""#))).expect(r);
    for (reason, state) in [
        ("no_account", "no_account"),
        ("account_not_active", "account_not_active"),
        ("not_member", "not_member"),
    ] {
        let v = refused(reason);
        assert_eq!(v.state, StarterState::Refused);
        assert_eq!(v.reason.as_deref(), Some(reason));
        assert_eq!(v.message, read_view(&body(state, "")).expect(state).message);
        assert!(v.message.contains("Mint your membership first"), "{reason}");
        assert!(!v.message.contains("manual check"), "{reason}");
    }
    for reason in [
        "kyc_not_verified",
        "kyc_expired",
        "not_adult",
        "no_person",
        "person_revoked",
    ] {
        let v = refused(reason);
        assert_eq!(v.reason.as_deref(), Some(reason));
        let same = read_view(&body("not_verified", &format!(r#","reason":"{reason}""#)))
            .expect(reason)
            .message;
        assert_eq!(v.message, same);
        assert!(!v.message.contains("manual check"), "{reason}");
        assert!(!v.can_claim);
    }
    // A refusal Citrate has to look at keeps the support sentence.
    assert!(refused("reverted").message.contains("manual check"));
    assert!(read_view(&body("refused", ""))
        .expect("v")
        .message
        .contains("manual check"));
}

#[test]
fn a_busy_sender_is_queued_and_an_unknown_reason_is_never_shown() {
    let q = |r: &str| read_view(&body("pending", &format!(r#","reason":"{r}""#))).expect("view");
    let busy = q("sponsor_busy");
    assert_eq!(busy.reason.as_deref(), Some("sponsor_busy"));
    assert!(busy.message.contains("Your request is recorded"));
    assert!(busy.message.contains("sent later"));
    assert!(!busy.message.contains("sponsor"));
    for state in ["pending", "refused", "not_verified", "paused"] {
        let v = read_view(&body(state, r#","reason":"zz_new_code_17""#)).expect(state);
        assert_eq!(v.reason, None);
        assert!(!v.message.contains("zz_new_code_17"), "{state}");
        assert!(!v.message.is_empty());
    }
}

#[test]
fn the_sentences_name_the_account_on_record_not_this_screen() {
    let acct = format!(r#","account":"{ACCOUNT}""#);
    for s in ["eligible", "pending"] {
        let v = read_view(&body(s, &acct)).expect(s);
        assert!(
            v.message
                .contains("the member account Citrate has on record for you"),
            "{s}: {}",
            v.message
        );
        assert!(!v.message.contains("to your member account"), "{s}");
        assert_eq!(v.account.as_deref(), Some(ACCOUNT));
    }
}

// ---- FAUCET-064: daily mode (identity FAUCET_STARTER_PERIOD=daily) ----

const NEXT: &str = "2026-12-19T09:30:00.000Z";

#[test]
fn a_daily_answer_is_read_as_daily_and_the_once_answer_stays_as_it_was() {
    let once = read_view(&body("eligible", "")).expect("once");
    assert!(!once.daily);
    assert_eq!(once.next_eligible_at, None);
    let daily = read_view(&body("eligible", r#","period":"daily""#)).expect("daily");
    assert!(daily.daily);
    assert!(daily.can_claim);
    assert!(daily.message.contains("25 SALT"));
    assert!(daily.message.contains("once a day"));
    assert!(!daily.message.contains("once per verified member"));
    // "once" said out loud is the default mode.
    assert!(
        !read_view(&body("eligible", r#","period":"once""#))
            .expect("o")
            .daily
    );
}

#[test]
fn a_daily_payment_names_when_the_next_claim_opens() {
    let v = read_view(&body(
        "sent",
        &format!(r#","txHash":"{TX}","period":"daily","nextEligibleAt":"{NEXT}""#),
    ))
    .expect("sent");
    assert!(v.daily);
    assert_eq!(v.next_eligible_at.as_deref(), Some(NEXT));
    assert!(!v.can_claim);
    assert!(v.message.contains("once a day"));
    assert!(!v.message.contains("once per verified member"));
    let j = serde_json::to_value(&v).expect("json");
    assert_eq!(j["daily"], true);
    assert_eq!(j["nextEligibleAt"], NEXT);
}

#[test]
fn the_next_time_is_normalised_to_utc_and_a_malformed_one_is_an_error() {
    let v = read_view(&body(
        "sent",
        &format!(
            r#","txHash":"{TX}","period":"daily","nextEligibleAt":"2026-12-19T10:30:00+01:00""#
        ),
    ))
    .expect("offset");
    assert_eq!(v.next_eligible_at.as_deref(), Some(NEXT));
    for bad in [
        r#","period":"weekly""#,
        r#","period":1"#,
        r#","period":"daily","nextEligibleAt":"tomorrow""#,
        r#","period":"daily","nextEligibleAt":1734600000000"#,
    ] {
        let e = read_view(&body("sent", &format!(r#","txHash":"{TX}"{bad}"#))).expect_err(bad);
        assert!(e.contains("does not understand"), "{bad}: {e}");
    }
}

#[test]
fn daily_sentences_name_daily_salt_and_promise_nothing() {
    let mut all = String::new();
    for s in [
        "eligible",
        "not_verified",
        "no_account",
        "account_not_active",
        "not_member",
        "pending",
        "refused",
        "paused",
        "empty",
    ] {
        all.push_str(
            &read_view(&body(s, r#","period":"daily""#))
                .expect(s)
                .message,
        );
    }
    let pending = read_view(&body("pending", r#","period":"daily""#)).expect("p");
    assert!(
        pending.message.contains("daily SALT"),
        "{}",
        pending.message
    );
    let other = read_view(&body(
        "refused",
        r#","period":"daily","reason":"person_has_other_account""#,
    ))
    .expect("r");
    assert!(
        !other.message.contains("once per verified member"),
        "{}",
        other.message
    );
    let lower = all.to_lowercase();
    for word in [
        "reward",
        "earn",
        "worth",
        "price",
        "value",
        "free money",
        "airdrop",
        "profit",
        "\u{2014}",
    ] {
        assert!(!lower.contains(word), "copy must not say {word:?}");
    }
}
