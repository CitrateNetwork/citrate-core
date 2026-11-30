//! Lane L9's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L9.
//!
//! A new L9 module is declared here (`pub(crate) mod <name>;`, file `lanes/l9/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l9::<name>`, for example from a command path in
//! `commands/l9.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

/// L9-WP18: the post-quantum half of a signed catalog (verifier, not wired yet).
pub(crate) mod catalog_pq_sig;
#[cfg(test)]
mod catalog_pq_sig_tests;
pub(crate) mod hooks;
/// L9-WP14 characterization: golden files of the shipped at-rest seal formats.
#[cfg(test)]
mod seal_golden_tests;
/// L9-WP18 part 2a: the update gate's pure core (Rust owns the bytes; not wired yet).
pub(crate) mod update_gate;
#[cfg(test)]
mod update_gate_tests;
/// L9-WP18: the post-quantum half of an update's signature (verifier, not wired yet).
pub(crate) mod update_pq_sig;
#[cfg(test)]
mod update_pq_sig_tests;
