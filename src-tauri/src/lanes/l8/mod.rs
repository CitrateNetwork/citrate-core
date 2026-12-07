//! Lane L8's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L8.
//!
//! A new L8 module is declared here (`pub(crate) mod <name>;`, file `lanes/l8/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l8::<name>`, for example from a command path in
//! `commands/l8.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

pub(crate) mod fl_adapter_fetch;
pub(crate) mod fl_catalog;
pub(crate) mod fl_frl;
pub(crate) mod fl_power;
pub(crate) mod fl_round_detail;
pub(crate) mod fl_share;
pub(crate) mod fl_together;
pub(crate) mod fl_together_commands;
pub(crate) mod fl_together_consent;
pub(crate) mod fl_together_records;
pub(crate) mod fl_together_terms;
pub(crate) mod fl_worker_events;
pub(crate) mod fl_worker_key;
pub(crate) mod hooks;
