//! The HIC (Human In Control) policy engine (planset v060, lanes/L2_HIC_SANDBOX_DEPLOY.md
//! section 3.1, L2-WP03). The model it enforces is the federation's
//! `.agentile/planset/2026-07-22-citrate-quorum/04_HIC_MODEL.md` as amended by
//! `ADR-2026-11-27-hic3-sandboxed-autonomy.md` (citrate-federation main).
//!
//! Levels ([`level`]), what an agent asks for ([`action`]), the HIC-2 envelope ([`envelope`]),
//! the decision matrix and record-before-effect ([`engine`]) and the outbox records ([`record`]).
//!
//! The level store and its commands ([`store`], [`ipc`], L2-WP04) are registered: the member can
//! read and change a session's level, answer the setup question and stop every session. The
//! engine decides a `shell_run` command Hermes holds before the member's card
//! ([`shell_auto`], L2-WP07 part 2, rollback flag `CITRATE_HIC_AUTO_DECIDE`). Otherwise it is
//! still called by nothing in the running app: the envelope store ([`envelope_store`],
//! L2-WP05) is not yet read by a running session, the sandbox spec and launch record ([`sandbox_launch`], L2-WP09) are not yet wired to a spawn, and L1's ACP host and MCP gateway call
//! `engine::HicEngine::decide` (with the store as its `PolicySource`) once those exist (L2-WP07). The lane file names
//! `src-tauri/src/hic/` as the home; it lives in L0's per-lane tree instead (`lanes/l2/hic/`,
//! L0-WP04), because a `#[path]` reaching out of `lanes/l2/` is refused by the kit's K6 source
//! scan. It is reached as `crate::lanes::l2::hic`.
#![cfg_attr(not(test), allow(dead_code))]

pub(crate) mod action;
pub(crate) mod auto_decider;
pub(crate) mod command_check;
pub(crate) mod edits;
pub(crate) mod engine;
pub(crate) mod envelope;
pub(crate) mod envelope_store;
pub(crate) mod harness_map;
pub(crate) mod ipc;
pub(crate) mod level;
pub(crate) mod quarantine;
pub(crate) mod record;
pub(crate) mod sandbox_launch;
pub(crate) mod shell_auto;
pub(crate) mod store;
pub(crate) mod taint;

#[cfg(test)]
mod auto_decider_tests;
#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod envelope_store_tests;
#[cfg(test)]
mod envelope_tests;
#[cfg(test)]
mod harness_map_tests;
#[cfg(test)]
mod ipc_tests;
#[cfg(test)]
mod sandbox_launch_tests;
#[cfg(test)]
mod shell_auto_tests;
#[cfg(test)]
mod store_tests;
