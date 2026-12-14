//! HUP-S8.4 prep (US-8.2 "mesh on by default"): the policy that decides whether the cluster daemon
//! runs the cross-machine libp2p transport, built now and OFF by default.
//!
//! Today the transport is on only when the operator sets `CITRATE_CLUSTER_LISTEN` (CL-S3, soak-gated).
//! US-8.2 asks for the mesh to be on by default once it is safe. That needs, in this order:
//!
//! 1. the CL-S4 transport sign-off (citrate-cluster Rule 8, security lead + owner):
//!    [`TRANSPORT_SIGNED_OFF`];
//! 2. a daemon that serves every group from one process: [`MULTI_GROUP_DAEMON`]. citrate-cluster
//!    main serves every group (HUP-S8.4: one swarm per group, group seeds, opt-in mDNS; merged in
//!    citrate-cluster #11), and the bundled daemon is built from main at the rev pinned in
//!    `release/components.json`. V60 MESH-1: the flag is `true`, and a test ties it to the pin
//!    ([`MULTI_GROUP_DAEMON_REVS`]), so a pin bump to an unchecked rev fails the build;
//! 3. the two-machine soak and a 50-node ladder step on separate machines (DGX team).
//!
//! [`TRANSPORT_SIGNED_OFF`] is still `false` (pending owner + security sign-off), so [`decide`] gives
//! exactly today's answer: the operator's env, or off. When both flip, the mesh is on by default on [`DEFAULT_LISTEN`] and a
//! member can turn it off (`<app data>/cluster/mesh.json`, `cluster_mesh_set_enabled`). The member
//! sees the honest state either way (`cluster_mesh_status`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// CL-S4 transport sign-off recorded in this build. PENDING OWNER + SECURITY SIGN-OFF: `false`.
/// V60 MESH-2: it may be `true` only with a sign-off record at `release/signoffs/CL-S4.json` that
/// VERIFIES: the owner's and the security lead's EIP-191 signatures recover to the keys registered
/// for those roles in `release/signoffs/signers.json`, and the packet copy committed beside the
/// record hashes to the signed sha256. The test `signed_flag_requires_signoff_record` fails the
/// build otherwise.
// @flag TRANSPORT_SIGNED_OFF
pub(crate) const TRANSPORT_SIGNED_OFF: bool = false;

/// The bundled daemon serves every group from one process (citrate-cluster HUP-S8.4, on main since
/// #11). V60 MESH-1: `true`, because the pinned `cluster-daemon` rev is in
/// [`MULTI_GROUP_DAEMON_REVS`]. On its own this turns nothing on: the mesh default also needs
/// [`TRANSPORT_SIGNED_OFF`].
// @flag MULTI_GROUP_DAEMON
pub(crate) const MULTI_GROUP_DAEMON: bool = true;

/// V60 MESH-1: the citrate-cluster revs checked to serve every group from one daemon process. The
/// test `the_multi_group_flag_matches_the_bundled_daemon` requires the `cluster-daemon` rev pinned in
/// `release/components.json` to be one of these while [`MULTI_GROUP_DAEMON`] is true. Add a rev here
/// only after checking that daemon (citrate-cluster `tests/multigroup_multiprocess.rs` and
/// `tests/mesh1_multigroup.rs` green at that rev).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const MULTI_GROUP_DAEMON_REVS: &[&str] = &[
    // citrate-cluster main, P-fleet (#11); shipped in 0.5.0 and 0.5.1.
    "755cf217226094147e4e67909ab96ccbb5aeeb2a",
    // citrate-cluster main #25 (L7-WP22, 0.6.0; adds MESH-1 #16, per-group PeerIds #17, the Windows
    // pipe fix #19, addPeers/addrs IPC #22, libp2p 0.57 #24). Checked 2026-11-30: rustc 1.96.0
    // --locked on citrate-core-linux-build, multigroup_multiprocess 4/4 and mesh1_multigroup 2/2;
    // citrate-cluster CI run 46308404827 green (Linux workspace + Windows cluster-daemon tests).
    "6d91ee6ebb1b6a41ca993e3b87f3a68bf66762dc",
    // citrate-cluster main #31 (L0-WP18c, 0.6.0; adds L7-WP10 listen addresses and the private-only
    // mode #28/#30, and the PQ inner layer on direct mesh links #31). Checked 2026-11-30:
    // citrate-cluster CI run 46387491703 on 2fb60c90, rustc 1.96.0 --locked, job
    // "rust (fmt, clippy, test)": multigroup_multiprocess 4/4 and mesh1_multigroup 2/2 green; the
    // Windows cluster-daemon test job green in the same run.
    "2fb60c9063020a830cc313cd0ac146438a81b1b5",
    // citrate-cluster main #33 (L0-WP18d, 0.6.0; #32 relayed circuits run the PQ inner layer, #33
    // the Windows dcutr fix). Checked 2026-11-30: citrate-cluster CI run 46405401834 on 88056aae,
    // rustc 1.96.0 --locked, job "rust (fmt, clippy, test)": mesh1_multigroup 2/2 and
    // multigroup_multiprocess 4/4 green; the Windows cluster-daemon test job green in the same run.
    "88056aae3ff594ea2227c5e73c809629f0f97130",
];

/// Listen address when the mesh is on by default. PENDING OWNER SIGN-OFF (port 4211, all interfaces).
pub(crate) const DEFAULT_LISTEN: &str = "/ip4/0.0.0.0/tcp/4211";

const ENV_LISTEN: &str = "CITRATE_CLUSTER_LISTEN";

/// Where the mesh decision came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum MeshSource {
    /// `CITRATE_CLUSTER_LISTEN` is set.
    Operator,
    /// On by default (both preconditions met, member did not turn it off).
    Default,
    /// Off.
    Off,
}

/// The decision: the listen address to use, or none (in-process transport).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MeshDecision {
    pub source: MeshSource,
    /// The listen multiaddr, or several comma-separated (L7-WP10: one per private-link address).
    pub listen: Option<String>,
    /// L7-WP10: ask the daemon to listen and dial on private-link addresses only
    /// (`CITRATE_CLUSTER_PRIVATE_ONLY=1`). Set for the default mesh only.
    pub private_only: bool,
    /// L7-WP10: let the daemon inherit the operator's relay list. False when private-only.
    pub forward_relays: bool,
    /// L7-WP10: why a mesh that could be on is off (no private link), if that is the reason.
    pub reason: Option<&'static str>,
}

/// The policy. `env_listen` is the operator's `CITRATE_CLUSTER_LISTEN`; `member_off` is the member's
/// own off switch. The operator's setting always wins.
pub(crate) fn decide(
    env_listen: Option<&str>,
    signed_off: bool,
    multi_group: bool,
    member_off: bool,
) -> MeshDecision {
    if let Some(l) = env_listen.map(str::trim).filter(|l| !l.is_empty()) {
        return MeshDecision {
            source: MeshSource::Operator,
            listen: Some(l.to_string()),
            private_only: false,
            forward_relays: true,
            reason: None,
        };
    }
    if signed_off && multi_group && !member_off {
        return MeshDecision {
            source: MeshSource::Default,
            listen: Some(DEFAULT_LISTEN.to_string()),
            private_only: false,
            forward_relays: true,
            reason: None,
        };
    }
    MeshDecision {
        source: MeshSource::Off,
        listen: None,
        private_only: false,
        forward_relays: true,
        reason: None,
    }
}

/// L7-WP10 part 2: the decision Core runs. The same as [`decide`] for the operator's setting and
/// for "off"; a default mesh runs only on this machine's private-link addresses
/// ([`crate::lanes::l7::mesh_private::decide_private`]) and asks the daemon to stay private.
/// `candidates` (this machine's addresses) is read only when a default mesh could run, so today's
/// build (not signed off) never probes the network for it.
pub(crate) fn decide_with_links(
    env_listen: Option<&str>,
    signed_off: bool,
    multi_group: bool,
    member_off: bool,
    policy: crate::fleet::net::private_links::PrivateLinkPolicy,
    candidates: impl FnOnce() -> Vec<std::net::IpAddr>,
) -> MeshDecision {
    let base = decide(env_listen, signed_off, multi_group, member_off);
    if base.source != MeshSource::Default {
        // The operator's setting and "off" are today's decision; nothing is probed.
        return base;
    }
    let p = crate::lanes::l7::mesh_private::decide_private(
        None,
        signed_off,
        multi_group,
        member_off,
        policy,
        &candidates(),
    );
    if p.source == MeshSource::Default && !p.listen.is_empty() {
        MeshDecision {
            source: MeshSource::Default,
            listen: Some(p.listen.join(",")),
            private_only: p.private_only,
            forward_relays: p.forward_relays,
            reason: None,
        }
    } else {
        // No private link: the default mesh stays off (never 0.0.0.0) and says why.
        MeshDecision {
            source: MeshSource::Off,
            listen: None,
            private_only: false,
            forward_relays: true,
            reason: p.reason,
        }
    }
}

/// This machine's candidate mesh addresses: the primary LAN address and its own tailnet
/// addresses (the pairing listener's inputs, `fleet::candidate_ips`).
fn machine_ips(app_data: Option<&Path>) -> Vec<std::net::IpAddr> {
    let tailnet =
        crate::fleet_tailscale::tailnet_ipv4s(&crate::fleet_tailscale::detect_tailscale(app_data));
    crate::fleet::candidate_ips(crate::fleet::primary_lan_ip(), &tailnet)
}

/// What the member is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MeshStatus {
    pub on: bool,
    pub source: MeshSource,
    pub signed_off: bool,
    /// L7-WP10: the daemon listens and dials on private-link addresses only.
    pub private_only: bool,
    /// L7-WP10: the listen multiaddrs (empty when off).
    pub listen_addrs: Vec<String>,
    pub note: String,
}

pub(crate) fn status_for(
    d: &MeshDecision,
    signed_off: bool,
    multi_group: bool,
    member_off: bool,
) -> MeshStatus {
    let note = match d.source {
        MeshSource::Operator => {
            "The cross-machine mesh is on (an operator setting on this machine).".to_string()
        }
        MeshSource::Default => "The cross-machine mesh is on.".to_string(),
        MeshSource::Off if !signed_off => "The cross-machine mesh is off. It turns on by default \
            once its security review is signed off; until then only an operator can turn it on."
            .to_string(),
        MeshSource::Off if !multi_group => "The cross-machine mesh is off. It turns on by default \
            once one Citrate Core can mesh every group you are in."
            .to_string(),
        MeshSource::Off if member_off => "You turned the cross-machine mesh off.".to_string(),
        MeshSource::Off => match d.reason {
            Some(r) => format!("The cross-machine mesh is off. {r}"),
            None => "The cross-machine mesh is off.".to_string(),
        },
    };
    let note = if d.source == MeshSource::Default && d.private_only {
        "The cross-machine mesh is on, on your private links only.".to_string()
    } else {
        note
    };
    MeshStatus {
        on: d.listen.is_some(),
        source: d.source,
        signed_off,
        private_only: d.private_only,
        listen_addrs: d
            .listen
            .as_deref()
            .map(|l| l.split(',').map(|a| a.trim().to_string()).collect())
            .unwrap_or_default(),
        note,
    }
}

/// The member's switch, `<app data>/cluster/mesh.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemberMesh {
    #[serde(default)]
    off: bool,
}

fn member_file(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    Ok(member_file_at(
        &app.path().app_data_dir().map_err(|e| e.to_string())?,
    ))
}

/// `<app data>/cluster/mesh.json`, beside `device_link::store_path`'s `device-links.json`. The one
/// place this path is built: [`member_file`] (the switch's reader and writer) and [`status_at_dir`]
/// both use it.
fn member_file_at(app_data: &Path) -> PathBuf {
    app_data.join("cluster").join("mesh.json")
}

fn member_off(app: &tauri::AppHandle) -> bool {
    member_file(app).is_ok_and(|p| member_off_at(&p))
}

/// The member's switch read from `path`: off only when the file says so (missing or unreadable
/// reads as not off, as before).
fn member_off_at(path: &Path) -> bool {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<MemberMesh>(&b).ok())
        .is_some_and(|m| m.off)
}

/// L7 `net_status`: what [`cluster_mesh_status`] says, read from the app data dir instead of an
/// app handle (the same `<app data>/cluster/mesh.json`), so the network status watcher can read it.
pub(crate) fn status_at_dir(app_data: Option<&Path>) -> MeshStatus {
    let off = app_data.is_some_and(|d| member_off_at(&member_file_at(d)));
    let env = std::env::var(ENV_LISTEN).ok();
    let d = decide_with_links(
        env.as_deref(),
        TRANSPORT_SIGNED_OFF,
        MULTI_GROUP_DAEMON,
        off,
        crate::fleet::net::private_links::PrivateLinkPolicy::ALL,
        || machine_ips(app_data),
    );
    status_for(&d, TRANSPORT_SIGNED_OFF, MULTI_GROUP_DAEMON, off)
}

/// The decision for this app run (env + build constants + the member's switch).
pub(crate) fn current(app: &tauri::AppHandle) -> MeshDecision {
    use tauri::Manager;
    let env = std::env::var(ENV_LISTEN).ok();
    let app_data = app.path().app_data_dir().ok();
    decide_with_links(
        env.as_deref(),
        TRANSPORT_SIGNED_OFF,
        MULTI_GROUP_DAEMON,
        member_off(app),
        crate::fleet::net::private_links::PrivateLinkPolicy::ALL,
        || machine_ips(app_data.as_deref()),
    )
}

/// **cluster_mesh_status**: whether the cross-machine mesh is on, why, and whether the transport
/// sign-off is recorded.
#[tauri::command]
pub async fn cluster_mesh_status(app: tauri::AppHandle) -> Result<MeshStatus, String> {
    crate::blocking::off_main(move || {
        let off = member_off(&app);
        let d = current(&app);
        Ok(status_for(
            &d,
            TRANSPORT_SIGNED_OFF,
            MULTI_GROUP_DAEMON,
            off,
        ))
    })
    .await
}

/// **cluster_mesh_set_enabled**: the member's own switch. Refused until the transport is signed off
/// (before that, only the operator's setting turns the mesh on). Takes effect at the next daemon
/// start.
#[tauri::command]
pub async fn cluster_mesh_set_enabled(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<MeshStatus, String> {
    crate::blocking::off_main(move || {
        if !TRANSPORT_SIGNED_OFF {
            return Err(
                "The cross-machine mesh cannot be turned on here until its security review is \
                 signed off."
                    .into(),
            );
        }
        let path = member_file(&app)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.kind().to_string())?;
        }
        let json = serde_json::to_vec(&MemberMesh { off: !enabled }).map_err(|e| e.to_string())?;
        std::fs::write(&path, json)
            .map_err(|e| format!("saving the mesh setting: {}", e.kind()))?;
        let d = current(&app);
        Ok(status_for(
            &d,
            TRANSPORT_SIGNED_OFF,
            MULTI_GROUP_DAEMON,
            !enabled,
        ))
    })
    .await
}

/// V60 MESH-2: the CL-S4 sign-off record and its check. `validate` checks the shape; `verify`
/// (required before `TRANSPORT_SIGNED_OFF` may be true) checks each role's signature against the
/// registered role key and the committed packet copy against the signed digest. It is a build gate: only the tests read it
/// (the record is evidence for whoever flips [`TRANSPORT_SIGNED_OFF`], not something the app loads).
/// L0-WP09: the check itself is the shared sign-off verifier (`crate::signoff`). CL-S4 is the
/// record of the `TRANSPORT_SIGNED_OFF` row in `release/flags.json`, and its packet repo stays
/// `CitrateNetwork/citrate-cluster`, pinned in `signoff.rs`; these names keep the tests below
/// unchanged.
#[cfg(test)]
mod signoff {
    use crate::signoff as shared;

    /// Where the record lives, relative to `src-tauri/`.
    pub(super) const RECORD: &str = "../release/signoffs/CL-S4.json";
    /// The exact packet the signers reviewed, committed beside the record; its SHA-256 must equal
    /// the record's `packet.sha256` (a reviewer diffs it against citrate-cluster at `packet.rev`).
    pub(super) const PACKET: &str = "../release/signoffs/CL-S4_SIGNOFF_PACKET.md";
    /// Who may sign each role: `{ "owner": "<address>", "security-lead": "<address>" }`. Set by the
    /// owner; a role missing here means no record can verify.
    pub(super) const SIGNERS: &str = "../release/signoffs/signers.json";

    const ID: &str = "CL-S4";

    pub(super) fn signing_message(
        role: &str,
        github: &str,
        date: &str,
        packet: &serde_json::Value,
    ) -> String {
        shared::signing_message(ID, role, github, date, packet)
    }

    pub(super) fn verify(text: &str, packet: &[u8], registry: &str) -> Result<(), String> {
        shared::verify(&shared::spec(ID)?, text, packet, registry)
    }

    pub(super) fn validate(text: &str) -> Result<shared::Record, String> {
        shared::validate(&shared::spec(ID)?, text)
    }

    #[test]
    fn the_paths_are_the_shared_ones() {
        assert_eq!(RECORD, format!("../{}", shared::record_path(ID)));
        assert_eq!(PACKET, format!("../{}", shared::packet_path(ID)));
        assert_eq!(SIGNERS, format!("../{}", shared::SIGNERS));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// V60 MESH-2 (F-C3): `TRANSPORT_SIGNED_OFF` follows the CL-S4 sign-off record, not an edit.
    /// With the flag true, `release/signoffs/CL-S4.json` must exist and name the owner and the
    /// security lead against a pinned packet; without the record, flipping the flag fails the build.
    #[test]
    fn signed_flag_requires_signoff_record() {
        // Review P2 (#631): a well-formed record is not enough. With the flag true, the record must
        // VERIFY: each role's signature recovers to the address registered for that role, and the
        // packet copy committed beside the record hashes to the record's sha256.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let read = |rel: &str| std::fs::read(dir.join(rel));
        if TRANSPORT_SIGNED_OFF {
            let missing = |what: &str| panic!("TRANSPORT_SIGNED_OFF is true but {what} is missing");
            let record = read(signoff::RECORD).unwrap_or_else(|_| missing(signoff::RECORD));
            let packet = read(signoff::PACKET).unwrap_or_else(|_| missing(signoff::PACKET));
            let signers = read(signoff::SIGNERS).unwrap_or_else(|_| missing(signoff::SIGNERS));
            signoff::verify(
                &String::from_utf8_lossy(&record),
                &packet,
                &String::from_utf8_lossy(&signers),
            )
            .expect("the CL-S4 sign-off record verifies");
        } else if let Ok(record) = read(signoff::RECORD) {
            // A record may land before the flag flips; it must still be well formed.
            signoff::validate(&String::from_utf8_lossy(&record))
                .expect("the CL-S4 sign-off record is valid");
        }
    }

    /// Review follow-up (#631, BerryManifold): the sign-off files are code-owned, so a PR that
    /// changes the signer registry and the record together still needs a code-owner review (main
    /// requires code-owner reviews). Owner decision 2026-11-28 (#838): the owner is the maintainers
    /// team, since agent PRs come from the owner's own account and GitHub forbids self-approval.
    /// The second person is the record's own signature.
    #[test]
    fn the_signoff_files_are_code_owned_by_the_owner() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.github/CODEOWNERS");
        let text = std::fs::read_to_string(path).expect(".github/CODEOWNERS");
        // The LAST matching pattern wins in CODEOWNERS, so the rule must come after `*`.
        let rules: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        let star = rules.iter().rposition(|l| l.starts_with("* "));
        let signoffs = rules
            .iter()
            .rposition(|l| l.split_whitespace().next() == Some("/release/signoffs/"))
            .expect("a /release/signoffs/ rule");
        assert!(
            star.is_none_or(|s| s < signoffs),
            "the rule must come after `*`"
        );
        let owners: Vec<&str> = rules[signoffs].split_whitespace().skip(1).collect();
        assert_eq!(
            owners,
            vec!["@CitrateNetwork/maintainers"],
            "owned by the maintainers team"
        );
    }

    /// Review P2 (#631): signatures and the packet digest are checked, not just their format.
    #[test]
    fn a_signoff_record_verifies_only_with_registered_signers_and_the_signed_packet() {
        use sha2::{Digest, Sha256};
        let owner_key = "11".repeat(32);
        let sec_key = "22".repeat(32);
        let other_key = "33".repeat(32);
        let addr = |k: &str| crate::comms::address_from_secret_hex(k).expect("address");
        let packet = b"# CL-S4 packet\nclaims and evidence\n".to_vec();
        let sha = hex::encode(Sha256::digest(&packet));
        let base = |owner_sig_key: &str, sec_sig_key: &str, packet_sha: &str| {
            let pk = serde_json::json!({
                "repo": "CitrateNetwork/citrate-cluster",
                "path": ".agentile/planset/CL-S4_SIGNOFF_PACKET.md",
                "rev": "755cf217226094147e4e67909ab96ccbb5aeeb2a",
                "sha256": packet_sha,
            });
            let signer = |role: &str, gh: &str, date: &str, key: &str| {
                let msg = signoff::signing_message(role, gh, date, &pk);
                let sig = crate::device_link::sign_eip191(key, &msg).expect("sign");
                serde_json::json!({ "role": role, "github": gh, "date": date, "sig": sig })
            };
            serde_json::json!({
                "wp": "CL-S4",
                "packet": pk,
                "signers": [
                    signer("owner", "example-owner", "2026-11-20", owner_sig_key),
                    signer("security-lead", "example-security-lead", "2026-11-21", sec_sig_key),
                ],
            })
        };
        let registry =
            serde_json::json!({ "owner": addr(&owner_key), "security-lead": addr(&sec_key) })
                .to_string();
        let good = base(&owner_key, &sec_key, &sha).to_string();
        assert!(signoff::verify(&good, &packet, &registry).is_ok());

        // Signed by a key that is not the registered one for its role.
        let wrong = base(&other_key, &sec_key, &sha).to_string();
        assert!(
            signoff::verify(&wrong, &packet, &registry).is_err(),
            "unregistered owner key"
        );
        // The committed packet copy is not the one that was signed.
        assert!(
            signoff::verify(&good, b"another packet", &registry).is_err(),
            "packet changed"
        );
        // A field changed after signing.
        let tampered = good.replace("2026-11-21", "2026-11-22");
        assert!(
            signoff::verify(&tampered, &packet, &registry).is_err(),
            "date changed after signing"
        );
        // The registry must name two different signers, one per role.
        let one =
            serde_json::json!({ "owner": addr(&owner_key), "security-lead": addr(&owner_key) })
                .to_string();
        let same = base(&owner_key, &owner_key, &sha).to_string();
        assert!(
            signoff::verify(&same, &packet, &one).is_err(),
            "one key for both roles"
        );
        let partial = serde_json::json!({ "owner": addr(&owner_key) }).to_string();
        assert!(
            signoff::verify(&good, &packet, &partial).is_err(),
            "no security-lead registered"
        );
        assert!(signoff::verify(&good, &packet, "not json").is_err());
        // Review P3 (#631, Matr0xshka): a role listed twice is refused, in the registry (a JSON
        // object with a repeated key would otherwise keep only the last) and in the record.
        let dup_registry = format!(
            r#"{{"owner":"{}","security-lead":"{}","owner":"{}"}}"#,
            addr(&owner_key),
            addr(&sec_key),
            addr(&other_key)
        );
        assert!(
            signoff::verify(&good, &packet, &dup_registry).is_err(),
            "owner registered twice"
        );
        let extra_role = serde_json::json!({
            "owner": addr(&owner_key), "security-lead": addr(&sec_key), "auditor": addr(&other_key)
        })
        .to_string();
        assert!(
            signoff::verify(&good, &packet, &extra_role).is_err(),
            "unknown role in registry"
        );
        let mut two_owners: serde_json::Value = serde_json::from_str(&good).expect("json");
        let first = two_owners["signers"][0].clone();
        two_owners["signers"]
            .as_array_mut()
            .expect("array")
            .push(first);
        assert!(
            signoff::validate(&two_owners.to_string()).is_err(),
            "two owner entries in the record"
        );
    }

    #[test]
    fn a_signoff_record_needs_the_owner_and_the_security_lead_on_a_pinned_packet() {
        let good = serde_json::json!({
            "wp": "CL-S4",
            "packet": {
                "repo": "CitrateNetwork/citrate-cluster",
                "path": ".agentile/planset/CL-S4_SIGNOFF_PACKET.md",
                "rev": "755cf217226094147e4e67909ab96ccbb5aeeb2a",
                "sha256": "a".repeat(64),
            },
            "signers": [
                { "role": "owner", "github": "example-owner", "date": "2026-11-20", "sig": format!("0x{}", "ab".repeat(65)) },
                { "role": "security-lead", "github": "example-security-lead", "date": "2026-11-21", "sig": format!("0x{}", "cd".repeat(65)) },
            ],
        });
        assert!(signoff::validate(&good.to_string()).is_ok());

        let mutate = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut v = good.clone();
            f(&mut v);
            signoff::validate(&v.to_string())
        };
        assert!(mutate(&|v| v["wp"] = "CL-S3".into()).is_err(), "another WP");
        assert!(
            mutate(&|v| v["packet"]["repo"] = "someone/else".into()).is_err(),
            "another repo"
        );
        assert!(
            mutate(&|v| v["packet"]["rev"] = "main".into()).is_err(),
            "a branch, not a commit"
        );
        assert!(
            mutate(&|v| v["packet"]["sha256"] = "abc".into()).is_err(),
            "no packet digest"
        );
        assert!(
            mutate(&|v| v["signers"] = serde_json::json!([v["signers"][0].clone()])).is_err(),
            "the owner alone"
        );
        assert!(
            mutate(&|v| v["signers"][1]["github"] = "example-owner".into()).is_err(),
            "one person in both roles"
        );
        assert!(
            mutate(&|v| v["signers"][0]["date"] = "soon".into()).is_err(),
            "a date that is not a date"
        );
        assert!(signoff::validate("not json").is_err());
    }

    #[test]
    fn todays_build_changes_nothing_the_operator_env_or_off() {
        // The shipped constants (a tripwire: flipping either one is an owner + security decision
        // and must update this test on purpose). V60 MESH-1: the bundled daemon serves every group;
        // the transport sign-off is still open, so the mesh default is unchanged (off).
        assert_eq!(
            [TRANSPORT_SIGNED_OFF, MULTI_GROUP_DAEMON],
            [false, true],
            "the mesh default changed"
        );
        let off = decide(None, TRANSPORT_SIGNED_OFF, MULTI_GROUP_DAEMON, false);
        assert_eq!(off.source, MeshSource::Off);
        assert_eq!(off.listen, None);
        let op = decide(
            Some("/ip4/0.0.0.0/tcp/0"),
            TRANSPORT_SIGNED_OFF,
            MULTI_GROUP_DAEMON,
            false,
        );
        assert_eq!(op.source, MeshSource::Operator);
        assert_eq!(op.listen.as_deref(), Some("/ip4/0.0.0.0/tcp/0"));
        // A blank env value is not an operator setting.
        assert_eq!(
            decide(Some("  "), false, false, false).source,
            MeshSource::Off
        );
    }

    /// V60 MESH-1: `MULTI_GROUP_DAEMON` may be true only while the bundled `cluster-daemon` is a
    /// citrate-cluster rev recorded as serving every group. Bumping the pin in
    /// `release/components.json` without checking the new rev (and recording it) fails here.
    #[test]
    fn the_multi_group_flag_matches_the_bundled_daemon() {
        let components: serde_json::Value =
            serde_json::from_str(include_str!("../../release/components.json"))
                .expect("release/components.json parses");
        let rev = components["components"]
            .as_array()
            .and_then(|cs| cs.iter().find(|c| c["id"] == "cluster-daemon"))
            .and_then(|c| c["source"]["rev"].as_str())
            .expect("cluster-daemon is pinned");
        if MULTI_GROUP_DAEMON {
            assert!(
                MULTI_GROUP_DAEMON_REVS.contains(&rev),
                "bundled cluster-daemon {rev} is not recorded as multi-group"
            );
        }
        // Every recorded rev is a full 40-hex commit id.
        for r in MULTI_GROUP_DAEMON_REVS {
            assert!(
                r.len() == 40 && r.bytes().all(|b| b.is_ascii_hexdigit()),
                "{r}"
            );
        }
    }

    /// AR-L7-WP22 (E14.1, one rev on every OS): the bundled `cluster-daemon` is built from one
    /// citrate-cluster rev for macOS, Linux and Windows. A per-target `target_revs` override (0.5.9
    /// shipped b014f70a on Windows only, for the pipe-name fix #19) would let one OS run a daemon
    /// the multi-group check above never looked at.
    #[test]
    fn the_cluster_daemon_is_one_rev_on_every_os() {
        let components: serde_json::Value =
            serde_json::from_str(include_str!("../../release/components.json"))
                .expect("release/components.json parses");
        let daemon = components["components"]
            .as_array()
            .and_then(|cs| cs.iter().find(|c| c["id"] == "cluster-daemon"))
            .expect("cluster-daemon is pinned");
        let overrides = daemon["source"]["target_revs"]
            .as_object()
            .map(|m| m.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        assert!(
            overrides.is_empty(),
            "cluster-daemon has per-target rev overrides for {overrides:?}"
        );
    }

    #[test]
    fn default_on_needs_both_preconditions_and_respects_the_member() {
        assert_eq!(decide(None, true, false, false).source, MeshSource::Off);
        assert_eq!(decide(None, false, true, false).source, MeshSource::Off);
        let on = decide(None, true, true, false);
        assert_eq!(on.source, MeshSource::Default);
        assert_eq!(on.listen.as_deref(), Some(DEFAULT_LISTEN));
        assert_eq!(decide(None, true, true, true).source, MeshSource::Off);
        // The operator wins over the member's switch.
        assert_eq!(
            decide(Some("/ip4/127.0.0.1/tcp/1"), true, true, true).source,
            MeshSource::Operator
        );
    }

    fn ip(s: &str) -> std::net::IpAddr {
        s.parse().expect("ip")
    }

    #[test]
    fn default_listen_is_never_unspecified() {
        // L7-WP10: the wired default mesh listens on this machine's private addresses, never on
        // DEFAULT_LISTEN's 0.0.0.0, and asks the daemon to stay private.
        let d = decide_with_links(
            None,
            true,
            true,
            false,
            crate::fleet::net::private_links::PrivateLinkPolicy::ALL,
            || {
                vec![
                    ip("8.8.8.8"),
                    ip("10.0.0.5"),
                    ip("127.0.0.1"),
                    ip("100.101.102.103"),
                ]
            },
        );
        assert_eq!(d.source, MeshSource::Default);
        assert_eq!(
            d.listen.as_deref(),
            Some("/ip4/10.0.0.5/tcp/4211,/ip4/100.101.102.103/tcp/4211")
        );
        assert!(d.private_only && !d.forward_relays);
        let s = status_for(&d, true, true, false);
        assert!(s.on && s.private_only, "{s:?}");
        assert_eq!(s.listen_addrs.len(), 2);
        assert!(s.listen_addrs.iter().all(|a| !a.contains("0.0.0.0")));
        assert!(s.note.contains("private links"), "{}", s.note);
    }

    #[test]
    fn no_private_link_keeps_the_mesh_off_and_says_why() {
        let d = decide_with_links(
            None,
            true,
            true,
            false,
            crate::fleet::net::private_links::PrivateLinkPolicy::ALL,
            || vec![ip("8.8.8.8")],
        );
        assert_eq!(d.source, MeshSource::Off);
        assert_eq!(d.listen, None);
        let s = status_for(&d, true, true, false);
        assert!(!s.on);
        assert!(
            s.note
                .contains(crate::lanes::l7::mesh_private::NO_PRIVATE_LINK),
            "{}",
            s.note
        );
    }

    #[test]
    fn the_machine_is_only_probed_when_a_default_mesh_could_run() {
        use crate::fleet::net::private_links::PrivateLinkPolicy;
        let probed = std::cell::Cell::new(0);
        let probe = || {
            probed.set(probed.get() + 1);
            vec![ip("10.0.0.5")]
        };
        // Today's build (not signed off), the member's off switch and the operator's setting.
        let _ = decide_with_links(None, false, true, false, PrivateLinkPolicy::ALL, probe);
        let _ = decide_with_links(None, true, true, true, PrivateLinkPolicy::ALL, probe);
        let op = decide_with_links(
            Some("/ip4/0.0.0.0/tcp/4001"),
            true,
            true,
            false,
            PrivateLinkPolicy::ALL,
            probe,
        );
        assert_eq!(probed.get(), 0);
        // The operator's setting is exactly today's decision.
        assert_eq!(op, decide(Some("/ip4/0.0.0.0/tcp/4001"), true, true, false));
        assert!(!op.private_only && op.forward_relays);
        let _ = decide_with_links(None, true, true, false, PrivateLinkPolicy::ALL, probe);
        assert_eq!(probed.get(), 1);
    }

    #[test]
    fn todays_build_wires_the_same_answer_as_before() {
        // TRANSPORT_SIGNED_OFF is false: the wired decision is today's, for off and the operator.
        use crate::fleet::net::private_links::PrivateLinkPolicy;
        for env in [None, Some("/ip4/0.0.0.0/tcp/0")] {
            for off in [false, true] {
                let wired = decide_with_links(
                    env,
                    TRANSPORT_SIGNED_OFF,
                    MULTI_GROUP_DAEMON,
                    off,
                    PrivateLinkPolicy::ALL,
                    || panic!("not probed"),
                );
                assert_eq!(
                    wired,
                    decide(env, TRANSPORT_SIGNED_OFF, MULTI_GROUP_DAEMON, off)
                );
            }
        }
    }

    #[test]
    fn the_member_is_told_why_in_plain_words() {
        let off = decide(None, false, false, false);
        let s = status_for(&off, false, false, false);
        assert!(!s.on && !s.signed_off);
        assert!(s.note.contains("security review"), "{}", s.note);
        let s = status_for(&decide(None, true, false, false), true, false, false);
        assert!(s.note.contains("every group"), "{}", s.note);
        let s = status_for(&decide(None, true, true, true), true, true, true);
        assert!(s.note.contains("You turned"), "{}", s.note);
        let s = status_for(
            &decide(Some("/ip4/0.0.0.0/tcp/0"), false, false, false),
            false,
            false,
            false,
        );
        assert!(s.on && s.note.contains("operator"));
    }

    /// L7 `net_status`: the member's switch is read from the same file `cluster_mesh_set_enabled`
    /// writes, and the status equals what `cluster_mesh_status` builds from the same inputs.
    #[test]
    fn the_net_status_reads_the_member_switch_from_the_same_file() {
        let mut r = [0u8; 8];
        rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut r);
        let dir = std::env::temp_dir().join(format!("l7-mesh-status-{}", hex::encode(r)));
        let file = member_file_at(&dir);
        assert_eq!(file, dir.join("cluster").join("mesh.json"));
        std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
        assert!(!member_off_at(&file), "no file: not off");
        std::fs::write(&file, b"not json").expect("write");
        assert!(!member_off_at(&file), "unreadable: not off");
        std::fs::write(
            &file,
            serde_json::to_vec(&MemberMesh { off: true }).expect("json"),
        )
        .expect("write");
        assert!(member_off_at(&file));
        let env = std::env::var(ENV_LISTEN).ok();
        let want = |off: bool| {
            let d = decide(
                env.as_deref(),
                TRANSPORT_SIGNED_OFF,
                MULTI_GROUP_DAEMON,
                off,
            );
            status_for(&d, TRANSPORT_SIGNED_OFF, MULTI_GROUP_DAEMON, off)
        };
        assert_eq!(status_at_dir(Some(&dir)), want(true));
        assert_eq!(status_at_dir(None), want(false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
