//! Tests for one call from the member PQAccount (`pq_call`, PQ-SEND PS-1).
//!
//! The chain, the sponsor and the bundler are test doubles that record what they were asked, so
//! every refusal is shown to happen before any service is asked (nothing signed or sent).

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::lanes::l0::aa_client::Service;
use crate::lanes::l0::pq_member_account::op_hash;
use citrate_wallet_core::pq_account::PqKey;

fn stack() -> AaStack {
    AaStack {
        chain_id: 40204,
        entry_point: [0xe0; 20],
        factory: [0xfa; 20],
        implementation: [0x1a; 20],
        paymaster: [0x9a; 20],
        bundler_url: "https://bundler.example/rpc".into(),
        sponsor_url: "https://bundler.example/paymaster".into(),
    }
}

fn a(x: &[u8; 20]) -> String {
    format!("0x{}", hex::encode(x))
}

/// The chain as the RPC answers: code and balance per address, the nonce and the gas price.
struct Chain {
    code: HashMap<String, Vec<u8>>,
    balance: HashMap<String, u128>,
    seen: RefCell<Vec<String>>,
}

impl Chain {
    fn new() -> Self {
        Self {
            code: HashMap::new(),
            balance: HashMap::new(),
            seen: RefCell::new(vec![]),
        }
    }
    fn with_code(mut self, at: &[u8; 20], code: Vec<u8>) -> Self {
        self.code.insert(a(at), code);
        self
    }
    fn with_balance(mut self, at: &[u8; 20], wei: u128) -> Self {
        self.balance.insert(a(at), wei);
        self
    }
}

impl RpcTransport for Chain {
    fn call(&self, body: Value) -> Result<Value, crate::rpc::RpcError> {
        let method = body["method"].as_str().unwrap_or_default().to_string();
        self.seen.borrow_mut().push(method.clone());
        let addr = body["params"][0]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        let result = match method.as_str() {
            "eth_getCode" => json!(format!(
                "0x{}",
                hex::encode(self.code.get(&addr).cloned().unwrap_or_default())
            )),
            "eth_getBalance" => json!(format!(
                "0x{:x}",
                self.balance.get(&addr).copied().unwrap_or(0)
            )),
            "eth_gasPrice" => json!("0x3b9aca00"),
            "eth_call" => {
                let data = body["params"][0]["data"].as_str().unwrap_or_default();
                assert!(data.starts_with("0x35567e1a"), "getNonce only");
                json!(format!("0x{:064x}", 5))
            }
            other => panic!("unexpected {other}"),
        };
        Ok(json!({ "jsonrpc": "2.0", "id": body["id"], "result": result }))
    }
}

/// The sponsor and the bundler as one recorder.
struct Services {
    seen: RefCell<Vec<(String, Value)>>,
    receipt: Value,
}

impl Services {
    fn new() -> Self {
        Self {
            seen: RefCell::new(vec![]),
            receipt: Value::Null,
        }
    }
    fn methods(&self) -> Vec<String> {
        self.seen
            .borrow()
            .iter()
            .map(|(_, r)| r["method"].as_str().unwrap_or_default().to_string())
            .collect()
    }
}

impl JsonRpcPost for &Services {
    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        _t: Duration,
        _h: &[(&'static str, String)],
    ) -> Result<(u16, Vec<u8>), String> {
        let req: Value = serde_json::from_slice(body).expect("json");
        self.seen.borrow_mut().push((url.to_string(), req.clone()));
        let pm = |data: &str| {
            json!({
                "paymaster": format!("0x{}", "9a".repeat(20)),
                "paymasterData": data,
                "paymasterVerificationGasLimit": "0x30d40",
                "paymasterPostOpGasLimit": "0x0",
            })
        };
        let result = match req["method"].as_str().unwrap_or_default() {
            "eth_supportedEntryPoints" => json!([format!("0x{}", "e0".repeat(20))]),
            "pm_getPaymasterStubData" => pm("0x00"),
            "pm_getPaymasterData" => pm("0x5150"),
            "eth_estimateUserOperationGas" => json!({
                "preVerificationGas": "0x64",
                "verificationGasLimit": "0x3e8",
                "callGasLimit": "0x2710",
            }),
            "eth_getUserOperationReceipt" => self.receipt.clone(),
            other => panic!("unexpected {other}"),
        };
        let out = json!({ "jsonrpc": "2.0", "id": req["id"], "result": result });
        Ok((200, serde_json::to_vec(&out).expect("json")))
    }
}

struct Member {
    key: PqKey,
    account: MemberAccount,
}

fn member() -> Member {
    let key = PqKey::generate();
    let account = member_account(&stack(), key.public_key_hash(), [0x77; 20]).expect("account");
    Member { key, account }
}

fn clone_code() -> Vec<u8> {
    clone_runtime_code(&[0x1a; 20])
}

const FRIEND: [u8; 20] = [0xf1; 20];
const CONTRACT: [u8; 20] = [0xc0; 20];

fn run(m: &Member, chain: Chain, req: &CallRequest) -> (Result<PreparedOp, String>, Vec<String>) {
    let svc = Services::new();
    let s = stack();
    let sponsor = AaClient::new(&svc, s.sponsor_url.clone(), Service::Sponsor);
    let bundler = AaClient::new(&svc, s.bundler_url.clone(), Service::Bundler);
    let rpc = RpcClient::with_transport(chain);
    let out = prepare_call(
        &rpc,
        &sponsor,
        &bundler,
        &s,
        &m.account,
        m.key.public_key(),
        req,
    );
    (out, svc.methods())
}

fn transfer(to: [u8; 20], value: u128) -> CallRequest {
    CallRequest {
        to,
        value,
        data: vec![],
    }
}

// ------------------------------------------------------------------------------ parsing

#[test]
fn a_plain_transfer_and_a_contract_call_parse() {
    let t = parse_request(&a(&FRIEND), "1000", "").expect("transfer");
    assert_eq!(t, transfer(FRIEND, 1000));
    assert!(t.is_transfer());
    assert_eq!(
        parse_request(&a(&FRIEND), "1", "0x").expect("0x"),
        transfer(FRIEND, 1)
    );
    let c = parse_request(&a(&CONTRACT), "", "0x3ccfd60b").expect("call");
    assert_eq!(c.value, 0);
    assert_eq!(c.data, vec![0x3c, 0xcf, 0xd6, 0x0b]);
    assert!(!c.is_transfer());
}

#[test]
fn malformed_or_empty_calls_are_refused() {
    let zero = format!("0x{}", "00".repeat(20));
    assert!(parse_request(&zero, "1", "")
        .unwrap_err()
        .contains("zero address"));
    assert!(parse_request(&a(&FRIEND), "0", "")
        .unwrap_err()
        .contains("nothing to send"));
    assert!(parse_request(&a(&FRIEND), "", "0x").is_err());
    assert!(parse_request("0x1234", "1", "").is_err());
    assert!(parse_request(&a(&FRIEND), "1.5", "").is_err());
    assert!(parse_request(&a(&FRIEND), "-1", "").is_err());
    assert!(
        parse_request(&a(&CONTRACT), "0", "0x3ccf").is_err(),
        "no selector"
    );
    assert!(parse_request(&a(&CONTRACT), "0", "0xzz").is_err());
}

// ------------------------------------------------------------------------------ refusals

#[test]
fn a_recipient_with_no_code_is_refused_before_any_service_is_asked() {
    let m = member();
    let chain = Chain::new()
        .with_code(&m.account.address, clone_code())
        .with_balance(&m.account.address, 10_000);
    let (out, asked) = run(&m, chain, &transfer(FRIEND, 1000));
    let e = out.unwrap_err();
    assert!(e.contains("has no code"), "{e}");
    assert!(e.contains("Nothing was signed or sent"), "{e}");
    assert!(asked.is_empty(), "no sponsor or bundler call: {asked:?}");
}

#[test]
fn a_contract_call_to_an_address_with_no_code_is_refused_too() {
    let m = member();
    let chain = Chain::new().with_code(&m.account.address, clone_code());
    let req = CallRequest {
        to: CONTRACT,
        value: 0,
        data: vec![0x3c, 0xcf, 0xd6, 0x0b],
    };
    let (out, asked) = run(&m, chain, &req);
    assert!(out.unwrap_err().contains("has no code"));
    assert!(asked.is_empty());
}

#[test]
fn a_plain_transfer_to_a_contract_that_is_not_a_member_account_is_refused() {
    let m = member();
    let chain = Chain::new()
        .with_code(&m.account.address, clone_code())
        .with_balance(&m.account.address, 10_000)
        .with_code(&CONTRACT, vec![0x60, 0x80, 0x60, 0x40]);
    let (out, asked) = run(&m, chain, &transfer(CONTRACT, 1000));
    assert!(out.unwrap_err().contains("not a member account"));
    assert!(asked.is_empty());
    // A clone of ANOTHER implementation is not this network's member account either.
    let chain = Chain::new()
        .with_code(&m.account.address, clone_code())
        .with_balance(&m.account.address, 10_000)
        .with_code(&CONTRACT, clone_runtime_code(&[0x2b; 20]));
    assert!(run(&m, chain, &transfer(CONTRACT, 1000)).0.is_err());
}

#[test]
fn a_send_to_the_account_itself_is_refused() {
    let m = member();
    let chain = Chain::new()
        .with_code(&m.account.address, clone_code())
        .with_balance(&m.account.address, 10_000);
    let (out, asked) = run(&m, chain, &transfer(m.account.address, 1));
    assert!(out.unwrap_err().contains("your own member account"));
    assert!(asked.is_empty());
}

#[test]
fn value_from_an_account_not_on_chain_or_above_its_balance_is_refused() {
    let m = member();
    // Not deployed: holds nothing.
    let chain = Chain::new().with_code(&FRIEND, clone_code());
    let (out, asked) = run(&m, chain, &transfer(FRIEND, 1));
    assert!(out.unwrap_err().contains("not on the network yet"));
    assert!(asked.is_empty());
    // Deployed but short.
    let chain = Chain::new()
        .with_code(&FRIEND, clone_code())
        .with_code(&m.account.address, clone_code())
        .with_balance(&m.account.address, 999);
    let (out, asked) = run(&m, chain, &transfer(FRIEND, 1000));
    let e = out.unwrap_err();
    assert!(e.contains("999 wei") && e.contains("1000 wei"), "{e}");
    assert!(asked.is_empty());
}

#[test]
fn foreign_code_at_the_members_own_address_is_refused() {
    let m = member();
    let chain = Chain::new()
        .with_code(&FRIEND, clone_code())
        .with_code(&m.account.address, vec![0x60, 0x00]);
    let (out, asked) = run(&m, chain, &transfer(FRIEND, 1));
    assert!(out.unwrap_err().contains("not a PQAccount clone"));
    assert!(asked.is_empty());
}

// ------------------------------------------------------------------------------ the op

#[test]
fn a_plain_transfer_to_a_member_account_is_sponsored_as_execute_to_value_empty() {
    let m = member();
    let chain = Chain::new()
        .with_code(&FRIEND, clone_code())
        .with_code(&m.account.address, clone_code())
        .with_balance(&m.account.address, 5_000);
    let (out, asked) = run(&m, chain, &transfer(FRIEND, 5_000));
    let p = out.expect("prepared");
    assert_eq!(
        asked,
        [
            "eth_supportedEntryPoints",
            "pm_getPaymasterStubData",
            "eth_estimateUserOperationGas",
            "pm_getPaymasterData"
        ]
    );
    assert_eq!(p.op.call_data, execute_calldata(&FRIEND, 5_000, &[]));
    assert_eq!(p.op.sender, m.account.address);
    assert!(!p.deploying, "a funded account is already on chain");
    assert_eq!(p.op.factory, None);
    assert!(p.op.signature.is_empty(), "nothing signed by the member");
    assert_eq!(p.hash, op_hash(&p.op, &stack()));
    assert!(p.max_cost_wei > 0);
}

#[test]
fn a_zero_value_contract_call_may_deploy_the_account() {
    let m = member();
    let chain = Chain::new().with_code(&CONTRACT, vec![0x60, 0x80]);
    let req = CallRequest {
        to: CONTRACT,
        value: 0,
        data: vec![0x3c, 0xcf, 0xd6, 0x0b],
    };
    let (out, _) = run(&m, chain, &req);
    let p = out.expect("prepared");
    assert!(p.deploying);
    assert_eq!(p.op.factory, Some([0xfa; 20]));
    assert_eq!(p.op.factory_data, m.account.factory_data);
    assert_eq!(p.op.call_data, execute_calldata(&CONTRACT, 0, &req.data));
}

#[test]
fn a_bundler_without_the_networks_entry_point_is_refused_before_the_sponsor() {
    struct OtherEp(RefCell<Vec<String>>);
    impl JsonRpcPost for &OtherEp {
        fn post_json(
            &self,
            _u: &str,
            body: &[u8],
            _t: Duration,
            _h: &[(&'static str, String)],
        ) -> Result<(u16, Vec<u8>), String> {
            let req: Value = serde_json::from_slice(body).expect("json");
            self.0
                .borrow_mut()
                .push(req["method"].as_str().unwrap_or_default().to_string());
            let out = json!({ "jsonrpc": "2.0", "id": req["id"], "result": [format!("0x{}", "11".repeat(20))] });
            Ok((200, serde_json::to_vec(&out).expect("json")))
        }
    }
    let m = member();
    let svc = OtherEp(RefCell::new(vec![]));
    let s = stack();
    let rpc = RpcClient::with_transport(
        Chain::new()
            .with_code(&FRIEND, clone_code())
            .with_code(&m.account.address, clone_code())
            .with_balance(&m.account.address, 5),
    );
    let out = prepare_call(
        &rpc,
        &AaClient::new(&svc, s.sponsor_url.clone(), Service::Sponsor),
        &AaClient::new(&svc, s.bundler_url.clone(), Service::Bundler),
        &s,
        &m.account,
        m.key.public_key(),
        &transfer(FRIEND, 5),
    );
    assert!(out.unwrap_err().contains("Nothing was signed or sent"));
    assert_eq!(*svc.0.borrow(), ["eth_supportedEntryPoints"]);
}

// ------------------------------------------------------------------------------ pending + status

fn pending_call(created: Instant) -> PendingCall {
    let m = member();
    PendingCall {
        op: UserOp {
            sender: m.account.address,
            nonce: [0u8; 32],
            factory: None,
            factory_data: vec![],
            call_data: execute_calldata(&FRIEND, 1, &[]),
            call_gas_limit: 1,
            verification_gas_limit: 1,
            pre_verification_gas: 1,
            max_fee_per_gas: 1,
            max_priority_fee_per_gas: 1,
            paymaster: None,
            signature: vec![],
        },
        hash: [0x42; 32],
        account: m.account,
        stack: stack(),
        created,
    }
}

#[test]
fn a_prepared_call_is_taken_once_and_an_expired_one_is_refused() {
    hold("pq-call-test-once".into(), pending_call(Instant::now())).expect("held");
    assert!(take("pq-call-test-once").is_ok());
    assert!(take("pq-call-test-once")
        .err()
        .expect("refused")
        .contains("no longer pending"));
    assert!(take("pq-call-test-unknown").is_err());

    let Some(old) = Instant::now().checked_sub(PENDING_TTL + Duration::from_secs(1)) else {
        return; // a clock this young cannot hold an expired entry
    };
    // hold() drops expired entries, so put the stale one in directly.
    pending()
        .expect("lock")
        .get_or_insert_with(HashMap::new)
        .insert("pq-call-test-stale".into(), pending_call(old));
    assert!(take("pq-call-test-stale")
        .err()
        .expect("refused")
        .contains("expired"));
}

#[test]
fn the_pending_table_is_bounded() {
    for i in 0..(MAX_PENDING + 3) {
        hold(
            format!("pq-call-test-cap-{i}"),
            pending_call(Instant::now()),
        )
        .expect("held");
    }
    let n = pending()
        .expect("lock")
        .as_ref()
        .map(|m| {
            m.keys()
                .filter(|k| k.starts_with("pq-call-test-cap-"))
                .count()
        })
        .unwrap_or(0);
    assert!(n <= MAX_PENDING, "{n} held");
}

#[test]
fn the_status_reads_the_bundlers_receipt() {
    let mut svc = Services::new();
    let s = stack();
    let h = format!("0x{}", "ab".repeat(32));
    {
        let b = AaClient::new(&svc, s.bundler_url.clone(), Service::Bundler);
        assert_eq!(op_status(&b, &h), Ok(PqCallStatus::Pending));
    }
    svc.receipt = json!({
        "userOpHash": h,
        "success": true,
        "actualGasCost": "0x10",
        "receipt": { "transactionHash": format!("0x{}", "cd".repeat(32)), "blockNumber": "0x2a" },
    });
    let b = AaClient::new(&svc, s.bundler_url.clone(), Service::Bundler);
    assert_eq!(
        op_status(&b, &h),
        Ok(PqCallStatus::Included {
            success: true,
            transaction_hash: format!("0x{}", "cd".repeat(32)),
            block_number: "42".into(),
        })
    );
    assert!(op_status(&b, "0x1234").is_err());
}

#[test]
fn a_lost_bundler_answer_says_the_call_may_have_gone_out() {
    let h = [0x42; 32];
    let refused = send_error(
        AaError::Rpc {
            service: Service::Bundler,
            code: -32602,
            message: "bad".into(),
            retry_after_sec: None,
        },
        &h,
    );
    assert!(refused.contains("Nothing is on chain"));
    let lost = send_error(AaError::Unreachable(Service::Bundler, "reset".into()), &h);
    assert!(
        lost.contains("may have been accepted") && lost.contains(&format!("0x{}", "42".repeat(32)))
    );
}

#[test]
fn the_sponsors_member_refusals_read_as_one_plain_sentence() {
    let rpc = |reason: &str| AaError::Rpc {
        service: Service::Sponsor,
        code: -32001,
        message: reason.into(),
        retry_after_sec: None,
    };
    assert!(rpc("kyc_refused")
        .explain()
        .contains("identity check (KYC) is current"));
    assert!(rpc("mint_would_revert")
        .explain()
        .contains("would fail on the network"));
    assert!(rpc("transfer_recipient_not_pq_account")
        .explain()
        .contains("does not pay for this kind of call"));
}

#[test]
fn the_commands_are_registered_and_permitted() {
    let registry = crate::commands::registry_source();
    let toml = include_str!("../../../permissions/l0-commands.toml");
    for c in [
        "pq_call_account",
        "pq_call_prepare",
        "pq_call_submit",
        "pq_call_cancel",
        "pq_call_status",
    ] {
        assert!(
            registry.contains(&format!("lanes::l0::pq_call::{c},")),
            "{c} registered"
        );
        assert!(toml.contains(&format!("\"{c}\"")), "{c} permitted");
    }
}
