//! L0-WP29 (owner decision D4, 2026-12-14): the member's own membership standing, and the one
//! mapping from a standing to the sentence the member reads.
//!
//! Citrate's sponsor answers every KYC or membership refusal with one code (`kyc_refused`), so a
//! third party learns nothing about a member. That one code covers many different situations. The
//! member is entitled to know which one is theirs, so Core asks identity with the member's OWN
//! session and says exactly that: what stands in the way and what to do next. The sponsor's code
//! stays in the details field and is never part of the sentence.
//!
//! **Data sources (Rule 7).**
//! - identity `GET /membership/standing/0x<account>` (or `/membership/standing` when this device
//!   has no member account), with the signed-in member's bearer on the pinned issuer: the
//!   caller's KYC standing at the membership gate and whether the account is registered to them.
//! - identity `GET /membership/stark/commitment` (same bearer): the caller's registered
//!   membership commitment (none, queued, committed, revoked).
//! - the chain, through the active profile's checked RPC: `eth_getCode` of the member account
//!   (on the network or not) and `balanceOf(account)` on the profile's membership contract
//!   (minted or not).
//! - this device: whether a sealed member key exists (opened read-only, never created here).
//!
//! **An identity service without the standing route** (404, 405, 503, or any answer Core cannot
//! read) gives [`Kyc::Unknown`]. Core then guesses nothing: a refusal keeps the generic sentence
//! it had, and the status line is not shown.
//!
//! Nothing here signs, writes, or creates a key.

use serde::Serialize;
use serde_json::Value;

use super::aa_client::AaStack;
use super::membership_stark_register::NOT_FOUND_CODE;
use super::pq_call::CallRefusal;
use super::pq_member_account::{is_deployed, member_account, OpRefusal};
use crate::oidc::{AuthError, CodedError, CodedResult};
use crate::rpc::{RpcClient, RpcTransport};

/// identity's caller-scoped standing route.
pub const STANDING_PATH: &str = "/membership/standing";
/// identity's caller-scoped commitment route.
pub const COMMITMENT_PATH: &str = "/membership/stark/commitment";
/// `balanceOf(address)`.
const BALANCE_OF: [u8; 4] = [0x70, 0xa0, 0x82, 0x31];
/// The sponsor's one code for a KYC or membership refusal.
pub const KYC_REFUSED: &str = "kyc_refused";

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

// ------------------------------------------------------------------------------ the facts

/// The member's KYC standing at the membership gate, as identity reports it for the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kyc {
    NotStarted,
    Started,
    Pending,
    NeedsReview,
    Rejected,
    Revoked,
    Expired,
    NotAdult,
    NoPerson,
    PersonRevoked,
    Verified,
    /// identity did not say (an older identity service, an outage, an unreadable answer).
    Unknown,
}

/// Whether identity resolves this device's member account to the signed-in member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Binding {
    Bound,
    NotBound,
    Conflict,
    Unknown,
}

/// The member's registered membership commitment at identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Commitment {
    None,
    Queued,
    Committed,
    Revoked,
    Unknown,
}

/// Everything Core read. `None` is "not read", never "no".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Facts {
    pub signed_in: bool,
    pub kyc: Kyc,
    /// A sealed member key exists on this device.
    pub member_key: Option<bool>,
    pub account: Binding,
    /// The member account holds its code on the network.
    pub deployed: Option<bool>,
    pub commitment: Commitment,
    /// The member account holds a membership token.
    pub minted: Option<bool>,
}

impl Facts {
    /// Nothing read yet, for a signed-in member.
    pub const UNREAD: Facts = Facts {
        signed_in: true,
        kyc: Kyc::Unknown,
        member_key: None,
        account: Binding::Unknown,
        deployed: None,
        commitment: Commitment::Unknown,
        minted: None,
    };
}

// ------------------------------------------------------------------------------ reading answers

fn kyc_of(s: &str) -> Kyc {
    match s {
        "not_started" => Kyc::NotStarted,
        "started" => Kyc::Started,
        "pending" => Kyc::Pending,
        "needs_review" => Kyc::NeedsReview,
        "rejected" => Kyc::Rejected,
        "revoked" => Kyc::Revoked,
        "kyc_expired" => Kyc::Expired,
        "not_adult" => Kyc::NotAdult,
        "no_person" => Kyc::NoPerson,
        "person_revoked" => Kyc::PersonRevoked,
        "verified" => Kyc::Verified,
        _ => Kyc::Unknown,
    }
}

/// identity's answer to the standing read: (signed in, KYC standing, account binding).
/// A state Core does not know, a missing route and an outage are all `Unknown`.
pub fn read_standing(got: Result<String, AuthError>) -> (bool, Kyc, Binding) {
    match got {
        Ok(body) => {
            let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let kyc = v["kyc"].as_str().map(kyc_of).unwrap_or(Kyc::Unknown);
            let account = match v["account"].as_str() {
                Some("bound") => Binding::Bound,
                Some("not_bound") => Binding::NotBound,
                Some("conflict") => Binding::Conflict,
                _ => Binding::Unknown,
            };
            (true, kyc, account)
        }
        Err(AuthError::NotSignedIn | AuthError::Unauthorized) => {
            (false, Kyc::Unknown, Binding::Unknown)
        }
        Err(_) => (true, Kyc::Unknown, Binding::Unknown),
    }
}

/// identity's answer to the commitment read. Only identity's own 404 (code
/// [`NOT_FOUND_CODE`], the rule the registration card uses) is "none registered". Any other 404
/// (a proxy, an identity build without the route) and anything else Core cannot read (the
/// attestor is off or starting, an outage) is `Unknown`.
pub fn read_commitment(got: CodedResult<String>) -> Commitment {
    match got {
        Ok(body) => {
            let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            match v["status"].as_str() {
                Some("queued") => Commitment::Queued,
                Some("committed") => Commitment::Committed,
                Some("revoked") => Commitment::Revoked,
                _ => Commitment::Unknown,
            }
        }
        Err(CodedError {
            error: AuthError::Rejected(404),
            code,
        }) if code.as_deref() == Some(NOT_FOUND_CODE) => Commitment::None,
        Err(_) => Commitment::Unknown,
    }
}

/// Whether `account` holds a membership token: `balanceOf(account) > 0` on the membership
/// contract. `None` when the chain did not answer with one word.
pub fn read_minted<T: RpcTransport>(
    rpc: &RpcClient<T>,
    mint_contract: &str,
    account: &[u8; 20],
) -> Option<bool> {
    let mut data = BALANCE_OF.to_vec();
    data.extend_from_slice(&[0u8; 12]);
    data.extend_from_slice(account);
    let out = rpc
        .eth_call(serde_json::json!({ "to": mint_contract, "data": hex0x(&data) }))
        .ok()?;
    let word = out.get(..32)?;
    Some(word.iter().any(|b| *b != 0))
}

/// The standing route for this device's member account, or the bare route with no account.
pub fn standing_path(account: Option<&[u8; 20]>) -> String {
    match account {
        Some(a) => format!("{STANDING_PATH}/{}", hex0x(a)),
        None => STANDING_PATH.to_string(),
    }
}

// ------------------------------------------------------------------------------ the one mapping

/// What the sentence is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// What the sponsor's member rule checks (a send, a mint, an FL join, a starter claim was
    /// refused): signed in, KYC standing, the account's registration.
    Sponsor,
    /// The whole way to a membership (the Wallet's status line).
    Membership,
}

/// One standing in the member's words: a stable `code` for tests and support, the sentence, and
/// the next step when there is one. `ok` is true only when nothing stands in the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StandingCopy {
    pub code: &'static str,
    pub text: &'static str,
    pub next: Option<&'static str>,
    pub ok: bool,
}

const fn blocked(code: &'static str, text: &'static str, next: &'static str) -> StandingCopy {
    StandingCopy {
        code,
        text,
        next: Some(next),
        ok: false,
    }
}

fn kyc_copy(kyc: Kyc) -> Option<StandingCopy> {
    Some(match kyc {
        Kyc::Verified | Kyc::Unknown => return None,
        Kyc::NotStarted => blocked(
            "kyc_not_started",
            "Your identity has not been verified yet.",
            "Verify your identity from the Wallet.",
        ),
        Kyc::Started => blocked(
            "kyc_started",
            "Your identity verification was started and not finished.",
            "Finish the verification you started, or start a new one from the Wallet.",
        ),
        Kyc::Pending => blocked(
            "kyc_pending",
            "Your identity verification is being checked.",
            "This usually finishes on its own. Check again in a few minutes.",
        ),
        Kyc::NeedsReview => blocked(
            "kyc_needs_review",
            "Your identity verification is still in review: a person at Citrate is checking it.",
            "You do not need to do anything now. Check again later.",
        ),
        Kyc::Rejected => blocked(
            "kyc_rejected",
            "Your identity verification was not accepted.",
            "Verify again from the Wallet with a readable document: the whole page in frame, in good light, with no glare.",
        ),
        Kyc::Revoked => blocked(
            "kyc_revoked",
            "Your identity verification was withdrawn.",
            "Verify again from the Wallet. If you think this is a mistake, contact Citrate support.",
        ),
        Kyc::Expired => blocked(
            "kyc_expired",
            "Your identity verification has expired.",
            "Verify again from the Wallet to renew it.",
        ),
        Kyc::NotAdult => blocked(
            "kyc_not_adult",
            "Your verification does not show a date of birth that confirms you are an adult, and membership needs that.",
            "Verify again from the Wallet with a readable document that shows your date of birth.",
        ),
        Kyc::NoPerson => blocked(
            "kyc_no_person",
            "Your verification was approved, but its one person check is not complete, and membership needs it.",
            "Verify again from the Wallet with a readable document. If you already did, contact Citrate support.",
        ),
        Kyc::PersonRevoked => blocked(
            "kyc_person_revoked",
            "The one person record behind your verification was withdrawn.",
            "Contact Citrate support.",
        ),
    })
}

const SIGNED_OUT: StandingCopy = blocked(
    "signed_out",
    "You are signed out of your Citrate identity.",
    "Sign in, then try again.",
);
const NO_MEMBER_ACCOUNT: StandingCopy = blocked(
    "no_member_account",
    "This device has no member account yet.",
    "Mint your membership (Wallet, Identity). Its first step creates your member account.",
);
const ACCOUNT_NOT_BOUND: StandingCopy = blocked(
    "account_not_bound",
    "Your member account is not registered with your Citrate identity yet.",
    "Start the membership mint (Wallet, Identity). Its first approval registers the account.",
);
const ACCOUNT_CONFLICT: StandingCopy = blocked(
    "account_conflict",
    "Your member account is registered to more than one Citrate identity, so the sponsor does not pay for it.",
    "Contact Citrate support.",
);
const STANDING_CURRENT: StandingCopy = blocked(
    "standing_current",
    "Citrate identity shows your verification as current and your member account as registered, but the sponsor could not confirm that just now.",
    "Try again in a few minutes.",
);
const NO_COMMITMENT: StandingCopy = blocked(
    "no_commitment",
    "You are verified. Your membership is not registered with Citrate yet.",
    "Register your membership (Wallet, Identity).",
);
const COMMITMENT_QUEUED: StandingCopy = blocked(
    "commitment_queued",
    "Your membership registration is waiting for Citrate to record it on the network.",
    "This can take about ten minutes. Then mint your membership (Wallet, Identity).",
);
const COMMITMENT_REVOKED: StandingCopy = blocked(
    "commitment_revoked",
    "Your membership registration was withdrawn.",
    "Contact Citrate support.",
);
const NOT_DEPLOYED: StandingCopy = blocked(
    "account_not_deployed",
    "You are verified and registered. Your member account is not on the network yet.",
    "Mint your membership (Wallet, Identity). The mint puts your member account on the network.",
);
const NOT_MINTED: StandingCopy = blocked(
    "not_minted",
    "You are verified and registered. Your membership is not minted yet.",
    "Mint your membership (Wallet, Identity).",
);
const MEMBER: StandingCopy = StandingCopy {
    code: "member",
    text: "Your membership is minted and your identity verification is current.",
    next: None,
    ok: true,
};

/// THE mapping: the first thing that stands in the member's way, in the order the member meets
/// them. `None` when Core does not know enough to say (it then keeps the generic sentence).
pub fn copy_for(f: &Facts, scope: Scope) -> Option<StandingCopy> {
    if !f.signed_in {
        return Some(SIGNED_OUT);
    }
    if let Some(c) = kyc_copy(f.kyc) {
        return Some(c);
    }
    if f.kyc == Kyc::Unknown {
        return None;
    }
    let account = || match (f.member_key, f.account) {
        (Some(false), _) => Some(NO_MEMBER_ACCOUNT),
        (_, Binding::NotBound) => Some(ACCOUNT_NOT_BOUND),
        (_, Binding::Conflict) => Some(ACCOUNT_CONFLICT),
        _ => None,
    };
    match scope {
        Scope::Sponsor => account().or(match f.account {
            Binding::Bound => Some(STANDING_CURRENT),
            _ => None,
        }),
        Scope::Membership => {
            if f.minted == Some(true) {
                return Some(MEMBER);
            }
            match f.commitment {
                Commitment::None => return Some(NO_COMMITMENT),
                Commitment::Queued => return Some(COMMITMENT_QUEUED),
                Commitment::Revoked => return Some(COMMITMENT_REVOKED),
                Commitment::Committed | Commitment::Unknown => {}
            }
            if let Some(c) = account() {
                return Some(c);
            }
            // Past here Core must have read both the registration and the chain to say more.
            if f.commitment != Commitment::Committed || f.account != Binding::Bound {
                return None;
            }
            match (f.deployed, f.minted) {
                (Some(false), _) => Some(NOT_DEPLOYED),
                (Some(true), Some(false)) => Some(NOT_MINTED),
                _ => None,
            }
        }
    }
}

// ------------------------------------------------------------------------------ refusals

/// Whether a refusal's details are the sponsor's KYC or membership code.
pub fn is_kyc_refusal(detail: Option<&str>) -> bool {
    detail.is_some_and(|d| {
        d.starts_with("sponsor:") && d.split_whitespace().any(|w| w == KYC_REFUSED)
    })
}

/// The sentence for a `kyc_refused` operation: what stands in the way and the next step, ending
/// by saying nothing was signed or sent. `None` when Core does not know the standing.
pub fn refusal_sentence(f: &Facts) -> Option<String> {
    let c = copy_for(f, Scope::Sponsor)?;
    Some(match c.next {
        Some(next) => format!("{} {} Nothing was signed or sent.", c.text, next),
        None => format!("{} Nothing was signed or sent.", c.text),
    })
}

/// A send or contract call refusal with the member's own reason in place of the generic
/// sentence, when the sponsor's code is the KYC one and `facts` (read only then) says which. The
/// details field is kept as the sponsor gave it.
pub fn explain_call_refusal(r: CallRefusal, facts: impl FnOnce() -> Facts) -> CallRefusal {
    if !is_kyc_refusal(r.detail.as_deref()) {
        return r;
    }
    match refusal_sentence(&facts()) {
        Some(message) => CallRefusal {
            message,
            detail: r.detail,
        },
        None => r,
    }
}

/// The membership mint's refusal as the mint card gets it (a sentence and a details field, as
/// every member-account command answers since AR-L0-WP09x). A KYC refusal whose standing Core
/// knows is the member's own reason with no service code in it; the sponsor's code stays in the
/// details field. Every other refusal is [`CallRefusal::from`] the operation's refusal, unchanged.
pub fn explain_mint_refusal(e: OpRefusal, facts: impl FnOnce() -> Facts) -> CallRefusal {
    explain_call_refusal(CallRefusal::from(e), facts)
}

// ------------------------------------------------------------------------------ the view

/// What `membership_standing` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StandingView {
    /// False on a network with no member accounts: the standing does not apply there.
    pub applies: bool,
    /// The sentence and next step, or `None` when Core does not know enough to say.
    pub copy: Option<StandingCopy>,
    pub facts: Facts,
    /// The sponsor's own code from the last KYC refusal of a mint in this session, for a details
    /// field. Never part of a sentence.
    pub detail: Option<String>,
}

/// The view for facts Core read.
pub fn view_of(facts: Facts, detail: Option<String>) -> StandingView {
    StandingView {
        applies: true,
        copy: copy_for(&facts, Scope::Membership),
        facts,
        detail,
    }
}

static LAST_MINT_DETAIL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn remember_mint_detail(detail: Option<String>) {
    if let Ok(mut g) = LAST_MINT_DETAIL.lock() {
        *g = detail;
    }
}

fn last_mint_detail() -> Option<String> {
    LAST_MINT_DETAIL.lock().ok().and_then(|g| g.clone())
}

fn auth_get(app: &tauri::AppHandle, path: &str) -> Result<String, AuthError> {
    match tauri::Manager::try_state::<crate::oidc::AuthState>(app) {
        Some(auth) => auth.0.get_json_from_authority(path),
        None => Err(AuthError::Unavailable),
    }
}

/// [`auth_get`] keeping identity's refusal code (`{"error": ...}`), for a read whose 404 must be
/// identity's own to mean anything.
fn auth_get_coded(app: &tauri::AppHandle, path: &str) -> CodedResult<String> {
    match tauri::Manager::try_state::<crate::oidc::AuthState>(app) {
        Some(auth) => auth.0.get_json_from_authority_coded(path),
        None => Err(CodedError::bare(AuthError::Unavailable)),
    }
}

/// What the sponsor's member rule depends on, for this device's `account`: one identity read.
pub fn sponsor_facts(app: &tauri::AppHandle, account: &[u8; 20]) -> Facts {
    let (signed_in, kyc, binding) = read_standing(auth_get(app, &standing_path(Some(account))));
    Facts {
        signed_in,
        kyc,
        member_key: Some(true),
        account: binding,
        ..Facts::UNREAD
    }
}

/// [`explain_call_refusal`] with the standing read from identity (`pq_call_prepare`).
pub fn call_refusal(app: &tauri::AppHandle, account: &[u8; 20], r: CallRefusal) -> CallRefusal {
    explain_call_refusal(r, || sponsor_facts(app, account))
}

/// [`explain_mint_refusal`] with the standing read from identity (`membership_pq_mint_prepare`).
/// The standing view keeps the sponsor's code only when the refusal was told as the member's own
/// standing.
pub fn mint_refusal(app: &tauri::AppHandle, account: &[u8; 20], e: OpRefusal) -> CallRefusal {
    let generic = CallRefusal::from(e.clone());
    let r = explain_mint_refusal(e, || sponsor_facts(app, account));
    remember_mint_detail(if r != generic { r.detail.clone() } else { None });
    r
}

/// This device's member account address, when the wallet is unlocked and a member key exists:
/// `Ok(None)` is "no member key", `Err` is "could not tell".
fn device_account(app: &tauri::AppHandle, stack: &AaStack) -> Result<Option<[u8; 20]>, String> {
    let wallet = super::membership_pq_mint::wallet_address(app)?;
    let Some(key) = super::membership_pq_mint::with_keys(app, |s| s.open())? else {
        return Ok(None);
    };
    Ok(Some(
        member_account(stack, key.public_key_hash(), wallet)?.address,
    ))
}

/// **membership_standing**: where the signed-in member stands on the way to a membership, in
/// plain words with the next step. A pure read: it signs nothing, sends nothing and creates no
/// key.
/// Data source: identity `GET /membership/standing[/0x<account>]` and
/// `GET /membership/stark/commitment` (the member's own session, the pinned issuer); the active
/// profile's checked chain RPC (`eth_getCode` of the member account, `balanceOf` on the profile's
/// membership contract); whether a sealed member key exists on this device.
#[tauri::command]
pub async fn membership_standing(app: tauri::AppHandle) -> Result<StandingView, String> {
    crate::blocking::off_main(move || {
        let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
        let Ok(stack) = AaStack::from_profile(profile.pq_accounts.as_ref(), profile.chain_id)
        else {
            return Ok(StandingView {
                applies: false,
                copy: None,
                facts: Facts::UNREAD,
                detail: None,
            });
        };
        let device = device_account(&app, &stack);
        let account = device.as_ref().ok().copied().flatten();
        let (signed_in, kyc, binding) =
            read_standing(auth_get(&app, &standing_path(account.as_ref())));
        let mut facts = Facts {
            signed_in,
            kyc,
            member_key: device.as_ref().ok().map(|a| a.is_some()),
            account: binding,
            ..Facts::UNREAD
        };
        // The rest matters only once the member is verified.
        if signed_in && kyc == Kyc::Verified {
            facts.commitment = read_commitment(auth_get_coded(&app, COMMITMENT_PATH));
            if let (Some(a), Ok(rpc)) = (
                account.as_ref(),
                super::membership_stark::chain_rpc(profile),
            ) {
                facts.deployed = is_deployed(&rpc, &stack, a).ok();
                facts.minted = profile
                    .stark_membership
                    .as_ref()
                    .and_then(|net| read_minted(&rpc, &net.mint_contract, a));
            }
        }
        Ok(view_of(facts, last_mint_detail()))
    })
    .await
}

#[cfg(test)]
#[path = "membership_standing_tests.rs"]
mod tests;
