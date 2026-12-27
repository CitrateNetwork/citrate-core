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
//!   gate as `contract_write_propose`);
//! - any new call while an earlier one from this account has no known outcome (below).
//!
//! **A sent call with no answer is not a failed call (LASTWORK F-11).** When Core cannot read the
//! bundler's answer to `eth_sendUserOperation`, the operation may still reach a block. Core then
//! keeps it as *unresolved* (public facts only, in `pq_call/unresolved.json` under the app-data
//! folder, so a restart does not forget it), reports it as sent but unconfirmed, and refuses to
//! prepare another call from the same account until that one has an outcome: a receipt, a used
//! nonce, or the end of the sponsor's approval window, after which it can no longer be included.
//! A new call prepared after that window reads the same nonce, so the two can never both land.
//!
//! **The record comes first, and a hold always ends (SEND-FIX2).** Core writes the record of a
//! call before the operation leaves the device ([`send_prepared`]) and marks it with the
//! bundler's answer afterwards, so an exit at any moment leaves the record behind. A record is
//! settled wherever the wallet reads the account ([`account_hold`], on load, on the wallet's
//! timer and on "Check again"), not only when a new call is prepared: a call that can no longer
//! be included stops holding new calls by itself, and the wallet is told when a hold ends at the
//! latest. The end of the sponsor's approval is judged by the network's own time (the latest
//! block), with a bound on this device's clock only as the last resort, and a new call that
//! replaces a lapsed one must carry that one's nonce ([`prepare_replacing`]).
//!
//! **No record binds for good (SEND-FIX3).** That nonce binding lasts while the earlier operation
//! could still be included, and a day past that by the network's time
//! ([`Unresolved::released_at_secs`]). Then the record is forgotten, but only once a nonce read in
//! the same command shows its nonce unused; a used nonce is told once as an inclusion, and a nonce
//! that cannot be read keeps the record. Whatever nonce the network answers, a record stops new
//! calls for a bounded time only. Only the network's time enters that window: a new call's
//! approval end is checked against it before anything is signed.
//!
//! **Refusals (SEND-FIX B8).** Every command answers a refusal as [`CallRefusal`]: the plain
//! sentence in `message`, the service's own code in `detail` for a details field. The code is
//! never part of the sentence.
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
//! (`eth_getCode`, `eth_getBalance`, `EntryPoint.getNonce`, `eth_gasPrice`, `eth_getLogs`,
//! `eth_getTransactionReceipt`, `eth_getBlockByNumber`); the sponsor
//! (`pm_getPaymasterStubData`, `pm_getPaymasterData`) and the bundler
//! (`eth_supportedEntryPoints`, `eth_estimateUserOperationGas`, `eth_sendUserOperation`,
//! `eth_getUserOperationReceipt`); Core's own record of unresolved calls (`pq_call/unresolved.json`
//! in the app-data folder). A network without `pqAccounts` refuses with `aa_client::NO_AA_STACK`.

#[path = "pq_receipt.rs"]
mod pq_receipt;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::aa_client::{AaClient, AaError, AaStack, JsonRpcPost, UreqPost};
use super::aa_userop::UserOp;
use super::membership_pq_mint::{wallet_address, with_keys, PENDING_TTL};
use super::pq_member_account::{
    complete_signature, creation_proof, entry_point_nonce, execute_calldata, is_deployed,
    member_account, prepare_op, MemberAccount, OpKind, OpRefusal, PreparedOp,
};
use crate::rpc::{RpcClient, RpcTransport};
use citrate_wallet_core::pq_account::{clone_runtime_code, PUBLIC_KEY_LEN};

/// At most this many prepared calls are held (a call is small; the cap bounds abuse).
const MAX_PENDING: usize = 4;

/// The status of a sent call. `Pending` and `Included` have the mint's wire shape
/// (`membership_pq_mint::PqMintStatus`); `Refused` is the bundler's answer for an operation whose
/// bundle the network refused (`eth_getUserOperationReceipt` error -32004).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "state"
)]
pub enum PqCallStatus {
    /// The bundler has the op; it is not in a block yet.
    Pending,
    /// In a block: `success` is the call's outcome (a reverted call is still included).
    Included {
        success: bool,
        transaction_hash: String,
        block_number: String,
    },
    /// The network refused the bundle that carried the operation. `dropped`: the bundler will not
    /// send it again (nothing moved; a new call may be made). Not dropped: the bundler still holds
    /// it and tries again. `message` is the plain sentence, `detail` the bundler's own text.
    Refused {
        dropped: bool,
        message: String,
        detail: Option<String>,
    },
    /// Without an exact receipt the account nonce has moved past it: an
    /// operation with that nonce was included (this one, unless another device sent with the
    /// same account). Never shown as dropped; the wallet reads the account for Core's sentence.
    NonceUsed,
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

// ------------------------------------------------------------------------------ refusals

/// A refusal as the webview gets it: the sentence the member reads and, when a service answered,
/// that service's own code and text for a details field (never shown inside the sentence).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallRefusal {
    pub message: String,
    pub detail: Option<String>,
}

impl From<String> for CallRefusal {
    fn from(message: String) -> Self {
        CallRefusal {
            message,
            detail: None,
        }
    }
}

impl From<&str> for CallRefusal {
    fn from(message: &str) -> Self {
        CallRefusal::from(message.to_string())
    }
}

impl std::fmt::Display for CallRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

const NOTHING_SENT: &str = "Nothing was signed or sent.";

/// `text` as a full sentence that ends by saying nothing was signed or sent (once).
fn nothing_sent(text: &str) -> String {
    let t = text.trim_end_matches(['.', ' ']);
    if t.to_lowercase().ends_with("nothing was signed or sent") {
        format!("{t}.")
    } else {
        format!("{t}. {NOTHING_SENT}")
    }
}

impl CallRefusal {
    /// A service's refusal before anything was signed.
    fn before_signing(e: &AaError) -> Self {
        CallRefusal {
            message: nothing_sent(&e.plain()),
            detail: Some(e.detail()),
        }
    }
}

impl From<OpRefusal> for CallRefusal {
    fn from(e: OpRefusal) -> Self {
        CallRefusal {
            message: nothing_sent(&e.plain()),
            detail: e.detail(),
        }
    }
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

/// A chain read that failed, as a refusal: a plain sentence, with the chain client's own text
/// kept apart as the detail (SEND-FIX2 S6).
fn chain_read_refusal(what: &str, cause: impl std::fmt::Display) -> CallRefusal {
    CallRefusal {
        message: format!(
            "Core could not read {what} from the network just now. Try again in a moment. Nothing was signed or sent."
        ),
        detail: Some(format!("chain: {cause}")),
    }
}

/// `pq_member_account::is_deployed`'s refusal: a failed read becomes the plain sentence with the
/// chain client's text as detail; its own finding (foreign code at the address) is kept as said.
fn account_read_refusal(e: String) -> CallRefusal {
    match e.strip_prefix("could not read your account from the chain: ") {
        Some(cause) => chain_read_refusal("your member account", cause),
        None => nothing_sent(&e).into(),
    }
}

/// The recipient is fit for this call: it holds code (E-6), it is not the sender, and a plain
/// transfer goes only to a PQAccount clone of this network's implementation.
#[cfg(test)] // the tests drive the rule through this original entry point
pub fn check_recipient<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    sender: &[u8; 20],
    req: &CallRequest,
) -> Result<(), String> {
    recipient_refusal(rpc, stack, sender, req).map_err(|r| r.message)
}

/// [`check_recipient`], with the chain client's text of a failed read as the refusal's detail.
pub fn recipient_refusal<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    sender: &[u8; 20],
    req: &CallRequest,
) -> Result<(), CallRefusal> {
    if req.to == *sender {
        return Err("the recipient is your own member account; nothing was signed or sent".into());
    }
    let code = rpc
        .get_code(&hex0x(&req.to))
        .map_err(|e| chain_read_refusal("the recipient", e))?;
    if code.is_empty() {
        // SEND-FIX B4: say what is true. An address with no code is either a wallet key or a
        // member account its owner has not put on the network yet; neither can hold SALT here.
        return Err(if req.is_transfer() {
            format!(
                "{} has not set up a member account on this network yet, so it cannot receive SALT. A member account is on the network after its owner's first operation (the membership mint). Ask the recipient to finish their membership, then send again. Nothing was signed or sent.",
                hex0x(&req.to)
            )
        } else {
            format!(
                "{} is not a contract on this network (nothing is deployed at that address), so the call would do nothing. Nothing was signed or sent.",
                hex0x(&req.to)
            )
        }
        .into());
    }
    if req.is_transfer() && !is_clone(&code, &stack.implementation) {
        return Err(format!(
            "{} is a contract, not a member account. Citrate's sponsor pays for plain transfers only to member accounts. Nothing was signed or sent.",
            hex0x(&req.to)
        )
        .into());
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
#[cfg(test)] // the tests drive the rule through this original entry point
pub fn check_funds<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    account: &[u8; 20],
    value: u128,
) -> Result<(), String> {
    funds_refusal(rpc, stack, account, value).map_err(|r| r.message)
}

/// [`check_funds`], with the chain client's text of a failed read as the refusal's detail. The
/// member's sentence speaks in SALT.
pub fn funds_refusal<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    account: &[u8; 20],
    value: u128,
) -> Result<(), CallRefusal> {
    if value == 0 {
        return Ok(());
    }
    let deployed = is_deployed(rpc, stack, account).map_err(account_read_refusal)?;
    if !deployed {
        return Err("your member account is not on the network yet, so it holds nothing to send. Nothing was signed or sent.".into());
    }
    let balance = rpc
        .get_balance(&hex0x(account))
        .map_err(|e| chain_read_refusal("your member account's balance", e))?;
    if balance < value {
        return Err(format!(
            "your member account holds {} SALT, less than the {} SALT this call sends. Nothing was signed or sent.",
            salt_text(&balance.to_string()),
            salt_text(&value.to_string())
        )
        .into());
    }
    Ok(())
}

/// Check the call against the chain, then build and sponsor its op (nothing signed by the member).
#[cfg(test)] // GUARDIANS-064: production goes through the `_to` form with a CallTarget
#[allow(clippy::too_many_arguments)]
pub fn prepare_call<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    sponsor: &AaClient<P>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &MemberAccount,
    public_key: &[u8; PUBLIC_KEY_LEN],
    req: &CallRequest,
) -> Result<PreparedOp, CallRefusal> {
    prepare_call_to(
        CallTarget::Member,
        rpc,
        sponsor,
        bundler,
        stack,
        account,
        public_key,
        req,
    )
}

/// Who a prepared call may go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallTarget {
    /// A call the webview asked for: never the member's own account ([`recipient_refusal`]).
    Member,
    /// GUARDIANS-064: an account-setup call Core built itself (`rotate` or `cancelRecovery` on the
    /// member's own account, no value). Only `lanes::l0::pq_guardians` builds these; the webview
    /// cannot name one (`pq_call_prepare` always uses [`CallTarget::Member`]).
    AccountSetup,
}

/// The selectors an [`CallTarget::AccountSetup`] call may carry: the ones citrate-bundler's
/// `account-setup` sponsor rule allows on the sender itself (`rotate(Config)` 0x7353a2b1,
/// `cancelRecovery()` 0x0ba234d6).
pub const ACCOUNT_SETUP_SELECTORS: [[u8; 4]; 2] =
    [[0x73, 0x53, 0xa2, 0xb1], [0x0b, 0xa2, 0x34, 0xd6]];

/// An account-setup call goes to the sender itself, carries no value and one of
/// [`ACCOUNT_SETUP_SELECTORS`].
pub fn account_setup_refusal(sender: &[u8; 20], req: &CallRequest) -> Result<(), CallRefusal> {
    let selector_ok = req
        .data
        .get(..4)
        .is_some_and(|s| ACCOUNT_SETUP_SELECTORS.iter().any(|a| a == s));
    if req.to != *sender || req.value != 0 || !selector_ok {
        return Err("internal: an account-setup call must be rotate or cancelRecovery on your own member account, with no value; nothing was signed or sent".into());
    }
    Ok(())
}

/// [`prepare_call`] for `target`.
#[allow(clippy::too_many_arguments)]
pub fn prepare_call_to<T: RpcTransport, P: JsonRpcPost>(
    target: CallTarget,
    rpc: &RpcClient<T>,
    sponsor: &AaClient<P>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &MemberAccount,
    public_key: &[u8; PUBLIC_KEY_LEN],
    req: &CallRequest,
) -> Result<PreparedOp, CallRefusal> {
    match target {
        CallTarget::Member => recipient_refusal(rpc, stack, &account.address, req)?,
        CallTarget::AccountSetup => account_setup_refusal(&account.address, req)?,
    }
    funds_refusal(rpc, stack, &account.address, req.value)?;
    bundler
        .require_entry_point(&stack.entry_point)
        .map_err(|e| CallRefusal::before_signing(&e))?;
    let kind = if req.is_transfer() {
        OpKind::Send
    } else {
        OpKind::Call
    };
    Ok(prepare_op(
        kind,
        rpc,
        sponsor,
        bundler,
        stack,
        account,
        public_key,
        execute_calldata(&req.to, req.value, &req.data),
    )?)
}

// ------------------------------------------------------------------------------ unresolved calls

/// The sponsor signs an approval for at most this long (citrate-bundler `SPONSOR_VALIDITY_SEC` is
/// clamped to 60..3600 s). The longest Core waits on an unresolved call when the approval's own
/// end cannot be read.
pub const MAX_SPONSOR_VALIDITY_SECS: u64 = 3600;
/// Slack between this device's clock and the chain's when judging the approval's end.
pub const VALIDITY_SLACK_SECS: u64 = 120;
/// At most this many unresolved calls are kept (the oldest goes first).
const MAX_UNRESOLVED: usize = 8;
/// A settled record is kept this long past its end, for the nonce check of the next call and
/// so the member is told its outcome.
pub const SETTLED_KEEP_SECS: u64 = 24 * 3600;
/// How long past the end of its sponsor's approval, by the network's time, a record still binds
/// the next call to its nonce (SEND-FIX3). Past it the operation has long been unable to be
/// included, so the record binds nothing and is forgotten: no record stops new calls for good.
pub const RELEASE_MARGIN_SECS: u64 = 24 * 3600;
/// The most this device's clock may move the end Core gives an unchecked record past the
/// network's time it reads then ([`with_network_end`], SEND-FIX3 round 5). It only ever makes the
/// end later.
pub const UNCHECKED_DEVICE_LEAD_SECS: u64 = 2 * RELEASE_MARGIN_SECS;
/// The longest one account read or one prepare spends asking after earlier calls. A record not
/// reached in that time is reported as not checked and keeps holding.
pub const SETTLE_BUDGET: std::time::Duration = std::time::Duration::from_secs(20);
const UNRESOLVED_DIR: &str = "pq_call";
const UNRESOLVED_FILE: &str = "unresolved.json";

/// A sent call whose outcome Core does not know (public facts only; no key, no signature).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unresolved {
    pub chain_id: u64,
    /// The sending member account, `0x` + 40 hex.
    pub account: String,
    /// `0x` + 64 hex.
    pub user_op_hash: String,
    /// The operation's EntryPoint nonce, `0x` + 64 hex.
    pub nonce: String,
    pub to: String,
    /// Decimal wei.
    pub value_wei: String,
    /// True for a plain SALT transfer.
    pub transfer: bool,
    /// Unix seconds when Core sent it.
    pub sent_at_secs: u64,
    /// Unix seconds when the sponsor's approval ends (from its paymaster data); 0 = not read.
    pub valid_until_secs: u64,
    /// What Core knows of the bundler's answer (SEND-FIX2 S2). A record from before this field
    /// reads as [`SendPhase::NoAnswer`].
    #[serde(default)]
    pub phase: SendPhase,
    /// The outcome, once Core has read one ([`account_hold`], [`status_and_settle`]). A settled
    /// record holds no new call. An included one is kept until the member has been told once
    /// ([`settle_earlier`]). An ended one (lapsed or dropped) is kept until a call that replaces
    /// it has its own record ([`send_prepared`]): until then every prepared call is bound to its
    /// nonce ([`EarlierOutcome::still_binds`]). It is let go earlier only once the network's time
    /// shows it can no longer be included, with a margin ([`Unresolved::released`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled: Option<EarlierOutcome>,
    /// The network's time (latest block) against which Core checked this call's approval end
    /// before it was signed ([`sponsor_end_refusal`], SEND-FIX3 round 5). 0: not checked (a
    /// record written before that check existed). A checked end is never rewritten.
    #[serde(default)]
    pub checked_at_secs: u64,
    /// The network's time at which Core gave an unchecked record its end
    /// ([`with_network_end`]), because the record had no usable one. 0: the end is the sponsor's.
    #[serde(default)]
    pub anchored_at_secs: u64,
}

/// Where a recorded call stands with the bundler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SendPhase {
    /// Written before the operation left the device; no answer has been recorded. After a
    /// restart this is a send that was cut off: it may or may not have reached the bundler.
    Sending,
    /// The bundler accepted the operation; it is waiting for a block.
    Accepted,
    /// The operation went out and Core could not read the bundler's answer.
    #[default]
    NoAnswer,
}

impl Unresolved {
    /// After this moment the operation can no longer be included: the sponsor's approval has
    /// ended (plus clock slack). Never later than the sponsor's longest validity after sending.
    #[cfg(test)] // the tests drive the rule through this original entry point
    pub fn lapses_at_secs(&self) -> u64 {
        let cap = self.sent_at_secs.saturating_add(MAX_SPONSOR_VALIDITY_SECS);
        let end = if self.valid_until_secs == 0 {
            cap
        } else {
            self.valid_until_secs.min(cap)
        };
        end.saturating_add(VALIDITY_SLACK_SECS)
    }

    /// Seconds until the operation can no longer be included; 0 = it has lapsed (SEND-FIX2 S3).
    ///
    /// The sponsor's `validUntil` is the network's time, so it is compared with the network's
    /// time: `chain_now_secs`, the latest block's timestamp. This device's clock is used only
    /// for how long ago the call was sent (both ends read from the same clock, so a clock that is
    /// simply wrong by a constant changes nothing): past the sponsor's longest validity the hold
    /// ends whatever the network says, so a hold always has an end. Without a readable network
    /// time, or when the approval's end was not read, only that bound applies.
    pub fn secs_left(&self, chain_now_secs: Option<u64>, device_now_secs: u64) -> u64 {
        let longest = MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS;
        let since_sent = device_now_secs.saturating_sub(self.sent_at_secs);
        let by_device = longest.saturating_sub(since_sent);
        match chain_now_secs {
            Some(chain_now) if self.valid_until_secs != 0 => self
                .valid_until_secs
                .saturating_add(VALIDITY_SLACK_SECS)
                .saturating_sub(chain_now)
                .min(by_device),
            _ => by_device,
        }
    }

    /// Core checked this record's approval end at prepare against the network's time, and the end
    /// passed that check (SEND-FIX3 round 5). Such an end is never changed afterwards.
    pub fn end_checked(&self) -> bool {
        self.checked_at_secs != 0
            && self.valid_until_secs != 0
            && self.valid_until_secs
                <= self
                    .checked_at_secs
                    .saturating_add(MAX_SPONSOR_VALIDITY_SECS)
                    .saturating_add(VALIDITY_SLACK_SECS)
    }

    /// The network's time from which this record's window is over (SEND-FIX3):
    /// [`RELEASE_MARGIN_SECS`] past the end of the sponsor's approval, plus clock slack. Only the
    /// network's time enters it (round 4): a new call's approval end is checked against the
    /// network's time before anything is signed ([`sponsor_end_refusal`]), and a record without a
    /// usable end gets one from the network's time at its first read ([`with_network_end`]).
    pub fn released_at_secs(&self) -> u64 {
        self.valid_until_secs
            .saturating_add(VALIDITY_SLACK_SECS)
            .saturating_add(RELEASE_MARGIN_SECS)
    }

    /// The record's window is over: the network's time (`chain_now_secs`, the latest block) is
    /// at or past [`Self::released_at_secs`]. Without the network's time, or without an end, it
    /// is not. Past its window a record is still let go only after a nonce read in the same
    /// command shows its nonce unused ([`judged`]).
    pub fn released(&self, chain_now_secs: Option<u64>) -> bool {
        self.valid_until_secs != 0 && chain_now_secs.is_some_and(|t| t >= self.released_at_secs())
    }

    /// The sponsor's approval has ended by the network's time, not only by the bound on this
    /// device's clock.
    fn lapsed_by_network(&self, chain_now_secs: Option<u64>) -> bool {
        self.valid_until_secs != 0
            && chain_now_secs
                .is_some_and(|t| t >= self.valid_until_secs.saturating_add(VALIDITY_SLACK_SECS))
    }

    fn what(&self) -> String {
        if self.transfer {
            format!("send of {} SALT to {}", salt_text(&self.value_wei), self.to)
        } else {
            format!("call to {}", self.to)
        }
    }
}

/// Exact SALT text for decimal wei (18 decimals), e.g. `1.5`. Anything else is returned as is.
fn salt_text(wei: &str) -> String {
    let Ok(v) = wei.parse::<u128>() else {
        return wei.to_string();
    };
    let unit = 1_000_000_000_000_000_000u128;
    let frac = format!("{:018}", v % unit);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        (v / unit).to_string()
    } else {
        format!("{}.{frac}", v / unit)
    }
}

/// The sponsor approval's `validUntil` (unix seconds): the first 6 bytes of the TOK1B paymaster
/// data (`validUntil (6) | validAfter (6) | ...`, citrate-bundler `sponsor/src/paymaster.ts`).
/// 0 when the op has no paymaster data that long.
pub fn sponsor_valid_until(op: &UserOp) -> u64 {
    op.paymaster
        .as_ref()
        .and_then(|p| p.data.get(..6))
        .map(|b| b.iter().fold(0u64, |acc, x| (acc << 8) | u64::from(*x)))
        .unwrap_or(0)
}

/// Core's record of unresolved calls: one small JSON file, rewritten whole and renamed into place.
#[derive(Debug, Clone)]
pub struct UnresolvedStore {
    file: PathBuf,
}

/// One process writes this file; the lock keeps a read-modify-write whole.
static UNRESOLVED_LOCK: Mutex<()> = Mutex::new(());

impl UnresolvedStore {
    /// The store inside `app_data` (the app-data folder).
    pub fn in_dir(app_data: &std::path::Path) -> Self {
        Self {
            file: app_data.join(UNRESOLVED_DIR).join(UNRESOLVED_FILE),
        }
    }

    /// Every record. A missing file is no records. A file Core cannot read as its own format is
    /// an error: the caller refuses rather than guess that nothing is outstanding.
    pub fn list(&self) -> Result<Vec<Unresolved>, String> {
        let bytes = match std::fs::read(&self.file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(format!(
                    "Core could not read its record of earlier calls ({})",
                    e.kind()
                ))
            }
        };
        serde_json::from_slice(&bytes)
            .map_err(|_| "Core's record of earlier calls is damaged".to_string())
    }

    fn write(&self, all: &[Unresolved]) -> Result<(), String> {
        let fail = |e: std::io::Error| {
            format!(
                "Core could not save its record of earlier calls ({})",
                e.kind()
            )
        };
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(fail)?;
        }
        let bytes = serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?;
        let tmp = self.file.with_extension("json.tmp");
        std::fs::write(&tmp, bytes).map_err(fail)?;
        std::fs::rename(&tmp, &self.file).map_err(fail)
    }

    /// Move a file Core cannot read out of the way (kept beside it for support), so the next
    /// read starts clean.
    pub fn set_aside(&self) -> Result<(), String> {
        let _g = UNRESOLVED_LOCK
            .lock()
            .map_err(|_| "account call lock poisoned".to_string())?;
        match std::fs::rename(&self.file, self.file.with_extension("damaged.json")) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!(
                "Core could not set its damaged record of earlier calls aside ({})",
                e.kind()
            )),
        }
    }

    /// Record `u` (replacing a record of the same hash). Over the cap a record with a known
    /// outcome makes room ([`Self::swap`]); one that still holds is never dropped.
    #[cfg(test)]
    pub fn put(&self, u: Unresolved) -> Result<(), String> {
        self.swap(vec![u], &[])
    }

    /// In one write: record each of `put` (replacing a record of the same hash) and forget the
    /// records of `forget`.
    ///
    /// **The cap never drops a record that still holds.** Over [`MAX_UNRESOLVED`] the oldest
    /// record whose nonce is known to be used goes first, then the oldest ended one (lapsed or
    /// dropped). A record without an outcome, and the ones written by this call, are never
    /// dropped: when only those are left nothing is written and the caller is refused.
    pub fn swap(&self, put: Vec<Unresolved>, forget: &[String]) -> Result<(), String> {
        let _g = UNRESOLVED_LOCK
            .lock()
            .map_err(|_| "account call lock poisoned".to_string())?;
        // A damaged file must not stop the new record from being kept.
        self.swap_locked(self.list().unwrap_or_default(), put, forget)
    }

    fn swap_locked(
        &self,
        mut all: Vec<Unresolved>,
        put: Vec<Unresolved>,
        forget: &[String],
    ) -> Result<(), String> {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        all.retain(|x| {
            !forget.iter().any(|h| same(h, &x.user_op_hash))
                && !put.iter().any(|u| same(&u.user_op_hash, &x.user_op_hash))
        });
        let written: Vec<String> = put.iter().map(|u| u.user_op_hash.clone()).collect();
        all.extend(put);
        all.sort_by_key(|x| x.sent_at_secs);
        while all.len() > MAX_UNRESOLVED {
            let may_go = |x: &Unresolved| !written.iter().any(|h| same(h, &x.user_op_hash));
            let spent = all.iter().position(|x| {
                may_go(x)
                    && x.settled
                        .as_ref()
                        .is_some_and(|o| o.is_final() && !o.still_binds())
            });
            let ended = || {
                all.iter()
                    .position(|x| may_go(x) && x.settled.as_ref().is_some_and(|o| o.still_binds()))
            };
            let Some(at) = spent.or_else(ended) else {
                return Err(format!(
                    "Core is already following {MAX_UNRESOLVED} earlier calls that have no outcome yet and cannot keep a record of one more; a new call can be sent once one of them has an outcome"
                ));
            };
            all.remove(at);
        }
        self.write(&all)
    }

    /// Only update the original, still-in-flight row. A wallet poll can settle it or
    /// acknowledge a receipt before the submit RPC returns. A late answer must never
    /// recreate, downgrade or remove the result of that poll.
    fn finish_send(
        &self,
        original: &Unresolved,
        phase: Option<SendPhase>,
        replaced: &[Unresolved],
    ) -> Result<bool, String> {
        let _g = UNRESOLVED_LOCK
            .lock()
            .map_err(|_| "account call lock poisoned".to_string())?;
        let mut all = self.list()?;
        let Some(current) = all.iter_mut().find(|x| *x == original) else {
            return Ok(false);
        };
        if let Some(phase) = phase {
            current.phase = phase;
            self.write(&all)?;
        } else {
            // A definite refusal restores any older holds for this nonce in the same write.
            let back = replaced
                .iter()
                .filter(|r| {
                    !all.iter().any(|x| {
                        x != original
                            && x.chain_id == r.chain_id
                            && x.account.eq_ignore_ascii_case(&r.account)
                            && x.nonce.eq_ignore_ascii_case(&r.nonce)
                    })
                })
                .cloned()
                .collect();
            self.swap_locked(all, back, std::slice::from_ref(&original.user_op_hash))?;
        }
        Ok(true)
    }

    /// Forget the record of `user_op_hash` (it has an outcome).
    pub fn remove(&self, user_op_hash: &str) -> Result<(), String> {
        let _g = UNRESOLVED_LOCK
            .lock()
            .map_err(|_| "account call lock poisoned".to_string())?;
        let mut all = self.list()?;
        let before = all.len();
        all.retain(|x| !x.user_op_hash.eq_ignore_ascii_case(user_op_hash));
        if all.len() == before {
            return Ok(());
        }
        self.write(&all)
    }

    /// Write the outcome Core read for `user_op_hash` into its record (the record stays until a
    /// new call is prepared, a receipt is shown, or it is a day past its end).
    pub fn settle(&self, user_op_hash: &str, outcome: &EarlierOutcome) -> Result<(), String> {
        let _g = UNRESOLVED_LOCK
            .lock()
            .map_err(|_| "account call lock poisoned".to_string())?;
        let mut all = self.list()?;
        let mut changed = false;
        for u in all
            .iter_mut()
            .filter(|x| x.user_op_hash.eq_ignore_ascii_case(user_op_hash))
        {
            // A concurrent poll may have read the nonce before another found the event.
            // A weaker answer can never replace a confirmed operation.
            if !matches!(u.settled, Some(EarlierOutcome::Included { .. }))
                && u.settled.as_ref() != Some(outcome)
            {
                u.settled = Some(outcome.clone());
                changed = true;
            }
        }
        if changed {
            self.write(&all)
        } else {
            Ok(())
        }
    }

    /// Write `valid_until_secs` as the approval end of the record of `user_op_hash`
    /// ([`with_network_end`]).
    pub fn set_end(
        &self,
        user_op_hash: &str,
        valid_until_secs: u64,
        anchored_at_secs: u64,
    ) -> Result<(), String> {
        let _g = UNRESOLVED_LOCK
            .lock()
            .map_err(|_| "account call lock poisoned".to_string())?;
        let mut all = self.list()?;
        let mut changed = false;
        for u in all
            .iter_mut()
            .filter(|x| x.user_op_hash.eq_ignore_ascii_case(user_op_hash))
        {
            if (u.valid_until_secs, u.anchored_at_secs) != (valid_until_secs, anchored_at_secs) {
                u.valid_until_secs = valid_until_secs;
                u.anchored_at_secs = anchored_at_secs;
                changed = true;
            }
        }
        if changed {
            self.write(&all)
        } else {
            Ok(())
        }
    }

    /// Forget records whose nonce is known to be used (included, nonce used) once they are more
    /// than [`SETTLED_KEEP_SECS`] past the longest a call can stay valid: the member has had a
    /// day to be told. An ended record (lapsed, dropped) is not forgotten by this device's
    /// clock: it binds the next call to its nonce until that call's own record replaces it, the
    /// nonce is seen used, or the network's time passes [`Unresolved::released_at_secs`] and a
    /// nonce read shows it unused (a read of the account or a prepare forgets it then).
    pub fn prune(&self, device_now_secs: u64) -> Result<(), String> {
        let _g = UNRESOLVED_LOCK
            .lock()
            .map_err(|_| "account call lock poisoned".to_string())?;
        let mut all = self.list()?;
        let before = all.len();
        all.retain(|u| {
            let keep_until = u.sent_at_secs.saturating_add(
                MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS + SETTLED_KEEP_SECS,
            );
            match &u.settled {
                None => true,
                Some(o) if o.still_binds() => true,
                Some(_) => device_now_secs < keep_until,
            }
        });
        if all.len() == before {
            return Ok(());
        }
        self.write(&all)
    }

    /// The records of `account` on `chain_id`, oldest first.
    pub fn of(&self, chain_id: u64, account: &[u8; 20]) -> Result<Vec<Unresolved>, String> {
        let me = hex0x(account);
        Ok(self
            .list()?
            .into_iter()
            .filter(|u| u.chain_id == chain_id && u.account.eq_ignore_ascii_case(&me))
            .collect())
    }
}

/// What Core knows about one unresolved call right now. The four final outcomes are also what a
/// record's `settled` field holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum EarlierOutcome {
    /// The bundler or the canonical EntryPoint event supplied its receipt.
    Included {
        success: bool,
        transaction_hash: String,
        block_number: String,
    },
    /// No receipt, but the account's nonce has moved past it: an operation with that nonce was
    /// included (this one, unless another device sent with the same account).
    NonceUsed,
    /// It can no longer be included: the sponsor's approval ended and its nonce is still unused.
    Lapsed,
    /// The network refused the bundle that carried it and the bundler dropped it (it will not be
    /// sent again), and its nonce is still unused. `reason` is the plain sentence, `detail` the
    /// bundler's own text.
    Dropped { reason: String, detail: String },
    /// It may still be included. `secs_left` until it lapses.
    Waiting { secs_left: u64 },
    /// Core could not check (the bundler and the chain did not answer).
    Unknown,
}

impl EarlierOutcome {
    /// A final outcome: the call holds no new one any longer.
    pub fn is_final(&self) -> bool {
        !matches!(
            self,
            EarlierOutcome::Waiting { .. } | EarlierOutcome::Unknown
        )
    }

    /// An ended call: it holds no new call, but its nonce is still unused, so the call that
    /// replaces it must carry that nonce ([`nonce_still_free`]). Core's word that it ended rests
    /// on a clock or on the bundler; the shared nonce is what makes a late inclusion of either
    /// one leave the other invalid.
    pub fn still_binds(&self) -> bool {
        matches!(
            self,
            EarlierOutcome::Lapsed | EarlierOutcome::Dropped { .. }
        )
    }
}

/// The network's time: the latest block's timestamp from the checked RPC, when it can be read.
fn chain_now_secs<T: RpcTransport>(rpc: &RpcClient<T>) -> Option<u64> {
    crate::fl_market::read_head(rpc.transport())
        .ok()
        .map(|(_, timestamp)| timestamp)
}

/// Read the outcome of `u`: the bundler's receipt first, then the EntryPoint nonce, then whether
/// the bundler dropped it, then the sponsor approval's end by the network's time
/// ([`Unresolved::secs_left`]; `now_secs` is this device's clock, used only for the last-resort
/// bound). A used nonce triggers a bounded search for an exact EntryPoint event. A record
/// that ended (lapsed or dropped) keeps that outcome and asks the bundler nothing, but its nonce
/// is read again each time: once it has moved the outcome is [`EarlierOutcome::NonceUsed`],
/// whatever was said before. Reads only; changes nothing.
pub fn earlier_outcome<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    u: &Unresolved,
    now_secs: u64,
) -> EarlierOutcome {
    let ended = match u.settled.as_ref().filter(|o| o.is_final()) {
        Some(EarlierOutcome::NonceUsed) => {
            return pq_receipt::recover(rpc, stack, u).unwrap_or(EarlierOutcome::NonceUsed)
        }
        Some(o) if o.still_binds() => Some(o.clone()),
        Some(done) => return done.clone(),
        None => None,
    };
    let hash = super::aa_userop::parse_word(
        &serde_json::Value::from(u.user_op_hash.as_str()),
        "userOpHash",
    );
    let mut dropped = None;
    if let (Ok(h), None) = (hash, &ended) {
        match bundler.receipt_for(&h, Some((stack, &u.account, &u.nonce))) {
            Ok(Some(r)) => {
                return EarlierOutcome::Included {
                    success: r.success,
                    transaction_hash: hex0x(&r.transaction_hash),
                    block_number: r.block_number.to_string(),
                };
            }
            Err(e) => {
                dropped = e
                    .refused_after_send()
                    .filter(|r| r.dropped)
                    .map(|r| (r.why, e.detail()));
            }
            Ok(None) => {}
        }
    }
    let sent_nonce =
        super::aa_userop::parse_word(&serde_json::Value::from(u.nonce.as_str()), "nonce");
    let account =
        super::aa_userop::parse_address(&serde_json::Value::from(u.account.as_str()), "account");
    let (Ok(sent_nonce), Ok(account)) = (sent_nonce, account) else {
        if let Some(ended) = ended {
            return ended;
        }
        // A record whose nonce or account cannot be read can never be checked against the
        // chain. It must not hold for ever: it ends by time alone, as a record always can.
        return match u.secs_left(chain_now_secs(rpc), now_secs) {
            0 => EarlierOutcome::Lapsed,
            secs_left => EarlierOutcome::Waiting { secs_left },
        };
    };
    match entry_point_nonce(rpc, stack, &account) {
        // Big-endian words of one nonce key compare as numbers.
        Ok(now_nonce) if now_nonce > sent_nonce => {
            pq_receipt::recover(rpc, stack, u).unwrap_or(EarlierOutcome::NonceUsed)
        }
        Ok(_) => {
            if let Some(ended) = ended {
                return ended;
            }
            if let Some((reason, detail)) = dropped {
                return EarlierOutcome::Dropped { reason, detail };
            }
            match u.secs_left(chain_now_secs(rpc), now_secs) {
                0 => EarlierOutcome::Lapsed,
                secs_left => EarlierOutcome::Waiting { secs_left },
            }
        }
        // The nonce cannot be read now: an ended call is still ended (a prepare reads the nonce
        // itself and is bound to this one); any other cannot be checked.
        Err(_) => pq_receipt::recover(rpc, stack, u)
            .or(ended)
            .unwrap_or(EarlierOutcome::Unknown),
    }
}

/// [`earlier_outcome`] within one command's time for earlier calls ([`SETTLE_BUDGET`], counted
/// from `started`). Past it nobody is asked: a record answers the outcome it already holds, and
/// one without an outcome is a call Core cannot check right now.
fn outcome_in_budget<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    u: &Unresolved,
    now_secs: u64,
    started: Instant,
) -> EarlierOutcome {
    if started.elapsed() >= SETTLE_BUDGET {
        return u
            .settled
            .clone()
            .filter(|o| o.is_final())
            .unwrap_or(EarlierOutcome::Unknown);
    }
    earlier_outcome(rpc, bundler, stack, u, now_secs)
}

/// The member's sentence for an earlier call's outcome when it stops a new one.
fn earlier_sentence(u: &Unresolved, o: &EarlierOutcome) -> String {
    let what = u.what();
    match o {
        EarlierOutcome::Included {
            success: true,
            transaction_hash,
            block_number,
        } => format!(
            "Your earlier {what} did go through: it is in block {block_number} (transaction {transaction_hash}). Core had not been able to read the bundler's answer at the time. Nothing new was signed or sent. Check your balance, and send again only if you mean to send a second time."
        ),
        EarlierOutcome::Included {
            success: false,
            transaction_hash,
            block_number,
        } => format!(
            "Your earlier {what} reached block {block_number} (transaction {transaction_hash}) but the call reverted, so nothing it would have done happened. Nothing new was signed or sent just now. You can start again."
        ),
        EarlierOutcome::NonceUsed => format!(
            "An operation from your member account was included, but Core could not verify your earlier {what} (operation {}). Nothing new was signed or sent. Check your balance and activity, and send again only if you mean to send a second time.",
            u.user_op_hash
        ),
        EarlierOutcome::Waiting { secs_left } => format!(
            "Your earlier {what} (operation {}) was sent, but Core has not seen its outcome yet, and it can still be included. To keep it from going out twice, a new call waits until that one is in a block or can no longer be included (about {} min at most). Nothing new was signed or sent.",
            u.user_op_hash,
            secs_left.div_ceil(60).max(1)
        ),
        EarlierOutcome::Unknown => format!(
            "Your earlier {what} (operation {}) was sent, but Core has not seen its outcome, and right now it cannot check: the bundler and the network did not answer. To keep it from going out twice, a new call waits. Try again in a minute. Nothing new was signed or sent.",
            u.user_op_hash
        ),
        EarlierOutcome::Lapsed | EarlierOutcome::Dropped { .. } => String::new(),
    }
}

/// What an ended call's line says about the next send: the two share the account's operation
/// number, which is why "you can send again" holds even if Core's clock or the bundler was wrong
/// about the earlier one.
const REPLACES: &str =
    "a new send takes the place of that one, so at most one of the two can go through.";

/// The member's sentence for a final outcome the wallet shows once, with no new call involved.
/// `chain_now` is the network's time on this read: a lapse is called the end of the sponsor's
/// approval only when the network's time says so (SEND-FIX3).
fn settled_sentence(u: &Unresolved, o: &EarlierOutcome, chain_now: Option<u64>) -> String {
    let what = u.what();
    match o {
        EarlierOutcome::Included {
            success: true,
            transaction_hash,
            block_number,
        } => format!(
            "Your earlier {what} did go through: it is in block {block_number} (transaction {transaction_hash}). Check your balance, and send again only if you mean to send a second time."
        ),
        EarlierOutcome::Included {
            success: false,
            transaction_hash,
            block_number,
        } => format!(
            "Your earlier {what} reached block {block_number} (transaction {transaction_hash}) but the call reverted, so nothing it would have done happened. You can start again."
        ),
        EarlierOutcome::NonceUsed => format!(
            "An operation from your member account was included, but Core could not verify your earlier {what} (operation {}). Check your balance and activity, and send again only if you mean to send a second time.",
            u.user_op_hash
        ),
        EarlierOutcome::Lapsed if u.lapsed_by_network(chain_now) => format!(
            "Your earlier {what} (operation {}) did not reach a block, and the time the sponsor approved it for has ended. Nothing moved. You can send again: {REPLACES}",
            u.user_op_hash
        ),
        // The network's time says the approval still runs: the lapse is this device's bound.
        EarlierOutcome::Lapsed if chain_now.is_some() && u.valid_until_secs != 0 => format!(
            "Your earlier {what} (operation {}) has not reached a block within the hour a sponsor's approval lasts at most, by this device's clock; by the network's time its approval has not ended yet. Nothing has moved so far. You can send again: {REPLACES}",
            u.user_op_hash
        ),
        // The network's time cannot be read now, or the approval's end was never read.
        EarlierOutcome::Lapsed => format!(
            "Your earlier {what} (operation {}) did not reach a block in the time Core allows for it. Nothing has moved so far. You can send again: {REPLACES}",
            u.user_op_hash
        ),
        EarlierOutcome::Dropped { reason, .. } => format!(
            "Your earlier {what} (operation {}) was refused by the network, and the bundler dropped it: {reason}. Nothing moved. You can send again: {REPLACES}",
            u.user_op_hash
        ),
        EarlierOutcome::Waiting { .. } | EarlierOutcome::Unknown => String::new(),
    }
}

/// The wire word for a final outcome.
fn outcome_word(o: &EarlierOutcome) -> &'static str {
    match o {
        EarlierOutcome::Included { success: true, .. } => "included",
        EarlierOutcome::Included { success: false, .. } => "reverted",
        EarlierOutcome::NonceUsed => "nonce-used",
        EarlierOutcome::Lapsed => "lapsed",
        EarlierOutcome::Dropped { .. } => "dropped",
        EarlierOutcome::Waiting { .. } => "waiting",
        EarlierOutcome::Unknown => "unknown",
    }
}

/// Refuse a new call while an earlier one from `account` has no known outcome (LASTWORK F-11).
///
/// - still able to be included, or not checkable: refuse, keep the record;
/// - included, or its nonce used: forget the record and refuse **this one attempt** with the
///   outcome, so a retry made in the belief that the first failed does not send twice;
/// - lapsed or dropped: allow, and **keep the record**. The new call must carry the nonce the
///   ended one carried, so even a late inclusion of either leaves the other invalid. The record
///   stays until a call that replaces it has its own record ([`send_prepared`]), so a prepared
///   call that is never sent (cancelled, expired, refused) leaves the next one bound as well;
/// - a record file Core cannot read: set it aside and refuse this one attempt with the reason.
#[cfg(test)] // the tests drive the rule through this original entry point
pub fn settle_earlier<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &[u8; 20],
    store: &UnresolvedStore,
    now_secs: u64,
) -> Result<(), CallRefusal> {
    settle_earlier_bound(rpc, bundler, stack, account, store, now_secs).map(|_| ())
}

/// [`settle_earlier`], answering the ended (lapsed or dropped) calls of the account. The call
/// prepared next replaces them: it must carry the same nonce ([`nonce_still_free`]), so one of
/// them being included in the meantime is caught instead of sending a second time. Their records
/// are not forgotten here: every prepare gets them again until one replacing call is sent, or
/// until the network's time is past [`Unresolved::released_at_secs`] and a nonce read in this
/// prepare shows its nonce unused (SEND-FIX3, [`judged`]): then the record is forgotten and binds
/// nothing.
pub fn settle_earlier_bound<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &[u8; 20],
    store: &UnresolvedStore,
    now_secs: u64,
) -> Result<Vec<Replaced>, CallRefusal> {
    let earlier = match store.of(stack.chain_id, account) {
        Ok(v) => v,
        Err(e) => {
            // Refuse this one attempt and say why; the unreadable file is set aside so Core is
            // not stuck on it, and the nonce rule above still holds for whatever it listed.
            store.set_aside().map_err(|e| nothing_sent(&e))?;
            return Err(nothing_sent(&format!(
                "{e}, so it could not tell whether an earlier call is still on its way. The record was set aside. If you sent something in the last hour and did not see its outcome, check your balance and activity before sending again"
            ))
            .into());
        }
    };
    let started = Instant::now();
    // SEND-FIX3: the network's time, read once. A record past its window binds nothing.
    let chain_now = if earlier.is_empty() {
        None
    } else {
        chain_now_secs(rpc)
    };
    let mut replaced = Vec::new();
    for u in earlier {
        let u = with_network_end(store, u, chain_now, now_secs);
        // A record this prepare has no time left to ask after holds, as one Core cannot check.
        let Some(o) = judged(rpc, bundler, stack, &u, now_secs, started, chain_now) else {
            store.remove(&u.user_op_hash).ok();
            continue;
        };
        match o {
            EarlierOutcome::Lapsed | EarlierOutcome::Dropped { .. } => {
                // The record stays, with its outcome. One that cannot be rewritten is read again
                // by the next prepare.
                if u.settled.as_ref() != Some(&o) {
                    store.settle(&u.user_op_hash, &o).ok();
                }
                replaced.push(Replaced {
                    record: Unresolved {
                        settled: Some(o),
                        ..u
                    },
                });
            }
            EarlierOutcome::Included { .. } | EarlierOutcome::NonceUsed => {
                store
                    .remove(&u.user_op_hash)
                    .map_err(|e| nothing_sent(&e))?;
                return Err(earlier_sentence(&u, &o).into());
            }
            EarlierOutcome::Waiting { .. } | EarlierOutcome::Unknown => {
                return Err(earlier_sentence(&u, &o).into());
            }
        }
    }
    Ok(replaced)
}

/// SEND-FIX3 rounds 4 and 5: `u` with an approval end Core can judge by the network's time.
///
/// An end Core checked at prepare ([`Unresolved::end_checked`]) is never changed, nor one Core
/// already gave the record. Any other record (written before the check existed) is given its end
/// once, at the first read of the network's time: its own end when that is within the sponsor's
/// longest validity of that time, else that time plus the longest validity. The time used is the
/// network's, moved later toward this device's clock by at most [`UNCHECKED_DEVICE_LEAD_SECS`];
/// never earlier. Without the network's time `u` is returned as it is.
fn with_network_end(
    store: &UnresolvedStore,
    u: Unresolved,
    chain_now: Option<u64>,
    device_now: u64,
) -> Unresolved {
    if u.end_checked() || u.anchored_at_secs != 0 {
        return u;
    }
    let Some(t) = chain_now else {
        return u;
    };
    let at = t.max(device_now.min(t.saturating_add(UNCHECKED_DEVICE_LEAD_SECS)));
    let latest = at.saturating_add(MAX_SPONSOR_VALIDITY_SECS);
    let end = if u.valid_until_secs != 0
        && u.valid_until_secs <= latest.saturating_add(VALIDITY_SLACK_SECS)
    {
        u.valid_until_secs
    } else {
        latest
    };
    // A record that cannot be rewritten is given its end again at its next read.
    store.set_end(&u.user_op_hash, end, at).ok();
    Unresolved {
        valid_until_secs: end,
        anchored_at_secs: at,
        ..u
    }
}

/// What one fresh read of the account's nonce says about a record.
enum NonceRead {
    /// Read, and not past the record's nonce.
    Unused,
    /// Read, and past it: an operation with that nonce was included.
    Used,
    /// The read failed.
    Unread,
    /// The record's nonce or account cannot be parsed: it can never be checked (it ends by time).
    Unverifiable,
}

fn nonce_read<T: RpcTransport>(rpc: &RpcClient<T>, stack: &AaStack, u: &Unresolved) -> NonceRead {
    let sent = super::aa_userop::parse_word(&serde_json::Value::from(u.nonce.as_str()), "nonce");
    let account =
        super::aa_userop::parse_address(&serde_json::Value::from(u.account.as_str()), "account");
    let (Ok(sent), Ok(account)) = (sent, account) else {
        return NonceRead::Unverifiable;
    };
    match entry_point_nonce(rpc, stack, &account) {
        // Big-endian words of one nonce key compare as numbers.
        Ok(now) if now > sent => NonceRead::Used,
        Ok(_) => NonceRead::Unused,
        Err(_) => NonceRead::Unread,
    }
}

/// The outcome of `u` for one account read or prepare, or `None` when the record is to be let go
/// (SEND-FIX3 round 4).
///
/// A record is let go only when its window is over by the network's time
/// ([`Unresolved::released`]) **and** a nonce read in this same command shows its nonce unused:
/// then neither it nor a call on its nonce can still be included before a new call. A used nonce
/// is an inclusion, told once ([`EarlierOutcome::NonceUsed`]). A nonce that cannot be read now,
/// or no time left in this command, keeps the record: Core cannot check it
/// ([`EarlierOutcome::Unknown`]). A record whose outcome is already a known inclusion answers that.
fn judged<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    u: &Unresolved,
    now_secs: u64,
    started: Instant,
    chain_now: Option<u64>,
) -> Option<EarlierOutcome> {
    if let Some(done) = u
        .settled
        .as_ref()
        .filter(|o| o.is_final() && !o.still_binds())
    {
        // An older build may have recorded only a used nonce. It is not an operation
        // receipt, so let a subsequent wallet read upgrade it to an exact result.
        if *done == EarlierOutcome::NonceUsed && started.elapsed() < SETTLE_BUDGET {
            return Some(pq_receipt::recover(rpc, stack, u).unwrap_or(EarlierOutcome::NonceUsed));
        }
        return Some(done.clone());
    }
    if !u.released(chain_now) {
        return Some(outcome_in_budget(rpc, bundler, stack, u, now_secs, started));
    }
    if started.elapsed() >= SETTLE_BUDGET {
        return Some(EarlierOutcome::Unknown);
    }
    match nonce_read(rpc, stack, u) {
        NonceRead::Unused | NonceRead::Unverifiable => None,
        NonceRead::Used => {
            Some(pq_receipt::recover(rpc, stack, u).unwrap_or(EarlierOutcome::NonceUsed))
        }
        NonceRead::Unread => Some(EarlierOutcome::Unknown),
    }
}

/// SEND-FIX3 rounds 4 and 5: the sponsor's approval of a new call must end by the network's
/// time, within the sponsor's longest validity from now. One with no end Core can read, one that
/// ends later, or one Core cannot judge because the network's time cannot be read, is refused
/// before anything is signed. So every record's end is checked against the network's time, never
/// this device's clock. `device_now` only says which side is out of range: an end within the
/// hour by this device's clock but not by the network's time means the network's time Core reads
/// is behind, not that the sponsor's approval is too long.
pub fn sponsor_end_refusal(
    op: &UserOp,
    network_now: Option<u64>,
    device_now: u64,
) -> Result<(), CallRefusal> {
    let Some(network_now) = network_now else {
        return Err(CallRefusal {
            message: "Core could not read the network's time just now, so it cannot check how long the sponsor's approval of this call lasts. Try again in a moment. Nothing was signed or sent.".into(),
            detail: None,
        });
    };
    let end = sponsor_valid_until(op);
    let latest = network_now
        .saturating_add(MAX_SPONSOR_VALIDITY_SECS)
        .saturating_add(VALIDITY_SLACK_SECS);
    if end == 0 {
        return Err(CallRefusal {
            message: "The sponsor's approval of this call has no end Core can check, so Core does not use it. Nothing was signed or sent.".into(),
            detail: Some("sponsor: validUntil 0".into()),
        });
    }
    if end <= latest {
        return Ok(());
    }
    let by_device = device_now
        .saturating_add(MAX_SPONSOR_VALIDITY_SECS)
        .saturating_add(VALIDITY_SLACK_SECS);
    if end <= by_device {
        return Err(CallRefusal {
            message: "The network's time Core reads (its latest block) is behind this device's clock, so Core cannot check that the sponsor's approval of this call ends within the hour it allows. Try again once the network's latest block catches up. Nothing was signed or sent.".into(),
            detail: Some(format!(
                "network time {network_now} behind this device {device_now}; sponsor validUntil {end}"
            )),
        });
    }
    Err(CallRefusal {
        message: "The sponsor's approval of this call does not end within the hour Core allows, by the network's time or this device's clock, so Core does not use it. Nothing was signed or sent.".into(),
        detail: Some(format!(
            "sponsor: validUntil {end}, network time {network_now}, this device {device_now}"
        )),
    })
}

/// A lapsed or dropped call a new one replaces: Core's record of it, with its outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub record: Unresolved,
}

/// The new call's `nonce` must be the nonce of every call it replaces (SEND-FIX2 S3). Equal is
/// the rule the hold relies on: the two share a nonce, so at most one lands.
///
/// - past it: an operation with that nonce was included between Core's check and this prepare,
///   with that nonce. Refuse this one attempt and say so, as [`settle_earlier`]
///   does for a used nonce;
/// - below it: the network answered an older state of the account than the one the earlier call
///   was made on. A call on that nonce would not share the earlier one's, so it is refused too,
///   but only while the earlier record binds: past its window by the network's time it is not
///   in `replaced` any longer (SEND-FIX3), so this never refuses for good.
pub fn nonce_still_free(nonce: &[u8; 32], replaced: &[Replaced]) -> Result<(), CallRefusal> {
    for r in replaced {
        let r = &r.record;
        let Ok(earlier) =
            super::aa_userop::parse_word(&serde_json::Value::from(r.nonce.as_str()), "nonce")
        else {
            continue;
        };
        // Big-endian words of one nonce key compare as numbers.
        match nonce.cmp(&earlier) {
            std::cmp::Ordering::Equal => {}
            std::cmp::Ordering::Greater => {
                return Err(format!(
                    "An operation from your member account was included while Core was preparing this call. Core could not verify the result of your earlier {} (operation {}). Nothing new was signed or sent. Check your balance and activity, and send again only if you mean to send a second time.",
                    r.what(), r.user_op_hash
                )
                .into());
            }
            std::cmp::Ordering::Less => {
                return Err(format!(
                    "The network answered an older state of your member account than the one your earlier {} (operation {}) was made on. A new call on that state would not take that one's place, so Core does not send one while that one could still be included. If the network was only behind, this passes once it catches up; otherwise new calls go again a day after that call's sponsor approval ended by the network's time. Nothing new was signed or sent.",
                    r.what(), r.user_op_hash
                )
                .into());
            }
        }
    }
    Ok(())
}

/// [`prepare_call`] for a call that replaces the lapsed ones in `replaced`
/// ([`settle_earlier_bound`]): the prepared op is handed out only when its nonce is still theirs
/// and its sponsor approval ends within the sponsor's longest validity by the network's time
/// ([`sponsor_end_refusal`]).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn prepare_replacing<T: RpcTransport, P: JsonRpcPost>(
    replaced: &[Replaced],
    rpc: &RpcClient<T>,
    sponsor: &AaClient<P>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &MemberAccount,
    public_key: &[u8; PUBLIC_KEY_LEN],
    req: &CallRequest,
) -> Result<PreparedOp, CallRefusal> {
    prepare_replacing_checked(
        replaced,
        rpc,
        sponsor,
        bundler,
        stack,
        account,
        public_key,
        req,
        now_secs(),
    )
    .map(|(prepared, _)| prepared)
}

/// [`prepare_replacing`], also answering the network's time the approval end was checked
/// against (kept in the call's record). `device_now_secs` is this device's clock.
#[cfg(test)] // GUARDIANS-064: production goes through the `_to` form with a CallTarget
#[allow(clippy::too_many_arguments)]
pub fn prepare_replacing_checked<T: RpcTransport, P: JsonRpcPost>(
    replaced: &[Replaced],
    rpc: &RpcClient<T>,
    sponsor: &AaClient<P>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &MemberAccount,
    public_key: &[u8; PUBLIC_KEY_LEN],
    req: &CallRequest,
    device_now_secs: u64,
) -> Result<(PreparedOp, u64), CallRefusal> {
    prepare_replacing_checked_to(
        CallTarget::Member,
        replaced,
        rpc,
        sponsor,
        bundler,
        stack,
        account,
        public_key,
        req,
        device_now_secs,
    )
}

/// [`prepare_replacing_checked`] for `target`.
#[allow(clippy::too_many_arguments)]
pub fn prepare_replacing_checked_to<T: RpcTransport, P: JsonRpcPost>(
    target: CallTarget,
    replaced: &[Replaced],
    rpc: &RpcClient<T>,
    sponsor: &AaClient<P>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &MemberAccount,
    public_key: &[u8; PUBLIC_KEY_LEN],
    req: &CallRequest,
    device_now_secs: u64,
) -> Result<(PreparedOp, u64), CallRefusal> {
    let prepared = prepare_call_to(
        target, rpc, sponsor, bundler, stack, account, public_key, req,
    )?;
    nonce_still_free(&prepared.op.nonce, replaced)?;
    let network_now = chain_now_secs(rpc);
    sponsor_end_refusal(&prepared.op, network_now, device_now_secs)?;
    Ok((prepared, network_now.unwrap_or(0)))
}

// ------------------------------------------------------------------------------ the account's hold

/// What one account read says about earlier calls ([`account_hold`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccountHold {
    /// The call that holds new ones, if any.
    pub unresolved: Option<PqUnresolvedView>,
    /// Calls with a final outcome the member has not acted on since.
    pub settled: Vec<PqSettledView>,
}

/// Settle the earlier calls of `account` as far as they can be read, without preparing anything
/// (SEND-FIX2 S1): the wallet asks this on load, on its timer and on "Check again", so a call
/// that can no longer be included stops holding new ones with no other surface involved.
///
/// - a final outcome (included, nonce used, lapsed, dropped) is written into the record, listed
///   under `settled` and holds nothing. The record itself stays for [`settle_earlier`]: the next
///   prepared call is checked against its nonce, and an included one stops that attempt once.
///   An ended call whose nonce has since been used is listed as that, never as ended. An ended
///   call is listed for a day past its end; after that its record only binds the next call;
/// - a record past its window by the network's time ([`Unresolved::released`]) whose nonce this
///   read finds unused is forgotten and neither listed nor held (SEND-FIX3); a used nonce is
///   listed as an inclusion, and a nonce this read cannot read keeps the record as a hold Core
///   cannot check;
/// - the first call that may still be included, or that Core cannot check right now, is the
///   hold, with the seconds until it ends at the latest;
/// - a record file Core cannot read lists nothing here (a prepare refuses on it).
pub fn account_hold<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &[u8; 20],
    store: &UnresolvedStore,
    now_secs: u64,
) -> AccountHold {
    // Housekeeping; a failure leaves the records as they are.
    store.prune(now_secs).ok();
    let Ok(earlier) = store.of(stack.chain_id, account) else {
        return AccountHold::default();
    };
    let started = Instant::now();
    // SEND-FIX3: the network's time, read once. A record past its window binds nothing and is
    // forgotten here as in a prepare.
    let chain_now = if earlier.is_empty() {
        None
    } else {
        chain_now_secs(rpc)
    };
    let mut out = AccountHold::default();
    for u in earlier {
        let u = with_network_end(store, u, chain_now, now_secs);
        let Some(o) = judged(rpc, bundler, stack, &u, now_secs, started, chain_now) else {
            store.remove(&u.user_op_hash).ok();
            continue;
        };
        if o.is_final() {
            if u.settled.as_ref() != Some(&o) {
                // A record that cannot be rewritten is read again next time.
                store.settle(&u.user_op_hash, &o).ok();
            }
            let told_until = u.sent_at_secs.saturating_add(
                MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS + SETTLED_KEEP_SECS,
            );
            if o.still_binds() && now_secs >= told_until {
                continue;
            }
            out.settled.push(PqSettledView {
                user_op_hash: u.user_op_hash.clone(),
                to: u.to.clone(),
                value_wei: u.value_wei.clone(),
                transfer: u.transfer,
                outcome: outcome_word(&o).to_string(),
                sent_at_secs: u.sent_at_secs,
                transaction_hash: match &o {
                    EarlierOutcome::Included {
                        transaction_hash, ..
                    } => Some(transaction_hash.clone()),
                    _ => None,
                },
                message: settled_sentence(&u, &o, chain_now),
                detail: match &o {
                    EarlierOutcome::Dropped { detail, .. } => Some(detail.clone()),
                    _ => None,
                },
            });
            continue;
        }
        let (ends_in_secs, checked) = match o {
            EarlierOutcome::Waiting { secs_left } => (secs_left, true),
            // Not checked: the bound on this device's clock still says when it ends at the latest.
            _ => (u.secs_left(None, now_secs), false),
        };
        out.unresolved = Some(PqUnresolvedView {
            ends_in_secs,
            checked,
            ..PqUnresolvedView::from(&u)
        });
        break;
    }
    out
}

// ------------------------------------------------------------------------------ the review

/// Who asked for a call when it is the member, in the app.
pub const MEMBER_ORIGIN: &str = "local-user";
/// Who asked when the built-in agent proposed the call in a chat.
pub const HERMES_ORIGIN: &str = "agent:hermes";
/// Shown when the caller names anyone else: Core does not vouch for the name, and it never reads
/// as the member.
pub const UNKNOWN_ORIGIN: &str = "unknown requester";

/// The origin the review and the ceremony show, from a closed list. The webview says who
/// proposed the call (the member's own button, or the built-in agent's tool); any other text,
/// however close, is [`UNKNOWN_ORIGIN`].
pub fn call_origin(named: Option<&str>) -> &'static str {
    match named {
        None | Some(MEMBER_ORIGIN) => MEMBER_ORIGIN,
        Some(HERMES_ORIGIN) => HERMES_ORIGIN,
        Some(_) => UNKNOWN_ORIGIN,
    }
}

/// What the member reads before approving a member-account call: the inner
/// `execute(to, value, data)` as the transaction ceremony's own decoder reads it
/// (`txdecode::decode_transaction`, the reviewed list of calls Core understands), never a
/// summary of bytes it does not understand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallReview {
    /// The decoded action (function and arguments where the decoder knows them), or
    /// [`crate::ceremony::UNRECOGNIZED_ACTION`].
    pub action: String,
    /// The contract or account the call goes to.
    pub destination: String,
    /// The value sent with the call, decimal wei.
    pub value_wei: String,
    /// The call's 4-byte selector, when it has one.
    pub selector: Option<String>,
    /// The whole calldata (`0x` for a plain send), shown as it is when it cannot be decoded.
    pub data: String,
    /// The call cannot be decoded: approving needs the explicit raw acknowledgement.
    pub requires_raw_ack: bool,
    /// Who asked ([`call_origin`]).
    pub origin: String,
}

/// The review of `req`, asked for by `origin`. A call the decoder does not understand (an
/// unknown selector, a malformed one) is [`crate::ceremony::UNRECOGNIZED_ACTION`] and needs the
/// raw acknowledgement, the rule the transaction ceremony applies to the same bytes.
pub fn review_of(req: &CallRequest, origin: &str) -> CallReview {
    let destination = hex0x(&req.to);
    let data = hex0x(&req.data);
    let tx = serde_json::json!({
        "to": destination,
        "value": format!("0x{:x}", req.value),
        "data": data,
    });
    let action = crate::txdecode::decode_transaction(&tx.to_string())
        .map(|(_, display)| display.action)
        .unwrap_or_else(|| crate::ceremony::UNRECOGNIZED_ACTION.to_string());
    CallReview {
        requires_raw_ack: action == crate::ceremony::UNRECOGNIZED_ACTION,
        action,
        destination,
        value_wei: req.value.to_string(),
        selector: (req.data.len() >= 4).then(|| hex0x(&req.data[..4])),
        data,
        origin: origin.to_string(),
    }
}

// ------------------------------------------------------------------------------ pending calls

pub struct PendingCall {
    op: UserOp,
    hash: [u8; 32],
    account: MemberAccount,
    stack: AaStack,
    created: Instant,
    /// The call as the member approved it (for the unresolved record): recipient, decimal wei,
    /// and whether it is a plain transfer.
    to: String,
    value_wei: String,
    transfer: bool,
    /// The ended calls this one replaces ([`settle_earlier_bound`]): their records are forgotten
    /// when this call's own record is written, and put back if the bundler refuses it.
    replaced: Vec<Unresolved>,
    /// The network's time this call's approval end was checked against at prepare
    /// ([`prepare_replacing_checked`]).
    checked_at_secs: u64,
    /// The call could not be decoded for the member ([`review_of`]): it is sent only with the
    /// explicit raw acknowledgement ([`take_acknowledged`]).
    requires_raw_ack: bool,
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

/// [`take`], with the raw acknowledgement rule: a call that could not be decoded for the member
/// is handed out only with `raw_ack`. Without it the prepared call is dropped, so it cannot be
/// sent later either.
fn take_acknowledged(id: &str, raw_ack: bool) -> Result<PendingCall, String> {
    let c = take(id)?;
    if c.requires_raw_ack && !raw_ack {
        return Err("this call could not be decoded, and it was not acknowledged as raw data; nothing was sent. Start again.".into());
    }
    Ok(c)
}

/// The record of a call Core sent without reading an answer.
fn unresolved_of(c: &PendingCall, now_secs: u64) -> Unresolved {
    Unresolved {
        chain_id: c.stack.chain_id,
        account: hex0x(&c.account.address),
        user_op_hash: hex0x(&c.hash),
        nonce: hex0x(&c.op.nonce),
        to: c.to.clone(),
        value_wei: c.value_wei.clone(),
        transfer: c.transfer,
        sent_at_secs: now_secs,
        valid_until_secs: sponsor_valid_until(&c.op),
        phase: SendPhase::NoAnswer,
        settled: None,
        checked_at_secs: c.checked_at_secs,
        anchored_at_secs: 0,
    }
}

/// Send the fully signed `op` of the prepared call `c` and say what is known afterwards.
///
/// **The record is written first (SEND-FIX2 S2).** Before the operation leaves the device Core
/// writes its record as [`SendPhase::Sending`]. If that write fails nothing is sent. The same
/// write forgets the ended calls this one replaces (`c.replaced`): the new record carries their
/// nonce from here on, so the binding passes to it without a gap. So whatever
/// happens next (the app exits, the answer is lost, the webview stops waiting) the record is
/// there, and the next account read or prepare asks the bundler for that hash before any new
/// call goes out. Then, by the bundler's answer:
///
/// - accepted under the approved hash: sent, `confirmed`; the record becomes
///   [`SendPhase::Accepted`] and stays until the call has an outcome;
/// - refused (a JSON-RPC error that is a refusal): an error, nothing is on chain, the record is
///   removed and the ended calls it had replaced are put back, so the next call is bound to
///   their nonce as this one was;
/// - no readable answer ([`AaError::outcome_unknown_on_send`]), or an acceptance under another
///   hash: the call may be on its way. The record becomes [`SendPhase::NoAnswer`] and the call is
///   reported as sent but not `confirmed`, so the caller follows the hash instead of closing it
///   as failed.
pub fn send_prepared<P: JsonRpcPost>(
    bundler: &AaClient<P>,
    c: &PendingCall,
    op: &UserOp,
    store: &UnresolvedStore,
    now_secs: u64,
) -> Result<PqCallSent, CallRefusal> {
    let hash = hex0x(&c.hash);
    let record = Unresolved {
        phase: SendPhase::Sending,
        ..unresolved_of(c, now_secs)
    };
    let replaced: Vec<String> = c.replaced.iter().map(|r| r.user_op_hash.clone()).collect();
    store
        .swap(vec![record.clone()], &replaced)
        .map_err(|e| CallRefusal {
            message: format!(
                "{e}. Without that record a lost answer could lead to the same call going out twice, so the call was not sent. Nothing is on chain."
            ),
            detail: None,
        })?;
    // From here the record exists. A later write that fails leaves it as `Sending`, which holds
    // new calls just the same.
    let keep = |why: String, detail: Option<String>| -> PqCallSent {
        store
            .finish_send(&record, Some(SendPhase::NoAnswer), &[])
            .ok();
        PqCallSent {
            user_op_hash: hash.clone(),
            confirmed: false,
            note: Some(why),
            detail,
        }
    };
    match bundler.send_for(op, &c.stack, creation_proof(op, &c.account)) {
        Ok(accepted) if accepted == c.hash => {
            store.finish_send(&record, Some(SendPhase::Accepted), &[]).ok();
            Ok(PqCallSent {
                user_op_hash: hash.clone(),
                confirmed: true,
                note: None,
                detail: None,
            })
        }
        Ok(accepted) => Ok(keep(
            format!(
                "The call was signed and sent, but the bundler answered with another operation id than the one you approved ({hash}). Core is checking whether it reached a block. Do not send it again until Core shows the outcome."
            ),
            Some(format!("bundler: accepted as {}", hex0x(&accepted))),
        )),
        Err(e) if e.outcome_unknown_on_send() => Ok(keep(
            format!(
                "The call was signed and sent, but Core could not read the bundler's answer ({}). It may have been accepted. Core is checking operation {hash} and will show the outcome. Do not send it again until then.",
                lower_first(&e.plain())
            ),
            Some(e.detail()),
        )),
        Err(e) => {
            // A record that cannot be removed holds new calls until the approval's end; the
            // wallet shows that hold and when it ends.
            let cleared = match store.finish_send(&record, None, &c.replaced) {
                Ok(true) => true,
                Err(_) => false,
                Ok(false) => return Ok(keep(
                    format!("An earlier wallet check updated operation {hash} before the bundler replied. Check Activity before sending again."),
                    Some(e.detail()),
                )),
            };
            Err(CallRefusal {
                message: format!(
                    "The call was signed but not accepted: {}. Nothing is on chain; {}",
                    e.plain(),
                    if cleared {
                        "you can start again."
                    } else {
                        "Core could not clear its note of this attempt, so a new call waits until the wallet shows that the note has ended."
                    }
                ),
                detail: Some(e.detail()),
            })
        }
    }
}

/// `text` with its first letter in lower case unless it starts with a name (for use mid-sentence).
fn lower_first(text: &str) -> String {
    if text.starts_with("Citrate") {
        return text.to_string();
    }
    let mut c = text.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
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
    /// A call from this account that was sent with no known outcome, when there is one: new
    /// calls wait for it (LASTWORK F-11). Data source: Core's `pq_call/unresolved.json`.
    pub unresolved: Option<PqUnresolvedView>,
    /// Earlier calls whose final outcome this read (or an earlier one) found: each holds nothing
    /// any longer, and the wallet shows its sentence once. Data source: the same record, settled
    /// against the bundler's receipt, the EntryPoint nonce and the latest block's time.
    pub settled: Vec<PqSettledView>,
}

/// An earlier call's final outcome as the wallet shows it once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqSettledView {
    pub user_op_hash: String,
    pub to: String,
    pub value_wei: String,
    pub transfer: bool,
    /// `included`, `reverted`, `nonce-used`, `lapsed` or `dropped`.
    pub outcome: String,
    /// Original submission time, also used when rebuilding Activity after restart.
    pub sent_at_secs: u64,
    /// The outer transaction exists only for a confirmed inclusion or revert.
    pub transaction_hash: Option<String>,
    /// The member's sentence.
    pub message: String,
    /// The bundler's own text for a dropped call, for a details field.
    pub detail: Option<String>,
}

/// An unresolved call as the wallet shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqUnresolvedView {
    pub user_op_hash: String,
    pub to: String,
    pub value_wei: String,
    pub transfer: bool,
    pub sent_at_secs: u64,
    /// The bundler accepted it and it is waiting for a block. False: Core read no answer (or the
    /// send was cut off), so it may or may not be on its way.
    pub accepted: bool,
    /// Seconds until it can no longer be included, at the latest: the hold ends by then.
    pub ends_in_secs: u64,
    /// False when the bundler and the network did not answer on this read (`ends_in_secs` is
    /// then the bound on this device's clock alone).
    pub checked: bool,
}

impl From<&Unresolved> for PqUnresolvedView {
    fn from(u: &Unresolved) -> Self {
        PqUnresolvedView {
            user_op_hash: u.user_op_hash.clone(),
            to: u.to.clone(),
            value_wei: u.value_wei.clone(),
            transfer: u.transfer,
            sent_at_secs: u.sent_at_secs,
            accepted: u.phase == SendPhase::Accepted,
            ends_in_secs: MAX_SPONSOR_VALIDITY_SECS + VALIDITY_SLACK_SECS,
            checked: false,
        }
    }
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
    /// The decoded call, or the raw one with `requiresRawAck` ([`review_of`]).
    pub review: CallReview,
}

/// A sent call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqCallSent {
    pub user_op_hash: String,
    /// True when the bundler answered that it accepted this operation. False when Core sent it
    /// but could not read an answer: it may or may not be on its way (follow `userOpHash`).
    pub confirmed: bool,
    /// The member's sentence when `confirmed` is false.
    pub note: Option<String>,
    /// The service's own code or text for a details field, when there is one.
    pub detail: Option<String>,
}

// ------------------------------------------------------------------------------ helpers

/// The active network profile's AA stack and the profile (its checked RPC).
pub(super) fn stack_profile(
) -> Result<(AaStack, &'static crate::network_profile::NetworkProfile), String> {
    let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
    let stack = AaStack::from_profile(profile.pq_accounts.as_ref(), profile.chain_id)?;
    Ok((stack, profile))
}

/// Core's record of unresolved calls in the app-data folder.
fn unresolved_store(app: &tauri::AppHandle) -> Result<UnresolvedStore, String> {
    use tauri::Manager;
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(UnresolvedStore::in_dir(&dir))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// [`crate::blocking::off_main`] for a body that refuses with a [`CallRefusal`].
pub(super) async fn off_main_refusal<T, F>(f: F) -> Result<T, CallRefusal>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CallRefusal> + Send + 'static,
{
    crate::blocking::off_main(move || Ok(f()))
        .await
        .map_err(CallRefusal::from)?
}

pub(super) fn ceremony_state(
    app: &tauri::AppHandle,
) -> Result<tauri::State<'_, crate::ceremony::CeremonyState>, String> {
    tauri::Manager::try_state::<crate::ceremony::CeremonyState>(app)
        .ok_or_else(|| "internal: managed state unavailable".to_string())
}

/// SEND-FIX B1: the refusal when this device has no member account key (also what the wallet
/// form says before it asks Core).
pub const NO_MEMBER_ACCOUNT: &str = "This device has no member account yet, and on this network SALT is sent from a member account. Mint your membership first (Wallet, Identity): the mint creates your member account. Nothing was signed or sent.";

/// Build, sponsor and hold one call from the member's account under a new `personal_sign`
/// ceremony (signs nothing): the shared tail of [`pq_call_prepare`] and of the guardian setup
/// (`pq_guardians`, [`CallTarget::AccountSetup`]). Earlier unresolved calls bind its nonce.
pub(super) fn prepare_held(
    app: &tauri::AppHandle,
    target: CallTarget,
    req: CallRequest,
    review: CallReview,
    stack: AaStack,
    profile: &crate::network_profile::NetworkProfile,
    ceremony: &crate::ceremony::CeremonyState,
) -> Result<PqCallReady, CallRefusal> {
    let app = app.clone();
    let rpc = super::membership_stark::chain_rpc(profile)?;
    let wallet = wallet_address(&app)?;
    let key = with_keys(&app, |s| s.open())?.ok_or_else(|| NO_MEMBER_ACCOUNT.to_string())?;
    let account = member_account(&stack, key.public_key_hash(), wallet)?;
    let public_key = *key.public_key();
    drop(key);

    let sponsor = AaClient::sponsor(UreqPost, &stack);
    let bundler = AaClient::bundler(UreqPost, &stack);
    // LASTWORK F-11: no new call while an earlier one may still be included. The ended
    // ones this call replaces bind its nonce (SEND-FIX2 S3), and their records stay until
    // this call is sent.
    let replaced = settle_earlier_bound(
        &rpc,
        &bundler,
        &stack,
        &account.address,
        &unresolved_store(&app)?,
        now_secs(),
    )?;
    let (prepared, checked_at_secs) = prepare_replacing_checked_to(
        target,
        &replaced,
        &rpc,
        &sponsor,
        &bundler,
        &stack,
        &account,
        &public_key,
        &req,
        now_secs(),
    )
    // L0-WP29 (D4): a sponsor kyc_refused is told as the member's own standing.
    .map_err(|r| super::membership_standing::call_refusal(&app, &account.address, r))?;

    let view = ceremony.0.request(crate::ceremony::SignatureIntent {
        origin: review.origin.clone(),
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
        review: review.clone(),
    };
    hold(
        view.id,
        PendingCall {
            op: prepared.op,
            hash: prepared.hash,
            account,
            stack,
            created: Instant::now(),
            to: hex0x(&req.to),
            value_wei: req.value.to_string(),
            transfer: req.is_transfer(),
            replaced: replaced.into_iter().map(|r| r.record).collect(),
            checked_at_secs,
            requires_raw_ack: review.requires_raw_ack,
        },
    )?;
    Ok(ready)
}

// ------------------------------------------------------------------------------ commands

/// **pq_call_account**: whether the active network sends through the member's PQAccount, and
/// that account's address, deployment and balance.
/// Data source: the active profile's `pqAccounts` section and checked chain RPC (`eth_getCode`,
/// `eth_getBalance`), the sealed member key's public key hash and the unlocked wallet's address;
/// `unresolved` and `settled` are Core's own record (`pq_call/unresolved.json` in the app-data
/// folder), settled on this read against the bundler's `eth_getUserOperationReceipt`,
/// `EntryPoint.getNonce` and the latest block's timestamp (`eth_getBlockByNumber`).
/// Missing receipts can be recovered from canonical EntryPoint events (see `pq_receipt`).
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
                    unresolved: None,
                    settled: Vec::new(),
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
                unresolved: None,
                settled: Vec::new(),
            });
        };
        let account = member_account(&stack, key.public_key_hash(), wallet)?;
        drop(key);
        let rpc = super::membership_stark::chain_rpc(profile)?;
        // SEND-FIX2 S6: a failed read is a plain sentence; the chain client's text stays out of it.
        let deployed = is_deployed(&rpc, &stack, &account.address)
            .map_err(|e| account_read_refusal(e).message)?;
        let balance = rpc
            .get_balance(&hex0x(&account.address))
            .map_err(|e| chain_read_refusal("your member account's balance", e).message)?;
        // SEND-FIX2 S1: earlier calls are settled here, on every account read, so a hold ends
        // without a new call being prepared. A record Core cannot read is not shown here;
        // pq_call_prepare refuses on it.
        let hold = match unresolved_store(&app) {
            Ok(store) => account_hold(
                &rpc,
                &AaClient::bundler(UreqPost, &stack),
                &stack,
                &account.address,
                &store,
                now_secs(),
            ),
            Err(_) => AccountHold::default(),
        };
        let AccountHold {
            unresolved,
            settled,
        } = hold;
        Ok(PqCallAccount {
            available: true,
            reason: None,
            address: Some(hex0x(&account.address)),
            deployed,
            balance_wei: Some(balance.to_string()),
            wallet: Some(hex0x(&wallet)),
            unresolved,
            settled,
        })
    })
    .await
}

/// **pq_call_prepare**: check one call (`to`, `value_wei` decimal, `data` hex; empty data = a
/// plain transfer) against the chain, build the sponsored UserOp from the member's PQAccount and
/// open its `personal_sign` ceremony. Signs and sends nothing. The answer carries the call's
/// review ([`review_of`]: decoded, or raw with the acknowledgement rule) and `origin` names who
/// asked ([`call_origin`], a closed list).
/// Data source: the active profile's `pqAccounts` and checked chain RPC (`eth_getCode` of the
/// recipient and the account, `eth_getBalance`, `EntryPoint.getNonce`, `eth_gasPrice`), the FL
/// payouts policy held by the ceremony state, the sponsor (`pm_getPaymasterStubData`,
/// `pm_getPaymasterData`) and the bundler (`eth_supportedEntryPoints`,
/// `eth_estimateUserOperationGas`), the sealed member key and the unlocked wallet's address, and
/// Core's record of unresolved calls (with `eth_getUserOperationReceipt`, `EntryPoint.getNonce`
/// and the latest block's timestamp for each).
#[tauri::command]
pub async fn pq_call_prepare(
    app: tauri::AppHandle,
    to: String,
    value_wei: String,
    data: String,
    origin: Option<String>,
) -> Result<PqCallReady, CallRefusal> {
    off_main_refusal(move || -> Result<PqCallReady, CallRefusal> {
        let req = parse_request(&to, &value_wei, &data)?;
        let review = review_of(&req, call_origin(origin.as_deref()));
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
        prepare_held(
            &app,
            CallTarget::Member,
            req,
            review,
            stack,
            profile,
            &ceremony,
        )
    })
    .await
}

/// **pq_call_submit**: finish the hybrid signature for the prepared call under `ceremony_id` with
/// the wallet signature that ceremony's approval returned (`sig_hex`, 65 bytes), and send it to
/// the bundler. The ML-DSA key signs only if `sig_hex` is the account co-signer's signature over
/// the prepared op's hash.
/// A send with no readable answer is reported as sent but not `confirmed` and recorded as
/// unresolved (see the module notes); only a refusal the bundler answered is an error.
/// A call that could not be decoded for the member (`PqCallReady.review.requiresRawAck`) is sent
/// only with `raw_ack: true`; without it the prepared call is dropped and nothing is sent.
/// Data source: the prepared call held in memory under `ceremony_id`, the sealed member key, and
/// the bundler's `eth_sendUserOperation` answer; writes Core's `pq_call/unresolved.json`.
#[tauri::command]
pub async fn pq_call_submit(
    app: tauri::AppHandle,
    ceremony_id: String,
    sig_hex: String,
    raw_ack: Option<bool>,
) -> Result<PqCallSent, CallRefusal> {
    off_main_refusal(move || -> Result<PqCallSent, CallRefusal> {
        // The member key signs and the call is sent only past this: an undecodable call needs
        // the explicit raw acknowledgement, bound to this ceremony id.
        let c = take_acknowledged(&ceremony_id, raw_ack == Some(true))?;
        let wallet_sig = hex::decode(sig_hex.trim_start_matches("0x"))
            .map_err(|_| "the wallet signature is not hex; nothing was sent".to_string())?;
        let key = with_keys(&app, |s| s.open())?.ok_or_else(|| {
            "this device's member account key is gone; nothing was sent".to_string()
        })?;
        let mut op = c.op.clone();
        op.signature = complete_signature(&key, &c.account, &c.hash, &wallet_sig)?;
        drop(key);
        op.check().map_err(|e| format!("{e}; nothing was sent"))?;
        let store = unresolved_store(&app)?;
        let bundler = AaClient::bundler(UreqPost, &c.stack);
        send_prepared(&bundler, &c, &op, &store, now_secs())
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

/// **pq_call_status**: the sent call's receipt from the bundler, or `Pending`. A receipt also
/// settles Core's unresolved record of that call, if it has one: the wallet has now shown the
/// member its outcome. The bundler's word that it dropped the call is answered only after the
/// account's nonce was read ([`status_and_settle`]).
/// Data source: the bundler's `eth_getUserOperationReceipt` at the active profile's `bundlerUrl`
/// and the journaled account's `EntryPoint.getNonce`, `eth_getLogs`, `eth_getTransactionReceipt`
/// and `eth_getBlockByNumber` for missing or refused receipt reads
/// over the active profile's checked chain RPC; updates Core's `pq_call/unresolved.json`.
#[tauri::command]
pub async fn pq_call_status(
    app: tauri::AppHandle,
    user_op_hash: String,
) -> Result<PqCallStatus, String> {
    crate::blocking::off_main(move || {
        let (stack, profile) = stack_profile()?;
        let store = unresolved_store(&app)?;
        let rpc = super::membership_stark::chain_rpc(profile)?;
        status_and_settle(
            &rpc,
            &AaClient::bundler(UreqPost, &stack),
            &stack,
            &store,
            &user_op_hash,
        )
    })
    .await
}

/// [`op_status`], binding supplied receipt fields to the journal and forgetting the unresolved record of `user_op_hash` once it has a receipt.
///
/// **"Dropped" is the bundler's word, and it is not repeated without a nonce read** (the rule of
/// [`earlier_outcome`]). When the bundler says it dropped the operation, Core reads the nonce of
/// the account in its record of that operation:
///
/// - still unused: the status is refused and dropped, and that outcome is written into the
///   record (the record stays: the next call is bound to its nonce, [`settle_earlier`]);
/// - moved past it: an operation with that nonce was included. The status is
///   [`PqCallStatus::NonceUsed`] and the record says so;
/// - not readable, or Core holds no record of the operation on this network: an error. Nothing
///   is settled, and the caller asks again.
pub fn status_and_settle<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    store: &UnresolvedStore,
    user_op_hash: &str,
) -> Result<PqCallStatus, String> {
    let record = store.list()?.into_iter().find(|u| {
        u.chain_id == stack.chain_id && u.user_op_hash.eq_ignore_ascii_case(user_op_hash)
    });
    let answer = match &record {
        Some(u) => op_status_for(bundler, user_op_hash, Some((stack, u))),
        None => op_status(bundler, user_op_hash),
    };
    if !matches!(answer, Ok(PqCallStatus::Included { .. })) {
        // Only a journaled operation on this chain can authorize a bounded log search.
        // An ordinary pending poll need not scan while the nonce is still unused.
        if let Some(u) = record {
            let recovered = match &u.settled {
                Some(o @ EarlierOutcome::Included { .. }) => Some(o.clone()),
                Some(EarlierOutcome::NonceUsed) => pq_receipt::recover(rpc, stack, &u),
                _ if matches!(answer, Ok(PqCallStatus::Pending))
                    && matches!(nonce_read(rpc, stack, &u), NonceRead::Unused) =>
                {
                    None
                }
                _ => pq_receipt::recover(rpc, stack, &u),
            };
            if let Some(EarlierOutcome::Included {
                success,
                transaction_hash,
                block_number,
            }) = recovered
            {
                store.remove(user_op_hash).ok();
                return Ok(PqCallStatus::Included {
                    success,
                    transaction_hash,
                    block_number,
                });
            }
        }
    }
    let st = answer?;
    match &st {
        PqCallStatus::Included { .. } => {
            // A record that cannot be rewritten stays; settle_earlier reads the receipt again.
            store.remove(user_op_hash).ok();
        }
        PqCallStatus::Refused {
            dropped: true,
            message,
            detail,
        } => {
            const UNCHECKED: &str = "The bundler says it dropped the operation, but Core could not check your member account's operation number to confirm that nothing moved. Core is still checking.";
            let record = store
                .list()?
                .into_iter()
                .find(|u| {
                    u.chain_id == stack.chain_id
                        && u.user_op_hash.eq_ignore_ascii_case(user_op_hash)
                })
                .ok_or_else(|| UNCHECKED.to_string())?;
            let sent_nonce = super::aa_userop::parse_word(
                &serde_json::Value::from(record.nonce.as_str()),
                "nonce",
            );
            let account = super::aa_userop::parse_address(
                &serde_json::Value::from(record.account.as_str()),
                "account",
            );
            let (Ok(sent_nonce), Ok(account)) = (sent_nonce, account) else {
                return Err(UNCHECKED.into());
            };
            // Big-endian words of one nonce key compare as numbers.
            match entry_point_nonce(rpc, stack, &account) {
                Ok(now_nonce) if now_nonce > sent_nonce => {
                    store.settle(user_op_hash, &EarlierOutcome::NonceUsed).ok();
                    return Ok(PqCallStatus::NonceUsed);
                }
                Ok(_) => {
                    store
                        .settle(
                            user_op_hash,
                            &EarlierOutcome::Dropped {
                                reason: message.clone(),
                                detail: detail.clone().unwrap_or_default(),
                            },
                        )
                        .ok();
                }
                Err(_) => return Err(UNCHECKED.into()),
            }
        }
        _ => {}
    }
    Ok(st)
}

/// The receipt of `user_op_hash` as the member sees it. The bundler's answer that the network
/// refused the operation's bundle (error -32004) is a status, not a failed read.
pub fn op_status<P: JsonRpcPost>(
    bundler: &AaClient<P>,
    user_op_hash: &str,
) -> Result<PqCallStatus, String> {
    op_status_for(bundler, user_op_hash, None)
}

fn op_status_for<P: JsonRpcPost>(
    bundler: &AaClient<P>,
    user_op_hash: &str,
    record: Option<(&AaStack, &Unresolved)>,
) -> Result<PqCallStatus, String> {
    let h = super::aa_userop::parse_word(&serde_json::Value::from(user_op_hash), "userOpHash")?;
    let binding = record.map(|(stack, u)| (stack, u.account.as_str(), u.nonce.as_str()));
    match bundler.receipt_for(&h, binding) {
        Ok(None) => Ok(PqCallStatus::Pending),
        Ok(Some(r)) => Ok(PqCallStatus::Included {
            success: r.success,
            transaction_hash: hex0x(&r.transaction_hash),
            block_number: r.block_number.to_string(),
        }),
        Err(e) => match e.refused_after_send() {
            Some(r) => Ok(PqCallStatus::Refused {
                dropped: r.dropped,
                message: r.why,
                detail: Some(e.detail()),
            }),
            None => Err(e.plain()),
        },
    }
}

#[cfg(test)]
#[path = "pq_call_tests.rs"]
mod tests;
