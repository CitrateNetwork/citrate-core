// created: 2026-12-15 | branch: feat/v60-l0-wp10k-signing-door-account-rule
// author: Larry Klosowski (L0 lane; Claude Fable 5.2)
// status: active
// The network's account rule at the signer (pq_network): on a network with post-quantum accounts
// the ceremony signs a single-key transaction only where the network admits one, and refuses the
// rest before the key is used and before any RPC round trip. Uses the helpers of ceremony_tests.rs.

const AR_EP: &str = "0x0000000071727de22e5e9d8baf0edac6f37da032";
const AR_FACTORY: &str = "0x00000000000000000000000000000000000f0001";
const AR_OTHER: &str = "0x3535353535353535353535353535353535353535";

fn ar_pq() -> crate::pq_network::AccountRule {
    crate::pq_network::pq_accounts_rule(AR_EP, AR_FACTORY)
}

#[test]
fn account_rule_a_single_key_send_is_refused_at_the_signer_before_any_rpc() {
    let _rule = crate::pq_network::rule_for_this_thread(ar_pq());
    let (v, _p) = vault_with_wallet();
    let c = SignatureCeremony::new();
    // `request` itself never refuses (it signs nothing); the signer does.
    let view = c.request(tx_intent(&canonical_addr_lower(), AR_OTHER, "0x1"));
    let rpc = MockRpc::new(vec![]);
    let client = RpcClient::with_transport(rpc);
    let err = c
        .approve_and_broadcast(&v, &client, &view.id, false, bcfg(1))
        .expect_err("a single-key send is not signed on a network with post-quantum accounts");
    assert_eq!(
        err,
        CeremonyError::NotOnNetwork(crate::pq_network::NOT_ON_NETWORK.to_string())
    );
    assert_eq!(
        err.to_string(),
        format!("ceremony: {}", crate::pq_network::NOT_ON_NETWORK)
    );
    assert!(client.transport().requests.borrow().is_empty(), "no RPC round trip");
    // Single use holds: the request is consumed, not left to be approved again.
    assert_eq!(c.pending_count(), 0);
}

#[test]
fn account_rule_the_prepare_path_refuses_too_and_holds_nothing_signed() {
    let _rule = crate::pq_network::rule_for_this_thread(ar_pq());
    let (v, _p) = vault_with_wallet();
    let c = SignatureCeremony::new();
    let view = c.request(tx_intent(&canonical_addr_lower(), AR_OTHER, "0x0"));
    let client = RpcClient::with_transport(MockRpc::new(vec![]));
    let err = c
        .approve_and_sign(&v, &client, &view.id, false, 40204)
        .expect_err("refused");
    assert!(matches!(err, CeremonyError::NotOnNetwork(_)), "{err:?}");
    assert_eq!(c.prepared_len(), 0, "nothing signed is held for a send");
}

#[test]
fn account_rule_an_unknown_network_signs_no_transaction() {
    let _rule = crate::pq_network::rule_for_this_thread(crate::pq_network::AccountRule::Unknown);
    let (v, _p) = vault_with_wallet();
    let c = SignatureCeremony::new();
    let view = c.request(tx_intent(&canonical_addr_lower(), AR_EP, "0x0"));
    let client = RpcClient::with_transport(MockRpc::new(vec![]));
    let err = c
        .approve_and_broadcast(&v, &client, &view.id, false, bcfg(1))
        .expect_err("refused");
    assert_eq!(
        err,
        CeremonyError::NotOnNetwork(crate::pq_network::NETWORK_UNKNOWN.to_string())
    );
}

#[test]
fn account_rule_propose_checked_refuses_before_a_card_opens() {
    let _rule = crate::pq_network::rule_for_this_thread(ar_pq());
    let c = SignatureCeremony::new();
    let client = RpcClient::with_transport(MockRpc::new(vec![]));
    let err = propose_checked(&c, tx_intent(&canonical_addr_lower(), AR_OTHER, "0x1"), &client)
        .expect_err("refused at the proposal");
    assert!(err.contains("not available on this network"), "{err}");
    assert_eq!(c.pending_count(), 0, "no card opened");
}

#[test]
fn account_rule_a_zero_value_call_to_the_entry_point_or_the_factory_passes_the_rule() {
    let _rule = crate::pq_network::rule_for_this_thread(ar_pq());
    for to in [AR_EP, AR_FACTORY] {
        let (v, _p) = vault_with_wallet();
        let c = SignatureCeremony::new();
        let view = c.request(tx_intent(&canonical_addr_lower(), to, "0x0"));
        // No scripted answer: the first RPC read fails. Reaching it shows the rule let this through.
        let client = RpcClient::with_transport(MockRpc::new(vec![]));
        let err = c
            .approve_and_sign(&v, &client, &view.id, false, 40204)
            .expect_err("the unscripted RPC read fails");
        assert!(!matches!(err, CeremonyError::NotOnNetwork(_)), "{to}: {err:?}");
        assert!(!client.transport().requests.borrow().is_empty(), "{to}: went on to the RPC");
    }
}

#[test]
fn account_rule_a_single_key_network_and_a_process_with_no_rule_are_unchanged() {
    for rule in [None, Some(crate::pq_network::AccountRule::SingleKey)] {
        let _g = rule.map(crate::pq_network::rule_for_this_thread);
        let (v, _p) = vault_with_wallet();
        let c = SignatureCeremony::new();
        let view = c.request(tx_intent(&canonical_addr_lower(), AR_OTHER, "0x1"));
        let client = RpcClient::with_transport(MockRpc::new(vec![]));
        let err = c
            .approve_and_sign(&v, &client, &view.id, false, 40204)
            .expect_err("the unscripted RPC read fails");
        assert!(!matches!(err, CeremonyError::NotOnNetwork(_)), "{err:?}");
        assert!(!client.transport().requests.borrow().is_empty());
    }
}

#[test]
fn account_rule_a_message_is_still_signed_on_a_pq_accounts_network() {
    let _rule = crate::pq_network::rule_for_this_thread(ar_pq());
    let (v, _p) = vault_with_wallet();
    let c = SignatureCeremony::new();
    let view = c.request(SignatureIntent {
        origin: "local-user".to_string(),
        kind: IntentKind::PersonalSign,
        chain_id: 40204,
        raw: "0x68656c6c6f".to_string(),
    });
    assert!(c.approve(&v, &view.id, false).is_ok());
}

#[test]
fn account_rule_refusal_reads_as_not_submitted() {
    let e = broadcast_err_str(CeremonyError::NotOnNetwork(
        crate::pq_network::NOT_ON_NETWORK.to_string(),
    ));
    assert_eq!(
        e,
        format!("not submitted: ceremony: {}", crate::pq_network::NOT_ON_NETWORK)
    );
}

// C1810-1: the rule is judged before the sender check, which reads the vault to derive the
// wallet address. So on a locked vault, with a `from` named, the answer is still the network's,
// and nothing in the vault is read for a transaction the network would not take.
#[test]
fn account_rule_refuses_before_the_vault_is_read_on_a_locked_vault() {
    let _rule = crate::pq_network::rule_for_this_thread(ar_pq());
    let (v, _p) = vault_with_wallet();
    let c = SignatureCeremony::new();
    let from = canonical_addr_lower();
    v.lock();
    for approve in [true, false] {
        let view = c.request(tx_intent(&from, AR_OTHER, "0x1"));
        let client = RpcClient::with_transport(MockRpc::new(vec![]));
        let err = if approve {
            c.approve_and_broadcast(&v, &client, &view.id, false, bcfg(1))
                .expect_err("refused")
        } else {
            c.approve_and_sign(&v, &client, &view.id, false, 40204)
                .map(|_| ())
                .expect_err("refused")
        };
        assert_eq!(
            err,
            CeremonyError::NotOnNetwork(crate::pq_network::NOT_ON_NETWORK.to_string()),
            "the network's answer comes first, not the vault's"
        );
        assert!(client.transport().requests.borrow().is_empty());
    }
    // Control: where the rule lets a transaction through, the locked vault is what answers.
    let view = c.request(tx_intent(&from, AR_EP, "0x0"));
    let client = RpcClient::with_transport(MockRpc::new(vec![]));
    let err = c
        .approve_and_sign(&v, &client, &view.id, false, 40204)
        .map(|_| ())
        .expect_err("the locked vault refuses");
    assert!(
        matches!(err, CeremonyError::NoWallet | CeremonyError::VaultLocked),
        "{err:?}"
    );
}

/// The source order holds it: the rule is checked before `wallet::address` in `sign_consumed`.
#[test]
fn account_rule_check_sits_above_the_sender_check_in_the_source() {
    let src = include_str!("ceremony.rs");
    let body = src
        .split("fn sign_consumed<T: crate::rpc::RpcTransport>(")
        .nth(1)
        .expect("sign_consumed");
    let rule = body
        .find("crate::pq_network::check_transaction(")
        .expect("the rule check");
    let sender = body.find("wallet::address(vault)").expect("the sender check");
    let network = body.find("rpc.verify_network(expected)").expect("K6");
    assert!(rule < sender && sender < network);
}
