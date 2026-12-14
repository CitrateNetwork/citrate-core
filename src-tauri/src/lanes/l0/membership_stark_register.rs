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
//! every [`POLL_SECS`] for at most [`POLL_TRIES`] tries (inside identity's 120 status reads per
//! member per hour), and the mint is offered only once identity reports `committed` with a
//! current verification. The mint itself still rebuilds the member tree from the chain and finds
//! the commitment there before it proves (`membership_stark::prove_for`), so this status is a
//! signal to go on, never a substitute for the chain.
//!
//! **What is sent: the commitment only.** The commitment is public (it is the leaf the registry
//! publishes). The seed and the secret never leave the sealed store: the command reads the
//! device's [`super::membership_stark::IdentityView`], which carries the commitment and nothing
//! else, and [`register_body`] writes exactly one field. The webview passes no argument.
//!
//! Data source (Rule 7): the identity API (`/membership/stark/commitment`) for the signed-in
//! member (the pinned issuer, `AuthManager::*_coded`), and the sealed member seed's commitment in
//! `<app data>/membership/`.

use serde::Serialize;
use serde_json::{json, Value};

use crate::oidc::{AuthError, CodedError, CodedResult};

/// identity's STARK membership route.
pub const COMMITMENT_PATH: &str = "/membership/stark/commitment";
/// How often the card asks identity whether the commitment is on chain (mirrored in
/// `src/identity/starkRegister.ts`).
pub const POLL_SECS: u64 = 30;
/// How many times it asks before it stops and says so (40 x 30 s = 20 minutes: two default
/// flush windows plus the root post's inclusion; 40 reads stay inside identity's 120 per hour).
pub const POLL_TRIES: u32 = 40;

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
    s.len() == 98
        && s.starts_with("0x")
        && s[2..].bytes().all(|b| b.is_ascii_hexdigit())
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
    let bad = || "Citrate's identity service sent an answer Core does not understand; nothing on this device changed.".to_string();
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

/// The member's registration from a `GET` answer: 404 is [`RegistrationState::None`].
pub fn status_from(got: CodedResult<String>, ours: &str) -> Result<RegistrationView, String> {
    match got {
        Ok(body) => read_view(&body, ours),
        Err(CodedError {
            error: AuthError::Rejected(404),
            ..
        }) => Ok(RegistrationView {
            state: RegistrationState::None,
            kyc_status: None,
            kyc_expires_at: None,
            attestor: None,
            leaf_index: None,
            mint_ready: false,
            message: "Not registered with Citrate yet.".into(),
        }),
        Err(e) => Err(register_error(e, false)),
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
                (403, k) if KYC_STATUSES.contains(&k) => kyc_sentence(k).to_string(),
                (403, _) => "Citrate's identity service refused the registration for your account. Check that your identity verification is complete and current.".to_string(),
                (409, "commitment_already_registered") => "Your Citrate identity already has a different membership identity registered, from another device or an earlier install. Mint from that device. Replacing it from this device is not available in this version.".to_string(),
                (409, "person_has_other_account") => "Your verified identity is linked to another Citrate account. Sign in with that account to register your membership.".to_string(),
                (409, _) => "This device's membership commitment is already in use, so it cannot be registered for you. Contact support.".to_string(),
                (429, "rotate_too_soon") => "Your membership identity was changed recently; it can be changed again later.".to_string(),
                (429, _) => "Too many registration requests. Wait an hour and try again.".to_string(),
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
pub fn register_with(
    commitment: Option<&str>,
    post: impl FnOnce(&str, &str) -> CodedResult<String>,
) -> Result<RegistrationView, String> {
    let c = commitment.ok_or_else(|| {
        "Create your membership identity on this device first; nothing was sent.".to_string()
    })?;
    let body = register_body(c)?;
    let answer = post(COMMITMENT_PATH, &body).map_err(|e| register_error(e, true))?;
    let view = read_view(&answer, c)?;
    if view.state == RegistrationState::Elsewhere {
        return Err("Citrate's identity service answered for a different membership identity than this device's; nothing on this device changed. Try again.".into());
    }
    Ok(view)
}

/// Read the registration of `commitment` through `get`. `None` (no identity on this device) asks
/// nothing and reports not registered.
pub fn status_with(
    commitment: Option<&str>,
    get: impl FnOnce(&str) -> CodedResult<String>,
) -> Result<RegistrationView, String> {
    let Some(c) = commitment else {
        return status_from(Err(CodedError::bare(AuthError::Rejected(404))), "");
    };
    status_from(get(COMMITMENT_PATH), c)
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
pub async fn membership_stark_register(app: tauri::AppHandle) -> Result<RegistrationView, String> {
    crate::blocking::off_main(move || {
        let id = super::membership_stark::identity_with_app(&app)?;
        let auth = auth_manager(&app)?;
        register_with(id.commitment.as_deref(), |path, body| {
            auth.0.post_json_to_authority_coded(path, body)
        })
    })
    .await
}

/// **membership_stark_registration**: where this device's membership commitment stands with
/// identity (none, queued, on chain, revoked, or another commitment registered).
/// Data source: the sealed member seed's public commitment and the identity API
/// (`GET /membership/stark/commitment`, the signed-in member's session).
#[tauri::command]
pub async fn membership_stark_registration(
    app: tauri::AppHandle,
) -> Result<RegistrationView, String> {
    crate::blocking::off_main(move || {
        let id = super::membership_stark::identity_with_app(&app)?;
        let auth = auth_manager(&app)?;
        status_with(id.commitment.as_deref(), |path| {
            auth.0.get_json_from_authority_coded(path)
        })
    })
    .await
}

#[cfg(test)]
#[path = "membership_stark_register_tests.rs"]
mod tests;
