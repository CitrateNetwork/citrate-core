//! The build flavour: the release app, or the devnet QA app (`--features devnet-flavor`).
//!
//! A devnet QA build is installed next to the release app on a member's Mac. It must never
//! read or write the release app's data: its app data folder, its OS keychain namespaces and
//! its chain RPC are all different. Every identifier the app derives a location from is
//! defined HERE, once, so the two flavours cannot drift apart file by file.
//!
//! The devnet identifier starts with the release one (`ai.citrate.core.devnet`), so every
//! guard that denies paths starting `ai.citrate.core` (agent-guard, `grant_deny`,
//! `fl_datasets`) still covers the devnet app's data.
//!
//! The release flavour's values are the shipped ones, unchanged; `flavor_tests` pins them.

/// True in a devnet QA build.
pub const IS_DEVNET: bool = cfg!(feature = "devnet-flavor");

/// The Tauri bundle identifier (`tauri.conf.json` `identifier`, or
/// `tauri.devnet.conf.json` for the devnet build). The app data dir is named after it.
#[cfg(not(feature = "devnet-flavor"))]
pub const APP_IDENTIFIER: &str = "ai.citrate.core";
#[cfg(feature = "devnet-flavor")]
pub const APP_IDENTIFIER: &str = "ai.citrate.core.devnet";

/// The app's general OS keychain service (node storage key, AI provider keys, MCP env values,
/// history keys, the keyring probe).
#[cfg(not(feature = "devnet-flavor"))]
pub const KEYRING_SERVICE: &str = "ai.citrate.core";
#[cfg(feature = "devnet-flavor")]
pub const KEYRING_SERVICE: &str = "ai.citrate.core.devnet";

/// The custody vault's OS keychain service (it MUST differ from [`KEYRING_SERVICE`]; see
/// `CUSTODY_KEYRING_SERVICE` in the app crate).
#[cfg(not(feature = "devnet-flavor"))]
pub const CUSTODY_KEYRING_SERVICE: &str = "ai.citrate.core.custody";
#[cfg(feature = "devnet-flavor")]
pub const CUSTODY_KEYRING_SERVICE: &str = "ai.citrate.core.devnet.custody";

/// The chain RPC the app's Rust paths read from and broadcast to when they do not go through
/// the member's own node. Release: the public Citrate RPC. Devnet: the devnet's RPC through the
/// loopback SSH tunnel the devnet QA runbook sets up (`-L 18545:127.0.0.1:18545`); it never
/// reaches a production endpoint.
#[cfg(not(feature = "devnet-flavor"))]
pub const CHAIN_RPC_URL: &str = "https://rpc.citrate.ai";
#[cfg(feature = "devnet-flavor")]
pub const CHAIN_RPC_URL: &str = "http://127.0.0.1:18545";

#[cfg(test)]
mod tests {
    include!("flavor_tests.rs");
}
