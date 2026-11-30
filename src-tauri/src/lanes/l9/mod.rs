//! Lane L9's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L9.
//!
//! A new L9 module is declared here (`pub(crate) mod <name>;`, file `lanes/l9/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l9::<name>`, for example from a command path in
//! `commands/l9.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

pub(crate) mod hooks;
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
