// CORE-C2 — earnings: real claimable read + claim intent (@rule8 evidence).
//
// Red-first. Covers:
//   * WP1 — the ContributionAccounting ABI facts: selectors PINNED against the
//     node-agent's values (claimable 0x402914f5, claimRewards 0x372500ab); the
//     claimable(address) calldata shape; the uint256 decode (incl. the
//     no-truncation overflow refusal); the eth_call request shape; and the real
//     claimable read over a MOCKED RPC (Rule 1 — the mock is a TEST transport).
//   * WP2 — the user Claim button's unsigned claimRewards() request shape (the
//     same the node-agent serves), which the C1.2 bridge routes to the ceremony.
//
// CI-safe + deterministic: a mock RpcTransport (no live socket). The live real
// claimable read for the vault/node address is a documented #[ignore] proof at
// the bottom (honest — likely 0 for a fresh node); a CONFIRMED claim tx needs a
// node with ACCRUED earnings and is a documented gap (NOT fabricated — Rule 1).

use super::*;
use crate::rpc::{RpcClient, RpcError, RpcTransport};
use serde_json::Value as JsonValue;
use std::cell::RefCell;
use std::collections::VecDeque;

// ---------------------------------------------------------------------------
// A scripted mock RPC transport (mirrors rpc_tests / agent_tests).
// ---------------------------------------------------------------------------

struct MockRpc {
    requests: RefCell<Vec<JsonValue>>,
    responses: RefCell<VecDeque<JsonValue>>,
}
impl MockRpc {
    fn new(responses: Vec<JsonValue>) -> Self {
        MockRpc {
            requests: RefCell::new(Vec::new()),
            responses: RefCell::new(responses.into_iter().collect()),
        }
    }
    fn requests(&self) -> Vec<JsonValue> {
        self.requests.borrow().clone()
    }
}
impl RpcTransport for MockRpc {
    fn call(&self, body: JsonValue) -> std::result::Result<JsonValue, RpcError> {
        self.requests.borrow_mut().push(body.clone());
        self.responses
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| RpcError::Transport("mock: no scripted response".into()))
    }
}
fn ok(result: JsonValue) -> JsonValue {
    serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": result })
}

/// A 32-byte `uint256` ABI word for `n`, as a `0x`-hex string (the shape an
/// `eth_call` claimable read returns).
fn uint256_hex(n: u128) -> String {
    let mut word = [0u8; 32];
    word[16..32].copy_from_slice(&n.to_be_bytes());
    format!("0x{}", hex::encode(word))
}

const VAULT_ADDR: &str = "0x9858effd232b4033e47d90003d41ec34ecaeda94";

/// The r1007 book as 0.5.x embedded it (src/fl/fixtures/r1007-book.json): a network whose book
/// pins ContributionAccounting. The shipped TOK1B book pins none, so the claimable reads that need
/// a contract run on this thread under that book; dropping the guard restores the shipped book.
struct R1007Book;
impl R1007Book {
    fn set() -> Self {
        crate::addresses::set_thread_test_book(include_str!("../../src/fl/fixtures/r1007-book.json"))
            .expect("the r1007 book fixture loads");
        R1007Book
    }
}
impl Drop for R1007Book {
    fn drop(&mut self) {
        crate::addresses::clear_thread_test_book();
    }
}

// ===========================================================================
// WP1 — the ContributionAccounting ABI facts (selectors pinned, decode)
// ===========================================================================

/// Derive a 4-byte selector from a canonical signature via Keccak-256 (the
/// dev-only `sha3` crate, same one the wallet tests use). This is the INDEPENDENT
/// derivation that proves the pinned production constants are correct — if a
/// constant is wrong, or a signature string drifts, this fails (Rule 11 tripwire).
fn derive_selector(sig: &str) -> [u8; 4] {
    use sha3::{Digest, Keccak256};
    let h = Keccak256::digest(sig.as_bytes());
    [h[0], h[1], h[2], h[3]]
}

/// The pinned `claimable(address)` selector is the REAL keccak of the signature
/// AND equals the node-agent's independently-derived value (0x402914f5). A drift
/// here means the calldata the Earning tab reads would diverge — fail loudly.
#[test]
fn claimable_selector_matches_node_agent() {
    // Independently derived from the canonical signature.
    assert_eq!(claimable_selector(), derive_selector("claimable(address)"));
    // And equals the node-agent's pinned value.
    assert_eq!(
        format!("0x{}", hex::encode(claimable_selector())),
        "0x402914f5"
    );
}

/// The pinned `claimRewards()` selector is the REAL keccak of the signature AND
/// equals the node-agent's pinned value (0x372500ab), so the bridged ceremony
/// signs the SAME 4 bytes the daemon puts on the wire.
#[test]
fn claim_rewards_selector_matches_node_agent() {
    assert_eq!(
        claim_rewards_selector(),
        derive_selector("claimRewards()")
    );
    assert_eq!(
        format!("0x{}", hex::encode(claim_rewards_selector())),
        "0x372500ab"
    );
}

/// The `claimable(address)` calldata is `selector ++ left-padded 20-byte address`
/// (36 bytes). The address lands in the low 20 bytes of the 32-byte word.
#[test]
fn claimable_calldata_shape() {
    let calldata = encode_claimable_calldata(VAULT_ADDR);
    assert_eq!(calldata.len(), 36, "selector (4) + one 32-byte word");
    assert_eq!(&calldata[0..4], &claimable_selector());
    // 12 leading zero bytes of the word, then the 20 address bytes.
    assert!(calldata[4..16].iter().all(|&b| b == 0), "address left-padded");
    let addr_bytes = hex::decode(VAULT_ADDR.trim_start_matches("0x")).unwrap();
    assert_eq!(&calldata[16..36], &addr_bytes[..]);
}

/// A well-formed uint256 return decodes to the wei value.
#[test]
fn decodes_claimable_uint256() {
    let seven_salt = 7 * 10u128.pow(18);
    let mut word = [0u8; 32];
    word[16..32].copy_from_slice(&seven_salt.to_be_bytes());
    assert_eq!(decode_claimable(&word).unwrap(), seven_salt);
}

/// Zero claimable (a fresh node) decodes to 0 — honest, not an error.
#[test]
fn decodes_zero_claimable() {
    let word = [0u8; 32];
    assert_eq!(decode_claimable(&word).unwrap(), 0);
}

/// A short return (not a full 32-byte word) is a DECODE error — never a
/// fabricated or partial value.
#[test]
fn short_return_is_decode_error() {
    let short = [0u8; 16];
    assert!(matches!(
        decode_claimable(&short),
        Err(EarningsError::Decode(_))
    ));
}

/// A value beyond u128 (high 16 bytes non-zero) is REFUSED, not truncated
/// (Rule 1 — no silent truncation of a claimable).
#[test]
fn overflowing_claimable_is_refused_not_truncated() {
    let mut word = [0u8; 32];
    word[0] = 1; // sets a bit well above u128::MAX
    assert!(matches!(
        decode_claimable(&word),
        Err(EarningsError::Decode(_))
    ));
}

// ===========================================================================
// WP1 — the real claimable read over a MOCKED RPC (Rule 1: TEST transport)
// ===========================================================================

/// `read_claimable` sends a well-formed `eth_call` to the ContributionAccounting
/// contract with the claimable(address) calldata, and decodes the returned
/// uint256 to the real wei value.
#[test]
fn read_claimable_calls_eth_call_and_decodes() {
    let _book = R1007Book::set();
    let claimable = 9410000000000000000u128; // 9.41 SALT in wei
    let rpc = RpcClient::with_transport(MockRpc::new(vec![ok(JsonValue::String(uint256_hex(
        claimable,
    )))]));
    let snap = read_claimable(&rpc, VAULT_ADDR).expect("read claimable");
    assert_eq!(snap.claimable_wei, claimable.to_string());
    assert_eq!(snap.wallet_address, VAULT_ADDR);
    assert_eq!(snap.contract, contribution_accounting());

    // The request was an eth_call to the contract with the right calldata + tag.
    let reqs = rpc.transport().requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0]["method"], "eth_call");
    let call = &reqs[0]["params"][0];
    assert_eq!(call["to"], contribution_accounting());
    let data = call["data"].as_str().unwrap();
    assert!(data.starts_with("0x402914f5"), "claimable selector: {data}");
    assert_eq!(reqs[0]["params"][1], "latest", "block tag pinned to latest");
}

/// A fresh node with no accrued rewards reads a REAL 0 — the honest common case
/// (Rule 1: 0 is a real read, not a placeholder).
#[test]
fn read_claimable_zero_for_fresh_node() {
    let _book = R1007Book::set();
    let rpc = RpcClient::with_transport(MockRpc::new(vec![ok(JsonValue::String(uint256_hex(0)))]));
    let snap = read_claimable(&rpc, VAULT_ADDR).expect("read claimable");
    assert_eq!(snap.claimable_wei, "0");
}

/// A node RPC error surfaces as `EarningsError::Rpc` (never a fabricated value on
/// a failed read).
#[test]
fn read_claimable_surfaces_rpc_error() {
    let _book = R1007Book::set();
    let err = serde_json::json!({
        "jsonrpc": "2.0", "id": 1,
        "error": { "code": -32000, "message": "execution reverted" }
    });
    let rpc = RpcClient::with_transport(MockRpc::new(vec![err]));
    let r = read_claimable(&rpc, VAULT_ADDR);
    assert!(matches!(r, Err(EarningsError::Rpc(_))), "got: {r:?}");
}

/// A malformed wallet address fails closed (never an eth_call with a wrong arg).
#[test]
fn read_claimable_rejects_bad_address() {
    let rpc = RpcClient::with_transport(MockRpc::new(vec![]));
    let r = read_claimable(&rpc, "not-an-address");
    assert!(matches!(r, Err(EarningsError::BadAddress(_))), "got: {r:?}");
    // No RPC call was attempted (fail closed before the read).
    assert_eq!(rpc.transport().requests().len(), 0);
}

// ===========================================================================
// WP2 — the user Claim button's unsigned claimRewards() request shape
// ===========================================================================

/// The user's Claim button emits the SAME unsigned request shape the node-agent
/// serves: selector-only `claimRewards()` calldata, the ContributionAccounting
/// target, zero value, chain 40204, and the real claimable folded into context.
/// It carries NO signature — the bridge routes it to the ceremony.
#[test]
fn user_claim_request_is_the_node_agent_shape() {
    // The shipped TOK1B book has no ContributionAccounting, so the shape is checked on a network
    // that pins one (r1007's, the contract this request was built for).
    let claimable = 9410000000000000000u128;
    let req = user_claim_request_to(claimable, ACCOUNTING_R1007).expect("a pinned target builds");
    assert_eq!(req.intent, "claimRewards");
    assert_eq!(req.to, ACCOUNTING_R1007);
    assert_eq!(req.value_wei, "0", "the claim tx sends no SALT (the contract pays)");
    assert_eq!(req.chain_id, 40204);
    assert!(req.is_pending());
    assert_eq!(req.tx_hash, None);
    // Selector-only calldata (claimRewards() takes no args).
    assert_eq!(req.calldata, "0x372500ab");
    // The real claimable is shown in the human-readable context (not fabricated).
    assert!(
        req.context.contains(&claimable.to_string()),
        "context surfaces the real claimable: {}",
        req.context
    );
}

/// C2-F-3: the user claim request carries the DISJOINT `USER_CLAIM_ID` (top bit
/// set), NOT the old hardcoded `id: 0`. This is what keeps a user claim from
/// aliasing a node-agent request (whose ids are small + sequential) in the agent
/// bridge's shared dedup map.
#[test]
fn user_claim_request_uses_disjoint_id_space() {
    let req = user_claim_request_to(1, ACCOUNTING_R1007).expect("a pinned target builds");
    assert_eq!(req.id, USER_CLAIM_ID, "user claim uses the disjoint id space");
    assert_eq!(USER_CLAIM_ID, 1u64 << 63, "top bit set — unreachable by the node-agent counter");
    assert_ne!(req.id, 0, "must NOT be the old colliding id: 0 (C2-F-3)");
}

/// The user claim request routes cleanly through the SAME bridge intent builder
/// the node-agent path uses (origin "agent:node-agent", a legible Call, not
/// raw-gated) — proving the user Claim and the sweep share ONE ceremony path.
#[test]
fn user_claim_request_bridges_to_a_legible_ceremony_intent() {
    // On a network whose book pins it (r1007's ContributionAccounting), the request bridges to a
    // legible call through the same builder. (The shipped TOK1B book has none: see
    // `a_claim_without_a_target_is_never_built`.)
    let req = user_claim_request_to(5 * 10u128.pow(18), ACCOUNTING_R1007).expect("a pinned target builds");
    let intent = crate::agent::intent_from_request(&req, VAULT_ADDR, Some(0x8000));
    assert_eq!(intent.origin, crate::agent::AGENT_ORIGIN);
    // txdecode parses it to a legible contract call (not raw-ack gated).
    let (_parsed, display) = crate::txdecode::decode_transaction(&intent.raw)
        .expect("claim intent decodes to a legible tx");
    assert!(
        display.action.contains("Call"),
        "claim is a legible Call: {}",
        display.action
    );
    assert!(
        display.destination.eq_ignore_ascii_case(ACCOUNTING_R1007),
        "destination is the accounting contract: {}",
        display.destination
    );
}

/// Go-day (lead 2026-12-11): on a book without ContributionAccounting (the shipped TOK1B book) the
/// earnings are "not available on this network": no `eth_call` is sent (never to an empty `to`),
/// the wallet address is still validated, and a direct `read_claimable` is refused by name.
#[test]
fn without_a_claim_contract_earnings_are_not_available_and_nothing_is_read() {
    assert_eq!(claim_contract(), None, "the TOK1B book has no ContributionAccounting");
    let rpc = RpcClient::with_transport(MockRpc::new(vec![]));
    assert_eq!(read_claimable_if_available(&rpc, VAULT_ADDR).expect("not an error"), None);
    assert!(matches!(
        read_claimable_if_available(&rpc, "not-an-address"),
        Err(EarningsError::BadAddress(_))
    ));
    assert!(matches!(read_claimable(&rpc, VAULT_ADDR), Err(EarningsError::NoClaimTarget(_))));
    assert_eq!(rpc.transport().requests().len(), 0, "no RPC call without a claim contract");
}

/// Go-day (lead 2026-12-11): the wallet balances never fail as a whole for a missing claim
/// contract. On the shipped TOK1B book the liquid balance is read (one eth_getBalance) and the
/// claimable is reported unavailable (JSON null), with no eth_call.
#[test]
fn wallet_balances_read_liquid_and_report_claimable_unavailable_without_a_claim_contract() {
    let liquid = 1_234_000_000_000_000_000u128;
    let rpc = RpcClient::with_transport(MockRpc::new(vec![ok(JsonValue::String(format!("0x{liquid:x}")))]));
    let b = balances_for(&rpc, VAULT_ADDR).expect("balances never fail for a missing claim contract");
    assert_eq!(b.liquid_wei, liquid.to_string());
    assert_eq!(b.claimable_wei, None);
    assert_eq!(b.address, VAULT_ADDR);
    let reqs = rpc.transport().requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0]["method"], "eth_getBalance");
    let json = serde_json::to_value(&b).expect("serializes");
    assert_eq!(json["claimableWei"], JsonValue::Null);
    assert_eq!(json["liquidWei"], liquid.to_string());
}

/// On a book with a claim contract (the r1007 book) the balances carry both reads.
#[test]
fn wallet_balances_carry_the_claimable_on_a_book_with_a_claim_contract() {
    let _book = R1007Book::set();
    assert_eq!(claim_contract(), Some(ACCOUNTING_R1007));
    let rpc = RpcClient::with_transport(MockRpc::new(vec![
        ok(JsonValue::String("0x10".into())),
        ok(JsonValue::String(uint256_hex(7))),
    ]));
    let b = balances_for(&rpc, VAULT_ADDR).expect("balances");
    assert_eq!(b.liquid_wei, "16");
    assert_eq!(b.claimable_wei.as_deref(), Some("7"));
    let reqs = rpc.transport().requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1]["method"], "eth_call");
    assert_eq!(reqs[1]["params"][0]["to"], ACCOUNTING_R1007);
}

/// r1007's ContributionAccounting: a network whose book pins a claim contract (the TOK1B book
/// pins none).
const ACCOUNTING_R1007: &str = "0x621395beb46a6f59c0e3a94ba5248db94af1896f";

/// Go-day (lead 2026-12-11): a claim with no destination is never built. The shipped TOK1B book
/// has no ContributionAccounting, so the user claim request is refused with the "next update"
/// reason instead of an intent with `to = ""`; an empty, malformed or zero target is refused the
/// same way, and a well-formed one still builds.
#[test]
fn a_claim_without_a_target_is_never_built() {
    assert_eq!(contribution_accounting(), "", "the TOK1B book has no ContributionAccounting");
    match user_claim_request(5 * 10u128.pow(18)) {
        Err(EarningsError::NoClaimTarget(t)) => assert_eq!(t, ""),
        other => panic!("an empty target must be refused, got {other:?}"),
    }
    let zero = format!("0x{}", "0".repeat(40));
    for bad in ["", "0x", "0x1234", "not-an-address", zero.as_str()] {
        assert!(
            matches!(user_claim_request_to(1, bad), Err(EarningsError::NoClaimTarget(_))),
            "{bad:?} is not a claim target"
        );
    }
    let msg = user_claim_request(1).unwrap_err().to_string();
    assert!(msg.contains("available in the next update"), "{msg}");
    assert!(user_claim_request_to(1, ACCOUNTING_R1007).is_ok());
}

// ===========================================================================
// LIVE (documented, #[ignore]) — the REAL claimable read on 40204
// ===========================================================================
//
// The honest live-path proof: read the REAL claimable for the vault/node address
// on the live 40204 RPC. Likely 0 for a fresh node (ContributionAccounting only
// credits contributors). Run explicitly:
//
//   CITRATE_EARNINGS_ADDR=0x<vault-or-node-operator-address> \
//     cargo test --locked earnings::tests::live_real_claimable_read -- --ignored --nocapture
//
// A CONFIRMED claim tx (claimRewards broadcast) needs a node with ACCRUED
// earnings AND an unlocked funded vault. That is a documented GAP — NOT fabricated
// here (Rule 1). The exact command once earnings exist + the vault is unlocked:
//
//   # in-app: Node → Earning → Claim (routes through the ceremony → B1.4 broadcast)
//   # or headless via the bridge: mgr.bridge_one_pending(..) → approve_bridged_and_report(..)
#[test]
#[ignore = "live: reads the REAL claimable on 40204 for a supplied address"]
fn live_real_claimable_read() {
    let addr = std::env::var("CITRATE_EARNINGS_ADDR")
        .expect("set CITRATE_EARNINGS_ADDR to the vault / node-operator address");
    let rpc = RpcClient::citrate();
    match read_claimable(&rpc, &addr) {
        Ok(snap) => eprintln!(
            "[live] claimable({addr}) = {} wei (contract {})",
            snap.claimable_wei, snap.contract
        ),
        Err(e) => eprintln!("[live] read_claimable error: {e}"),
    }
}
