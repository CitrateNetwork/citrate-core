//! L7-WP07 (core, part b; AR-E9.1, F-21): where to dial one of the member's linked machines on the
//! mesh. Pure; the tailnet matcher and the `AddPeers` call (cluster #22) build on it.
//!
//! - [`device_peer_id`]: a linked machine's libp2p PeerId, from the public key that signed its
//!   DeviceLink as the device, and only when the whole link verifies (member, device and wallet
//!   signatures, `device_link::verify_link`). The cluster daemon runs a machine's mesh under that
//!   same device key (HUP-S8.1) when no relays are set, which is the F-23 default; a group swarm
//!   with relays has its own key (citrate-cluster #17) and is not dialed this way.
//! - [`group_port`]: the daemon's per-group listen port, `base + u16_be(keccak256(group)[0..2]) %
//!   1024` (citrate-cluster `libp2p_transport::group_listen`), 0 when the base is 0 or it overflows.
//! - [`mesh_dial_addr`]: `/ip4|ip6/<addr>/tcp/<port>/p2p/<peer>`, only for a private-link address
//!   (`private_links::is_private_link_ip`) and a non-zero port.
//!
//! A dial address is a location only: the daemon still admits a peer at `identify` by its roster
//! and DeviceLink check, so a wrong address can fail to connect but never admits anyone.

// The tailnet matcher (L7-WP07c, `net/fleet_sync.rs`) is the first reader; until it lands these are
// exercised by tests only.
#![cfg_attr(not(test), allow(dead_code))]

use std::net::IpAddr;

use sha3::{Digest, Keccak256};

use crate::device_link::{recover_eip191_key, verify_link, DeviceLinkWire};

/// A libp2p PeerId in its base58btc text form, built only by [`secp256k1_peer_id`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PeerId(String);

impl PeerId {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// The base58btc (Bitcoin alphabet) text of `bytes`, leading zero bytes as `1`s.
pub(crate) fn base58btc(bytes: &[u8]) -> String {
    // RED seam: no behavior.
    let _ = bytes;
    String::new()
}

/// The PeerId of a secp256k1 key (33-byte compressed point): the identity multihash of the
/// protobuf `PublicKey { Type: Secp256k1 (2), Data: key }`, as the libp2p peer-id spec defines
/// for keys of 42 bytes or less.
pub(crate) fn secp256k1_peer_id(compressed: &[u8; 33]) -> PeerId {
    // RED seam: no behavior.
    let _ = compressed;
    PeerId(String::new())
}

/// The PeerId a linked machine's mesh runs under, or `None` when the link does not verify.
pub(crate) fn device_peer_id(link: &DeviceLinkWire) -> Option<PeerId> {
    // RED seam: no behavior.
    let _ = (link, verify_link, recover_eip191_key);
    None
}

/// The cluster daemon's listen port for `group` given its base port (0: ephemeral).
pub(crate) fn group_port(base: u16, group: &str) -> u16 {
    // RED seam: no behavior.
    let _ = (base, group, Keccak256::digest(b""));
    0
}

/// Where to dial `peer` for one group, or `None` unless `ip` is on a private link and `port` is set.
pub(crate) fn mesh_dial_addr(ip: IpAddr, port: u16, peer: &PeerId) -> Option<String> {
    // RED seam: no behavior.
    let _ = (ip, port, peer);
    None
}

#[cfg(test)]
mod tests {
    include!("mesh_addr_tests.rs");
}
