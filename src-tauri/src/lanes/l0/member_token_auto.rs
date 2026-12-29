//! MEMBER-TOKEN-064 (0.6.4 rc.3; owner 2026-12-20): the member token is made and kept current
//! with no member action once identity reports the member verified and paid (owner 2026-12-20:
//! paid and verified members only; identity gates the registration and the mint relay on a paid
//! core-membership order). KYC stays optional in onboarding and for buying: this runs in the
//! background and never holds the rest of onboarding.
//!
//! **One call.** [`membership_auto_step`] (no arguments, idempotent) reads where the member stands
//! and takes at most ONE step, then answers a [`MemberTokenProgress`] with the phase, one plain
//! sentence, and when to call again. The webview's scheduler (`src/identity/memberTokenAuto.ts`)
//! calls it on that clock; onboarding starts the scheduler once after sign-in.
//!
//! **Holder.** The token is minted to the member's post-quantum account (lead D1: the PQAccount is
//! holder and payee everywhere), never to the device wallet.
//!
//! **What signs.** Nothing here. The only member approval in the whole path is the PQAccount's
//! identity binding (`membership_pq_bind_*`, a SignatureCeremony, Rule 3), made at onboarding and
//! needing no KYC; this step reports [`Phase::NeedsBindApproval`] until it is done. After that:
//! 1. Core makes the membership identity (sealed seed) and registers its public commitment
//!    (`POST /membership/stark/commitment`, KYC-gated by identity).
//! 2. Once identity's attestor has it on chain, Core proves membership on this device (the secret
//!    never leaves it) and hands the finished `MemberSBTv2.mint(account, proof, attestor)` call to
//!    identity's relay (`POST /membership/stark/relay`), whose attestor account sends it,
//!    sponsored. `mint` is permissionless and the proof binds `to`, so relaying moves no authority
//!    and the member signs nothing.
//! 3. Within [`REPROVE_WINDOW_SECS`] of `attestedUntil` Core proves again against the token's
//!    bound attestor and relays `reprove(tokenId, proof)` (R9), so the token does not lapse.
//!
//! If identity has no relay route (404, 405, or the attestor is unconfigured), the step reports
//! [`Phase::NeedsMintApproval`]: the member's existing HIC-1 mint card (Wallet, Identity) still
//! works, from the member's own account.
//!
//! **Known limit (R9).** On TOK1B, citrate-chain's transaction-size rule
//! (`core/consensus/src/tx_size.rs`) admits only the wrapped MINT over 128 KiB, and a STARK
//! re-proof is about 600 KB, so a relayed re-proof is refused until a chain release admits it.
//! Core keeps trying once a day and says so in the progress sentence; it never claims a re-proof
//! that did not land.
//!
//! **Data sources (Rule 7).** The active network profile (`starkMembership`, `pqAccounts`); the
//! signed-in session (`AuthManager::status`); the unlocked wallet's address and the sealed member
//! key's public key hash (the account address); the identity API for the signed-in member
//! (`GET /aa/pq-account` binding, `GET /membership/standing` KYC standing,
//! `GET|POST /membership/stark/commitment`, `POST /membership/stark/relay`); the chain through the
//! active profile's checked RPC (`MemberSBTv2.memberOf(account)`, `attestorOf(tokenId)`, the
//! registry and verifier reads inside the prover); the bundler's `eth_getUserOperationReceipt` for
//! a relayed operation.

use std::sync::Mutex;

use serde::Serialize;
use serde_json::{json, Value};

use super::aa_client::{AaClient, OpStanding, UreqPost};
use super::membership_pq_mint::{binding_state, stack_net_profile, wallet_address, with_keys};
use super::membership_standing::{read_standing, standing_path, Kyc};
use super::membership_stark::{self, PathError, ProgressEvent, ProveError, PROGRESS_EVENT};
use super::membership_stark_register::{self as register, RegistrationState, COMMITMENT_PATH};
use super::pq_account_binding::BindState;
use super::pq_member_account::member_account;
use crate::oidc::{AuthError, CodedError, CodedResult};
use crate::rpc::{RpcClient, RpcTransport};

/// identity's relay route (citrate-identity `src/attestor/stark-relay.ts`).
pub const RELAY_PATH: &str = "/membership/stark/relay";
/// Re-prove when the attestation ends within this many seconds (it lasts 30 days on TOK1B).
pub const REPROVE_WINDOW_SECS: u64 = 7 * 86_400;
/// After a refused re-proof, wait this long before the next try.
pub const REPROVE_RETRY_SECS: u64 = 86_400;
/// After a re-proof refusal that will not clear without a release or chain-rule change (size,
/// `would_revert`, etc.), hold a week so Core does not burn minutes of CPU proving every day
/// (#1973).
pub const REPROVE_PERMANENT_REFUSAL_HOLD_SECS: u64 = 7 * 86_400;
/// A live token is looked at again at least this often (a revocation shows within half a day).
pub const LIVE_RECHECK_SECS: u64 = 12 * 3_600;
/// A relayed operation with no receipt after this long is forgotten; the chain decides next.
pub const IN_FLIGHT_FORGET_SECS: u64 = 30 * 60;
/// UI-RECONCILE-066: while a relay hold lasts (up to 6 h), the step still comes back this often.
/// Its first read is the cheap `memberOf(account)`, so a token minted meanwhile (the member's own
/// mint card, a late relay) shows within two minutes; the relay itself waits for the hold to end.
pub const HELD_CHAIN_RECHECK_SECS: u64 = 90;

/// Relay refusal codes for a re-proof that will not clear on a next-day retry without a new Core
/// release or a chain/relay rule change (#1973).
pub fn is_persistent_reprove_refusal(code: &str) -> bool {
    matches!(
        code,
        "would_revert"
            | "body_too_large"
            | "over_gas_cap"
            | "invalid_calldata"
            | "invalid_request"
            | "http_413"
    )
}

/// MemberSBTv2 status words (citrate-chain `MemberSBTv2.STATUS_*`).
const STATUS_ACTIVE: u8 = 1;
const STATUS_SUSPENDED: u8 = 2;
const STATUS_LAPSED: u8 = 3;

// ------------------------------------------------------------------------------ wire types

/// Where the member token stands (snake_case on the wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// This network has no STARK membership or no account service.
    NotAvailable,
    SignedOut,
    WalletLocked,
    /// The one member approval: register the member account with the identity (no KYC needed).
    NeedsBindApproval,
    /// Waiting for a paid membership order (owner 2026-12-20: paid and verified members only;
    /// identity checks core-membership). Background only, like the KYC wait.
    WaitingForPayment,
    /// Waiting for identity to report the member verified (KYC is optional; this only waits).
    WaitingForKyc,
    /// Registering the membership commitment with identity.
    Registering,
    /// Registered; waiting for identity's attestor to put it on chain.
    WaitingForNetwork,
    Proving,
    /// The relayed mint is on its way.
    Minting,
    /// identity cannot relay here: the member's own mint card (HIC-1) is the way.
    NeedsMintApproval,
    Live,
    Reproving,
    /// The attestation ended; Core re-proves to restore it.
    Lapsed,
    /// The token or the membership registration was revoked.
    Revoked,
    Error,
}

/// What the scheduler and the onboarding card are told. Public values only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberTokenProgress {
    pub phase: Phase,
    /// One plain sentence for the member.
    pub message: String,
    /// identity's KYC standing word (`verified`, `pending`, ...) when it was read.
    pub kyc: Option<String>,
    /// The member's post-quantum account, `0x` + 40 hex.
    pub account: Option<String>,
    /// The token id (decimal) once minted.
    pub token_id: Option<String>,
    /// Unix seconds when the current attestation ends (0 = none bound).
    pub attested_until: Option<u64>,
    /// Call [`membership_auto_step`] again after this many seconds.
    pub next_check_secs: u64,
    /// The service's own code or text, for "Details for support" (never shown as the sentence).
    pub detail: Option<String>,
}

impl MemberTokenProgress {
    fn new(phase: Phase, message: impl Into<String>, next_check_secs: u64) -> Self {
        MemberTokenProgress {
            phase,
            message: message.into(),
            kyc: None,
            account: None,
            token_id: None,
            attested_until: None,
            next_check_secs,
            detail: None,
        }
    }
    fn detail(mut self, d: impl Into<String>) -> Self {
        self.detail = Some(d.into());
        self
    }
}

// ------------------------------------------------------------------------------ chain reads

/// `memberOf(account)`: token id word, status, attestation end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenView {
    pub id: [u8; 32],
    pub status: u8,
    pub until: u64,
}

fn selector(sig: &str) -> [u8; 4] {
    use sha3::{Digest as _, Keccak256};
    let h = Keccak256::digest(sig.as_bytes());
    [h[0], h[1], h[2], h[3]]
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

/// The three words `memberOf` returns; `None` when the token id is zero (no token).
pub fn decode_member_of(out: &[u8]) -> Result<Option<TokenView>, String> {
    let word = |i: usize| -> Result<[u8; 32], String> {
        out.get(32 * i..32 * i + 32)
            .and_then(|w| <[u8; 32]>::try_from(w).ok())
            .ok_or_else(|| {
                "the membership contract did not answer memberOf (is it deployed on this network?)"
                    .to_string()
            })
    };
    let id = word(0)?;
    if id.iter().all(|&b| b == 0) {
        return Ok(None);
    }
    let st = word(1)?;
    let until = word(2)?;
    if st[..31].iter().any(|&b| b != 0) || until[..24].iter().any(|&b| b != 0) {
        return Err("the membership contract's memberOf answer is out of range".into());
    }
    let mut u = [0u8; 8];
    u.copy_from_slice(&until[24..]);
    Ok(Some(TokenView {
        id,
        status: st[31],
        until: u64::from_be_bytes(u),
    }))
}

fn read_token<T: RpcTransport>(
    rpc: &RpcClient<T>,
    mint_contract: &str,
    account: &[u8; 20],
) -> Result<Option<TokenView>, String> {
    let mut d = selector("memberOf(address)").to_vec();
    d.extend_from_slice(&[0u8; 12]);
    d.extend_from_slice(account);
    let out = rpc
        .eth_call(json!({ "to": mint_contract, "data": hex0x(&d) }))
        .map_err(|e| format!("could not read the member token from the chain: {e}"))?;
    decode_member_of(&out)
}

fn read_attestor_of<T: RpcTransport>(
    rpc: &RpcClient<T>,
    mint_contract: &str,
    token_id: &[u8; 32],
) -> Result<[u8; 20], String> {
    let mut d = selector("attestorOf(uint256)").to_vec();
    d.extend_from_slice(token_id);
    let out = rpc
        .eth_call(json!({ "to": mint_contract, "data": hex0x(&d) }))
        .map_err(|e| format!("could not read the token's attestor from the chain: {e}"))?;
    let w = out
        .get(..32)
        .ok_or_else(|| "the membership contract did not answer attestorOf".to_string())?;
    if w[..12].iter().any(|&b| b != 0) || w[12..].iter().all(|&b| b == 0) {
        return Err("the token has no attestor bound".into());
    }
    let mut a = [0u8; 20];
    a.copy_from_slice(&w[12..]);
    Ok(a)
}

/// The token id as a decimal string (u256, big endian).
pub fn decimal(id: &[u8; 32]) -> String {
    let mut digits = vec![0u8]; // little-endian base-10
    for &byte in id {
        let mut carry = byte as u32;
        for d in digits.iter_mut() {
            let v = (*d as u32) * 256 + carry;
            *d = (v % 10) as u8;
            carry = v / 10;
        }
        while carry > 0 {
            digits.push((carry % 10) as u8);
            carry /= 10;
        }
    }
    digits.iter().rev().map(|d| char::from(b'0' + d)).collect()
}

// ------------------------------------------------------------------------------ the rules

/// What a token on chain asks for now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenStep {
    /// Live; look again after this many seconds.
    Live { recheck_in: u64 },
    /// Re-prove now (`lapsed` when the attestation already ended).
    Reprove { lapsed: bool },
    /// Suspended by the slasher, or a status this version does not know.
    Revoked,
}

pub fn token_step(t: &TokenView, now: u64) -> TokenStep {
    match t.status {
        STATUS_ACTIVE | STATUS_LAPSED => {
            let due = t.until.saturating_sub(REPROVE_WINDOW_SECS);
            if t.status == STATUS_ACTIVE && now < due {
                TokenStep::Live {
                    recheck_in: (due - now).clamp(60, LIVE_RECHECK_SECS),
                }
            } else {
                TokenStep::Reprove {
                    lapsed: now >= t.until || t.status == STATUS_LAPSED,
                }
            }
        }
        STATUS_SUSPENDED => TokenStep::Revoked,
        _ => TokenStep::Revoked,
    }
}

/// identity's answer to a relay request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayOutcome {
    /// Sent: the attestor's UserOperation hash.
    Sent([u8; 32]),
    /// This identity cannot relay (no route, or the attestor is not configured).
    Unavailable(String),
    /// The attestor is starting; ask again soon.
    Starting,
    /// identity's KYC gate refused (the code).
    NotVerified(String),
    /// identity found no paid membership order for the member.
    NotPaid,
    /// identity holds no binding for this account.
    NotBound,
    /// identity or the chain refused this call (the code); asking again later may help.
    Refused(String),
    /// No clear answer (a timeout or a lost connection): it may have been sent.
    Unknown(String),
    SignedOut,
}

const GATE_CODES: [&str; 5] = [
    "kyc_not_verified",
    "kyc_expired",
    "not_adult",
    "no_person",
    "person_revoked",
];

pub fn read_relay(got: CodedResult<String>) -> RelayOutcome {
    match got {
        Ok(body) => {
            let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            match v["userOpHash"]
                .as_str()
                .and_then(|h| h.strip_prefix("0x"))
                .and_then(|h| hex::decode(h).ok())
                .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
            {
                Some(h) => RelayOutcome::Sent(h),
                None => RelayOutcome::Unknown("relay answered without an operation hash".into()),
            }
        }
        Err(CodedError { error, code }) => {
            let c = code.unwrap_or_default();
            match error {
                AuthError::NotSignedIn | AuthError::Unauthorized => RelayOutcome::SignedOut,
                AuthError::Rejected(404 | 405) => {
                    RelayOutcome::Unavailable(format!("relay_route_missing {c}"))
                }
                AuthError::Rejected(503) if c == "stark_attestor_starting" => {
                    RelayOutcome::Starting
                }
                AuthError::Rejected(503) if c == "stark_attestor_unconfigured" => {
                    RelayOutcome::Unavailable(c)
                }
                AuthError::Rejected(403) if GATE_CODES.contains(&c.as_str()) => {
                    RelayOutcome::NotVerified(c)
                }
                AuthError::Rejected(409) if c == "account_not_bound" => RelayOutcome::NotBound,
                AuthError::Rejected(403) if c == "membership_not_paid" => RelayOutcome::NotPaid,
                AuthError::Rejected(s) => {
                    RelayOutcome::Refused(if c.is_empty() { format!("http_{s}") } else { c })
                }
                AuthError::Network | AuthError::Timeout | AuthError::Unavailable => {
                    RelayOutcome::Unknown(format!("{error:?}"))
                }
                other => RelayOutcome::Refused(format!("{other:?}")),
            }
        }
    }
}

/// The relay body: the kind and the finished call, nothing else.
pub fn relay_body(kind: OpKindWire, calldata: &[u8]) -> String {
    json!({ "kind": kind.as_str(), "calldata": hex0x(calldata) }).to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKindWire {
    Mint,
    Reprove,
}

impl OpKindWire {
    pub fn as_str(self) -> &'static str {
        match self {
            OpKindWire::Mint => "mint",
            OpKindWire::Reprove => "reprove",
        }
    }
}

fn kyc_word(k: Kyc) -> &'static str {
    match k {
        Kyc::NotStarted => "not_started",
        Kyc::Started => "started",
        Kyc::Pending => "pending",
        Kyc::NeedsReview => "needs_review",
        Kyc::Rejected => "rejected",
        Kyc::Revoked => "revoked",
        Kyc::Expired => "kyc_expired",
        Kyc::NotAdult => "not_adult",
        Kyc::NoPerson => "no_person",
        Kyc::PersonRevoked => "person_revoked",
        Kyc::Verified => "verified",
        Kyc::Unknown => "unknown",
    }
}

fn waiting_for_kyc(k: Kyc) -> MemberTokenProgress {
    let msg = match k {
        Kyc::NotStarted | Kyc::Unknown => "Your member token is made for you once your ID is verified. Verifying is optional; everything else works now.",
        Kyc::Started | Kyc::Pending => "Your ID check is in progress. Your member token is made for you as soon as it is verified.",
        Kyc::NeedsReview => "Your ID check is waiting for a person to review it. Your member token is made for you once it is verified.",
        Kyc::Expired => "Your ID verification has expired. Verify again to keep your member token current.",
        _ => "Your ID is not verified, so the member token cannot be made. Open Verify ID for the next step.",
    };
    let next = match k {
        Kyc::Started | Kyc::Pending | Kyc::NeedsReview => 60,
        _ => 300,
    };
    let mut p = MemberTokenProgress::new(Phase::WaitingForKyc, msg, next);
    p.kyc = Some(kyc_word(k).into());
    p
}

/// The member's payment as identity's standing says it (`payment`, MEMBER-TOKEN-064).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payment {
    Paid,
    NotPaid,
    /// Not said (an older identity, core-membership did not answer): identity's own gates decide.
    Unknown,
}

pub fn read_payment(body: &str) -> Payment {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    match v["payment"].as_str() {
        Some("paid") => Payment::Paid,
        Some("not_paid") => Payment::NotPaid,
        _ => Payment::Unknown,
    }
}

/// The member token registration as identity's standing says it (`registration`, MEMBER-TOKEN-064).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    None,
    Active,
    /// Removed: the money was returned (refund, chargeback, SLA refund) or the verified person
    /// was revoked. A revoked leaf never comes back for this member account, so no re-proof can
    /// restore the token.
    Revoked,
    /// Not said (an older identity, or its store could not be read).
    Unknown,
}

pub fn read_registration(body: &str) -> Registration {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    match v["registration"].as_str() {
        Some("none") => Registration::None,
        Some("active") => Registration::Active,
        Some("revoked") => Registration::Revoked,
        _ => Registration::Unknown,
    }
}

/// PROVE-066: how soon Core asks again when identity's path did not check out against the chain
/// (a stale root clears with identity's next read, an unposted one with the attestor's post).
pub const NOT_CONFIRMED_RETRY_SECS: u64 = 120;

/// PROVE-066: identity's path did not check out against the chain. The member reads
/// [`membership_stark::NOT_CONFIRMED`]; the reason code goes to "Details for support". Nothing was
/// proved or sent; the next step tries again.
pub fn not_confirmed(kind: OpKindWire, lapsed: bool, e: &PathError) -> MemberTokenProgress {
    let phase = match (kind, lapsed) {
        (OpKindWire::Mint, _) => Phase::WaitingForNetwork,
        (OpKindWire::Reprove, true) => Phase::Lapsed,
        (OpKindWire::Reprove, false) => Phase::Reproving,
    };
    MemberTokenProgress::new(
        phase,
        membership_stark::NOT_CONFIRMED,
        NOT_CONFIRMED_RETRY_SECS,
    )
    .detail(e.code())
}

/// How long Core waits before looking again at a token whose registration was revoked: a
/// re-proof cannot succeed, so Core stops trying and only looks in case support restores it.
pub const REVOKED_RECHECK_SECS: u64 = 7 * 86_400;

/// Before a re-proof (owner 2026-12-20, option 1(a)): a revoked registration ends the token on
/// this account (stop retrying, say so plainly); an unpaid member's token pauses until they pay
/// (identity and the sponsor refuse the re-proof anyway, so no proof is made). Otherwise `None`.
pub fn reprove_gate(
    registration: Registration,
    payment: Payment,
    lapsed: bool,
) -> Option<MemberTokenProgress> {
    if registration == Registration::Revoked {
        return Some(MemberTokenProgress::new(
            Phase::Revoked,
            "Your member token has ended and cannot be renewed on this member account, because your membership payment was returned or your verified ID record changed. Core has stopped trying. Contact support for the next step.",
            REVOKED_RECHECK_SECS,
        ));
    }
    if payment == Payment::NotPaid {
        let mut p = waiting_for_payment();
        p.message = if lapsed {
            "Your member token paused because your membership is not paid. Renew your membership and Core renews your token for you.".into()
        } else {
            "Your member token needs its monthly renewal, which needs a paid membership. Renew your membership and Core renews your token for you.".into()
        };
        if lapsed {
            p.phase = Phase::Lapsed;
        }
        p.next_check_secs = 300;
        return Some(p);
    }
    None
}

fn waiting_for_payment() -> MemberTokenProgress {
    MemberTokenProgress::new(
        Phase::WaitingForPayment,
        "Your member token is made once your membership is paid. Buying does not need ID verification.",
        60,
    )
}

/// The step after identity's registration answer, for a member with no token yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegStep {
    Register,
    Wait(MemberTokenProgress),
    Prove { attestor: [u8; 20] },
}

pub fn registration_step(v: &register::RegistrationView) -> Result<RegStep, String> {
    Ok(match v.state {
        RegistrationState::None => RegStep::Register,
        RegistrationState::Queued => RegStep::Wait(MemberTokenProgress::new(
            Phase::WaitingForNetwork,
            "Your membership is registered. Citrate's attestor adds it to the network within about ten minutes; then your token is made.",
            60,
        )),
        RegistrationState::Revoked => RegStep::Wait(MemberTokenProgress::new(
            Phase::Revoked,
            "Your membership registration was removed because your verified ID record changed. Verify your ID again to continue.",
            3_600,
        )),
        RegistrationState::Elsewhere => RegStep::Wait(MemberTokenProgress::new(
            Phase::Error,
            "Your membership is registered from another device or an earlier install, so this device cannot make your token. Use that device, or contact support to move it.",
            6 * 3_600,
        )),
        RegistrationState::Committed if !v.mint_ready => RegStep::Wait(MemberTokenProgress::new(
            Phase::WaitingForKyc,
            "Your membership is on the network, but identity does not show a current ID verification. Your token is made once it does.",
            300,
        )),
        RegistrationState::Committed => {
            let a = v
                .attestor
                .as_deref()
                .ok_or_else(|| "identity named no attestor for your membership".to_string())?;
            RegStep::Prove {
                attestor: membership_stark::parse_addr(a)?,
            }
        }
    })
}

// ------------------------------------------------------------------------------ in-memory book

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InFlight {
    kind: OpKindWire,
    /// `None` when identity's answer was lost (it may have been sent).
    hash: Option<[u8; 32]>,
    sent_at: u64,
    /// For a re-proof: the attestation end before it (done once it moves).
    until_before: u64,
}

#[derive(Debug, Default)]
struct Book {
    in_flight: Option<InFlight>,
    /// No relay before this time (unix seconds), with the answer to give meanwhile.
    hold_until: u64,
    held: Option<MemberTokenProgress>,
    last: Option<MemberTokenProgress>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);
/// One step at a time in this process (a proof takes minutes).
static STEP: Mutex<()> = Mutex::new(());

fn with_book<T>(f: impl FnOnce(&mut Book) -> T) -> Result<T, String> {
    let mut g = BOOK
        .lock()
        .map_err(|_| "member token state lock poisoned".to_string())?;
    Ok(f(g.get_or_insert_with(Book::default)))
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Whether an in-flight relay is finished, given the token now on chain.
fn in_flight_settled(f: &InFlight, token: Option<&TokenView>, now: u64) -> bool {
    match (f.kind, token) {
        (OpKindWire::Mint, Some(_)) => true,
        (OpKindWire::Reprove, Some(t)) if t.until > f.until_before => true,
        _ => now.saturating_sub(f.sent_at) >= IN_FLIGHT_FORGET_SECS,
    }
}

/// What the bundler says about a relayed operation, as a hold: `Some(progress)` while it is
/// still on its way, `None` when it is over (in a block or dropped).
fn in_flight_progress(standing: &OpStanding, kind: OpKindWire) -> Option<MemberTokenProgress> {
    let (phase, msg) = match kind {
        OpKindWire::Mint => (Phase::Minting, "Citrate's service sent your member token to the network. It appears within a few minutes."),
        OpKindWire::Reprove => (Phase::Reproving, "Citrate's service sent your membership renewal to the network."),
    };
    match standing {
        OpStanding::Waiting | OpStanding::NoRecord { .. } | OpStanding::Unexplained { .. } => {
            Some(MemberTokenProgress::new(phase, msg, 30))
        }
        OpStanding::SendRefused { detail, .. } => {
            Some(MemberTokenProgress::new(phase, msg, 60).detail(detail.clone()))
        }
        OpStanding::Included(_) | OpStanding::Dropped { .. } => None,
    }
}

// ------------------------------------------------------------------------------ the step

/// Identity reads for the signed-in member.
fn auth(app: &tauri::AppHandle) -> Result<tauri::State<'_, crate::oidc::AuthState>, String> {
    tauri::Manager::try_state::<crate::oidc::AuthState>(app)
        .ok_or_else(|| "internal: managed state unavailable".to_string())
}

fn signed_out() -> MemberTokenProgress {
    MemberTokenProgress::new(
        Phase::SignedOut,
        "Sign in to Citrate so Core can make your member token.",
        60,
    )
}

/// One step. Every early answer is a [`MemberTokenProgress`]; an `Err` is a fault Core could not
/// classify (said as [`Phase::Error`] by the command).
fn step(app: &tauri::AppHandle) -> Result<MemberTokenProgress, String> {
    let now = now_secs();
    let (stack, net, profile) = match stack_net_profile() {
        Ok(x) => x,
        Err(e) => return Ok(MemberTokenProgress::new(Phase::NotAvailable, e, 6 * 3_600)),
    };
    let auth = auth(app)?;
    if auth.0.status().sub.is_none() {
        return Ok(signed_out());
    }
    let wallet = match wallet_address(app) {
        Ok(w) => w,
        Err(_) => {
            return Ok(MemberTokenProgress::new(
                Phase::WalletLocked,
                "Unlock your wallet so Core can continue with your member token.",
                30,
            ))
        }
    };
    let key = with_keys(app, |s| s.open_or_create())?;
    let account = member_account(&stack, key.public_key_hash(), wallet)?;
    drop(key);
    let account_hex = hex0x(&account.address);
    let with_account = |mut p: MemberTokenProgress| {
        p.account = Some(account_hex.clone());
        p
    };

    let rpc = membership_stark::chain_rpc(profile)?;
    let token = read_token(&rpc, &net.mint_contract, &account.address)?;

    // A relayed operation still on its way answers first.
    let flying = with_book(|b| b.in_flight)?;
    if let Some(f) = flying {
        if in_flight_settled(&f, token.as_ref(), now) {
            with_book(|b| b.in_flight = None)?;
        } else if let Some(h) = f.hash {
            let bundler = AaClient::bundler(UreqPost, &stack);
            match bundler.standing(&h) {
                Ok(s) => match in_flight_progress(&s, f.kind) {
                    Some(p) => return Ok(with_account(p)),
                    None => with_book(|b| b.in_flight = None)?,
                },
                Err(e) => {
                    return Ok(with_account(
                        MemberTokenProgress::new(
                            if f.kind == OpKindWire::Mint {
                                Phase::Minting
                            } else {
                                Phase::Reproving
                            },
                            "Your member token is on its way; Core is checking on it.",
                            60,
                        )
                        .detail(e.detail()),
                    ))
                }
            }
        } else {
            return Ok(with_account(MemberTokenProgress::new(
                if f.kind == OpKindWire::Mint { Phase::Minting } else { Phase::Reproving },
                "Citrate's service may have sent your member token; Core is waiting for the network to show it.",
                120,
            )));
        }
    }

    if let Some(t) = &token {
        let tp = |mut p: MemberTokenProgress| {
            p.token_id = Some(decimal(&t.id));
            p.attested_until = Some(t.until);
            with_account(p)
        };
        match token_step(t, now) {
            TokenStep::Live { recheck_in } => {
                return Ok(tp(MemberTokenProgress::new(
                    Phase::Live,
                    "Your member token is live. Core keeps it current for you.",
                    recheck_in,
                )))
            }
            TokenStep::Revoked => return Ok(tp(MemberTokenProgress::new(
                Phase::Revoked,
                "Your member token is suspended on the network. Contact support for the next step.",
                LIVE_RECHECK_SECS,
            ))),
            TokenStep::Reprove { lapsed } => {
                if let Some(held) = held_answer(now)? {
                    return Ok(tp(held));
                }
                return reprove(app, &rpc, &net, &auth, t, lapsed, now).map(tp);
            }
        }
    }

    // No token yet. A relay hold answers first (UI-RECONCILE-066): the memberOf read above is all a
    // held tick costs, and it comes back within HELD_CHAIN_RECHECK_SECS.
    if let Some(held) = held_answer(now)? {
        return Ok(with_account(held));
    }
    // The binding (no KYC needed), then the KYC wait, then register, prove, relay.
    if binding_state(app, &account, stack.chain_id)? == BindState::Unbound {
        return Ok(with_account(MemberTokenProgress::new(
            Phase::NeedsBindApproval,
            "Approve linking your member account to your Citrate identity. It is the only approval your member token needs.",
            20,
        )));
    }
    let got = auth
        .0
        .get_json_from_authority(&standing_path(Some(&account.address)));
    let payment = got.as_deref().map(read_payment).unwrap_or(Payment::Unknown);
    let (signed_in, kyc, _) = read_standing(got);
    if !signed_in {
        return Ok(signed_out());
    }
    // Paid and verified only (owner 2026-12-20). Payment first: buying needs no KYC.
    if payment == Payment::NotPaid {
        let mut p = with_account(waiting_for_payment());
        p.kyc = Some(kyc_word(kyc).into());
        return Ok(p);
    }
    if kyc != Kyc::Verified {
        return Ok(with_account(waiting_for_kyc(kyc)));
    }
    let mut id = membership_stark::identity_with_app(app)?;
    if id.commitment.is_none() {
        id = membership_stark::create_identity_with_app(app)?;
    }
    let commitment = id.commitment.as_deref();
    // PROVE-066: the same answer carries identity's path for the proof below (one read).
    let mut answer: Option<String> = None;
    let view = match register::status_coded(commitment, |p| {
        let got = auth.0.get_json_from_authority_coded(p);
        if let Ok(body) = &got {
            answer = Some(body.clone());
        }
        got
    }) {
        Ok(v) => v,
        Err(r) if r.stop == Some(register::Stop::SignIn) => return Ok(signed_out()),
        Err(r) => {
            return Ok(with_account(MemberTokenProgress::new(
                Phase::Error,
                r.message,
                300,
            )))
        }
    };
    let kyc_p = |p: MemberTokenProgress| {
        let mut p = with_account(p);
        p.kyc = Some("verified".into());
        p
    };
    match registration_step(&view)? {
        RegStep::Wait(p) => Ok(kyc_p(p)),
        RegStep::Register => {
            match register::register_coded(commitment, |path, body| {
                debug_assert_eq!(path, COMMITMENT_PATH);
                auth.0.post_json_to_authority_coded(path, body)
            }) {
                Ok(_) => Ok(kyc_p(MemberTokenProgress::new(
                    Phase::Registering,
                    "Your membership is registered. Citrate's attestor adds it to the network within about ten minutes; then your token is made.",
                    60,
                ))),
                Err(r) if r.stop == Some(register::Stop::SignIn) => Ok(signed_out()),
                Err(r) => Ok(kyc_p(MemberTokenProgress::new(Phase::Error, r.message, 600))),
            }
        }
        RegStep::Prove { attestor } => {
            let emitter = app.clone();
            let mut on_stage = move |stage| {
                use tauri::Emitter;
                let _ = emitter.emit(PROGRESS_EVENT, ProgressEvent { stage });
            };
            let hint = answer
                .ok_or_else(|| {
                    ProveError::Failed(
                        "internal: identity's registration answer was not kept".into(),
                    )
                })
                .and_then(|body| membership_stark::hint_from_identity(Ok(body)));
            let proved = hint.and_then(|hint| {
                membership_stark::prove_with_app(
                    app,
                    &rpc,
                    &net,
                    &attestor,
                    &hint,
                    &account.address,
                    &mut on_stage,
                )
            });
            let (calldata, _proof) = match proved {
                Ok(x) => x,
                Err(ProveError::NotConfirmed(e)) => {
                    return Ok(kyc_p(not_confirmed(OpKindWire::Mint, false, &e)))
                }
                Err(ProveError::Failed(e)) => return Err(e),
            };
            let outcome = read_relay(auth.0.post_json_to_authority_coded(
                RELAY_PATH,
                &relay_body(OpKindWire::Mint, &calldata),
            ));
            Ok(kyc_p(after_relay(outcome, OpKindWire::Mint, 0, now)?))
        }
    }
}

/// When the scheduler should call again during a hold ending at `hold_until`: when it ends if that
/// is sooner, else within [`HELD_CHAIN_RECHECK_SECS`] (the chain is read again then), never faster
/// than 30 s.
pub fn held_recheck_secs(hold_until: u64, now: u64) -> u64 {
    hold_until
        .saturating_sub(now)
        .clamp(30, HELD_CHAIN_RECHECK_SECS)
}

/// The held answer, while the hold lasts (pure).
fn held_view(
    hold_until: u64,
    held: Option<&MemberTokenProgress>,
    now: u64,
) -> Option<MemberTokenProgress> {
    if now >= hold_until {
        return None;
    }
    held.cloned().map(|mut p| {
        p.next_check_secs = held_recheck_secs(hold_until, now);
        p
    })
}

/// The hold set after a refused relay, while it lasts.
fn held_answer(now: u64) -> Result<Option<MemberTokenProgress>, String> {
    with_book(|b| held_view(b.hold_until, b.held.as_ref(), now))
}

fn hold(until: u64, p: MemberTokenProgress) -> Result<MemberTokenProgress, String> {
    with_book(|b| {
        b.hold_until = until;
        b.held = Some(p.clone());
    })?;
    Ok(p)
}

/// Record a relay's outcome and say it.
fn after_relay(
    outcome: RelayOutcome,
    kind: OpKindWire,
    until_before: u64,
    now: u64,
) -> Result<MemberTokenProgress, String> {
    let (flying_phase, retry_secs) = match kind {
        OpKindWire::Mint => (Phase::Minting, 3_600),
        OpKindWire::Reprove => (Phase::Reproving, REPROVE_RETRY_SECS),
    };
    match outcome {
        RelayOutcome::Sent(h) => {
            with_book(|b| {
                b.in_flight = Some(InFlight { kind, hash: Some(h), sent_at: now, until_before })
            })?;
            Ok(MemberTokenProgress::new(
                flying_phase,
                match kind {
                    OpKindWire::Mint => "Citrate's service sent your member token to the network. It appears within a few minutes.",
                    OpKindWire::Reprove => "Citrate's service sent your membership renewal to the network.",
                },
                30,
            ))
        }
        RelayOutcome::Unknown(d) => {
            with_book(|b| {
                b.in_flight = Some(InFlight { kind, hash: None, sent_at: now, until_before })
            })?;
            Ok(MemberTokenProgress::new(
                flying_phase,
                "Citrate's service may have sent your member token; Core is waiting for the network to show it.",
                120,
            )
            .detail(d))
        }
        RelayOutcome::SignedOut => Ok(signed_out()),
        RelayOutcome::NotBound => Ok(MemberTokenProgress::new(
            Phase::NeedsBindApproval,
            "Approve linking your member account to your Citrate identity. It is the only approval your member token needs.",
            20,
        )),
        RelayOutcome::NotVerified(c) => hold(
            now + 300,
            MemberTokenProgress::new(
                Phase::WaitingForKyc,
                "Citrate's identity service does not show a current ID verification right now. Core tries again shortly.",
                300,
            )
            .detail(c),
        ),
        RelayOutcome::NotPaid => hold(now + 120, waiting_for_payment()),
        RelayOutcome::Starting => Ok(MemberTokenProgress::new(
            flying_phase,
            "Citrate's service is starting. Core tries again in a couple of minutes.",
            120,
        )),
        RelayOutcome::Unavailable(d) => match kind {
            OpKindWire::Mint => hold(
                now + 6 * 3_600,
                MemberTokenProgress::new(
                    Phase::NeedsMintApproval,
                    "Citrate's service cannot send your member token on this network yet. Open Wallet, Identity to approve the mint yourself; the sponsor still pays.",
                    6 * 3_600,
                )
                .detail(d),
            ),
            OpKindWire::Reprove => hold(
                now + REPROVE_RETRY_SECS,
                MemberTokenProgress::new(
                    Phase::Reproving,
                    "Citrate's service cannot renew memberships on this network yet. Core tries again tomorrow.",
                    REPROVE_RETRY_SECS,
                )
                .detail(d),
            ),
        },
        RelayOutcome::Refused(c) => {
            let (hold_secs, msg) = refused_hold(kind, &c, retry_secs);
            hold(
                now + hold_secs,
                MemberTokenProgress::new(Phase::Error, msg, hold_secs).detail(c),
            )
        }
    }
}

/// Hold duration and plain member sentence for a relay refusal (`after_relay`). Persistent
/// re-proof refusals hold for [`REPROVE_PERMANENT_REFUSAL_HOLD_SECS`] so Core does not burn a
/// daily STARK proof for nothing (#1973).
fn refused_hold(kind: OpKindWire, code: &str, retry_secs: u64) -> (u64, &'static str) {
    match kind {
        OpKindWire::Mint => (
            retry_secs,
            "Citrate's service could not send your member token this time. Core tries again in an hour.",
        ),
        OpKindWire::Reprove if is_persistent_reprove_refusal(code) => (
            REPROVE_PERMANENT_REFUSAL_HOLD_SECS,
            "The network did not accept your membership renewal. Update Citrate Core if one is available; Core checks again later.",
        ),
        OpKindWire::Reprove => (
            retry_secs,
            "The network did not accept your membership renewal this time. Core tries again tomorrow.",
        ),
    }
}

fn reprove<T: RpcTransport>(
    app: &tauri::AppHandle,
    rpc: &RpcClient<T>,
    net: &crate::network_profile::StarkMembership,
    auth: &tauri::State<'_, crate::oidc::AuthState>,
    t: &TokenView,
    lapsed: bool,
    now: u64,
) -> Result<MemberTokenProgress, String> {
    let got = auth.0.get_json_from_authority(&standing_path(None));
    let registration = got
        .as_deref()
        .map(read_registration)
        .unwrap_or(Registration::Unknown);
    let payment = got.as_deref().map(read_payment).unwrap_or(Payment::Unknown);
    let (signed_in, kyc, _) = read_standing(got);
    if !signed_in {
        return Ok(signed_out());
    }
    if let Some(mut p) = reprove_gate(registration, payment, lapsed) {
        p.kyc = Some(kyc_word(kyc).into());
        return Ok(p);
    }
    if kyc != Kyc::Verified {
        let mut p = waiting_for_kyc(kyc);
        p.phase = if lapsed {
            Phase::Lapsed
        } else {
            Phase::WaitingForKyc
        };
        p.message = if lapsed {
            "Your member token paused because its monthly check ended. Verify your ID again and Core renews it for you.".into()
        } else {
            "Your member token needs its monthly renewal, which needs a current ID verification. Verify your ID again and Core renews it for you.".into()
        };
        return Ok(p);
    }
    let attestor = read_attestor_of(rpc, &net.mint_contract, &t.id)?;
    let emitter = app.clone();
    let mut on_stage = move |stage| {
        use tauri::Emitter;
        let _ = emitter.emit(PROGRESS_EVENT, ProgressEvent { stage });
    };
    // PROVE-066: the same path as the mint: identity's, checked against the chain.
    let proved =
        membership_stark::hint_from_identity(auth.0.get_json_from_authority_coded(COMMITMENT_PATH))
            .and_then(|hint| {
                membership_stark::prove_reproof_with_app(
                    app,
                    rpc,
                    net,
                    &attestor,
                    &hint,
                    &t.id,
                    &mut on_stage,
                )
            });
    let (calldata, _proof) = match proved {
        Ok(x) => x,
        Err(ProveError::NotConfirmed(e)) => {
            return Ok(not_confirmed(OpKindWire::Reprove, lapsed, &e))
        }
        Err(ProveError::Failed(e)) => return Err(e),
    };
    let outcome = read_relay(
        auth.0
            .post_json_to_authority_coded(RELAY_PATH, &relay_body(OpKindWire::Reprove, &calldata)),
    );
    let mut p = after_relay(outcome, OpKindWire::Reprove, t.until, now)?;
    if lapsed && p.phase == Phase::Error {
        p.phase = Phase::Lapsed;
    }
    Ok(p)
}

// ------------------------------------------------------------------------------ the command

/// **membership_auto_step**: take at most one step toward a live member token on the member's
/// post-quantum account, and say where it stands and when to ask again. Signs nothing and opens
/// no ceremony; the one member approval (the account's identity binding) is reported, not made.
/// A second call while a step runs (a proof takes minutes) answers the last progress at once.
/// Data source: see the module notes (profile, session, wallet address, sealed member key and
/// seed, identity API, chain RPC, bundler receipts).
#[tauri::command]
pub async fn membership_auto_step(app: tauri::AppHandle) -> Result<MemberTokenProgress, String> {
    crate::blocking::off_main(move || {
        let Ok(_g) = STEP.try_lock() else {
            let last = with_book(|b| b.last.clone())?;
            return Ok(last.map(|mut p| {
                p.next_check_secs = 15;
                p
            })
            .unwrap_or_else(|| MemberTokenProgress::new(Phase::Proving, "Core is working on your member token.", 15)));
        };
        let p = step(&app).unwrap_or_else(|e| MemberTokenProgress::new(Phase::Error, "Core could not continue with your member token this time. It tries again in a few minutes.", 300).detail(e));
        with_book(|b| b.last = Some(p.clone()))?;
        Ok(p)
    })
    .await
}

#[cfg(test)]
#[path = "member_token_auto_tests.rs"]
mod tests;
