// L7-WP08 part c: "Your machines" rows from the probe, the roster, the link store and the tailnet.
// Written red-first: build_machines was a seam that listed nothing.

use super::*;

use crate::device_link::{sign_eip191, sign_revocation, DeviceLinkBody, DeviceLinkWire};
use crate::fleet::PairVia;
use crate::fleet_tailscale::{TsPeer, TsState};

fn seed(b: u8) -> String {
    let mut s = [b; 32];
    s[0] = b | 1;
    hex::encode(s)
}

fn addr_of(seed_hex: &str) -> String {
    crate::comms::address_from_secret_hex(seed_hex).expect("valid seed")
}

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

const MEMBER: u8 = 0x10;
const WALLET: u8 = 0x30;

fn paired(id: &str, label: &str, addr: &str, device: Option<String>) -> FleetDevice {
    FleetDevice {
        id: id.repeat(32),
        label: label.into(),
        tier: Some("T1".into()),
        role: "worker".into(),
        addr: Some(addr.into()),
        paired_at: 1,
        via: PairVia::Issued,
        device_link: None,
        code: None,
        device_address: device,
    }
}

fn this_machine(device: Option<String>) -> ThisMachine {
    ThisMachine {
        id: "a".repeat(32),
        label: "Studio".into(),
        role: "full".into(),
        tier: Some("T2".into()),
        device_address: device,
    }
}

fn tailnet(online: bool) -> TailscaleReport {
    TailscaleReport {
        state: TsState::Running,
        version: None,
        self_host: Some("studio".into()),
        self_ips: vec!["100.64.0.1".into()],
        peers: vec![TsPeer {
            host_name: "linux-box".into(),
            os: "linux".into(),
            ips: vec!["100.101.0.7".into()],
            online,
            dns_name: None,
            user_login: None,
        }],
    }
}

#[test]
fn this_machine_comes_first_then_the_paired_ones() {
    let me = addr_of(&seed(MEMBER));
    let store = DeviceLinkStore {
        links: vec![
            wire(&seed(MEMBER), &seed(0x0a), &seed(WALLET)),
            wire(&seed(MEMBER), &seed(0x11), &seed(WALLET)),
        ],
        revocations: vec![],
    };
    let roster = [
        paired("b", "Linux box", "100.101.0.7", Some(addr_of(&seed(0x11)))),
        paired("c", "Old laptop", "192.168.1.40", None),
    ];
    let rows = build_machines(
        &this_machine(Some(addr_of(&seed(0x0a)))),
        &roster,
        &store,
        &me,
        &tailnet(true),
        true,
    );
    assert_eq!(rows.len(), 3);
    let this = &rows[0];
    assert!(this.this_machine);
    assert_eq!(this.linked, Standing::LinkedUnderYou);
    assert_eq!(this.device_address, Some(addr_of(&seed(0x0a))));
    assert_eq!(this.tailnet_host.as_deref(), Some("studio"));
    let b = &rows[1];
    assert!(!b.this_machine);
    assert_eq!(b.linked, Standing::LinkedUnderYou);
    assert_eq!(b.tailnet_host.as_deref(), Some("linux-box"));
    assert_eq!(b.tailnet_online, Some(true));
    assert_eq!(b.link_security, LinkSecurity::ClassicalE2e);
    let c = &rows[2];
    assert_eq!(c.linked, Standing::PairedNotLinked);
    assert_eq!(c.tailnet_host, None);
    assert_eq!(c.tailnet_online, None);
    assert_eq!(c.link_security, LinkSecurity::None);
    // Not recorded yet (L7-WP05b).
    assert!(rows.iter().all(|r| r.last_seen.is_none()));
}

#[test]
fn a_revoked_machine_says_so_and_has_no_secured_link() {
    let me = addr_of(&seed(MEMBER));
    let dev = addr_of(&seed(0x11));
    let store = DeviceLinkStore {
        links: vec![],
        revocations: vec![sign_revocation(&seed(MEMBER), &dev, 1_790_000_100).expect("revoke")],
    };
    let roster = [paired("b", "Linux box", "100.101.0.7", Some(dev))];
    let rows = build_machines(&this_machine(None), &roster, &store, &me, &tailnet(true), true);
    assert_eq!(rows[1].linked, Standing::Revoked);
    assert_eq!(rows[1].tailnet_host, None, "a revoked machine is not matched");
    assert_eq!(rows[1].link_security, LinkSecurity::None);
    // This machine without a device key is not linked and shows no address.
    assert_eq!(rows[0].linked, Standing::PairedNotLinked);
    assert_eq!(rows[0].device_address, None);
}

#[test]
fn the_link_is_secured_only_with_the_mesh_on_and_never_post_quantum() {
    let me = addr_of(&seed(MEMBER));
    let store = DeviceLinkStore {
        links: vec![wire(&seed(MEMBER), &seed(0x11), &seed(WALLET))],
        revocations: vec![],
    };
    let roster = [paired("b", "Linux box", "100.101.0.7", Some(addr_of(&seed(0x11))))];
    let off = build_machines(&this_machine(None), &roster, &store, &me, &tailnet(false), false);
    assert_eq!(off[1].link_security, LinkSecurity::None);
    assert_eq!(off[1].tailnet_online, Some(false));
    let on = build_machines(&this_machine(None), &roster, &store, &me, &tailnet(false), true);
    assert_eq!(on[1].link_security, LinkSecurity::ClassicalE2e);
    assert!(on.iter().all(|r| r.link_security != LinkSecurity::PqHybridE2e));
}

#[test]
fn a_machine_view_serializes_the_frozen_names() {
    // The TS `MachineView` (src/bridge/lanes/l7.ts, L7 section 3.2).
    let me = addr_of(&seed(MEMBER));
    let rows = build_machines(&this_machine(None), &[], &DeviceLinkStore::default(), &me, &tailnet(true), false);
    let v = serde_json::to_value(&rows[0]).expect("json");
    let mut keys: Vec<&str> = v.as_object().expect("object").keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "deviceAddress",
            "id",
            "label",
            "lastSeen",
            "linkSecurity",
            "linked",
            "role",
            "tailnetHost",
            "tailnetOnline",
            "thisMachine",
            "tier"
        ]
    );
    assert_eq!(v["linked"], "paired-not-linked");
    assert_eq!(v["linkSecurity"], "none");
}
