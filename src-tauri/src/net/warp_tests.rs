// L7-WP17 (part a): Cloudflare WARP addresses told apart from tailnet ones. Written red-first: the
// classifier was a seam that never said WARP, so these failed.

use super::*;

fn ip(s: &str) -> IpAddr {
    s.parse().expect("ip")
}

#[test]
fn the_warp_range_is_cloudflares_default_device_range() {
    // developers.cloudflare.com, Cloudflare One "Device IPs", checked 2026-11-29: default IPv4
    // 100.96.0.0/12 (inside CGNAT 100.64.0.0/10).
    assert_eq!(WARP_V4, (std::net::Ipv4Addr::new(100, 96, 0, 0), 12));
    for inside in ["100.96.0.1", "100.100.12.7", "100.111.255.254"] {
        assert!(in_warp_range(ip(inside)), "{inside}");
    }
    for outside in ["100.95.255.255", "100.112.0.1", "100.64.0.1", "10.0.0.1", "2606:4700:cf1:1000::5"] {
        assert!(!in_warp_range(ip(outside)), "{outside}");
    }
}

#[test]
fn warp_range_is_classified_as_warp_not_tailnet() {
    // Tailscale also hands out 100.96.0.0/12 addresses: what Tailscale says is its own is tailnet.
    let ts = [ip("100.101.102.103")];
    assert_eq!(link_kind_of(ip("100.101.102.103"), &ts), Some(LinkKind::TailnetOwn));
    assert_eq!(link_kind_of(ip("100.101.0.9"), &ts), Some(LinkKind::Warp));
    assert_eq!(link_kind_of(ip("100.101.0.9"), &[]), Some(LinkKind::Warp));
    // A Tailscale address outside the WARP range.
    assert_eq!(link_kind_of(ip("100.70.0.2"), &[ip("100.70.0.2")]), Some(LinkKind::TailnetOwn));
    // CGNAT outside the WARP range and not Tailscale's: a local-network address.
    assert_eq!(link_kind_of(ip("100.70.0.2"), &[]), Some(LinkKind::Lan));
    assert_eq!(link_kind_of(ip("192.168.1.20"), &ts), Some(LinkKind::Lan));
    // Never a private link.
    for bad in ["8.8.8.8", "127.0.0.1", "169.254.169.254", "0.0.0.0", "2606:4700:cf1:1000::5"] {
        assert_eq!(link_kind_of(ip(bad), &ts), None, "{bad}");
    }
}

#[test]
fn warp_absent_is_reported_not_guessed() {
    assert_eq!(warp_view(&[ip("192.168.1.20")], &[]), WarpView::default());
    assert_eq!(warp_view(&[], &[]), WarpView::default());
    // An address Tailscale owns is never reported as WARP.
    let ts = [ip("100.101.102.103")];
    assert_eq!(warp_view(&[ip("100.101.102.103")], &ts), WarpView::default());
    assert_eq!(
        warp_view(&[ip("192.168.1.20"), ip("100.100.12.7")], &ts),
        WarpView {
            present: true,
            ips: vec!["100.100.12.7".to_string()],
            client: None,
        }
    );
}
