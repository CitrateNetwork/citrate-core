//! Tests for one call from the member PQAccount (`pq_call`, PQ-SEND PS-1).
//!
//! The chain, the sponsor and the bundler are test doubles that record what they were asked, so
//! every refusal is shown to happen before any service is asked (nothing signed or sent).

use std::cell::{Cell, RefCell};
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
    /// `EntryPoint.getNonce` of every account.
    nonce: Cell<u64>,
    /// The nonce read fails (the chain does not answer).
    nonce_down: Cell<bool>,
}

impl Chain {
    fn new() -> Self {
        Self {
            code: HashMap::new(),
            balance: HashMap::new(),
            seen: RefCell::new(vec![]),
            nonce: Cell::new(5),
            nonce_down: Cell::new(false),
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
                if self.nonce_down.get() {
                    return Err(crate::rpc::RpcError::Transport("down".into()));
                }
                json!(format!("0x{:064x}", self.nonce.get()))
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
    /// A JSON-RPC error a method answers with: method -> (code, message).
    refuse: HashMap<String, (i64, String)>,
    /// A method whose answer never arrives (the transport fails).
    lost: Vec<String>,
    /// The bundler's gas estimate.
    estimate: Value,
    /// What `pm_getPaymasterData` signs (`0x` hex).
    paymaster_data: String,
    /// The hash `eth_sendUserOperation` answers with.
    accepts_as: String,
}

impl Services {
    fn new() -> Self {
        Self {
            seen: RefCell::new(vec![]),
            receipt: Value::Null,
            refuse: HashMap::new(),
            lost: vec![],
            estimate: json!({
                "preVerificationGas": "0x64",
                "verificationGasLimit": "0x3e8",
                "callGasLimit": "0x2710",
            }),
            paymaster_data: "0x5150".into(),
            accepts_as: format!("0x{}", "42".repeat(32)),
        }
    }
    fn refusing(mut self, method: &str, code: i64, message: &str) -> Self {
        self.refuse.insert(method.into(), (code, message.into()));
        self
    }
    fn losing(mut self, method: &str) -> Self {
        self.lost.push(method.into());
        self
    }
    fn count(&self, method: &str) -> usize {
        self.methods().iter().filter(|m| *m == method).count()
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
        let method = req["method"].as_str().unwrap_or_default();
        if self.lost.iter().any(|m| m == method) {
            return Err("connection reset".into());
        }
        if let Some((code, message)) = self.refuse.get(method) {
            let out = json!({ "jsonrpc": "2.0", "id": req["id"], "error": { "code": code, "message": message } });
            return Ok((200, serde_json::to_vec(&out).expect("json")));
        }
        let result = match method {
            "eth_supportedEntryPoints" => json!([format!("0x{}", "e0".repeat(20))]),
            "pm_getPaymasterStubData" => pm("0x00"),
            "pm_getPaymasterData" => pm(&self.paymaster_data),
            "eth_estimateUserOperationGas" => self.estimate.clone(),
            "eth_getUserOperationReceipt" => self.receipt.clone(),
            "eth_sendUserOperation" => json!(self.accepts_as),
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
    let (out, asked) = run_with(m, chain, Services::new(), req);
    (out.map_err(|e| e.message), asked)
}

/// [`run`] against chosen services, with the whole refusal (sentence and detail).
fn run_with(
    m: &Member,
    chain: Chain,
    svc: Services,
    req: &CallRequest,
) -> (Result<PreparedOp, CallRefusal>, Vec<String>) {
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
    assert!(
        e.contains("has not set up a member account on this network yet"),
        "{e}"
    );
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
    assert!(out
        .unwrap_err()
        .contains("is not a contract on this network"));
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
    assert!(out
        .unwrap_err()
        .message
        .contains("Nothing was signed or sent"));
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
        to: a(&FRIEND),
        value_wei: "1500000000000000000".into(),
        transfer: true,
        requires_raw_ack: false,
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

// ------------------------------------------------------------------------------ SEND-FIX B4, B7, B8

fn funded(m: &Member) -> Chain {
    Chain::new()
        .with_code(&FRIEND, clone_code())
        .with_code(&m.account.address, clone_code())
        .with_balance(&m.account.address, 10_000)
}

#[test]
fn a_send_to_an_address_with_no_member_account_says_what_is_true() {
    let m = member();
    let chain = Chain::new()
        .with_code(&m.account.address, clone_code())
        .with_balance(&m.account.address, 10_000);
    let (out, asked) = run_with(&m, chain, Services::new(), &transfer(FRIEND, 1000));
    let e = out.unwrap_err();
    assert!(
        e.message
            .contains("has not set up a member account on this network yet"),
        "{e}"
    );
    assert!(e.message.contains("finish their membership"), "{e}");
    // The old text sent the sender to ask for an address they already had.
    assert!(!e.message.contains("has no code"), "{e}");
    assert!(
        !e.message
            .contains("Ask the recipient for their member account address"),
        "{e}"
    );
    assert!(!e.message.contains("E-6"), "{e}");
    assert_eq!(e.detail, None);
    assert!(asked.is_empty());
}

#[test]
fn a_send_over_the_gas_cap_is_called_a_send_and_a_call_a_call() {
    let m = member();
    let over = || {
        let mut svc = Services::new();
        svc.estimate = json!({
            "preVerificationGas": "0x64",
            "verificationGasLimit": "0x3e8",
            // 30,000,000: over the 24,000,000 per-operation cap on its own.
            "callGasLimit": "0x1c9c380",
        });
        svc
    };
    let (out, _) = run_with(&m, funded(&m), over(), &transfer(FRIEND, 1000));
    let e = out.unwrap_err();
    assert!(e.message.contains("this send needs"), "{e}");
    assert!(!e.message.contains("mint"), "{e}");
    assert_eq!(
        e.message
            .to_lowercase()
            .matches("nothing was signed or sent")
            .count(),
        1,
        "{e}"
    );

    let chain = funded(&m).with_code(&CONTRACT, vec![0x60, 0x80]);
    let call = CallRequest {
        to: CONTRACT,
        value: 0,
        data: vec![0x3c, 0xcf, 0xd6, 0x0b],
    };
    let (out, _) = run_with(&m, chain, over(), &call);
    let e = out.unwrap_err();
    assert!(e.message.contains("this call needs"), "{e}");
    assert!(!e.message.contains("mint"), "{e}");
}

#[test]
fn a_sponsor_refusal_is_plain_copy_with_the_code_kept_apart() {
    let m = member();
    let svc = Services::new().refusing("pm_getPaymasterStubData", -32001, "kyc_refused");
    let (out, _) = run_with(&m, funded(&m), svc, &transfer(FRIEND, 1000));
    let e = out.unwrap_err();
    assert!(e.message.contains("identity check (KYC) is current"), "{e}");
    assert!(e.message.ends_with("Nothing was signed or sent."), "{e}");
    for raw in ["-32001", "kyc_refused", "sponsor:"] {
        assert!(!e.message.contains(raw), "{raw} in the member's copy: {e}");
    }
    assert_eq!(e.detail.as_deref(), Some("sponsor: -32001 kyc_refused"));
}

#[test]
fn a_gate_refusal_is_plain_copy_with_the_code_kept_apart() {
    let m = member();
    let svc = Services::new().refusing(
        "eth_estimateUserOperationGas",
        -32001,
        "API key required: anonymous access covers only sponsored ops from block-0 PQAccounts (creation_proof_malformed)",
    );
    let (out, _) = run_with(&m, funded(&m), svc, &transfer(FRIEND, 1000));
    let e = out.unwrap_err();
    assert!(
        e.message
            .contains("could not check how your member account was created"),
        "{e}"
    );
    for raw in ["-32001", "creation_proof_malformed", "API key"] {
        assert!(!e.message.contains(raw), "{raw} in the member's copy: {e}");
    }
    assert!(e.detail.as_deref().is_some_and(
        |d| d.starts_with("bundler: -32001 ") && d.contains("creation_proof_malformed")
    ));
}

#[test]
fn a_refusal_serializes_as_message_and_detail() {
    let v = serde_json::to_value(CallRefusal {
        message: "plain".into(),
        detail: Some("sponsor: -32001 kyc_refused".into()),
    })
    .expect("json");
    assert_eq!(
        v,
        json!({ "message": "plain", "detail": "sponsor: -32001 kyc_refused" })
    );
    assert!(NO_MEMBER_ACCOUNT.contains("no member account yet"));
    assert!(NO_MEMBER_ACCOUNT.contains("Mint your membership first"));
}

// ------------------------------------------------------------------------------ LASTWORK F-11

fn scratch(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let d = std::env::temp_dir().join(format!("pq-call-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).expect("scratch dir");
    d
}

const NOW: u64 = 1_800_000_000;
const HASH42: &str = "0x4242424242424242424242424242424242424242424242424242424242424242";

/// The prepared call of [`pending_call`], with the EntryPoint nonce the test chain answers (5).
fn sent_call() -> PendingCall {
    let mut c = pending_call(Instant::now());
    c.op.nonce[31] = 5;
    c
}

fn bundler_of(svc: &Services) -> AaClient<&Services> {
    AaClient::new(svc, stack().bundler_url.clone(), Service::Bundler)
}

fn included(success: bool) -> Value {
    json!({
        "userOpHash": HASH42,
        "success": success,
        "actualGasCost": "0x10",
        "receipt": { "transactionHash": format!("0x{}", "cd".repeat(32)), "blockNumber": "0x2a" },
    })
}

#[test]
fn an_accepted_call_is_confirmed_and_leaves_no_record() {
    let store = UnresolvedStore::in_dir(&scratch("accepted"));
    let svc = Services::new();
    let c = sent_call();
    let sent = send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW).expect("sent");
    assert_eq!(sent.user_op_hash, HASH42);
    assert!(sent.confirmed);
    assert_eq!(sent.note, None);
    assert_eq!(store.list(), Ok(vec![]));
}

#[test]
fn a_lost_bundler_answer_is_kept_as_unresolved_not_closed_as_failed() {
    let store = UnresolvedStore::in_dir(&scratch("lost"));
    let svc = Services::new().losing("eth_sendUserOperation");
    let c = sent_call();
    let sent = send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW)
        .expect("a lost answer is not a failed send");
    assert_eq!(sent.user_op_hash, HASH42);
    assert!(!sent.confirmed);
    let note = sent.note.expect("a sentence for the member");
    assert!(note.contains("may have been accepted"), "{note}");
    assert!(note.contains(HASH42), "{note}");
    assert!(note.contains("Do not send it again"), "{note}");
    assert!(
        !note.contains("connection reset"),
        "transport text is detail: {note}"
    );
    assert!(sent
        .detail
        .is_some_and(|d| d.contains("bundler: unreachable") && d.contains("connection reset")));

    let kept = store.of(40204, &c.account.address).expect("readable");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].user_op_hash, HASH42);
    assert_eq!(kept[0].nonce, format!("0x{:064x}", 5));
    assert_eq!(kept[0].to, a(&FRIEND));
    assert_eq!(kept[0].value_wei, "1500000000000000000");
    assert!(kept[0].transfer);
    assert_eq!(kept[0].sent_at_secs, NOW);
}

#[test]
fn a_refusal_the_bundler_answered_is_an_error_and_leaves_no_record() {
    let store = UnresolvedStore::in_dir(&scratch("refused"));
    let svc = Services::new().refusing("eth_sendUserOperation", -32500, "AA23 reverted");
    let c = sent_call();
    let e = send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW).expect_err("refused");
    assert!(e.message.contains("signed but not accepted"), "{e}");
    assert!(e.message.contains("Nothing is on chain"), "{e}");
    for raw in ["-32500", "AA23"] {
        assert!(!e.message.contains(raw), "{raw} in the member's copy: {e}");
    }
    assert_eq!(e.detail.as_deref(), Some("bundler: -32500 AA23 reverted"));
    assert_eq!(store.list(), Ok(vec![]));
}

/// The 0.6.1 test of this name, kept (the test ratchet counts names) and now driven through
/// `send_prepared`: an answered refusal says nothing is on chain; a lost answer says the call may
/// have gone out and names its hash.
#[test]
fn a_lost_bundler_answer_says_the_call_may_have_gone_out() {
    let c = sent_call();
    let refused_store = UnresolvedStore::in_dir(&scratch("says-refused"));
    let refused = Services::new().refusing("eth_sendUserOperation", -32602, "bad");
    let e = send_prepared(&bundler_of(&refused), &c, &c.op, &refused_store, NOW)
        .expect_err("an answered refusal");
    assert!(e.message.contains("Nothing is on chain"), "{e}");

    let lost_store = UnresolvedStore::in_dir(&scratch("says-lost"));
    let lost = Services::new().losing("eth_sendUserOperation");
    let sent = send_prepared(&bundler_of(&lost), &c, &c.op, &lost_store, NOW)
        .expect("a lost answer is not a refusal");
    let note = sent.note.expect("a sentence for the member");
    assert!(
        note.contains("may have been accepted") && note.contains(&format!("0x{}", "42".repeat(32))),
        "{note}"
    );
}

#[test]
fn the_gate_losing_the_bundler_or_seeing_a_duplicate_is_unresolved_too() {
    for (code, message) in [
        (-32003, "bundler upstream unreachable"),
        (
            -32602,
            "anonymous op refused: duplicate_op (this sponsored op was already submitted)",
        ),
        (
            -32602,
            "anonymous op refused: approval_resend_limit (this sponsored op was already submitted)",
        ),
    ] {
        let store = UnresolvedStore::in_dir(&scratch("gate"));
        let svc = Services::new().refusing("eth_sendUserOperation", code, message);
        let c = sent_call();
        let sent = send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW).expect("unconfirmed");
        assert!(!sent.confirmed, "{message}");
        assert_eq!(store.list().expect("readable").len(), 1, "{message}");
    }
}

#[test]
fn an_acceptance_under_another_hash_is_unresolved() {
    let store = UnresolvedStore::in_dir(&scratch("otherhash"));
    let mut svc = Services::new();
    svc.accepts_as = format!("0x{}", "99".repeat(32));
    let c = sent_call();
    let sent = send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW).expect("unconfirmed");
    assert!(!sent.confirmed);
    assert_eq!(sent.user_op_hash, HASH42);
    assert_eq!(store.list().expect("readable").len(), 1);
}

#[test]
fn a_new_call_waits_while_the_earlier_one_may_still_be_included() {
    let dir = scratch("waits");
    let store = UnresolvedStore::in_dir(&dir);
    let lost = Services::new().losing("eth_sendUserOperation");
    let c = sent_call();
    send_prepared(&bundler_of(&lost), &c, &c.op, &store, NOW).expect("unconfirmed");

    // No receipt yet, the nonce has not moved, the sponsor's approval has not ended.
    let svc = Services::new();
    let rpc = RpcClient::with_transport(Chain::new());
    for attempt in 0..3 {
        let e = settle_earlier(
            &rpc,
            &bundler_of(&svc),
            &stack(),
            &c.account.address,
            &store,
            NOW + 30,
        )
        .expect_err("a second call must wait");
        assert!(e.message.contains(HASH42), "{attempt}: {e}");
        assert!(e.message.contains("going out twice"), "{attempt}: {e}");
        assert!(e.message.contains("send of 1.5 SALT"), "{attempt}: {e}");
        assert!(
            e.message.ends_with("Nothing new was signed or sent."),
            "{e}"
        );
    }
    // Only the receipt was asked for: no sponsorship, no estimate, no send.
    assert_eq!(
        svc.methods(),
        ["eth_getUserOperationReceipt"; 3],
        "nothing was built or sent"
    );
    assert_eq!(
        store.list().expect("readable").len(),
        1,
        "the record is kept"
    );

    // A restart (a new store over the same folder) still knows.
    let again = UnresolvedStore::in_dir(&dir);
    assert!(settle_earlier(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &c.account.address,
        &again,
        NOW + 60
    )
    .is_err());
    // Another account, or the same account on another network, is not held up.
    assert_eq!(
        settle_earlier(
            &rpc,
            &bundler_of(&svc),
            &stack(),
            &[0x33; 20],
            &again,
            NOW + 60
        ),
        Ok(())
    );
    let mut other_net = stack();
    other_net.chain_id = 1;
    assert_eq!(
        settle_earlier(
            &rpc,
            &bundler_of(&svc),
            &other_net,
            &c.account.address,
            &again,
            NOW + 60
        ),
        Ok(())
    );
}

#[test]
fn a_retry_after_a_lost_answer_never_sends_twice() {
    // The whole F-11 story against one bundler: the answer to the send is lost, the operation
    // is included anyway, and the member tries the same send again.
    let store = UnresolvedStore::in_dir(&scratch("idempotent"));
    let mut svc = Services::new().losing("eth_sendUserOperation");
    let m = member();
    let mut c = sent_call();
    c.account = m.account.clone();
    c.op.sender = m.account.address;
    let first = send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW).expect("unconfirmed");
    assert!(!first.confirmed);
    assert_eq!(svc.count("eth_sendUserOperation"), 1);

    // It did reach a block: the bundler now has the receipt and the nonce moved on.
    svc.lost.clear();
    svc.receipt = included(true);
    let chain = funded(&m);
    chain.nonce.set(6);
    let rpc = RpcClient::with_transport(chain);

    // The retry is stopped once, with the truth, before anything is built.
    let e = settle_earlier(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        NOW + 20,
    )
    .expect_err("the retry is stopped");
    assert!(e.message.contains("did go through"), "{e}");
    assert!(e.message.contains("block 42"), "{e}");
    assert!(e.message.contains("Nothing new was signed or sent"), "{e}");
    assert!(
        e.message.contains("only if you mean to send a second time"),
        "{e}"
    );
    assert_eq!(
        svc.count("eth_sendUserOperation"),
        1,
        "the transfer went out exactly once"
    );
    assert_eq!(svc.count("pm_getPaymasterData"), 0, "nothing was sponsored");

    // The member has been told; a deliberate second send is theirs to make.
    assert_eq!(store.list(), Ok(vec![]));
    assert_eq!(
        settle_earlier(
            &rpc,
            &bundler_of(&svc),
            &stack(),
            &m.account.address,
            &store,
            NOW + 40
        ),
        Ok(())
    );
}

#[test]
fn an_included_call_that_reverted_says_nothing_moved() {
    let store = UnresolvedStore::in_dir(&scratch("reverted"));
    let c = sent_call();
    send_prepared(
        &bundler_of(&Services::new().losing("eth_sendUserOperation")),
        &c,
        &c.op,
        &store,
        NOW,
    )
    .expect("unconfirmed");
    let mut svc = Services::new();
    svc.receipt = included(false);
    let rpc = RpcClient::with_transport(Chain::new());
    let e = settle_earlier(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &c.account.address,
        &store,
        NOW + 5,
    )
    .expect_err("told once");
    assert!(e.message.contains("the call reverted"), "{e}");
    assert!(e.message.contains("You can start again"), "{e}");
    assert_eq!(store.list(), Ok(vec![]));
}

#[test]
fn a_used_nonce_without_a_receipt_counts_as_included() {
    let store = UnresolvedStore::in_dir(&scratch("nonce"));
    let c = sent_call();
    send_prepared(
        &bundler_of(&Services::new().losing("eth_sendUserOperation")),
        &c,
        &c.op,
        &store,
        NOW,
    )
    .expect("unconfirmed");
    // The bundler has no receipt (it lost the operation's record), but nonce 5 is used.
    let svc = Services::new();
    let chain = Chain::new();
    chain.nonce.set(6);
    let rpc = RpcClient::with_transport(chain);
    let u = &store.list().expect("readable")[0];
    assert_eq!(
        earlier_outcome(&rpc, &bundler_of(&svc), &stack(), u, NOW + 5),
        EarlierOutcome::NonceUsed
    );
    let e = settle_earlier(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &c.account.address,
        &store,
        NOW + 5,
    )
    .expect_err("told once");
    assert!(e.message.contains("most likely that one"), "{e}");
    assert_eq!(store.list(), Ok(vec![]));
}

#[test]
fn a_lapsed_call_is_forgotten_and_the_next_one_carries_the_same_nonce() {
    let store = UnresolvedStore::in_dir(&scratch("lapsed"));
    let m = member();
    let mut c = sent_call();
    c.account = m.account.clone();
    c.op.sender = m.account.address;
    // The sponsor's approval ends 600 s after the send (validUntil, 6 bytes, big endian).
    let until = NOW + 600;
    let mut data = until.to_be_bytes()[2..].to_vec();
    data.extend_from_slice(&[0u8; 6]);
    c.op.paymaster = Some(crate::lanes::l0::aa_userop::PaymasterFields {
        address: [0x9a; 20],
        verification_gas_limit: 1,
        post_op_gas_limit: 0,
        data,
    });
    assert_eq!(sponsor_valid_until(&c.op), until);
    send_prepared(
        &bundler_of(&Services::new().losing("eth_sendUserOperation")),
        &c,
        &c.op,
        &store,
        NOW,
    )
    .expect("unconfirmed");
    let u = store.list().expect("readable")[0].clone();
    assert_eq!(u.valid_until_secs, until);
    assert_eq!(u.lapses_at_secs(), until + VALIDITY_SLACK_SECS);

    let svc = Services::new();
    let rpc = RpcClient::with_transport(funded(&m));
    // One second before the end (plus slack) it still waits.
    assert_eq!(
        earlier_outcome(
            &rpc,
            &bundler_of(&svc),
            &stack(),
            &u,
            u.lapses_at_secs() - 1
        ),
        EarlierOutcome::Waiting { secs_left: 1 }
    );
    // At the end it can no longer be included: forgotten, and a new call may be prepared.
    assert_eq!(
        settle_earlier(
            &rpc,
            &bundler_of(&svc),
            &stack(),
            &m.account.address,
            &store,
            u.lapses_at_secs()
        ),
        Ok(())
    );
    assert_eq!(store.list(), Ok(vec![]));
    // The new call reads the nonce the lapsed one carried, so the two can never both land.
    let (out, _) = run_with(&m, funded(&m), Services::new(), &transfer(FRIEND, 1000));
    assert_eq!(hex0x(&out.expect("prepared").op.nonce), u.nonce);
}

#[test]
fn an_approval_end_core_cannot_read_is_capped_at_the_sponsors_longest_validity() {
    let mut u = Unresolved {
        chain_id: 40204,
        account: a(&[0x11; 20]),
        user_op_hash: HASH42.into(),
        nonce: format!("0x{:064x}", 5),
        to: a(&FRIEND),
        value_wei: "1".into(),
        transfer: true,
        sent_at_secs: NOW,
        valid_until_secs: 0,
    };
    let cap = NOW + MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS;
    assert_eq!(u.lapses_at_secs(), cap);
    // A far-future or never-ending value does not hold the member for longer either.
    u.valid_until_secs = u64::MAX;
    assert_eq!(u.lapses_at_secs(), cap);
    assert_eq!(sponsor_valid_until(&pending_call(Instant::now()).op), 0);
}

#[test]
fn when_neither_the_bundler_nor_the_chain_answers_a_new_call_waits() {
    let store = UnresolvedStore::in_dir(&scratch("unknown"));
    let c = sent_call();
    send_prepared(
        &bundler_of(&Services::new().losing("eth_sendUserOperation")),
        &c,
        &c.op,
        &store,
        NOW,
    )
    .expect("unconfirmed");
    let svc = Services::new().losing("eth_getUserOperationReceipt");
    let chain = Chain::new();
    chain.nonce_down.set(true);
    let rpc = RpcClient::with_transport(chain);
    // Even long after the approval would have ended: without a nonce read Core does not guess.
    let e = settle_earlier(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &c.account.address,
        &store,
        NOW + 100_000,
    )
    .expect_err("waits");
    assert!(e.message.contains("cannot check"), "{e}");
    assert_eq!(store.list().expect("readable").len(), 1);
}

#[test]
fn a_receipt_the_wallet_reads_settles_the_record() {
    let store = UnresolvedStore::in_dir(&scratch("status"));
    let c = sent_call();
    send_prepared(
        &bundler_of(&Services::new().losing("eth_sendUserOperation")),
        &c,
        &c.op,
        &store,
        NOW,
    )
    .expect("unconfirmed");
    let mut svc = Services::new();
    assert_eq!(
        status_and_settle(&bundler_of(&svc), &store, HASH42),
        Ok(PqCallStatus::Pending)
    );
    assert_eq!(store.list().expect("readable").len(), 1, "pending keeps it");
    svc.receipt = included(true);
    assert!(matches!(
        status_and_settle(&bundler_of(&svc), &store, HASH42),
        Ok(PqCallStatus::Included { success: true, .. })
    ));
    assert_eq!(store.list(), Ok(vec![]));
}

#[test]
fn a_damaged_record_is_set_aside_and_stops_one_attempt() {
    let dir = scratch("damaged");
    std::fs::create_dir_all(dir.join("pq_call")).expect("dir");
    std::fs::write(dir.join("pq_call").join("unresolved.json"), b"{ not json").expect("write");
    let store = UnresolvedStore::in_dir(&dir);
    assert!(store.list().is_err());
    let svc = Services::new();
    let rpc = RpcClient::with_transport(Chain::new());
    let e = settle_earlier(&rpc, &bundler_of(&svc), &stack(), &[0x11; 20], &store, NOW)
        .expect_err("refused once");
    assert!(e.message.contains("damaged"), "{e}");
    assert!(e.message.contains("check your balance and activity"), "{e}");
    assert!(e.message.ends_with("Nothing was signed or sent."), "{e}");
    assert!(dir.join("pq_call").join("unresolved.damaged.json").exists());
    assert_eq!(
        settle_earlier(&rpc, &bundler_of(&svc), &stack(), &[0x11; 20], &store, NOW),
        Ok(())
    );
}

#[test]
fn the_record_is_bounded_and_holds_no_secret_fields() {
    let store = UnresolvedStore::in_dir(&scratch("bounded"));
    for i in 0..(MAX_UNRESOLVED as u64 + 3) {
        store
            .put(Unresolved {
                chain_id: 40204,
                account: a(&[0x11; 20]),
                user_op_hash: format!("0x{i:064x}"),
                nonce: format!("0x{i:064x}"),
                to: a(&FRIEND),
                value_wei: "1".into(),
                transfer: true,
                sent_at_secs: NOW + i,
                valid_until_secs: 0,
            })
            .expect("put");
    }
    let all = store.list().expect("readable");
    assert_eq!(all.len(), MAX_UNRESOLVED);
    assert_eq!(all[0].sent_at_secs, NOW + 3, "the oldest went first");
    let text = serde_json::to_string(&all[0]).expect("json");
    for k in ["signature", "key", "seed", "paymasterData"] {
        assert!(!text.to_lowercase().contains(&k.to_lowercase()), "{k}");
    }
}

// ------------------------------------------------------------------------------ the review
// 0.6.2 hardening: what the member reads before approving a member-account call is decoded by
// the transaction ceremony's decoder, and a call it cannot decode needs the raw acknowledgement.

fn erc20_transfer_call(token: [u8; 20], to: [u8; 20], amount: u128) -> CallRequest {
    // transfer(address,uint256)
    let mut data = vec![0xa9, 0x05, 0x9c, 0xbb];
    data.extend_from_slice(&[0u8; 12]);
    data.extend_from_slice(&to);
    data.extend_from_slice(&[0u8; 16]);
    data.extend_from_slice(&amount.to_be_bytes());
    CallRequest {
        to: token,
        value: 0,
        data,
    }
}

#[test]
fn a_plain_send_is_reviewed_as_a_send_with_its_recipient_and_amount() {
    let r = review_of(&transfer([0x22; 20], 5), "local-user");
    assert!(!r.requires_raw_ack);
    assert_eq!(r.destination, a(&[0x22; 20]));
    assert_eq!(r.value_wei, "5");
    assert!(
        r.action.contains("Send 5 wei") && r.action.contains(&a(&[0x22; 20])),
        "{}",
        r.action
    );
    assert_eq!(r.selector, None);
    assert_eq!(r.data, "0x");
    assert_eq!(r.origin, "local-user");
}

#[test]
fn a_call_the_ceremony_decoder_knows_is_reviewed_with_its_function_and_arguments() {
    let r = review_of(
        &erc20_transfer_call([0x33; 20], [0x44; 20], 1_000),
        "local-user",
    );
    assert!(!r.requires_raw_ack, "{r:?}");
    assert_eq!(r.destination, a(&[0x33; 20]));
    assert_eq!(r.selector.as_deref(), Some("0xa9059cbb"));
    // The decoded arguments: who receives, and how much.
    assert!(
        r.action.contains(&a(&[0x44; 20])) && r.action.contains("1000"),
        "{}",
        r.action
    );
}

#[test]
fn a_call_that_cannot_be_decoded_is_shown_raw_and_needs_the_acknowledgement() {
    let call = CallRequest {
        to: [0x33; 20],
        value: 7,
        data: vec![0xde, 0xad, 0xbe, 0xef, 1, 2, 3],
    };
    let r = review_of(&call, "agent:hermes");
    assert!(r.requires_raw_ack);
    assert_eq!(r.action, crate::ceremony::UNRECOGNIZED_ACTION);
    // Nothing is dressed as legible, and nothing is hidden: target, value, selector, every byte.
    assert_eq!(r.destination, a(&[0x33; 20]));
    assert_eq!(r.value_wei, "7");
    assert_eq!(r.selector.as_deref(), Some("0xdeadbeef"));
    assert_eq!(r.data, "0xdeadbeef010203");
    assert_eq!(r.origin, "agent:hermes");
    // The same request with the wrong selector width is still raw, never a decode.
    let short = CallRequest {
        to: [0x33; 20],
        value: 0,
        data: vec![0xa9, 0x05],
    };
    assert!(review_of(&short, "local-user").requires_raw_ack);
}

#[test]
fn the_review_names_who_asked_from_a_closed_list() {
    assert_eq!(call_origin(None), "local-user");
    assert_eq!(call_origin(Some("local-user")), "local-user");
    assert_eq!(call_origin(Some("agent:hermes")), "agent:hermes");
    // Anything else is not a name Core vouches for, and never reads as the member.
    for other in [
        "",
        "Local-User",
        "agent:hermes\nlocal-user",
        "local-user ",
        "https://x.example",
    ] {
        assert_eq!(call_origin(Some(other)), UNKNOWN_ORIGIN, "{other:?}");
    }
    assert_ne!(UNKNOWN_ORIGIN, "local-user");
}

#[test]
fn an_undecodable_call_cannot_be_sent_without_the_acknowledgement() {
    let mut c = pending_call(Instant::now());
    c.requires_raw_ack = true;
    hold("f02-raw-noack".into(), c).expect("hold");
    // No acknowledgement: refused, and the prepared call is gone (it cannot be sent later either).
    let err = take_acknowledged("f02-raw-noack", false)
        .err()
        .expect("refused");
    assert!(
        err.contains("could not be decoded") && err.contains("nothing was sent"),
        "{err}"
    );
    assert!(take_acknowledged("f02-raw-noack", true).is_err());
    // With the acknowledgement it is taken once.
    let mut c = pending_call(Instant::now());
    c.requires_raw_ack = true;
    hold("f02-raw-ack".into(), c).expect("hold");
    assert!(take_acknowledged("f02-raw-ack", true).is_ok());
    // A decoded call needs none.
    hold("f02-decoded".into(), pending_call(Instant::now())).expect("hold");
    assert!(take_acknowledged("f02-decoded", false).is_ok());
}

#[test]
fn the_submit_command_takes_the_acknowledgement_and_the_prepare_command_the_origin() {
    let src = include_str!("pq_call.rs");
    let submit = src
        .split("pub async fn pq_call_submit(")
        .nth(1)
        .expect("submit");
    let head = &submit[..submit.find(") -> ").expect("signature")];
    assert!(head.contains("raw_ack: Option<bool>"), "{head}");
    assert!(submit.contains("take_acknowledged(&ceremony_id, raw_ack == Some(true))"));
    let prepare = src
        .split("pub async fn pq_call_prepare(")
        .nth(1)
        .expect("prepare");
    let head = &prepare[..prepare.find(") -> ").expect("signature")];
    assert!(head.contains("origin: Option<String>"), "{head}");
}
