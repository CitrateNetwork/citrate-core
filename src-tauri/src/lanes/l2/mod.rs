//! Lane L2's Rust module tree (L0-WP04, L0_INTEGRATION_SEAMS 3.2). Owned by L2.
//!
//! A new L2 module is declared here (`pub(crate) mod <name>;`, file `lanes/l2/<name>.rs`), never
//! in lib.rs. It is reached as `crate::lanes::l2::<name>`, for example from a command path in
//! `commands/l2.rs`. Modules that predate 0.6.0 keep their `mod` line in lib.rs.

pub(crate) mod hooks;

/// The HIC policy engine (L2-WP03).
pub(crate) mod hic;

/// Publishing on 40204 as an agent tool under the HIC engine (L2-WP16).
pub(crate) mod deploy_publish;
#[cfg(test)]
mod deploy_publish_tests;

/// Faucet gas inside the HIC-2 envelope (L2-WP17).
pub(crate) mod envelope_faucet;

/// The HIC-2 envelope commands (L2 section 3.2 `hic_envelope_*`; L2-WP05 part 3).
pub(crate) mod envelope_ipc;

#[cfg(test)]
mod envelope_ipc_tests;
/// Runtime permission profiles, signed per agent runtime (0.6.3 AUTONOMY-IMPL AI-2).
pub(crate) mod runtime_profile;

/// The autonomy modes' envelope terms: safe actions and an approved plan (0.6.3 AI-5).
pub(crate) mod autonomy_modes;
/// 0.6.3 AI-7: Full autonomy, laid over each runtime's signed profile (member-only, time-limited).
pub(crate) mod full_autonomy;

/// The compile and gate steps as agent tools (L2-WP14).
pub(crate) mod node_mcp_tools_deploy;
#[cfg(test)]
mod node_mcp_tools_deploy_tests;

/// The local anvil devnet's guard rails (L2-WP15).
pub(crate) mod devnet;
#[cfg(test)]
mod devnet_tests;

/// The anvil process Core starts for the devnet, and its commands (L2-WP15 part 2a).
pub(crate) mod devnet_process;
#[cfg(test)]
mod devnet_process_tests;

/// The local devnet as agent tools (L2-WP15 part 2b).
pub(crate) mod devnet_tools;
#[cfg(test)]
mod devnet_tools_tests;
