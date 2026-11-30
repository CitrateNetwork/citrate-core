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
//! - The member's link choice (`net_choose_link`, L7-WP08, `net/link.json`): `link` is that choice
//!   when there is one, else the best private link this machine has (its own tailnet when
//!   Tailscale is running with an address, else WARP, else the local network, else `none`). Each
//!   kind is checked on its own: when the chosen one has no address here, the note says so; the
//!   mesh link security always follows the best link that is up.
//! - Cloudflare WARP (L7-WP17 part a, `net::warp`): an address in WARP's default device range that
//!   Tailscale does not claim is a WARP address; `warp.present` says whether one is among this
//!   machine's addresses. While Tailscale is installed but unread (`Unknown`, `Starting`: no self
//!   addresses), no WARP is claimed, since the address may be Tailscale's. A custom WARP range, or
//!   WARP off the primary route, is not seen yet.
//! - The PQ session layer (L7-WP12, L9) is not on any link, so the mesh is never reported as
//!   post-quantum: `classify` with `PqState::Missing`.
//!
//! The watcher started by L7's setup hook reads every [`WATCH_INTERVAL`] and emits
//! [`STATUS_EVENT`] whenever the reading differs from the last one emitted (the first reading is
//! emitted too). The event carries a [`StatusNotice`], the names of the fields that changed, and
//! no network data: Tauri delivers an event to every webview's listeners registered for any
//! target, pop-outs included (`capabilities/popout.json` allows `listen`), while the reading itself
//! (tailnet machine names, owner logins, addresses) stays behind `net_status`, which only the main
//! window may call. Section 3.5 froze the payload as `NetStatus`; L7 narrows it to the notice for
//! that reason. It is the seam L7-WP03 left: a pairing sheet that sees `privateAddrs` among the
//! changed fields while a link is shown makes a new link (`fleet_pair_create`), which binds and
//! offers the new network (the Add a machine sheet, through `bridge.net.onStatusChanged`).

use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;

use super::link_security::{classify, LinkKind, LinkSecurity, PqState};
use super::private_links::{private_listen_addrs, PrivateLinkPolicy};
use crate::cluster_mesh::MeshStatus;
use crate::fleet_tailscale::{TailscaleReport, TailscaleVia, TsState};

/// The event the watcher emits (L7 section 3.5, frozen).
pub(crate) const STATUS_EVENT: &str = "net://status-changed";

/// The window the event is addressed to. Addressing does not keep it from other webviews (a
/// listener registered for any target receives it), which is why [`StatusNotice`] carries no data.
pub(crate) const STATUS_EVENT_WINDOW: &str = "main";

/// Every `NetStatus` field, by its wire name, in wire order.
pub(crate) const FIELDS: [&str; 9] = [
    "link",
    "tailscale",
    "tailscaleVia",
    "warp",
    "privateAddrs",
    "pairingPort",
    "mesh",
    "meshLinkSecurity",
    "note",
];

/// What `net://status-changed` carries: the wire names of the `NetStatus` fields that changed,
/// in wire order. Never an address, a machine name or a login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct StatusNotice {
    pub changed: Vec<&'static str>,
}

/// How often the watcher reads. Each reading may start `tailscale status --json` when the LocalAPI
/// does not answer, so this bounds those runs to one per interval.
pub(crate) const WATCH_INTERVAL: Duration = Duration::from_secs(20);

/// Cloudflare WARP on this machine (L7-WP17): a WARP address by its range (part a) and, when WARP
/// is up or chosen, the WARP client's own answer (part c).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WarpView {
    pub present: bool,
    pub ips: Vec<String>,
    /// `warp-cli status` (`net::warp_cli`, read-only). Absent when it was not asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<super::warp_cli::WarpClient>,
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
    /// The member's link choice (`net/link.json`, L7-WP08), if any.
    pub choice: Option<LinkKind>,
}

/// The status a reading gives.
pub(crate) fn build(r: NetReading) -> NetStatus {
    let tailnet = crate::fleet_tailscale::tailnet_ipv4s(&r.tailscale);
    let addrs = private_listen_addrs(
        PrivateLinkPolicy::ALL,
        &crate::fleet::candidate_ips(r.lan, &tailnet),
    );
    let from_tailscale = |ip: &IpAddr| {
        tailnet
            .iter()
            .any(|t| t.parse::<IpAddr>().ok() == Some(*ip))
    };
    // Every address Tailscale reports as its own, in any state: WARP's range overlaps Tailscale's.
    let tailscale_ips: Vec<IpAddr> = r
        .tailscale
        .self_ips
        .iter()
        .filter_map(|s| s.parse().ok())
        .collect();
    // Tailscale installed but not read yet (no self addresses) may own an address in WARP's range
    // (it draws from all of 100.64.0.0/10), so WARP is not claimed then (review #1162).
    let tailscale_unread = tailscale_ips.is_empty()
        && matches!(r.tailscale.state, TsState::Unknown | TsState::Starting);
    let warp = if tailscale_unread {
        WarpView::default()
    } else {
        super::warp::warp_view(&addrs, &tailscale_ips)
    };
    // The link that is up on this machine now; `link` reports the member's choice when there is one.
    let active = if addrs.iter().any(from_tailscale) {
        LinkKind::TailnetOwn
    } else if warp.present {
        LinkKind::Warp
    } else if !addrs.is_empty() {
        // Every address here is on a private range (`private_listen_addrs`).
        LinkKind::Lan
    } else {
        LinkKind::None
    };
    let link = r.choice.unwrap_or(active);
    // The mesh runs over what is up, whatever was chosen.
    let mesh_link_security = if r.mesh.on {
        classify(active, &PqState::Missing)
    } else {
        LinkSecurity::None
    };
    // Whether each kind is up here, on its own (the chosen link need not be the best one).
    let lan_up = addrs
        .iter()
        .any(|ip| super::warp::link_kind_of(*ip, &tailscale_ips) == Some(LinkKind::Lan));
    let is_up = |k: LinkKind| match k {
        LinkKind::TailnetOwn => addrs.iter().any(from_tailscale),
        LinkKind::Warp => warp.present,
        LinkKind::Lan => lan_up,
        LinkKind::TailnetManaged | LinkKind::None => false,
    };
    let up_note = |k: LinkKind| match k {
        LinkKind::TailnetOwn => "This machine is on your tailnet (Tailscale), a private link to \
            your other machines on it."
            .to_string(),
        LinkKind::Warp => "This machine is on Cloudflare WARP. Your other machines in the same \
            Zero Trust organization can reach it when the organization allows device-to-device \
            traffic."
            .to_string(),
        LinkKind::Lan if active == LinkKind::Lan => "This machine has a local network address \
            only. Machines on other networks need a private link such as Tailscale."
            .to_string(),
        LinkKind::Lan => "This machine is on your local network, a private link to your other \
            machines on the same network."
            .to_string(),
        _ => "No private link is set up on this machine.".to_string(),
    };
    let note = match r.choice {
        Some(c) if !is_up(c) => {
            let chosen = match c {
                LinkKind::TailnetOwn => "your own Tailscale",
                LinkKind::Warp => "Cloudflare WARP",
                LinkKind::Lan => "the same local network",
                LinkKind::TailnetManaged => "the Citrate-managed network",
                LinkKind::None => "no link",
            };
            let why = match c {
                LinkKind::TailnetOwn => {
                    "Tailscale is not running or not signed in on this machine."
                }
                LinkKind::Warp => "No WARP address was found on this machine.",
                LinkKind::Lan => "No local network address was found on this machine.",
                _ => "It is not set up on this machine.",
            };
            format!("You chose {chosen}, but it is not up yet. {why}")
        }
        Some(c) => up_note(c),
        None => up_note(active),
    };
    NetStatus {
        link,
        tailscale: r.tailscale,
        tailscale_via: r.via,
        warp,
        private_addrs: addrs.iter().map(IpAddr::to_string).collect(),
        pairing_port: crate::fleet::PAIRING_PORT,
        mesh: r.mesh,
        mesh_link_security,
        note,
    }
}

/// Read this machine's network now. Blocking (the Tailscale read has a 4 s deadline): call off the
/// main thread.
pub(crate) fn read_now(app_data: Option<&Path>) -> NetStatus {
    let (tailscale, via) = crate::fleet_tailscale::detect_tailscale_via(app_data);
    let s = build(NetReading {
        tailscale,
        via,
        lan: crate::fleet::primary_lan_ip(),
        mesh: crate::cluster_mesh::status_at_dir(app_data),
        choice: app_data.and_then(super::link_choice::load_choice),
    });
    with_warp_client(s, super::warp_cli::detect)
}

/// L7-WP17 part c: add the WARP client's own answer, asked only when WARP is up on this machine
/// or is the member's choice. A machine that does not use WARP never runs `warp-cli` (the watcher
/// reads every [`WATCH_INTERVAL`]).
pub(crate) fn with_warp_client(
    mut s: NetStatus,
    ask: impl FnOnce() -> super::warp_cli::WarpClient,
) -> NetStatus {
    if s.warp.present || s.link == LinkKind::Warp {
        s.warp.client = Some(ask());
    }
    s
}

/// The fields of `next` that differ from `prev` (every field when there is no `prev`).
pub(crate) fn changed_fields(prev: Option<&NetStatus>, next: &NetStatus) -> Vec<&'static str> {
    let Some(p) = prev else {
        return FIELDS.to_vec();
    };
    let diffs = [
        p.link != next.link,
        p.tailscale != next.tailscale,
        p.tailscale_via != next.tailscale_via,
        p.warp != next.warp,
        p.private_addrs != next.private_addrs,
        p.pairing_port != next.pairing_port,
        p.mesh != next.mesh,
        p.mesh_link_security != next.mesh_link_security,
        p.note != next.note,
    ];
    FIELDS
        .iter()
        .zip(diffs)
        .filter_map(|(f, d)| d.then_some(*f))
        .collect()
}

/// [`read_now`] for the watcher: a reading that panics is logged and skipped (nothing is emitted
/// for it), so one bad reading never ends the watcher thread.
fn read_guarded(app_data: Option<&Path>) -> Option<NetStatus> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_now(app_data)))
        .map_err(|_| eprintln!("[net] status reading failed; skipped"))
        .ok()
}

/// One watcher step: when `next` differs from the last emitted reading, emit the notice naming
/// the changed fields and remember `next`. Returns whether it emitted.
pub(crate) fn watch_step(
    last: &mut Option<NetStatus>,
    next: NetStatus,
    emit: impl FnOnce(&StatusNotice),
) -> bool {
    let changed = changed_fields(last.as_ref(), &next);
    if changed.is_empty() {
        return false;
    }
    emit(&StatusNotice { changed });
    *last = Some(next);
    true
}

/// The watcher loop: read, emit on change, wait [`WATCH_INTERVAL`], until `stop` is set. A
/// reading of `None` (it failed) is skipped.
pub(crate) fn run_watch(
    stop: &AtomicBool,
    mut read: impl FnMut() -> Option<NetStatus>,
    mut emit: impl FnMut(&StatusNotice),
    mut wait: impl FnMut(Duration),
) {
    let mut last = None;
    while !stop.load(Ordering::SeqCst) {
        let next = read();
        if stop.load(Ordering::SeqCst) {
            return;
        }
        // A failed reading is skipped: nothing is emitted and the last reading stays.
        if let Some(next) = next {
            watch_step(&mut last, next, &mut emit);
        }
        wait(WATCH_INTERVAL);
    }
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
                || read_guarded(dir.as_deref()),
                |n| {
                    if let Err(e) = app.emit_to(STATUS_EVENT_WINDOW, STATUS_EVENT, n) {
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
/// Only the main window holds this command (`permissions/l7-commands.toml`).
#[tauri::command]
pub async fn net_status(app: tauri::AppHandle) -> Result<NetStatus, String> {
    use tauri::Manager;
    crate::blocking::off_main(move || {
        let dir = app.path().app_data_dir().ok();
        Ok(read_now(dir.as_deref()))
    })
    .await
}

/// **Command: net_choose_link** (L7 section 3.1, P(WP08)). Save the member's link choice and
/// return the status with it. `none` clears the choice; the Citrate-managed network is refused.
/// Data source: `<app data>/net/link.json` (written here), then the same reading as `net_status`.
#[tauri::command]
pub async fn net_choose_link(app: tauri::AppHandle, kind: LinkKind) -> Result<NetStatus, String> {
    use tauri::Manager;
    crate::blocking::off_main(move || {
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|_| "This machine has no app data folder.".to_string())?;
        super::link_choice::save_choice(&dir, kind)?;
        Ok(read_now(Some(&dir)))
    })
    .await
}

#[cfg(test)]
mod tests {
    include!("status_tests.rs");
}
