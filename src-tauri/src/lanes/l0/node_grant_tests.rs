// L0-WP28a: the TOK1B node grant read. A scripted transport stands in for the chain RPC in tests
// only; production reads `RpcClient::citrate()`.
use super::*;
use crate::rpc::{RpcClient, RpcError, RpcTransport};
use serde_json::Value as JsonValue;
use std::cell::RefCell;
use std::collections::VecDeque;

struct Scripted {
    requests: RefCell<Vec<JsonValue>>,
    responses: RefCell<VecDeque<JsonValue>>,
}
impl Scripted {
    fn new(responses: Vec<JsonValue>) -> Self {
        Scripted {
            requests: RefCell::new(Vec::new()),
            responses: RefCell::new(responses.into_iter().collect()),
        }
    }
}
impl RpcTransport for Scripted {
    fn call(&self, body: JsonValue) -> std::result::Result<JsonValue, RpcError> {
        self.requests.borrow_mut().push(body);
        self.responses
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| RpcError::Transport("scripted: no response left".into()))
    }
}

const SBT: &str = "0xb35848ea81b1070849641d382b6052b486c7ad3c";
const POOL: &str = "0xb5033704675414a784e0b82a4d8dba7e18b635cb";
const REGISTRY: &str = "0x00076bab33b52ea8423d14074c5e26e9cf3c80b4";
const ACCOUNT: &str = "0x9858EfFD232B4033E47d90003D41EC34EcaEda94";
const SALT: u128 = 1_000_000_000_000_000_000;

fn word(n: u128) -> String {
    format!("{n:064x}")
}
fn addr_word(a: &str) -> String {
    format!("{:0>64}", a.trim_start_matches("0x").to_ascii_lowercase())
}
fn ok(words: &[String]) -> JsonValue {
    serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": format!("0x{}", words.concat()) })
}
/// The chain's sealed wiring as it answers on the live network: the token names the registry, the
/// registry names the pool, the pool names the token back. Followed by `rest`.
fn wired(rest: Vec<JsonValue>) -> Vec<JsonValue> {
    let mut v = vec![
        ok(&[addr_word(REGISTRY)]),
        ok(&[addr_word(POOL)]),
        ok(&[addr_word(SBT)]),
    ];
    v.extend(rest);
    v
}
fn selector(sig: &str) -> [u8; 4] {
    use sha3::{Digest, Keccak256};
    let h = Keccak256::digest(sig.as_bytes());
    [h[0], h[1], h[2], h[3]]
}
fn sent(t: &Scripted, i: usize) -> (String, String) {
    let r = &t.requests.borrow()[i];
    assert_eq!(r["method"], "eth_call");
    (
        r["params"][0]["to"].as_str().unwrap_or_default().to_string(),
        r["params"][0]["data"].as_str().unwrap_or_default().to_string(),
    )
}

#[test]
fn selectors_are_the_keccak_of_the_contract_signatures() {
    assert_eq!(MEMBER_OF_SELECTOR, selector("memberOf(address)"));
    assert_eq!(BOND_OF_SELECTOR, selector("bondOf(uint256)"));
    assert_eq!(BOND_REQUIREMENT_SELECTOR, selector("bondRequirement()"));
    assert_eq!(SLASHER_SELECTOR, selector("slasher()"));
    assert_eq!(GRANT_POOL_SELECTOR, selector("grantPool()"));
    assert_eq!(ELIGIBILITY_SELECTOR, selector("eligibility()"));
    assert_eq!(STAKE_OF_SELECTOR, selector("stakeOf(uint256)"));
}

/// A network whose profile names no membership contract (r1007): nothing is sent to the network
/// and the answer says why.
#[test]
fn a_network_without_the_membership_contract_reads_nothing_and_says_so() {
    let rpc = RpcClient::with_transport(Scripted::new(vec![]));
    let got = read_node_grant(&rpc, None, ACCOUNT).expect("an honest answer, not an error");
    assert!(!got.available);
    assert_eq!(got.reason.as_deref(), Some(NOT_ON_NETWORK));
    assert_eq!(got.bond_status, BondStatus::None);
    assert_eq!(got.granted_wei, "0");
    assert!(rpc.transport().requests.borrow().is_empty(), "no call may be sent");
}

/// The pool is found through the chain's own wiring and must name the membership contract back.
/// A registry with no pool, or a pool that names another token, is an error, never "no grant".
#[test]
fn the_pool_is_found_through_the_registry_and_must_name_the_token_back() {
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(0), word(0), word(0)]),
        ok(&[word(200 * SALT)]),
    ])));
    let got = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect("reads");
    assert_eq!(got.pool.as_deref(), Some(POOL));
    let t = rpc.transport();
    assert_eq!(sent(t, 0), (SBT.to_string(), format!("0x{}", hex::encode(selector("slasher()")))));
    assert_eq!(sent(t, 1), (REGISTRY.to_string(), format!("0x{}", hex::encode(selector("grantPool()")))));
    assert_eq!(sent(t, 2), (POOL.to_string(), format!("0x{}", hex::encode(selector("eligibility()")))));

    // The registry names no pool.
    let rpc = RpcClient::with_transport(Scripted::new(vec![ok(&[addr_word(REGISTRY)]), ok(&[word(0)])]));
    let err = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect_err("fails closed");
    assert!(err.to_string().contains("ValidatorRegistryV2.grantPool is the zero address"), "{err}");

    // The pool names another membership contract.
    let other = "0x1111111111111111111111111111111111111111";
    let rpc = RpcClient::with_transport(Scripted::new(vec![
        ok(&[addr_word(REGISTRY)]),
        ok(&[addr_word(POOL)]),
        ok(&[addr_word(other)]),
    ]));
    let err = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect_err("fails closed");
    assert!(matches!(err, NodeGrantError::Decode(_)), "{err:?}");
    assert!(err.to_string().contains(other), "{err}");
    assert_eq!(rpc.transport().requests.borrow().len(), 3, "memberOf is not asked of an unproven pool's token");

    // A malformed profile address is refused before any read.
    let rpc = RpcClient::with_transport(Scripted::new(vec![]));
    assert!(matches!(read_node_grant(&rpc, Some("0x12"), ACCOUNT), Err(NodeGrantError::BadAddress(_))));
    assert!(rpc.transport().requests.borrow().is_empty());
}

/// The live TOK1B shape today: the account holds no membership token, so memberOf answers three
/// zero words. After the wiring, two reads (memberOf, bondRequirement), no bondOf, and "no grant", with the grant
/// size as the pool reports it.
#[test]
fn an_account_with_no_membership_token_has_no_grant() {
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(0), word(0), word(0)]),
        ok(&[word(200 * SALT)]),
    ])));
    let got = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect("reads");
    assert!(got.available);
    assert_eq!(got.pool.as_deref(), Some(POOL));
    assert_eq!(got.token_id, None);
    assert_eq!(got.bond_status, BondStatus::None);
    assert_eq!(got.granted_wei, "0");
    assert_eq!(got.bond_requirement_wei, (200 * SALT).to_string());
    let t = rpc.transport();
    assert_eq!(t.requests.borrow().len(), 5);
    let (to, data) = sent(t, 3);
    assert_eq!(to, SBT);
    assert_eq!(
        data,
        format!("0x{}{}", hex::encode(selector("memberOf(address)")), addr_word(ACCOUNT)),
        "memberOf is asked about the member account, lowercased and left-padded"
    );
    let (to, data) = sent(t, 4);
    assert_eq!(to, POOL);
    assert_eq!(data, format!("0x{}", hex::encode(selector("bondRequirement()"))));
}

/// A member with a token but no grant yet: bondOf answers five zero words.
#[test]
fn a_member_without_a_grant_reads_none() {
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(7), word(1), word(1_900_000_000)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(0), word(0), word(0), word(0), word(0)]),
    ])));
    let got = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect("reads");
    assert_eq!(got.token_id.as_deref(), Some("7"));
    assert_eq!(got.member_status, 1);
    assert_eq!(got.bond_status, BondStatus::None);
    assert_eq!(got.granted_wei, "0");
    assert_eq!(got.bond_owner, None);
    let (to, data) = sent(rpc.transport(), 5);
    assert_eq!(to, POOL);
    assert_eq!(data, format!("0x{}{}", hex::encode(selector("bondOf(uint256)")), word(7)));
}

/// A granted member: the bond is read by token id and reported as granted, never as a balance.
#[test]
fn a_granted_member_reads_the_bond() {
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(7), word(1), word(1_900_000_000)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(1), addr_word(ACCOUNT), word(200 * SALT), word(5 * SALT), word(0)]),
    ])));
    let got = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect("reads");
    assert_eq!(got.bond_status, BondStatus::Active);
    assert_eq!(got.granted_wei, (200 * SALT).to_string());
    assert_eq!(got.own_stake_wei, (5 * SALT).to_string());
    assert_eq!(got.bond_owner.as_deref(), Some(ACCOUNT.to_ascii_lowercase().as_str()));
    assert_eq!(got.unbond_at, 0);
    let json = serde_json::to_value(&got).expect("serializes");
    assert_eq!(json["bondStatus"], "active");
    assert_eq!(json["grantedWei"], (200 * SALT).to_string());
    assert_eq!(json["tokenId"], "7");
}

#[test]
fn every_bond_status_of_the_contract_is_named() {
    for (n, want) in [
        (2u128, BondStatus::Unbonding),
        (3, BondStatus::Exited),
        (4, BondStatus::Suspended),
    ] {
        let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
            ok(&[word(7), word(1), word(0)]),
            ok(&[word(200 * SALT)]),
            ok(&[word(n), addr_word(ACCOUNT), word(200 * SALT), word(0), word(1_800_000_000)]),
        ])));
        let got = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect("reads");
        assert_eq!(got.bond_status, want);
        assert_eq!(got.unbond_at, 1_800_000_000);
    }
    // A status this version does not know is an error, not "none".
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(7), word(1), word(0)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(9), word(0), word(0), word(0), word(0)]),
    ])));
    assert!(matches!(
        read_node_grant(&rpc, Some(SBT), ACCOUNT),
        Err(NodeGrantError::Decode(_))
    ));
}

/// An address with no code answers "0x". That is never "no grant": it is an error that names the
/// contract.
#[test]
fn an_empty_answer_is_an_error_not_no_grant() {
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![ok(&[])])));
    let err = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect_err("fails closed");
    assert!(matches!(err, NodeGrantError::Decode(_)), "{err:?}");
    assert!(err.to_string().contains("MemberSBTv2.memberOf"), "{err}");

    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(7), word(1), word(0)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(1), word(0)]),
    ])));
    let err = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect_err("fails closed");
    assert!(err.to_string().contains("NodeGrantPool.bondOf"), "{err}");
}

#[test]
fn an_rpc_failure_is_an_error() {
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![])));
    assert!(matches!(
        read_node_grant(&rpc, Some(SBT), ACCOUNT),
        Err(NodeGrantError::Rpc(_))
    ));
}

#[test]
fn a_bad_account_is_refused_before_any_read() {
    for bad in ["", "0x1234", "not an address", "0xzz58effd232b4033e47d90003d41ec34ecaeda94"] {
        let rpc = RpcClient::with_transport(Scripted::new(wired(vec![])));
        assert!(matches!(
            read_node_grant(&rpc, Some(SBT), bad),
            Err(NodeGrantError::BadAddress(_))
        ));
        assert!(rpc.transport().requests.borrow().is_empty());
    }
}

/// A value beyond u128 is refused, never truncated.
#[test]
fn an_oversized_amount_is_refused() {
    let huge = "f".repeat(64);
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(7), word(1), word(0)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(1), addr_word(ACCOUNT), huge, word(0), word(0)]),
    ])));
    assert!(matches!(
        read_node_grant(&rpc, Some(SBT), ACCOUNT),
        Err(NodeGrantError::Decode(_))
    ));
}

/// UI-RECONCILE-066: the staked figure on TOK1B is `NodeGrantPool.stakeOf(tokenId)` (granted plus
/// self stake of an ACTIVE bond; the consensus weight's input), read after the bond. A failed
/// stakeOf read leaves the figure unread (`None`), never zero; no token reads no stake.
#[test]
fn ui_reconcile_066_the_staked_figure_is_the_pools_stake_of() {
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(1), word(1), word(1_900_000_000)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(1), addr_word(ACCOUNT), word(200 * SALT), word(0), word(0)]),
        ok(&[word(200 * SALT)]),
    ])));
    let got = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect("reads");
    assert_eq!(got.stake_wei.as_deref(), Some((200 * SALT).to_string().as_str()));
    let (to, data) = sent(rpc.transport(), 6);
    assert_eq!(to, POOL);
    assert_eq!(data, format!("0x{}{}", hex::encode(selector("stakeOf(uint256)")), word(1)));
    let json = serde_json::to_value(&got).expect("serializes");
    assert_eq!(json["stakeWei"], (200 * SALT).to_string());

    // stakeOf unanswered: the bond still reads, the stake is unread.
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(1), word(1), word(0)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(1), addr_word(ACCOUNT), word(200 * SALT), word(0), word(0)]),
    ])));
    let got = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect("bond reads");
    assert_eq!(got.bond_status, BondStatus::Active);
    assert_eq!(got.stake_wei, None);

    // No token: no bond and no stake read.
    let rpc = RpcClient::with_transport(Scripted::new(wired(vec![
        ok(&[word(0), word(0), word(0)]),
        ok(&[word(200 * SALT)]),
    ])));
    let got = read_node_grant(&rpc, Some(SBT), ACCOUNT).expect("reads");
    assert_eq!(got.stake_wei, None);
    assert_eq!(rpc.transport().requests.borrow().len(), 5);
}
