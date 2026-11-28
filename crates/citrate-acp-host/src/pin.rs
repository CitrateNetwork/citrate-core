//! The protocol pin (L1-WP02): which `agent-client-protocol` release and which ACP protocol version
//! this host is built against. `tests/pin_tests.rs` checks both against `Cargo.lock` and the crate.

/// The crates.io name of the ACP SDK.
pub const ACP_CRATE: &str = "agent-client-protocol";

/// The exact SDK release (`Cargo.toml` pins `=5.6.1`).
pub const ACP_CRATE_VERSION: &str = "5.6.1";

/// The crates.io sha256 of that release as reviewed at intake (`release/dep-intake.json`), the
/// value `Cargo.lock` must carry: a lock edit that keeps the version but swaps the archive fails
/// `tests/pin_tests.rs::acp_crate_checksum_is_the_reviewed_one`.
pub const ACP_CRATE_SHA256: &str =
    "e2889673b9bc92e57857cb780f5431b684840c78a95a8edaa4afc00293d10dda";

/// The registry the reviewed release came from.
pub const ACP_CRATE_SOURCE: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// The ACP protocol version Core negotiates in `initialize` (the SDK's stable `LATEST`).
pub fn protocol_version() -> u16 {
    agent_client_protocol::schema::ProtocolVersion::LATEST.as_u16()
}
