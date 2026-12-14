// L7-WP07 (core, part b): a linked machine's libp2p PeerId from its DeviceLink, the per-group mesh
// port, and the dial address. Written red-first: the functions were seams with no behavior.
//
// Vectors were computed independently of this crate (no k256, no sha3 here): @noble/curves
// secp256k1 for the compressed public key, @noble/hashes keccak_256 for the port, @scure/base
// base58 for the PeerId, following the libp2p peer-id spec (protobuf PublicKey { Type = 2
// Secp256k1, Data = 33-byte compressed key }, identity multihash, base58btc).

use super::*;

use crate::device_link::{sign_eip191, DeviceLinkBody, DeviceLinkWire};

/// device_link_tests' seed rule: 32 bytes of `b` with the first byte `b | 1`.
fn seed(b: u8) -> String {
    let mut s = [b; 32];
    s[0] = b | 1;
    hex::encode(s)
}

fn addr_of(seed_hex: &str) -> String {
    crate::comms::address_from_secret_hex(seed_hex).expect("valid seed")
}

fn compressed(seed_hex: &str) -> [u8; 33] {
    let bytes = hex::decode(seed_hex).expect("hex");
    let sk = k256::ecdsa::SigningKey::from_slice(&bytes).expect("scalar");
    let p = sk.verifying_key().to_encoded_point(true);
    p.as_bytes().try_into().expect("33 bytes")
}

/// A DeviceLink signed by real member, device and wallet keys.
fn wire(member: &str, device: &str, wallet: &str) -> DeviceLinkWire {
    let b = DeviceLinkBody::new(
        &addr_of(member),
        &addr_of(device),
        &addr_of(wallet),
        0,
        "laptop",
        1_790_000_000,
    )
    .expect("valid");
    let msg = b.signing_message();
    DeviceLinkWire {
        member_sig: sign_eip191(member, &msg).expect("sign"),
        device_sig: sign_eip191(device, &msg).expect("sign"),
        wallet_sig: sign_eip191(wallet, &msg).expect("sign"),
        member: b.member,
        device: b.device,
        wallet: b.wallet,
        index: b.index,
        label: b.label,
        issued_at: b.issued_at,
    }
}

const PEER_11: &str = "16Uiu2HAmHzBkRq62mG95vsjKMuYQBezZCtjPXYWUoyVxMxi71aB3";
const PEER_02: &str = "16Uiu2HAm3DhPMSPJj8Gwqje6ow74qEMgfPMaooksyM6ZT7LgL7PC";

#[test]
fn a_secp256k1_key_gives_the_libp2p_peer_id() {
    assert_eq!(
        hex::encode(compressed(&seed(0x11))),
        "034f355bdcb7cc0af728ef3cceb9615d90684bb5b2ca5f859ab0f0b704075871aa"
    );
    assert_eq!(secp256k1_peer_id(&compressed(&seed(0x11))).as_str(), PEER_11);
    assert_eq!(
        hex::encode(compressed(&seed(0x02))),
        "0273cc1d9e6ee696a6ac6ee621c27d7775ebf14d10b64e35a78330b5963b3105a7"
    );
    assert_eq!(secp256k1_peer_id(&compressed(&seed(0x02))).as_str(), PEER_02);
}

#[test]
fn base58_keeps_leading_zero_bytes() {
    assert_eq!(base58btc(&[]), "");
    assert_eq!(base58btc(&[0]), "1");
    assert_eq!(base58btc(&[0, 0, 1]), "112");
    assert_eq!(base58btc(&[0xff]), "5Q");
    assert_eq!(base58btc(b"hello world"), "StV1DL6CwTryKyV");
}

#[test]
fn the_peer_id_comes_from_the_device_key_of_a_verified_link() {
    let w = wire(&seed(0x01), &seed(0x11), &seed(0x03));
    assert_eq!(
        device_peer_id(&w).map(|p| p.as_str().to_string()),
        Some(PEER_11.to_string())
    );
    // Never the member's or the wallet's key.
    assert_ne!(
        device_peer_id(&w),
        Some(secp256k1_peer_id(&compressed(&seed(0x01))))
    );
    assert_ne!(
        device_peer_id(&w),
        Some(secp256k1_peer_id(&compressed(&seed(0x03))))
    );
}

#[test]
fn a_link_that_does_not_verify_gives_no_peer_id() {
    let w = wire(&seed(0x01), &seed(0x11), &seed(0x03));
    // The device signature made by another key.
    let mut other = w.clone();
    other.device_sig = wire(&seed(0x01), &seed(0x05), &seed(0x03)).device_sig;
    assert_eq!(device_peer_id(&other), None);
    // A broken member or wallet signature fails the whole link, too.
    let mut m = w.clone();
    m.member_sig = w.wallet_sig.clone();
    assert_eq!(device_peer_id(&m), None);
    // A body field changed after signing.
    let mut b = w.clone();
    b.label = "renamed".into();
    assert_eq!(device_peer_id(&b), None);
    // Garbage.
    let mut g = w;
    g.device_sig = "0x1234".into();
    assert_eq!(device_peer_id(&g), None);
}

#[test]
fn the_group_port_is_the_cluster_daemons() {
    // citrate-cluster libp2p_transport.rs group_listen: base + u16_be(keccak256(group)[0..2]) % 1024.
    assert_eq!(group_port(4211, "group-7f3a"), 4725);
    assert_eq!(group_port(4211, "v60-nat-spike-0"), 4265);
    assert_eq!(group_port(4211, ""), 4677);
    for g in ["a", "b", "team & co", "ü"] {
        let p = group_port(4211, g);
        assert!((4211..4211 + 1024).contains(&p), "{g}: {p}");
    }
    // Port 0 stays ephemeral, and an overflow falls back to ephemeral, as in the daemon.
    assert_eq!(group_port(0, "group-7f3a"), 0);
    assert_eq!(group_port(65_000, "group-7f3a"), 65_514);
    assert_eq!(group_port(65_500, "group-7f3a"), 0);
}

#[test]
fn multiaddrs_end_in_the_peer_id_from_the_device_link() {
    let w = wire(&seed(0x01), &seed(0x11), &seed(0x03));
    let peer = device_peer_id(&w).expect("peer");
    let v4 = mesh_dial_addr("100.101.102.103".parse().expect("ip"), 4725, &peer);
    assert_eq!(
        v4.as_deref(),
        Some("/ip4/100.101.102.103/tcp/4725/p2p/16Uiu2HAmHzBkRq62mG95vsjKMuYQBezZCtjPXYWUoyVxMxi71aB3")
    );
    let v6 = mesh_dial_addr("fd7a:115c:a1e0::9".parse().expect("ip"), 4725, &peer);
    assert_eq!(
        v6.as_deref(),
        Some("/ip6/fd7a:115c:a1e0::9/tcp/4725/p2p/16Uiu2HAmHzBkRq62mG95vsjKMuYQBezZCtjPXYWUoyVxMxi71aB3")
    );
}

#[test]
fn a_dial_address_is_only_ever_on_a_private_link_and_a_real_port() {
    let peer = secp256k1_peer_id(&compressed(&seed(0x11)));
    for ip in ["8.8.8.8", "127.0.0.1", "0.0.0.0", "169.254.169.254", "2001:db8::1", "::1"] {
        assert_eq!(mesh_dial_addr(ip.parse().expect("ip"), 4725, &peer), None, "{ip}");
    }
    assert_eq!(mesh_dial_addr("192.168.1.20".parse().expect("ip"), 0, &peer), None);
    assert!(mesh_dial_addr("192.168.1.20".parse().expect("ip"), 4211, &peer).is_some());
}
