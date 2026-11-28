//! The HIC (Human In Control) policy engine (planset v060, lanes/L2_HIC_SANDBOX_DEPLOY.md
//! section 3.1, L2-WP03). The model it enforces is the federation's
//! `.agentile/planset/2026-07-22-citrate-quorum/04_HIC_MODEL.md` as amended by
//! `ADR-2026-11-27-hic3-sandboxed-autonomy.md` (citrate-federation main).
//!
//! Levels ([`level`]), what an agent asks for ([`action`]), the HIC-2 envelope ([`envelope`]),
//! the decision matrix and record-before-effect ([`engine`]) and the outbox records ([`record`]).
//!
//! Implemented, not wired: nothing in the running app calls the engine yet. The level store is
//! L2-WP04, the envelope store L2-WP05, the sandbox launch record L2-WP09; L1's ACP host and MCP
//! gateway call `engine::HicEngine::decide` once those exist. The module is declared from
//! `lanes/l2/mod.rs` with `#[path]` so the files keep the lane file's `src-tauri/src/hic/` home;
//! it is reached as `crate::lanes::l2::hic`.
#![allow(dead_code)] // day 1: frozen shapes, the matrix lands next

pub(crate) mod action;
pub(crate) mod engine;
pub(crate) mod envelope;
pub(crate) mod level;
pub(crate) mod record;

#[cfg(test)]
mod engine_tests;
