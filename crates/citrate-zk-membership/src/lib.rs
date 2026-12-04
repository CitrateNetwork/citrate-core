//! citrate-zk-membership: the TOK1B membership proof in Citrate Core.
//!
//! The circuit is Semaphore v4 reused unchanged (v4.14.5; production artifacts 4.13.0, the
//! BinaryMerkleRoot-fix ceremony). Chain PR #525 holds the verifier contract and the pin table this
//! crate copies. Interface: codex LOG "TOK1B INTERFACE X6" (TOK-ZK) and its core consumer amendment.
//!
//! - [`artifact`]: circuit files are accepted only when their sha256 equals the pin, before any
//!   parser sees them.
//! - [`vk`]: the embedded, pinned verification keys (one per depth 1..32).
//! - [`verify`]: the off-chain Groth16 check (I3-9 node duty), same outcome as the chain verifier.
//! - [`field`]: the chain encodings (scope, mint and re-proof messages, the public-input hash).
//!
//! Nothing here touches a member secret. The I3-4 prover (secret loaded from kit custody, wiped
//! after use) builds on the [`artifact`] gate.

#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod artifact;
pub mod field;
pub mod pins;
pub mod verify;
pub mod vk;

pub use field::U256;
pub use verify::{verify_membership, verify_proof, MembershipProof, VerifyError};
pub use vk::VerifyingKeys;
