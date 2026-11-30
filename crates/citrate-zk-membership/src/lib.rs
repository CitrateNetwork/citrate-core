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
//! - [`prove`]: the I3-4 in-app prover. [`witness`] runs the pinned circom calculator in the wasmi
//!   interpreter, [`zkey`] reads the pinned proving key, and [`secret`] holds the secret scalar and
//!   the witness in types that wipe themselves and never print their contents.

pub mod artifact;
pub mod field;
pub mod pins;
pub mod prove;
pub mod secret;
pub mod verify;
pub mod vk;
pub mod witness;
pub mod zkey;

pub use field::U256;
pub use verify::{verify_membership, verify_proof, MembershipProof, VerifyError};
pub use vk::VerifyingKeys;
