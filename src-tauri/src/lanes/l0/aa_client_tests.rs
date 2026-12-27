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
fn a_receipt_must_identify_a_real_transaction_distinct_from_the_operation() {
    for (tx, height) in [("ab", "0x1"), ("00", "0x1"), ("cd", "0x0")] {
        let pb = Playback::new(vec![ok(
            1,
            json!({
                "userOpHash": format!("0x{}", "ab".repeat(32)),
                "success": true, "actualGasCost": "0x1",
                "receipt": { "transactionHash": format!("0x{}", tx.repeat(32)), "blockNumber": height },
            }),
        )]);
        assert!(matches!(
            AaClient::bundler(&pb, &stack()).receipt(&[0xab; 32]),
            Err(AaError::BadResponse(Service::Bundler, _))
        ));
    }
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

// ------------------------------------------------------------------------------ SEND-FIX B8

/// Every reason the sponsor can answer a client with (citrate-bundler `sponsor/src/sponsor.ts`,
/// `calldata-policy.ts`, `account-origin.ts`, `limits.ts` at f913725c). The KYC verdicts behind
/// `kyc_refused` stay in the sponsor's log and never reach a client. A reason added there needs
/// an arm in `sponsor_reason_known` and a line here.
const SPONSOR_REASONS: &[&str] = &[
    "account_already_deployed",
    "account_creation_required",
    "account_not_a_factory_clone",
    "account_not_deployed",
    "batch_too_large",
    "call_data_not_canonical",
    "call_data_not_execute",
    "call_data_too_large",
    "call_not_allowed",
    "chain_clock_drift",
    "chain_unavailable",
    "cost_above_cap",
    "daily_budget_spent",
    "deposit_below_floor",
    "digest_mismatch",
    "empty_call_data_without_deploy",
    "factory_data_not_create_account",
    "factory_not_block0",
    "fee_above_attestor_ceiling",
    "init_code_too_large",
    "internal_error",
    "kyc_refused",
    "limiter_unavailable",
    "locked_out",
    "mint_call_malformed",
    "mint_recipient_not_sender",
    "mint_simulation_unavailable",
    "mint_would_revert",
    "op_gas_above_cap",
    "op_over_chain_size_cap",
    "paymaster_entry_point_mismatch",
    "paymaster_paused",
    "rate_limited",
    "sender_not_factory_address",
    "sign_failed",
    "sponsor_key_mismatch",
    "transfer_recipient_not_pq_account",
    "value_on_contract_call",
    "zero_cost_op",
];

/// The gate's refusal reasons (citrate-bundler `gate/src/anon-sponsored.ts` at f913725c) that
/// reach a client inside a message, with the JSON-RPC code `gate/src/server.ts` gives each.
const GATE_REASON_WORDS: &[(i64, &str)] = &[
    (-32001, "entry_point_not_ours"),
    (-32001, "malformed_op"),
    (-32001, "not_sponsored"),
    (-32001, "creation_proof_malformed"),
    (-32001, "factory_implementation_mismatch"),
    (-32001, "sponsor_key_mismatch"),
    (-32001, "sponsor_signature_invalid"),
    (-32001, "sponsorship_window_closed"),
    (-32001, "sponsorship_not_yet_valid"),
    (-32001, "paymaster_refused"),
    (-32001, "chain_unavailable"),
    (-32001, "limiter_unavailable"),
    (-32001, "op_hash_not_keyless"),
    (-32001, "simulation_unavailable"),
    (-32602, "duplicate_op"),
    (-32602, "approval_resend_limit"),
    (-32602, "approval_not_charged"),
];

fn sponsor_refusal(reason: &str) -> AaError {
    AaError::Rpc {
        service: Service::Sponsor,
        code: -32001,
        message: reason.into(),
        retry_after_sec: None,
    }
}

fn gate_refusal(code: i64, message: &str) -> AaError {
    AaError::Rpc {
        service: Service::Bundler,
        code,
        message: message.into(),
        retry_after_sec: None,
    }
}

#[test]
fn every_sponsor_reason_has_its_own_plain_sentence() {
    for reason in SPONSOR_REASONS {
        assert!(
            sponsor_reason_known(reason).is_some(),
            "{reason} has no sentence"
        );
        let e = sponsor_refusal(reason);
        let plain = e.plain();
        assert_ne!(plain, "the sponsor refused the operation", "{reason}");
        assert!(!plain.contains(reason), "{reason} shown raw: {plain}");
        assert!(!plain.contains('_'), "{reason}: {plain}");
        assert!(!plain.contains("-32001"), "{reason}: {plain}");
        assert_eq!(e.detail(), format!("sponsor: -32001 {reason}"));
    }
    // A reason Core has never seen still reads as a sentence, and its code is kept for support.
    let e = sponsor_refusal("something_new");
    assert_eq!(e.plain(), "the sponsor refused the operation");
    assert_eq!(e.detail(), "sponsor: -32001 something_new");
}

#[test]
fn every_gate_reason_has_its_own_plain_sentence() {
    for (code, reason) in GATE_REASON_WORDS {
        let message = if *code == -32602 {
            format!("anonymous op refused: {reason} (this sponsored op was already submitted)")
        } else {
            format!("API key required: anonymous access covers only sponsored ops from block-0 PQAccounts ({reason})")
        };
        let e = gate_refusal(*code, &message);
        let plain = e.plain();
        assert_ne!(
            plain,
            bundler_code(*code),
            "{reason} fell to the code's text"
        );
        assert!(!plain.contains(reason), "{reason} shown raw: {plain}");
        assert!(!plain.contains('_'), "{reason}: {plain}");
        assert!(!plain.contains("API key"), "{reason}: {plain}");
        assert!(!plain.contains(&code.to_string()), "{reason}: {plain}");
        assert_eq!(e.detail(), format!("bundler: {code} {message}"));
    }
    // The gate's other answers, by their text or their code.
    for (code, message, want) in [
        (
            -32003,
            "bundler upstream unreachable",
            "could not be reached",
        ),
        (
            -32002,
            "paymaster precheck: paymaster has no EntryPoint deposit (AA31 would follow)",
            "paymaster check refused",
        ),
        (
            -32602,
            "sponsored op gas 30000000 is above the per-op cap 24000000",
            "more gas than the sponsor pays",
        ),
        (
            -32602,
            "op size: op over the chain size cap",
            "larger than the network accepts",
        ),
        (
            -32005,
            "rate limit exceeded (anonymous per-account); retry after 60s",
            "limiting requests",
        ),
    ] {
        let plain = gate_refusal(code, message).plain();
        assert!(plain.contains(want), "{message}: {plain}");
        assert!(!plain.contains(&code.to_string()), "{plain}");
    }
}

#[test]
fn the_plain_sentence_never_carries_a_code_and_the_detail_always_does() {
    let cases = [
        (
            AaError::Unreachable(Service::Bundler, "io: connection reset by peer".into()),
            "Citrate's bundler could not be reached",
            "bundler: unreachable: io: connection reset by peer",
        ),
        (
            AaError::Http(Service::Sponsor, 502),
            "Citrate's sponsor answered with an error",
            "sponsor: HTTP 502",
        ),
        (
            AaError::Http(Service::Bundler, 429),
            "Citrate's bundler is limiting requests",
            "bundler: HTTP 429",
        ),
        (
            AaError::Http(Service::Bundler, 413),
            "Citrate's bundler refused the request as too large",
            "bundler: HTTP 413",
        ),
        (
            AaError::BadResponse(Service::Sponsor, "paymasterData missing".into()),
            "Citrate's sponsor sent an answer Core cannot read",
            "sponsor: unreadable answer: paymasterData missing",
        ),
        (
            AaError::Rpc {
                service: Service::Sponsor,
                code: -32005,
                message: "rate_limited".into(),
                retry_after_sec: Some(170),
            },
            "the sponsor is limiting requests from this account or address; try again in 3 min",
            "sponsor: -32005 rate_limited",
        ),
    ];
    for (e, plain, detail) in cases {
        assert_eq!(e.plain(), plain);
        assert_eq!(e.detail(), detail);
        assert!(!e.plain().contains('('), "{}", e.plain());
    }
    // The one-line form (the mint card) is unchanged for a refusal: sentence, then the code.
    let e = sponsor_refusal("kyc_refused");
    assert_eq!(e.explain(), format!("{} ({})", e.plain(), e.detail()));
}

#[test]
fn only_an_answer_core_could_not_read_leaves_a_send_unresolved() {
    // The bundler may have taken the operation.
    for e in [
        AaError::Unreachable(Service::Bundler, "timed out".into()),
        AaError::Http(Service::Bundler, 502),
        AaError::BadResponse(Service::Bundler, "not a JSON object".into()),
        gate_refusal(-32003, "bundler upstream unreachable"),
        gate_refusal(
            -32602,
            "anonymous op refused: duplicate_op (this sponsored op was already submitted)",
        ),
        gate_refusal(
            -32602,
            "anonymous op refused: approval_resend_limit (this sponsored op was already submitted)",
        ),
    ] {
        assert!(e.outcome_unknown_on_send(), "{e:?}");
    }
    // The bundler said no: nothing is on its way.
    for e in [
        gate_refusal(-32500, "AA23 reverted"),
        gate_refusal(-32602, "sponsored op gas 30000000 is above the per-op cap 24000000"),
        gate_refusal(-32001, "API key required: anonymous access covers only sponsored ops from block-0 PQAccounts (sponsorship_window_closed)"),
        gate_refusal(-32521, "the op's inner call reverts in simulation; not relayed"),
        gate_refusal(-32005, "rate limit exceeded (anonymous per-ip); retry after 60s"),
    ] {
        assert!(!e.outcome_unknown_on_send(), "{e:?}");
    }
}

// ------------------------------------------------------------------------------ SEND-FIX2: -32004

/// The bundler's receipt answer for an operation whose bundle the network refused
/// (citrate-bundler: error -32004, `op_dropped: <text>` or `bundle_refused: <text>`).
#[test]
fn a_refused_bundle_reads_as_a_plain_sentence_with_its_reason() {
    let dropped = gate_refusal(
        -32004,
        "op_dropped: the EntryPoint refused the operation: AA25 invalid account nonce",
    );
    assert_eq!(
        dropped.refused_after_send(),
        Some(SendRefusal {
            dropped: true,
            why: "the account's next operation number was already used".into(),
        })
    );
    let plain = dropped.plain();
    assert!(plain.contains("the bundler dropped it"), "{plain}");
    assert!(plain.contains("was already used"), "{plain}");
    for raw in ["AA25", "-32004", "op_dropped", "EntryPoint", "nonce"] {
        assert!(!plain.contains(raw), "{raw} in the member's copy: {plain}");
    }
    assert_eq!(
        dropped.detail(),
        "bundler: -32004 op_dropped: the EntryPoint refused the operation: AA25 invalid account nonce"
    );

    let retried = gate_refusal(
        -32004,
        "bundle_refused: transaction gas limit 31000000 exceeds block gas limit",
    );
    assert_eq!(
        retried.refused_after_send(),
        Some(SendRefusal {
            dropped: false,
            why: "the bundle needed more gas than one block allows".into(),
        })
    );
    let plain = retried.plain();
    assert!(plain.contains("will try again"), "{plain}");
    assert!(plain.contains("more gas than one block allows"), "{plain}");
    assert!(
        !plain.contains("31000000") && !plain.contains('_'),
        "{plain}"
    );

    // A reason Core has no words for is not shown raw: it is in the details.
    let unknown = gate_refusal(-32004, "op_dropped: node said: zxcv 0x1234");
    let plain = unknown.plain();
    assert!(
        plain.contains("the reason it gave is in the details"),
        "{plain}"
    );
    assert!(!plain.contains("zxcv"), "{plain}");
    assert!(unknown.detail().contains("zxcv 0x1234"));

    // -32004 with neither reason word is not read as either, and still has a sentence.
    let odd = gate_refusal(-32004, "something else");
    assert_eq!(odd.refused_after_send(), None);
    assert_eq!(
        odd.plain(),
        "the network refused the bundle that carried the operation"
    );
    // Only the bundler's -32004 is this answer: another code, or the sponsor, is not.
    assert_eq!(
        gate_refusal(-32602, "op_dropped: x").refused_after_send(),
        None
    );
    assert_eq!(sponsor_refusal("op_dropped: x").refused_after_send(), None);
    // After a send it is a refusal the bundler answered, never an unknown outcome.
    assert!(!dropped.outcome_unknown_on_send());
}

/// R2-3: the reason word of a -32004 answer is matched whole, with its colon. `op_unknown` (the
/// bundler has no record of the operation) is not a refusal, and its sentence does not say one.
#[test]
fn only_the_two_reason_words_are_a_refusal_and_op_unknown_is_named() {
    let unknown = gate_refusal(
        -32004,
        "op_unknown: this bundler has no record of the operation",
    );
    assert_eq!(unknown.refused_after_send(), None);
    let plain = unknown.plain();
    assert!(plain.contains("has no record of the operation"), "{plain}");
    assert!(!plain.contains("refused"), "{plain}");
    assert!(!plain.contains("op_unknown"), "{plain}");
    assert!(unknown.detail().contains("op_unknown"));

    for near in [
        "op_unknown",
        "op_droppedx: y",
        "op_dropped",
        "op_dropped y",
        "OP_DROPPED: y",
        "x op_dropped: y",
        "bundle_refusedx: y",
        "bundle_refused",
        "op_: y",
        "",
    ] {
        assert_eq!(
            gate_refusal(-32004, near).refused_after_send(),
            None,
            "{near:?} was read as a refusal"
        );
    }
    assert!(gate_refusal(-32004, "op_dropped: y")
        .refused_after_send()
        .is_some_and(|r| r.dropped));
    assert!(gate_refusal(-32004, "bundle_refused: y")
        .refused_after_send()
        .is_some_and(|r| !r.dropped));
    // An empty reason after the colon is still the word.
    assert!(gate_refusal(-32004, "op_dropped:")
        .refused_after_send()
        .is_some_and(|r| r.dropped));
}

// ------------------------------------------------------------------ no receipt, with a word (0.6.2)

/// citrate-bundler's answer for an operation with no receipt: JSON-RPC error -32004 whose message
/// starts with one word (`CitrateOps.ts`, `citrateNoReceiptAnswer`).
fn no_receipt(word: &str, text: &str, dropped: bool, known: bool) -> Result<(u16, Value), String> {
    rpc_err(
        200,
        -32004,
        &format!("{word}: {text}"),
        Some(json!({
            "userOpHash": format!("0x{}", "ab".repeat(32)),
            "reason": if known { text } else { word },
            "dropped": dropped,
            "failures": 1,
            "known": known,
        })),
    )
}

fn standing_of(answer: Result<(u16, Value), String>) -> Result<OpStanding, AaError> {
    let pb = Playback::new(vec![answer]);
    AaClient::bundler(&pb, &stack()).standing(&[0xab; 32])
}

/// An older bundler answers `null` for every operation that has no receipt: that still means
/// "waiting", and a receipt is still a receipt.
#[test]
fn a_null_receipt_is_still_waiting_and_a_receipt_is_still_included() {
    assert_eq!(standing_of(ok(1, Value::Null)), Ok(OpStanding::Waiting));
    let included = standing_of(ok(
        1,
        json!({
            "userOpHash": format!("0x{}", "ab".repeat(32)),
            "success": false,
            "actualGasCost": "0x1",
            "receipt": {
                "transactionHash": format!("0x{}", "cd".repeat(32)),
                "blockNumber": "0x1f4",
            },
        }),
    ));
    assert!(
        matches!(&included, Ok(OpStanding::Included(r)) if !r.success && r.block_number == 500),
        "{included:?}"
    );
}

/// "No record" is not a refusal and not an outcome: the bundler keeps its record in memory, so
/// after a restart it answers this for an operation that can still be included.
#[test]
fn a_bundler_with_no_record_of_the_operation_is_neither_a_refusal_nor_an_outcome() {
    let s = standing_of(no_receipt(
        "op_unknown",
        "this bundler has no record of the operation",
        false,
        false,
    ))
    .expect("not an error");
    let OpStanding::NoRecord { detail } = &s else {
        panic!("{s:?}");
    };
    assert!(
        detail.contains("-32004") && detail.contains("op_unknown"),
        "{detail}"
    );
}

#[test]
fn a_refused_send_that_the_bundler_tries_again_is_not_final() {
    let s = standing_of(no_receipt(
        "bundle_refused",
        "the EntryPoint refused the operation: AA25 invalid account nonce",
        false,
        true,
    ))
    .expect("not an error");
    let OpStanding::SendRefused { cause, detail } = &s else {
        panic!("{s:?}");
    };
    assert!(detail.contains("AA25"), "{detail}");
    assert!(
        !cause.contains("AA25") && !cause.contains("32004"),
        "{cause}"
    );
}

/// A dropped operation is final, and its cause is a sentence: the service's own words (and any
/// code in them) are the detail.
#[test]
fn a_dropped_operation_is_final_and_its_cause_is_a_plain_sentence() {
    let cases = [
        (
            "no longer valid at bundling: the sponsor approval ended (the last send was refused: internal error: gas limit)",
            "approval",
        ),
        (
            "the operation is no longer in the mempool (it stopped being valid, or a newer one replaced it)",
            "replaced",
        ),
        (
            "the EntryPoint refused the operation: AA33 reverted 0x08c379a0",
            "entry point",
        ),
        ("some words this version has never seen -32000 0xdead", "did not accept"),
    ];
    let mut causes = vec![];
    for (text, expect) in cases {
        let s = standing_of(no_receipt("op_dropped", text, true, true)).expect("not an error");
        let OpStanding::Dropped { cause, detail } = &s else {
            panic!("{s:?}");
        };
        assert!(cause.contains(expect), "{text}: {cause}");
        assert!(
            detail.contains(text.split(':').next().unwrap_or(text)),
            "{detail}"
        );
        for raw in ["AA", "0x", "-32", "op_dropped", "mempool"] {
            assert!(!cause.contains(raw), "{raw} in the member's words: {cause}");
        }
        causes.push(*cause);
    }
    causes.dedup();
    assert_eq!(causes.len(), 4, "each case has its own sentence");
}

/// A word this version does not know under the same code: not final, no cause claimed.
#[test]
fn an_unknown_no_receipt_word_claims_nothing() {
    let s =
        standing_of(no_receipt("op_parked", "held for later", false, true)).expect("not an error");
    let OpStanding::Unexplained { detail } = &s else {
        panic!("{s:?}");
    };
    assert!(detail.contains("op_parked"), "{detail}");
}

/// Only the bundler's -32004 is read this way: any other failure of the read stays a failure.
#[test]
fn other_receipt_failures_stay_failures() {
    for answer in [
        rpc_err(
            200,
            -32603,
            "internal error: op_dropped: not this code",
            None,
        ),
        rpc_err(200, -32005, "rate limit exceeded", None),
        Err("connection reset".to_string()),
    ] {
        assert!(standing_of(answer).is_err());
    }
    // The sponsor never answers a receipt; its -32004 is not the bundler's.
    let e = AaError::Rpc {
        service: Service::Sponsor,
        code: -32004,
        message: "op_dropped: x".into(),
        retry_after_sec: None,
    };
    assert_eq!(no_receipt_standing(&e), None);
}
