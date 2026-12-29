//! Lane L0's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L0.
//!
//! A new L0 module is declared here (`pub(crate) mod <name>;`, file `lanes/l0/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l0::<name>`, for example from a command path in
//! `commands/l0.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

// L0-WP09p (CORE-MINT, owner round 8 item 5): the ERC-4337 v0.7 UserOperation wire form and the
// sponsor (ERC-7677) and bundler (ERC-7769) clients a member PQAccount's operations go through.
pub(crate) mod aa_client;
pub(crate) mod aa_userop;
// L0-WP10a: sorted-key JSON for hashed or compared bytes (serde_json preserve_order is linked).
pub(crate) mod canonical_json;
// L0-WP09b: every build checks its Rust feature-flag values against release/flags.json (not
// cfg(test): the release profile is the build that matters).
pub(crate) mod flag_values;
pub(crate) mod hooks;
// TOK1B B21: the in-app STARK membership identity and mint (branch with no lane, seam rows pr-<n>).
pub(crate) mod membership_stark;
// MINT-062 (0.6.2): register the device's membership commitment with identity
// (POST /membership/stark/commitment) and read where it stands.
pub(crate) mod membership_stark_register;
// L0-WP09q (CORE-MINT, owner round 8 item 5): the member's post-quantum account (sealed ML-DSA-65
// key + wallet co-signer) and the sponsored UserOperation mint from it.
pub(crate) mod membership_pq_mint;
// bundler#25 / identity#95: the member PQAccount's identity binding (POST /aa/pq-account).
pub(crate) mod pq_account_binding;
// PQ-SEND PS-1 (0.6.1): one call (value send or contract call) from the member PQAccount.
pub(crate) mod pq_call;
// GUARDIANS-064 (0.6.4): recovery guardians on the member PQAccount, set by one sponsored rotate.
pub(crate) mod pq_guardians;
pub(crate) mod pq_member_account;
// FAUCET (owner decision D1, 2026-12-14): starter SALT for testing the network, asked from identity.
pub(crate) mod starter_salt;
// L0-WP36: TOK1B producer enrollment (ValidatorRegistryV2 registerNode + bindKeys from the
// member PQAccount with the node's own keys) and the TOK1B mining-gate read.
pub(crate) mod node_enroll;
// L0-WP29 (owner decision D4): the member's own membership standing, read from identity with
// the member's session, and the one mapping from a standing to plain copy.
pub(crate) mod membership_standing;
// MEMBER-TOKEN-064 (0.6.4 rc.3): the member token made and kept current with no member action
// once identity reports the member verified (one call, `membership_auto_step`).
pub(crate) mod member_token_auto;
// CORE-ONBOARD-064 (branch with no lane, seam rows pr-<n>): the member's current order from
// core-membership, read with the member's identity token (core-membership#104).
pub(crate) mod membership_order;
// L0-WP10x: the platform presence crates for L3-WP03 (compile tests only; no call site).
pub(crate) mod presence_deps;
// L0-WP28a: the TOK1B node grant read (MemberSBTv2.memberOf, NodeGrantPool.bondOf).
pub(crate) mod node_grant;
// V60 SVC-1 (review M1): one owner of the node's data dir and block production.
pub(crate) mod node_owner;
// L0-WP10m: the citrate-pqc `sig` feature (and `sign` for tests) that L9-WP18's verifier uses.
pub(crate) mod pqc_sig_deps;
// V60 SVC-1: the background service (`citrate-core --svc`), its socket, and its unit files
// (node supervision is L0's, owner decision D-12).
pub(crate) mod svc;
#[cfg(unix)]
pub(crate) mod svc_run;
#[cfg(unix)]
pub(crate) mod svc_server;
pub(crate) mod svc_units;

pub(crate) mod grove_home;
