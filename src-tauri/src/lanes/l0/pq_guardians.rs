//! GUARDIANS-064 (owner 2026-12-20, "an easy setup for guardians"): recovery guardians on the
//! member's post-quantum account, set up from Citrate Core in one approval.
//!
//! **The model (citrate-chain `contracts/src/aa/pq/PQAccount.sol`).** A guardian is a hybrid pair:
//! the keccak256 of an ML-DSA-65 public key AND a secp256k1 co-signer address; a recovery needs
//! both halves of at least `guardianThreshold` guardians. The contract requires a threshold of at
//! least 2 (no single guardian can start a recovery) and a recovery delay of 14 to 90 days, in
//! which the account's current keys can stop it (`cancelRecovery`). Guardians are set by
//! `rotate(Config)`, which only the account itself can call: a UserOp the member's own keys sign.
//! It does not move the account's address.
//!
//! **Who a guardian is here.** Another member, named by their member account address. Core reads
//! that account's one hybrid signer pair from the chain (`signers()`, `signerCosigners()`, mode
//! HYBRID, threshold 1: the shape every Core member account has) and uses it as the guardian
//! pair. So the guardian's PQ key is the one their own Core already holds and has bound on chain,
//! and nothing new is generated, sent or stored for them. A recovery signature uses the
//! recovery context (`citrate-pq-account/v1/recovery`) over the recovery digest, which a UserOp
//! signature can never be mistaken for. An address whose account is not on the network yet, or
//! is not a single-person member account, is refused before anything is built.
//!
//! **When.** Only once the member account is on the network (after the membership mint); the
//! setup is never folded into the operation that creates the account.
//!
//! **Defaults.** Three guardians, any two of them (with two, both; with four or five, a
//! majority), and the contract's shortest delay, 14 days.
//!
//! **Signing (HIC-1).** The setup is one `execute(self, 0, rotate(cfg))` from the member account,
//! built and held by `pq_call::prepare_held` as a [`CallTarget::AccountSetup`] call (only
//! `rotate` / `cancelRecovery` on the sender itself, no value), approved in the Signature
//! Ceremony and sent by `pq_call_submit`, like every other member-account call. The network fee
//! is sponsored by citrate-bundler's `account-setup` rule (target `self`, selectors `0x7353a2b1`
//! rotate and `0x0ba234d6` cancelRecovery).
//!
//! **Names.** The names the member gives their guardians stay on this device
//! (`guardians/labels.json` in the app-data folder). The chain holds only key hashes and
//! addresses; no name or contact detail is sent anywhere.
//!
//! **Data sources (Rule 7).** The account stack: the active network profile's `pqAccounts`. The
//! member's and each guardian's account: the chain RPC (`eth_getCode`; `eth_call` of
//! `signers()`, `signerCosigners()`, `threshold()`, `mode()`, `guardians()`,
//! `guardianCosigners()`, `guardianThreshold()`, `recoveryDelay()`, `pendingRecoveryHash()`,
//! `recoveryExecuteAfter()`). The member's key hash: the sealed member key. Names: the device
//! file above. Sponsorship and sending: as `pq_call`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use citrate_wallet_core::pq_account::{AccountConfig, Mode};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::aa_client::AaStack;
use super::membership_pq_mint::{wallet_address, with_keys};
use super::pq_call::{
    ceremony_state, off_main_refusal, prepare_held, stack_profile, CallRefusal, CallRequest,
    CallReview, CallTarget, PqCallReady, MEMBER_ORIGIN, NO_MEMBER_ACCOUNT,
};
use super::pq_member_account::{is_deployed, member_account, selector};
use crate::rpc::{RpcClient, RpcTransport};

/// `PQAccount.rotate(Config)`.
pub const ROTATE_SIGNATURE: &str =
    "rotate((bytes32[],address[],uint8,uint8,bytes32[],address[],uint8,uint32))";
/// `PQAccount.cancelRecovery()`.
pub const CANCEL_RECOVERY_SIGNATURE: &str = "cancelRecovery()";
/// The recovery delay Core sets: the contract's shortest (`MIN_RECOVERY_DELAY`, 14 days).
pub const RECOVERY_DELAY_SECS: u32 = 14 * 86_400;
/// The fewest guardians a setup may name (the contract's threshold is at least 2).
pub const MIN_GUARDIANS: usize = 2;
/// The most guardians this setup offers (the contract allows 16).
pub const MAX_GUARDIANS: usize = 5;
/// The longest name kept for a guardian, in characters.
pub const MAX_NAME_CHARS: usize = 40;
/// The longest array Core decodes from one view (the contract caps signers and guardians at 16).
const MAX_ARRAY: usize = 16;

const SIGNERS: &str = "signers()";
const SIGNER_COSIGNERS: &str = "signerCosigners()";
const THRESHOLD: &str = "threshold()";
const MODE: &str = "mode()";
const GUARDIANS: &str = "guardians()";
const GUARDIAN_COSIGNERS: &str = "guardianCosigners()";
const GUARDIAN_THRESHOLD: &str = "guardianThreshold()";
const RECOVERY_DELAY: &str = "recoveryDelay()";
const PENDING_RECOVERY_HASH: &str = "pendingRecoveryHash()";
const RECOVERY_EXECUTE_AFTER: &str = "recoveryExecuteAfter()";

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

/// The default threshold for `n` guardians: two of two or three, a majority of four or five.
pub fn default_threshold(n: usize) -> u8 {
    if n < MIN_GUARDIANS {
        return 0;
    }
    // n is at most MAX_GUARDIANS here, so the cast cannot truncate.
    (n / 2 + 1).max(2) as u8
}

// ------------------------------------------------------------------------------ calldata

fn word_u64(v: u64) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&v.to_be_bytes());
    w
}

fn word_addr(a: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

fn b32_array(v: &[[u8; 32]]) -> Vec<u8> {
    let mut t = word_u64(v.len() as u64).to_vec();
    for x in v {
        t.extend_from_slice(x);
    }
    t
}

fn addr_array(v: &[[u8; 20]]) -> Vec<u8> {
    let mut t = word_u64(v.len() as u64).to_vec();
    for x in v {
        t.extend_from_slice(&word_addr(x));
    }
    t
}

/// `rotate(cfg)` calldata.
pub fn rotate_calldata(cfg: &AccountConfig) -> Vec<u8> {
    let tails = [
        b32_array(&cfg.signers),
        addr_array(&cfg.signer_cosigners),
        b32_array(&cfg.guardians),
        addr_array(&cfg.guardian_cosigners),
    ];
    // The tuple head is 8 words; its dynamic members' offsets count from the tuple's start.
    let mut offs = [0usize; 4];
    let mut off = 8 * 32;
    for (slot, t) in offs.iter_mut().zip(tails.iter()) {
        *slot = off;
        off += t.len();
    }
    let mut out = Vec::with_capacity(4 + 32 + off);
    out.extend_from_slice(&selector(ROTATE_SIGNATURE));
    out.extend_from_slice(&word_u64(32)); // the tuple sits after the one head word
    out.extend_from_slice(&word_u64(offs[0] as u64));
    out.extend_from_slice(&word_u64(offs[1] as u64));
    out.extend_from_slice(&word_u64(u64::from(cfg.threshold)));
    out.extend_from_slice(&word_u64(cfg.mode as u64));
    out.extend_from_slice(&word_u64(offs[2] as u64));
    out.extend_from_slice(&word_u64(offs[3] as u64));
    out.extend_from_slice(&word_u64(u64::from(cfg.guardian_threshold)));
    out.extend_from_slice(&word_u64(u64::from(cfg.recovery_delay)));
    for t in &tails {
        out.extend_from_slice(t);
    }
    out
}

/// `cancelRecovery()` calldata.
pub fn cancel_recovery_calldata() -> Vec<u8> {
    selector(CANCEL_RECOVERY_SIGNATURE).to_vec()
}

// ------------------------------------------------------------------------------ chain reads

fn word_at(out: &[u8], at: usize) -> Result<[u8; 32], String> {
    out.get(at..at + 32)
        .and_then(|w| <[u8; 32]>::try_from(w).ok())
        .ok_or_else(|| "the account's answer is shorter than its type".to_string())
}

/// A word that holds a number below 2^64.
fn small_uint(w: &[u8; 32]) -> Result<u64, String> {
    if w[..24].iter().any(|b| *b != 0) {
        return Err("the account's answer is not a small number".into());
    }
    let mut b = [0u8; 8];
    b.copy_from_slice(&w[24..]);
    Ok(u64::from_be_bytes(b))
}

/// The items of an ABI-encoded dynamic array returned alone (offset word, length word, items).
fn array_words(out: &[u8]) -> Result<Vec<[u8; 32]>, String> {
    let off = usize::try_from(small_uint(&word_at(out, 0)?)?)
        .map_err(|_| "the account's answer has an impossible offset".to_string())?;
    let len = usize::try_from(small_uint(&word_at(out, off)?)?)
        .map_err(|_| "the account's answer has an impossible length".to_string())?;
    if len > MAX_ARRAY {
        return Err(format!(
            "the account's answer lists {len} keys, more than the contract allows"
        ));
    }
    (0..len).map(|i| word_at(out, off + 32 + i * 32)).collect()
}

/// A `bytes32[]` view result.
pub fn decode_b32_array(out: &[u8]) -> Result<Vec<[u8; 32]>, String> {
    array_words(out)
}

/// An `address[]` view result.
pub fn decode_addr_array(out: &[u8]) -> Result<Vec<[u8; 20]>, String> {
    array_words(out)?
        .into_iter()
        .map(|w| {
            if w[..12].iter().any(|b| *b != 0) {
                return Err("the account's answer holds a value that is not an address".to_string());
            }
            let mut a = [0u8; 20];
            a.copy_from_slice(&w[12..]);
            Ok(a)
        })
        .collect()
}

fn view<T: RpcTransport>(rpc: &RpcClient<T>, at: &[u8; 20], sig: &str) -> Result<Vec<u8>, String> {
    rpc.eth_call(json!({ "to": hex0x(at), "data": hex0x(&selector(sig)) }))
        .map_err(|e| {
            format!(
                "could not read {sig} of {} from the network: {e}",
                hex0x(at)
            )
        })
}

fn view_uint<T: RpcTransport>(rpc: &RpcClient<T>, at: &[u8; 20], sig: &str) -> Result<u64, String> {
    small_uint(&word_at(&view(rpc, at, sig)?, 0)?)
}

/// What the chain holds for one deployed PQAccount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnChainAccount {
    pub signers: Vec<[u8; 32]>,
    pub signer_cosigners: Vec<[u8; 20]>,
    pub threshold: u8,
    /// 0 = PQ_ONLY, 1 = HYBRID.
    pub mode: u8,
    pub guardians: Vec<[u8; 32]>,
    pub guardian_cosigners: Vec<[u8; 20]>,
    pub guardian_threshold: u8,
    pub recovery_delay: u32,
    /// The config hash a pending recovery would install, when one is pending.
    pub pending_recovery: Option<[u8; 32]>,
    /// The earliest time (unix seconds) the pending recovery can finish; 0 when none.
    pub recovery_execute_after: u64,
}

fn narrow<N: TryFrom<u64>>(v: u64, what: &str) -> Result<N, String> {
    N::try_from(v).map_err(|_| format!("the account's {what} is out of range"))
}

/// Read a deployed PQAccount's config and recovery state (ten `eth_call`s).
pub fn read_account<T: RpcTransport>(
    rpc: &RpcClient<T>,
    at: &[u8; 20],
) -> Result<OnChainAccount, String> {
    let pending = word_at(&view(rpc, at, PENDING_RECOVERY_HASH)?, 0)?;
    Ok(OnChainAccount {
        signers: decode_b32_array(&view(rpc, at, SIGNERS)?)?,
        signer_cosigners: decode_addr_array(&view(rpc, at, SIGNER_COSIGNERS)?)?,
        threshold: narrow(view_uint(rpc, at, THRESHOLD)?, "threshold")?,
        mode: narrow(view_uint(rpc, at, MODE)?, "mode")?,
        guardians: decode_b32_array(&view(rpc, at, GUARDIANS)?)?,
        guardian_cosigners: decode_addr_array(&view(rpc, at, GUARDIAN_COSIGNERS)?)?,
        guardian_threshold: narrow(
            view_uint(rpc, at, GUARDIAN_THRESHOLD)?,
            "guardian threshold",
        )?,
        recovery_delay: narrow(view_uint(rpc, at, RECOVERY_DELAY)?, "recovery delay")?,
        pending_recovery: (pending != [0u8; 32]).then_some(pending),
        recovery_execute_after: view_uint(rpc, at, RECOVERY_EXECUTE_AFTER)?,
    })
}

impl OnChainAccount {
    /// The account's config as the contract holds it.
    pub fn config(&self) -> Result<AccountConfig, String> {
        let mode = match self.mode {
            0 => Mode::PqOnly,
            1 => Mode::Hybrid,
            m => return Err(format!("the account reports an unknown mode {m}")),
        };
        Ok(AccountConfig {
            signers: self.signers.clone(),
            signer_cosigners: self.signer_cosigners.clone(),
            threshold: self.threshold,
            mode,
            guardians: self.guardians.clone(),
            guardian_cosigners: self.guardian_cosigners.clone(),
            guardian_threshold: self.guardian_threshold,
            recovery_delay: self.recovery_delay,
        })
    }
}

/// One guardian: the hybrid pair the contract stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuardianKey {
    /// keccak256 of the guardian's ML-DSA-65 public key.
    pub key_hash: [u8; 32],
    /// The guardian's secp256k1 co-signer.
    pub cosigner: [u8; 20],
}

/// The guardian pair of a member account: its one hybrid signer pair (mode HYBRID, threshold 1,
/// one signer, one co-signer), the shape of every Core member account.
pub fn guardian_of(acc: &OnChainAccount) -> Result<GuardianKey, String> {
    match (
        acc.mode,
        acc.threshold,
        acc.signers.as_slice(),
        acc.signer_cosigners.as_slice(),
    ) {
        (1, 1, [key_hash], [cosigner]) => Ok(GuardianKey {
            key_hash: *key_hash,
            cosigner: *cosigner,
        }),
        _ => Err("that address is not a one-person member account (one post-quantum key with its wallet key), so Core cannot use it as a guardian. Ask for the address shown under Wallet, Recovery guardians, on their Citrate Core.".into()),
    }
}

/// The text for an address whose member account is not on the network yet.
pub const GUARDIAN_NOT_ON_NETWORK: &str = "there is no member account on the network at that address yet. Their member account goes on the network with their membership mint; ask them to finish their membership, then add them again.";

/// Read the guardian pair behind the member account at `address`.
pub fn resolve_guardian<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    address: &[u8; 20],
) -> Result<GuardianKey, String> {
    // A wallet key, a contract that is not a PQAccount clone, or an account not deployed yet
    // never becomes a guardian.
    match is_deployed(rpc, stack, address) {
        Ok(true) => {}
        Ok(false) => return Err(GUARDIAN_NOT_ON_NETWORK.into()),
        Err(e) => return Err(e),
    }
    guardian_of(&read_signer_set(rpc, address)?)
}

/// The signer half of an account (four `eth_call`s; the guardian fields are left empty).
pub fn read_signer_set<T: RpcTransport>(
    rpc: &RpcClient<T>,
    at: &[u8; 20],
) -> Result<OnChainAccount, String> {
    Ok(OnChainAccount {
        signers: decode_b32_array(&view(rpc, at, SIGNERS)?)?,
        signer_cosigners: decode_addr_array(&view(rpc, at, SIGNER_COSIGNERS)?)?,
        threshold: narrow(view_uint(rpc, at, THRESHOLD)?, "threshold")?,
        mode: narrow(view_uint(rpc, at, MODE)?, "mode")?,
        guardians: Vec::new(),
        guardian_cosigners: Vec::new(),
        guardian_threshold: 0,
        recovery_delay: 0,
        pending_recovery: None,
        recovery_execute_after: 0,
    })
}

/// Parse `0x` + 40 hex.
pub fn parse_address(s: &str) -> Result<[u8; 20], String> {
    let norm = crate::contract_reader::normalize_address(s.trim())
        .map_err(|_| "a member account address is 0x followed by 40 hex digits".to_string())?;
    let mut a = [0u8; 20];
    hex::decode_to_slice(norm.trim_start_matches("0x"), &mut a)
        .map_err(|_| "a member account address is 0x followed by 40 hex digits".to_string())?;
    if a == [0u8; 20] {
        return Err("that is the zero address".into());
    }
    Ok(a)
}

// ------------------------------------------------------------------------------ the new config

/// `current` with its guardians replaced by `guardians` at `threshold` (0 with no guardians) and
/// the 14-day delay, sorted and checked against every contract rule before anything is built.
pub fn guardian_config(
    current: &AccountConfig,
    guardians: &[GuardianKey],
    threshold: u8,
) -> Result<AccountConfig, String> {
    let n = guardians.len();
    if n == 0 {
        if threshold != 0 {
            return Err("with no guardians there is nothing to set a threshold for".into());
        }
    } else {
        if !(MIN_GUARDIANS..=MAX_GUARDIANS).contains(&n) {
            return Err(format!(
                "name between {MIN_GUARDIANS} and {MAX_GUARDIANS} guardians; the network never lets a single guardian start a recovery"
            ));
        }
        if threshold < 2 || usize::from(threshold) > n {
            return Err(format!(
                "the number of guardians needed must be between 2 and {n}"
            ));
        }
    }
    for (i, g) in guardians.iter().enumerate() {
        if current.signers.contains(&g.key_hash) || current.signer_cosigners.contains(&g.cosigner) {
            return Err(
                "one of the addresses is your own member account; a guardian must be someone else"
                    .into(),
            );
        }
        if guardians[..i]
            .iter()
            .any(|h| h.key_hash == g.key_hash || h.cosigner == g.cosigner)
        {
            return Err(
                "the same person is listed twice; each guardian must be a different member".into(),
            );
        }
    }
    let mut cfg = current.clone();
    cfg.guardians = guardians.iter().map(|g| g.key_hash).collect();
    cfg.guardian_cosigners = guardians.iter().map(|g| g.cosigner).collect();
    cfg.guardian_threshold = threshold;
    cfg.recovery_delay = if n == 0 { 0 } else { RECOVERY_DELAY_SECS };
    let cfg = cfg.normalized();
    cfg.validate()
        .map_err(|e| format!("the network would refuse this setup: {e}"))?;
    Ok(cfg)
}

/// The plain-language plan the member approves.
pub fn plan_sentence(threshold: u8, names: &[String]) -> String {
    let n = names.len();
    if n == 0 {
        return "Remove all recovery guardians. Without guardians, losing this device means losing this account and what it holds.".into();
    }
    let who = names.join(", ");
    let need = if usize::from(threshold) == n {
        format!("All {n} of your guardians ({who}) together")
    } else {
        format!("Any {threshold} of your {n} guardians ({who}) together")
    };
    format!(
        "Set recovery guardians. {need} can start moving this account to a new device if you lose this one. A recovery waits 14 days before it can finish, and this device can stop it during that time. Guardians cannot spend from your account."
    )
}

/// One line for the status card.
pub fn status_summary(guardians: usize, threshold: u8, pending: bool) -> String {
    if pending {
        return "A recovery of this account has been started.".into();
    }
    if guardians == 0 {
        return "No recovery guardians yet. Without them, losing this device means losing this account.".into();
    }
    format!("{threshold} of {guardians} guardians set.")
}

// ------------------------------------------------------------------------------ names on device

/// A name the member gave one guardian (device only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardianLabel {
    /// `0x` + 64 hex.
    pub key_hash: String,
    /// The guardian's member account, `0x` + 40 hex.
    pub address: String,
    pub name: String,
}

/// Trim a name to one line of at most [`MAX_NAME_CHARS`] printable characters.
pub fn clean_name(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_NAME_CHARS)
        .collect()
}

static LABEL_LOCK: Mutex<()> = Mutex::new(());

/// The guardian names in `dir/guardians/labels.json`.
pub struct LabelStore {
    file: PathBuf,
}

impl LabelStore {
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            file: dir.join("guardians").join("labels.json"),
        }
    }

    /// The names; a missing or unreadable file is no names (they are a convenience only).
    pub fn load(&self) -> Vec<GuardianLabel> {
        let _g = LABEL_LOCK.lock();
        std::fs::read(&self.file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<GuardianLabel>>(&b).ok())
            .unwrap_or_default()
    }

    /// Add or replace the names of `labels` (by key hash), keeping at most 32 entries.
    pub fn remember(&self, labels: &[GuardianLabel]) -> Result<(), String> {
        let mut all = self.load();
        let _g = LABEL_LOCK.lock();
        for l in labels {
            all.retain(|x| x.key_hash != l.key_hash);
            all.push(l.clone());
        }
        let keep = all.len().saturating_sub(32);
        all.drain(..keep);
        if let Some(parent) = self.file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("could not keep guardian names: {e}"))?;
        }
        let body = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?;
        let tmp = self.file.with_extension("json.tmp");
        std::fs::write(&tmp, body).map_err(|e| format!("could not keep guardian names: {e}"))?;
        std::fs::rename(&tmp, &self.file).map_err(|e| format!("could not keep guardian names: {e}"))
    }
}

// ------------------------------------------------------------------------------ views

/// One guardian as the card shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardianView {
    pub key_hash: String,
    pub cosigner: String,
    /// Their member account, when this device added them.
    pub address: Option<String>,
    /// The name this device keeps for them.
    pub name: Option<String>,
    /// Their account still holds the same key pair (false: they changed keys, replace them);
    /// `None` when not checked (no address on this device, or the read failed).
    pub still_matches: Option<bool>,
}

/// A recovery that is waiting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingRecoveryView {
    pub config_hash: String,
    /// Unix seconds; the recovery can finish from then on unless it is stopped.
    pub execute_after_secs: u64,
}

/// **pq_guardians_status**'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardiansStatus {
    /// This network has member accounts.
    pub available: bool,
    pub reason: Option<String>,
    /// The member account, when this device has a member key.
    pub account: Option<String>,
    pub deployed: bool,
    pub guardians: Vec<GuardianView>,
    pub threshold: u8,
    pub recovery_delay_secs: u32,
    pub pending_recovery: Option<PendingRecoveryView>,
    pub summary: String,
    /// The address to give someone who asks this member to be their guardian (the member's own
    /// account, once it is on the network).
    pub my_guardian_address: Option<String>,
}

/// **pq_guardians_check**'s answer: an address Core can use as a guardian.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardianCandidate {
    pub address: String,
    pub key_hash: String,
    pub cosigner: String,
}

/// One guardian the member named.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardianInput {
    pub address: String,
    #[serde(default)]
    pub name: String,
}

/// The card's view of an account (pure; the reads are done by the caller).
pub fn status_of(
    account: &[u8; 20],
    onchain: Option<&OnChainAccount>,
    labels: &[GuardianLabel],
    still: impl Fn(&str, &GuardianKey) -> Option<bool>,
) -> GuardiansStatus {
    let mut view = GuardiansStatus {
        available: true,
        reason: None,
        account: Some(hex0x(account)),
        deployed: onchain.is_some(),
        guardians: Vec::new(),
        threshold: 0,
        recovery_delay_secs: 0,
        pending_recovery: None,
        summary: status_summary(0, 0, false),
        my_guardian_address: None,
    };
    let Some(acc) = onchain else {
        return view;
    };
    view.my_guardian_address = Some(hex0x(account));
    view.threshold = acc.guardian_threshold;
    view.recovery_delay_secs = acc.recovery_delay;
    view.pending_recovery = acc.pending_recovery.map(|h| PendingRecoveryView {
        config_hash: hex0x(&h),
        execute_after_secs: acc.recovery_execute_after,
    });
    for (k, c) in acc.guardians.iter().zip(acc.guardian_cosigners.iter()) {
        let key_hash = hex0x(k);
        let label = labels
            .iter()
            .find(|l| l.key_hash.eq_ignore_ascii_case(&key_hash));
        let key = GuardianKey {
            key_hash: *k,
            cosigner: *c,
        };
        view.guardians.push(GuardianView {
            key_hash,
            cosigner: hex0x(c),
            address: label.map(|l| l.address.clone()),
            name: label.map(|l| l.name.clone()).filter(|n| !n.is_empty()),
            still_matches: label.and_then(|l| still(&l.address, &key)),
        });
    }
    view.summary = status_summary(
        view.guardians.len(),
        view.threshold,
        view.pending_recovery.is_some(),
    );
    view
}

/// The text for a member account that is not on the network yet.
pub const ACCOUNT_NOT_ON_NETWORK: &str = "your member account is not on the network yet. It goes on the network with your membership mint; add guardians after that. Nothing was signed or sent.";

/// The guardian setup needs the member account on the network (rc.3: no setup in the creating
/// operation).
pub fn require_deployed(onchain: Option<&OnChainAccount>) -> Result<&OnChainAccount, String> {
    onchain.ok_or_else(|| ACCOUNT_NOT_ON_NETWORK.to_string())
}

// ------------------------------------------------------------------------------ helpers

fn label_store(app: &tauri::AppHandle) -> Result<LabelStore, String> {
    use tauri::Manager;
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(LabelStore::in_dir(&dir))
}

/// The member account this device signs for, and its config as the chain holds it (or the
/// creation config, before the account is on the network).
fn member_and_current<T: RpcTransport>(
    app: &tauri::AppHandle,
    rpc: &RpcClient<T>,
    stack: &AaStack,
) -> Result<
    (
        super::pq_member_account::MemberAccount,
        Option<OnChainAccount>,
    ),
    String,
> {
    let wallet = wallet_address(app)?;
    let key = with_keys(app, |s| s.open())?.ok_or_else(|| NO_MEMBER_ACCOUNT.to_string())?;
    let account = member_account(stack, key.public_key_hash(), wallet)?;
    drop(key);
    let onchain = if is_deployed(rpc, stack, &account.address)? {
        let acc = read_account(rpc, &account.address)?;
        // This device signs with the creation pair; an account whose signers changed (after a
        // recovery to another device) is not this device's to set up.
        if acc.signers != account.config.signers
            || acc.signer_cosigners != account.config.signer_cosigners
            || acc.threshold != account.config.threshold
        {
            return Err("your member account now uses other keys than this device's, so this device cannot change its guardians. Nothing was signed or sent.".into());
        }
        Some(acc)
    } else {
        None
    };
    Ok((account, onchain))
}

fn setup_review(account: &[u8; 20], data: &[u8], action: String) -> CallReview {
    CallReview {
        action,
        destination: hex0x(account),
        value_wei: "0".into(),
        selector: data.get(..4).map(hex0x),
        data: hex0x(data),
        requires_raw_ack: false,
        origin: MEMBER_ORIGIN.to_string(),
    }
}

// ------------------------------------------------------------------------------ commands

/// **pq_guardians_status**: the member account's recovery guardians, threshold, delay and any
/// waiting recovery, with the names this device keeps for them.
/// Data source: the active profile's `pqAccounts` and checked chain RPC (`eth_getCode`; the
/// account's `guardians()`, `guardianCosigners()`, `guardianThreshold()`, `recoveryDelay()`,
/// `pendingRecoveryHash()`, `recoveryExecuteAfter()` and signer views; each named guardian's
/// account signer views), the sealed member key's public key hash, the unlocked wallet's
/// address, and `guardians/labels.json` in the app-data folder.
#[tauri::command]
pub async fn pq_guardians_status(app: tauri::AppHandle) -> Result<GuardiansStatus, String> {
    crate::blocking::off_main(move || {
        let (stack, profile) = match stack_profile() {
            Ok(v) => v,
            Err(reason) => {
                return Ok(GuardiansStatus {
                    available: false,
                    reason: Some(reason),
                    account: None,
                    deployed: false,
                    guardians: Vec::new(),
                    threshold: 0,
                    recovery_delay_secs: 0,
                    pending_recovery: None,
                    summary: String::new(),
                    my_guardian_address: None,
                })
            }
        };
        let rpc = super::membership_stark::chain_rpc(profile)?;
        let wallet = wallet_address(&app)?;
        let Some(key) = with_keys(&app, |s| s.open())? else {
            return Ok(GuardiansStatus {
                available: true,
                reason: Some(NO_MEMBER_ACCOUNT.into()),
                account: None,
                deployed: false,
                guardians: Vec::new(),
                threshold: 0,
                recovery_delay_secs: 0,
                pending_recovery: None,
                summary: String::new(),
                my_guardian_address: None,
            });
        };
        let account = member_account(&stack, key.public_key_hash(), wallet)?;
        drop(key);
        let onchain = if is_deployed(&rpc, &stack, &account.address)? {
            Some(read_account(&rpc, &account.address)?)
        } else {
            None
        };
        let labels = label_store(&app)?.load();
        Ok(status_of(
            &account.address,
            onchain.as_ref(),
            &labels,
            |addr, key| {
                let a = parse_address(addr).ok()?;
                resolve_guardian(&rpc, &stack, &a).ok().map(|g| g == *key)
            },
        ))
    })
    .await
}

/// **pq_guardians_check**: whether `address` can be a guardian of this member's account (another
/// member's account on the network, one hybrid key pair, not the member's own). Signs nothing.
/// Data source: checked chain RPC (`eth_getCode` and the signer views of `address` and of the
/// member's own account), the sealed member key's public key hash and the unlocked wallet.
#[tauri::command]
pub async fn pq_guardians_check(
    app: tauri::AppHandle,
    address: String,
) -> Result<GuardianCandidate, String> {
    crate::blocking::off_main(move || {
        let a = parse_address(&address)?;
        let (stack, profile) = stack_profile()?;
        let rpc = super::membership_stark::chain_rpc(profile)?;
        let (account, onchain) = member_and_current(&app, &rpc, &stack)?;
        let g = resolve_guardian(&rpc, &stack, &a)?;
        let current = match &onchain {
            Some(acc) => acc.config()?,
            None => account.config.clone(),
        };
        if a == account.address
            || current.signers.contains(&g.key_hash)
            || current.signer_cosigners.contains(&g.cosigner)
        {
            return Err("that is your own member account; a guardian must be someone else".into());
        }
        Ok(GuardianCandidate {
            address: hex0x(&a),
            key_hash: hex0x(&g.key_hash),
            cosigner: hex0x(&g.cosigner),
        })
    })
    .await
}

/// **pq_guardians_prepare**: build the guardian setup (`rotate` on the member's own account with
/// `guardians` at `threshold`, default [`default_threshold`], and the 14-day delay; an empty list
/// removes every guardian), sponsor it, and open its Signature Ceremony. Signs and sends nothing;
/// the member approves it in the wallet review and `pq_call_submit` sends it. Names are kept on
/// this device only.
/// Data source: the active profile's `pqAccounts`, checked chain RPC (`eth_getCode`, the member's
/// and each guardian's account views, `EntryPoint.getNonce`, `eth_gasPrice`), the sponsor
/// (`pm_getPaymasterStubData`, `pm_getPaymasterData`) and the bundler
/// (`eth_supportedEntryPoints`, `eth_estimateUserOperationGas`), the sealed member key and the
/// unlocked wallet's address, and Core's record of unresolved calls; writes
/// `guardians/labels.json`.
#[tauri::command]
pub async fn pq_guardians_prepare(
    app: tauri::AppHandle,
    guardians: Vec<GuardianInput>,
    threshold: Option<u8>,
) -> Result<PqCallReady, CallRefusal> {
    off_main_refusal(move || -> Result<PqCallReady, CallRefusal> {
        let (stack, profile) = stack_profile()?;
        let rpc = super::membership_stark::chain_rpc(profile)?;
        let (account, onchain) = member_and_current(&app, &rpc, &stack)?;
        // rc.3: guardians are set only on an account already on the network (never in the
        // creating operation), so the setup is never tied to the membership mint.
        let acc = require_deployed(onchain.as_ref())?;
        if acc.pending_recovery.is_some() {
            return Err("a recovery of your account is waiting. Stop it first (Stop recovery), then change your guardians. Nothing was signed or sent.".into());
        }
        let current = acc.config()?;
        let mut keys = Vec::with_capacity(guardians.len());
        let mut labels = Vec::with_capacity(guardians.len());
        for (i, g) in guardians.iter().enumerate() {
            let a = parse_address(&g.address)
                .map_err(|e| format!("guardian {}: {e}. Nothing was signed or sent.", i + 1))?;
            if a == account.address {
                return Err("one of the addresses is your own member account; a guardian must be someone else. Nothing was signed or sent.".into());
            }
            let k = resolve_guardian(&rpc, &stack, &a)
                .map_err(|e| format!("guardian {} ({}): {e} Nothing was signed or sent.", i + 1, hex0x(&a)))?;
            let name = clean_name(&g.name);
            labels.push(GuardianLabel {
                key_hash: hex0x(&k.key_hash),
                address: hex0x(&a),
                name: name.clone(),
            });
            keys.push(k);
        }
        let threshold = threshold.unwrap_or_else(|| default_threshold(keys.len()));
        let cfg = guardian_config(&current, &keys, threshold)
            .map_err(|e| format!("{e}. Nothing was signed or sent."))?;
        let data = rotate_calldata(&cfg);
        let names: Vec<String> = labels
            .iter()
            .map(|l| {
                if l.name.is_empty() {
                    format!("{}...{}", &l.address[..6], &l.address[l.address.len() - 4..])
                } else {
                    l.name.clone()
                }
            })
            .collect();
        let review = setup_review(&account.address, &data, plan_sentence(threshold, &names));
        // Names are a convenience: kept before the call is built, harmless if it is never sent
        // (the card shows names only for key hashes the chain holds).
        label_store(&app)?.remember(&labels)?;
        let req = CallRequest {
            to: account.address,
            value: 0,
            data,
        };
        let ceremony = ceremony_state(&app)?;
        prepare_held(&app, CallTarget::AccountSetup, req, review, stack, profile, &ceremony)
    })
    .await
}

/// **pq_guardians_stop_recovery_prepare**: build `cancelRecovery()` on the member's own account
/// for a waiting recovery, sponsor it, and open its Signature Ceremony. Signs and sends nothing.
/// Data source: the active profile's `pqAccounts`, checked chain RPC (`eth_getCode`, the account's
/// `pendingRecoveryHash()` and signer views, `EntryPoint.getNonce`, `eth_gasPrice`), the sponsor and
/// the bundler as `pq_call_prepare`, the sealed member key and the unlocked wallet's address.
#[tauri::command]
pub async fn pq_guardians_stop_recovery_prepare(
    app: tauri::AppHandle,
) -> Result<PqCallReady, CallRefusal> {
    off_main_refusal(move || -> Result<PqCallReady, CallRefusal> {
        let (stack, profile) = stack_profile()?;
        let rpc = super::membership_stark::chain_rpc(profile)?;
        let (account, onchain) = member_and_current(&app, &rpc, &stack)?;
        if !onchain.as_ref().is_some_and(|a| a.pending_recovery.is_some()) {
            return Err("no recovery of your account is waiting, so there is nothing to stop. Nothing was signed or sent.".into());
        }
        let data = cancel_recovery_calldata();
        let review = setup_review(
            &account.address,
            &data,
            "Stop the recovery that was started for this account. Your account stays with this device's keys, and the same guardian approvals cannot be used again.".into(),
        );
        let req = CallRequest {
            to: account.address,
            value: 0,
            data,
        };
        let ceremony = ceremony_state(&app)?;
        prepare_held(&app, CallTarget::AccountSetup, req, review, stack, profile, &ceremony)
    })
    .await
}

#[cfg(test)]
#[path = "pq_guardians_tests.rs"]
mod tests;
