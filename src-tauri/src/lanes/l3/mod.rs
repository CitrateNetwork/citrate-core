//! Lane L3's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L3.
//!
//! A new L3 module is declared here (`pub(crate) mod <name>;`, file `lanes/l3/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l3::<name>`, for example from a command path in
//! `commands/l3.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

/// L3-WP14 part b: L3's agent tools (`notify_member`); L1 registers them in the gateway.
pub(crate) mod agent_tools;
/// L3-WP08: the inventory of member data at rest and the start-up sweep (flag SENSITIVE_GC).
pub(crate) mod data_hygiene;
pub(crate) mod hooks;
pub(crate) mod notify;
/// L3-WP14 part a: agent pings and waiting items, routed (quiet hours, hourly limit).
pub(crate) mod notify_router;
/// L3-WP03 part a: session unlock and presence before money-path approvals (policy only).
pub(crate) mod presence;
// L3-WP16: the menu-bar icon and close-to-tray.
pub(crate) mod tray;
#[cfg(test)]
mod tray_tests;
/// WP-064: the main window's first size, fitted to a smaller screen at start-up.
pub(crate) mod window_fit;
#[cfg(test)]
mod window_fit_tests;
