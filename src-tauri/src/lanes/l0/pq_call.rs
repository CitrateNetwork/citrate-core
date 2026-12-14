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
//! (`eth_getCode`, `eth_getBalance`, `EntryPoint.getNonce`, `eth_gasPrice`); the sponsor
//! (`pm_getPaymasterStubData`, `pm_getPaymasterData`) and the bundler
//! (`eth_supportedEntryPoints`, `eth_estimateUserOperationGas`, `eth_sendUserOperation`,
//! `eth_getUserOperationReceipt`); Core's own record of unresolved calls (`pq_call/unresolved.json`
//! in the app-data folder). A network without `pqAccounts` refuses with `aa_client::NO_AA_STACK`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::aa_client::{AaClient, AaError, AaStack, JsonRpcPost, UreqPost};
use super::aa_userop::UserOp;
use super::membership_pq_mint::{wallet_address, with_keys, PqMintStatus, PENDING_TTL};
use super::pq_member_account::{
    complete_signature, creation_proof, entry_point_nonce, execute_calldata, is_deployed,
    member_account, prepare_op, MemberAccount, OpKind, OpRefusal, PreparedOp,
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
        });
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
) -> Result<PreparedOp, CallRefusal> {
    check_recipient(rpc, stack, &account.address, req)?;
    check_funds(rpc, stack, &account.address, req.value)?;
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
}

impl Unresolved {
    /// After this moment the operation can no longer be included: the sponsor's approval has
    /// ended (plus clock slack). Never later than the sponsor's longest validity after sending.
    pub fn lapses_at_secs(&self) -> u64 {
        let cap = self.sent_at_secs.saturating_add(MAX_SPONSOR_VALIDITY_SECS);
        let end = if self.valid_until_secs == 0 {
            cap
        } else {
            self.valid_until_secs.min(cap)
        };
        end.saturating_add(VALIDITY_SLACK_SECS)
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

    /// Record `u` (replacing a record of the same hash), dropping the oldest over the cap.
    pub fn put(&self, u: Unresolved) -> Result<(), String> {
        let _g = UNRESOLVED_LOCK
            .lock()
            .map_err(|_| "account call lock poisoned".to_string())?;
        // A damaged file must not stop the new record from being kept.
        let mut all = self.list().unwrap_or_default();
        all.retain(|x| !x.user_op_hash.eq_ignore_ascii_case(&u.user_op_hash));
        all.push(u);
        all.sort_by_key(|x| x.sent_at_secs);
        while all.len() > MAX_UNRESOLVED {
            all.remove(0);
        }
        self.write(&all)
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

/// What Core knows about one unresolved call right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EarlierOutcome {
    /// The bundler has its receipt.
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
    /// It may still be included. `secs_left` until it lapses.
    Waiting { secs_left: u64 },
    /// Core could not check (the bundler and the chain did not answer).
    Unknown,
}

/// Read the outcome of `u`: the bundler's receipt first, then the EntryPoint nonce, then the
/// sponsor approval's end. Reads only; changes nothing.
pub fn earlier_outcome<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    u: &Unresolved,
    now_secs: u64,
) -> EarlierOutcome {
    let hash = super::aa_userop::parse_word(
        &serde_json::Value::from(u.user_op_hash.as_str()),
        "userOpHash",
    );
    if let Ok(h) = hash {
        if let Ok(Some(r)) = bundler.receipt(&h) {
            return EarlierOutcome::Included {
                success: r.success,
                transaction_hash: hex0x(&r.transaction_hash),
                block_number: r.block_number.to_string(),
            };
        }
    }
    let sent_nonce =
        super::aa_userop::parse_word(&serde_json::Value::from(u.nonce.as_str()), "nonce");
    let account =
        super::aa_userop::parse_address(&serde_json::Value::from(u.account.as_str()), "account");
    let (Ok(sent_nonce), Ok(account)) = (sent_nonce, account) else {
        return EarlierOutcome::Unknown;
    };
    match entry_point_nonce(rpc, stack, &account) {
        // Big-endian words of one nonce key compare as numbers.
        Ok(now_nonce) if now_nonce > sent_nonce => EarlierOutcome::NonceUsed,
        Ok(_) => {
            let end = u.lapses_at_secs();
            if now_secs >= end {
                EarlierOutcome::Lapsed
            } else {
                EarlierOutcome::Waiting {
                    secs_left: end - now_secs,
                }
            }
        }
        Err(_) => EarlierOutcome::Unknown,
    }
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
            "An operation from your member account was included after your earlier {what} (operation {}) lost its answer, most likely that one. Nothing new was signed or sent. Check your balance and activity, and send again only if you mean to send a second time.",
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
        EarlierOutcome::Lapsed => String::new(),
    }
}

/// Refuse a new call while an earlier one from `account` has no known outcome (LASTWORK F-11).
///
/// - still able to be included, or not checkable: refuse, keep the record;
/// - included, or its nonce used: forget the record and refuse **this one attempt** with the
///   outcome, so a retry made in the belief that the first failed does not send twice;
/// - lapsed: forget the record and allow. The new call reads the same nonce the lapsed one
///   carried, so even a late inclusion of either leaves the other invalid;
/// - a record file Core cannot read: set it aside and refuse this one attempt with the reason.
pub fn settle_earlier<T: RpcTransport, P: JsonRpcPost>(
    rpc: &RpcClient<T>,
    bundler: &AaClient<P>,
    stack: &AaStack,
    account: &[u8; 20],
    store: &UnresolvedStore,
    now_secs: u64,
) -> Result<(), CallRefusal> {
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
    for u in earlier {
        let o = earlier_outcome(rpc, bundler, stack, &u, now_secs);
        match o {
            EarlierOutcome::Lapsed => {
                store
                    .remove(&u.user_op_hash)
                    .map_err(|e| nothing_sent(&e))?;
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
    Ok(())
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
    }
}

/// Send the fully signed `op` of the prepared call `c` and say what is known afterwards.
///
/// - the bundler accepted it under the approved hash: sent, `confirmed`;
/// - the bundler refused it (a JSON-RPC error that is a refusal): an error, nothing is on chain;
/// - no readable answer ([`AaError::outcome_unknown_on_send`]), or an acceptance under another
///   hash: the call may be on its way. It is recorded as unresolved **before** this returns and
///   reported as sent but not `confirmed`, so the caller follows the hash instead of closing it
///   as failed, and [`settle_earlier`] stops a second call until it has an outcome.
pub fn send_prepared<P: JsonRpcPost>(
    bundler: &AaClient<P>,
    c: &PendingCall,
    op: &UserOp,
    store: &UnresolvedStore,
    now_secs: u64,
) -> Result<PqCallSent, CallRefusal> {
    let hash = hex0x(&c.hash);
    let keep = |why: String, detail: Option<String>| -> PqCallSent {
        // If the record cannot be saved the call is still reported as unconfirmed: the webview
        // follows the hash and holds its own guard for this session.
        let saved = store.put(unresolved_of(c, now_secs));
        let note = match saved {
            Ok(()) => why,
            Err(e) => format!(
                "{why} {e}, so check this operation yourself before sending again after a restart."
            ),
        };
        PqCallSent {
            user_op_hash: hash.clone(),
            confirmed: false,
            note: Some(note),
            detail,
        }
    };
    match bundler.send_for(op, &c.stack, creation_proof(op, &c.account)) {
        Ok(accepted) if accepted == c.hash => Ok(PqCallSent {
            user_op_hash: hash.clone(),
            confirmed: true,
            note: None,
            detail: None,
        }),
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
        Err(e) => Err(CallRefusal {
            message: format!(
                "The call was signed but not accepted: {}. Nothing is on chain; you can start again.",
                e.plain()
            ),
            detail: Some(e.detail()),
        }),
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
}

impl From<&Unresolved> for PqUnresolvedView {
    fn from(u: &Unresolved) -> Self {
        PqUnresolvedView {
            user_op_hash: u.user_op_hash.clone(),
            to: u.to.clone(),
            value_wei: u.value_wei.clone(),
            transfer: u.transfer,
            sent_at_secs: u.sent_at_secs,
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
fn stack_profile() -> Result<(AaStack, &'static crate::network_profile::NetworkProfile), String> {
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
async fn off_main_refusal<T, F>(f: F) -> Result<T, CallRefusal>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CallRefusal> + Send + 'static,
{
    crate::blocking::off_main(move || Ok(f()))
        .await
        .map_err(CallRefusal::from)?
}

fn ceremony_state(
    app: &tauri::AppHandle,
) -> Result<tauri::State<'_, crate::ceremony::CeremonyState>, String> {
    tauri::Manager::try_state::<crate::ceremony::CeremonyState>(app)
        .ok_or_else(|| "internal: managed state unavailable".to_string())
}

/// SEND-FIX B1: the refusal when this device has no member account key (also what the wallet
/// form says before it asks Core).
pub const NO_MEMBER_ACCOUNT: &str = "This device has no member account yet, and on this network SALT is sent from a member account. Mint your membership first (Wallet, Identity): the mint creates your member account. Nothing was signed or sent.";

// ------------------------------------------------------------------------------ commands

/// **pq_call_account**: whether the active network sends through the member's PQAccount, and
/// that account's address, deployment and balance.
/// Data source: the active profile's `pqAccounts` section and checked chain RPC (`eth_getCode`,
/// `eth_getBalance`), the sealed member key's public key hash and the unlocked wallet's address;
/// `unresolved` is Core's own record (`pq_call/unresolved.json` in the app-data folder).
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
            });
        };
        let account = member_account(&stack, key.public_key_hash(), wallet)?;
        drop(key);
        let rpc = super::membership_stark::chain_rpc(profile)?;
        let deployed = is_deployed(&rpc, &stack, &account.address)?;
        let balance = rpc
            .get_balance(&hex0x(&account.address))
            .map_err(|e| format!("could not read your member account's balance: {e}"))?;
        // A record Core cannot read is not shown here; pq_call_prepare refuses on it.
        let unresolved = unresolved_store(&app)
            .and_then(|s| s.of(stack.chain_id, &account.address))
            .ok()
            .and_then(|all| all.first().map(PqUnresolvedView::from));
        Ok(PqCallAccount {
            available: true,
            reason: None,
            address: Some(hex0x(&account.address)),
            deployed,
            balance_wei: Some(balance.to_string()),
            wallet: Some(hex0x(&wallet)),
            unresolved,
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
/// Core's record of unresolved calls (with `eth_getUserOperationReceipt` for each).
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
        let wallet = wallet_address(&app)?;
        let key = with_keys(&app, |s| s.open())?.ok_or_else(|| NO_MEMBER_ACCOUNT.to_string())?;
        let account = member_account(&stack, key.public_key_hash(), wallet)?;
        let public_key = *key.public_key();
        drop(key);

        let sponsor = AaClient::sponsor(UreqPost, &stack);
        let bundler = AaClient::bundler(UreqPost, &stack);
        // LASTWORK F-11: no new call while an earlier one may still be included.
        settle_earlier(
            &rpc,
            &bundler,
            &stack,
            &account.address,
            &unresolved_store(&app)?,
            now_secs(),
        )?;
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
                requires_raw_ack: review.requires_raw_ack,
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
/// member its outcome.
/// Data source: the bundler's `eth_getUserOperationReceipt` at the active profile's `bundlerUrl`;
/// updates Core's `pq_call/unresolved.json`.
#[tauri::command]
pub async fn pq_call_status(
    app: tauri::AppHandle,
    user_op_hash: String,
) -> Result<PqCallStatus, String> {
    crate::blocking::off_main(move || {
        let (stack, _) = stack_profile()?;
        let store = unresolved_store(&app)?;
        status_and_settle(&AaClient::bundler(UreqPost, &stack), &store, &user_op_hash)
    })
    .await
}

/// [`op_status`], forgetting the unresolved record of `user_op_hash` once it has a receipt.
pub fn status_and_settle<P: JsonRpcPost>(
    bundler: &AaClient<P>,
    store: &UnresolvedStore,
    user_op_hash: &str,
) -> Result<PqCallStatus, String> {
    let st = op_status(bundler, user_op_hash)?;
    if matches!(st, PqCallStatus::Included { .. }) {
        // A record that cannot be rewritten stays; settle_earlier reads the receipt again.
        store.remove(user_op_hash).ok();
    }
    Ok(st)
}

/// The receipt of `user_op_hash` as the member sees it.
pub fn op_status<P: JsonRpcPost>(
    bundler: &AaClient<P>,
    user_op_hash: &str,
) -> Result<PqCallStatus, String> {
    let h = super::aa_userop::parse_word(&serde_json::Value::from(user_op_hash), "userOpHash")?;
    match bundler.receipt(&h).map_err(|e| e.plain())? {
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
