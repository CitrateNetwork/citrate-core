//! PQ-SEND PS-1 (Core 0.6.1): one call from the member's post-quantum account, as a sponsored
//! ERC-4337 UserOperation. The general form of the member mint (`membership_pq_mint`).
//!
//! **Why.** On a TOK1B network the consensus rule `tok1b_eoa` lets an EOA call only the
//! `PQAccountFactory` or the EntryPoint, with no value and no fee, so a plain wallet transfer and
//! an EOA contract call are refused. Value moves only through the member's hybrid `PQAccount`
//! (ML-DSA-65 + the wallet key, `pq_member_account`): `execute(to, value, data)` in a UserOp that
//! Citrate's sponsor pays for and the bundler submits. A plain send is `execute(to, value, "")`.
//!
//! **What is refused before anything is signed.**
//! - a recipient with no code (`eth_getCode`): under the bootstrap rule E-6 value only lives at
//!   accounts with code, so a send to a counterfactual address reverts;
//! - a plain transfer to code that is not a PQAccount clone of this network's implementation (the
//!   sponsor pays transfers only to member accounts; a "transfer" into a contract's
//!   receive/fallback is a contract call);
//! - a call to the account itself, an empty call, a value above the account's balance, and value
//!   from an account that is not on chain yet (it holds nothing);
//! - a call to an FL money contract while payouts are dark (`payouts_gate_for_write`, the same
//!   gate as `contract_write_propose`).
//!
//! **HIC-1.** [`pq_call_prepare`] builds and sponsors the op and opens ONE pending `personal_sign`
//! SignatureCeremony over its hash. Nothing is signed until the member approves it in the wallet
//! review, which shows the call; [`pq_call_submit`] then checks the wallet signature recovers to
//! the account's co-signer over that exact hash, and only then opens the ML-DSA-65 key, signs and
//! sends. A prepared call expires after [`PENDING_TTL`] (inside the sponsor's signature validity).
//!
//! **Data sources (Rule 7).** The active network profile's `pqAccounts` (entry point, factory,
//! implementation, paymaster, bundler and sponsor URLs) and its checked chain RPC; the sealed
//! member key and the unlocked wallet's address (the account's co-signer); the chain
//! (`eth_getCode`, `eth_getBalance`, `EntryPoint.getNonce`, `eth_gasPrice`); the sponsor
//! (`pm_getPaymasterStubData`, `pm_getPaymasterData`) and the bundler
//! (`eth_supportedEntryPoints`, `eth_estimateUserOperationGas`, `eth_sendUserOperation`,
//! `eth_getUserOperationReceipt`). A network without `pqAccounts` refuses with
//! `aa_client::NO_AA_STACK`.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;

use super::aa_client::{AaClient, AaError, AaStack, JsonRpcPost, UreqPost};
use super::aa_userop::UserOp;
use super::membership_pq_mint::{wallet_address, with_keys, PqMintStatus, PENDING_TTL};
use super::pq_member_account::{
    complete_signature, creation_proof, execute_calldata, is_deployed, member_account,
    prepare_sponsored_op, MemberAccount, PreparedOp,
};
use crate::rpc::{RpcClient, RpcTransport};
use citrate_wallet_core::pq_account::{clone_runtime_code, PUBLIC_KEY_LEN};

/// At most this many prepared calls are held (a call is small; the cap bounds abuse).
const MAX_PENDING: usize = 4;

/// The status of a sent call (same wire shape as the mint's).
pub type PqCallStatus = PqMintStatus;

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

// ------------------------------------------------------------------------------ the request

/// One call the member asked for, checked for shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRequest {
    pub to: [u8; 20],
    pub value: u128,
    pub data: Vec<u8>,
}

impl CallRequest {
    /// A plain value transfer (`execute(to, value, "")`).
    pub fn is_transfer(&self) -> bool {
        self.data.is_empty()
    }
}

/// Parse the webview's arguments: `to` (`0x` + 40 hex), `value_wei` (decimal wei, empty = 0),
/// `data` (`0x`-hex calldata; empty or `0x` = a plain transfer).
pub fn parse_request(to: &str, value_wei: &str, data: &str) -> Result<CallRequest, String> {
    let norm = crate::contract_reader::normalize_address(to)
        .map_err(|e| format!("{e}; nothing was signed or sent"))?;
    let mut addr = [0u8; 20];
    hex::decode_to_slice(norm.trim_start_matches("0x"), &mut addr)
        .map_err(|_| "an address is 0x followed by 40 hex digits".to_string())?;
    if addr == [0u8; 20] {
        return Err("the recipient is the zero address; nothing was signed or sent".into());
    }
    let value = crate::contract_reader::parse_value_wei(Some(value_wei))?;
    let d = data.trim();
    let data = if d.is_empty() || d == "0x" || d == "0X" {
        Vec::new()
    } else {
        crate::contract_reader::parse_calldata(d)?
    };
    if value == 0 && data.is_empty() {
        return Err(
            "there is nothing to send: no amount and no call; nothing was signed or sent".into(),
        );
    }
    Ok(CallRequest {
        to: addr,
        value,
        data,
    })
}

// ------------------------------------------------------------------------------ chain checks

/// The recipient is fit for this call: it holds code (E-6), it is not the sender, and a plain
/// transfer goes only to a PQAccount clone of this network's implementation.
pub fn check_recipient<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    sender: &[u8; 20],
    req: &CallRequest,
) -> Result<(), String> {
    if req.to == *sender {
        return Err("the recipient is your own member account; nothing was signed or sent".into());
    }
    let code = rpc.get_code(&hex0x(&req.to)).map_err(|e| {
        format!("could not read the recipient from the chain: {e}. Nothing was signed or sent.")
    })?;
    if code.is_empty() {
        return Err(format!(
            "{} has no code on this network. On this network value only lives at accounts with code (rule E-6), so a send there would revert. Ask the recipient for their member account address. Nothing was signed or sent.",
            hex0x(&req.to)
        ));
    }
    if req.is_transfer() && !is_clone(&code, &stack.implementation) {
        return Err(format!(
            "{} is a contract, not a member account. Citrate's sponsor pays for plain transfers only to member accounts. Nothing was signed or sent.",
            hex0x(&req.to)
        ));
    }
    Ok(())
}

/// The code is the factory's clone runtime of `implementation` (with zero padding at most), as
/// `pq_member_account::is_deployed` and the sponsor's `isCloneOf` check it.
fn is_clone(code: &[u8], implementation: &[u8; 20]) -> bool {
    let clone = clone_runtime_code(implementation);
    code.split_at_checked(clone.len())
        .is_some_and(|(head, tail)| head == clone.as_slice() && tail.iter().all(|b| *b == 0))
}

/// The account can pay `value`: a value call needs the account on chain and a balance of at
/// least `value` (the sponsor pays gas, never value).
pub fn check_funds<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    account: &[u8; 20],
    value: u128,
) -> Result<(), String> {
    if value == 0 {
        return Ok(());
    }
    if !is_deployed(rpc, stack, account)? {
        return Err("your member account is not on the network yet, so it holds nothing to send. Nothing was signed or sent.".into());
    }
    let balance = rpc.get_balance(&hex0x(account)).map_err(|e| {
        format!("could not read your member account's balance: {e}. Nothing was signed or sent.")
    })?;
    if balance < value {
        return Err(format!(
            "your member account holds {balance} wei, less than the {value} wei this call sends. Nothing was signed or sent."
        ));
    }
    Ok(())
}

/// Check the call against the chain, then build and sponsor its op (nothing signed by the member).
#[allow(clippy::too_many_arguments)]
pub fn prepare_call<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    sponsor: &AaClient<P>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &MemberAccount,
    public_key: &[u8; PUBLIC_KEY_LEN],
    req: &CallRequest,
) -> Result<PreparedOp, String> {
    check_recipient(rpc, stack, &account.address, req)?;
    check_funds(rpc, stack, &account.address, req.value)?;
    bundler
        .require_entry_point(&stack.entry_point)
        .map_err(|e| format!("{}. Nothing was signed or sent.", e.explain()))?;
    prepare_sponsored_op(
        rpc,
        sponsor,
        bundler,
        stack,
        account,
        public_key,
        execute_calldata(&req.to, req.value, &req.data),
    )
    .map_err(|e| format!("{e}. Nothing was signed or sent."))
}

// ------------------------------------------------------------------------------ pending calls

struct PendingCall {
    op: UserOp,
    hash: [u8; 32],
    account: MemberAccount,
    stack: AaStack,
    created: Instant,
}

static PENDING: Mutex<Option<HashMap<String, PendingCall>>> = Mutex::new(None);

fn pending() -> Result<std::sync::MutexGuard<'static, Option<HashMap<String, PendingCall>>>, String>
{
    PENDING
        .lock()
        .map_err(|_| "account call lock poisoned".to_string())
}

/// Hold a prepared call under its ceremony id, dropping expired ones and the oldest over the cap.
fn hold(id: String, c: PendingCall) -> Result<(), String> {
    let mut g = pending()?;
    let map = g.get_or_insert_with(HashMap::new);
    map.retain(|_, p| p.created.elapsed() < PENDING_TTL);
    while map.len() >= MAX_PENDING {
        let Some(oldest) = map
            .iter()
            .min_by_key(|(_, p)| p.created)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        map.remove(&oldest);
    }
    map.insert(id, c);
    Ok(())
}

/// Take (consume) a prepared call; refuses an unknown or expired one.
fn take(id: &str) -> Result<PendingCall, String> {
    let mut g = pending()?;
    let c = g
        .as_mut()
        .and_then(|map| map.remove(id))
        .ok_or_else(|| "this call is no longer pending (sent, cancelled or replaced); nothing was sent. Start again.".to_string())?;
    if c.created.elapsed() >= PENDING_TTL {
        return Err(
            "this call waited too long for approval and expired; nothing was sent. Start again."
                .into(),
        );
    }
    Ok(c)
}

/// The member's sentence for a failed `eth_sendUserOperation` (see `membership_pq_mint`): a
/// JSON-RPC refusal means nothing is on chain; a lost answer means it may have been accepted.
fn send_error(e: AaError, hash: &[u8; 32]) -> String {
    match e {
        AaError::Rpc { .. } => format!(
            "The call was signed but not accepted: {}. Nothing is on chain; you can start again.",
            e.explain()
        ),
        _ => format!(
            "The call was signed and sent, but Core could not read the bundler's answer: {}. It may have been accepted: check the status of operation {} before trying again.",
            e.explain(),
            hex0x(hash)
        ),
    }
}

// ------------------------------------------------------------------------------ wire types

/// The member's account as the wallet shows it (all public).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqCallAccount {
    /// The active network has a PQ account stack: sends and contract calls go through it.
    pub available: bool,
    /// Why not, when `available` is false.
    pub reason: Option<String>,
    /// `0x` + 40 hex, or `None` when this device has no member key yet (made by the mint).
    pub address: Option<String>,
    /// The account is on chain.
    pub deployed: bool,
    /// The account's balance in wei (decimal), when read.
    pub balance_wei: Option<String>,
    /// The wallet key's own address (the account's co-signer).
    pub wallet: Option<String>,
}

/// A call ready for the member's approval.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqCallReady {
    /// The pending `personal_sign` ceremony over `userOpHash`.
    pub ceremony: crate::ceremony::CeremonyView,
    /// The member's post-quantum account (the sender).
    pub account: String,
    /// The call: recipient, value (decimal wei), calldata (`0x` for a plain transfer).
    pub to: String,
    pub value_wei: String,
    pub data: String,
    /// This op also creates the account on chain.
    pub deploying: bool,
    /// The paymaster that pays the fee.
    pub paymaster: String,
    /// The most the sponsor can be charged for this op, in wei (the member pays no fee).
    pub max_cost_wei: String,
    /// `0x` + 64 hex: the hash both keys sign (the ceremony shows the same bytes).
    pub user_op_hash: String,
    /// Seconds the member has to approve.
    pub expires_in_secs: u64,
}

/// A sent call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqCallSent {
    pub user_op_hash: String,
}

// ------------------------------------------------------------------------------ helpers

/// The active network profile's AA stack and the profile (its checked RPC).
fn stack_profile() -> Result<(AaStack, &'static crate::network_profile::NetworkProfile), String> {
    let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
    let stack = AaStack::from_profile(profile.pq_accounts.as_ref(), profile.chain_id)?;
    Ok((stack, profile))
}

fn ceremony_state(
    app: &tauri::AppHandle,
) -> Result<tauri::State<'_, crate::ceremony::CeremonyState>, String> {
    tauri::Manager::try_state::<crate::ceremony::CeremonyState>(app)
        .ok_or_else(|| "internal: managed state unavailable".to_string())
}

// ------------------------------------------------------------------------------ commands

/// **pq_call_account**: whether the active network sends through the member's PQAccount, and
/// that account's address, deployment and balance.
/// Data source: the active profile's `pqAccounts` section and checked chain RPC (`eth_getCode`,
/// `eth_getBalance`), the sealed member key's public key hash and the unlocked wallet's address.
#[tauri::command]
pub async fn pq_call_account(app: tauri::AppHandle) -> Result<PqCallAccount, String> {
    crate::blocking::off_main(move || {
        let (stack, profile) = match stack_profile() {
            Ok(v) => v,
            Err(reason) => {
                return Ok(PqCallAccount {
                    available: false,
                    reason: Some(reason),
                    address: None,
                    deployed: false,
                    balance_wei: None,
                    wallet: None,
                })
            }
        };
        let wallet = wallet_address(&app)?;
        let key = with_keys(&app, |s| s.open())?;
        let Some(key) = key else {
            return Ok(PqCallAccount {
                available: true,
                reason: None,
                address: None,
                deployed: false,
                balance_wei: None,
                wallet: Some(hex0x(&wallet)),
            });
        };
        let account = member_account(&stack, key.public_key_hash(), wallet)?;
        drop(key);
        let rpc = super::membership_stark::chain_rpc(profile)?;
        let deployed = is_deployed(&rpc, &stack, &account.address)?;
        let balance = rpc
            .get_balance(&hex0x(&account.address))
            .map_err(|e| format!("could not read your member account's balance: {e}"))?;
        Ok(PqCallAccount {
            available: true,
            reason: None,
            address: Some(hex0x(&account.address)),
            deployed,
            balance_wei: Some(balance.to_string()),
            wallet: Some(hex0x(&wallet)),
        })
    })
    .await
}

/// **pq_call_prepare**: check one call (`to`, `value_wei` decimal, `data` hex; empty data = a
/// plain transfer) against the chain, build the sponsored UserOp from the member's PQAccount and
/// open its `personal_sign` ceremony. Signs and sends nothing.
/// Data source: the active profile's `pqAccounts` and checked chain RPC (`eth_getCode` of the
/// recipient and the account, `eth_getBalance`, `EntryPoint.getNonce`, `eth_gasPrice`), the FL
/// payouts policy held by the ceremony state, the sponsor (`pm_getPaymasterStubData`,
/// `pm_getPaymasterData`) and the bundler (`eth_supportedEntryPoints`,
/// `eth_estimateUserOperationGas`), the sealed member key and the unlocked wallet's address.
#[tauri::command]
pub async fn pq_call_prepare(
    app: tauri::AppHandle,
    to: String,
    value_wei: String,
    data: String,
) -> Result<PqCallReady, String> {
    crate::blocking::off_main(move || {
        let req = parse_request(&to, &value_wei, &data)?;
        let (stack, profile) = stack_profile()?;
        let rpc = super::membership_stark::chain_rpc(profile)?;
        let ceremony = ceremony_state(&app)?;
        crate::contract_reader::payouts_gate_for_write(
            ceremony.0.payouts_policy(),
            &rpc,
            &hex0x(&req.to),
            &req.data,
        )
        .map_err(|e| format!("{e}; nothing was signed or sent"))?;
        let wallet = wallet_address(&app)?;
        let key = with_keys(&app, |s| s.open())?.ok_or_else(|| {
            "this device has no member account key yet. Mint your membership first (Identity, Membership): it creates your member account. Nothing was signed or sent.".to_string()
        })?;
        let account = member_account(&stack, key.public_key_hash(), wallet)?;
        let public_key = *key.public_key();
        drop(key);

        let sponsor = AaClient::sponsor(UreqPost, &stack);
        let bundler = AaClient::bundler(UreqPost, &stack);
        let prepared = prepare_call(
            &rpc,
            &sponsor,
            &bundler,
            &stack,
            &account,
            &public_key,
            &req,
        )?;

        let view = ceremony.0.request(crate::ceremony::SignatureIntent {
            origin: "local-user".to_string(),
            kind: crate::ceremony::IntentKind::PersonalSign,
            chain_id: stack.chain_id,
            raw: hex0x(&prepared.hash),
        });
        let paymaster = prepared
            .op
            .paymaster
            .as_ref()
            .map(|p| hex0x(&p.address))
            .unwrap_or_default();
        let ready = PqCallReady {
            ceremony: view.clone(),
            account: hex0x(&account.address),
            to: hex0x(&req.to),
            value_wei: req.value.to_string(),
            data: hex0x(&req.data),
            deploying: prepared.deploying,
            paymaster,
            max_cost_wei: prepared.max_cost_wei.to_string(),
            user_op_hash: hex0x(&prepared.hash),
            expires_in_secs: PENDING_TTL.as_secs(),
        };
        hold(
            view.id,
            PendingCall {
                op: prepared.op,
                hash: prepared.hash,
                account,
                stack,
                created: Instant::now(),
            },
        )?;
        Ok(ready)
    })
    .await
}

/// **pq_call_submit**: finish the hybrid signature for the prepared call under `ceremony_id` with
/// the wallet signature that ceremony's approval returned (`sig_hex`, 65 bytes), and send it to
/// the bundler. The ML-DSA key signs only if `sig_hex` is the account co-signer's signature over
/// the prepared op's hash.
/// Data source: the prepared call held in memory under `ceremony_id`, the sealed member key, and
/// the bundler's `eth_sendUserOperation` answer.
#[tauri::command]
pub async fn pq_call_submit(
    app: tauri::AppHandle,
    ceremony_id: String,
    sig_hex: String,
) -> Result<PqCallSent, String> {
    crate::blocking::off_main(move || {
        let c = take(&ceremony_id)?;
        let wallet_sig = hex::decode(sig_hex.trim_start_matches("0x"))
            .map_err(|_| "the wallet signature is not hex; nothing was sent".to_string())?;
        let key = with_keys(&app, |s| s.open())?
            .ok_or_else(|| "this device's member account key is gone; nothing was sent".to_string())?;
        let mut op = c.op;
        op.signature = complete_signature(&key, &c.account, &c.hash, &wallet_sig)?;
        drop(key);
        op.check().map_err(|e| format!("{e}; nothing was sent"))?;
        let bundler = AaClient::bundler(UreqPost, &c.stack);
        let accepted = bundler
            .send_for(&op, &c.stack, creation_proof(&op, &c.account))
            .map_err(|e| send_error(e, &c.hash))?;
        if accepted != c.hash {
            return Err(format!(
                "the bundler accepted the call under another hash ({}), not the one you approved ({}); check its status before trying again",
                hex0x(&accepted),
                hex0x(&c.hash)
            ));
        }
        Ok(PqCallSent {
            user_op_hash: hex0x(&accepted),
        })
    })
    .await
}

/// **pq_call_cancel**: drop a prepared call (the wallet review also rejects its ceremony).
/// Data source: the in-memory table of prepared calls only.
#[tauri::command]
pub async fn pq_call_cancel(ceremony_id: String) -> Result<(), String> {
    crate::blocking::off_main(move || {
        if let Some(map) = pending()?.as_mut() {
            map.remove(&ceremony_id);
        }
        Ok(())
    })
    .await
}

/// **pq_call_status**: the sent call's receipt from the bundler, or `Pending`.
/// Data source: the bundler's `eth_getUserOperationReceipt` at the active profile's `bundlerUrl`.
#[tauri::command]
pub async fn pq_call_status(user_op_hash: String) -> Result<PqCallStatus, String> {
    crate::blocking::off_main(move || {
        let (stack, _) = stack_profile()?;
        op_status(&AaClient::bundler(UreqPost, &stack), &user_op_hash)
    })
    .await
}

/// The receipt of `user_op_hash` as the member sees it.
pub fn op_status<P: JsonRpcPost>(
    bundler: &AaClient<P>,
    user_op_hash: &str,
) -> Result<PqCallStatus, String> {
    let h = super::aa_userop::parse_word(&serde_json::Value::from(user_op_hash), "userOpHash")?;
    match bundler.receipt(&h).map_err(|e| e.explain())? {
        None => Ok(PqCallStatus::Pending),
        Some(r) => Ok(PqCallStatus::Included {
            success: r.success,
            transaction_hash: hex0x(&r.transaction_hash),
            block_number: r.block_number.to_string(),
        }),
    }
}

#[cfg(test)]
#[path = "pq_call_tests.rs"]
mod tests;
