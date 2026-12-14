//! The 40204 address book — ONE source for every pin in this app.
//!
//! # Why this module exists
//!
//! The same contract addresses were hardcoded in two places here
//! (`grant_status.rs` and `node.rs`), and in three more outside this repo (the
//! droplet signer env, Vercel, core-membership's constants). A reroll moves them,
//! and on 2026-07-28 a stale `CitrateMemberSBT` pin cost most of a day: the address
//! had no code, so the grant's uniqueness probe threw before the treasury signer
//! was ever reached, and every paid order silently bounced back to `paid`.
//!
//! The book here is GENERATED from `citrate-chain/contracts/addresses/40204.json`
//! by `scripts/sync-addresses.py`. It is embedded at compile time, so a packaged
//! desktop build carries the pins it was built with — no network read, no drift
//! between what the app shows and what it was shipped with.
//!
//! **Do not hand-edit `addresses/40204.json`.** Re-run the sync script; the
//! `generated_book_is_not_hand_edited` test below is the tripwire.

use std::sync::OnceLock;

/// The generated book, embedded at compile time.
const BOOK_JSON: &str = include_str!("../addresses/40204.json");

#[derive(serde::Deserialize)]
struct Book {
    #[serde(rename = "chainId")]
    #[allow(dead_code)] // read by chain_id() (a verify-addrs accessor + test tripwire)
    chain_id: u64,
    /// Block-0 hash of the chain this book (and so this build) targets. A reroll
    /// with the same chain id moves it, so it is what tells a stale build apart.
    #[serde(rename = "genesisHash")]
    genesis_hash: String,
    /// CUTOVER B-13: `"tok1b"` for a book generated from the TOK1B block-0 root book (X22 shape),
    /// absent for an r1007-shaped book. See [`checked`].
    #[serde(rename = "bookKind", default)]
    book_kind: Option<String>,
    addresses: Addresses,
}

/// The r1007 contracts the TOK1B block 0 does not carry.
const R1007_ONLY: [&str; 5] = [
    "CitrateMemberSBT",
    "MembershipStakeVault",
    "ValidatorRegistry",
    "CitrateWalletFactory",
    "ContributionAccounting",
];

/// CUTOVER B-13: an r1007 book (no `bookKind`) must pin every r1007 contract, as before; a TOK1B
/// book (`bookKind` "tok1b") must pin none of them (the TOK1B block 0 has none: their accessors then
/// read empty, "not on this network", and every reader fails closed on the empty address); any
/// other kind is refused.
fn checked(b: Book) -> Result<Book, String> {
    let a = &b.addresses;
    let r1007 = [
        a.citrate_member_sbt.as_str(),
        a.membership_stake_vault.as_str(),
        a.validator_registry.as_str(),
        a.citrate_wallet_factory.as_str(),
        a.contribution_accounting.as_str(),
    ];
    let named: Vec<&str> = R1007_ONLY
        .iter()
        .zip(r1007)
        .filter(|(_, v)| !v.is_empty())
        .map(|(n, _)| *n)
        .collect();
    match b.book_kind.as_deref() {
        None if named.len() == R1007_ONLY.len() => Ok(b),
        None => Err(format!(
            "an r1007 book must pin {}; it pins only {}",
            R1007_ONLY.join(", "),
            named.join(", ")
        )),
        Some("tok1b") if named.is_empty() => Ok(b),
        Some("tok1b") => Err(format!(
            "a TOK1B book names r1007 contracts: {}",
            named.join(", ")
        )),
        Some(k) => Err(format!("unknown bookKind {k:?}")),
    }
}

#[derive(serde::Deserialize)]
struct Addresses {
    #[serde(rename = "CitrateMemberSBT", default)]
    citrate_member_sbt: String,
    #[serde(rename = "MembershipStakeVault", default)]
    membership_stake_vault: String,
    #[serde(rename = "ValidatorRegistry", default)]
    validator_registry: String,
    #[serde(rename = "CitrateWalletFactory", default)]
    citrate_wallet_factory: String,
    /// Reroll fan-out (2026-10-05): the contribution claim target, previously a literal in
    /// `earnings.rs` that drifted from the book.
    #[serde(rename = "ContributionAccounting", default)]
    contribution_accounting: String,
    /// Optional (L0-WP10t): the TOK1B block 0 leaves IPFSIncentives out (it deploys later by
    /// governance), so absent means "not available on this network", never a guessed address.
    #[serde(rename = "IPFSIncentivesV3", default)]
    ipfs_incentives_v3: String,
    #[serde(rename = "PatronageLedger", default)]
    patronage_ledger: String,
    #[serde(rename = "ModelCooperative", default)]
    #[allow(dead_code)] // read by model_cooperative() (canonical SETL-S3 accessor)
    model_cooperative: String,
    #[serde(rename = "ModelRegistry", default)]
    model_registry: String,
    #[serde(rename = "SkillRegistry", default)]
    skill_registry: String,
    /// HUP-S1.5: absent from the book until the post-reroll redeploy pins it (federation F-4).
    #[serde(rename = "InferenceRouter", default)]
    inference_router: String,
    /// HUP-S7.4: optional. Absent or empty means "not available in this build".
    #[serde(rename = "AgentSBT", default)]
    agent_sbt: String,
    #[serde(rename = "OrganizationSBT", default)]
    organization_sbt: String,
    /// 0.6.0 FLM-CORE-1: optional. Absent until the book carries it (the 0.6.0 genesis); the
    /// offers read model then reports the market as not available in this build.
    #[serde(rename = "WorkMarket", default)]
    work_market: String,
    /// L5-WP17: optional. The adapter library reads "not in this build's address book" without it.
    #[serde(rename = "LoRAFactory", default)]
    lora_factory: String,
    /// L0-WP28a: the TOK1B membership token (STARK mode). Optional: absent on an r1007 book.
    #[serde(rename = "MemberSBTv2", default)]
    member_sbt_v2: String,
    /// L0-WP28a: the TOK1B node grant pool (the grant and the validator bond, keyed by MemberSBTv2
    /// token id). Optional: absent on an r1007 book and on a TOK1B book generated before the sync
    /// script carried it; the node grant read then says so and reads nothing.
    #[serde(rename = "NodeGrantPool", default)]
    node_grant_pool: String,
}

fn book() -> &'static Book {
    if let Some(b) = thread_test_book() {
        return b;
    }
    static BOOK: OnceLock<Book> = OnceLock::new();
    BOOK.get_or_init(|| {
        // A malformed embedded book is a BUILD defect, not a runtime condition —
        // the file is generated and compiled in. Panicking here fails the app
        // loudly at first use rather than serving a wrong address, which is the
        // failure this module exists to prevent.
        normalized(
            serde_json::from_str(BOOK_JSON)
                .map_err(|e| e.to_string())
                .and_then(checked)
                .expect("embedded 40204 address book is malformed"),
        )
    })
}

/// Addresses are LOWERCASED on load. The canonical book stores the EIP-55
/// checksummed form (right for humans and for eyeballing a diff), but every
/// consumer here compares and emits lowercase — `eth_call` `to` fields, test
/// assertions, the node env. Normalising once here means the two
/// representations can never drift into a false mismatch.
fn normalized(mut b: Book) -> Book {
    b.addresses.citrate_member_sbt = b.addresses.citrate_member_sbt.to_ascii_lowercase();
    b.addresses.membership_stake_vault = b.addresses.membership_stake_vault.to_ascii_lowercase();
    b.addresses.validator_registry = b.addresses.validator_registry.to_ascii_lowercase();
    b.addresses.citrate_wallet_factory = b.addresses.citrate_wallet_factory.to_ascii_lowercase();
    b.addresses.contribution_accounting = b.addresses.contribution_accounting.to_ascii_lowercase();
    b.addresses.ipfs_incentives_v3 = b.addresses.ipfs_incentives_v3.to_ascii_lowercase();
    b.addresses.model_registry = b.addresses.model_registry.to_ascii_lowercase();
    b.addresses.skill_registry = b.addresses.skill_registry.to_ascii_lowercase();
    b.addresses.inference_router = b.addresses.inference_router.to_ascii_lowercase();
    b.addresses.work_market = b.addresses.work_market.to_ascii_lowercase();
    b.addresses.lora_factory = b.addresses.lora_factory.to_ascii_lowercase();
    b.addresses.agent_sbt = b.addresses.agent_sbt.to_ascii_lowercase();
    b.addresses.organization_sbt = b.addresses.organization_sbt.to_ascii_lowercase();
    b.addresses.member_sbt_v2 = b.addresses.member_sbt_v2.to_ascii_lowercase();
    b.addresses.node_grant_pool = b.addresses.node_grant_pool.to_ascii_lowercase();
    b.genesis_hash = b.genesis_hash.to_ascii_lowercase();
    b
}

/// The chain id the book was generated for.
#[allow(dead_code)]
pub fn chain_id() -> u64 {
    book().chain_id
}

/// Block-0 hash of the chain this build targets (lowercase `0x` + 64 hex).
#[allow(dead_code)] // read by the frontend network-compat gate via the same JSON + tests
pub fn genesis_hash() -> &'static str {
    &book().genesis_hash
}

/// `CitrateMemberSBT` — the soulbound membership token.
pub fn citrate_member_sbt() -> &'static str {
    &book().addresses.citrate_member_sbt
}

/// `MembershipStakeVault` — the pre-bond-fund grant target. Still read so a member
/// granted under the old model reports honestly.
pub fn membership_stake_vault() -> &'static str {
    &book().addresses.membership_stake_vault
}

/// `ValidatorRegistry` — where a member's bonded stake lives under bond-fund.
pub fn validator_registry() -> &'static str {
    &book().addresses.validator_registry
}

/// `CitrateWalletFactory` — the AA smart-wallet factory.
#[allow(dead_code)]
pub fn citrate_wallet_factory() -> &'static str {
    &book().addresses.citrate_wallet_factory
}

/// `ContributionAccounting`: the `claimable` read and the contribution `claimRewards` target.
pub fn contribution_accounting() -> &'static str {
    &book().addresses.contribution_accounting
}

/// `ModelRegistry` — the on-chain model registry (a backbone of the app layer): models are
/// registered + identified here (`getAllModelHashes`/`getModel`, `ModelRegistered` event).
/// Read by the Hermes ModelRouter's registry source (Hermes WP0.2b).
#[allow(dead_code)]
pub fn model_registry() -> &'static str {
    &book().addresses.model_registry
}

/// `SkillRegistry` — the on-chain skill/capsule registry (Hermes P2): skills are registered +
/// identified here (`getAllSkillHashes`/`getSkill`), so Hermes ships WITH skills from the chain.
#[allow(dead_code)]
pub fn skill_registry() -> &'static str {
    &book().addresses.skill_registry
}

/// `InferenceRouter` — the registry escalation route (HUP-S1.5). `None` while the book has no pin
/// (it is not deployed on the current chain yet); the escalation router then reports the registry
/// route as disabled.
pub fn inference_router() -> Option<&'static str> {
    let a = book().addresses.inference_router.as_str();
    (!a.is_empty()).then_some(a)
}

/// Optional pin: `None` when the book has no entry (an older or partial book), never a guess.
fn optional(a: &'static str) -> Option<&'static str> {
    (!a.is_empty()).then_some(a)
}

/// `AgentSBT` — Hermes's on-chain identity (HUP-S7.4). Optional: the onboarding identity step
/// stays off when the book has no entry.
pub fn agent_sbt() -> Option<&'static str> {
    optional(&book().addresses.agent_sbt)
}

/// `OrganizationSBT` — the parent organization registry AgentSBT checks at mint. Optional.
#[allow(dead_code)]
pub fn organization_sbt() -> Option<&'static str> {
    optional(&book().addresses.organization_sbt)
}

/// `WorkMarket` — the 0.6.0 SALT escrow for federated rounds and agent tasks (FLM-CORE-1). Optional:
/// `None` while the book has no entry.
pub fn work_market() -> Option<&'static str> {
    optional(&book().addresses.work_market)
}

/// `LoRAFactory` — the on-chain adapter library (L5-WP17, read only). Optional: `None` while the
/// book has no entry.
// Called by L5-WP17b's lora_factory_list (core#1453), which lands after this accessor.
#[allow(dead_code)]
pub fn lora_factory() -> Option<&'static str> {
    optional(&book().addresses.lora_factory)
}

/// `MemberSBTv2`: the TOK1B membership token. `memberOf(account)` gives the token id the node
/// grant is keyed by. `None` when the book has no entry (an r1007 book).
pub fn member_sbt_v2() -> Option<&'static str> {
    optional(&book().addresses.member_sbt_v2)
}

/// `NodeGrantPool`: the TOK1B node grant and validator bond (`bondOf(tokenId)`,
/// `bondRequirement()`). `None` when the book has no entry, never a guessed address.
pub fn node_grant_pool() -> Option<&'static str> {
    optional(&book().addresses.node_grant_pool)
}

/// `IPFSIncentivesV3` — the model-storage bond contract (CX-S2.2 `registerModel`). REROLL-SENSITIVE:
/// sourced here from the address book (never hardcoded) so a genesis reroll is an address-book
/// update, not a code change + rebuild. `None` when this network's book has no entry (the TOK1B
/// block 0 leaves it out, L0-WP10t): every reader then reports "not available on this network".
pub fn ipfs_incentives_v3() -> Option<&'static str> {
    optional(&book().addresses.ipfs_incentives_v3)
}

/// `PatronageLedger` — the training-round commit/settle target (SETL-S3). eth_call reads:
/// `roundMergedHash(bytes32)`, `units(address)`, `pendingDividendOf(address)`.
pub fn patronage_ledger() -> &'static str {
    &book().addresses.patronage_ledger
}

/// `ModelCooperative` — the member-callable, ceremony-gated `claimDividend()` target (SETL-S3).
#[allow(dead_code)]
pub fn model_cooperative() -> &'static str {
    &book().addresses.model_cooperative
}

/// The embedded book is the only book a build ever reads.
#[cfg(not(test))]
fn thread_test_book() -> Option<&'static Book> {
    None
}

// G7 (scripts/e2e/moneypath-anvil.sh): a test thread may read another book, so the money-path
// e2e can drive the production readers and intent builders against contracts deployed on a
// throwaway anvil. Thread-local, so no other test sees it. Kept below every production item: the
// `no_module_hard_codes_a_contract_address` tripwire scans this file up to its first test block.
#[cfg(test)]
thread_local! {
    static THREAD_TEST_BOOK: std::cell::Cell<Option<&'static Book>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn thread_test_book() -> Option<&'static Book> {
    THREAD_TEST_BOOK.with(|b| b.get())
}

/// Use the book `json` (the generated book's shape) on this thread until [`clear_thread_test_book`].
#[cfg(test)]
pub(crate) fn set_thread_test_book(json: &str) -> Result<(), String> {
    let b: Book = serde_json::from_str(json).map_err(|e| format!("test book: {e}"))?;
    let b = checked(b).map_err(|e| format!("test book: {e}"))?;
    let leaked: &'static Book = Box::leak(Box::new(normalized(b)));
    THREAD_TEST_BOOK.with(|c| c.set(Some(leaked)));
    Ok(())
}

/// Back to the embedded book on this thread.
#[cfg(test)]
pub(crate) fn clear_thread_test_book() {
    THREAD_TEST_BOOK.with(|c| c.set(None));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_address(s: &str) -> bool {
        s.len() == 42 && s.starts_with("0x") && s[2..].chars().all(|c| c.is_ascii_hexdigit())
    }

    /// TOK1B reroll (genesis-2026-12): the shipped book is the TOK1B block-0 book, so the r1007-only
    /// pins read empty ("not on this network") and every pin this build reads from it is a
    /// well-formed, non-zero address.
    #[test]
    fn every_pin_is_a_well_formed_address_and_none_is_zero() {
        assert_eq!(book().book_kind.as_deref(), Some("tok1b"));
        for (name, addr) in [
            ("CitrateMemberSBT", citrate_member_sbt()),
            ("MembershipStakeVault", membership_stake_vault()),
            ("ValidatorRegistry", validator_registry()),
            ("CitrateWalletFactory", citrate_wallet_factory()),
            ("ContributionAccounting", contribution_accounting()),
        ] {
            assert_eq!(
                addr, "",
                "{name} is an r1007 contract; the TOK1B book has none"
            );
        }
        for (name, addr) in [
            ("ModelRegistry", model_registry()),
            ("WorkMarket", work_market().unwrap_or("")),
            ("AgentSBT", agent_sbt().unwrap_or("")),
            ("OrganizationSBT", organization_sbt().unwrap_or("")),
        ] {
            assert!(
                is_address(addr),
                "{name} is not a 20-byte 0x address: {addr}"
            );
            assert_ne!(
                addr.to_ascii_lowercase(),
                format!("0x{}", "0".repeat(40)),
                "{name} is the zero address — a book that pins zero is worse than none"
            );
        }
    }

    /// Consumers compare and emit lowercase; the canonical book is checksummed.
    /// Normalising on load is what keeps those two from drifting into a false
    /// mismatch, so pin it.
    #[test]
    fn accessors_return_lowercase() {
        for addr in [
            citrate_member_sbt(),
            membership_stake_vault(),
            validator_registry(),
            citrate_wallet_factory(),
        ] {
            assert_eq!(
                addr,
                &addr.to_ascii_lowercase(),
                "accessors must return lowercase"
            );
        }
    }

    /// HUP-S7.4: the optional AgentSBT pins are well formed, lowercase, distinct from every
    /// required pin, and `None` (never "") when absent.
    #[test]
    fn optional_agent_pins_are_well_formed_when_present() {
        for a in [agent_sbt(), organization_sbt()].into_iter().flatten() {
            assert!(is_address(a), "not an address: {a}");
            assert_eq!(a, a.to_ascii_lowercase());
            for req in [
                citrate_member_sbt(),
                membership_stake_vault(),
                validator_registry(),
                citrate_wallet_factory(),
            ] {
                assert_ne!(
                    a, req,
                    "an optional pin shares an address with a required one"
                );
            }
        }
        if let (Some(a), Some(o)) = (agent_sbt(), organization_sbt()) {
            assert_ne!(a, o);
        }
        assert_eq!(optional(""), None);
        assert_eq!(optional("0xab"), Some("0xab"));
    }

    /// Reroll fan-out tripwire (2026-10-05): no non-test module carries its own copy of a
    /// contract address. Every pin comes from this generated book, so one sync moves them all.
    /// The precompile and zero-prefixed sentinel forms (`0x000…`) are not book addresses.
    #[test]
    fn no_module_hard_codes_a_contract_address() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = Vec::new();
        for entry in std::fs::read_dir(&dir).expect("src dir") {
            let path = entry.expect("entry").path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if !name.ends_with(".rs") || name.contains("tests") {
                continue;
            }
            let src = std::fs::read_to_string(&path).expect("read");
            let body = src.split("#[cfg(test)]").next().unwrap_or("");
            for (i, line) in body.lines().enumerate() {
                let mut rest = line;
                while let Some(pos) = rest.find("\"0x") {
                    let lit = &rest[pos + 1..];
                    let hex: String = lit[2..]
                        .chars()
                        .take_while(|c| c.is_ascii_hexdigit())
                        .collect();
                    if hex.len() == 40 && !hex.starts_with("0000000000") {
                        offenders.push(format!("{name}:{}: 0x{hex}", i + 1));
                    }
                    rest = &lit[2..];
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "hard-coded contract addresses (read them from crate::addresses): {offenders:?}"
        );
    }

    /// TOK1B reroll: ContributionAccounting is an r1007 contract the TOK1B block 0 does not carry,
    /// so the accessor reads empty (every claim reader fails closed on it), exactly as the book says.
    #[test]
    fn contribution_accounting_is_pinned_from_the_book() {
        let raw: serde_json::Value = serde_json::from_str(BOOK_JSON).expect("embedded book parses");
        assert!(raw["addresses"].get("ContributionAccounting").is_none());
        assert_eq!(contribution_accounting(), "");
    }

    #[test]
    fn the_book_is_for_40204() {
        assert_eq!(chain_id(), 40204);
    }

    /// The book must name the genesis it was generated against: a same-chain-id
    /// reroll changes nothing else a build can check, so without it a stale build
    /// talks to the new chain with dead addresses.
    #[test]
    fn the_book_pins_a_genesis_hash() {
        let g = genesis_hash();
        assert_eq!(g.len(), 66, "genesisHash must be 0x + 64 hex, got {g}");
        assert!(
            g.starts_with("0x"),
            "genesisHash must be 0x-prefixed, got {g}"
        );
        assert!(
            g[2..]
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "genesisHash must be lowercase hex, got {g}"
        );
        assert_ne!(
            g,
            &format!("0x{}", "0".repeat(64)),
            "genesisHash is the zero hash"
        );
    }

    /// G7: a test thread's book replaces the embedded one on that thread only, lowercased like
    /// the embedded one, and clearing it restores the embedded book.
    #[test]
    fn a_thread_test_book_is_scoped_to_its_thread() {
        let embedded = membership_stake_vault().to_string();
        let a = |n: u8| format!("0x{}", format!("{n:02X}").repeat(20));
        let json = serde_json::json!({
            "chainId": 40204,
            "genesisHash": format!("0x{}", "ab".repeat(32)),
            "addresses": {
                "CitrateMemberSBT": a(0x11), "MembershipStakeVault": a(0xAA),
                "ValidatorRegistry": a(0x22), "CitrateWalletFactory": a(0x33),
                "ContributionAccounting": a(0x55),
                "IPFSIncentivesV3": a(0x66),
            }
        })
        .to_string();
        set_thread_test_book(&json).expect("test book parses");
        assert_eq!(membership_stake_vault(), a(0xAA).to_ascii_lowercase());
        assert_eq!(validator_registry(), a(0x22).to_ascii_lowercase());
        let other = std::thread::spawn(|| membership_stake_vault().to_string())
            .join()
            .expect("thread");
        assert_eq!(
            other, embedded,
            "another thread must keep the embedded book"
        );
        clear_thread_test_book();
        assert_eq!(membership_stake_vault(), embedded);
        assert!(
            set_thread_test_book("{}").is_err(),
            "a book without pins is refused"
        );
        assert_eq!(membership_stake_vault(), embedded);
    }

    /// TOK1B block 0 (lead decision 2026-11-30, owner-delegated): IPFSIncentives deploys later by
    /// governance, so a book without IPFSIncentivesV3 must load, and the accessor reports it absent,
    /// never a zero or guessed address (L0-WP10t).
    #[test]
    fn a_book_without_ipfs_incentives_v3_loads_and_reports_it_absent() {
        let a = |n: u8| format!("0x{}", format!("{n:02X}").repeat(20));
        let json = serde_json::json!({
            "chainId": 40204,
            "genesisHash": format!("0x{}", "cd".repeat(32)),
            "addresses": {
                "CitrateMemberSBT": a(0x11), "MembershipStakeVault": a(0xAA),
                "ValidatorRegistry": a(0x22), "CitrateWalletFactory": a(0x33),
                "ContributionAccounting": a(0x55),
            }
        })
        .to_string();
        set_thread_test_book(&json).expect("a book without IPFSIncentivesV3 parses");
        assert_eq!(ipfs_incentives_v3(), None);
        clear_thread_test_book();
        // The shipped TOK1B book is such a book: it has no IPFSIncentivesV3 entry.
        let raw: serde_json::Value = serde_json::from_str(BOOK_JSON).expect("embedded book parses");
        assert!(raw["addresses"].get("IPFSIncentivesV3").is_none());
        assert_eq!(
            ipfs_incentives_v3(),
            None,
            "the embedded TOK1B book leaves it out"
        );
    }

    /// The book is GENERATED. If someone hand-edits it, the marker goes away and
    /// the next `sync-addresses.py` run silently overwrites their change — so fail
    /// here instead, while the edit is still in front of them.
    #[test]
    fn generated_book_is_not_hand_edited() {
        assert!(
            BOOK_JSON.contains("GENERATED by scripts/sync-addresses.py"),
            "addresses/40204.json lost its generated marker — re-run the sync script \
             rather than editing it by hand"
        );
    }

    /// L5-WP17 (adapter library, read only): `lora_factory()` is the book's own `LoRAFactory`
    /// entry, lowercased, and `None` (never "") when the book has none, as on a block-0 book
    /// that leaves it out.
    #[test]
    fn lora_factory_is_the_books_entry_or_none() {
        let raw: serde_json::Value = serde_json::from_str(BOOK_JSON).expect("embedded book parses");
        let want = raw["addresses"]["LoRAFactory"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        assert_eq!(lora_factory().map(str::to_owned), want);
        if let Some(a) = lora_factory() {
            assert!(
                is_address(a),
                "LoRAFactory is not a 20-byte 0x address: {a}"
            );
            assert_ne!(
                a,
                format!("0x{}", "0".repeat(40)),
                "LoRAFactory is the zero address"
            );
        }
    }

    /// L0-WP28a: the TOK1B grant pins are the book's own entries, lowercased, and `None` (never "")
    /// when the book has none. The shipped TOK1B book carries MemberSBTv2; NodeGrantPool is read
    /// from whatever the generated book says, so this holds before and after the book carries it.
    #[test]
    fn node_grant_pins_are_the_books_entries_or_none() {
        let raw: serde_json::Value = serde_json::from_str(BOOK_JSON).expect("embedded book parses");
        for (name, got) in [
            ("MemberSBTv2", member_sbt_v2()),
            ("NodeGrantPool", node_grant_pool()),
        ] {
            let want = raw["addresses"][name]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase);
            assert_eq!(got.map(str::to_owned), want, "{name}");
            if let Some(a) = got {
                assert!(is_address(a), "{name} is not a 20-byte 0x address: {a}");
                assert_ne!(a, format!("0x{}", "0".repeat(40)), "{name} is zero");
            }
        }
        assert!(
            member_sbt_v2().is_some(),
            "the shipped TOK1B book pins MemberSBTv2"
        );
        // An r1007 book has neither.
        let a = |n: u8| format!("0x{}", format!("{n:02X}").repeat(20));
        let r1007 = serde_json::json!({
            "chainId": 40204,
            "genesisHash": format!("0x{}", "cd".repeat(32)),
            "addresses": {
                "CitrateMemberSBT": a(0x11), "MembershipStakeVault": a(0xAA),
                "ValidatorRegistry": a(0x22), "CitrateWalletFactory": a(0x33),
                "ContributionAccounting": a(0x55),
            }
        })
        .to_string();
        set_thread_test_book(&r1007).expect("an r1007 book loads");
        assert_eq!(member_sbt_v2(), None);
        assert_eq!(node_grant_pool(), None);
        // A TOK1B book that carries both reads them lowercased.
        let tok1b = serde_json::json!({
            "chainId": 40204,
            "genesisHash": format!("0x{}", "7c".repeat(32)),
            "bookKind": "tok1b",
            "addresses": { "MemberSBTv2": a(0xC1), "NodeGrantPool": a(0xB5), "ModelRegistry": a(0x08) }
        })
        .to_string();
        set_thread_test_book(&tok1b).expect("a TOK1B book loads");
        assert_eq!(
            member_sbt_v2(),
            Some(a(0xC1).to_ascii_lowercase()).as_deref()
        );
        assert_eq!(
            node_grant_pool(),
            Some(a(0xB5).to_ascii_lowercase()).as_deref()
        );
        clear_thread_test_book();
    }

    /// No duplicate pins: two different contracts sharing an address means the book
    /// was generated from a partial/garbled source.
    #[test]
    fn pins_are_distinct() {
        // Every entry the shipped (TOK1B) book carries, not only the ones this module reads.
        let raw: serde_json::Value = serde_json::from_str(BOOK_JSON).expect("embedded book parses");
        let all: Vec<&str> = raw["addresses"]
            .as_object()
            .expect("addresses map")
            .values()
            .map(|v| v.as_str().expect("address string"))
            .collect();
        // 12 + FLRoundVerifier and DatasetRegistry: the app book carries every FL contract the
        // profile's flCodePins pin (lead 2026-12-11).
        assert_eq!(
            all.len(),
            14,
            "the TOK1B book pins 14 contracts for this app"
        );
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                assert_ne!(
                    all[i].to_ascii_lowercase(),
                    all[j].to_ascii_lowercase(),
                    "two pins share an address — the book is garbled"
                );
            }
        }
    }

    /// CUTOVER B-13: the TOK1B block-0 book (bookKind "tok1b", written by sync-addresses.py from
    /// the X22 root book) has none of the r1007 contracts. It must load: before B-13 every accessor,
    /// genesis_hash() included, panicked on it ("embedded 40204 address book is malformed").
    /// The r1007-only pins read empty (not on this network); the shared pins read as written.
    #[test]
    fn a_tok1b_book_loads_without_the_r1007_pins() {
        let a = |n: u8| format!("0x{}", format!("{n:02X}").repeat(20));
        let json = serde_json::json!({
            "chainId": 40204,
            "genesisHash": format!("0x{}", "7C".repeat(32)),
            "bookKind": "tok1b",
            "addresses": {
                "MemberSBTv2": a(0xC1), "AttestorRegistry": a(0xD1), "ValidatorRegistryV2": a(0xE2),
                "PQAccountFactory": a(0xF1), "PQAccount": a(0xA1), "EntryPoint": a(0xE1),
                "Paymaster": a(0xB1), "ModelRegistry": a(0x08), "WorkMarket": a(0x71),
            }
        })
        .to_string();
        assert!(set_thread_test_book(&json).is_ok(), "a TOK1B book loads");
        assert_eq!(genesis_hash(), format!("0x{}", "7c".repeat(32)));
        assert_eq!(citrate_member_sbt(), "");
        assert_eq!(membership_stake_vault(), "");
        assert_eq!(validator_registry(), "");
        assert_eq!(citrate_wallet_factory(), "");
        assert_eq!(contribution_accounting(), "");
        assert_eq!(ipfs_incentives_v3(), None);
        assert_eq!(model_registry(), a(0x08).to_ascii_lowercase());
        assert_eq!(work_market(), Some(a(0x71).to_ascii_lowercase()).as_deref());
        clear_thread_test_book();
    }

    /// CUTOVER B-13, fail closed both ways: an r1007 book (no bookKind) still needs every r1007
    /// pin; a TOK1B book carrying one is a garbled mix; an unknown bookKind is refused.
    #[test]
    fn a_book_of_the_wrong_kind_is_refused() {
        let a = |n: u8| format!("0x{}", format!("{n:02X}").repeat(20));
        let g = format!("0x{}", "7c".repeat(32));
        let r1007_without_sbt = serde_json::json!({
            "chainId": 40204, "genesisHash": g,
            "addresses": {
                "MembershipStakeVault": a(0xAA), "ValidatorRegistry": a(0x22),
                "CitrateWalletFactory": a(0x33), "ContributionAccounting": a(0x55),
            }
        });
        assert!(set_thread_test_book(&r1007_without_sbt.to_string()).is_err());
        let mixed = serde_json::json!({
            "chainId": 40204, "genesisHash": g, "bookKind": "tok1b",
            "addresses": { "CitrateMemberSBT": a(0x11), "ModelRegistry": a(0x08) }
        });
        assert!(set_thread_test_book(&mixed.to_string()).is_err());
        let unknown = serde_json::json!({
            "chainId": 40204, "genesisHash": g, "bookKind": "r1008",
            "addresses": { "ModelRegistry": a(0x08) }
        });
        assert!(set_thread_test_book(&unknown.to_string()).is_err());
        clear_thread_test_book();
    }
}
