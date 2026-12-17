//! Lane L1's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L1.
//!
//! A new L1 module is declared here (`pub(crate) mod <name>;`, file `lanes/l1/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l1::<name>`, for example from a command path in
//! `commands/l1.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

pub(crate) mod hooks;
// L1-WP16a: the Core MCP gateway for ACP sessions (one `citrate` server, per-session bearer).
pub(crate) mod mcp_gateway;
// L1-WP16a part 2: the gateway in every ACP session (start, per-session bearer, revoke, quit).
pub(crate) mod gateway_sessions;
// L1-WP11: local model endpoints (loopback only, member-confirmed) for agents Core spawns.
pub(crate) mod local_endpoints;
// L1-WP06: ACP permission requests decided by L2's HIC engine, with approval cards.
pub(crate) mod acp_permission;
// L1-WP11 part 2b: the proxy forwards a local route to its local model server (no stored key).
pub(crate) mod local_forward;
// L1-WP17 part b: the local server's serving window, for the compact Hermes prompt.
pub(crate) mod serving_window;
// L1-WP20 part c: the member's agent avatar files (`<app data>/agent/avatar/<sha256>`).
pub(crate) mod agent_avatar;
// L1-WP21: the default workspace folder (`~/Citrate Workspace`) and its grant on a fresh install.
#[cfg(unix)]
pub(crate) mod workspace_default;
// L1-WP21 part c: the workspace's status for the terminal default and the upgrade card (read only).
pub(crate) mod workspace_status;
// 0.6.3 (AI-6 notify half): the Hermes sessions whose approval cards wait for the member.
pub(crate) mod hermes_waiting;
// L1-WP18a: the HIC engine gate in front of every Hermes node MCP write tool (owner sign-off).
pub(crate) mod node_write_gate;
#[cfg(test)]
mod node_write_gate_tests;
// L1-WP16b part a: the MCP gateway's audit log (append-only, hash-chained, MAC-signed).
pub(crate) mod mcp_audit;
// L1-WP09: chat over ACP (the agent_session_* commands and the harness picker's list).
pub(crate) mod acp_chat;
pub(crate) mod chat_tools;
// L1-WP26a: connector tools on the gateway (the member's connectors and remote MCP servers).
pub(crate) mod connector_app;
pub(crate) mod connector_reads;
pub(crate) mod connector_tools;
pub(crate) mod connector_upstream;
