//! Lane L0's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L0.
//!
//! A new L0 module is declared here (`pub(crate) mod <name>;`, file `lanes/l0/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l0::<name>`, for example from a command path in
//! `commands/l0.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

// L0-WP10a: sorted-key JSON for hashed or compared bytes (serde_json preserve_order is linked).
pub(crate) mod canonical_json;
// L0-WP09b: every build checks its Rust feature-flag values against release/flags.json (not
// cfg(test): the release profile is the build that matters).
pub(crate) mod flag_values;
pub(crate) mod hooks;
// V60 SVC-1 (review M1): one owner of the node's data dir and block production.
pub(crate) mod node_owner;
// V60 SVC-1: the background service (`citrate-core --svc`), its socket, and its unit files
// (node supervision is L0's, owner decision D-12).
pub(crate) mod svc;
#[cfg(unix)]
pub(crate) mod svc_run;
#[cfg(unix)]
pub(crate) mod svc_server;
pub(crate) mod svc_units;
// TOK1B C1-3 (core half): the consensus key set a member token has bound in ValidatorRegistryV2
// (citrate-chain chain#548), read only where the book pins the v2 registry (the TOK1B book).
pub(crate) mod vr2_keys;
