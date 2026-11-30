//! L9-WP07 (AR-E15.3, E15.6; federation crypto profile P-TLS): the one TLS crypto provider for
//! every Rust HTTPS client in Core.
//!
//! Core's clients are ureq 3 (OIDC, JWKS, model downloads, RPC and the rest) and reqwest 0.13
//! (the updater plugin). Neither is given a provider explicitly: ureq takes the process default
//! and otherwise falls back to `ring`; reqwest (built with `rustls-no-provider`) takes the process
//! default, and the updater installs `ring` only when no default exists. `ring` offers classical
//! key exchange only. So [`install`] runs first thing in `run()` and `svc_main()`, before the
//! builder and before any client exists, and every client after that uses this provider:
//!
//! - rustls's `aws-lc-rs` backend (already compiled into Core for `jsonwebtoken`);
//! - key exchange groups, in offer order: **X25519MLKEM768** (ML-KEM-768, FIPS 203, combined with
//!   X25519), then X25519, P-256, P-384 as the transition fallback (ADR X-TLS-FALLBACK). A TLS 1.3
//!   server that supports the hybrid group selects it on the first flight;
//! - TLS 1.3 only, with the AES-GCM suites of SP 800-52 Rev. 2 (TLS_AES_256_GCM_SHA384,
//!   TLS_AES_128_GCM_SHA256). No TLS 1.2 suite is in the provider, so TLS 1.2 is never offered
//!   (P-TLS: "TLS 1.2 and below are refused").
//!
//! Certificate verification is not touched: each client keeps its own verifier (webpki roots for
//! ureq, the platform verifier for reqwest). The updater's minisign check is separate and unchanged.
//!
//! `CITRATE_TLS_CLASSICAL_ONLY=1` drops the post-quantum groups. It exists only to diagnose a
//! middlebox that drops large ClientHellos, and says so on stderr every time a process uses it.

use std::sync::Once;

use rustls::crypto::{aws_lc_rs, CryptoProvider, SupportedKxGroup};
use rustls::{NamedGroup, SupportedCipherSuite};

/// The diagnostic switch that drops the post-quantum groups (exactly `1`; anything else is off).
pub(crate) const CLASSICAL_ONLY_ENV: &str = "CITRATE_TLS_CLASSICAL_ONLY";

/// The key exchange groups Core offers, in order. The hybrid group is first.
fn kx_groups() -> Vec<&'static dyn SupportedKxGroup> {
    vec![
        aws_lc_rs::kx_group::X25519MLKEM768,
        aws_lc_rs::kx_group::X25519,
        aws_lc_rs::kx_group::SECP256R1,
        aws_lc_rs::kx_group::SECP384R1,
    ]
}

fn cipher_suites() -> Vec<SupportedCipherSuite> {
    vec![
        aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384,
        aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256,
    ]
}

/// Whether `value` (of [`CLASSICAL_ONLY_ENV`]) turns the post-quantum groups off.
pub(crate) fn classical_only_from(value: Option<&str>) -> bool {
    value.map(str::trim) == Some("1")
}

/// Whether `g` is a post-quantum (ML-KEM, alone or hybrid) key exchange group.
pub(crate) fn is_post_quantum(g: NamedGroup) -> bool {
    matches!(
        g,
        NamedGroup::X25519MLKEM768
            | NamedGroup::secp256r1MLKEM768
            | NamedGroup::MLKEM512
            | NamedGroup::MLKEM768
            | NamedGroup::MLKEM1024
    )
}

/// The provider, with (`classical_only = false`) or without the post-quantum groups.
pub(crate) fn provider_for(classical_only: bool) -> CryptoProvider {
    let mut kx = kx_groups();
    if classical_only {
        kx.retain(|g| !is_post_quantum(g.name()));
    }
    CryptoProvider {
        cipher_suites: cipher_suites(),
        kx_groups: kx,
        ..aws_lc_rs::default_provider()
    }
}

/// The provider for this process: hybrid first, unless the diagnostic switch is set.
pub(crate) fn provider() -> CryptoProvider {
    let classical = classical_only_from(std::env::var(CLASSICAL_ONLY_ENV).ok().as_deref());
    if classical {
        eprintln!(
            "[tls] {CLASSICAL_ONLY_ENV}=1: post-quantum key exchange is OFF for this process \
             (diagnostic only; unset it to restore X25519MLKEM768)"
        );
    }
    provider_for(classical)
}

/// What [`install`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Installed {
    /// This call installed Core's provider as the process default.
    Ours,
    /// A default was already installed by something else; it is left in place.
    Other,
}

static INSTALL: Once = Once::new();

/// Install [`provider`] as the process default, once per process. Safe to call more than once;
/// later calls do nothing. Returns whether the default now in place is Core's.
pub(crate) fn install() -> Installed {
    INSTALL.call_once(|| {
        // Err only means a default was already installed. If it is not Core's, say so once:
        // the clients then use whatever that provider offers.
        if provider().install_default().is_err() && current() == Installed::Other {
            eprintln!(
                "[tls] another TLS provider was installed first; post-quantum key exchange is \
                 not guaranteed for this process"
            );
        }
    });
    current()
}

/// Whether the installed process default is Core's provider (same groups, same suites, in order).
pub(crate) fn current() -> Installed {
    match CryptoProvider::get_default() {
        Some(p) if is_ours(p) => Installed::Ours,
        _ => Installed::Other,
    }
}

fn is_ours(p: &CryptoProvider) -> bool {
    let want = provider_for(false);
    let want_classical = provider_for(true);
    let groups: Vec<NamedGroup> = p.kx_groups.iter().map(|g| g.name()).collect();
    let suites: Vec<_> = p.cipher_suites.iter().map(|s| s.suite()).collect();
    let same_suites = suites
        == want
            .cipher_suites
            .iter()
            .map(|s| s.suite())
            .collect::<Vec<_>>();
    let same_groups = groups == want.kx_groups.iter().map(|g| g.name()).collect::<Vec<_>>()
        || groups
            == want_classical
                .kx_groups
                .iter()
                .map(|g| g.name())
                .collect::<Vec<_>>();
    same_suites && same_groups
}
