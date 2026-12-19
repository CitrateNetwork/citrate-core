//! FAUCET (owner decision D1, 2026-12-14): starter SALT for testing the network.
//!
//! On a TOK1B network a new member's account starts with nothing it can send: the membership
//! grant is a bond that stays in the grant pool. Citrate's identity service sends a small fixed
//! amount once per verified member, from its own faucet account, to the member account identity
//! has on record for the signed-in member. Core asks for it; Core never names the recipient or
//! the amount, signs nothing and holds no faucet key.
//!
//! **The route.** citrate-identity `src/faucet/starter-routes.ts`: `GET /faucet/starter` (where
//! the member stands; sends nothing) and `POST /faucet/starter` (records the claim once and
//! reports progress), both with the member's bearer. Both answer 200 with
//! `{state, amountWei, account?, userOpHash?, txHash?, reason?}` for every member-side case, so
//! the state is read from the body, never guessed from a status code. 503 (not open on identity)
//! and 404 (an identity without the route) are reported as "not available", not as an error.
//!
//! **Which account.** The sentences name "the member account Citrate has on record for you",
//! which is true whatever this device shows. Whether that is the account on the Wallet screen is
//! the card's own comparison (`src/wallet/starterSalt.ts` `starterAccountNote`).
//!
//! **Failures.** A failed call is one plain sentence; a status or an internal reason goes to
//! the log line only.
//!
//! **Daily mode** (FAUCET-064). identity may offer the same claim once per rolling 24 hours
//! (`FAUCET_STARTER_PERIOD=daily`). Its answers then carry `period: "daily"` and, after a paid or
//! closed claim, `nextEligibleAt` (ISO 8601). Core reads both strictly, words the sentences for
//! daily SALT, and passes the time on (normalised to UTC) so the card can say when to come back in
//! local time. An answer without `period` is the once-per-member mode, worded as before.
//!
//! The balance the Wallet shows stays the Wallet's own chain read of the member account; a
//! `sent` here is identity's record of the payment, with the transaction hash to look up.
//!
//! Data source (Rule 7): the identity API (`/faucet/starter`) for the signed-in member (the
//! pinned issuer, `AuthManager::get_json_from_authority` / `post_json_to_authority`). No local
//! state, no default answer: a failed call is an error sentence.

use serde::Serialize;
use serde_json::Value;

use crate::oidc::AuthError;

/// identity's starter claim route.
pub const STARTER_PATH: &str = "/faucet/starter";

/// Where the member's starter SALT stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StarterState {
    /// May be claimed now.
    Eligible,
    /// The member's identity verification is missing or not current.
    NotVerified,
    /// identity has no member account on record for this member.
    NoAccount,
    /// The member account is not on the network yet.
    AccountNotActive,
    /// The member account holds no membership.
    NotMember,
    /// Recorded; waiting to be sent or confirmed.
    Pending,
    /// Paid, once.
    Sent,
    /// Closed; it will not be paid automatically.
    Refused,
    /// Claims are paused.
    Paused,
    /// The faucet cannot cover a claim right now.
    Empty,
    /// identity does not offer starter SALT (not configured, starting up, or an older service).
    Unavailable,
}

/// The starter claim as the webview sees it. Public values only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StarterView {
    pub state: StarterState,
    /// What one claim pays, in wei (decimal), when identity says.
    pub amount_wei: Option<String>,
    /// The member account identity pays to.
    pub account: Option<String>,
    /// The payment's transaction, once it is on the network.
    pub tx_hash: Option<String>,
    /// identity's reason code, when it gave one Core knows.
    pub reason: Option<String>,
    /// The claim button is offered only in this state.
    pub can_claim: bool,
    /// identity offers the claim once per rolling 24 hours (daily SALT), not once per member.
    pub daily: bool,
    /// Daily SALT: when the next claim opens (RFC 3339, UTC), after a paid or closed claim.
    pub next_eligible_at: Option<String>,
    /// One plain sentence for the member.
    pub message: String,
}

/// Reason codes identity sends that Core has a sentence for.
const REASONS: [&str; 17] = [
    "no_account",
    "account_not_active",
    "not_member",
    "sponsor_busy",
    "kyc_not_verified",
    "kyc_expired",
    "not_adult",
    "no_person",
    "person_revoked",
    "daily_limit",
    "faucet_empty",
    "paused",
    "reverted",
    "executed_unconfirmed",
    "too_many_attempts",
    "person_has_other_account",
    "recipient_is_faucet",
];

const MINT_FIRST: &str = "Mint your membership first (Wallet, Identity).";

fn is_hex(s: &str, bytes: usize) -> bool {
    s.len() == 2 + 2 * bytes && s.starts_with("0x") && s[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// A wei amount as identity sends it: decimal digits, above zero, at most 39 digits.
fn is_wei(s: &str) -> bool {
    !s.is_empty() && s.len() <= 39 && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit())
}

/// Exact SALT text (18 decimals) for a decimal wei string, e.g. `"25"` or `"1.5"`.
pub fn salt_text(wei: &str) -> String {
    let digits = format!("{wei:0>19}");
    let (whole, frac) = digits.split_at(digits.len() - 18);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        whole.to_string()
    } else {
        format!("{whole}.{frac}")
    }
}

fn kyc_sentence(code: &str) -> &'static str {
    match code {
        "kyc_not_verified" => {
            "Starter SALT is for verified members, and your identity is not verified yet. Finish identity verification first."
        }
        "kyc_expired" => {
            "Your identity verification has expired. Renew it, then ask again."
        }
        "not_adult" => {
            "Starter SALT needs a verified adult, and your verification does not show that. Contact support if this is wrong."
        }
        "no_person" => {
            "Your verification has not finished Citrate's one-person check yet. Try again later, or contact support if this continues."
        }
        "person_revoked" => {
            "Your verified identity record is no longer active. Contact support."
        }
        _ => "Your identity verification is not current. Renew it, then ask again.",
    }
}

/// The member-side state a reason code stands for, when the member can act on it. identity may
/// close a recorded claim with one of these (`refused`); the member then reads what to do, not
/// "contact support".
fn member_side(reason: &str) -> Option<StarterState> {
    match reason {
        "no_account" => Some(StarterState::NoAccount),
        "account_not_active" => Some(StarterState::AccountNotActive),
        "not_member" => Some(StarterState::NotMember),
        "kyc_not_verified" | "kyc_expired" | "not_adult" | "no_person" | "person_revoked" => {
            Some(StarterState::NotVerified)
        }
        _ => None,
    }
}

fn sentence(
    state: StarterState,
    reason: Option<&str>,
    amount: Option<&str>,
    daily: bool,
) -> String {
    if daily {
        if let Some(s) = daily_sentence(state, reason, amount) {
            return s;
        }
    }
    let amt = amount
        .map(|a| format!("{} SALT", salt_text(a)))
        .unwrap_or_else(|| "starter SALT".to_string());
    match state {
        StarterState::Eligible => format!(
            "You can get {amt} of starter SALT for testing the network. It is sent once per verified member, to the member account Citrate has on record for you."
        ),
        StarterState::NotVerified => kyc_sentence(reason.unwrap_or("")).to_string(),
        StarterState::NoAccount => format!(
            "Starter SALT is sent to your member account, and Citrate has none on record for you yet. {MINT_FIRST}"
        ),
        StarterState::AccountNotActive => format!(
            "Your member account is not on the network yet, so nothing can be sent to it. {MINT_FIRST}"
        ),
        StarterState::NotMember => format!("Starter SALT is for members. {MINT_FIRST}"),
        StarterState::Pending => match reason {
            Some("daily_limit") => "Your request is recorded. Today's starter SALT has all been sent; yours is in the queue and is sent when the next window opens. There is nothing more to do.".to_string(),
            Some("faucet_empty") => "Your request is recorded, but the faucet is empty right now. Yours is sent after it is refilled. There is nothing more to do.".to_string(),
            Some("paused") => "Your request is recorded. Starter SALT is paused right now; yours is sent when it resumes.".to_string(),
            Some("sponsor_busy") => "Your request is recorded. Citrate's sending service is busy right now; yours is sent later. There is nothing more to do.".to_string(),
            _ => format!("Your starter SALT ({amt}) is on its way to the member account Citrate has on record for you. This can take a few minutes."),
        },
        StarterState::Sent => format!(
            "Citrate sent {amt} of starter SALT for testing the network to the member account it has on record for you. It is sent once per verified member."
        ),
        StarterState::Refused => match reason {
            // Closed for something the member can put right: say what, as the open state does.
            Some(r) if member_side(r).is_some() => member_side(r)
                .map(|side| sentence(side, reason, amount, daily))
                .unwrap_or_default(),
            Some("person_has_other_account") => "Starter SALT was already requested for your verified identity from another Citrate sign-in or member account. It is sent once per verified member.".to_string(),
            _ => "Your starter SALT request was stopped for a manual check and will not be sent automatically. Contact support.".to_string(),
        },
        StarterState::Paused => "Starter SALT is paused right now. Try again later.".to_string(),
        StarterState::Empty => "The faucet is empty right now. Try again later.".to_string(),
        StarterState::Unavailable => "Starter SALT is not available from Citrate's identity service right now.".to_string(),
    }
}

/// The daily SALT wording, where it differs from the once-per-member one (`None`: the same words).
fn daily_sentence(
    state: StarterState,
    reason: Option<&str>,
    amount: Option<&str>,
) -> Option<String> {
    let amt = amount
        .map(|a| format!("{} SALT", salt_text(a)))
        .unwrap_or_else(|| "daily SALT".to_string());
    Some(match state {
        StarterState::Eligible => format!(
            "You can get {amt} of daily SALT for testing the network. Verified members can ask once a day; it is sent to the member account Citrate has on record for you."
        ),
        StarterState::NotVerified => kyc_sentence(reason.unwrap_or("")).replace("Starter SALT", "Daily SALT"),
        StarterState::NoAccount => format!(
            "Daily SALT is sent to your member account, and Citrate has none on record for you yet. {MINT_FIRST}"
        ),
        StarterState::NotMember => format!("Daily SALT is for members. {MINT_FIRST}"),
        StarterState::Pending => match reason {
            Some("daily_limit") => "Your request is recorded. Today's daily SALT has all been sent; yours is in the queue and is sent when the next window opens. There is nothing more to do.".to_string(),
            Some("paused") => "Your request is recorded. Daily SALT is paused right now; yours is sent when it resumes.".to_string(),
            Some("faucet_empty") | Some("sponsor_busy") => return None,
            _ => format!("Your daily SALT ({amt}) is on its way to the member account Citrate has on record for you. This can take a few minutes."),
        },
        StarterState::Sent => format!(
            "Citrate sent {amt} of daily SALT for testing the network to the member account it has on record for you. You can ask once a day."
        ),
        StarterState::Refused => match reason {
            Some("person_has_other_account") => "Daily SALT was already requested for your verified identity from another Citrate sign-in or member account.".to_string(),
            Some(r) if member_side(r).is_some() => return None,
            _ => "Your daily SALT request was stopped for a manual check and will not be sent automatically. Contact support.".to_string(),
        },
        StarterState::Paused => "Daily SALT is paused right now. Try again later.".to_string(),
        _ => return None,
    })
}

fn unavailable() -> StarterView {
    StarterView {
        state: StarterState::Unavailable,
        amount_wei: None,
        account: None,
        tx_hash: None,
        reason: None,
        can_claim: false,
        daily: false,
        next_eligible_at: None,
        message: sentence(StarterState::Unavailable, None, None, false),
    }
}

/// Read identity's answer strictly: an unknown state or a malformed value is an error, never a
/// guess.
pub fn read_view(body: &str) -> Result<StarterView, String> {
    let bad = || {
        "Citrate's identity service sent an answer about starter SALT that Core does not understand. Update Citrate Core, or try again later.".to_string()
    };
    let v: Value = serde_json::from_str(body).map_err(|_| bad())?;
    let state = match v["state"].as_str().ok_or_else(bad)? {
        "eligible" => StarterState::Eligible,
        "not_verified" => StarterState::NotVerified,
        "no_account" => StarterState::NoAccount,
        "account_not_active" => StarterState::AccountNotActive,
        "not_member" => StarterState::NotMember,
        "pending" => StarterState::Pending,
        "sent" => StarterState::Sent,
        "refused" => StarterState::Refused,
        "paused" => StarterState::Paused,
        "empty" => StarterState::Empty,
        _ => return Err(bad()),
    };
    let amount_wei = v["amountWei"].as_str().ok_or_else(bad)?;
    if !is_wei(amount_wei) {
        return Err(bad());
    }
    let opt_hex = |k: &str, bytes: usize| -> Result<Option<String>, String> {
        match &v[k] {
            Value::Null => Ok(None),
            Value::String(s) if is_hex(s, bytes) => Ok(Some(s.to_ascii_lowercase())),
            _ => Err(bad()),
        }
    };
    let account = opt_hex("account", 20)?;
    let tx_hash = opt_hex("txHash", 32)?;
    // A paid claim names its transaction; an answer that says "sent" without one is not believed.
    if state == StarterState::Sent && tx_hash.is_none() {
        return Err(bad());
    }
    let reason = v["reason"]
        .as_str()
        .filter(|r| REASONS.contains(r))
        .map(str::to_string);
    // Daily mode: `period` is "daily" (absent or "once": the once-per-member mode).
    let daily = match &v["period"] {
        Value::Null => false,
        Value::String(p) if p == "once" => false,
        Value::String(p) if p == "daily" => true,
        _ => return Err(bad()),
    };
    // When the next daily claim opens: an RFC 3339 time, passed on in UTC.
    let next_eligible_at = match &v["nextEligibleAt"] {
        Value::Null => None,
        Value::String(t) => Some(
            chrono::DateTime::parse_from_rfc3339(t)
                .map_err(|_| bad())?
                .with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        ),
        _ => return Err(bad()),
    };
    Ok(StarterView {
        state,
        message: sentence(state, reason.as_deref(), Some(amount_wei), daily),
        amount_wei: Some(amount_wei.to_string()),
        account,
        tx_hash,
        reason,
        can_claim: state == StarterState::Eligible,
        daily,
        next_eligible_at,
    })
}

/// A plain sentence for a failed call (`posted`: the claim, else the status read).
pub fn starter_error(e: AuthError, posted: bool) -> String {
    match e {
        AuthError::NotSignedIn => {
            "Sign in to your Citrate identity first: starter SALT is requested with your signed-in session.".into()
        }
        AuthError::Unauthorized | AuthError::Rejected(401) => {
            "Your Citrate sign-in has expired. Sign in again, then try again.".into()
        }
        AuthError::Network => {
            "Core could not reach Citrate's identity service. Check your connection and try again.".into()
        }
        AuthError::Rejected(403) => {
            "Citrate's identity service does not accept starter SALT requests from this app. Update Citrate Core.".into()
        }
        AuthError::Rejected(429) if posted => {
            "Too many starter SALT requests. Wait an hour and try again; a recorded request is never paid twice.".into()
        }
        AuthError::Rejected(429) => {
            "Core has asked about your starter SALT too many times this hour. Check again later; nothing needs to be redone.".into()
        }
        AuthError::Rejected(502) => {
            let tail = if posted {
                " If your request was recorded, asking again is safe: it is never paid twice."
            } else {
                ""
            };
            format!("Citrate's identity service could not reach the network or its records. Try again in a few minutes.{tail}")
        }
        other => {
            // The status or the internal reason is for the log; the member gets plain words.
            // `AuthError` carries no token and no response body (kit/src/oidc.rs, ADV-9).
            eprintln!("[starter-salt] identity call failed: {other}");
            let tail = if posted {
                " If your request was recorded, asking again is safe: it is never paid twice."
            } else {
                ""
            };
            match other {
                AuthError::Rejected(_) => format!(
                    "Citrate's identity service could not answer about starter SALT right now. Try again in a few minutes.{tail}"
                ),
                _ => format!(
                    "Core could not ask Citrate's identity service about starter SALT with your sign-in on this device. Sign in again, then try again.{tail}"
                ),
            }
        }
    }
}

fn from_answer(got: Result<String, AuthError>, posted: bool) -> Result<StarterView, String> {
    match got {
        Ok(body) => read_view(&body),
        // Not open on identity (503), or an identity without the route (404): a state, not a fault.
        Err(AuthError::Rejected(503)) | Err(AuthError::Rejected(404)) => Ok(unavailable()),
        Err(e) => Err(starter_error(e, posted)),
    }
}

/// Where the member stands, through `get`.
pub fn status_with(
    get: impl FnOnce(&str) -> Result<String, AuthError>,
) -> Result<StarterView, String> {
    from_answer(get(STARTER_PATH), false)
}

/// Ask for the starter SALT through `post`. The body is empty JSON: the member, the recipient and
/// the amount are identity's to decide from the session. An answer that still says `eligible`
/// after a claim is not a recorded claim and is refused.
pub fn claim_with(
    post: impl FnOnce(&str, &str) -> Result<String, AuthError>,
) -> Result<StarterView, String> {
    let view = from_answer(post(STARTER_PATH, "{}"), true)?;
    if view.state == StarterState::Eligible {
        return Err("Citrate's identity service did not record the starter SALT request. Try again in a few minutes.".into());
    }
    Ok(view)
}

fn auth_manager(
    app: &tauri::AppHandle,
) -> Result<tauri::State<'_, crate::oidc::AuthState>, String> {
    tauri::Manager::try_state::<crate::oidc::AuthState>(app).ok_or_else(|| {
        eprintln!("[starter-salt] the sign-in state is not available to this command");
        "Core is still starting. Try again in a moment.".to_string()
    })
}

/// **starter_salt_status**: where the signed-in member's starter SALT stands (available, not a
/// member yet, on its way, received, paused, faucet empty, not offered).
/// Data source: the identity API (`GET /faucet/starter`, the signed-in member's session).
#[tauri::command]
pub async fn starter_salt_status(app: tauri::AppHandle) -> Result<StarterView, String> {
    crate::blocking::off_main(move || {
        let auth = auth_manager(&app)?;
        status_with(|path| auth.0.get_json_from_authority(path))
    })
    .await
}

/// **starter_salt_claim**: ask Citrate's identity service to send the signed-in member's starter
/// SALT to their member account. Sends no address and no amount; a repeat is never paid twice.
/// Data source: the identity API (`POST /faucet/starter`, the signed-in member's session).
#[tauri::command]
pub async fn starter_salt_claim(app: tauri::AppHandle) -> Result<StarterView, String> {
    crate::blocking::off_main(move || {
        let auth = auth_manager(&app)?;
        claim_with(|path, body| auth.0.post_json_to_authority(path, body))
    })
    .await
}

#[cfg(test)]
#[path = "starter_salt_tests.rs"]
mod tests;
