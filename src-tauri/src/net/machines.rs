//! L7-WP08 part c (AR-E9.1, E9.5; F-21): "Your machines": this machine and every paired one, with
//! whether it is linked under this member, where it is on the tailnet, and how the link to it is
//! protected (L7 section 3.1 `net_machines`, the `MachineView` of section 3.2).
//!
//! Data source (Rule 7): this machine's probe (`fleet::fleet_probe_sync`: fleet id, label, tier),
//! `fleet.json` (paired machines, their `deviceAddress` since L7-WP05a), `device-links.json` (active
//! links and revocations under this member), the Tailscale report (`detect_tailscale_via`) matched
//! by `net::fleet_sync::match_tailnet`, and the mesh switch (`cluster_mesh::status_at_dir`).
//! Read-only: nothing is written, dialed or signed.
//!
//! `linkSecurity` is `classical-e2e` only for a linked machine found on the tailnet while the mesh
//! is on (Noise over the member's tailnet); anything else is `none`. Nothing is reported as
//! post-quantum: the hybrid session on links is L7-WP12. `lastSeen` is not recorded yet (L7-WP05b)
//! and is always `null`.

use serde::Serialize;

use super::fleet_sync::match_tailnet;
use super::link_security::{classify, LinkKind, LinkSecurity, PqState};
use crate::device_link::DeviceLinkStore;
use crate::fleet::FleetDevice;
use crate::fleet_tailscale::TailscaleReport;

/// How a machine stands with this member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Standing {
    /// Its DeviceLink is active under this member.
    LinkedUnderYou,
    /// Paired, but no active link under this member.
    PairedNotLinked,
    /// Its device key was revoked by this member.
    Revoked,
}

/// One row of "Your machines" (the TS `MachineView`, src/bridge/lanes/l7.ts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MachineView {
    pub id: String,
    pub label: String,
    pub role: String,
    pub tier: Option<String>,
    pub this_machine: bool,
    pub device_address: Option<String>,
    pub linked: Standing,
    pub tailnet_host: Option<String>,
    pub tailnet_online: Option<bool>,
    pub last_seen: Option<u64>,
    pub link_security: LinkSecurity,
}

/// This machine, as its probe and keyring give it.
#[derive(Debug, Clone)]
pub(crate) struct ThisMachine {
    pub id: String,
    pub label: String,
    pub role: String,
    pub tier: Option<String>,
    /// This machine's device address, if it has a device key.
    pub device_address: Option<String>,
}

fn linked_state(store: &DeviceLinkStore, member: &str, device: Option<&str>) -> Standing {
    match device {
        Some(d) if store.is_revoked(member, d) => Standing::Revoked,
        Some(d) if store.active_link(member, d).is_some() => Standing::LinkedUnderYou,
        _ => Standing::PairedNotLinked,
    }
}

/// The rows, this machine first, then the paired machines in roster order.
pub(crate) fn build_machines(
    this: &ThisMachine,
    roster: &[FleetDevice],
    store: &DeviceLinkStore,
    member: &str,
    ts: &TailscaleReport,
    mesh_on: bool,
) -> Vec<MachineView> {
    let matches = match_tailnet(roster, store, member, ts);
    let this_linked = linked_state(store, member, this.device_address.as_deref());
    let mut out = vec![MachineView {
        id: this.id.clone(),
        label: this.label.clone(),
        role: this.role.clone(),
        tier: this.tier.clone(),
        this_machine: true,
        device_address: this
            .device_address
            .clone()
            .filter(|_| this_linked == Standing::LinkedUnderYou),
        linked: this_linked,
        tailnet_host: ts.self_host.clone(),
        tailnet_online: None,
        last_seen: None,
        link_security: LinkSecurity::None,
    }];
    for d in roster {
        let found = matches.linked.iter().find(|l| l.fleet_id == d.id);
        let linked = linked_state(store, member, d.device_address.as_deref());
        let link_security = match found {
            Some(_) if mesh_on && linked == Standing::LinkedUnderYou => {
                classify(LinkKind::TailnetOwn, &PqState::Missing)
            }
            _ => LinkSecurity::None,
        };
        out.push(MachineView {
            id: d.id.clone(),
            label: d.label.clone(),
            role: d.role.clone(),
            tier: d.tier.clone(),
            this_machine: false,
            device_address: d.device_address.clone(),
            linked,
            tailnet_host: found.map(|l| l.host.clone()),
            tailnet_online: found.map(|l| l.online),
            last_seen: None,
            link_security,
        });
    }
    out
}

/// **Command: net_machines** (L7 section 3.1). "Your machines" now. Read-only.
/// Data source: `fleet.json` (paired machines), `device-links.json` (links and revocations under
/// this member), the Tailscale report (LocalAPI or `tailscale status --json`, read-only) and this
/// run's mesh switch (`cluster_mesh::status_at_dir`).
#[tauri::command]
pub async fn net_machines(app: tauri::AppHandle) -> Result<Vec<MachineView>, String> {
    crate::blocking::off_main(move || machines_now(&app)).await
}

/// "Your machines" now (blocking: reads files and asks Tailscale; call off the main thread).
pub(crate) fn machines_now(app: &tauri::AppHandle) -> Result<Vec<MachineView>, String> {
    use tauri::Manager;
    let probe = crate::fleet::fleet_probe_sync(app.clone())?;
    let roster = crate::fleet::load_roster(&crate::fleet::roster_path(app)?)?;
    let store = DeviceLinkStore::load(&crate::device_link::store_path(app)?)?;
    let member = crate::comms::device_identity(app)?.address;
    let dir = app.path().app_data_dir().ok();
    let (ts, _) = crate::fleet_tailscale::detect_tailscale_via(dir.as_deref());
    let mesh_on = crate::cluster_mesh::status_at_dir(dir.as_deref()).on;
    let this = ThisMachine {
        id: probe.device.device_id,
        label: probe.device.label,
        role: probe.device.role,
        tier: probe.device.tier,
        device_address: crate::device_link::this_device_address(),
    };
    Ok(build_machines(
        &this,
        &roster.devices,
        &store,
        &member,
        &ts,
        mesh_on,
    ))
}

#[cfg(test)]
mod tests {
    include!("machines_tests.rs");
}
