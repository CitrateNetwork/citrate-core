//! L7-WP07 part c (AR-E9.1, F-21): tailnet peers matched to this member's linked machines, and
//! the per-group addresses the cluster daemon is asked to dial (`AddPeers`, citrate-cluster #22).
//! Pure: the caller reads the files and the Tailscale report.
//!
//! Data source (Rule 7): `fleet.json` (each paired machine's recorded address and, since
//! L7-WP05a, its `deviceAddress`), `device-links.json` (the member's active, unrevoked links), and
//! the Tailscale report (`fleet_tailscale::detect_tailscale_via`: LocalAPI, else the CLI).
//!
//! A tailnet peer is one of the member's machines only when a roster entry carries a device
//! address, the store holds an active link of that device under this member, the link verifies
//! (its PeerId comes from the device signature, `mesh_addr::device_peer_id`), and the entry was
//! paired at one of that peer's tailnet addresses. Every other tailnet peer is listed so Machines
//! can show it, and is never dialed. A match only says where to dial: admission is still the
//! daemon's roster and DeviceLink check at identify.
//!
//! Not covered yet: a machine paired over the local network, or whose tailnet address changed
//! since pairing, is not matched until its tailnet host is recorded (whois, L7-WP05b). A group
//! swarm with relays runs under its own per-group PeerId (citrate-cluster #17), so auto-fill is off
//! for it; the operator's `CITRATE_CLUSTER_BOOTSTRAP` always wins.

// L7-WP07 part d: `cluster::autofill_peers` asks the daemon to dial `autofill_addrs` after a
// group join. The bundled daemon serves AddPeers from cluster e2d2449 (L7-WP22 pins it).
// `match_tailnet` is read by `net_machines` (L7-WP08c).

use std::net::IpAddr;

use super::link_security::LinkKind;
use super::mesh_addr::{device_peer_id, group_port, mesh_dial_addr, PeerId};
use super::private_links::is_private_link_ip;
use crate::device_link::DeviceLinkStore;
use crate::fleet::FleetDevice;
use crate::fleet_tailscale::TailscaleReport;

/// One of the member's linked machines, found on the tailnet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkedPeer {
    /// Its roster id (`fleet.json`).
    pub fleet_id: String,
    /// Its tailnet host name, as Tailscale reports it.
    pub host: String,
    /// The tailnet address it was paired at (and is dialed at).
    pub ip: IpAddr,
    /// The PeerId its mesh runs under (from its DeviceLink).
    pub peer: PeerId,
    /// Whether Tailscale reports the peer online.
    pub online: bool,
}

/// The tailnet, sorted into the member's linked machines and everything else.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TailnetMatches {
    pub linked: Vec<LinkedPeer>,
    /// Host names of tailnet peers that are not a linked machine: shown, never dialed.
    pub unmatched: Vec<String>,
}

/// The tailnet addresses of a peer (anything else Tailscale lists is dropped).
fn tailnet_ips(ips: &[String]) -> Vec<IpAddr> {
    ips.iter()
        .filter_map(|s| s.parse::<IpAddr>().ok())
        .filter(|ip| is_private_link_ip(*ip) == Some(LinkKind::TailnetOwn))
        .collect()
}

/// Match the tailnet's peers to the member's linked machines. `member` is this member's address.
pub(crate) fn match_tailnet(
    roster: &[FleetDevice],
    links: &DeviceLinkStore,
    member: &str,
    ts: &TailscaleReport,
) -> TailnetMatches {
    let mut out = TailnetMatches::default();
    for p in &ts.peers {
        let ips = tailnet_ips(&p.ips);
        let found = roster.iter().find_map(|d| {
            let at: IpAddr = d.addr.as_deref()?.parse().ok()?;
            if !ips.contains(&at) {
                return None;
            }
            let device = d.device_address.as_deref()?;
            let peer = device_peer_id(links.active_link(member, device)?)?;
            Some(LinkedPeer {
                fleet_id: d.id.clone(),
                host: p.host_name.clone(),
                ip: at,
                peer,
                online: p.online,
            })
        });
        match found {
            Some(l) => out.linked.push(l),
            None => out.unmatched.push(p.host_name.clone()),
        }
    }
    out
}

/// The addresses to hand the daemon for `group` (each ends in `/p2p/<PeerId>`).
pub(crate) fn group_dial_addrs(linked: &[LinkedPeer], group: &str, base_port: u16) -> Vec<String> {
    let port = group_port(base_port, group);
    linked
        .iter()
        .filter_map(|l| mesh_dial_addr(l.ip, port, &l.peer))
        .collect()
}

/// Whether core fills the daemon's peers for a group itself: only with the mesh on, no relays
/// for the group, and no operator `CITRATE_CLUSTER_BOOTSTRAP` (the operator's list wins).
pub(crate) fn autofill_applies(
    mesh_on: bool,
    relays: bool,
    operator_bootstrap: Option<&str>,
) -> bool {
    mesh_on && !relays && operator_bootstrap.is_none_or(|b| b.trim().is_empty())
}

/// The base TCP port of the mesh listen multiaddr (`/ip4/<a>/tcp/<p>` or `/ip6/<a>/tcp/<p>`, as
/// `cluster_mesh` decides it). Anything else (QUIC, a `/p2p` suffix, junk) gives `None`: core
/// then dials nothing rather than guess a port.
pub(crate) fn listen_port(listen: &str) -> Option<u16> {
    let parts: Vec<&str> = listen.trim().split('/').collect();
    match parts.as_slice() {
        ["", "ip4" | "ip6", ip, "tcp", port] if ip.parse::<IpAddr>().is_ok() => port.parse().ok(),
        _ => None,
    }
}

/// What this run's daemon is asked to dial for `group` (L7-WP07 part d): the member's linked
/// machines on the tailnet at the group's port, or nothing when auto-fill does not apply
/// ([`autofill_applies`]) or the listen port is not a fixed TCP port.
#[allow(clippy::too_many_arguments)]
pub(crate) fn autofill_addrs(
    roster: &[FleetDevice],
    links: &DeviceLinkStore,
    member: &str,
    ts: &TailscaleReport,
    group: &str,
    listen: Option<&str>,
    relays: bool,
    operator_bootstrap: Option<&str>,
) -> Vec<String> {
    if !autofill_applies(listen.is_some(), relays, operator_bootstrap) {
        return Vec::new();
    }
    let Some(base) = listen.and_then(listen_port) else {
        return Vec::new();
    };
    group_dial_addrs(
        &match_tailnet(roster, links, member, ts).linked,
        group,
        base,
    )
}

#[cfg(test)]
mod tests {
    include!("fleet_sync_tests.rs");
}
