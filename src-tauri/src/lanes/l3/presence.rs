//! L3-WP03 part a: session unlock and presence before money-path approvals, the policy half.
//!
//! Two decisions are made here, both BEFORE the existing call they guard, never in place of it:
//!
//! - **Resume** ([`gate_resume`]): before a returning member's vaulted refresh token is read
//!   (`auth_refresh`), the OS asks for user presence (Touch ID or the login password on macOS,
//!   Windows Hello on Windows). On Linux, which has no presence API, the default is a passkey
//!   sign-in in the browser on each launch; Settings may opt in to a silent keyring resume,
//!   labelled as weaker (owner answer L3 Q2, 2026-11-30 07:55Z). A denied or failed check keeps
//!   the member signed out: the refresh token is not read.
//! - **Money path** ([`gate_approval`]): before a SignatureCeremony approval of a transaction or
//!   typed data, presence is asked again, fresh every time with no time window (owner answer
//!   L3 Q3). The ceremony's own checks then run unchanged; `kit/src/ceremony.rs` is not edited.
//!   Message signatures (`personal_sign`, sign-in and link proofs) are not money path.
//!
//! The platform calls live behind [`PresenceCheck`]; their backends land with the L0 Cargo seam
//! (macOS LocalAuthentication, Windows `UserConsentVerifier`). Until a backend is wired the gate is
//! not called anywhere, so nothing changes at run time.
//!
//! Data sources (Rule 7): the OS presence API through [`PresenceCheck`], the member's Linux opt-in
//! setting, and the ceremony's own view of the request (`CeremonyView::kind`).
//!
//! Part c wires [`gate_resume`] and [`gate_approval`]; until then only the tests call them, hence
//! the dead-code allowance (the one `lanes/l1/workspace_default.rs` carried before its wiring).
#![cfg_attr(not(test), allow(dead_code))]

use citrate_core_kit::ceremony::IntentKind;

/// What one presence prompt returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// The OS confirmed the member is present.
    Verified,
    /// The member cancelled, failed, or the OS refused.
    Denied,
    /// This machine cannot ask (no presence API, nothing enrolled, no device password).
    Unavailable,
}

/// One OS presence prompt. Each call is a fresh prompt: an implementation never caches a result.
pub trait PresenceCheck {
    fn ask(&self, reason: &str) -> Presence;
}

/// The platform the app runs on, as far as presence is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

impl Platform {
    /// The platform this build runs on.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(target_os = "windows") {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }
}

/// How a returning member's session is resumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumePolicy {
    /// Ask the OS for presence, then read the refresh token.
    Presence,
    /// Sign in again with the passkey in the browser; the vaulted token is not used.
    PasskeySignIn,
    /// Linux opt-in: read the refresh token from the keyring with no prompt (weaker, labelled so).
    KeyringResume,
}

/// The resume policy for `platform`. `linux_keyring_opt_in` is the member's Settings choice and is
/// read only on Linux; macOS and Windows always ask for presence.
pub fn resume_policy(platform: Platform, linux_keyring_opt_in: bool) -> ResumePolicy {
    match platform {
        Platform::MacOs | Platform::Windows => ResumePolicy::Presence,
        Platform::Linux if linux_keyring_opt_in => ResumePolicy::KeyringResume,
        Platform::Linux => ResumePolicy::PasskeySignIn,
    }
}

/// What the launch does with a vaulted session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeDecision {
    /// Read the refresh token (the existing `auth_refresh` runs).
    ReadRefresh,
    /// Stay signed out; the member signs in with the passkey. The refresh token is not read.
    SignIn,
}

/// The reason text the OS prompt shows on resume.
pub const RESUME_REASON: &str = "unlock your Citrate session";

/// Decide a resume. Presence is asked only under [`ResumePolicy::Presence`], and only a
/// [`Presence::Verified`] answer lets the refresh token be read.
pub fn gate_resume(policy: ResumePolicy, check: &dyn PresenceCheck) -> ResumeDecision {
    match policy {
        ResumePolicy::KeyringResume => ResumeDecision::ReadRefresh,
        ResumePolicy::PasskeySignIn => ResumeDecision::SignIn,
        ResumePolicy::Presence => match check.ask(RESUME_REASON) {
            Presence::Verified => ResumeDecision::ReadRefresh,
            Presence::Denied | Presence::Unavailable => ResumeDecision::SignIn,
        },
    }
}

/// Whether approving a request of `kind` is a money-path approval (owner answer L3 Q3).
pub fn is_money_path(kind: IntentKind) -> bool {
    match kind {
        IntentKind::Transaction | IntentKind::TypedData => true,
        IntentKind::PersonalSign => false,
    }
}

/// Why a money-path approval did not go ahead. Nothing was signed and the request stays open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalRefused {
    /// The member cancelled or failed the OS prompt.
    PresenceDenied,
    /// This machine cannot ask for presence; approve after a passkey sign-in instead.
    PresenceUnavailable,
}

impl std::fmt::Display for ApprovalRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ApprovalRefused::PresenceDenied => {
                "The system did not confirm it is you, so nothing was signed. The request is still open."
            }
            ApprovalRefused::PresenceUnavailable => {
                "This device cannot confirm it is you, so nothing was signed. Sign in with your passkey, then approve again."
            }
        })
    }
}

/// The reason text the OS prompt shows before a money-path approval.
pub const APPROVAL_REASON: &str = "approve a transaction from your Citrate wallet";

/// Run before the existing approve call. A money-path request asks for presence every time (no
/// window, no cached answer); anything but [`Presence::Verified`] refuses before the ceremony is
/// touched, so the request is not consumed. Other requests pass without a prompt.
pub fn gate_approval(kind: IntentKind, check: &dyn PresenceCheck) -> Result<(), ApprovalRefused> {
    if !is_money_path(kind) {
        return Ok(());
    }
    match check.ask(APPROVAL_REASON) {
        Presence::Verified => Ok(()),
        Presence::Denied => Err(ApprovalRefused::PresenceDenied),
        Presence::Unavailable => Err(ApprovalRefused::PresenceUnavailable),
    }
}

#[cfg(test)]
#[path = "presence_tests.rs"]
mod tests;
