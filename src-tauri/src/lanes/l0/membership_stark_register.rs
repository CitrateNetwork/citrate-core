//! MINT-062 (owner decision 2026-12-14, 0.6.2): register the device's membership commitment with
//! Citrate's identity service, the KYC-individual attestor, so a member can mint end to end.
//!
//! **The route.** citrate-identity `src/attestor/stark-routes.ts`:
//! `POST /membership/stark/commitment` with body `{"commitment": "0x<96 hex>"}` and the member's
//! bearer (a `citrate-core` access token; identity's `AA_PERMIT_CLIENT_IDS`), and
//! `GET /membership/stark/commitment` for where it stands (404 when none). Both answer the
//! caller's `StarkMembershipView`: `status` (`queued` waits for the attestor's next root post,
//! `committed` is in the member tree on chain, `revoked`), `kycStatus`, `commitment`, `attestor`
//! (the account the member names in `MemberSBTv2.mint`), `scope`, and for `committed` the leaf
//! index (plus the root and path while the verification is current). Refusals are a status plus
//! an `error` code; the code picks the member's remedy ([`register_error`]).
//!
//! **How the member learns it is on chain.** Identity adds commitments to the registry in batches
//! (a root post when a batch fills or the oldest has waited `STARK_ATTESTOR_FLUSH_SEC`, default
//! 600 s, checked every `STARK_ATTESTOR_TICK_SEC`). There is no push: the card polls the `GET`
//! every 30 s for at most 40 tries (`POLL_MS` and `POLL_TRIES` in `src/identity/starkRegister.ts`,
//! the one place the bound lives; one run stays inside identity's 120 status reads per member per
//! hour), and the mint is offered only once identity reports `committed` with a current
//! verification. The mint proves from the path in this same answer (`leafIndex`, `root`,
//! `siblings`, `pathIndex`; PROVE-066), and only after checking it against the registry on chain
//! (`membership_stark::prove_for`, `citrate_membership_prover::path`), so identity's answer is a
//! hint to go on, never a substitute for the chain.
//!
//! **What is sent: the commitment only.** The commitment is public (it is the leaf the registry
//! publishes). The seed and the secret never leave the sealed store: the command reads the
//! device's [`super::membership_stark::IdentityView`], which carries the commitment and nothing
//! else, and [`register_body`] writes exactly one field. The webview passes no argument.
//!
//! **Answers that end the asking (0.6.2 follow-up).** A refusal carries, beside its sentence, a
//! small machine field ([`Stop`]) when asking again cannot change it: the sign-in has ended, the
//! hourly limit is reached, or identity does not accept this app. The card's poll stops on those
//! and says why ([`RegistrationRefusal`]). "Not registered" is only identity's own 404
//! (`{"error":"not_found"}`); any other 404 is an answer Core could not read, never a reason to
//! offer Register.
//!
//! Data source (Rule 7): the identity API (`/membership/stark/commitment`) for the signed-in
//! member (the pinned issuer, `AuthManager::*_coded`), and the sealed member seed's commitment in
//! `<app data>/membership/`.

use serde::Serialize;
use serde_json::{json, Value};

use crate::oidc::{AuthError, CodedError, CodedResult};

/// identity's STARK membership route.
pub const COMMITMENT_PATH: &str = "/membership/stark/commitment";

/// Where the member's registration stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RegistrationState {
    /// identity holds no commitment for this member.
    None,
    /// Registered; waiting for the attestor's next root post on chain.
    Queued,
    /// In the member tree on chain.
    Committed,
    /// Removed from the member tree (the member's verified person record changed).
    Revoked,
    /// identity holds a DIFFERENT commitment for this member (another device or an earlier
    /// install). This device cannot mint against it.
    Elsewhere,
}

/// The registration as the webview sees it. Public values only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationView {
    pub state: RegistrationState,
    /// identity's view of the member's verification now: `verified` or a refusal code.
    pub kyc_status: Option<String>,
    /// When the current verification expires (ms since epoch), when identity knows.
    pub kyc_expires_at: Option<u64>,
    /// The attestor account the member names in the mint (identity's PQAccount).
    pub attestor: Option<String>,
    pub leaf_index: Option<u64>,
    /// `committed` with a current verification: the mint may be proven now.
    pub mint_ready: bool,
    /// One plain sentence for the member.
    pub message: String,
}

/// Why asking again will not change a refusal until the member does something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stop {
    /// No session, or the session has ended at identity: sign in again.
    SignIn,
    /// identity's hourly limit for this member is reached: wait.
    RateLimit,
    /// identity does not accept membership registration from this app: update.
    NotPermitted,
    /// identity found no paid membership order for the member.
    NotPaid,
}

/// A refused or failed registration call as the webview sees it: the member's sentence, and
/// whether the card should stop asking by itself ([`Stop`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationRefusal {
    pub message: String,
    pub stop: Option<Stop>,
}

impl From<String> for RegistrationRefusal {
    fn from(message: String) -> Self {
        RegistrationRefusal {
            message,
            stop: None,
        }
    }
}

/// identity's code on the 404 that means "this member has no commitment registered".
pub const NOT_FOUND_CODE: &str = "not_found";

/// Whether asking again can change this refusal. A transport fault, a 5xx or a malformed answer
/// may pass by itself, so the poll goes on; these do not.
pub fn stop_of(e: &CodedError) -> Option<Stop> {
    match (&e.error, e.code.as_deref()) {
        (AuthError::NotSignedIn, _) | (AuthError::Unauthorized, _) => Some(Stop::SignIn),
        (AuthError::Rejected(401), _) => Some(Stop::SignIn),
        (AuthError::Rejected(429), _) => Some(Stop::RateLimit),
        (AuthError::Rejected(403), Some("client_not_permitted")) => Some(Stop::NotPermitted),
        (AuthError::Rejected(403), Some("membership_not_paid")) => Some(Stop::NotPaid),
        _ => None,
    }
}

/// [`register_error`] with its [`Stop`].
pub fn register_refusal(e: CodedError, posted: bool) -> RegistrationRefusal {
    let stop = stop_of(&e);
    RegistrationRefusal {
        message: register_error(e, posted),
        stop,
    }
}

/// The view for "identity holds no commitment for this member".
fn not_registered() -> RegistrationView {
    RegistrationView {
        state: RegistrationState::None,
        kyc_status: None,
        kyc_expires_at: None,
        attestor: None,
        leaf_index: None,
        mint_ready: false,
        message: "Not registered with Citrate yet.".into(),
    }
}

/// The KYC standings identity reports (`KycStatus` in stark-membership.ts).
const KYC_STATUSES: [&str; 6] = [
    "verified",
    "kyc_not_verified",
    "kyc_expired",
    "not_adult",
    "no_person",
    "person_revoked",
];

/// `0x` + 96 hex (48 bytes, the 12-limb commitment).
pub fn is_commitment(s: &str) -> bool {
    s.len() == 98 && s.starts_with("0x") && s[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_address(s: &str) -> bool {
    s.len() == 42 && s.starts_with("0x") && s[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// The `POST` body: the commitment and nothing else (never `replace`: a renewal revokes the old
/// leaf, and this version does not offer one).
pub fn register_body(commitment: &str) -> Result<String, String> {
    if !is_commitment(commitment) {
        return Err("this device's membership commitment is malformed; nothing was sent".into());
    }
    Ok(json!({ "commitment": commitment.to_ascii_lowercase() }).to_string())
}

/// A sentence for a KYC standing that is not `verified`.
fn kyc_sentence(code: &str) -> &'static str {
    match code {
        "kyc_not_verified" => {
            "Your identity is not verified yet. Finish identity verification, then try again."
        }
        "kyc_expired" => {
            "Your identity verification has expired. Renew it, then try again."
        }
        "not_adult" => {
            "Membership needs a verified adult, and your verification does not show that. Contact support if this is wrong."
        }
        "no_person" => {
            "Your verification has not finished Citrate's one-person check, so a membership cannot be registered for it yet. Try again later, or contact support if this continues."
        }
        "person_revoked" => {
            "Your verified identity record is no longer active, so a membership cannot be registered or used. Contact support."
        }
        _ => "Your identity verification is not current. Renew it, then try again.",
    }
}

/// Read identity's `StarkMembershipView` for this device's commitment `ours`.
pub fn read_view(body: &str, ours: &str) -> Result<RegistrationView, String> {
    let bad = || {
        "Citrate's identity service sent an answer Core does not understand; nothing on this device changed.".to_string()
    };
    let v: Value = serde_json::from_str(body).map_err(|_| bad())?;
    let status = v["status"].as_str().ok_or_else(bad)?;
    let commitment = v["commitment"].as_str().ok_or_else(bad)?;
    if !is_commitment(commitment) {
        return Err(bad());
    }
    let kyc_status = v["kycStatus"]
        .as_str()
        .filter(|k| KYC_STATUSES.contains(k))
        .map(str::to_string);
    let kyc_expires_at = v["kycExpiresAt"].as_u64();
    let attestor = v["attestor"]
        .as_str()
        .filter(|a| is_address(a))
        .map(str::to_string);
    let leaf_index = v["leafIndex"].as_u64();
    let verified = kyc_status.as_deref() == Some("verified");
    let base = |state, mint_ready, message: String| RegistrationView {
        state,
        kyc_status: kyc_status.clone(),
        kyc_expires_at,
        attestor: attestor.clone(),
        leaf_index,
        mint_ready,
        message,
    };
    if !commitment.eq_ignore_ascii_case(ours) {
        return Ok(base(
            RegistrationState::Elsewhere,
            false,
            "Your Citrate identity has a different membership identity registered, from another device or an earlier install. Mint from that device. Replacing it from this device is not available in this version.".into(),
        ));
    }
    match status {
        "queued" => {
            if attestor.is_none() {
                return Err(bad());
            }
            Ok(base(
                RegistrationState::Queued,
                false,
                "Registered with Citrate. Your commitment is waiting to be added to the member tree on the network; Citrate adds new members in batches, which can take several minutes.".into(),
            ))
        }
        "committed" => {
            if attestor.is_none() {
                return Err(bad());
            }
            let place = leaf_index
                .map(|i| format!(" (member {i})"))
                .unwrap_or_default();
            if verified {
                Ok(base(
                    RegistrationState::Committed,
                    true,
                    format!("Your commitment is in the member tree on the network{place}. You can now prove membership and prepare the mint."),
                ))
            } else {
                let why = kyc_sentence(kyc_status.as_deref().unwrap_or(""));
                Ok(base(
                    RegistrationState::Committed,
                    false,
                    format!("Your commitment is in the member tree on the network{place}, but the mint needs a current verification. {why}"),
                ))
            }
        }
        "revoked" => Ok(base(
            RegistrationState::Revoked,
            false,
            "Your membership commitment was removed from the member tree because your verified identity record changed. Contact support.".into(),
        )),
        _ => Err(bad()),
    }
}

/// The member's registration from a `GET` answer, with the refusal's [`Stop`]. Only identity's
/// own 404 (code [`NOT_FOUND_CODE`]) is [`RegistrationState::None`].
pub fn status_from_coded(
    got: CodedResult<String>,
    ours: &str,
) -> Result<RegistrationView, RegistrationRefusal> {
    match got {
        Ok(body) => Ok(read_view(&body, ours)?),
        Err(CodedError {
            error: AuthError::Rejected(404),
            code,
        }) => {
            if code.as_deref() == Some(NOT_FOUND_CODE) {
                Ok(not_registered())
            } else {
                // A 404 that is not identity's own (a proxy, a build without the route) says
                // nothing about the member's registration.
                Err("Core could not read your registration: the answer did not come from Citrate's membership service as expected. Try again in a few minutes, and update Citrate Core if this continues. Nothing on this device changed.".to_string().into())
            }
        }
        Err(e) => Err(register_refusal(e, false)),
    }
}

/// A plain sentence for a refused or failed registration call (`posted`: the `POST`, else the
/// status read). Every refusal code identity sends has its own remedy.
pub fn register_error(e: CodedError, posted: bool) -> String {
    let none = if posted {
        " Nothing was registered."
    } else {
        ""
    };
    let code = e.code.as_deref().unwrap_or("");
    match e.error {
        AuthError::NotSignedIn => format!("Sign in to your Citrate identity first: registration uses your signed-in session.{none}"),
        AuthError::Unauthorized => format!("Your Citrate sign-in has expired. Sign in again, then try again.{none}"),
        AuthError::Network => "Core could not reach Citrate's identity service. Check your connection and try again.".into(),
        AuthError::Rejected(status) => {
            let s = match (status, code) {
                (400, _) | (413, _) => "Citrate's identity service did not accept this device's membership commitment as well formed. Update Citrate Core and try again.".to_string(),
                (403, "client_not_permitted") => "Citrate's identity service does not accept membership registration from this app. Update Citrate Core.".to_string(),
                (403, "membership_not_paid") => "Membership registration needs a paid membership. Buying does not need ID verification.".to_string(),
                (403, k) if KYC_STATUSES.contains(&k) => kyc_sentence(k).to_string(),
                (403, _) => "Citrate's identity service refused the registration for your account. Check that your identity verification is complete and current.".to_string(),
                (409, "commitment_already_registered") => "Your Citrate identity already has a different membership identity registered, from another device or an earlier install. Mint from that device. Replacing it from this device is not available in this version.".to_string(),
                (409, "person_has_other_account") => "Your verified identity is linked to another Citrate account. Sign in with that account to register your membership.".to_string(),
                (409, _) => "This device's membership commitment is already in use, so it cannot be registered for you. Contact support.".to_string(),
                (429, "rotate_too_soon") => "Your membership identity was changed recently; it can be changed again later.".to_string(),
                (429, _) if posted => "Too many registration requests. Wait an hour and try again.".to_string(),
                // A limited status read sent nothing and changes nothing about the registration.
                (429, _) => return "Core has asked Citrate about your registration too many times this hour. Check again in an hour; nothing needs to be redone.".to_string(),
                (503, "stark_attestor_starting") => "Citrate's membership service is starting up. Try again in a few minutes.".to_string(),
                (503, "stark_attestor_unconfigured") => "Membership registration is not open on Citrate's identity service yet.".to_string(),
                (503, "attestor_halted") => "Citrate's membership service is paused. Try again later.".to_string(),
                (503, _) => "Citrate's membership service is not available right now. Try again in a few minutes.".to_string(),
                (502, _) => {
                    // identity may have recorded it before the chain or its store failed; a retry
                    // with the same commitment is idempotent there.
                    let tail = if posted { " It may have been recorded; trying again is safe." } else { "" };
                    return format!("Citrate's membership service could not reach the network or its records. Try again in a few minutes.{tail}");
                }
                (404, _) => "Core could not find Citrate's membership registration service. Try again in a few minutes, and update Citrate Core if this continues.".to_string(),
                (s, _) => format!("Citrate's identity service answered {s}."),
            };
            format!("{s}{none}")
        }
        other => format!("Citrate identity: {other}.{none}"),
    }
}

/// Register `commitment` (the device's, from the sealed store's public view) through `post`.
/// `None` (no identity on this device) sends nothing. An answer naming another commitment is
/// refused: a `POST` answers for the commitment it was given.
#[cfg(test)] // the tests drive the rule through this original entry point
pub fn register_with(
    commitment: Option<&str>,
    post: impl FnOnce(&str, &str) -> CodedResult<String>,
) -> Result<RegistrationView, String> {
    register_coded(commitment, post).map_err(|r| r.message)
}

/// [`register_with`] with the refusal's [`Stop`].
pub fn register_coded(
    commitment: Option<&str>,
    post: impl FnOnce(&str, &str) -> CodedResult<String>,
) -> Result<RegistrationView, RegistrationRefusal> {
    let c = commitment.ok_or_else(|| {
        "Create your membership identity on this device first; nothing was sent.".to_string()
    })?;
    let body = register_body(c)?;
    let answer = post(COMMITMENT_PATH, &body).map_err(|e| register_refusal(e, true))?;
    let view = read_view(&answer, c)?;
    if view.state == RegistrationState::Elsewhere {
        return Err("Citrate's identity service answered for a different membership identity than this device's; nothing on this device changed. Try again.".to_string().into());
    }
    Ok(view)
}

/// Read the registration of `commitment` through `get`. `None` (no identity on this device) asks
/// nothing and reports not registered.
#[cfg(test)] // the tests drive the rule through this original entry point
pub fn status_with(
    commitment: Option<&str>,
    get: impl FnOnce(&str) -> CodedResult<String>,
) -> Result<RegistrationView, String> {
    status_coded(commitment, get).map_err(|r| r.message)
}

/// [`status_with`] with the refusal's [`Stop`].
pub fn status_coded(
    commitment: Option<&str>,
    get: impl FnOnce(&str) -> CodedResult<String>,
) -> Result<RegistrationView, RegistrationRefusal> {
    let Some(c) = commitment else {
        return Ok(not_registered());
    };
    status_from_coded(get(COMMITMENT_PATH), c)
}

fn auth_manager(
    app: &tauri::AppHandle,
) -> Result<tauri::State<'_, crate::oidc::AuthState>, String> {
    tauri::Manager::try_state::<crate::oidc::AuthState>(app)
        .ok_or_else(|| "internal: managed state unavailable".to_string())
}

/// **membership_stark_register**: register this device's membership commitment with Citrate's
/// identity service (the KYC-individual attestor) for the signed-in member. Sends the commitment
/// only; idempotent for the same commitment.
/// Data source: the sealed member seed's public commitment (`<app data>/membership/`) and the
/// identity API (`POST /membership/stark/commitment`, the signed-in member's session).
#[tauri::command]
pub async fn membership_stark_register(
    app: tauri::AppHandle,
) -> Result<RegistrationView, RegistrationRefusal> {
    // The refusal travels inside the blocking call's `Ok`, so its `stop` field reaches the card.
    crate::blocking::off_main(move || {
        Ok((|| {
            let id = super::membership_stark::identity_with_app(&app)?;
            let auth = auth_manager(&app)?;
            register_coded(id.commitment.as_deref(), |path, body| {
                auth.0.post_json_to_authority_coded(path, body)
            })
        })())
    })
    .await
    .map_err(RegistrationRefusal::from)?
}

/// **membership_stark_registration**: where this device's membership commitment stands with
/// identity (none, queued, on chain, revoked, or another commitment registered).
/// Data source: the sealed member seed's public commitment and the identity API
/// (`GET /membership/stark/commitment`, the signed-in member's session).
#[tauri::command]
pub async fn membership_stark_registration(
    app: tauri::AppHandle,
) -> Result<RegistrationView, RegistrationRefusal> {
    crate::blocking::off_main(move || {
        Ok((|| {
            let id = super::membership_stark::identity_with_app(&app)?;
            let auth = auth_manager(&app)?;
            status_coded(id.commitment.as_deref(), |path| {
                auth.0.get_json_from_authority_coded(path)
            })
        })())
    })
    .await
    .map_err(RegistrationRefusal::from)?
}

#[cfg(test)]
#[path = "membership_stark_register_tests.rs"]
mod tests;
