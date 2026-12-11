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
//!
//! **`tls_group` (WP07 step 3).** Each group in the provider is wrapped so that a client handshake
//! that completes its key exchange records which group it used: a per-process count of
//! post-quantum and classical key exchanges, the last group, and one stderr line the first time
//! each group is used (`[tls] tls_group=X25519MLKEM768 (post-quantum hybrid)`, or
//! `... (classical)`). That line is the per-OS runtime proof. The wrapper only observes: the key
//! shares, the hybrid X25519 reuse and the secrets are the aws-lc-rs ones, unchanged.

use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use rustls::crypto::{
    aws_lc_rs, ActiveKeyExchange, CryptoProvider, SharedSecret, SupportedKxGroup,
};
use rustls::{Error, NamedGroup, ProtocolVersion, SupportedCipherSuite, SupportedProtocolVersion};

/// The diagnostic switch that drops the post-quantum groups (exactly `1`; anything else is off).
pub(crate) const CLASSICAL_ONLY_ENV: &str = "CITRATE_TLS_CLASSICAL_ONLY";

/// The key exchange groups Core offers, in order. The hybrid group is first. Each is the
/// aws-lc-rs group inside a [`Recorded`] wrapper (the `tls_group` metric).
fn kx_groups() -> Vec<&'static dyn SupportedKxGroup> {
    static GROUPS: OnceLock<[Recorded; 4]> = OnceLock::new();
    GROUPS
        .get_or_init(|| {
            [
                Recorded(aws_lc_rs::kx_group::X25519MLKEM768),
                Recorded(aws_lc_rs::kx_group::X25519),
                Recorded(aws_lc_rs::kx_group::SECP256R1),
                Recorded(aws_lc_rs::kx_group::SECP384R1),
            ]
        })
        .iter()
        .map(|g| g as &'static dyn SupportedKxGroup)
        .collect()
}

// ---- tls_group: which key exchange group each client handshake used ----

/// A provider group that records the group of every key exchange it completes. Everything else
/// is the inner group's.
#[derive(Debug)]
struct Recorded(&'static dyn SupportedKxGroup);

impl SupportedKxGroup for Recorded {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        Ok(Box::new(RecordedKx(self.0.start()?)))
    }

    fn name(&self) -> NamedGroup {
        self.0.name()
    }

    fn fips(&self) -> bool {
        self.0.fips()
    }

    fn usable_for_version(&self, version: ProtocolVersion) -> bool {
        self.0.usable_for_version(version)
    }
}

/// An in-progress key exchange from a [`Recorded`] group.
struct RecordedKx(Box<dyn ActiveKeyExchange>);

impl ActiveKeyExchange for RecordedKx {
    fn complete(self: Box<Self>, peer_pub_key: &[u8]) -> Result<SharedSecret, Error> {
        let group = self.0.group();
        let secret = self.0.complete(peer_pub_key)?;
        record(group);
        Ok(secret)
    }

    fn complete_for_tls_version(
        self: Box<Self>,
        peer_pub_key: &[u8],
        tls_version: &SupportedProtocolVersion,
    ) -> Result<SharedSecret, Error> {
        let group = self.0.group();
        let secret = self.0.complete_for_tls_version(peer_pub_key, tls_version)?;
        record(group);
        Ok(secret)
    }

    fn hybrid_component(&self) -> Option<(NamedGroup, &[u8])> {
        self.0.hybrid_component()
    }

    /// The server chose the classical half of the hybrid share (X25519): record that group.
    fn complete_hybrid_component(
        self: Box<Self>,
        peer_pub_key: &[u8],
    ) -> Result<SharedSecret, Error> {
        let group = self.0.hybrid_component().map(|(g, _)| g);
        let secret = self.0.complete_hybrid_component(peer_pub_key)?;
        if let Some(g) = group {
            record(g);
        }
        Ok(secret)
    }

    fn pub_key(&self) -> &[u8] {
        self.0.pub_key()
    }

    fn group(&self) -> NamedGroup {
        self.0.group()
    }
}

static PQ_EXCHANGES: AtomicU64 = AtomicU64::new(0);
static CLASSICAL_EXCHANGES: AtomicU64 = AtomicU64::new(0);
/// The last group as its IANA code point; 0 = none yet (0 is not an assigned group).
static LAST_GROUP: AtomicU16 = AtomicU16::new(0);
/// Groups already announced on stderr (one line per group per process).
static ANNOUNCED: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// The `tls_group` metric of this process: key exchanges completed by Core's TLS clients.
/// Read by the tests today; the diagnostics bundle field is a follow-up L0 seam (the bundle's
/// field list is privacy-reviewed), so outside tests the stderr line is the surface.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TlsGroupStats {
    /// Key exchanges on a post-quantum (ML-KEM, alone or hybrid) group.
    pub post_quantum: u64,
    /// Key exchanges on a classical group (the transition fallback).
    pub classical: u64,
    /// The group of the most recent key exchange, if any.
    pub last: Option<NamedGroup>,
}

/// Read the `tls_group` metric.
#[cfg(test)]
pub(crate) fn tls_group() -> TlsGroupStats {
    let last = match LAST_GROUP.load(Ordering::Relaxed) {
        0 => None,
        code => Some(NamedGroup::from(code)),
    };
    TlsGroupStats {
        post_quantum: PQ_EXCHANGES.load(Ordering::Relaxed),
        classical: CLASSICAL_EXCHANGES.load(Ordering::Relaxed),
        last,
    }
}

/// The log line for a group: `tls_group=<name> (<kind>)`.
pub(crate) fn tls_group_line(g: NamedGroup) -> String {
    let kind = if g == NamedGroup::X25519MLKEM768 || g == NamedGroup::secp256r1MLKEM768 {
        "post-quantum hybrid"
    } else if is_post_quantum(g) {
        "post-quantum"
    } else {
        "classical"
    };
    format!("tls_group={g:?} ({kind})")
}

fn record(g: NamedGroup) {
    if is_post_quantum(g) {
        PQ_EXCHANGES.fetch_add(1, Ordering::Relaxed);
    } else {
        CLASSICAL_EXCHANGES.fetch_add(1, Ordering::Relaxed);
    }
    let code = u16::from(g);
    LAST_GROUP.store(code, Ordering::Relaxed);
    // A poisoned lock only costs the log line; the counts above are already recorded.
    if let Ok(mut seen) = ANNOUNCED.lock() {
        if !seen.contains(&code) {
            seen.push(code);
            eprintln!("[tls] {}", tls_group_line(g));
        }
    }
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
}

static INSTALL: OnceLock<()> = OnceLock::new();

/// Install [`provider`] as the process default, once per process. Safe to call more than once;
/// later calls do nothing. A foreign default aborts startup before clients can be created.
pub(crate) fn install() -> Installed {
    INSTALL.get_or_init(|| {
        provider().install_default().unwrap_or_else(|_| {
            panic!("foreign TLS provider installed before Citrate; refusing to start")
        });
    });
    Installed::Ours
}
