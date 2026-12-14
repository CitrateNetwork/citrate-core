//! L7-WP17 part a (AR-E9.3, F-22, F-23): Cloudflare WARP as a private link, told apart from a
//! tailnet. Pure.
//!
//! Data source (Rule 7): this machine's private addresses (the same candidates `net_status` and
//! pairing use) and the addresses Tailscale reports as its own (`TailscaleReport.self_ips`).
//! External fact, checked 2026-11-29 on developers.cloudflare.com (Cloudflare One, "Device IPs"):
//! WARP's default device range is 100.96.0.0/12 for IPv4 and 2606:4700:0cf1:1000::/64 for IPv6.
//! The IPv4 range sits inside CGNAT 100.64.0.0/10, which Tailscale also uses, so an address in it
//! is WARP's only when Tailscale does not claim it. The IPv6 range is public address space, which
//! a pairing link never offers (`fleet::hint_ip_allowed`), so it is not reported here.
//!
//! Not covered yet (part b): an organization that set a custom device range (RFC 1918 or CGNAT)
//! reads as a local network; a WARP address that is not the primary route (split tunnel) is not
//! seen until interface enumeration lands; `warp-cli status` is not read.

use std::net::{IpAddr, Ipv4Addr};

use super::link_security::LinkKind;
use super::status::WarpView;

/// Cloudflare WARP's default device IPv4 range.
pub(crate) const WARP_V4: (Ipv4Addr, u8) = (Ipv4Addr::new(100, 96, 0, 0), 12);

/// The address is in WARP's default device range.
pub(crate) fn in_warp_range(ip: IpAddr) -> bool {
    let IpAddr::V4(v) = ip else {
        return false;
    };
    let (base, len) = WARP_V4;
    let mask = u32::MAX << (32 - u32::from(len));
    u32::from(v) & mask == u32::from(base) & mask
}

/// The private link `ip` is on, knowing which addresses Tailscale reports as its own: tailnet for
/// those, WARP for the rest of WARP's range, the local network for any other private address,
/// `None` for an address that is not on a private link.
pub(crate) fn link_kind_of(ip: IpAddr, tailscale: &[IpAddr]) -> Option<LinkKind> {
    super::private_links::is_private_link_ip(ip)?;
    Some(if tailscale.contains(&ip) {
        LinkKind::TailnetOwn
    } else if in_warp_range(ip) {
        LinkKind::Warp
    } else {
        LinkKind::Lan
    })
}

/// WARP as `net_status` reports it: present only when one of `addrs` is a WARP address.
pub(crate) fn warp_view(addrs: &[IpAddr], tailscale: &[IpAddr]) -> WarpView {
    let ips: Vec<String> = addrs
        .iter()
        .filter(|ip| link_kind_of(**ip, tailscale) == Some(LinkKind::Warp))
        .map(IpAddr::to_string)
        .collect();
    WarpView {
        present: !ips.is_empty(),
        ips,
        client: None,
    }
}

#[cfg(test)]
mod tests {
    include!("warp_tests.rs");
}
