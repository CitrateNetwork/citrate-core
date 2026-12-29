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
    /// The latest block's timestamp (the network's time); `None` = the block read fails.
    block_time: Cell<Option<u64>>,
    /// The code read fails.
    code_down: Cell<bool>,
    /// The nonce `EntryPoint.getNonce` answers from its `nonce_moves_after`-th read on (the
    /// chain moving on between two reads of one command).
    nonce_then: Cell<Option<(usize, u64)>>,
    nonce_reads: Cell<usize>,
}

impl Chain {
    fn new() -> Self {
        Self {
            code: HashMap::new(),
            balance: HashMap::new(),
            seen: RefCell::new(vec![]),
            nonce: Cell::new(5),
            nonce_down: Cell::new(false),
            block_time: Cell::new(Some(NOW)),
            code_down: Cell::new(false),
            nonce_then: Cell::new(None),
            nonce_reads: Cell::new(0),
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
            // No chain recovery on this basic double. ReconciliationChain provides proof.
            "eth_chainId" => return Err(crate::rpc::RpcError::Transport("unavailable".into())),
            "eth_getCode" => {
                if self.code_down.get() {
                    return Err(crate::rpc::RpcError::Transport(
                        "connect timeout to 203.0.113.7:8545".into(),
                    ));
                }
                json!(format!(
                    "0x{}",
                    hex::encode(self.code.get(&addr).cloned().unwrap_or_default())
                ))
            }
            "eth_getBlockByNumber" => match self.block_time.get() {
                Some(t) => json!({ "number": "0x64", "timestamp": format!("0x{t:x}") }),
                None => return Err(crate::rpc::RpcError::Transport("down".into())),
            },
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
                let read = self.nonce_reads.get();
                self.nonce_reads.set(read + 1);
                let nonce = match self.nonce_then.get() {
                    Some((from, later)) if read >= from => later,
                    _ => self.nonce.get(),
                };
                json!(format!("0x{nonce:064x}"))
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
            // validUntil (6 bytes) | validAfter (6 bytes) | the rest, as the sponsor signs it.
            paymaster_data: format!("0x{:012x}{:012x}5150", NOW + 600, 0),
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
    // SEND-FIX2 S6: the member's sentence speaks in SALT, never in wei.
    assert!(
        e.contains("holds 0.000000000000000999 SALT")
            && e.contains("the 0.000000000000001 SALT this call sends"),
        "{e}"
    );
    assert!(!e.contains("wei"), "{e}");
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
        replaced: vec![],
        checked_at_secs: 0,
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
            // 30,000,000: over the 28,000,000 per-operation cap on its own.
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
fn an_accepted_call_is_confirmed_and_its_record_is_kept_until_its_outcome() {
    let store = UnresolvedStore::in_dir(&scratch("accepted"));
    let mut svc = Services::new();
    let c = sent_call();
    let sent = send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW).expect("sent");
    assert_eq!(sent.user_op_hash, HASH42);
    assert!(sent.confirmed);
    assert_eq!(sent.note, None);
    // SEND-FIX2 S2: the record stays, marked accepted, so a restart before the receipt still
    // knows a call is on its way.
    let kept = store.list().expect("readable");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].user_op_hash, HASH42);
    assert_eq!(kept[0].phase, SendPhase::Accepted);
    let rpc = RpcClient::with_transport(Chain::new());
    let hold = account_hold(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &c.account.address,
        &store,
        NOW + 5,
    );
    assert!(
        hold.unresolved.as_ref().is_some_and(|u| u.accepted),
        "the accepted call is not listed as the hold"
    );
    // Its receipt ends the record.
    svc.receipt = included(true);
    assert!(matches!(
        status_with(&svc, &store, funded(&member())),
        Ok(PqCallStatus::Included { success: true, .. })
    ));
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
    assert_eq!(kept[0].phase, SendPhase::NoAnswer);
    assert_eq!(kept[0].settled, None);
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
    assert!(e.message.contains("could not verify"), "{e}");
    assert_eq!(store.list(), Ok(vec![]));
}

#[test]
fn a_lapsed_call_is_replaced_and_the_next_one_carries_the_same_nonce() {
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
    let chain = funded(&m);
    // One second of the network's time before the end (plus slack) it still waits.
    chain.block_time.set(Some(u.lapses_at_secs() - 1));
    let rpc = RpcClient::with_transport(chain);
    assert_eq!(
        earlier_outcome(&rpc, &bundler_of(&svc), &stack(), &u, NOW + 30),
        EarlierOutcome::Waiting { secs_left: 1 }
    );
    // At the end it can no longer be included: a new call may be prepared. Its record stays,
    // marked lapsed, until that new call has its own record (R2-1).
    rpc.transport().block_time.set(Some(u.lapses_at_secs()));
    assert_eq!(
        settle_earlier(
            &rpc,
            &bundler_of(&svc),
            &stack(),
            &m.account.address,
            &store,
            NOW + 30
        ),
        Ok(())
    );
    let kept = store.list().expect("readable");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].settled, Some(EarlierOutcome::Lapsed));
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
        phase: SendPhase::NoAnswer,
        settled: None,
        checked_at_secs: 0,
        anchored_at_secs: 0,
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
        status_with(&svc, &store, funded(&member())),
        Ok(PqCallStatus::Pending)
    );
    assert_eq!(store.list().expect("readable").len(), 1, "pending keeps it");
    svc.receipt = included(true);
    assert!(matches!(
        status_with(&svc, &store, funded(&member())),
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
                phase: SendPhase::NoAnswer,
                // Calls with a known outcome: only those make room over the cap (the cap test
                // of round 2 covers the ones that still hold).
                settled: Some(EarlierOutcome::NonceUsed),
                checked_at_secs: 0,
                anchored_at_secs: 0,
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

// ------------------------------------------------------------------------------ SEND-FIX2

/// A call whose answer was lost at `NOW`, with a sponsor approval that ends `valid_for` seconds
/// later by the network's time. The member is `m`.
fn lost_call(store: &UnresolvedStore, m: &Member, valid_for: u64) -> Unresolved {
    let mut c = sent_call();
    c.account = m.account.clone();
    c.op.sender = m.account.address;
    let mut data = (NOW + valid_for).to_be_bytes()[2..].to_vec();
    data.extend_from_slice(&[0u8; 6]);
    c.op.paymaster = Some(crate::lanes::l0::aa_userop::PaymasterFields {
        address: [0x9a; 20],
        verification_gas_limit: 1,
        post_op_gas_limit: 0,
        data,
    });
    send_prepared(
        &bundler_of(&Services::new().losing("eth_sendUserOperation")),
        &c,
        &c.op,
        store,
        NOW,
    )
    .expect("unconfirmed");
    store.list().expect("readable")[0].clone()
}

fn hold_of(
    store: &UnresolvedStore,
    m: &Member,
    chain: Chain,
    svc: &Services,
    now: u64,
) -> AccountHold {
    let rpc = RpcClient::with_transport(chain);
    account_hold(
        &rpc,
        &bundler_of(svc),
        &stack(),
        &m.account.address,
        store,
        now,
    )
}

// ---- S1: a hold ends without a new call being prepared

#[test]
fn the_account_read_ends_the_hold_of_a_call_that_can_no_longer_be_included() {
    let dir = scratch("s1-lapsed");
    let store = UnresolvedStore::in_dir(&dir);
    let m = member();
    let u = lost_call(&store, &m, 600);
    let svc = Services::new();

    // While it may still be included, the account read lists it as the hold.
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 100));
    let hold = hold_of(&store, &m, chain, &svc, NOW + 100);
    assert_eq!(
        hold.unresolved.as_ref().map(|v| v.user_op_hash.as_str()),
        Some(HASH42)
    );
    assert!(hold.settled.is_empty());

    // The approval has ended by the network's time. No call is prepared: the account read
    // alone settles it. It is not listed as a hold any longer, and the member is told.
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 600 + VALIDITY_SLACK_SECS));
    let hold = hold_of(&store, &m, chain, &svc, NOW + 800);
    assert_eq!(hold.unresolved, None, "a lapsed call still holds new ones");
    assert_eq!(hold.settled.len(), 1);
    assert_eq!(hold.settled[0].outcome, "lapsed");
    assert_eq!(hold.settled[0].user_op_hash, HASH42);
    let line = &hold.settled[0].message;
    assert!(
        line.contains("the time the sponsor approved it for has ended"),
        "the lapsed line does not say the approval's time has ended"
    );
    assert!(
        line.contains("You can send again"),
        "the lapsed line does not say a new send is possible"
    );
    // Nothing was built, sponsored or sent to find that out.
    assert!(
        svc.methods()
            .iter()
            .all(|m| m == "eth_getUserOperationReceipt"),
        "{:?}",
        svc.methods()
    );

    // It holds after a restart neither (a new store over the same folder), and without asking
    // the services again: the outcome is in the record.
    let again = UnresolvedStore::in_dir(&dir);
    let asked_before = svc.methods().len();
    let chain = funded(&m);
    chain.block_time.set(None);
    let hold = hold_of(&again, &m, chain, &svc, NOW + 900);
    assert_eq!(hold.unresolved, None);
    assert_eq!(hold.settled[0].outcome, "lapsed");
    assert_eq!(svc.methods().len(), asked_before);

    // The record is kept for the next call's nonce check.
    assert_eq!(
        again.list().expect("readable")[0].settled,
        Some(EarlierOutcome::Lapsed)
    );
    let rpc = RpcClient::with_transport(funded(&m));
    let replaced = settle_earlier_bound(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &again,
        NOW + 900,
    )
    .expect("a new call may be prepared");
    assert_eq!(replaced.len(), 1);
    assert_eq!(replaced[0].record.nonce, u.nonce);
    // R2-1: and it stays until the call that replaces it has its own record.
    assert_eq!(again.list().expect("readable").len(), 1);
}

#[test]
fn a_hold_says_when_it_ends_at_the_latest() {
    let store = UnresolvedStore::in_dir(&scratch("s1-ends"));
    let m = member();
    lost_call(&store, &m, 600);
    let svc = Services::new();
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 100));
    let v = hold_of(&store, &m, chain, &svc, NOW + 100)
        .unresolved
        .expect("held");
    // validUntil + slack, less the network's time now.
    assert_eq!(v.ends_in_secs, 600 + VALIDITY_SLACK_SECS - 100);
    assert!(v.checked);
    assert!(!v.accepted);

    // When neither the bundler nor the network answers, the hold is still listed with an end:
    // the bound on this device's clock (the sponsor's longest validity after sending).
    let down = Services::new().losing("eth_getUserOperationReceipt");
    let chain = funded(&m);
    chain.nonce_down.set(true);
    let v = hold_of(&store, &m, chain, &down, NOW + 100)
        .unresolved
        .expect("held");
    assert!(!v.checked);
    assert_eq!(
        v.ends_in_secs,
        MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS - 100
    );
    assert_eq!(store.list().expect("readable")[0].settled, None);
}

#[test]
fn the_account_read_reports_an_included_call_and_the_next_attempt_is_still_told_once() {
    let store = UnresolvedStore::in_dir(&scratch("s1-included"));
    let m = member();
    lost_call(&store, &m, 600);
    let mut svc = Services::new();
    svc.receipt = included(true);
    let chain = funded(&m);
    chain.nonce.set(6);
    let hold = hold_of(&store, &m, chain, &svc, NOW + 20);
    assert_eq!(hold.unresolved, None);
    assert_eq!(hold.settled.len(), 1);
    assert_eq!(hold.settled[0].outcome, "included");
    assert!(hold.settled[0].message.contains("did go through"));
    assert!(hold.settled[0].message.contains("block 42"));
    // The record is not forgotten by a read: a retry made without having seen that line is
    // still stopped once, with the outcome.
    let chain = funded(&m);
    chain.nonce.set(6);
    let rpc = RpcClient::with_transport(chain);
    let e = settle_earlier(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        NOW + 30,
    )
    .expect_err("told once");
    assert!(e.message.contains("did go through"), "{e}");
    assert_eq!(store.list(), Ok(vec![]));
}

#[test]
fn another_accounts_or_networks_call_is_not_this_accounts_hold() {
    let store = UnresolvedStore::in_dir(&scratch("s1-scope"));
    let m = member();
    lost_call(&store, &m, 600);
    let svc = Services::new();
    let other = member();
    assert_eq!(
        hold_of(&store, &other, funded(&other), &svc, NOW + 10),
        AccountHold::default()
    );
    let mut other_net = stack();
    other_net.chain_id = 1;
    let rpc = RpcClient::with_transport(funded(&m));
    assert_eq!(
        account_hold(
            &rpc,
            &bundler_of(&svc),
            &other_net,
            &m.account.address,
            &store,
            NOW + 10
        ),
        AccountHold::default()
    );
    assert!(svc.methods().is_empty(), "nothing was asked for them");
}

#[test]
fn a_settled_record_is_forgotten_a_day_after_its_end() {
    let store = UnresolvedStore::in_dir(&scratch("s1-prune"));
    let m = member();
    lost_call(&store, &m, 600);
    // A call that is known to have used its nonce binds nothing any more: a day is enough.
    store
        .settle(HASH42, &EarlierOutcome::NonceUsed)
        .expect("settled");
    let end = NOW + MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS + SETTLED_KEEP_SECS;
    store.prune(end - 1).expect("prune");
    assert_eq!(store.list().expect("readable").len(), 1);
    store.prune(end).expect("prune");
    assert_eq!(store.list(), Ok(vec![]));
    // R2-1: an ended call (lapsed or dropped) still binds the call that replaces it. This
    // device's clock alone never forgets it, however far it has moved.
    lost_call(&store, &m, 600);
    store
        .settle(HASH42, &EarlierOutcome::Lapsed)
        .expect("settled");
    store.prune(end + 1_000_000).expect("prune");
    assert_eq!(
        store.list().expect("readable").len(),
        1,
        "an ended call was forgotten by the device clock alone"
    );
    store.remove(HASH42).expect("removed");
    // A call with no outcome is never pruned by age.
    lost_call(&store, &m, 600);
    store.prune(end + 1_000_000).expect("prune");
    assert_eq!(store.list().expect("readable").len(), 1);
}

// ---- S2: the record exists before the operation leaves the device

/// A bundler that, when the send reaches it, notes what Core's record held at that moment, and
/// then acts as told.
struct AtSend<'a> {
    store: &'a UnresolvedStore,
    record_at_send: RefCell<Option<Vec<Unresolved>>>,
    then: Then,
}

enum Then {
    /// The answer never arrives.
    Lose,
    /// The process dies while the send is in flight.
    Die,
    /// A concurrent wallet read sees an exact receipt before the send returns.
    Receipt { acknowledged: bool, accepted: bool },
}

impl JsonRpcPost for &AtSend<'_> {
    fn post_json(
        &self,
        _url: &str,
        body: &[u8],
        _t: Duration,
        _h: &[(&'static str, String)],
    ) -> Result<(u16, Vec<u8>), String> {
        let req: Value = serde_json::from_slice(body).expect("json");
        assert_eq!(req["method"], "eth_sendUserOperation");
        *self.record_at_send.borrow_mut() = Some(self.store.list().expect("readable"));
        match self.then {
            Then::Lose => Err("connection reset".into()),
            Then::Die => panic!("the app was closed while the send was in flight"),
            Then::Receipt {
                acknowledged,
                accepted,
            } => {
                self.store
                    .settle(
                        HASH42,
                        &EarlierOutcome::Included {
                            success: false,
                            transaction_hash: hex0x(&[0xcd; 32]),
                            block_number: "42".into(),
                        },
                    )
                    .expect("receipt");
                if acknowledged {
                    self.store.remove(HASH42).expect("acknowledged");
                }
                if accepted {
                    let reply = json!({"jsonrpc":"2.0","id":req["id"],"result":HASH42});
                    Ok((200, serde_json::to_vec(&reply).expect("response")))
                } else {
                    Err("connection reset".into())
                }
            }
        }
    }
}

#[test]
fn a_late_submit_reply_never_recreates_or_downgrades_the_receipt() {
    for acknowledged in [true, false] {
        for accepted in [true, false] {
            let store = UnresolvedStore::in_dir(&scratch("receipt-before-send"));
            let c = sent_call();
            let probe = AtSend {
                store: &store,
                record_at_send: RefCell::new(None),
                then: Then::Receipt {
                    acknowledged,
                    accepted,
                },
            };
            let bundler = AaClient::new(&probe, stack().bundler_url.clone(), Service::Bundler);
            let answer = send_prepared(&bundler, &c, &c.op, &store, NOW).expect("send");
            assert_eq!(answer.confirmed, accepted);
            store
                .settle(HASH42, &EarlierOutcome::NonceUsed)
                .expect("late poll");
            let kept = store.list().expect("journal");
            if acknowledged {
                assert!(kept.is_empty());
            } else {
                assert_eq!(kept.len(), 1);
                assert!(matches!(
                    kept[0].settled,
                    Some(EarlierOutcome::Included { success: false, .. })
                ));
            }
        }
    }
}

#[test]
fn the_record_is_written_before_the_operation_leaves_the_device() {
    let store = UnresolvedStore::in_dir(&scratch("s2-first"));
    let c = sent_call();
    let probe = AtSend {
        store: &store,
        record_at_send: RefCell::new(None),
        then: Then::Lose,
    };
    let bundler = AaClient::new(&probe, stack().bundler_url.clone(), Service::Bundler);
    send_prepared(&bundler, &c, &c.op, &store, NOW).expect("unconfirmed");
    let at_send = probe
        .record_at_send
        .borrow()
        .clone()
        .expect("the send was reached");
    assert_eq!(at_send.len(), 1, "no record when the operation left");
    assert_eq!(at_send[0].user_op_hash, HASH42);
    assert_eq!(at_send[0].nonce, format!("0x{:064x}", 5));
    assert_eq!(at_send[0].phase, SendPhase::Sending);
    // Afterwards it is marked with what Core knows of the answer.
    assert_eq!(
        store.list().expect("readable")[0].phase,
        SendPhase::NoAnswer
    );
}

#[test]
fn a_send_cut_off_in_flight_still_holds_a_new_call_after_a_restart() {
    let dir = scratch("s2-cut");
    let m = member();
    let mut c = sent_call();
    c.account = m.account.clone();
    c.op.sender = m.account.address;
    {
        let store = UnresolvedStore::in_dir(&dir);
        let probe = AtSend {
            store: &store,
            record_at_send: RefCell::new(None),
            then: Then::Die,
        };
        let bundler = AaClient::new(&probe, stack().bundler_url.clone(), Service::Bundler);
        let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = send_prepared(&bundler, &c, &c.op, &store, NOW);
        }));
        assert!(died.is_err(), "the send was cut off");
    }
    // A new process: only the folder is left.
    let store = UnresolvedStore::in_dir(&dir);
    let kept = store.of(40204, &m.account.address).expect("readable");
    assert_eq!(kept.len(), 1, "nothing is left to stop a second send");
    assert_eq!(kept[0].phase, SendPhase::Sending);
    // Before any new send is allowed, the bundler is asked for that hash.
    let svc = Services::new();
    let rpc = RpcClient::with_transport(funded(&m));
    let e = settle_earlier(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        NOW + 20,
    )
    .expect_err("a new call waits");
    assert!(e.message.contains(HASH42), "{e}");
    assert_eq!(svc.methods(), ["eth_getUserOperationReceipt"]);
    assert_eq!(
        svc.seen.borrow()[0].1["params"][0],
        json!(HASH42),
        "asked for the cut-off operation's hash"
    );
    // And the wallet shows it as a hold with an end.
    let hold = hold_of(&store, &m, funded(&m), &svc, NOW + 20);
    assert!(hold
        .unresolved
        .is_some_and(|v| !v.accepted && v.ends_in_secs > 0));

    // It did land: the retry is stopped with the outcome, and nothing goes out twice.
    let mut svc = Services::new();
    svc.receipt = included(true);
    let chain = funded(&m);
    chain.nonce.set(6);
    let rpc = RpcClient::with_transport(chain);
    let e = settle_earlier(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        NOW + 40,
    )
    .expect_err("told once");
    assert!(e.message.contains("did go through"), "{e}");
    assert_eq!(svc.count("eth_sendUserOperation"), 0);
}

#[test]
fn when_the_record_cannot_be_written_nothing_is_sent() {
    // The record's folder cannot be made: a file stands where it should be.
    let dir = scratch("s2-nowrite");
    std::fs::write(dir.join("pq_call"), b"not a folder").expect("write");
    let store = UnresolvedStore::in_dir(&dir);
    let svc = Services::new();
    let c = sent_call();
    let e = send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW).expect_err("not sent");
    assert_eq!(svc.count("eth_sendUserOperation"), 0, "it was sent anyway");
    assert!(e.message.contains("was not sent"), "{e}");
    assert!(e.message.contains("Nothing is on chain"), "{e}");
}

#[test]
fn a_record_from_before_the_phase_field_still_reads_and_holds() {
    let dir = scratch("s2-oldformat");
    std::fs::create_dir_all(dir.join("pq_call")).expect("dir");
    let m = member();
    let old = json!([{
        "chainId": 40204,
        "account": a(&m.account.address),
        "userOpHash": HASH42,
        "nonce": format!("0x{:064x}", 5),
        "to": a(&FRIEND),
        "valueWei": "1",
        "transfer": true,
        "sentAtSecs": NOW,
        "validUntilSecs": NOW + 600,
    }]);
    std::fs::write(
        dir.join("pq_call").join("unresolved.json"),
        serde_json::to_vec(&old).expect("json"),
    )
    .expect("write");
    let store = UnresolvedStore::in_dir(&dir);
    let kept = store.list().expect("the earlier format reads");
    assert_eq!(kept[0].phase, SendPhase::NoAnswer);
    assert_eq!(kept[0].settled, None);
    let svc = Services::new();
    assert!(hold_of(&store, &m, funded(&m), &svc, NOW + 10)
        .unresolved
        .is_some());
}

/// A record whose nonce Core cannot read can never be checked against the chain. It still ends:
/// by time, as every hold does.
#[test]
fn a_record_core_cannot_check_against_the_chain_still_ends_by_time() {
    let dir = scratch("s1-unreadable-nonce");
    std::fs::create_dir_all(dir.join("pq_call")).expect("dir");
    let m = member();
    let odd = json!([{
        "chainId": 40204,
        "account": a(&m.account.address),
        "userOpHash": HASH42,
        "nonce": "not a nonce",
        "to": a(&FRIEND),
        "valueWei": "1",
        "transfer": true,
        "sentAtSecs": NOW,
        "validUntilSecs": NOW + 600,
    }]);
    std::fs::write(
        dir.join("pq_call").join("unresolved.json"),
        serde_json::to_vec(&odd).expect("json"),
    )
    .expect("write");
    let store = UnresolvedStore::in_dir(&dir);
    let svc = Services::new();
    // While its approval runs it holds, with its end stated.
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 60));
    let hold = hold_of(&store, &m, chain, &svc, NOW + 60);
    let v = hold.unresolved.expect("held while it may be included");
    assert_eq!(v.ends_in_secs, 540 + VALIDITY_SLACK_SECS);
    // Past the end by the network's time it holds nothing, and a new call may be prepared.
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 600 + VALIDITY_SLACK_SECS));
    let hold = hold_of(&store, &m, chain, &svc, NOW + 800);
    assert_eq!(hold.unresolved, None, "an unreadable record holds for ever");
    assert_eq!(hold.settled[0].outcome, "lapsed");
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 600 + VALIDITY_SLACK_SECS));
    let replaced = settle_earlier_bound(
        &RpcClient::with_transport(chain),
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        NOW + 800,
    )
    .expect("a new call is allowed");
    assert_eq!(replaced.len(), 1);
    // R2-1: the ended record stays until the call that replaces it has its own record.
    assert_eq!(store.list().expect("readable").len(), 1);
}

// ---- S3: the network's time, and a nonce that binds the replacement

#[test]
fn the_end_of_a_hold_is_judged_by_the_networks_time_not_this_devices_clock() {
    let store = UnresolvedStore::in_dir(&scratch("s3-clock"));
    let m = member();
    let u = lost_call(&store, &m, 600);
    let svc = Services::new();
    // This device's clock is two hours ahead of the network when the call is sent and after.
    let ahead = Unresolved {
        sent_at_secs: NOW + 7200,
        ..u.clone()
    };
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 30));
    let rpc = RpcClient::with_transport(chain);
    // 30 s after sending: by the device's clock the approval ended long ago; by the network's
    // it has 570 s left (plus slack). The call can still be included, so it holds.
    assert_eq!(
        earlier_outcome(&rpc, &bundler_of(&svc), &stack(), &ahead, NOW + 7230),
        EarlierOutcome::Waiting {
            secs_left: 570 + VALIDITY_SLACK_SECS
        }
    );
    // A device clock that stands still does not lengthen the hold either: the network's time
    // ends it.
    rpc.transport()
        .block_time
        .set(Some(NOW + 600 + VALIDITY_SLACK_SECS));
    assert_eq!(
        earlier_outcome(&rpc, &bundler_of(&svc), &stack(), &u, NOW),
        EarlierOutcome::Lapsed
    );
}

#[test]
fn without_the_networks_time_only_the_sponsors_longest_validity_ends_a_hold() {
    let store = UnresolvedStore::in_dir(&scratch("s3-notime"));
    let m = member();
    let u = lost_call(&store, &m, 600);
    let svc = Services::new();
    let chain = funded(&m);
    chain.block_time.set(None);
    let rpc = RpcClient::with_transport(chain);
    // Past validUntil by this device's clock, but the network's time cannot be read: no guess.
    let longest = MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS;
    assert_eq!(
        earlier_outcome(&rpc, &bundler_of(&svc), &stack(), &u, NOW + 1000),
        EarlierOutcome::Waiting {
            secs_left: longest - 1000
        }
    );
    // The bound still ends it: a hold always has an end.
    assert_eq!(
        earlier_outcome(&rpc, &bundler_of(&svc), &stack(), &u, NOW + longest),
        EarlierOutcome::Lapsed
    );
    // A sponsor approval far in the future is bounded the same way, network time or not.
    let far = Unresolved {
        valid_until_secs: u64::MAX,
        ..u
    };
    assert_eq!(far.secs_left(Some(NOW), NOW + longest), 0);
    assert_eq!(far.secs_left(Some(NOW), NOW + 20), longest - 20);
}

#[test]
fn a_call_that_replaces_a_lapsed_one_must_carry_its_nonce() {
    let store = UnresolvedStore::in_dir(&scratch("s3-nonce"));
    let m = member();
    let u = lost_call(&store, &m, 600);
    let lapsed_at = NOW + 600 + VALIDITY_SLACK_SECS;

    // The lapsed call's nonce (5) is still unused when Core checks it, and is used by the time
    // the new call reads it (the earlier call was included in between after all).
    let svc = Services::new();
    let chain = funded(&m);
    chain.block_time.set(Some(lapsed_at));
    chain.nonce_then.set(Some((1, 6)));
    let rpc = RpcClient::with_transport(chain);
    let sponsor = AaClient::new(&svc, stack().sponsor_url.clone(), Service::Sponsor);
    let replaced = settle_earlier_bound(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        NOW + 800,
    )
    .expect("lapsed: a new call may be prepared");
    assert_eq!(replaced.len(), 1);
    let e = prepare_replacing(
        &replaced,
        &rpc,
        &sponsor,
        &bundler_of(&svc),
        &stack(),
        &m.account,
        m.key.public_key(),
        &transfer(FRIEND, 1000),
    )
    .expect_err("the new call would be a second send");
    assert!(
        e.message.contains("was included while Core was preparing"),
        "{e}"
    );
    assert!(e.message.contains(HASH42), "{e}");
    assert!(e.message.contains("Nothing new was signed or sent"), "{e}");
    assert_eq!(svc.count("eth_sendUserOperation"), 0);

    // With the nonce unmoved the replacement is prepared, on the very nonce the lapsed call had.
    let store = UnresolvedStore::in_dir(&scratch("s3-nonce-ok"));
    lost_call(&store, &m, 600);
    let chain = funded(&m);
    chain.block_time.set(Some(lapsed_at));
    let rpc = RpcClient::with_transport(chain);
    let replaced = settle_earlier_bound(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        NOW + 800,
    )
    .expect("lapsed");
    let prepared = prepare_replacing(
        &replaced,
        &rpc,
        &sponsor,
        &bundler_of(&svc),
        &stack(),
        &m.account,
        m.key.public_key(),
        &transfer(FRIEND, 1000),
    )
    .expect("prepared");
    assert_eq!(hex0x(&prepared.op.nonce), u.nonce);
    // No earlier call to replace: nothing binds the nonce.
    assert_eq!(nonce_still_free(&prepared.op.nonce, &[]), Ok(()));
}

// ---- the bundler's answer for a refused bundle (-32004)

#[test]
fn a_refused_bundle_is_shown_as_refused_not_as_pending() {
    let store = UnresolvedStore::in_dir(&scratch("refused-status"));
    let m = member();
    let u = lost_call(&store, &m, 600);

    // The bundler still holds it and tries again: refused, not dropped; the hold stays.
    let retry = Services::new().refusing(
        "eth_getUserOperationReceipt",
        -32004,
        "bundle_refused: the EntryPoint refused the operation: AA95 out of gas",
    );
    let st = status_with(&retry, &store, funded(&m)).expect("a status");
    let PqCallStatus::Refused {
        dropped,
        message,
        detail,
    } = &st
    else {
        panic!("{st:?} is not refused");
    };
    assert!(!dropped);
    assert_eq!(message, "the bundle ran out of gas");
    assert!(detail
        .as_deref()
        .is_some_and(|d| d.contains("-32004") && d.contains("AA95")));
    assert_eq!(store.list().expect("readable")[0].settled, None);
    assert!(hold_of(&store, &m, funded(&m), &retry, NOW + 10)
        .unresolved
        .is_some());

    // Dropped: it will not be sent again. The status says so (after reading the account's
    // nonce, R2-2), and the hold ends.
    let gone = Services::new().refusing(
        "eth_getUserOperationReceipt",
        -32004,
        "op_dropped: the EntryPoint refused the operation: AA32 paymaster expired or not due",
    );
    let st = status_with(&gone, &store, funded(&m)).expect("a status");
    assert!(
        matches!(&st, PqCallStatus::Refused { dropped: true, message, .. } if message == "the sponsor's approval had expired"),
        "{st:?}"
    );
    let wire = serde_json::to_value(&st).expect("json");
    assert_eq!(wire["state"], "refused");
    assert_eq!(wire["dropped"], true);
    let hold = hold_of(&store, &m, funded(&m), &gone, NOW + 20);
    assert_eq!(hold.unresolved, None);
    assert_eq!(hold.settled[0].outcome, "dropped");
    let line = &hold.settled[0].message;
    assert!(
        line.contains("refused by the network"),
        "the dropped line does not say refused"
    );
    assert!(
        line.contains("the sponsor's approval had expired"),
        "the dropped line does not give the reason"
    );
    for raw in ["AA32", "-32004", "op_dropped"] {
        assert!(!line.contains(raw), "{raw} in the member's copy");
    }
    assert!(hold.settled[0]
        .detail
        .as_deref()
        .is_some_and(|d| d.contains("AA32")));

    // The call that replaces a dropped one is bound to its nonce, like a lapsed one's.
    let rpc = RpcClient::with_transport(funded(&m));
    let replaced = settle_earlier_bound(
        &rpc,
        &bundler_of(&gone),
        &stack(),
        &m.account.address,
        &store,
        NOW + 30,
    )
    .expect("a new call may be prepared");
    assert_eq!(replaced[0].record.nonce, u.nonce);
}

#[test]
fn a_dropped_operation_whose_nonce_was_used_is_not_called_dropped() {
    let store = UnresolvedStore::in_dir(&scratch("refused-nonce"));
    let m = member();
    let u = lost_call(&store, &m, 600);
    let gone = Services::new().refusing(
        "eth_getUserOperationReceipt",
        -32004,
        "op_dropped: replaced",
    );
    let chain = funded(&m);
    chain.nonce.set(6);
    let rpc = RpcClient::with_transport(chain);
    assert_eq!(
        earlier_outcome(&rpc, &bundler_of(&gone), &stack(), &u, NOW + 5),
        EarlierOutcome::NonceUsed
    );
    // A -32004 answer Core cannot place (neither reason word) ends nothing.
    let odd = Services::new().refusing("eth_getUserOperationReceipt", -32004, "something else");
    let rpc = RpcClient::with_transport(funded(&m));
    assert!(matches!(
        earlier_outcome(&rpc, &bundler_of(&odd), &stack(), &u, NOW + 5),
        EarlierOutcome::Waiting { .. }
    ));
    assert!(op_status(&bundler_of(&odd), HASH42).is_err());
}

// ---- S6: no chain-client text in the member's sentence

#[test]
fn a_failed_chain_read_is_a_plain_sentence_with_the_clients_text_kept_apart() {
    let m = member();
    let chain = funded(&m);
    chain.code_down.set(true);
    let (out, asked) = run_with(&m, chain, Services::new(), &transfer(FRIEND, 1));
    let e = out.expect_err("refused");
    assert!(e.message.contains("could not read the recipient"), "{e}");
    assert!(e.message.ends_with("Nothing was signed or sent."), "{e}");
    for raw in ["203.0.113.7", "timeout", "transport", "8545"] {
        assert!(
            !e.message.to_lowercase().contains(raw),
            "{raw} in the member's copy: {e}"
        );
    }
    assert!(
        e.detail
            .as_deref()
            .is_some_and(|d| d.contains("203.0.113.7")),
        "{:?}",
        e.detail
    );
    assert!(asked.is_empty());
    // The same holds for the pub String forms other callers use.
    let rpc = RpcClient::with_transport({
        let c = funded(&m);
        c.code_down.set(true);
        c
    });
    let s = check_recipient(&rpc, &stack(), &m.account.address, &transfer(FRIEND, 1))
        .expect_err("refused");
    assert!(!s.contains("203.0.113.7"), "{s}");
    let s = check_funds(&rpc, &stack(), &m.account.address, 1).expect_err("refused");
    assert!(s.contains("could not read your member account"), "{s}");
    assert!(!s.contains("203.0.113.7"), "{s}");
}

// ------------------------------------------------------------------ SEND-FIX2 round 2 (R2-1..3)

fn prepare_after(
    replaced: &[Replaced],
    rpc: &RpcClient<Chain>,
    svc: &Services,
    m: &Member,
    to: [u8; 20],
) -> Result<PreparedOp, CallRefusal> {
    let sponsor = AaClient::new(svc, stack().sponsor_url.clone(), Service::Sponsor);
    prepare_replacing(
        replaced,
        rpc,
        &sponsor,
        &bundler_of(svc),
        &stack(),
        &m.account,
        m.key.public_key(),
        &transfer(to, 1000),
    )
}

fn settle_at(
    store: &UnresolvedStore,
    m: &Member,
    rpc: &RpcClient<Chain>,
    svc: &Services,
    now: u64,
) -> Result<Vec<Replaced>, CallRefusal> {
    settle_earlier_bound(
        rpc,
        &bundler_of(svc),
        &stack(),
        &m.account.address,
        store,
        now,
    )
}

/// The new call a member approves in place of the ended ones: same account, same nonce, its
/// own id.
fn replacing_call(m: &Member, replaced: &[Replaced]) -> PendingCall {
    let mut c = sent_call();
    c.hash = [0x43; 32];
    c.account = m.account.clone();
    c.op.sender = m.account.address;
    c.replaced = replaced.iter().map(|r| r.record.clone()).collect();
    c
}

fn status_with(
    svc: &Services,
    store: &UnresolvedStore,
    chain: Chain,
) -> Result<PqCallStatus, String> {
    let rpc = RpcClient::with_transport(chain);
    status_and_settle(&rpc, &bundler_of(svc), &stack(), store, HASH42)
}

/// R2-1 (clock): the nonce binding outlives a prepare that is not sent. This device's clock
/// stepped forward, so the hold ended by the device bound while the approval still runs by the
/// network's time. The first prepared call is abandoned and the earlier call lands after all.
/// The next prepare must be told, not let go.
#[test]
fn an_ended_call_still_binds_after_a_prepare_that_was_abandoned() {
    let store = UnresolvedStore::in_dir(&scratch("r2-abandoned"));
    let m = member();
    let u = lost_call(&store, &m, 600);
    let svc = Services::new();
    let chain = funded(&m);
    // The network: 100 s after the send, the approval runs 500 s more. This device: 4000 s on.
    chain.block_time.set(Some(NOW + 100));
    let rpc = RpcClient::with_transport(chain);
    let late = NOW + 4000;

    // The wallet's own read ends the hold and says what a new send does.
    let hold = account_hold(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        late,
    );
    assert_eq!(hold.unresolved, None);
    assert_eq!(hold.settled[0].outcome, "lapsed");
    assert!(
        hold.settled[0].message.contains("takes the place of"),
        "the lapsed line does not say a new send replaces the earlier one"
    );

    let replaced = settle_at(&store, &m, &rpc, &svc, late).expect("a new call is allowed");
    assert_eq!(replaced.len(), 1);
    assert_eq!(replaced[0].record.nonce, u.nonce);
    let first = prepare_after(&replaced, &rpc, &svc, &m, FRIEND).expect("prepared");
    assert_eq!(hex0x(&first.op.nonce), u.nonce);
    // The record is still there: nothing has replaced it yet.
    let kept = store.list().expect("readable");
    assert_eq!(
        kept.len(),
        1,
        "the ended record went at prepare, not at send"
    );
    assert_eq!(kept[0].user_op_hash, HASH42);

    // The member cancels that review. The earlier call is included after all.
    rpc.transport().nonce.set(6);
    let e = settle_at(&store, &m, &rpc, &svc, late + 60)
        .expect_err("the next prepare is told the earlier call landed");
    assert!(
        e.message.contains("was included"),
        "the refusal does not say an operation was included"
    );
    assert!(e.message.contains("Nothing new was signed or sent"));
    assert_eq!(svc.count("eth_sendUserOperation"), 0);
    // Told once: a deliberate second send then goes on, unbound, on the next nonce.
    let replaced = settle_at(&store, &m, &rpc, &svc, late + 120).expect("told once");
    assert!(replaced.is_empty());
    assert!(store.list().expect("readable").is_empty());
}

/// R2-1: the same when the first prepare after the settle is refused (here: its recipient).
#[test]
fn an_ended_call_still_binds_after_a_prepare_that_was_refused() {
    let store = UnresolvedStore::in_dir(&scratch("r2-refused-prepare"));
    let m = member();
    lost_call(&store, &m, 600);
    let svc = Services::new();
    let chain = funded(&m);
    chain.block_time.set(None);
    let rpc = RpcClient::with_transport(chain);
    let replaced = settle_at(&store, &m, &rpc, &svc, NOW + 4000).expect("allowed");
    assert!(prepare_after(&replaced, &rpc, &svc, &m, [0x99; 20]).is_err());
    assert_eq!(store.list().expect("readable").len(), 1);
    // Still bound on the next try: the same nonce is handed out again.
    let again = settle_at(&store, &m, &rpc, &svc, NOW + 4030).expect("allowed");
    assert_eq!(again, replaced);
    rpc.transport().nonce.set(6);
    assert!(settle_at(&store, &m, &rpc, &svc, NOW + 4060).is_err());
}

/// R2-1 (bundler): the bundler says an operation was dropped, the first prepare after it is
/// abandoned, and the operation lands after all.
#[test]
fn a_dropped_call_still_binds_after_a_prepare_that_was_abandoned() {
    let store = UnresolvedStore::in_dir(&scratch("r2-dropped-abandoned"));
    let m = member();
    let u = lost_call(&store, &m, 600);
    let gone = Services::new().refusing(
        "eth_getUserOperationReceipt",
        -32004,
        "op_dropped: no longer in the mempool",
    );
    let rpc = RpcClient::with_transport(funded(&m));
    let replaced = settle_at(&store, &m, &rpc, &gone, NOW + 30).expect("allowed");
    assert_eq!(replaced.len(), 1);
    let first = prepare_after(&replaced, &rpc, &Services::new(), &m, FRIEND).expect("prepared");
    assert_eq!(hex0x(&first.op.nonce), u.nonce);
    assert_eq!(
        store.list().expect("readable").len(),
        1,
        "the dropped record went at prepare, not at send"
    );
    // Abandoned. The "dropped" operation is included.
    rpc.transport().nonce.set(6);
    let e = settle_at(&store, &m, &rpc, &Services::new(), NOW + 90)
        .expect_err("the next prepare is told");
    assert!(e.message.contains("was included"));
    // And the wallet's own read says the same, never "nothing moved".
    let store = UnresolvedStore::in_dir(&scratch("r2-dropped-then-used"));
    lost_call(&store, &m, 600);
    let chain = funded(&m);
    let hold = hold_of(&store, &m, chain, &gone, NOW + 30);
    assert_eq!(hold.settled[0].outcome, "dropped");
    let chain = funded(&m);
    chain.nonce.set(6);
    let hold = hold_of(&store, &m, chain, &gone, NOW + 60);
    assert_eq!(hold.settled[0].outcome, "nonce-used");
    assert!(!hold.settled[0].message.contains("Nothing moved"));
}

/// R2-1: the ended record goes when the replacing call's own record is written and stays, not
/// before. A send the bundler refuses leaves the binding in place.
#[test]
fn the_ended_record_goes_when_the_replacing_calls_record_is_written() {
    let store = UnresolvedStore::in_dir(&scratch("r2-replaced-at-send"));
    let m = member();
    lost_call(&store, &m, 600);
    let svc = Services::new();
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 600 + VALIDITY_SLACK_SECS));
    let rpc = RpcClient::with_transport(chain);
    let replaced = settle_at(&store, &m, &rpc, &svc, NOW + 800).expect("allowed");
    assert_eq!(replaced.len(), 1);
    let c = replacing_call(&m, &replaced);

    // The bundler answers a refusal: nothing went out, so the earlier record still binds.
    let no = Services::new().refusing(
        "eth_sendUserOperation",
        -32602,
        "AA25 invalid account nonce",
    );
    assert!(send_prepared(&bundler_of(&no), &c, &c.op, &store, NOW + 810).is_err());
    let kept = store.list().expect("readable");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].user_op_hash, HASH42);

    // The send goes out (here its answer is lost): the new record carries the nonce from now on.
    let lost = Services::new().losing("eth_sendUserOperation");
    let sent = send_prepared(&bundler_of(&lost), &c, &c.op, &store, NOW + 820).expect("sent");
    assert!(!sent.confirmed);
    let kept = store.list().expect("readable");
    assert_eq!(
        kept.len(),
        1,
        "the ended record stays beside its replacement"
    );
    assert_eq!(kept[0].user_op_hash, hex0x(&c.hash));
    assert_eq!(kept[0].nonce, replaced[0].record.nonce);
    assert_eq!(kept[0].settled, None);
}

/// R2-2: on the status path "dropped" is the bundler's word, and Core reads the account's nonce
/// before it repeats it. A dropped operation whose nonce was used is never called dropped, and
/// without the nonce the status read answers nothing and settles nothing.
#[test]
fn a_dropped_status_is_only_shown_as_dropped_after_a_nonce_read() {
    let store = UnresolvedStore::in_dir(&scratch("r2-status-dropped"));
    let m = member();
    lost_call(&store, &m, 600);
    let gone = Services::new().refusing(
        "eth_getUserOperationReceipt",
        -32004,
        "op_dropped: replaced",
    );

    // The nonce cannot be read: not a status, and no verdict is written.
    let chain = funded(&m);
    chain.nonce_down.set(true);
    assert!(
        status_with(&gone, &store, chain).is_err(),
        "dropped was answered without a nonce read"
    );
    assert_eq!(store.list().expect("readable")[0].settled, None);

    // The nonce was used: the operation landed, whatever the bundler says.
    let chain = funded(&m);
    chain.nonce.set(6);
    let st = status_with(&gone, &store, chain).expect("a status");
    assert_eq!(st, PqCallStatus::NonceUsed);
    assert_eq!(
        serde_json::to_value(&st).expect("json")["state"],
        "nonceUsed"
    );
    assert_eq!(
        store.list().expect("readable")[0].settled,
        Some(EarlierOutcome::NonceUsed)
    );
    let chain = funded(&m);
    chain.nonce.set(6);
    let hold = hold_of(&store, &m, chain, &gone, NOW + 20);
    assert_eq!(hold.unresolved, None);
    assert_eq!(hold.settled[0].outcome, "nonce-used");
    assert!(!hold.settled[0].message.contains("Nothing moved"));
    assert!(!hold.settled[0].message.contains("dropped"));

    // The nonce is still free: dropped, with the read counted.
    let store = UnresolvedStore::in_dir(&scratch("r2-status-dropped-free"));
    lost_call(&store, &m, 600);
    let rpc = RpcClient::with_transport(funded(&m));
    let st =
        status_and_settle(&rpc, &bundler_of(&gone), &stack(), &store, HASH42).expect("a status");
    assert!(matches!(st, PqCallStatus::Refused { dropped: true, .. }));
    assert!(rpc.transport().nonce_reads.get() >= 1);
    assert!(matches!(
        store.list().expect("readable")[0].settled,
        Some(EarlierOutcome::Dropped { .. })
    ));

    // An operation Core holds no record of has no nonce to read: not a status.
    let empty = UnresolvedStore::in_dir(&scratch("r2-status-dropped-norecord"));
    assert!(status_with(&gone, &empty, funded(&m)).is_err());
}

/// R2-3: `op_unknown` (the bundler has no record of the operation) is not a refusal. It ends
/// nothing: no verdict, the hold stays, a new call waits; a used nonce still wins.
#[test]
fn an_operation_the_bundler_does_not_know_is_neither_dropped_nor_done() {
    let store = UnresolvedStore::in_dir(&scratch("r2-op-unknown"));
    let m = member();
    let u = lost_call(&store, &m, 600);
    let unk = Services::new().refusing(
        "eth_getUserOperationReceipt",
        -32004,
        "op_unknown: this bundler has no record of the operation",
    );
    let st = status_with(&unk, &store, funded(&m));
    assert!(st.is_err(), "op_unknown was read as a status");
    assert_eq!(store.list().expect("readable")[0].settled, None);
    let rpc = RpcClient::with_transport(funded(&m));
    assert!(matches!(
        earlier_outcome(&rpc, &bundler_of(&unk), &stack(), &u, NOW + 5),
        EarlierOutcome::Waiting { .. }
    ));
    let hold = account_hold(
        &rpc,
        &bundler_of(&unk),
        &stack(),
        &m.account.address,
        &store,
        NOW + 5,
    );
    assert!(hold.unresolved.is_some(), "op_unknown ended the hold");
    assert!(hold.settled.is_empty());
    assert!(settle_at(&store, &m, &rpc, &unk, NOW + 5).is_err());
    rpc.transport().nonce.set(6);
    assert_eq!(
        earlier_outcome(&rpc, &bundler_of(&unk), &stack(), &u, NOW + 5),
        EarlierOutcome::NonceUsed
    );
    // The reason word is matched whole, with its colon: nothing near it reads as dropped.
    for msg in [
        "op_unknown",
        "OP_DROPPED: x",
        "op_droppedx: y",
        "op_dropped",
        "op_dropped x",
        "bundle_refusedx: y",
        "x op_dropped: y",
    ] {
        let s = Services::new().refusing("eth_getUserOperationReceipt", -32004, msg);
        assert!(
            op_status(&bundler_of(&s), HASH42).is_err(),
            "{msg:?} was read as a status"
        );
    }
}

/// N-b: a replacement must carry exactly the nonce of the call it replaces. A lower one (an
/// older state of the chain) is refused too.
#[test]
fn a_replacement_on_a_lower_nonce_is_refused_too() {
    let store = UnresolvedStore::in_dir(&scratch("r2-lower-nonce"));
    let r = vec![Replaced {
        record: lost_call(&store, &member(), 600),
    }];
    // The record's own nonce, and its neighbours on either side.
    let same = crate::lanes::l0::aa_userop::parse_word(&json!(r[0].record.nonce), "nonce")
        .expect("the record's nonce");
    let step = |by: i8| {
        let mut w = same;
        w[31] = w[31].wrapping_add_signed(by);
        w
    };
    assert!(nonce_still_free(&same, &r).is_ok());
    assert!(nonce_still_free(&step(1), &r).is_err());
    let low = nonce_still_free(&step(-1), &r).expect_err("a lower nonce is refused");
    assert!(low.message.contains("Nothing new was signed or sent"));
    assert!(!low.message.contains("was included"));
}

/// N-c: over the cap, only a record with a known outcome makes room. A record that still holds
/// is never dropped; when all hold, the new record is refused (and with it the send).
#[test]
fn the_cap_never_drops_a_record_that_is_still_unsettled() {
    let store = UnresolvedStore::in_dir(&scratch("r2-cap"));
    let rec = |i: u64, settled: Option<EarlierOutcome>| Unresolved {
        chain_id: 40204,
        account: a(&[0x11; 20]),
        user_op_hash: format!("0x{i:064x}"),
        nonce: format!("0x{i:064x}"),
        to: a(&FRIEND),
        value_wei: "1".into(),
        transfer: true,
        sent_at_secs: NOW + i,
        valid_until_secs: NOW + 600,
        phase: SendPhase::NoAnswer,
        settled,
        checked_at_secs: 0,
        anchored_at_secs: 0,
    };
    // The oldest record still holds; a newer one is known to have used its nonce.
    store.put(rec(0, None)).expect("put");
    store
        .put(rec(1, Some(EarlierOutcome::NonceUsed)))
        .expect("put");
    for i in 2..8 {
        store.put(rec(i, None)).expect("put");
    }
    store.put(rec(8, None)).expect("room is made");
    let kept = store.list().expect("readable");
    assert_eq!(kept.len(), 8);
    assert!(
        kept.iter()
            .any(|u| u.user_op_hash == rec(0, None).user_op_hash),
        "the oldest unsettled record was dropped"
    );
    assert!(!kept.iter().any(|u| u.settled.is_some()));
    // All eight hold: the ninth is refused, and nothing is dropped.
    assert!(store.put(rec(9, None)).is_err());
    assert_eq!(store.list().expect("readable"), kept);
    // And a send that cannot be recorded is not sent.
    let svc = Services::new();
    let c = sent_call();
    assert!(send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW).is_err());
    assert_eq!(svc.count("eth_sendUserOperation"), 0);
}

// ------------------------------------------------------------------ SEND-FIX3 (round 3, R3-1)

const DAY: u64 = 24 * 3600;

/// The account's operation number the test chain answers, as Core writes it in a record.
fn number_text(n: u64) -> String {
    format!("0x{n:064x}")
}

/// A prepare after the account read and the settle, the way the wallet runs them, on a chain at
/// operation number `chain_number` and the network's time `network_now`; this device's clock
/// reads `device_now`. A fresh store over `dir` each time (a restart between attempts).
fn attempt(
    dir: &std::path::Path,
    m: &Member,
    chain_number: u64,
    network_now: Option<u64>,
    device_now: u64,
) -> (AccountHold, Result<PreparedOp, CallRefusal>) {
    let store = UnresolvedStore::in_dir(dir);
    let svc = Services::new();
    let chain = funded(m);
    chain.nonce.set(chain_number);
    chain.block_time.set(network_now);
    let rpc = RpcClient::with_transport(chain);
    let hold = account_hold(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        device_now,
    );
    let out = settle_at(&store, m, &rpc, &svc, device_now)
        .and_then(|replaced| prepare_after(&replaced, &rpc, &svc, m, FRIEND));
    (hold, out)
}

/// R3-1: an ended record does not stop new sends for good, whatever operation number the chain
/// answers. Once the earlier call can no longer be included by the network's time, with a day of
/// margin, a new send goes out on the number the chain answers.
#[test]
fn an_ended_record_does_not_block_new_sends_for_good() {
    let dir = scratch("r3-ended");
    let m = member();
    let store = UnresolvedStore::in_dir(&dir);
    lost_call(&store, &m, 600);
    store
        .settle(HASH42, &EarlierOutcome::Lapsed)
        .expect("settled");
    let low = 2;
    for later in [2 * DAY, 30 * DAY, 365 * DAY] {
        let (hold, out) = attempt(&dir, &m, low, Some(NOW + later), NOW + later);
        assert_eq!(hold.unresolved, None, "no hold is shown");
        let prepared = out.expect("an ended record stops new sends long after its call could land");
        assert_eq!(hex0x(&prepared.op.nonce), number_text(low));
    }
    // The record is gone: nothing is left that could stop a later send.
    assert!(
        UnresolvedStore::in_dir(&dir)
            .list()
            .expect("readable")
            .is_empty(),
        "the ended record was kept after it stopped binding"
    );
}

/// R3-1 (no answer): a call whose answer was lost holds until it can no longer be included, and
/// then binds nothing for good either, whatever operation number the chain answers.
#[test]
fn an_unanswered_record_does_not_block_new_sends_for_good() {
    let dir = scratch("r3-noanswer");
    let m = member();
    lost_call(&UnresolvedStore::in_dir(&dir), &m, 600);
    let zero = 0;
    for later in [2 * DAY, 90 * DAY] {
        let (hold, out) = attempt(&dir, &m, zero, Some(NOW + later), NOW + later);
        assert_eq!(hold.unresolved, None, "no hold is shown");
        let prepared =
            out.expect("an unanswered record stops new sends long after its call could land");
        assert_eq!(hex0x(&prepared.op.nonce), number_text(zero));
    }
}

/// R2-1 kept: while the earlier call could still be included by the network's time (and for a
/// day past that), the binding holds, whatever this device's clock says and with the network's
/// time unreadable. The refusal of a lower number does not promise that a minute will change it.
#[test]
fn an_ended_record_still_binds_inside_its_window_whatever_this_devices_clock_says() {
    let dir = scratch("r3-window");
    let m = member();
    let store = UnresolvedStore::in_dir(&dir);
    lost_call(&store, &m, 600);
    store
        .settle(HASH42, &EarlierOutcome::Lapsed)
        .expect("settled");
    let end = NOW + 600 + VALIDITY_SLACK_SECS + DAY;
    for (network_now, device_now) in [
        (Some(NOW + 100), NOW + 365 * DAY),
        (Some(end - 1), NOW + 365 * DAY),
        (None, NOW + 365 * DAY),
        (Some(end - 1), NOW),
    ] {
        let (_, out) = attempt(&dir, &m, 2, network_now, device_now);
        let e = out.expect_err("a lower number passed while the earlier call could still land");
        assert!(
            !e.message.contains("in a minute"),
            "the refusal promises a minute for a state a minute may not change"
        );
        assert!(e.message.contains("Nothing new was signed or sent"));
        assert_eq!(
            UnresolvedStore::in_dir(&dir)
                .list()
                .expect("readable")
                .len(),
            1,
            "the ended record went inside its window"
        );
    }
    // The same number as the earlier call is still the one a new send carries.
    let (_, out) = attempt(&dir, &m, 5, Some(end - 1), NOW + 365 * DAY);
    assert_eq!(hex0x(&out.expect("prepared").op.nonce), number_text(5));
}

/// R3-1, as tightened in round 4: a record whose approval end Core never read, or one later than
/// the sponsor's longest validity, is given an end by the network's time at the first read that
/// can read it (that time plus the sponsor's longest validity), and is let go a day past that.
/// The time this device's clock gave the record at send plays no part.
#[test]
fn a_record_without_a_usable_approval_end_is_let_go_by_the_networks_time() {
    let m = member();
    let first_read = NOW + 60;
    let release = first_read + MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS + DAY;
    for valid_until in [0, u64::MAX] {
        let dir = scratch("r3-no-end");
        UnresolvedStore::in_dir(&dir)
            .put(Unresolved {
                chain_id: 40204,
                account: hex0x(&m.account.address),
                user_op_hash: HASH42.into(),
                nonce: number_text(5),
                to: a(&FRIEND),
                value_wei: "1000".into(),
                transfer: true,
                // This device's clock was a month behind when the call was sent.
                sent_at_secs: NOW - 30 * DAY,
                valid_until_secs: valid_until,
                phase: SendPhase::NoAnswer,
                settled: Some(EarlierOutcome::Lapsed),
                checked_at_secs: 0,
                anchored_at_secs: 0,
            })
            .expect("put");
        let (_, out) = attempt(&dir, &m, 2, Some(first_read), first_read);
        assert!(out.is_err(), "let go at its first read");
        let (_, out) = attempt(&dir, &m, 2, Some(release - 1), release - 1);
        assert!(out.is_err(), "let go before its window ended");
        let (_, out) = attempt(&dir, &m, 2, Some(release), release);
        assert!(
            out.is_ok(),
            "a record without a usable approval end binds for good"
        );
    }
}

/// Nit (round 3): a call that lapsed by this device's clock alone, while the network's time says
/// its approval still runs, is not described as an ended approval.
#[test]
fn a_lapse_by_this_devices_clock_alone_is_not_called_the_end_of_the_approval() {
    let store = UnresolvedStore::in_dir(&scratch("r3-clock-line"));
    let m = member();
    lost_call(&store, &m, 600);
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 100));
    let hold = hold_of(&store, &m, chain, &Services::new(), NOW + 4000);
    assert_eq!(hold.settled.len(), 1);
    assert_eq!(hold.settled[0].outcome, "lapsed");
    let line = &hold.settled[0].message;
    assert!(
        !line.contains("the time the sponsor approved it for has ended"),
        "the line claims the approval ended while the network's time says it runs"
    );
    assert!(
        line.contains("this device's clock"),
        "the line does not say the lapse is by this device's clock"
    );
    assert!(line.contains("takes the place of"));
}

/// Nit (round 3): when Core cannot keep a record of a ninth call, the refusal does not tell the
/// member they can start again, since the next attempt is refused the same way.
#[test]
fn a_send_core_cannot_record_over_the_cap_does_not_say_start_again() {
    let store = UnresolvedStore::in_dir(&scratch("r3-ninth"));
    for i in 0..(MAX_UNRESOLVED as u64) {
        store
            .put(Unresolved {
                chain_id: 40204,
                account: a(&[0x11; 20]),
                user_op_hash: format!("0x{i:064x}"),
                nonce: number_text(i),
                to: a(&FRIEND),
                value_wei: "1".into(),
                transfer: true,
                sent_at_secs: NOW + i,
                valid_until_secs: NOW + 600,
                phase: SendPhase::NoAnswer,
                settled: None,
                checked_at_secs: 0,
                anchored_at_secs: 0,
            })
            .expect("put");
    }
    let svc = Services::new();
    let c = sent_call();
    let e = send_prepared(&bundler_of(&svc), &c, &c.op, &store, NOW).expect_err("not sent");
    assert_eq!(svc.count("eth_sendUserOperation"), 0);
    assert!(
        !e.message.to_lowercase().contains("start again"),
        "the ninth-send refusal says the member can start again"
    );
    assert!(e.message.contains("Nothing is on chain"));
    assert!(
        e.message.contains("has an outcome"),
        "the refusal does not say what lets a new call go"
    );
}

/// Nit (round 3): over the cap, a record whose number is known to be used makes room before an
/// ended one, even when the ended one is older.
#[test]
fn over_the_cap_a_used_record_goes_before_an_ended_one() {
    let store = UnresolvedStore::in_dir(&scratch("r3-cap-order"));
    let rec = |i: u64, settled: Option<EarlierOutcome>| Unresolved {
        chain_id: 40204,
        account: a(&[0x11; 20]),
        user_op_hash: format!("0x{i:064x}"),
        nonce: number_text(i),
        to: a(&FRIEND),
        value_wei: "1".into(),
        transfer: true,
        sent_at_secs: NOW + i,
        valid_until_secs: NOW + 600,
        phase: SendPhase::NoAnswer,
        settled,
        checked_at_secs: 0,
        anchored_at_secs: 0,
    };
    store
        .put(rec(0, Some(EarlierOutcome::Lapsed)))
        .expect("put");
    store
        .put(rec(1, Some(EarlierOutcome::NonceUsed)))
        .expect("put");
    for i in 2..8 {
        store.put(rec(i, None)).expect("put");
    }
    store.put(rec(8, None)).expect("room is made");
    let kept = store.list().expect("readable");
    assert_eq!(kept.len(), MAX_UNRESOLVED);
    assert!(
        kept.iter()
            .any(|u| u.user_op_hash == rec(0, None).user_op_hash),
        "the ended record went before the used one"
    );
    assert!(
        !kept
            .iter()
            .any(|u| u.user_op_hash == rec(1, None).user_op_hash),
        "the used record was kept over the cap"
    );
    // The next one over the cap takes the ended record.
    store.put(rec(9, None)).expect("room is made");
    let kept = store.list().expect("readable");
    assert!(!kept.iter().any(|u| u.settled.is_some()));
}

/// R3-1: letting a record go after its window never hides an inclusion. A call whose answer was
/// lost and that was in fact included is still told once, even when the first read after it
/// comes long after its window.
#[test]
fn an_inclusion_found_after_the_window_is_still_told_once() {
    let dir = scratch("r3-included-late");
    let m = member();
    lost_call(&UnresolvedStore::in_dir(&dir), &m, 600);
    let later = NOW + 30 * DAY;
    let (_, out) = attempt(&dir, &m, 6, Some(later), later);
    let e = out.expect_err("an inclusion found after the window was let go without a word");
    assert!(
        e.message.contains("was included"),
        "the refusal does not say an operation was included"
    );
    assert!(e.message.contains("Nothing new was signed or sent"));
    // Told once: the next attempt goes on.
    let (_, out) = attempt(&dir, &m, 6, Some(later + 60), later + 60);
    assert!(out.is_ok(), "the inclusion was told more than once");
}

// ------------------------------------------------------------------ SEND-FIX3 (round 4, R4-1)

/// A call whose answer was lost, sent while this device's clock read `device_now`, with a sponsor
/// approval ending at `valid_until` by the network's time (`None`: an end Core cannot read).
fn lost_at(
    store: &UnresolvedStore,
    m: &Member,
    valid_until: Option<u64>,
    device_now: u64,
) -> Unresolved {
    lost_checked(store, m, valid_until, 0, device_now)
}

/// [`lost_at`] for a call whose approval end Core checked at prepare against the network's time
/// `checked_at` (0: a record written before that check existed).
fn lost_checked(
    store: &UnresolvedStore,
    m: &Member,
    valid_until: Option<u64>,
    checked_at: u64,
    device_now: u64,
) -> Unresolved {
    let mut c = sent_call();
    c.checked_at_secs = checked_at;
    c.account = m.account.clone();
    c.op.sender = m.account.address;
    let data = match valid_until {
        Some(v) => {
            let mut d = v.to_be_bytes()[2..].to_vec();
            d.extend_from_slice(&[0u8; 6]);
            d
        }
        None => vec![0u8; 4],
    };
    c.op.paymaster = Some(crate::lanes::l0::aa_userop::PaymasterFields {
        address: [0x9a; 20],
        verification_gas_limit: 1,
        post_op_gas_limit: 0,
        data,
    });
    send_prepared(
        &bundler_of(&Services::new().losing("eth_sendUserOperation")),
        &c,
        &c.op,
        store,
        device_now,
    )
    .expect("unconfirmed");
    store.list().expect("readable")[0].clone()
}

/// R4-1 (a): Core said an earlier call ended (by this device's clock, or by the bundler's
/// "dropped") and it was included after all. When the member's first visit comes after the
/// record's window, the record is not let go unread: the member is told an operation was
/// included, once, and only then is a new send free.
#[test]
fn a_record_is_not_let_go_without_reading_its_nonce_first() {
    for how in ["clock", "dropped"] {
        for first_visit in [NOW + 2 * DAY, NOW + 30 * DAY] {
            let dir = scratch("r4-wrong-verdict");
            let m = member();
            let store = UnresolvedStore::in_dir(&dir);
            lost_call(&store, &m, 600);
            if how == "clock" {
                let chain = funded(&m);
                chain.block_time.set(Some(NOW + 100));
                let hold = hold_of(&store, &m, chain, &Services::new(), NOW + 4000);
                assert_eq!(hold.settled[0].outcome, "lapsed");
            } else {
                let gone = Services::new().refusing(
                    "eth_getUserOperationReceipt",
                    -32004,
                    "op_dropped: no longer in the mempool",
                );
                let chain = funded(&m);
                chain.block_time.set(Some(NOW + 100));
                assert!(status_with(&gone, &store, chain).is_ok());
            }
            assert!(store.list().expect("readable")[0]
                .settled
                .as_ref()
                .is_some_and(|o| o.still_binds()));
            // The earlier call was included (nonce 6). First visit after the window.
            let (hold, out) = attempt(&dir, &m, 6, Some(first_visit), first_visit);
            assert!(
                hold.settled.iter().any(|s| s.outcome == "nonce-used"),
                "the account read let the record go without saying an operation was included"
            );
            let e = out.expect_err("a new send went out with nothing said about the inclusion");
            assert!(
                e.message.contains("was included"),
                "the refusal does not say an operation was included"
            );
            // Told once.
            let (_, out) = attempt(&dir, &m, 6, Some(first_visit + 60), first_visit + 60);
            assert!(out.is_ok(), "the inclusion was told more than once");
        }
    }
}

/// R4-1 (b): this device's clock was days behind when a call was sent and its answer was lost.
/// The record still holds while the call can be included by the network's time, and a call that
/// lands before the next attempt stops that attempt once.
#[test]
fn a_device_clock_behind_at_send_does_not_let_a_record_go_early() {
    for end in [Some(NOW + 600), None] {
        for behind in [3 * DAY, 30 * DAY] {
            let dir = scratch("r4-behind");
            let m = member();
            lost_at(&UnresolvedStore::in_dir(&dir), &m, end, NOW - behind);
            // 100 s after sending the call is still in the bundler's pool.
            let store = UnresolvedStore::in_dir(&dir);
            let chain = funded(&m);
            chain.block_time.set(Some(NOW + 100));
            let hold = hold_of(&store, &m, chain, &Services::new(), NOW - behind + 100);
            assert!(
                hold.unresolved.is_some(),
                "a call that can still be included holds nothing"
            );
            assert_eq!(store.list().expect("readable").len(), 1);
            // It lands; the member tries again.
            let (_, out) = attempt(&dir, &m, 6, Some(NOW + 300), NOW - behind + 300);
            let e = out.expect_err("a second send went out after the first one landed");
            assert!(
                e.message.contains("was included"),
                "the refusal does not say an operation was included"
            );
        }
    }
}

/// R4-1 (c): the first read after a record's window cannot read the nonce. The record stays and
/// holds (Core cannot check), and the next read that can read it tells an inclusion once.
#[test]
fn an_unreadable_nonce_after_the_window_keeps_the_record() {
    let dir = scratch("r4-nonce-down");
    let m = member();
    lost_call(&UnresolvedStore::in_dir(&dir), &m, 600);
    let later = NOW + 2 * DAY;
    let store = UnresolvedStore::in_dir(&dir);
    let chain = funded(&m);
    chain.nonce.set(6);
    chain.block_time.set(Some(later));
    chain.nonce_down.set(true);
    let rpc = RpcClient::with_transport(chain);
    let svc = Services::new();
    let hold = account_hold(
        &rpc,
        &bundler_of(&svc),
        &stack(),
        &m.account.address,
        &store,
        later,
    );
    assert_eq!(
        store.list().expect("readable").len(),
        1,
        "a record was let go without a nonce read"
    );
    assert!(hold.unresolved.as_ref().is_some_and(|v| !v.checked));
    let e = settle_at(&store, &m, &rpc, &svc, later).expect_err("a new call went out unchecked");
    assert!(e.message.contains("cannot check"));
    // The next visit reads the nonce: told once, then free.
    let (hold, out) = attempt(&dir, &m, 6, Some(later + 60), later + 60);
    assert!(hold.settled.iter().any(|s| s.outcome == "nonce-used"));
    assert!(out
        .expect_err("the inclusion was not told")
        .message
        .contains("was included"));
    let (_, out) = attempt(&dir, &m, 6, Some(later + 120), later + 120);
    assert!(out.is_ok());
}

/// R4-1 low: an end Core cannot read and this device's clock far ahead at send, then set right.
/// The record's end comes from the network's time at its first read, so it does not hold for
/// months.
#[test]
fn an_unread_end_and_a_device_clock_ahead_do_not_hold_for_months() {
    let dir = scratch("r4-ahead");
    let m = member();
    lost_at(&UnresolvedStore::in_dir(&dir), &m, None, NOW + 3650 * DAY);
    let (hold, out) = attempt(&dir, &m, 5, Some(NOW + 700), NOW + 700);
    assert!(
        hold.unresolved.is_some(),
        "it may still be included: it holds"
    );
    assert!(out.is_err());
    for later in [2 * DAY, 90 * DAY] {
        let (hold, out) = attempt(&dir, &m, 5, Some(NOW + later), NOW + later);
        assert!(
            hold.unresolved.is_none(),
            "still held long after it could land"
        );
        assert_eq!(
            hex0x(
                &out.expect("still refused long after it could land")
                    .op
                    .nonce
            ),
            number_text(5)
        );
    }
}

/// R4-1 (fix 2): a sponsor approval whose end Core cannot check against the network's time is
/// refused before anything is signed: no end, an end later than the network's time plus the
/// sponsor's longest validity, or no readable network time.
#[test]
fn a_sponsor_approval_without_a_checkable_end_is_refused_before_signing() {
    let m = member();
    let longest = NOW + MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS;
    let with_end = |end: u64| {
        let mut svc = Services::new();
        svc.paymaster_data = format!("0x{end:012x}{:012x}5150", 0);
        svc
    };
    let mut no_end = Services::new();
    no_end.paymaster_data = "0x5150".into();
    for (svc, network) in [
        (no_end, Some(NOW)),
        (with_end(longest + 1), Some(NOW)),
        (with_end(NOW + 600), None),
    ] {
        let chain = funded(&m);
        chain.block_time.set(network);
        let rpc = RpcClient::with_transport(chain);
        let e = prepare_after(&[], &rpc, &svc, &m, FRIEND)
            .expect_err("an approval Core cannot bound was accepted");
        assert!(
            e.message.contains("Nothing was signed or sent"),
            "the refusal does not say nothing was signed"
        );
        assert_eq!(svc.count("eth_sendUserOperation"), 0);
    }
    let chain = funded(&m);
    let rpc = RpcClient::with_transport(chain);
    assert!(prepare_after(&[], &rpc, &with_end(longest), &m, FRIEND).is_ok());
}

/// R4-1 (mutation): the account read alone, with the nonce read and unused, lets a record go
/// after its window; no prepare is needed.
#[test]
fn the_account_read_alone_lets_a_record_go_once_its_nonce_is_unused() {
    let dir = scratch("r4-read-lets-go");
    let m = member();
    let store = UnresolvedStore::in_dir(&dir);
    lost_call(&store, &m, 600);
    store
        .settle(HASH42, &EarlierOutcome::Lapsed)
        .expect("settled");
    let chain = funded(&m);
    chain.block_time.set(Some(NOW + 2 * DAY));
    let hold = hold_of(&store, &m, chain, &Services::new(), NOW + 2 * DAY);
    assert_eq!(hold, AccountHold::default());
    assert!(
        store.list().expect("readable").is_empty(),
        "the account read kept a record past its window with its nonce unused"
    );
}

/// R4-1 (mutation): a record without an approval end is never past its window, whatever the
/// network's time; it first gets an end from the network's time.
#[test]
fn a_record_without_an_end_is_never_past_its_window() {
    let u = Unresolved {
        chain_id: 40204,
        account: a(&[0x11; 20]),
        user_op_hash: HASH42.into(),
        nonce: number_text(5),
        to: a(&FRIEND),
        value_wei: "1".into(),
        transfer: true,
        sent_at_secs: NOW,
        valid_until_secs: 0,
        phase: SendPhase::NoAnswer,
        settled: Some(EarlierOutcome::Lapsed),
        checked_at_secs: 0,
        anchored_at_secs: 0,
    };
    assert!(!u.released(Some(NOW + 3650 * DAY)));
    assert!(!u.released(None));
    let ended = Unresolved {
        valid_until_secs: NOW + 600,
        ..u
    };
    assert!(!ended.released(Some(ended.released_at_secs() - 1)));
    assert!(ended.released(Some(ended.released_at_secs())));
    assert!(!ended.released(None));
}

// ------------------------------------------------------------------ SEND-FIX3 round 5 (R5-1)

const ENDED_LINE: &str = "the time the sponsor approved it for has ended";

/// The approval end the store keeps for the one record over `dir`.
fn stored_end(dir: &std::path::Path) -> u64 {
    let list = UnresolvedStore::in_dir(dir).list().expect("readable");
    assert_eq!(list.len(), 1, "the record is gone");
    list[0].valid_until_secs
}

/// One lost call, then three visits: the first on the network time `behind` seconds before the
/// second's, the second while the call can still be included, the third after it landed. At most one of the two calls lands, and no line says the approval ended while it runs.
fn three_visits(dir: &std::path::Path, m: &Member, behind: u64, keeps_end: Option<u64>) {
    let (hold, out) = attempt(dir, m, 5, Some(NOW + 100 - behind), NOW + 100);
    assert!(
        out.is_err(),
        "a second call was prepared while the first can land"
    );
    assert!(
        hold.settled.iter().all(|s| !s.message.contains(ENDED_LINE)),
        "the first visit says the approval ended while it runs"
    );
    if let Some(end) = keeps_end {
        assert_eq!(stored_end(dir), end, "a checked approval end was changed");
    }
    let (hold, out) = attempt(dir, m, 5, Some(NOW + 300), NOW + 300);
    assert!(
        hold.unresolved.is_some(),
        "a call that can still be included holds nothing"
    );
    assert!(
        hold.settled.iter().all(|s| !s.message.contains(ENDED_LINE)),
        "the second visit says the approval ended while it runs"
    );
    assert!(
        out.is_err(),
        "a second call was prepared while the first can land"
    );
    if let Some(end) = keeps_end {
        assert_eq!(stored_end(dir), end, "a checked approval end was changed");
    }
    let (_, out) = attempt(dir, m, 6, Some(NOW + 500), NOW + 500);
    let e = out.expect_err("a second call went out after the first one landed");
    assert!(
        e.message.contains("was included"),
        "the refusal does not say an operation was included"
    );
}

/// R5-1: an approval end Core checked at prepare is never changed by a later visit, whatever
/// network time that visit reads.
#[test]
fn a_checked_approval_end_is_never_changed_by_a_later_visit() {
    for behind in [12 * 3600, 89_000, 90_000, 2 * DAY] {
        let dir = scratch("r5-checked");
        let m = member();
        lost_checked(
            &UnresolvedStore::in_dir(&dir),
            &m,
            Some(NOW + 600),
            NOW,
            NOW,
        );
        three_visits(&dir, &m, behind, Some(NOW + 600));
    }
}

/// R5-1: a record written before the check existed, with and without a sponsor end, keeps the
/// same guarantees whatever network time its first visit reads.
#[test]
fn an_unchecked_record_keeps_its_guarantees_through_a_late_network_time() {
    for end in [Some(NOW + 600), None] {
        for behind in [12 * 3600, 90_000, 2 * DAY] {
            let dir = scratch("r5-unchecked");
            let m = member();
            lost_at(&UnresolvedStore::in_dir(&dir), &m, end, NOW);
            three_visits(&dir, &m, behind, end);
        }
    }
}

/// R5-1: an unchecked record is given its end once. A later visit, earlier or later by the
/// network's time, does not change it, and the record is let go a day past that end.
#[test]
fn an_unchecked_record_is_given_its_end_once() {
    let dir = scratch("r5-once");
    let m = member();
    lost_at(&UnresolvedStore::in_dir(&dir), &m, None, NOW);
    let (_, out) = attempt(&dir, &m, 5, Some(NOW + 60), NOW + 60);
    assert!(out.is_err());
    let end = stored_end(&dir);
    assert_eq!(end, NOW + 60 + MAX_SPONSOR_VALIDITY_SECS);
    for network in [NOW + 60 - 12 * 3600, NOW + 5000] {
        let (_, out) = attempt(&dir, &m, 5, Some(network), network);
        // Past its end a new call may replace it, on the same number only.
        if let Ok(p) = out {
            assert_eq!(hex0x(&p.op.nonce), number_text(5));
        }
        assert_eq!(stored_end(&dir), end, "an end already given was changed");
    }
    let release = end + VALIDITY_SLACK_SECS + DAY;
    let (_, out) = attempt(&dir, &m, 5, Some(release), release);
    assert_eq!(hex0x(&out.expect("prepared").op.nonce), number_text(5));
}

/// R5-1: a record marked checked whose end could not have passed the check (none) is treated as
/// unchecked, so it is not held for good.
#[test]
fn a_checked_record_without_an_end_is_still_given_one() {
    let dir = scratch("r5-checked-no-end");
    let m = member();
    lost_checked(&UnresolvedStore::in_dir(&dir), &m, None, NOW, NOW);
    let (_, out) = attempt(&dir, &m, 5, Some(NOW + 60), NOW + 60);
    assert!(out.is_err());
    assert_eq!(stored_end(&dir), NOW + 60 + MAX_SPONSOR_VALIDITY_SECS);
}

/// A record written before the check existed reads as unchecked.
#[test]
fn a_record_written_before_the_check_reads_as_unchecked() {
    let u: Unresolved = serde_json::from_value(json!({
        "chainId": 40204,
        "account": a(&[0x11; 20]),
        "userOpHash": HASH42,
        "nonce": number_text(5),
        "to": a(&FRIEND),
        "valueWei": "1",
        "transfer": true,
        "sentAtSecs": NOW,
        "validUntilSecs": NOW + 600,
    }))
    .expect("an older record still reads");
    assert_eq!((u.checked_at_secs, u.anchored_at_secs), (0, 0));
}

/// A prepare on the network time `network` while this device's clock reads `device_now`.
fn prepare_on(
    m: &Member,
    svc: &Services,
    network: Option<u64>,
    device_now: u64,
) -> Result<(PreparedOp, u64), CallRefusal> {
    let chain = funded(m);
    chain.block_time.set(network);
    let rpc = RpcClient::with_transport(chain);
    let sponsor = AaClient::new(svc, stack().sponsor_url.clone(), Service::Sponsor);
    prepare_replacing_checked(
        &[],
        &rpc,
        &sponsor,
        &bundler_of(svc),
        &stack(),
        &m.account,
        m.key.public_key(),
        &transfer(FRIEND, 1000),
        device_now,
    )
}

/// R5 nit: when the approval end is within the hour by this device's clock but not by the
/// network's time Core reads, the refusal says Core's network time is behind, not that the
/// sponsor's approval is too long. When both clocks agree the end is too far, it says so of the
/// sponsor. A prepare that passes answers the network time it checked against.
#[test]
fn the_end_check_says_which_side_is_out_of_range() {
    let m = member();
    let svc = Services::new();
    let e = prepare_on(&m, &svc, Some(NOW - 7200), NOW)
        .map(|_| ())
        .expect_err("an end beyond the network's hour was used");
    assert!(
        e.message.contains("Nothing was signed or sent"),
        "the refusal does not say nothing was signed"
    );
    assert!(
        !e.message
            .contains("The sponsor's approval of this call does not end"),
        "the refusal blames the sponsor for Core's network time"
    );
    assert!(
        e.message.contains("behind"),
        "the refusal does not say Core's network time is behind"
    );
    let mut far = Services::new();
    far.paymaster_data = format!("0x{:012x}{:012x}5150", NOW + 3 * 3600, 0);
    let e = prepare_on(&m, &far, Some(NOW), NOW)
        .map(|_| ())
        .expect_err("an end beyond the hour was used");
    assert!(
        e.message
            .contains("The sponsor's approval of this call does not end"),
        "the refusal does not name the sponsor's side"
    );
    let (_, checked) = prepare_on(&m, &svc, Some(NOW - 600), NOW).expect("prepared");
    assert_eq!(checked, NOW - 600);
}

/// R5-1: for an unchecked record, this device's clock moves the end Core gives it later by two
/// days at most, so a device clock far ahead at that visit does not hold it for months.
#[test]
fn a_device_clock_ahead_moves_an_unchecked_end_by_two_days_at_most() {
    let dir = scratch("r5-cap");
    let m = member();
    lost_at(&UnresolvedStore::in_dir(&dir), &m, None, NOW);
    let (_, out) = attempt(&dir, &m, 5, Some(NOW + 60), NOW + 3650 * DAY);
    // Lapsed by this device's clock, a new call may replace it, on the same number only.
    if let Ok(p) = out {
        assert_eq!(hex0x(&p.op.nonce), number_text(5));
    }
    assert_eq!(
        stored_end(&dir),
        NOW + 60 + 2 * DAY + MAX_SPONSOR_VALIDITY_SECS
    );
}

/// R5-1 (mutation): a checked approval end is kept even when this device's clock agrees with the
/// network time of that later visit, so nothing but the check keeps the end; and the record a
/// send writes carries the time it was checked against.
#[test]
fn a_checked_end_is_kept_when_both_clocks_read_earlier() {
    for behind in [12 * 3600, 3 * DAY] {
        let dir = scratch("r5-both-behind");
        let m = member();
        let u = lost_checked(
            &UnresolvedStore::in_dir(&dir),
            &m,
            Some(NOW + 600),
            NOW,
            NOW,
        );
        assert_eq!(u.checked_at_secs, NOW, "the record lost its check time");
        let early = NOW + 100 - behind;
        let (_, out) = attempt(&dir, &m, 5, Some(early), early);
        assert!(out.is_err());
        assert_eq!(
            stored_end(&dir),
            NOW + 600,
            "a checked approval end was changed"
        );
        let (hold, _) = attempt(&dir, &m, 5, Some(NOW + 300), NOW + 300);
        assert!(
            hold.unresolved.is_some(),
            "a call that can still be included holds nothing"
        );
        let (_, out) = attempt(&dir, &m, 6, Some(NOW + 500), NOW + 500);
        assert!(out
            .expect_err("a second call went out after the first one landed")
            .message
            .contains("was included"));
    }
}

/// R5-1 (mutation): a record marked checked whose end could not have passed the check (later
/// than the check time plus the sponsor's longest validity) is treated as unchecked.
#[test]
fn a_checked_record_with_an_end_out_of_range_is_still_given_one() {
    let dir = scratch("r5-checked-far");
    let m = member();
    lost_checked(
        &UnresolvedStore::in_dir(&dir),
        &m,
        Some(NOW + 30 * DAY),
        NOW,
        NOW,
    );
    let (_, out) = attempt(&dir, &m, 5, Some(NOW + 60), NOW + 60);
    assert!(out.is_err());
    assert_eq!(stored_end(&dir), NOW + 60 + MAX_SPONSOR_VALIDITY_SECS);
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

#[test]
fn included_status_uses_the_wallet_wire_names() {
    let status = PqCallStatus::Included {
        success: true,
        transaction_hash: HASH42.into(),
        block_number: "42".into(),
    };
    let wire = serde_json::to_value(status).expect("serialized status");
    assert_eq!(wire["transactionHash"], HASH42);
    assert_eq!(wire["blockNumber"], "42");
}

struct ReconciliationChain {
    log: Value,
    receipt: Value,
    block: Value,
    genesis: String,
    historical_cadence: u64,
    methods: RefCell<Vec<String>>,
}

impl ReconciliationChain {
    fn new(record: &Unresolved, success: bool) -> Self {
        use sha3::{Digest, Keccak256};
        let topic = Keccak256::digest(
            b"UserOperationEvent(bytes32,address,address,uint256,bool,uint256,uint256)",
        );
        let tx = hex0x(&[0xcd; 32]);
        let hash = hex0x(&[0xbb; 32]);
        let log = json!({
            "address":a(&stack().entry_point), "topics":[hex0x(&topic),record.user_op_hash,
              format!("0x{:024}{}",0,&record.account[2..]),format!("0x{:024}{}",0,hex::encode(stack().paymaster))],
            "data":format!("{}{:064x}{:064x}{:064x}",record.nonce,success as u8,23,42),
            "removed":false,"blockNumber":"0x2a","blockHash":hash,
            "transactionHash":tx,"transactionIndex":"0x0","logIndex":"0x1"
        });
        Self {
            receipt: json!({"transactionHash":tx,"to":a(&stack().entry_point),
                "transactionIndex":"0x0","blockNumber":"0x2a","blockHash":hash,"status":"0x1","logs":[log]}),
            block: json!({"hash":hash,"number":"0x2a","transactions":[tx]}),
            log,
            genesis: crate::network_profile::active_gate()
                .genesis_hash
                .expect("checked profile"),
            historical_cadence: 0,
            methods: RefCell::new(vec![]),
        }
    }
}

impl RpcTransport for ReconciliationChain {
    fn call(&self, body: Value) -> Result<Value, crate::rpc::RpcError> {
        let param = &body["params"][0];
        let method = body["method"].as_str().expect("method");
        self.methods.borrow_mut().push(method.into());
        let result = match method {
            "eth_chainId" => json!("0x9d0c"),
            "eth_call" => json!(format!("0x{:064x}", 6)),
            "eth_getBlockByNumber" if param == "0x0" => json!({"hash":self.genesis}),
            "eth_getBlockByNumber" if param == "latest" && self.historical_cadence != 0 => {
                json!({"number":"0x2028","timestamp":format!("0x{:x}",NOW + 8192 * self.historical_cadence)})
            }
            "eth_getBlockByNumber" if param == "0x1" && self.historical_cadence == 2 => {
                json!({"number":"0x1","timestamp":format!("0x{:x}", NOW - 78)})
            }
            "eth_getBlockByNumber" if param == "0x28" => {
                json!({"number":"0x28","timestamp":format!("0x{NOW:x}")})
            }
            "eth_getBlockByNumber" if param == "latest" => {
                json!({"number":"0x30","timestamp":format!("0x{:x}",NOW+15)})
            }
            "eth_getBlockByNumber" if param == "0x2a" => self.block.clone(),
            "eth_getLogs" => {
                assert_eq!(param["address"], a(&stack().entry_point));
                assert_eq!(param["topics"][1], HASH42);
                let number = |v: &Value| {
                    crate::lanes::l0::aa_userop::parse_quantity(v, "height").expect("height")
                };
                let (from, to) = (number(&param["fromBlock"]), number(&param["toBlock"]));
                assert!(from <= 42 && to >= 42 && to - from < 100);
                json!([self.log])
            }
            "eth_getTransactionReceipt" => self.receipt.clone(),
            other => panic!("unexpected method {other}"),
        };
        Ok(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
    }
}

#[test]
fn a_denied_receipt_recovers_the_exact_success_or_revert_even_after_restart() {
    for success in [true, false] {
        let service =
            Services::new().refusing("eth_getUserOperationReceipt", -32001, "op_hash_not_keyless");
        let store = UnresolvedStore::in_dir(&scratch(if success {
            "proof-good"
        } else {
            "proof-revert"
        }));
        let m = member();
        let record = lost_call(&store, &m, 600);
        store
            .settle(HASH42, &EarlierOutcome::NonceUsed)
            .expect("earlier session");
        let rpc = RpcClient::with_transport(ReconciliationChain::new(&record, success));
        let hold = account_hold(
            &rpc,
            &bundler_of(&service),
            &stack(),
            &m.account.address,
            &store,
            NOW + 30,
        );
        assert_eq!(
            hold.settled[0].outcome,
            if success { "included" } else { "reverted" }
        );
        let status = status_and_settle(&rpc, &bundler_of(&service), &stack(), &store, HASH42)
            .expect("read-only recovery");
        assert_eq!(
            status,
            PqCallStatus::Included {
                success,
                transaction_hash: hex0x(&[0xcd; 32]),
                block_number: "42".into()
            }
        );
        assert!(store.list().expect("journal").is_empty());
        assert_eq!(service.count("eth_sendUserOperation"), 0);
    }
}

#[test]
fn auxiliary_entry_point_events_with_the_same_hash_do_not_hide_a_receipt() {
    use sha3::{Digest, Keccak256};
    for (success, signature) in [
        (true, "AccountDeployed(bytes32,address,address,address)"),
        (
            false,
            "UserOperationRevertReason(bytes32,address,uint256,bytes)",
        ),
    ] {
        let store = UnresolvedStore::in_dir(&scratch("auxiliary-event"));
        let u = lost_call(&store, &member(), 600);
        let mut chain = ReconciliationChain::new(&u, success);
        let mut extra = chain.log.clone();
        extra["logIndex"] = json!("0x0");
        extra["topics"] = json!([
            hex0x(&Keccak256::digest(signature.as_bytes())),
            chain.log["topics"][1],
            chain.log["topics"][2],
        ]);
        chain.receipt["logs"] = json!([extra, chain.log]);
        let rpc = RpcClient::with_transport(chain);
        assert!(matches!(
            pq_receipt::recover(&rpc, &stack(), &u),
            Some(EarlierOutcome::Included { success: result, .. }) if result == success
        ));
    }
}

#[test]
fn contradictory_bundler_metadata_cannot_settle_a_sponsored_send() {
    let store = UnresolvedStore::in_dir(&scratch("receipt-bindings"));
    let m = member();
    let u = lost_call(&store, &m, 600);
    let rpc = RpcClient::with_transport(funded(&m));
    let mut svc = Services::new();
    let mut valid = included(false);
    valid["sender"] = json!(u.account);
    valid["nonce"] = json!("0x5");
    valid["entryPoint"] = json!(a(&stack().entry_point));
    valid["paymaster"] = json!(a(&stack().paymaster));
    valid["receipt"]["to"] = valid["entryPoint"].clone();
    valid["receipt"]["status"] = json!("0x1");
    for field in ["sender", "nonce", "paymaster", "entryPoint", "to", "status"] {
        svc.receipt = valid.clone();
        match field {
            "to" => svc.receipt["receipt"]["to"] = json!(a(&[0x88; 20])),
            "status" => svc.receipt["receipt"]["status"] = json!("0x0"),
            "nonce" => svc.receipt["nonce"] = json!("0x6"),
            _ => svc.receipt[field] = json!(a(&[0x88; 20])),
        }
        assert!(
            status_and_settle(&rpc, &bundler_of(&svc), &stack(), &store, HASH42).is_err(),
            "{field}"
        );
        assert_eq!(store.list().expect("journal"), vec![u.clone()]);
        assert!(!matches!(
            earlier_outcome(&rpc, &bundler_of(&svc), &stack(), &u, NOW),
            EarlierOutcome::Included { .. }
        ));
    }
    svc.receipt = valid;
    assert!(matches!(
        status_and_settle(&rpc, &bundler_of(&svc), &stack(), &store, HASH42),
        Ok(PqCallStatus::Included { success: false, .. })
    ));
    assert!(store.list().expect("journal").is_empty());
    assert_eq!(svc.count("eth_sendUserOperation"), 0);
}

#[test]
fn historical_search_corrects_for_two_seconds_per_block() {
    let store = UnresolvedStore::in_dir(&scratch("two-seconds"));
    let u = lost_call(&store, &member(), 600);
    let mut chain = ReconciliationChain::new(&u, true);
    chain.historical_cadence = 2;
    let rpc = RpcClient::with_transport(chain);
    assert!(matches!(
        pq_receipt::recover(&rpc, &stack(), &u),
        Some(EarlierOutcome::Included { success: true, .. })
    ));
    assert!(rpc.transport().methods.borrow().len() <= 10);
}

#[test]
fn old_submission_uses_bounded_historical_search_and_no_resubmission() {
    let store = UnresolvedStore::in_dir(&scratch("history-lookup"));
    let u = lost_call(&store, &member(), 600);
    let mut chain = ReconciliationChain::new(&u, true);
    chain.historical_cadence = 1;
    let rpc = RpcClient::with_transport(chain);
    let svc =
        Services::new().refusing("eth_getUserOperationReceipt", -32001, "op_hash_not_keyless");
    let status =
        status_and_settle(&rpc, &bundler_of(&svc), &stack(), &store, HASH42).expect("reconciled");
    assert!(matches!(
        status,
        PqCallStatus::Included { success: true, .. }
    ));
    assert_eq!(svc.methods(), ["eth_getUserOperationReceipt"]);
    assert!(rpc.transport().methods.borrow().len() <= 9);
    assert!(store.list().expect("journal").is_empty());
}

#[test]
fn invalid_or_ambiguous_evidence_never_promotes_an_unconfirmed_operation() {
    let store = UnresolvedStore::in_dir(&scratch("reject-evidence"));
    let u = lost_call(&store, &member(), 600);
    let svc =
        Services::new().refusing("eth_getUserOperationReceipt", -32001, "op_hash_not_keyless");
    for fault in [
        "sender",
        "hash",
        "paymaster",
        "nonce",
        "success",
        "address",
        "removed",
        "height",
        "receipt",
        "duplicate",
        "reorg",
        "index",
        "genesis",
        "receipt log",
        "receipt status",
    ] {
        let mut c = ReconciliationChain::new(&u, true);
        let wrong = json!(hex0x(&[0x7f; 32]));
        match fault {
            "sender" => c.log["topics"][2] = wrong,
            "hash" => c.log["topics"][1] = wrong,
            "paymaster" => c.log["topics"][3] = wrong,
            "nonce" => c.log["data"] = json!(format!("0x{:064x}{:064x}{:0128x}", 6, 1, 0)),
            "success" => c.log["data"] = json!(format!("0x{:064x}{:064x}{:0128x}", 5, 2, 0)),
            "address" => c.log["address"] = json!(a(&[0x99; 20])),
            "removed" => c.log["removed"] = json!(true),
            "height" => c.log["blockNumber"] = json!("0x40"),
            "receipt" => c.receipt["transactionHash"] = wrong,
            "duplicate" => c.receipt["logs"] = json!([c.log, c.log]),
            "reorg" => c.block["hash"] = wrong,
            "index" => c.block["transactions"] = json!([wrong]),
            "genesis" => c.genesis = hex0x(&[0x9b; 32]),
            "receipt log" => c.receipt["logs"][0]["logIndex"] = json!("0x0"),
            "receipt status" => c.receipt["status"] = json!("0x0"),
            _ => unreachable!(),
        }
        let rpc = RpcClient::with_transport(c);
        assert!(
            status_and_settle(&rpc, &bundler_of(&svc), &stack(), &store, HASH42).is_err(),
            "{fault}"
        );
        assert_eq!(store.list().expect("journal"), vec![u.clone()], "{fault}");
    }
    assert_eq!(svc.count("eth_sendUserOperation"), 0);
}

// Opt in explicitly. Public journal fields and independently observed expectations only.
// No signer, account storage, bundler, private RPC URL or submission credentials.
#[test]
#[ignore = "requires CITRATE_TEST_RECEIPT JSON and public chain access, #2067"]
fn public_chain_recovers_a_known_operation() {
    let (stack, profile) = stack_profile().expect("active profile");
    let endpoint = crate::lanes::l0::membership_stark::chain_rpc_url(profile).expect("RPC");
    assert!(endpoint.trim_end_matches('/') == "https://rpc.citrate.ai");
    let rpc = crate::lanes::l0::membership_stark::chain_rpc(profile).expect("checked RPC");
    let input: Value = serde_json::from_str(
        &std::env::var("CITRATE_TEST_RECEIPT").expect("public test parameters"),
    )
    .expect("JSON parameters");
    let record: Unresolved =
        serde_json::from_value(input["record"].clone()).expect("public record");
    let Some(EarlierOutcome::Included {
        success,
        transaction_hash,
        block_number,
    }) = pq_receipt::recover(&rpc, &stack, &record)
    else {
        panic!("canonical event not found");
    };
    assert!(input["transactionHash"] == transaction_hash);
    assert!(input["blockNumber"] == block_number);
    assert!(input["success"] == success);
}
