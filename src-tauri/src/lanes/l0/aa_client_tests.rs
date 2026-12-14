//! Tests for the sponsor and bundler clients (`aa_client`). The transport is a test double that
//! records each request and plays back the answer the real service gives in that case (shapes from
//! citrate-bundler sponsor/src/server.ts + sponsor.ts and gate/src/server.ts at main 4b002f2d,
//! and the eth-infinitism bundler's ERC-7769 answers).

use std::cell::RefCell;
use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::lanes::l0::aa_userop::{PaymasterFields, UserOp};
use crate::network_profile::PqAccounts;

/// One played-back answer: (HTTP status, body), or a transport failure.
type Answer = Result<(u16, Vec<u8>), String>;

/// Plays back (status, body) answers in order and records every request body and URL.
struct Playback {
    answers: RefCell<Vec<Answer>>,
    seen: RefCell<Vec<(String, Value)>>,
}

impl Playback {
    fn new(answers: Vec<Result<(u16, Value), String>>) -> Self {
        Self {
            answers: RefCell::new(
                answers
                    .into_iter()
                    .rev()
                    .map(|a| a.map(|(s, v)| (s, serde_json::to_vec(&v).expect("json"))))
                    .collect(),
            ),
            seen: RefCell::new(vec![]),
        }
    }

    fn raw(status: u16, body: &[u8]) -> Self {
        Self {
            answers: RefCell::new(vec![Ok((status, body.to_vec()))]),
            seen: RefCell::new(vec![]),
        }
    }

    fn request(&self, i: usize) -> Value {
        self.seen.borrow()[i].1.clone()
    }
}

impl JsonRpcPost for &Playback {
    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        _t: Duration,
        _h: &[(&'static str, String)],
    ) -> Result<(u16, Vec<u8>), String> {
        self.seen.borrow_mut().push((
            url.to_string(),
            serde_json::from_slice(body).expect("request json"),
        ));
        self.answers
            .borrow_mut()
            .pop()
            .expect("an answer for every request")
    }
}

fn ok(id: u64, result: Value) -> Result<(u16, Value), String> {
    Ok((200, json!({ "jsonrpc": "2.0", "id": id, "result": result })))
}

fn rpc_err(
    status: u16,
    code: i64,
    message: &str,
    data: Option<Value>,
) -> Result<(u16, Value), String> {
    let mut e = json!({ "code": code, "message": message });
    if let Some(d) = data {
        e["data"] = d;
    }
    Ok((status, json!({ "jsonrpc": "2.0", "id": 1, "error": e })))
}

const EP: [u8; 20] = [0xe0; 20];
const PM: [u8; 20] = [0x9a; 20];

fn profile() -> PqAccounts {
    PqAccounts {
        entry_point: format!("0x{}", "e0".repeat(20)),
        factory: format!("0x{}", "fa".repeat(20)),
        implementation: format!("0x{}", "1a".repeat(20)),
        paymaster: format!("0x{}", "9a".repeat(20)),
        bundler_url: "https://bundler.example/rpc".into(),
        sponsor_url: "https://bundler.example/paymaster".into(),
    }
}

fn stack() -> AaStack {
    AaStack::from_profile(Some(&profile()), Some(40204)).expect("stack")
}

fn op() -> UserOp {
    UserOp {
        sender: [0x11; 20],
        nonce: [0u8; 32],
        factory: Some([0xfa; 20]),
        factory_data: vec![0xab, 0xcd],
        call_data: vec![0xb6, 0x1d, 0x27, 0xf6],
        call_gas_limit: 10,
        verification_gas_limit: 20,
        pre_verification_gas: 30,
        max_fee_per_gas: 2,
        max_priority_fee_per_gas: 1,
        paymaster: None,
        signature: vec![],
    }
}

fn sponsor_result(paymaster: [u8; 20], is_final: Option<bool>) -> Value {
    let mut r = json!({
        "paymaster": format!("0x{}", hex::encode(paymaster)),
        "paymasterData": "0x0102",
        "paymasterVerificationGasLimit": "0x30d40",
        "paymasterPostOpGasLimit": "0x0",
    });
    if let Some(f) = is_final {
        r["isFinal"] = json!(f);
    }
    r
}

// ------------------------------------------------------------------------------ the stack

#[test]
fn the_profile_section_is_camel_case_and_closed() {
    let v = json!({
        "entryPoint": format!("0x{}", "e0".repeat(20)),
        "factory": format!("0x{}", "fa".repeat(20)),
        "implementation": format!("0x{}", "1a".repeat(20)),
        "paymaster": format!("0x{}", "9a".repeat(20)),
        "bundlerUrl": "https://bundler.example/rpc",
        "sponsorUrl": "https://bundler.example/paymaster",
    });
    let p: PqAccounts = serde_json::from_value(v.clone()).expect("pqAccounts");
    assert_eq!(p, profile());
    let mut extra = v.clone();
    extra["apiKey"] = json!("bk_x");
    assert!(
        serde_json::from_value::<PqAccounts>(extra).is_err(),
        "unknown keys are refused"
    );
    let mut missing = v;
    missing.as_object_mut().expect("object").remove("paymaster");
    assert!(
        serde_json::from_value::<PqAccounts>(missing).is_err(),
        "every key is required"
    );
}

#[test]
fn no_profile_section_refuses_with_the_plain_reason() {
    assert_eq!(
        AaStack::from_profile(None, Some(40204)),
        Err(NO_AA_STACK.to_string())
    );
    assert!(AaStack::from_profile(Some(&profile()), None).is_err());
}

#[test]
fn the_stack_reads_every_address_and_refuses_zero_or_malformed() {
    let s = stack();
    assert_eq!(s.entry_point, EP);
    assert_eq!(s.factory, [0xfa; 20]);
    assert_eq!(s.implementation, [0x1a; 20]);
    assert_eq!(s.paymaster, PM);
    assert_eq!(s.chain_id, 40204);

    let mut p = profile();
    p.paymaster = format!("0x{}", "00".repeat(20));
    assert!(AaStack::from_profile(Some(&p), Some(1))
        .unwrap_err()
        .contains("zero address"));
    let mut p = profile();
    p.factory = "0x1234".into();
    assert!(AaStack::from_profile(Some(&p), Some(1))
        .unwrap_err()
        .contains("factory"));
}

#[test]
fn endpoints_are_https_or_a_loopback_devnet() {
    for good in [
        "https://bundler.citrate.ai/rpc",
        "https://bundler.citrate.ai:8443/paymaster",
        "http://127.0.0.1:3000/rpc",
        "http://localhost:3001",
        "http://[::1]:3000/rpc",
    ] {
        assert_eq!(check_endpoint_url(good, "u"), Ok(()), "{good}");
    }
    for bad in [
        "http://bundler.citrate.ai/rpc",
        "http://127.0.0.1.evil.example/rpc",
        "ftp://bundler.citrate.ai",
        "https://user:pw@bundler.citrate.ai/rpc",
        "https:///rpc",
        "bundler.citrate.ai/rpc",
        "",
    ] {
        assert!(check_endpoint_url(bad, "u").is_err(), "{bad}");
    }
}

// ------------------------------------------------------------------------------ sponsor

#[test]
fn the_stub_request_is_erc_7677_with_the_creation_context() {
    let pb = Playback::new(vec![ok(1, sponsor_result(PM, Some(false)))]);
    let c = AaClient::sponsor(&pb, &stack());
    let ctx = SponsorContext {
        creation_factory_data: Some(vec![0xab, 0xcd]),
    };
    let s = c
        .paymaster_estimate_fields(&op(), &stack(), &ctx)
        .expect("stub");
    assert_eq!(
        s,
        Sponsorship {
            paymaster: PaymasterFields {
                address: PM,
                verification_gas_limit: 200_000,
                post_op_gas_limit: 0,
                data: vec![1, 2],
            },
            is_final: Some(false),
        }
    );
    let req = pb.request(0);
    assert_eq!(pb.seen.borrow()[0].0, "https://bundler.example/paymaster");
    assert_eq!(req["jsonrpc"], json!("2.0"));
    assert_eq!(req["method"], json!("pm_getPaymasterStubData"));
    assert_eq!(
        req["params"],
        json!([
            op().to_rpc(),
            format!("0x{}", "e0".repeat(20)),
            "0x9d0c",
            { "pqAccount": { "factoryData": "0xabcd" } },
        ])
    );
}

#[test]
fn a_deploying_op_sends_an_empty_context_and_the_data_call_follows() {
    let pb = Playback::new(vec![ok(1, sponsor_result(PM, None))]);
    let c = AaClient::sponsor(&pb, &stack());
    let s = c
        .paymaster_data(&op(), &stack(), &SponsorContext::default())
        .expect("data");
    assert_eq!(s.is_final, None);
    let req = pb.request(0);
    assert_eq!(req["method"], json!("pm_getPaymasterData"));
    assert_eq!(req["params"][3], json!({}));
}

#[test]
fn a_sponsor_naming_another_paymaster_is_refused() {
    let pb = Playback::new(vec![ok(1, sponsor_result([0x77; 20], None))]);
    let c = AaClient::sponsor(&pb, &stack());
    let e = c
        .paymaster_data(&op(), &stack(), &SponsorContext::default())
        .unwrap_err();
    assert!(matches!(e, AaError::BadResponse(Service::Sponsor, _)));
    assert!(e.explain().contains("not the network's"), "{}", e.explain());
}

#[test]
fn a_sponsor_answer_missing_a_field_is_refused() {
    let mut r = sponsor_result(PM, None);
    r.as_object_mut()
        .expect("object")
        .remove("paymasterPostOpGasLimit");
    let pb = Playback::new(vec![ok(1, r)]);
    let e = AaClient::sponsor(&pb, &stack())
        .paymaster_data(&op(), &stack(), &SponsorContext::default())
        .unwrap_err();
    assert!(e.explain().contains("paymasterPostOpGasLimit missing"));
}

#[test]
fn sponsor_refusals_read_as_plain_causes_with_the_code_kept() {
    let cases = [
        ("paymaster_paused", "paused"),
        ("daily_budget_spent", "today's budget"),
        ("deposit_below_floor", "today's budget"),
        ("cost_above_cap", "more than the sponsor pays"),
        ("call_not_allowed", "does not pay for this kind of call"),
        ("sender_not_factory_address", "did not accept the account"),
        ("something_new", "refused the operation"),
    ];
    for (reason, want) in cases {
        let pb = Playback::new(vec![rpc_err(200, -32001, reason, None)]);
        let e = AaClient::sponsor(&pb, &stack())
            .paymaster_estimate_fields(&op(), &stack(), &SponsorContext::default())
            .unwrap_err();
        let text = e.explain();
        assert!(text.contains(want), "{reason}: {text}");
        assert!(
            text.contains(&format!("(sponsor: -32001 {reason})")),
            "{text}"
        );
    }
}

#[test]
fn a_rate_limit_carries_the_wait() {
    let pb = Playback::new(vec![rpc_err(
        200,
        -32005,
        "locked_out",
        Some(json!({ "retryAfterSec": 125 })),
    )]);
    let e = AaClient::sponsor(&pb, &stack())
        .paymaster_data(&op(), &stack(), &SponsorContext::default())
        .unwrap_err();
    assert_eq!(
        e,
        AaError::Rpc {
            service: Service::Sponsor,
            code: -32005,
            message: "locked_out".into(),
            retry_after_sec: Some(125),
        }
    );
    assert!(
        e.explain().contains("try again in 3 min"),
        "{}",
        e.explain()
    );
}

#[test]
fn a_413_with_a_json_rpc_body_and_a_bare_502_are_told_apart() {
    // The sponsor answers 413 with a JSON-RPC body; the code decides.
    let pb = Playback::new(vec![rpc_err(413, -32600, "request too large", None)]);
    let e = AaClient::sponsor(&pb, &stack())
        .paymaster_data(&op(), &stack(), &SponsorContext::default())
        .unwrap_err();
    assert!(matches!(e, AaError::Rpc { code: -32600, .. }));
    // A proxy's HTML error page is an HTTP error, not a bad answer.
    let pb = Playback::raw(502, b"<html>bad gateway</html>");
    let e = AaClient::bundler(&pb, &stack())
        .send(&op(), &stack())
        .unwrap_err();
    assert_eq!(e, AaError::Http(Service::Bundler, 502));
    assert!(e.explain().contains("HTTP 502"));
}

#[test]
fn transport_failures_say_the_service_was_unreachable() {
    let pb = Playback {
        answers: RefCell::new(vec![Err("timed out".into())]),
        seen: RefCell::new(vec![]),
    };
    let e = AaClient::bundler(&pb, &stack())
        .send(&op(), &stack())
        .unwrap_err();
    assert_eq!(
        e,
        AaError::Unreachable(Service::Bundler, "timed out".into())
    );
    assert!(e
        .explain()
        .starts_with("Citrate's bundler could not be reached"));
}

#[test]
fn an_answer_for_another_request_id_is_refused() {
    let pb = Playback::new(vec![ok(99, json!(format!("0x{}", "ab".repeat(32))))]);
    let e = AaClient::bundler(&pb, &stack())
        .send(&op(), &stack())
        .unwrap_err();
    assert!(matches!(e, AaError::BadResponse(Service::Bundler, _)));
}

#[test]
fn service_text_is_trimmed_and_stripped_of_control_characters() {
    let long = format!("AA24 signature error\u{1b}[31m{}", "x".repeat(600));
    let pb = Playback::new(vec![rpc_err(200, -32507, &long, None)]);
    let e = AaClient::bundler(&pb, &stack())
        .send(&op(), &stack())
        .unwrap_err();
    let text = e.explain();
    assert!(text.starts_with("the account's signature did not verify"));
    assert!(!text.contains('\u{1b}'));
    assert!(text.len() < 400, "{}", text.len());
}

// ------------------------------------------------------------------------------ bundler

#[test]
fn entry_points_must_include_the_networks() {
    let pb = Playback::new(vec![ok(1, json!([format!("0x{}", "e0".repeat(20))]))]);
    let c = AaClient::bundler(&pb, &stack());
    assert_eq!(c.require_entry_point(&EP), Ok(()));
    assert_eq!(pb.request(0)["method"], json!("eth_supportedEntryPoints"));

    let pb = Playback::new(vec![ok(1, json!([format!("0x{}", "e1".repeat(20))]))]);
    let e = AaClient::sponsor(&pb, &stack())
        .require_entry_point(&EP)
        .unwrap_err();
    assert_eq!(pb.request(0)["method"], json!("pm_supportedEntryPoints"));
    assert!(e
        .explain()
        .contains("does not serve the network's entry point"));
}

#[test]
fn estimation_reads_every_limit_strictly() {
    let pb = Playback::new(vec![ok(
        1,
        json!({
            "preVerificationGas": "0xc350",
            "verificationGasLimit": "0x186a0",
            "callGasLimit": "0x989680",
            "paymasterVerificationGasLimit": "0x30d40",
        }),
    )]);
    let c = AaClient::bundler(&pb, &stack());
    let g = c.estimate_gas(&op(), &stack()).expect("estimate");
    assert_eq!(
        g,
        GasEstimate {
            pre_verification_gas: 50_000,
            verification_gas_limit: 100_000,
            call_gas_limit: 10_000_000,
            paymaster_verification_gas_limit: Some(200_000),
        }
    );
    let req = pb.request(0);
    assert_eq!(req["method"], json!("eth_estimateUserOperationGas"));
    assert_eq!(
        req["params"],
        json!([op().to_rpc(), format!("0x{}", "e0".repeat(20))])
    );

    let pb = Playback::new(vec![ok(
        1,
        json!({ "preVerificationGas": "0x1", "verificationGasLimit": "0x1" }),
    )]);
    let e = AaClient::bundler(&pb, &stack())
        .estimate_gas(&op(), &stack())
        .unwrap_err();
    assert!(e.explain().contains("callGasLimit missing"));
}

#[test]
fn send_returns_the_accepted_hash_and_maps_aa_errors() {
    let h = format!("0x{}", "ab".repeat(32));
    let pb = Playback::new(vec![ok(1, json!(h))]);
    let c = AaClient::bundler(&pb, &stack());
    assert_eq!(c.send(&op(), &stack()), Ok([0xab; 32]));
    assert_eq!(pb.request(0)["method"], json!("eth_sendUserOperation"));

    for (code, want) in [
        (-32500, "rejected the operation in simulation"),
        (-32501, "paymaster rejected"),
        (-32503, "approval window had closed"),
        (-32001, "requires an API key"),
        (-32600, "refused the request's size"),
        (-32999, "refused the operation"),
    ] {
        let pb = Playback::new(vec![rpc_err(200, code, "AA23 reverted", None)]);
        let e = AaClient::bundler(&pb, &stack())
            .send(&op(), &stack())
            .unwrap_err();
        assert!(e.explain().contains(want), "{code}: {}", e.explain());
        assert!(e
            .explain()
            .contains(&format!("(bundler: {code} AA23 reverted)")));
    }
}

#[test]
fn a_receipt_is_none_until_mined_then_read_strictly() {
    let hash = [0xab; 32];
    let pb = Playback::new(vec![
        ok(1, Value::Null),
        ok(
            2,
            json!({
                "userOpHash": format!("0x{}", "ab".repeat(32)),
                "sender": format!("0x{}", "11".repeat(20)),
                "nonce": "0x0",
                "success": true,
                "actualGasCost": "0x2386f26fc10000",
                "actualGasUsed": "0x1",
                "logs": [],
                "receipt": {
                    "transactionHash": format!("0x{}", "cd".repeat(32)),
                    "blockNumber": "0x1f4",
                },
            }),
        ),
    ]);
    let c = AaClient::bundler(&pb, &stack());
    assert_eq!(c.receipt(&hash), Ok(None));
    assert_eq!(
        c.receipt(&hash),
        Ok(Some(OpReceipt {
            user_op_hash: hash,
            success: true,
            actual_gas_cost: 10_000_000_000_000_000,
            transaction_hash: [0xcd; 32],
            block_number: 500,
        }))
    );
    assert_eq!(
        pb.request(1)["method"],
        json!("eth_getUserOperationReceipt")
    );
    assert_eq!(
        pb.request(1)["params"],
        json!([format!("0x{}", "ab".repeat(32))])
    );
    assert_eq!(pb.request(1)["id"], json!(2), "ids count up per client");
}

#[test]
fn a_receipt_for_another_operation_is_refused() {
    // REVIEWER-APPS3 on #1643: the bundler must answer for the hash asked about.
    let pb = Playback::new(vec![ok(
        1,
        json!({
            "userOpHash": format!("0x{}", "ee".repeat(32)),
            "success": true,
            "actualGasCost": "0x1",
            "receipt": {
                "transactionHash": format!("0x{}", "cd".repeat(32)),
                "blockNumber": "0x1",
            },
        }),
    )]);
    let e = AaClient::bundler(&pb, &stack())
        .receipt(&[0xab; 32])
        .unwrap_err();
    assert!(matches!(e, AaError::BadResponse(Service::Bundler, _)));
    assert!(e.explain().contains("another operation"), "{}", e.explain());
}
