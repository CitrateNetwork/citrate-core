//! L7 section 3.1 and 3.5: the `net_status` command and the `net://status-changed` event.
//!
//! One reading of this machine's network, in the frozen `NetStatus` shape (section 3.2, mirrored
//! in TS by `src/bridge/lanes/l7.ts` and pinned by `net/fixtures/net_status_v1.json`).
//!
//! Data sources (Rule 7), all read-only:
//! - Tailscale: `fleet_tailscale::detect_tailscale_via` (the LocalAPI first unless
//!   `net.tailscale.localapi=false`, then `tailscale status --json`); `tailscaleVia` says which.
//! - This machine's addresses: the primary LAN address (`fleet::primary_lan_ip`) and the tailnet
//!   IPv4s while Tailscale is `Running`, filtered by `private_links` exactly as a pairing link is,
//!   so `privateAddrs` is the set the pairing listener binds (L7-WP03).
//! - The mesh: `cluster_mesh::status_at_dir` (the same answer as `cluster_mesh_status`).
//!
//! What is not read yet, and how it is reported:
//! - The member's link choice (`net_choose_link`, L7-WP08) does not exist, so `link` is the best
//!   private link this machine has: its own tailnet when Tailscale is running with an address,
//!   else the local network, else `none`.
//! - Cloudflare WARP detection is L7-WP17. Until then `warp.present` is `false`, and a WARP
//!   address (inside 100.64.0.0/10) counts as a local-network address here.
//! - The PQ session layer (L7-WP12, L9) is not on any link, so the mesh is never reported as
//!   post-quantum: `classify` with `PqState::Missing`.
//!
//! The watcher started by L7's setup hook reads every [`WATCH_INTERVAL`] and emits
//! [`STATUS_EVENT`] with the new `NetStatus` whenever the reading differs from the last one
//! emitted (the first reading is emitted too). The pairing sheet listens for it: a changed
//! `privateAddrs` while a link is shown makes a new link (`fleet_pair_create`), which binds and
//! offers the new network (L7-WP03 risk note).

use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;

use super::link_security::{LinkKind, LinkSecurity};
use crate::cluster_mesh::MeshStatus;
use crate::fleet_tailscale::{TailscaleReport, TailscaleVia};

/// The event the watcher emits (L7 section 3.5, frozen).
pub(crate) const STATUS_EVENT: &str = "net://status-changed";

/// How often the watcher reads. Each reading may start `tailscale status --json` when the LocalAPI
/// does not answer, so this bounds those runs to one per interval.
pub(crate) const WATCH_INTERVAL: Duration = Duration::from_secs(20);

/// Cloudflare WARP on this machine (L7-WP17 fills it in; until then not detected).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WarpView {
    pub present: bool,
    pub ips: Vec<String>,
}

/// One reading of this machine's network (L7 section 3.2 `NetStatus`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NetStatus {
    pub link: LinkKind,
    pub tailscale: TailscaleReport,
    pub tailscale_via: TailscaleVia,
    pub warp: WarpView,
    /// The addresses pairing (and, from L7-WP10, the mesh) may listen on.
    pub private_addrs: Vec<String>,
    pub pairing_port: u16,
    pub mesh: MeshStatus,
    pub mesh_link_security: LinkSecurity,
    pub note: String,
}

/// The raw inputs of one reading. [`build`] is pure over them.
#[derive(Debug, Clone)]
pub(crate) struct NetReading {
    pub tailscale: TailscaleReport,
    pub via: TailscaleVia,
    pub lan: Option<IpAddr>,
    pub mesh: MeshStatus,
}

/// The status a reading gives.
pub(crate) fn build(r: NetReading) -> NetStatus {
    // RED seam: no link, no address, mesh reported as nothing.
    NetStatus {
        link: LinkKind::None,
        tailscale: r.tailscale,
        tailscale_via: r.via,
        warp: WarpView::default(),
        private_addrs: Vec::new(),
        pairing_port: 0,
        mesh: r.mesh,
        mesh_link_security: LinkSecurity::None,
        note: String::new(),
    }
}

/// Read this machine's network now. Blocking (the Tailscale read has a 4 s deadline): call off the
/// main thread.
pub(crate) fn read_now(app_data: Option<&Path>) -> NetStatus {
    let (tailscale, via) = crate::fleet_tailscale::detect_tailscale_via(app_data);
    build(NetReading {
        tailscale,
        via,
        lan: crate::fleet::primary_lan_ip(),
        mesh: crate::cluster_mesh::status_at_dir(app_data),
    })
}

/// One watcher step: emit `next` when it differs from the last emitted reading, and remember it.
/// Returns whether it emitted.
pub(crate) fn watch_step(
    _last: &mut Option<NetStatus>,
    _next: NetStatus,
    _emit: impl FnOnce(&NetStatus),
) -> bool {
    // RED seam: never emits.
    false
}

/// The watcher loop: read, emit on change, wait [`WATCH_INTERVAL`], until `stop` is set.
pub(crate) fn run_watch(
    _stop: &AtomicBool,
    _read: impl FnMut() -> NetStatus,
    _emit: impl FnMut(&NetStatus),
    _wait: impl FnMut(Duration),
) {
    // RED seam: reads nothing.
}

/// Set on quit so the watcher stops reading and emitting.
static WATCH_STOP: AtomicBool = AtomicBool::new(false);
/// Set once the watcher thread is started (the setup hook runs once per app run).
static WATCH_STARTED: AtomicBool = AtomicBool::new(false);

/// Start the watcher thread (L7 setup hook). A second call does nothing. A failed thread spawn is
/// logged and leaves `net_status` working without events; it never stops start-up.
pub(crate) fn start_watch<R: tauri::Runtime>(app: tauri::AppHandle<R>) {
    use tauri::{Emitter, Manager};
    if WATCH_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("l7-net-status".into())
        .spawn(move || {
            let dir = app.path().app_data_dir().ok();
            run_watch(
                &WATCH_STOP,
                || read_now(dir.as_deref()),
                |s| {
                    if let Err(e) = app.emit(STATUS_EVENT, s) {
                        eprintln!("[net] status event: {e}");
                    }
                },
                std::thread::sleep,
            );
        });
    if let Err(e) = spawned {
        eprintln!("[net] status watcher not started: {e}");
    }
}

/// Stop the watcher (L7 quit hook). Safe to call more than once.
pub(crate) fn stop_watch() {
    WATCH_STOP.store(true, Ordering::SeqCst);
}

/// **Command: net_status** (L7 section 3.1). This machine's network now; read-only.
/// Data source: Tailscale LocalAPI or `tailscale status --json` (read-only), the primary LAN
/// address, and `<app data>/cluster/mesh.json` with the mesh build flags (see the module notes).
#[tauri::command]
pub async fn net_status(app: tauri::AppHandle) -> Result<NetStatus, String> {
    use tauri::Manager;
    crate::blocking::off_main(move || {
        let dir = app.path().app_data_dir().ok();
        Ok(read_now(dir.as_deref()))
    })
    .await
}

#[cfg(test)]
mod tests {
    include!("status_tests.rs");
}
