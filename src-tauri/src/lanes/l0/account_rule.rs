// created: 2026-12-15 | branch: feat/v60-l0-wp10k-signing-door-account-rule
// author: Larry Klosowski (L0 lane; Claude Fable 5.2)
// status: active
//! The account rule the signing door applies ([`citrate_core_kit::pq_network`]), built from the
//! network profile this build targets and installed once at startup, beside the network gate.
//! Data source: the compiled-in network profile (`network_profile::active`), its `pqAccounts`.
use crate::network_profile::NetworkProfile;
use citrate_core_kit::pq_network::{self, AccountRule};

/// The rule on `profile`'s network. A profile that publishes a post-quantum account stack
/// (`pqAccounts`) passes a single-key transaction only when its value is zero and its target is
/// that stack's factory or EntryPoint (target and value are all that is checked); a malformed address there counts as unknown (no transaction is signed).
pub(crate) fn account_rule_of(profile: &NetworkProfile) -> AccountRule {
    match &profile.pq_accounts {
        None => AccountRule::SingleKey,
        Some(pq) => pq_network::pq_accounts_rule(&pq.entry_point, &pq.factory),
    }
}

/// Install the process-wide account rule for the active profile (app startup). A profile that
/// cannot be read installs the unknown rule, so no transaction is signed.
pub(crate) fn install() {
    let rule = match crate::network_profile::active() {
        Ok(p) => account_rule_of(p),
        Err(e) => {
            eprintln!("[network] {e}; no transaction will be signed");
            AccountRule::Unknown
        }
    };
    if !pq_network::install_account_rule(rule) {
        eprintln!("[network] the account rule was already installed");
    }
}

#[cfg(test)]
#[path = "account_rule_tests.rs"]
mod tests;
