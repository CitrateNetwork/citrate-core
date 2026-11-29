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
    const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let zeros = bytes.iter().take_while(|b| **b == 0).count();
    // Base-58 digits, least significant first.
    let mut digits: Vec<u8> = Vec::with_capacity(bytes.len() * 138 / 100 + 1);
    for &b in &bytes[zeros..] {
        let mut carry = u32::from(b);
        for d in digits.iter_mut() {
            carry += u32::from(*d) << 8;
            *d = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let mut out = String::with_capacity(zeros + digits.len());
    out.extend(std::iter::repeat_n('1', zeros));
    out.extend(digits.iter().rev().map(|d| ALPHABET[*d as usize] as char));
    out
}

/// The PeerId of a secp256k1 key (33-byte compressed point): the identity multihash of the
/// protobuf `PublicKey { Type: Secp256k1 (2), Data: key }`, as the libp2p peer-id spec defines
/// for keys of 42 bytes or less.
pub(crate) fn secp256k1_peer_id(compressed: &[u8; 33]) -> PeerId {
    // protobuf: field 1 varint 2 (0x08 0x02), field 2 bytes of length 33 (0x12 0x21).
    let mut proto = Vec::with_capacity(37);
    proto.extend_from_slice(&[0x08, 0x02, 0x12, 0x21]);
    proto.extend_from_slice(compressed);
    // identity multihash: code 0x00, length 37.
    let mut mh = Vec::with_capacity(39);
    mh.extend_from_slice(&[0x00, proto.len() as u8]);
    mh.extend_from_slice(&proto);
    PeerId(base58btc(&mh))
}

/// The PeerId a linked machine's mesh runs under, or `None` when the link does not verify.
pub(crate) fn device_peer_id(link: &DeviceLinkWire) -> Option<PeerId> {
    verify_link(link).ok()?;
    let msg = link.signing_message().ok()?;
    let key = recover_eip191_key(&msg, &link.device_sig)?;
    let point = key.to_encoded_point(true);
    let compressed: [u8; 33] = point.as_bytes().try_into().ok()?;
    Some(secp256k1_peer_id(&compressed))
}

/// The cluster daemon's listen port for `group` given its base port (0: ephemeral).
pub(crate) fn group_port(base: u16, group: &str) -> u16 {
    if base == 0 {
        return 0;
    }
    let h = Keccak256::digest(group.as_bytes());
    let off = u16::from_be_bytes([h[0], h[1]]) % 1024;
    base.checked_add(off).unwrap_or(0)
}

/// Where to dial `peer` for one group, or `None` unless `ip` is on a private link and `port` is set.
pub(crate) fn mesh_dial_addr(ip: IpAddr, port: u16, peer: &PeerId) -> Option<String> {
    if port == 0 {
        return None;
    }
    super::private_links::is_private_link_ip(ip)?;
    let proto = match ip {
        IpAddr::V4(_) => "ip4",
        IpAddr::V6(_) => "ip6",
    };
    Some(format!("/{proto}/{ip}/tcp/{port}/p2p/{}", peer.as_str()))
}

#[cfg(test)]
mod tests {
    include!("mesh_addr_tests.rs");
}
