//! Lane L1's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L1.
//!
//! A new L1 module is declared here (`pub(crate) mod <name>;`, file `lanes/l1/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l1::<name>`, for example from a command path in
//! `commands/l1.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

pub(crate) mod hooks;
// L1-WP16a: the Core MCP gateway for ACP sessions (one `citrate` server, per-session bearer).
pub(crate) mod mcp_gateway;
// L1-WP11: local model endpoints (loopback only, member-confirmed) for agents Core spawns.
pub(crate) mod local_endpoints;
// L1-WP11 part 2b: the proxy forwards a local route to its local model server, with no key.
pub(crate) mod local_forward;
// L1-WP21: the default workspace folder (`~/Citrate Workspace`) and its grant on a fresh install.
#[cfg(unix)]
pub(crate) mod workspace_default;
// L1-WP21 part c: the workspace's status for the terminal default and the upgrade card (read only).
pub(crate) mod workspace_status;
