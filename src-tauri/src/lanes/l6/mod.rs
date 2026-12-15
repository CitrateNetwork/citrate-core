//! Lane L6's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L6.
//!
//! A new L6 module is declared here (`pub(crate) mod <name>;`, file `lanes/l6/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l6::<name>`, for example from a command path in
//! `commands/l6.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

pub(crate) mod hooks;
// L6-WP07: the Marketplace MCP catalog (verified brand servers pinned in the binary).
pub(crate) mod mcp_catalog;
// L6-WP18: vendor agent sign-in records (which method each ACP agent signs in with, never a key).
pub(crate) mod agent_signin;
#[cfg(test)]
mod agent_signin_tests;
// L6-WP17: webhook endpoints (17a store; 17b delivery).
pub(crate) mod webhooks;
// connectors_list (lanes/L6 section 3.3): one row per connection, for WP11b, WP14 and WP19.
pub(crate) mod connectors;
#[cfg(test)]
mod connectors_tests;
// L6-WP16b: the LinkedIn social assertion the identity relay signs, verified before a link.
pub(crate) mod social_assertion;
// L6-WP12: the agent's Marketplace tools and their HIC policy table (part a; L1 mounts them).
pub(crate) mod marketplace_tools;
#[cfg(test)]
mod marketplace_tools_tests;
// L6-WP20a: the connector bearer seam L1's gateway calls (`ConnectorBearers::bearer_for`).
pub(crate) mod bearer;
#[cfg(test)]
mod bearer_tests;
// L6-WP20b: sign in to a connection from the app (`connector_sign_in`) and each row's state.
pub(crate) mod sign_in;
#[cfg(test)]
mod sign_in_tests;
