// created: 2026-12-15 | branch: feat/v60-l0-wp10k-signing-door-account-rule
// author: Larry Klosowski (L0 lane; Claude Fable 5.2)
// status: active
//! The account rule of the network this build targets, checked at the one signing door.
//!
//! The ceremony signs a transaction with one key (secp256k1). A network that publishes a
//! post-quantum account stack moves every account action through those accounts: there a
//! single-key transaction is admitted only as a zero-value call to the account factory or the
//! EntryPoint. So on such a network the ceremony refuses a transaction whose target or value is
//! outside that, before the vault is read and before any RPC round trip, with a sentence the
//! member can read.
//!
//! What is checked is the target address and the value, nothing else. The fee, the call data and
//! what the call does are not judged here: the network's own rules decide those, and a
//! transaction that passes this check can still be refused by the network.
//!
//! The app installs the rule once at startup from its network profile
//! ([`install_account_rule`]). A profile that cannot be read installs [`AccountRule::Unknown`],
//! which refuses every transaction. A process that never installs one (tests, other apps on this
//! kit) is not restricted here, the same as the network gate in [`crate::rpc`].
//!
//! Messages and typed data are not chain writes and are not judged here.

/// What kind of account the target network moves actions through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountRule {
    /// Single-key accounts are the network's account model: nothing is refused here.
    SingleKey,
    /// The network publishes a post-quantum account stack. A single-key transaction passes this
    /// rule only when its value is zero and its target is one of these two addresses.
    PqAccounts {
        entry_point: [u8; 20],
        factory: [u8; 20],
    },
    /// The network could not be read: no transaction is signed.
    Unknown,
}

/// What the member reads when a single-key transaction is refused on a network with post-quantum
/// accounts.
pub const NOT_ON_NETWORK: &str = "This action is not available on this network: account actions here go through post-quantum accounts, and this is a single-key transaction. Nothing was signed.";

/// What the member reads when the network could not be read.
pub const NETWORK_UNKNOWN: &str = "This build could not read which network it targets, so no transaction is signed. Nothing was signed.";

static RULE: std::sync::OnceLock<AccountRule> = std::sync::OnceLock::new();

#[cfg(test)]
thread_local! {
    static TEST_RULE: std::cell::RefCell<Option<AccountRule>> = const { std::cell::RefCell::new(None) };
}

/// Install the process-wide account rule. The first install wins; returns `false` when one was
/// already installed (the earlier one stays).
pub fn install_account_rule(rule: AccountRule) -> bool {
    RULE.set(rule).is_ok()
}

/// The installed account rule, if any.
pub fn account_rule() -> Option<AccountRule> {
    #[cfg(test)]
    if let Some(r) = TEST_RULE.with(|t| t.borrow().clone()) {
        return Some(r);
    }
    RULE.get().cloned()
}

/// Tests only: the rule for the calling thread, until the returned guard is dropped.
#[cfg(test)]
pub(crate) fn rule_for_this_thread(rule: AccountRule) -> impl Drop {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_RULE.with(|t| *t.borrow_mut() = None);
        }
    }
    TEST_RULE.with(|t| *t.borrow_mut() = Some(rule));
    Reset
}

/// `0x` + 40 hex as 20 bytes; anything else is `None`.
pub fn parse_address(s: &str) -> Option<[u8; 20]> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    if h.len() != 40 {
        return None;
    }
    let bytes = hex::decode(h).ok()?;
    <[u8; 20]>::try_from(bytes.as_slice()).ok()
}

/// The rule for a network that publishes a post-quantum account stack at these two addresses.
/// A malformed or zero address gives [`AccountRule::Unknown`] (no transaction is signed).
pub fn pq_accounts_rule(entry_point: &str, factory: &str) -> AccountRule {
    match (parse_address(entry_point), parse_address(factory)) {
        (Some(e), Some(f)) if e != [0u8; 20] && f != [0u8; 20] => AccountRule::PqAccounts {
            entry_point: e,
            factory: f,
        },
        _ => AccountRule::Unknown,
    }
}

/// Whether a single-key transaction to `to` (or a contract creation, `None`) carrying `value`
/// may be signed under `rule`. `None` (no rule installed) refuses nothing. The error is the
/// sentence for the member.
pub fn check_transaction(
    rule: Option<&AccountRule>,
    to: Option<&[u8; 20]>,
    value: u128,
) -> Result<(), &'static str> {
    match rule {
        None | Some(AccountRule::SingleKey) => Ok(()),
        Some(AccountRule::Unknown) => Err(NETWORK_UNKNOWN),
        Some(AccountRule::PqAccounts {
            entry_point,
            factory,
        }) => match to {
            Some(t) if value == 0 && (t == entry_point || t == factory) => Ok(()),
            _ => Err(NOT_ON_NETWORK),
        },
    }
}

/// [`check_transaction`] for a ceremony intent, for the early answer before a card opens. Only a
/// transaction intent that decodes is judged; the signer judges every transaction again.
pub fn check_intent(
    rule: Option<&AccountRule>,
    intent: &crate::ceremony::SignatureIntent,
) -> Result<(), &'static str> {
    if intent.kind != crate::ceremony::IntentKind::Transaction {
        return Ok(());
    }
    match crate::txdecode::decode_transaction(&intent.raw) {
        Some((tx, _)) => check_transaction(rule, tx.to.as_ref(), tx.value),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "pq_network_tests.rs"]
mod tests;
