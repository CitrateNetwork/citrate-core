//! L7-WP10 (part 1; AR-E9.4, F-23): the mesh decision when the mesh may run only on private links
//! (tailnet, WARP, the local network). Pure; not wired yet.
//!
//! [`decide_private`] is [`crate::cluster_mesh::decide`] with one more rule: a default (not
//! operator) mesh listens only on this machine's private-link addresses, one listen address per
//! private address, on the mesh port. It never listens on an unspecified address (`0.0.0.0`,
//! `::`), a loopback address or a public address. With no private address it stays off and says
//! why ([`NO_PRIVATE_LINK`]). The operator's `CITRATE_CLUSTER_LISTEN` still wins, is labelled as
//! the operator's and runs exactly as today (part 2 review: the operator runbooks listen on
//! `0.0.0.0`, which the daemon refuses in private-only mode; an operator who wants private-only
//! sets `CITRATE_CLUSTER_PRIVATE_ONLY=1` themselves, and the daemon inherits it).
//!
//! Whenever the default mesh turns libp2p on, it also asks the daemon to stay private
//! (`private_only`): dial only private addresses and never a relay, so the relay list is not
//! forwarded (`forward_relays` is false).
//!
//! The addresses come from [`crate::fleet::net::private_links::private_listen_addrs`] (the pairing
//! listener's filter), less IPv6 link-local addresses, which a listen multiaddr cannot carry
//! without a zone.
//!
//! Wiring (part 2): `cluster_mesh::current` calls this through `cluster_mesh::decide_with_links`
//! with the machine's addresses (read only when a default mesh could run), `cluster.rs` forwards
//! `CITRATE_CLUSTER_PRIVATE_ONLY=1` and the comma-separated listen list and keeps the relay list
//! from the daemon, and the daemon filters listen and dial by range (citrate-cluster #28, #30).
//! The mesh stays off by default because `TRANSPORT_SIGNED_OFF` is `false`.

use std::net::IpAddr;

use crate::cluster_mesh::MeshSource;
use crate::fleet::net::private_links::{private_listen_addrs, PrivateLinkPolicy};

/// The mesh port when the mesh is on by default (the port of `cluster_mesh::DEFAULT_LISTEN`).
pub(crate) const MESH_PORT: u16 = 4211;

/// What the member is told when the mesh could be on but this machine has no private link.
pub(crate) const NO_PRIVATE_LINK: &str =
    "Connect a private network (Tailscale, WARP or your local network) to link machines.";

/// The private-only decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrivateMeshDecision {
    pub source: MeshSource,
    /// The listen multiaddrs, empty when the mesh is off.
    pub listen: Vec<String>,
    /// Ask the daemon to listen and dial on private addresses only, and never use a relay.
    pub private_only: bool,
    /// Forward the configured relay list to the daemon.
    pub forward_relays: bool,
    /// Why the mesh is off although it could be on, if that is the reason.
    pub reason: Option<&'static str>,
}

fn multiaddr(ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V4(v) => format!("/ip4/{v}/tcp/{port}"),
        IpAddr::V6(v) => format!("/ip6/{v}/tcp/{port}"),
    }
}

fn ipv6_link_local(ip: &IpAddr) -> bool {
    matches!(ip, IpAddr::V6(v) if (v.segments()[0] & 0xffc0) == 0xfe80)
}

/// The mesh listen addresses among `candidates`: private-link addresses `policy` allows, never an
/// IPv6 link-local one.
pub(crate) fn mesh_listen_ips(policy: PrivateLinkPolicy, candidates: &[IpAddr]) -> Vec<IpAddr> {
    private_listen_addrs(policy, candidates)
        .into_iter()
        .filter(|ip| !ipv6_link_local(ip))
        .collect()
}

/// The decision. `candidates` are this machine's interface addresses; `env_listen` is the
/// operator's `CITRATE_CLUSTER_LISTEN`; `member_off` is the member's own switch.
pub(crate) fn decide_private(
    env_listen: Option<&str>,
    signed_off: bool,
    multi_group: bool,
    member_off: bool,
    policy: PrivateLinkPolicy,
    candidates: &[IpAddr],
) -> PrivateMeshDecision {
    if let Some(l) = env_listen.map(str::trim).filter(|l| !l.is_empty()) {
        return PrivateMeshDecision {
            source: MeshSource::Operator,
            listen: vec![l.to_string()],
            private_only: false,
            forward_relays: true,
            reason: None,
        };
    }
    let off = |reason| PrivateMeshDecision {
        source: MeshSource::Off,
        listen: Vec::new(),
        private_only: false,
        forward_relays: false,
        reason,
    };
    if !(signed_off && multi_group) || member_off {
        return off(None);
    }
    let ips = mesh_listen_ips(policy, candidates);
    if ips.is_empty() {
        return off(Some(NO_PRIVATE_LINK));
    }
    PrivateMeshDecision {
        source: MeshSource::Default,
        listen: ips.into_iter().map(|ip| multiaddr(ip, MESH_PORT)).collect(),
        private_only: true,
        forward_relays: false,
        reason: None,
    }
}

#[cfg(test)]
#[path = "mesh_private_tests.rs"]
mod tests;
