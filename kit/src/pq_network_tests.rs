// created: 2026-12-15 | branch: feat/v60-l0-wp10k-signing-door-account-rule
// author: Larry Klosowski (L0 lane; Claude Fable 5.2)
// status: active
// The account rule on its own. The signing door's use of it: ceremony_account_rule_tests.rs.
use super::*;

const EP: &str = "0x0000000071727de22e5e9d8baf0edac6f37da032";
const FACTORY: &str = "0x00000000000000000000000000000000000f0001";
const OTHER: [u8; 20] = [0x35; 20];

fn pq() -> AccountRule {
    pq_accounts_rule(EP, FACTORY)
}

#[test]
fn with_no_rule_or_a_single_key_network_nothing_is_refused() {
    for rule in [None, Some(AccountRule::SingleKey)] {
        assert_eq!(check_transaction(rule.as_ref(), Some(&OTHER), 7), Ok(()));
        assert_eq!(check_transaction(rule.as_ref(), None, 0), Ok(()));
    }
}

#[test]
fn on_a_pq_accounts_network_only_a_zero_value_call_to_the_factory_or_the_entry_point_is_signed() {
    let rule = pq();
    let (ep, factory) = (parse_address(EP).unwrap(), parse_address(FACTORY).unwrap());
    assert_eq!(check_transaction(Some(&rule), Some(&ep), 0), Ok(()));
    assert_eq!(check_transaction(Some(&rule), Some(&factory), 0), Ok(()));
    // Value to either, any other address, and a contract creation are refused.
    assert_eq!(
        check_transaction(Some(&rule), Some(&ep), 1),
        Err(NOT_ON_NETWORK)
    );
    assert_eq!(
        check_transaction(Some(&rule), Some(&factory), 1),
        Err(NOT_ON_NETWORK)
    );
    assert_eq!(
        check_transaction(Some(&rule), Some(&OTHER), 0),
        Err(NOT_ON_NETWORK)
    );
    assert_eq!(
        check_transaction(Some(&rule), Some(&OTHER), 1),
        Err(NOT_ON_NETWORK)
    );
    assert_eq!(check_transaction(Some(&rule), None, 0), Err(NOT_ON_NETWORK));
}

#[test]
fn an_unknown_network_signs_no_transaction() {
    let rule = AccountRule::Unknown;
    for to in [Some(&OTHER), None] {
        assert_eq!(check_transaction(Some(&rule), to, 0), Err(NETWORK_UNKNOWN));
    }
}

#[test]
fn a_malformed_or_zero_stack_address_is_unknown_not_single_key() {
    let zero = format!("0x{}", "0".repeat(40));
    for (e, f) in [
        ("", FACTORY),
        (EP, "0x1234"),
        (EP, "not an address"),
        (zero.as_str(), FACTORY),
        (EP, zero.as_str()),
        (&EP[2..], FACTORY),
    ] {
        assert_eq!(pq_accounts_rule(e, f), AccountRule::Unknown, "{e:?} {f:?}");
    }
    assert!(matches!(pq(), AccountRule::PqAccounts { .. }));
    // Address case does not matter.
    assert_eq!(
        pq_accounts_rule(&EP.to_uppercase().replace("0X", "0x"), FACTORY),
        pq()
    );
}

#[test]
fn the_member_sentences_say_what_happened_and_that_nothing_was_signed() {
    for s in [NOT_ON_NETWORK, NETWORK_UNKNOWN] {
        assert!(s.ends_with("Nothing was signed."), "{s}");
        assert!(!s.contains('\u{2014}'), "{s}");
    }
    assert!(NOT_ON_NETWORK.contains("not available on this network"));
}

#[test]
fn a_message_or_typed_data_intent_is_not_judged() {
    use crate::ceremony::{IntentKind, SignatureIntent};
    let rule = pq();
    for kind in [IntentKind::PersonalSign, IntentKind::TypedData] {
        let intent = SignatureIntent {
            origin: "local-user".into(),
            kind,
            chain_id: 40204,
            raw: "0x68656c6c6f".into(),
        };
        assert_eq!(check_intent(Some(&rule), &intent), Ok(()));
    }
}

#[test]
fn the_thread_rule_is_gone_when_its_guard_drops() {
    {
        let _g = rule_for_this_thread(AccountRule::Unknown);
        assert_eq!(account_rule(), Some(AccountRule::Unknown));
    }
    assert_ne!(account_rule(), Some(AccountRule::Unknown));
}
