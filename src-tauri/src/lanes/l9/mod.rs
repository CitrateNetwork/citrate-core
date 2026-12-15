//! Lane L9's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L9.
//!
//! A new L9 module is declared here (`pub(crate) mod <name>;`, file `lanes/l9/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l9::<name>`, for example from a command path in
//! `commands/l9.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

/// L9-WP18: the post-quantum half of a signed catalog (verifier, not wired yet).
pub(crate) mod catalog_pq_sig;
#[cfg(test)]
mod catalog_pq_sig_tests;
/// L9-WP19a (#1634): a group share sealed to the members' hybrid keys (format and key; not wired yet).
pub(crate) mod group_share_seal;
#[cfg(test)]
mod group_share_seal_tests;
/// L9-WP13 acceptance: the sealed group history store (lanes/l4/groups_history.rs) meets D16.
#[cfg(test)]
mod groups_history_acceptance_tests;
pub(crate) mod hooks;
/// L9-WP15 part 2: private files sealed before the IPFS (kubo) store (L0-WP05w seam).
pub(crate) mod ipfs_seal;
#[cfg(test)]
mod ipfs_seal_tests;
/// L9-WP14: the one sealed-domain implementation (v1 ML-KEM-768 read, v2 CPE-1 X-Wing write).
pub(crate) mod pqc_seal;
#[cfg(test)]
mod pqc_seal_tests;
/// L9-WP14 characterization: golden of the FL work-settings store (v1, private envelope copy).
#[cfg(test)]
mod seal_golden_fl_work_tests;
/// L9-WP14 characterization: golden files of the shipped at-rest seal formats.
#[cfg(test)]
mod seal_golden_tests;
/// L9-WP07: the TLS provider every Rust HTTPS client uses (hybrid X25519MLKEM768, TLS 1.3 only).
pub(crate) mod tls_provider;
#[cfg(test)]
mod tls_provider_tests;
/// L9-WP18 part 2b: the updater's download and install through Rust, gated (L0-WP05u seam).
pub(crate) mod update_commands;
#[cfg(test)]
mod update_commands_tests;
/// L9-WP18 part 2a: the update gate's pure core (Rust owns the bytes; not wired yet).
pub(crate) mod update_gate;
#[cfg(test)]
mod update_gate_tests;
/// L9-WP18: the post-quantum half of an update's signature (verifier, not wired yet).
pub(crate) mod update_pq_sig;
#[cfg(test)]
mod update_pq_sig_tests;
