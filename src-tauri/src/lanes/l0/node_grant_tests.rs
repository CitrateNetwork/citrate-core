// L0-WP26a: the TOK1B node grant read. A scripted transport stands in for the chain RPC in tests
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
const ACCOUNT: &str = "0x9858EfFD232B4033E47d90003D41EC34EcaEda94";
const SALT: u128 = 1_000_000_000_000_000_000;

fn word(n: u128) -> String {
    format!("{:064x}", n)
}
fn addr_word(a: &str) -> String {
    format!("{:0>64}", a.trim_start_matches("0x").to_ascii_lowercase())
}
fn ok(words: &[String]) -> JsonValue {
    serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": format!("0x{}", words.concat()) })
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
}

/// A book with no pool (r1007, or a TOK1B book generated before the pool was carried): nothing
/// is sent to the network and the answer says why.
#[test]
fn a_book_without_the_pool_reads_nothing_and_says_so() {
    for book in [(None, None), (Some(SBT), None), (None, Some(POOL))] {
        let rpc = RpcClient::with_transport(Scripted::new(vec![]));
        let got = read_node_grant(&rpc, book, ACCOUNT).expect("an honest answer, not an error");
        assert!(!got.available);
        assert_eq!(got.reason.as_deref(), Some(NOT_ON_NETWORK));
        assert_eq!(got.bond_status, BondStatus::None);
        assert_eq!(got.granted_wei, "0");
        assert!(rpc.transport().requests.borrow().is_empty(), "no call may be sent");
    }
}

/// The live TOK1B shape today: the account holds no membership token, so memberOf answers three
/// zero words. Two reads (memberOf, bondRequirement), no bondOf, and "no grant", with the grant
/// size as the pool reports it.
#[test]
fn an_account_with_no_membership_token_has_no_grant() {
    let rpc = RpcClient::with_transport(Scripted::new(vec![
        ok(&[word(0), word(0), word(0)]),
        ok(&[word(200 * SALT)]),
    ]));
    let got = read_node_grant(&rpc, (Some(SBT), Some(POOL)), ACCOUNT).expect("reads");
    assert!(got.available);
    assert_eq!(got.pool.as_deref(), Some(POOL));
    assert_eq!(got.token_id, None);
    assert_eq!(got.bond_status, BondStatus::None);
    assert_eq!(got.granted_wei, "0");
    assert_eq!(got.bond_requirement_wei, (200 * SALT).to_string());
    let t = rpc.transport();
    assert_eq!(t.requests.borrow().len(), 2);
    let (to, data) = sent(t, 0);
    assert_eq!(to, SBT);
    assert_eq!(
        data,
        format!("0x{}{}", hex::encode(selector("memberOf(address)")), addr_word(ACCOUNT)),
        "memberOf is asked about the member account, lowercased and left-padded"
    );
    let (to, data) = sent(t, 1);
    assert_eq!(to, POOL);
    assert_eq!(data, format!("0x{}", hex::encode(selector("bondRequirement()"))));
}

/// A member with a token but no grant yet: bondOf answers five zero words.
#[test]
fn a_member_without_a_grant_reads_none() {
    let rpc = RpcClient::with_transport(Scripted::new(vec![
        ok(&[word(7), word(1), word(1_900_000_000)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(0), word(0), word(0), word(0), word(0)]),
    ]));
    let got = read_node_grant(&rpc, (Some(SBT), Some(POOL)), ACCOUNT).expect("reads");
    assert_eq!(got.token_id.as_deref(), Some("7"));
    assert_eq!(got.member_status, 1);
    assert_eq!(got.bond_status, BondStatus::None);
    assert_eq!(got.granted_wei, "0");
    assert_eq!(got.bond_owner, None);
    let (to, data) = sent(rpc.transport(), 2);
    assert_eq!(to, POOL);
    assert_eq!(data, format!("0x{}{}", hex::encode(selector("bondOf(uint256)")), word(7)));
}

/// A granted member: the bond is read by token id and reported as granted, never as a balance.
#[test]
fn a_granted_member_reads_the_bond() {
    let rpc = RpcClient::with_transport(Scripted::new(vec![
        ok(&[word(7), word(1), word(1_900_000_000)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(1), addr_word(ACCOUNT), word(200 * SALT), word(5 * SALT), word(0)]),
    ]));
    let got = read_node_grant(&rpc, (Some(SBT), Some(POOL)), ACCOUNT).expect("reads");
    assert_eq!(got.bond_status, BondStatus::Active);
    assert_eq!(got.granted_wei, (200 * SALT).to_string());
    assert_eq!(got.self_stake_wei, (5 * SALT).to_string());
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
        let rpc = RpcClient::with_transport(Scripted::new(vec![
            ok(&[word(7), word(1), word(0)]),
            ok(&[word(200 * SALT)]),
            ok(&[word(n), addr_word(ACCOUNT), word(200 * SALT), word(0), word(1_800_000_000)]),
        ]));
        let got = read_node_grant(&rpc, (Some(SBT), Some(POOL)), ACCOUNT).expect("reads");
        assert_eq!(got.bond_status, want);
        assert_eq!(got.unbond_at, 1_800_000_000);
    }
    // A status this version does not know is an error, not "none".
    let rpc = RpcClient::with_transport(Scripted::new(vec![
        ok(&[word(7), word(1), word(0)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(9), word(0), word(0), word(0), word(0)]),
    ]));
    assert!(matches!(
        read_node_grant(&rpc, (Some(SBT), Some(POOL)), ACCOUNT),
        Err(NodeGrantError::Decode(_))
    ));
}

/// An address with no code answers "0x". That is never "no grant": it is an error that names the
/// contract.
#[test]
fn an_empty_answer_is_an_error_not_no_grant() {
    let rpc = RpcClient::with_transport(Scripted::new(vec![ok(&[])]));
    let err = read_node_grant(&rpc, (Some(SBT), Some(POOL)), ACCOUNT).expect_err("fails closed");
    assert!(matches!(err, NodeGrantError::Decode(_)), "{err:?}");
    assert!(err.to_string().contains("MemberSBTv2.memberOf"), "{err}");

    let rpc = RpcClient::with_transport(Scripted::new(vec![
        ok(&[word(7), word(1), word(0)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(1), word(0)]),
    ]));
    let err = read_node_grant(&rpc, (Some(SBT), Some(POOL)), ACCOUNT).expect_err("fails closed");
    assert!(err.to_string().contains("NodeGrantPool.bondOf"), "{err}");
}

#[test]
fn an_rpc_failure_is_an_error() {
    let rpc = RpcClient::with_transport(Scripted::new(vec![]));
    assert!(matches!(
        read_node_grant(&rpc, (Some(SBT), Some(POOL)), ACCOUNT),
        Err(NodeGrantError::Rpc(_))
    ));
}

#[test]
fn a_bad_account_is_refused_before_any_read() {
    for bad in ["", "0x1234", "not an address", "0xzz58effd232b4033e47d90003d41ec34ecaeda94"] {
        let rpc = RpcClient::with_transport(Scripted::new(vec![]));
        assert!(matches!(
            read_node_grant(&rpc, (Some(SBT), Some(POOL)), bad),
            Err(NodeGrantError::BadAddress(_))
        ));
        assert!(rpc.transport().requests.borrow().is_empty());
    }
}

/// A value beyond u128 is refused, never truncated.
#[test]
fn an_oversized_amount_is_refused() {
    let huge = "f".repeat(64);
    let rpc = RpcClient::with_transport(Scripted::new(vec![
        ok(&[word(7), word(1), word(0)]),
        ok(&[word(200 * SALT)]),
        ok(&[word(1), addr_word(ACCOUNT), huge, word(0), word(0)]),
    ]));
    assert!(matches!(
        read_node_grant(&rpc, (Some(SBT), Some(POOL)), ACCOUNT),
        Err(NodeGrantError::Decode(_))
    ));
}
