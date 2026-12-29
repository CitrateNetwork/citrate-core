//! citrate-membership-prover: the TOK1B membership proof in Citrate Core (B21, ADR 2026-12-07
//! "Deprecate BN254", items M5 in-app prover and M6 node-duty check). It replaces the Semaphore v4
//! Groth16 (BN254) prover and verifier of #1512/#1534, which never merged.
//!
//! The statement, the prover and the verifier are citrate-stark's (citrate-chain
//! `crates/citrate-stark`, `AIR_MEMBERSHIP_V2`): the same code precompile 0x0131 runs, pinned at the
//! bundled node's chain rev. This crate adds only what the app needs around it:
//!
//! - [`seed`]: the member seed type (wiped on drop, no `Clone`, no serde, redacted `Debug`).
//! - [`path`]: the member's path as identity serves it (a hint), checked locally with the circuit's
//!   node hash and against the registry's current root and the commitment's standing (PROVE-066).
//!   This is the path the app proves with.
//! - [`registry`]: the attestor's member tree rebuilt from registry events and checked against the
//!   registry's hash chains and root. The app no longer calls it (PROVE-066 replaced the event
//!   scan with [`path`]); it stays as the library's tested reference for the registry's log format.
//! - [`mint`]: one prove call on a 4-thread pool, the mint calldata, the 0x0131 input.
//!
//! Secret-handling boundary (same discipline as #1534, adapted): the seed and the secret limbs are
//! wiped when dropped, and `prove_mint` takes the seed by value and drops it before it returns;
//! citrate-stark wipes its witness and row table. NOT covered: the trace, LDE and quotient buffers
//! inside Plonky3's prover (moved into it and freed without a wipe), stack temporaries in field
//! arithmetic, and timing (the prover is not constant time). The seed never leaves the Rust
//! process: src-tauri seals it at rest and no command takes or returns it.

#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod mint;
pub mod path;
pub mod registry;
pub mod seed;

pub use citrate_stark::member as stark;
pub use citrate_stark::{AirId, PARAMS_B_PROVEN};
