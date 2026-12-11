// G-SEC PAY-14: the payouts status the webview reads, from the shipped profile and the chain.

use super::*;
use sha3::Digest;

struct CodeRpc {
    code: &'static str,
    calls: std::cell::Cell<usize>,
}

impl crate::rpc::RpcTransport for CodeRpc {
    fn call(&self, body: serde_json::Value) -> Result<serde_json::Value, crate::rpc::RpcError> {
        self.calls.set(self.calls.get() + 1);
        assert_eq!(body["method"], "eth_getCode");
        Ok(serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": self.code}))
    }
}

/// The shipped active profile (TOK1B soak, genesis-2026-12): payouts open, WorkMarket pinned.
fn tok1b() -> &'static crate::network_profile::NetworkProfile {
    crate::network_profile::profile("genesis-2026-12").expect("genesis-2026-12")
}

const WM_TOK1B: &str = "0x8e7669f170bd20df8af7f6d73a36873d85ad6bb3";

/// The shipped TOK1B profile opens payouts; with its flag off (a test-only clone) the status is
/// dark and reads nothing from the chain.
#[test]
fn the_shipped_network_reports_payouts_dark_without_reading_the_chain() {
    assert!(tok1b().payouts_open, "the TOK1B soak profile opens payouts");
    let mut p = tok1b().clone();
    p.payouts_open = false;
    let rpc = crate::rpc::RpcClient::with_transport(CodeRpc { code: "0x", calls: Default::default() });
    let s = status_with(&p.payouts_policy(), &rpc);
    assert!(!s.open && !s.payouts_open_flag);
    assert_eq!(s.network, "genesis-2026-12");
    assert_eq!(
        s.reason.as_deref(),
        Some("FL payouts are not open on network \"genesis-2026-12\" (payoutsOpen is false)")
    );
    assert_eq!(rpc.transport().calls.get(), 0);
    let wm = s
        .contracts
        .iter()
        .find(|c| c.contract == crate::payouts_gate::FlContract::WorkMarket)
        .expect("WorkMarket");
    assert_eq!(wm.address.as_deref(), Some(WM_TOK1B));
}

/// The flag alone does not open payouts: on the shipped TOK1B profile (`payoutsOpen: true`), code
/// that is not the pinned build keeps them closed, naming the first contract on the payout path.
#[test]
fn the_flag_alone_does_not_open_payouts_on_r1007() {
    let p = tok1b();
    assert!(p.payouts_open);
    let rpc = crate::rpc::RpcClient::with_transport(CodeRpc { code: "0x6080", calls: Default::default() });
    let s = status_with(&p.payouts_policy(), &rpc);
    assert!(s.payouts_open_flag && !s.open);
    let want = format!(
        "the code at WorkMarket {WM_TOK1B} is not the pinned build (pinned code hash \
         0xa314592c0565a60ca564ec029fc0a57b3b5c34162ec5363a14b39e0336343b1e, live 0x{}), so nothing is signed",
        hex::encode(sha3::Keccak256::digest([0x60u8, 0x80]))
    );
    assert_eq!(s.reason.as_deref(), Some(want.as_str()));
    // The pinned contracts were read, and "0x6080" is not their build.
    for c in [
        crate::payouts_gate::FlContract::WorkMarket,
        crate::payouts_gate::FlContract::FederatedRoundLedger,
    ] {
        let row = s.contracts.iter().find(|r| r.contract == c).expect("row");
        assert_eq!(row.code_hash_matches, Some(false), "{c}");
    }
}

/// The gate's distinctive selectors occur in no other contract of the system ABI set (kit reads no
/// file outside kit/src, so this cross-check lives here).
#[test]
fn distinctive_selectors_occur_in_no_other_system_contract() {
    let book: serde_json::Value =
        serde_json::from_str(include_str!("../abis/signatures.json")).expect("json");
    let functions = book["functions"].as_object().expect("functions");
    let fl: Vec<&str> = crate::payouts_gate::FlContract::ALL.iter().map(|c| c.name()).collect();
    for m in crate::payouts_gate::MONEY_SELECTORS {
        let key = format!("0x{}", hex::encode(crate::payouts_gate::selector_of(m.signature)));
        let others: Vec<String> = functions
            .get(&key)
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .flat_map(|e| e["from"].as_array().cloned().unwrap_or_default())
            .filter_map(|f| f.as_str().map(str::to_string))
            .filter(|f| !fl.contains(&f.as_str()))
            .collect();
        if m.distinctive {
            assert!(others.is_empty(), "{} is shared with {others:?}", m.signature);
        }
    }
    // The generic ones are generic for a reason.
    for shared in ["withdraw()", "resolveDispute(uint256,bool)", "withdrawFees()"] {
        let key = format!("0x{}", hex::encode(crate::payouts_gate::selector_of(shared)));
        assert!(functions.contains_key(&key), "{shared} occurs in another system contract");
        assert!(crate::payouts_gate::MONEY_SELECTORS
            .iter()
            .filter(|m| m.signature == shared)
            .all(|m| !m.distinctive));
    }
}

// L8-WP01 L8-RUST characterization (registry ci/characterization.d/l8.json).
include!("fl_characterization_tests.rs");
