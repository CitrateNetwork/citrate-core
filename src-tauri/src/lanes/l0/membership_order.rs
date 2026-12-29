//! CORE-ONBOARD-064 (lead decision 2026-12-20, option 1): the member's current membership order,
//! read from core-membership with the member's identity token, so onboarding can say "Paid.
//! Verify your ID to start producing and earning" right after payment instead of waiting for the
//! bond on chain.
//!
//! Data source (Rule 7): core-membership `GET /api/orders/current` (core-membership#104), which
//! accepts the Core app's id_token (audience `citrate-core`) on that one read route and answers
//! the order of the token's own subject. The token goes only to the pinned membership host, on
//! that fixed path (`oidc::AuthManager::get_membership_order`).
//!
//! Only two fields of the answer cross to the webview: the order state and the issuance state,
//! each a short lowercase word. No order id, no dates, no labels. Every failure is `unread`,
//! never "not paid" (Rule 1): the caller then shows what the chain says.

use crate::oidc::AuthError;
use serde::Serialize;

/// What the app knows about the member's order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MembershipOrder {
    /// `order` (an order exists), `none` (core-membership says there is none), or `unread`.
    pub kind: &'static str,
    /// The order's state (`paid`, `granting`, `granted`, `active`, `renewed`, `lapsed`, ...),
    /// for `order` only.
    #[serde(rename = "orderState")]
    pub order_state: Option<String>,
    /// Why a paid order is not granted yet (`waiting_for_kyc`, `waiting_for_member_account`,
    /// `queued`, ...), for `order` only and only when core-membership says.
    #[serde(rename = "issuanceState")]
    pub issuance_state: Option<String>,
    /// For `unread`: a short reason for "Details for support" (never a token or a body).
    pub detail: Option<String>,
}

impl MembershipOrder {
    fn unread(detail: &str) -> Self {
        MembershipOrder {
            kind: "unread",
            order_state: None,
            issuance_state: None,
            detail: Some(detail.to_string()),
        }
    }
}

/// A state word as core-membership writes it: 1 to 40 of `a-z` and `_`. Anything else is not
/// carried.
fn state_word(v: Option<&serde_json::Value>) -> Option<String> {
    let s = v?.as_str()?;
    (!s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .then(|| s.to_string())
}

/// Map core-membership's answer (or the kit's refusal to send) to a [`MembershipOrder`].
pub(crate) fn parse_order(answer: Result<(u16, String), AuthError>) -> MembershipOrder {
    let (status, body) = match answer {
        Ok(a) => a,
        Err(AuthError::NotSignedIn) => return MembershipOrder::unread("not signed in"),
        Err(AuthError::Unauthorized) => {
            return MembershipOrder::unread("no current identity token: sign in again to refresh")
        }
        Err(AuthError::Rejected(400)) => {
            return MembershipOrder::unread("the membership host is not a pinned one")
        }
        Err(_) => return MembershipOrder::unread("core-membership could not be reached"),
    };
    match status {
        204 => MembershipOrder {
            kind: "none",
            order_state: None,
            issuance_state: None,
            detail: None,
        },
        200 => {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else {
                return MembershipOrder::unread("core-membership answered something unreadable");
            };
            let Some(order_state) = state_word(v.get("orderState")) else {
                return MembershipOrder::unread("core-membership answered without an order state");
            };
            MembershipOrder {
                kind: "order",
                order_state: Some(order_state),
                issuance_state: state_word(v.get("issuance").and_then(|i| i.get("state"))),
                detail: None,
            }
        }
        401 => MembershipOrder::unread("core-membership refused the identity token (HTTP 401)"),
        s => MembershipOrder::unread(&format!("core-membership answered HTTP {s}")),
    }
}

/// `membership_order_current`: the member's current order (see the module docs). Read only.
/// Data source: core-membership `GET /api/orders/current` on the pinned membership host, with the
/// member's identity id_token (core-membership#104).
#[tauri::command]
pub async fn membership_order_current(app: tauri::AppHandle) -> Result<MembershipOrder, String> {
    let cfg = crate::config::config_read_sync(app.clone())?;
    // The pinned membership base (kit config); the kit pins it again before sending.
    let base = cfg.membership_origin();
    crate::blocking::off_main(move || {
        let answer = match tauri::Manager::try_state::<crate::oidc::AuthState>(&app) {
            Some(auth) => auth.0.get_membership_order(&base),
            None => Err(AuthError::Unavailable),
        };
        Ok(parse_order(answer))
    })
    .await
}

#[cfg(test)]
#[path = "membership_order_tests.rs"]
mod tests;
