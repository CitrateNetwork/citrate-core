// created: 2026-12-15 | branch: feat/v60-l0-wp10k-signing-door-account-rule
// author: Larry Klosowski (L0 lane; Claude Fable 5.2)
// status: active
// The account rule the signing door applies, from the network profile (C1801-2).
use super::*;
use crate::network_profile::{active, profile};
use citrate_core_kit::pq_network::{check_transaction, parse_address, NOT_ON_NETWORK};

/// The shipped network publishes a post-quantum account stack: the rule admits a single-key
/// transaction only as a zero-value call to that stack's factory or EntryPoint.
#[test]
fn the_shipped_network_admits_a_single_key_transaction_only_to_its_account_stack() {
    let active = active().expect("the active profile");
    let pq = active
        .pq_accounts
        .as_ref()
        .expect("the shipped network has a PQ account stack");
    let rule = account_rule_of(active);
    let (entry_point, factory) = (
        parse_address(&pq.entry_point).expect("entry point"),
        parse_address(&pq.factory).expect("factory"),
    );
    assert_eq!(
        rule,
        AccountRule::PqAccounts {
            entry_point,
            factory
        }
    );
    assert_eq!(check_transaction(Some(&rule), Some(&factory), 0), Ok(()));
    assert_eq!(
        check_transaction(Some(&rule), Some(&entry_point), 0),
        Ok(())
    );
    // The paymaster and the account implementation are not places a single key may call.
    for other in [&pq.paymaster, &pq.implementation] {
        let to = parse_address(other).expect("address");
        assert_eq!(
            check_transaction(Some(&rule), Some(&to), 0),
            Err(NOT_ON_NETWORK)
        );
    }
    assert_eq!(
        check_transaction(Some(&rule), Some(&[0x35; 20]), 1),
        Err(NOT_ON_NETWORK)
    );
    assert_eq!(check_transaction(Some(&rule), None, 0), Err(NOT_ON_NETWORK));
}

/// An earlier network without the stack keeps single-key accounts.
#[test]
fn a_network_without_a_pq_account_stack_keeps_single_key_accounts() {
    let old = profile("r1007").expect("a known profile");
    assert!(old.pq_accounts.is_none());
    assert_eq!(account_rule_of(old), AccountRule::SingleKey);
}

/// A stack address that does not parse is unknown (no transaction is signed), never single-key.
#[test]
fn a_malformed_stack_address_signs_nothing() {
    let mut p = active().expect("the active profile").clone();
    let pq = p.pq_accounts.as_mut().expect("stack");
    pq.factory = "0x1234".into();
    assert_eq!(account_rule_of(&p), AccountRule::Unknown);
}

/// The app installs the rule at startup, beside the network gate and before the builder.
#[test]
fn the_app_installs_the_account_rule_beside_the_network_gate() {
    let lib = include_str!("../../lib.rs");
    let gate = lib
        .find("network_profile::install_network_gate();")
        .expect("network gate");
    let rule = lib
        .find("lanes::l0::account_rule::install();")
        .expect("account rule");
    let builder = lib.find("tauri::Builder::default()").expect("builder");
    assert!(
        gate < rule && rule < builder,
        "installed before anything can sign"
    );
}
