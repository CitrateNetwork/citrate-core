//! L0-WP10x (L0 Cargo seam for L3-WP03, session unlock with the OS authenticator; owner Q2/Q3
//! answered): the platform presence crates L3's backends call are linked here, and nothing else.
//! No call site: the policy module and the backends are L3's (`lanes/l3/**`). These compile tests
//! name the types L3 uses, so a build that loses a crate or a feature fails here first.
//!
//! - macOS: `objc2-local-authentication` 0.3.2 (`LAContext`, `LAError`, with `block2` for the
//!   evaluate-policy reply block), default features off.
//! - Windows: the `windows` 0.61 crate already in the lock, with `Security_Credentials_UI` and
//!   `Foundation` (Windows Hello `UserConsentVerifier`).
//! - Linux: none (owner Q2: browser passkey sign-in each launch; opt-in keyring resume).
//!
//! Data source (Rule 7): none here; L3's backends read the OS authenticator.

#[cfg(all(test, target_os = "macos"))]
mod macos {
    #[test]
    fn local_authentication_types_resolve() {
        use objc2_local_authentication::{LAContext, LAError};
        assert!(std::any::type_name::<LAContext>().ends_with("LAContext"));
        assert!(std::any::type_name::<LAError>().ends_with("LAError"));
    }
}

#[cfg(all(test, windows))]
mod windows_hello {
    #[test]
    fn user_consent_verifier_type_resolves() {
        use windows::Security::Credentials::UI::UserConsentVerifier;
        assert!(std::any::type_name::<UserConsentVerifier>().ends_with("UserConsentVerifier"));
    }
}
