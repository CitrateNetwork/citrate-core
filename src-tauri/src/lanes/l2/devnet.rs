//! L2-WP15 (part 1): the local anvil devnet where an agent deploys and calls contracts for free.
//!
//! **Data source (Rule 7):** the anvil process on this machine, through its JSON-RPC at an
//! `http://` loopback address: `eth_chainId`, `eth_accounts` (anvil's own unlocked dev accounts),
//! `eth_sendTransaction` and `eth_getTransactionReceipt`. Part 2 adds the process Core starts
//! (`127.0.0.1`, a free port, chain id 31337, a state folder under app data), the
//! `devnet_*` commands and the agent tools.
//!
//! **Core holds no key for the devnet.** A deploy or a call is an `eth_sendTransaction` from
//! one of anvil's unlocked dev accounts, so nothing here reaches the member's keys or the
//! signature path, and nothing devnet-related can produce a transaction for chain 40204
//! (a source scan test pins that this file names none of them).
//!
//! **The devnet is never 40204.** Only an `http://` loopback URL with an explicit port and no
//! credentials, path, query or fragment is accepted, and the chain id is read again right
//! before every send: anything other than 31337 (40204 above all) is refused before the
//! transaction leaves.
//!
//! Precompile-using contracts do not run here (anvil has no Citrate precompiles); the deploy
//! gate's fork dry run is the place for those (`fork_dry_run.rs`).
// Not wired until part 2 (the commands and agent tools); the tests drive all but the real
// client today.
#![allow(dead_code)]

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};

/// The devnet's own chain id (anvil's default).
pub const DEVNET_CHAIN_ID: u64 = super::hic::action::DEVNET_CHAIN_ID;
/// The chain a devnet must never be.
const PUBLIC_CHAIN_ID: u64 = crate::rpc::CITRATE_CHAIN_ID;
/// One JSON-RPC request may take this long.
const RPC_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest JSON-RPC answer read.
const MAX_BODY: u64 = 4 * 1024 * 1024;
/// How often a receipt is asked for, and how long between asks (anvil mines at once).
const RECEIPT_POLLS: u32 = 50;
const RECEIPT_WAIT: Duration = Duration::from_millis(100);
/// The largest init code or call data accepted (hex characters after `0x`).
const MAX_DATA_HEX: usize = 2 * 512 * 1024;

/// A checked devnet RPC URL: `http://` loopback, explicit non-zero port, nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevnetUrl(String);

impl DevnetUrl {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Accepts only `http://127.0.0.1:<port>`, `http://localhost:<port>` or `http://[::1]:<port>`
/// (an optional trailing `/`), and hands on the URL that was checked, never the raw text.
pub fn parse_devnet_url(raw: &str) -> Result<DevnetUrl, String> {
    let refuse = || {
        "the devnet is an http:// loopback address with a port (127.0.0.1, localhost or [::1])"
            .to_string()
    };
    let url = url::Url::parse(raw.trim()).map_err(|_| refuse())?;
    let loopback = matches!(
        url.host_str(),
        Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
    );
    let plain = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "" | "/");
    if url.scheme() != "http" || !loopback || !plain || url.port().is_none_or(|p| p == 0) {
        return Err(refuse());
    }
    Ok(DevnetUrl(url.to_string()))
}

/// The devnet's JSON-RPC. Production is [`UreqDevnetRpc`]; tests answer from a script.
pub trait DevnetRpc {
    /// The `result` of one request, or why there is none (a JSON-RPC error included).
    fn request(&self, url: &DevnetUrl, method: &str, params: Value) -> Result<Value, String>;
}

/// The real client: blocking `ureq`, bounded in time and size.
pub struct UreqDevnetRpc;

impl DevnetRpc for UreqDevnetRpc {
    fn request(&self, url: &DevnetUrl, method: &str, params: Value) -> Result<Value, String> {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let mut resp = ureq::post(url.as_str())
            .config()
            .timeout_global(Some(RPC_TIMEOUT))
            .build()
            .send_json(&body)
            .map_err(|e| format!("the devnet did not answer {method}: {e}"))?;
        let text = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_string()
            .map_err(|e| format!("the devnet's answer to {method} could not be read: {e}"))?;
        let v: Value = serde_json::from_str(&text)
            .map_err(|_| format!("the devnet's answer to {method} is not JSON-RPC"))?;
        if let Some(err) = v.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("error");
            return Err(format!("the devnet refused {method}: {msg}"));
        }
        v.get("result")
            .cloned()
            .ok_or_else(|| format!("the devnet's answer to {method} has no result"))
    }
}

fn hex_u64(v: &Value) -> Option<u64> {
    u64::from_str_radix(v.as_str()?.strip_prefix("0x")?, 16).ok()
}

fn is_hex_body(s: &str, min_bytes: usize, max_hex: usize) -> bool {
    s.len() >= min_bytes * 2
        && s.len() <= max_hex
        && s.len().is_multiple_of(2)
        && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `0x` + whole bytes of hex, at least `min_bytes` of them.
fn check_data(data: &str, min_bytes: usize, what: &str) -> Result<(), String> {
    match data.strip_prefix("0x") {
        Some(h) if is_hex_body(h, min_bytes, MAX_DATA_HEX) => Ok(()),
        _ => Err(format!(
            "{what} must be 0x-prefixed hex of whole bytes{}",
            if min_bytes > 0 { ", not empty" } else { "" }
        )),
    }
}

fn check_address(a: &str) -> Result<(), String> {
    match a.strip_prefix("0x") {
        Some(h) if h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(()),
        _ => Err("the contract address must be 0x and 40 hex characters".to_string()),
    }
}

/// The devnet's chain id, refusing 40204 and anything other than 31337.
pub fn check_devnet_chain(rpc: &dyn DevnetRpc, url: &DevnetUrl) -> Result<u64, String> {
    let id = hex_u64(&rpc.request(url, "eth_chainId", json!([]))?)
        .ok_or("the devnet's chain id is not a hex number")?;
    if id == PUBLIC_CHAIN_ID {
        return Err(format!(
            "this RPC is chain {PUBLIC_CHAIN_ID}; the devnet never sends there (40204 publishing goes through the deploy gate and your signature)"
        ));
    }
    if id != DEVNET_CHAIN_ID {
        return Err(format!(
            "this RPC is chain {id}, not the local devnet ({DEVNET_CHAIN_ID}); nothing was sent"
        ));
    }
    Ok(id)
}

/// The first of anvil's unlocked dev accounts.
fn dev_account(rpc: &dyn DevnetRpc, url: &DevnetUrl) -> Result<String, String> {
    let accounts = rpc.request(url, "eth_accounts", json!([]))?;
    let first = accounts
        .as_array()
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .ok_or("the devnet has no unlocked dev account")?;
    check_address(first).map_err(|_| "the devnet's dev account is not an address".to_string())?;
    Ok(first.to_string())
}

/// What a devnet transaction did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevnetReceipt {
    pub tx_hash: String,
    pub success: bool,
    pub block_number: u64,
    /// Set for a deploy that created a contract.
    pub contract_address: Option<String>,
}

fn wait_receipt(rpc: &dyn DevnetRpc, url: &DevnetUrl, tx: &str) -> Result<DevnetReceipt, String> {
    for i in 0..RECEIPT_POLLS {
        let r = rpc.request(url, "eth_getTransactionReceipt", json!([tx]))?;
        if !r.is_null() {
            return Ok(DevnetReceipt {
                tx_hash: tx.to_string(),
                success: hex_u64(&r["status"]) == Some(1),
                block_number: hex_u64(&r["blockNumber"]).ok_or("the receipt has no block")?,
                contract_address: r["contractAddress"]
                    .as_str()
                    .filter(|a| check_address(a).is_ok())
                    .map(str::to_string),
            });
        }
        if i + 1 < RECEIPT_POLLS {
            std::thread::sleep(RECEIPT_WAIT);
        }
    }
    Err("the devnet did not mine the transaction in time".to_string())
}

/// Send `tx` from the dev account, the chain id checked right before the send.
fn send(rpc: &dyn DevnetRpc, url: &DevnetUrl, mut tx: Value) -> Result<DevnetReceipt, String> {
    let from = dev_account(rpc, url)?;
    tx["from"] = json!(from);
    check_devnet_chain(rpc, url)?;
    let hash = rpc.request(url, "eth_sendTransaction", json!([tx]))?;
    let hash = hash
        .as_str()
        .filter(|h| h.len() == 66 && h.starts_with("0x"))
        .ok_or("the devnet did not return a transaction hash")?
        .to_string();
    wait_receipt(rpc, url, &hash)
}

/// Deploy `init_code` (0x hex) on the devnet from anvil's dev account.
pub fn devnet_deploy(
    rpc: &dyn DevnetRpc,
    url: &DevnetUrl,
    init_code: &str,
) -> Result<DevnetReceipt, String> {
    check_data(init_code, 1, "the init code")?;
    send(rpc, url, json!({ "data": init_code }))
}

/// Call contract `to` with `data` and `value_wei` on the devnet, as a transaction from anvil's
/// dev account.
pub fn devnet_call(
    rpc: &dyn DevnetRpc,
    url: &DevnetUrl,
    to: &str,
    data: &str,
    value_wei: u128,
) -> Result<DevnetReceipt, String> {
    check_address(to)?;
    check_data(data, 0, "the call data")?;
    send(
        rpc,
        url,
        json!({ "to": to, "data": data, "value": format!("0x{value_wei:x}") }),
    )
}

/// Whether anvil is on this machine, said honestly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnvilState {
    Found(PathBuf),
    NotFound,
}

impl AnvilState {
    pub fn label(&self) -> String {
        match self {
            AnvilState::Found(p) => format!("anvil found at {}", p.display()),
            AnvilState::NotFound => "anvil was not found on this machine, so the devnet cannot start (Foundry's foundryup installs it)".to_string(),
        }
    }
}

/// The first anvil on `search_path` (the contract toolchain's search path).
pub fn find_anvil(search_path: &[PathBuf]) -> AnvilState {
    let name = if cfg!(windows) { "anvil.exe" } else { "anvil" };
    search_path
        .iter()
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .map_or(AnvilState::NotFound, AnvilState::Found)
}
