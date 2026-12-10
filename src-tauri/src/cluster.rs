//! CX-S4 (lane s4) — group private P2P cluster (C-20), daemon-backed.
//!
//! ## S4/CL-S2 — spawn the `cluster-daemon` and route the cluster over its UDS socket
//! A Group's cluster is a private P2P mesh among its members. The mesh + the admission engine live in
//! the standalone **citrate-cluster** daemon (Noise + gossipsub + the `cluster-core` RBAC gate — too
//! heavy to link into this lean tree, exactly like the comms member-daemon). citrate-core runs it as
//! a LOCAL supervised sidecar and speaks a light loopback Unix-socket JSON IPC to it. The admission
//! logic that lived here in S4.1–S4.3 has MOVED to its canonical home, `cluster-core` (ADR-2026-08-28
//! cluster-daemon-extraction) — this module is now a thin client, mirroring `comms.rs`.
//!
//! The cluster never re-derives group membership: citrate-core feeds it the roster (from the comms
//! member-daemon via `comms::roster_of`) with `setRoster`, and the daemon reconciles the mesh +
//! enforces the RBAC boundary. ENV config (never argv — leaks to `ps`): `CITRATE_CLUSTER_SOCKET`,
//! `CITRATE_CLUSTER_BEARER_FILE` (0600 token file), `CITRATE_CLUSTER_SELF_ADDR` (this member's addr).
//!
//! ## Identity: a non-value device key, never the wallet
//! The mesh admits by **address ∈ roster**, and the roster (from the comms member-daemon) keys on the
//! device-sealed **comms** address (Option A, comms.rs), not the custody wallet address (CL-2's
//! `wallet = Noise id` is superseded). On the in-process transport, and on libp2p without an active
//! DeviceLink, this node meshes as its comms identity (self_addr = the comms address, Noise seed =
//! the comms key). HUP-S8.1: with the cross-machine transport on and an active DeviceLink, it meshes
//! as this machine's own device key, which the daemon admits through the link
//! (`device_link::mesh_identity`; ADR-2026-10-01-device-keys-and-devicelink). Either way the key is a
//! non-value device key (Rule 3). See `docs/adr/ADR-2026-08-30-cluster-identity-and-transport.md`.
//!
//! ## Transport — in-process by default, libp2p behind a soak-gated env flip (CL-S3)
//! In-process transport by default (single node — real admission, no cross-machine fan-out). When
//! citrate-core's own env carries `CITRATE_CLUSTER_LISTEN` (a listen multiaddr), we ALSO write the comms
//! seed to a 0600 file and forward `CITRATE_CLUSTER_SEED_FILE` + optional `CITRATE_CLUSTER_BOOTSTRAP`, so
//! the daemon runs the real cross-machine libp2p mesh. This is OFF by default and stays operator-only
//! until the two-machine soak + the Rule-8 transport sign-off (citrate-cluster Rule 8) — it must not be
//! flipped on for real partner traffic pre-audit. HUP-S8.4: the bundled cluster-daemon (citrate-cluster
//! main, pinned in `release/components.json`) serves every group from one process (one swarm per
//! group, each on its own port derived from the listen address) unless the operator pins it with
//! `CITRATE_CLUSTER_GROUP`. Machines find each other through group seeds (`cluster_group_seed` /
//! `cluster_add_seed`, link or QR text) and, only when the operator sets `CITRATE_CLUSTER_MDNS=1`, mDNS
//! on the local network. Neither admits anyone: the daemon's roster + DeviceLink check still decides.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

// Issue #46 — cross-platform local IPC. On Unix, `Stream` supplies the required timeout
// methods. `TryClone` provides the writer half on every supported platform.
#[cfg(unix)]
use interprocess::local_socket::traits::Stream as _;
use interprocess::TryClone as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::supervisor::{
    BackoffPolicy, HealthCheck, SidecarSpec, Supervisor, SupervisorConfig, SupervisorState,
};

/// Env override for the bundled `cluster-daemon` binary path (dev/tests).
pub const CLUSTER_DAEMON_BIN_ENV: &str = "CITRATE_CLUSTER_BIN";

// The daemon's env knobs (cluster-daemon/src/main.rs).
const ENV_SOCKET: &str = "CITRATE_CLUSTER_SOCKET";
const ENV_BEARER_FILE: &str = "CITRATE_CLUSTER_BEARER_FILE";
const ENV_SELF_ADDR: &str = "CITRATE_CLUSTER_SELF_ADDR";
// libp2p transport knobs — only set when the operator opts in (CL-S3, soak-gated).
const ENV_LISTEN: &str = "CITRATE_CLUSTER_LISTEN"; // listen multiaddr; its presence SELECTS libp2p
const ENV_SEED_FILE: &str = "CITRATE_CLUSTER_SEED_FILE"; // 0600 file: the mesh secp256k1 seed (Noise id)
const ENV_BOOTSTRAP: &str = "CITRATE_CLUSTER_BOOTSTRAP"; // optional comma-sep peer multiaddrs to dial
/// HUP-S8.4: LAN discovery for every group (`1`), forwarded only when the operator sets it here.
const ENV_MDNS: &str = "CITRATE_CLUSTER_MDNS";
/// L7-WP10: `1` asks the daemon to listen and dial on private-link addresses only and refuse relays
/// (citrate-cluster #28, #30). Sent for the default mesh only; an operator sets it themselves.
const ENV_PRIVATE_ONLY: &str = "CITRATE_CLUSTER_PRIVATE_ONLY";
/// cluster-daemon's pq-inner mode (citrate-cluster `pq_inner::PQ_INNER_ENV`, 88056aae: direct and
/// relayed links). LEAD DECISION 2026-12-07: 0.6.0 sets it to `required` on every mesh start; the
/// daemon then refuses a peer that cannot run the PQ inner layer instead of falling back to Noise
/// alone. 0.6.0 is a forced update onto a rerolled network, so no 0.5.x daemon is a peer.
const ENV_PQ_INNER: &str = "CITRATE_CLUSTER_PQ_INNER";
const PQ_INNER_REQUIRED: &str = "required";

const TOKEN_LEN: usize = 32;
const HEALTH_INTERVAL: Duration = Duration::from_secs(5);
const CLUSTER_HEALTHY_AFTER: Duration = Duration::from_secs(30);
const CLUSTER_START_GRACE: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------
// Errors — coarse, secret-free.
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub enum ClusterError {
    /// No member identity yet (no wallet address to be this node's cluster id).
    NotConfigured,
    /// The bundled `cluster-daemon` binary could not be located (packaging gap).
    BinaryNotFound(String),
    /// The supervisor refused to start the sidecar.
    Spawn(String),
    /// The sidecar is already running (idempotent-start guard).
    AlreadyRunning,
    /// A loopback IPC failure (socket, bearer, framing) — no secret carried.
    Ipc(String),
}

impl std::fmt::Display for ClusterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClusterError::NotConfigured => write!(f, "cluster identity not available (no wallet)"),
            ClusterError::BinaryNotFound(m) => write!(f, "cluster-daemon binary not bundled: {m}"),
            ClusterError::Spawn(m) => write!(f, "cluster-daemon spawn error: {m}"),
            ClusterError::AlreadyRunning => write!(f, "cluster-daemon already running"),
            ClusterError::Ipc(m) => write!(f, "cluster ipc error: {m}"),
        }
    }
}
impl std::error::Error for ClusterError {}

type Result<T> = std::result::Result<T, ClusterError>;

// ---------------------------------------------------------------------------
// The manager — supervises the cluster-daemon sidecar + holds the IPC bearer.
// ---------------------------------------------------------------------------

/// Supervises the `cluster-daemon` sidecar (resolve binary → spawn ENV-configured → UDS-socket
/// liveness → bounded-backoff restart) and holds the session bearer for the IPC.
pub struct ClusterDaemonManager {
    bin: PathBuf,
    socket_path: PathBuf,
    bearer_path: PathBuf,
    data_dir: PathBuf,
    /// This node's mesh address (hex): the comms address, or the device address when it meshes as a
    /// linked device (HUP-S8.1). Empty until known.
    self_addr: String,
    crash_record_path: PathBuf,
    health_interval: Duration,
    /// Real cross-machine libp2p transport config, when the operator has opted in (CL-S3). `None` →
    /// the single-node in-process transport (the default). Its `seed_hex` is the mesh identity's
    /// secp256k1 key (the comms key, or this machine's device key when linked).
    libp2p: Option<Libp2pOpts>,
    #[cfg(test)]
    spawn_args_override: Option<Vec<String>>,
    token: Mutex<Option<Zeroizing<String>>>,
    sup: Mutex<Option<Supervisor>>,
}

/// Opt-in libp2p transport config for the cluster daemon (CL-S3). Present only when the operator set
/// `CITRATE_CLUSTER_LISTEN` — otherwise the daemon stays on the in-process transport.
#[derive(Clone)]
pub struct Libp2pOpts {
    /// Listen multiaddr, e.g. `/ip4/0.0.0.0/tcp/0`. Its presence is what selects libp2p in the daemon.
    pub listen: String,
    /// Optional comma-separated peer multiaddrs to dial on startup.
    pub bootstrap: Option<String>,
    /// The comms secp256k1 seed hex — the Noise/peer identity binds to this key (never the wallet).
    /// Written to a 0600 file at start; the daemon reads the PATH, so the secret never crosses env/argv.
    pub seed_hex: Zeroizing<String>,
    /// HUP-S8.4: LAN discovery (mDNS) in the daemon. Off unless the operator sets
    /// `CITRATE_CLUSTER_MDNS=1` for this app; mDNS tells the local network this device's PeerId.
    /// PENDING OWNER SIGN-OFF for any default.
    pub mdns: bool,
    /// L7-WP10: send `CITRATE_CLUSTER_PRIVATE_ONLY=1` (the default mesh, never the operator's).
    pub private_only: bool,
    /// L7-WP10: let the daemon inherit the operator's `CITRATE_CLUSTER_RELAYS`. False when
    /// private-only, so a relay set for this app never reaches a private-only daemon.
    pub forward_relays: bool,
}

impl ClusterDaemonManager {
    /// This service's supervisor slot, for the services registry's read-only snapshot (K1a-2).
    pub(crate) fn supervisor_slot(&self) -> &Mutex<Option<Supervisor>> {
        &self.sup
    }

    pub fn new(
        bin: PathBuf,
        socket_path: PathBuf,
        bearer_path: PathBuf,
        data_dir: PathBuf,
        self_addr: impl Into<String>,
        crash_record_path: PathBuf,
    ) -> Self {
        ClusterDaemonManager {
            bin,
            socket_path,
            bearer_path,
            data_dir,
            self_addr: self_addr.into(),
            crash_record_path,
            health_interval: HEALTH_INTERVAL,
            libp2p: None,
            #[cfg(test)]
            spawn_args_override: None,
            token: Mutex::new(None),
            sup: Mutex::new(None),
        }
    }

    /// Opt into the real cross-machine libp2p transport (CL-S3). Off unless called — the default is the
    /// single-node in-process transport. Soak-gated: only the operator (env-driven) turns this on.
    pub fn with_libp2p(mut self, opts: Libp2pOpts) -> Self {
        self.libp2p = Some(opts);
        self
    }

    /// The 0600 file the mesh seed is written to at start (libp2p only). The daemon reads the PATH, so
    /// the secret never crosses env/argv; derived from `data_dir` (the seed itself lives in the keyring).
    fn seed_path(&self) -> PathBuf {
        self.data_dir.join("cluster.seed")
    }

    #[cfg(test)]
    pub fn with_health_interval(mut self, interval: Duration) -> Self {
        self.health_interval = interval;
        self
    }
    #[cfg(test)]
    pub fn with_spawn_args(mut self, args: Vec<String>) -> Self {
        self.spawn_args_override = Some(args);
        self
    }

    /// Whether the daemon can start — this node has a member identity (a wallet address).
    pub fn is_configured(&self) -> bool {
        !self.self_addr.is_empty()
    }

    #[cfg(test)]
    fn effective_spawn_args(&self) -> Vec<String> {
        self.spawn_args_override.clone().unwrap_or_default()
    }
    #[cfg(not(test))]
    fn effective_spawn_args(&self) -> Vec<String> {
        Vec::new()
    }

    /// Build the [`SidecarSpec`]: ENV carries the socket + bearer-file PATH + this node's address
    /// (never a token in argv). Liveness = the UDS socket accepts a connection (no HTTP).
    fn build_spec(&self) -> SidecarSpec {
        let mut spec = SidecarSpec::new(
            "cluster-daemon",
            self.bin.clone(),
            self.effective_spawn_args(),
        );
        spec.env = vec![
            (
                ENV_SOCKET.to_string(),
                self.socket_path.to_string_lossy().to_string(),
            ),
            (
                ENV_BEARER_FILE.to_string(),
                self.bearer_path.to_string_lossy().to_string(),
            ),
            (ENV_SELF_ADDR.to_string(), self.self_addr.clone()),
        ];
        // libp2p (opt-in): the LISTEN addr selects the real transport; the seed crosses as a 0600 file
        // PATH (written in `start`), never inline; bootstrap is optional. Absent → in-process default.
        if let Some(opts) = &self.libp2p {
            spec.env.push((ENV_LISTEN.to_string(), opts.listen.clone()));
            spec.env
                .push((ENV_PQ_INNER.to_string(), PQ_INNER_REQUIRED.to_string()));
            spec.env.push((
                ENV_SEED_FILE.to_string(),
                self.seed_path().to_string_lossy().to_string(),
            ));
            if let Some(b) = &opts.bootstrap {
                spec.env.push((ENV_BOOTSTRAP.to_string(), b.clone()));
            }
            if opts.mdns {
                spec.env.push((ENV_MDNS.to_string(), "1".to_string()));
            }
            // L7-WP10: the default mesh asks the daemon to listen and dial on private-link
            // addresses only (citrate-cluster #28, #30), and the daemon never inherits a relay list.
            if opts.private_only {
                spec.env
                    .push((ENV_PRIVATE_ONLY.to_string(), "1".to_string()));
            }
            if !opts.forward_relays {
                spec.env_remove.push(ENV_RELAYS.to_string());
            }
        }
        let sock = self.socket_path.clone();
        spec.health_check = Some(HealthCheck {
            interval: self.health_interval,
            grace: CLUSTER_START_GRACE,
            probe: std::sync::Arc::new(move || {
                crate::ipc_name::connect(&sock.to_string_lossy()).is_ok()
            }),
        });
        spec
    }

    #[cfg(test)]
    pub fn spec_env_for_test(&self) -> Vec<(String, String)> {
        self.build_spec().env
    }

    /// The parent variables the daemon does not inherit (tests).
    #[cfg(test)]
    pub fn spec_env_remove_for_test(&self) -> Vec<String> {
        self.build_spec().env_remove
    }

    /// Start the sidecar IFF the identity is present AND the binary exists. Mints a fresh session
    /// bearer, persists it 0600 (the daemon adopts it), spawns under the supervisor. Fails CLOSED.
    pub fn start(&self) -> Result<()> {
        let mut guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return Err(ClusterError::AlreadyRunning);
        }
        if !self.is_configured() {
            return Err(ClusterError::NotConfigured);
        }
        if !self.bin.exists() {
            return Err(ClusterError::BinaryNotFound(self.bin.display().to_string()));
        }
        std::fs::create_dir_all(&self.data_dir).ok();
        let token = mint_bearer();
        persist_secret_0600(&self.bearer_path, &token)?;
        // libp2p only: write the mesh seed to its 0600 file — the daemon reads the PATH, so the
        // secret never crosses env/argv. In-process mode needs no seed and writes nothing.
        if let Some(opts) = &self.libp2p {
            persist_secret_0600(&self.seed_path(), &opts.seed_hex)?;
        }
        let spec = self.build_spec();
        let mut config = SupervisorConfig::new(spec, self.crash_record_path.clone());
        // CORE-D3: after the retry budget is spent, one more try per slow-retry period.
        config.slow_retry = crate::services::slow_retry_every();
        // CORE-D5: keep its output on disk too (rotating files under the app log dir).
        crate::sidecar_logs::attach(&mut config, crate::sidecar_logs::LogPolicy::Full);
        config.backoff = BackoffPolicy::new();
        config.healthy_after = CLUSTER_HEALTHY_AFTER;
        let sup = Supervisor::start(config).map_err(|e| ClusterError::Spawn(e.to_string()))?;
        *guard = Some(sup);
        *self.token.lock().unwrap_or_else(|e| e.into_inner()) = Some(token);
        Ok(())
    }

    #[allow(dead_code)] // graceful teardown; used by tests + a future shutdown hook
    pub fn stop(&self) {
        let sup = {
            let mut guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some(sup) = sup {
            sup.stop();
            drop(sup);
        }
        let _ = std::fs::remove_file(&self.bearer_path);
        // Don't leave the mesh seed on disk after teardown (libp2p only; a no-op otherwise).
        let _ = std::fs::remove_file(self.seed_path());
        *self.token.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn is_running(&self) -> bool {
        let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
        matches!(
            guard.as_ref().map(|s| s.status().state),
            Some(SupervisorState::Running)
        )
    }

    fn bearer(&self) -> Option<Zeroizing<String>> {
        self.token.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Send one request to the daemon over its UDS socket and return the response.
    fn ipc(&self, req: &Request) -> Result<Response> {
        let bearer = self.bearer().ok_or(ClusterError::NotConfigured)?;
        cluster_ipc(&self.socket_path, &bearer, req)
    }
}

// ---- bearer token (mirrors comms.rs / hermes.rs) ----

fn mint_bearer() -> Zeroizing<String> {
    use rand::rngs::OsRng;
    use rand::RngCore;
    let mut bytes = Zeroizing::new([0u8; TOKEN_LEN]);
    OsRng.fill_bytes(bytes.as_mut());
    Zeroizing::new(hex::encode(&bytes[..]))
}

// CORE-B-001: routed through the shared [`citrate_core_kit::fsutil`] writer, which
// creates the file `0600` in the `open(2)` call itself — the seed/bearer is never
// world-readable in the window a `fs::write`-then-`chmod` left open.
fn persist_secret_0600(path: &Path, secret: &str) -> Result<()> {
    citrate_core_kit::fsutil::write_secret_file(path, secret.as_bytes())
        .map_err(|e| ClusterError::Ipc(e.kind().to_string()))
}

/// Resolve the bundled `cluster-daemon` binary (env override → resource dir).
pub fn resolve_cluster_daemon_bin<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> std::result::Result<PathBuf, String> {
    if let Ok(p) = std::env::var(CLUSTER_DAEMON_BIN_ENV) {
        let path = PathBuf::from(p);
        if path.exists() {
            return Ok(path);
        }
        return Err(format!(
            "{CLUSTER_DAEMON_BIN_ENV} set but not found: {}",
            path.display()
        ));
    }
    // externalBin lives next to the main executable (Contents/MacOS/<name>), not the resource dir.
    crate::supervisor::resolve_external_bin(app, "cluster-daemon")
}

// ---------------------------------------------------------------------------
// The UDS JSON client — mirrors cluster-daemon::ipc.
// ---------------------------------------------------------------------------

/// A request to the daemon. `op`-tagged; mirrors cluster-daemon::ipc::Request.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Request {
    SetRoster {
        group: String,
        roster: Vec<(String, String)>,
        /// HUP-S8.1: the signed DeviceLinks this machine knows (the daemon verifies them and adds
        /// each allowed member's devices to the mesh). Omitted when empty, so an older daemon sees
        /// the exact request it always did.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        devices: Vec<crate::device_link::DeviceLinkWire>,
        /// HUP-S8.1: member-signed device revocations (sticky in the daemon).
        #[serde(skip_serializing_if = "Vec::is_empty")]
        revocations: Vec<crate::device_link::RevocationWire>,
    },
    /// HUP-S8.1: members with their linked devices.
    Devices {
        group: String,
    },
    Join {
        group: String,
    },
    Leave {
        group: String,
    },
    Status {
        group: String,
    },
    Peers {
        group: String,
    },
    ShareFile {
        group: String,
        cid: String,
    },
    /// HUP-S8.4: this node's group seed (link/QR text naming where to dial it for this group).
    Seed {
        group: String,
    },
    /// HUP-S8.4: dial the peers in a seed another member shared (locations only; admission is still
    /// the daemon's roster + DeviceLink check at identify).
    AddSeed {
        group: String,
        seed: String,
    },
    /// L7-WP07 part d: dial these addresses for `group` (the member's linked machines matched on
    /// the tailnet, `net::fleet_sync::autofill_addrs`); each ends in `/p2p/<peer id>`. Locations
    /// only: admission is still the daemon's roster + DeviceLink check at identify.
    AddPeers {
        group: String,
        addrs: Vec<String>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PeerView {
    address: String,
    online: bool,
    /// HUP-S8.1: the member a device peer acts for (absent for a member's own identity).
    #[serde(default)]
    member: Option<String>,
    /// V60 MESH-4: how an online peer is reached, `direct` or `relayed` (citrate-cluster
    /// S0-NAT-SPIKE daemons). Absent from an older daemon.
    #[serde(default)]
    link: Option<String>,
    /// L7-WP12d: `"hybrid"` once the pq-inner handshake completed on this peer's connection,
    /// `"classical"` otherwise (L9 frozen daemon IPC, wire key `linkPq`). Absent from a daemon
    /// without the PQ inner layer.
    #[serde(default)]
    link_pq: Option<String>,
}

/// HUP-S8.1: one device under a member (mirrors cluster-daemon `DeviceViewWire`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterDeviceDto {
    device: String,
    index: u32,
    label: String,
    issued_at: u64,
    online: bool,
}

/// HUP-S8.1: a member and its devices (mirrors cluster-daemon `MemberDevicesWire`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterMemberDevicesDto {
    member: String,
    role: String,
    online: bool,
    devices: Vec<ClusterDeviceDto>,
}

/// A response from the daemon. `type`-tagged; mirrors cluster-daemon::ipc::Response.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Response {
    Ok,
    Reconciled {
        #[allow(dead_code)]
        evicted: Vec<String>,
        /// HUP-S8.1: links the daemon refused, one secret-free reason each.
        #[serde(default)]
        rejected: Vec<String>,
    },
    /// HUP-S8.1: answer to [`Request::Devices`].
    Devices {
        members: Vec<ClusterMemberDevicesDto>,
    },
    Status {
        online: usize,
        total: usize,
        /// The group's co-pinned file set. `default` so this stays compatible with a daemon that
        /// predates the co-pin field (CL-S2 daemon side).
        #[serde(default, rename = "sharedFiles")]
        shared_files: Vec<String>,
    },
    Peers {
        peers: Vec<PeerView>,
    },
    /// HUP-S8.4: answer to [`Request::Seed`].
    Seed {
        seed: String,
        addrs: Vec<String>,
    },
    /// HUP-S8.4: answer to [`Request::AddSeed`].
    Seeded {
        dialing: usize,
    },
    Error {
        message: String,
    },
}

/// Unix read/write deadline on the cluster-daemon socket. The current Windows named-pipe transport
/// does not support this socket option; its cancellation/liveness design is tracked separately.
#[cfg(unix)]
const CLUSTER_IPC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Connect to the daemon's UDS, authenticate with the bearer, send one request, read one response.
fn cluster_ipc(socket_path: &Path, bearer: &str, req: &Request) -> Result<Response> {
    let stream = crate::ipc_name::connect(&socket_path.to_string_lossy())
        .map_err(|e| ClusterError::Ipc(format!("connect {}: {e}", socket_path.display())))?;
    #[cfg(unix)]
    {
        stream
            .set_recv_timeout(Some(CLUSTER_IPC_TIMEOUT))
            .map_err(|e| ClusterError::Ipc(e.to_string()))?;
        stream
            .set_send_timeout(Some(CLUSTER_IPC_TIMEOUT))
            .map_err(|e| ClusterError::Ipc(e.to_string()))?;
    }
    let mut w = stream
        .try_clone()
        .map_err(|e| ClusterError::Ipc(e.to_string()))?;
    #[cfg(unix)]
    {
        let _ = w.set_send_timeout(Some(CLUSTER_IPC_TIMEOUT));
        let _ = w.set_recv_timeout(Some(CLUSTER_IPC_TIMEOUT));
    }
    let mut r = BufReader::new(stream);

    // Auth handshake: {"token":"..."} → {"type":"ready"}.
    writeln!(w, "{{\"token\":\"{bearer}\"}}").map_err(|e| ClusterError::Ipc(e.to_string()))?;
    let mut line = String::new();
    r.read_line(&mut line)
        .map_err(|e| ClusterError::Ipc(e.to_string()))?;
    if !line.contains("ready") {
        return Err(ClusterError::Ipc(format!("auth rejected: {}", line.trim())));
    }

    // One request line → one response line.
    let body = serde_json::to_string(req).map_err(|e| ClusterError::Ipc(e.to_string()))?;
    writeln!(w, "{body}").map_err(|e| ClusterError::Ipc(e.to_string()))?;
    line.clear();
    r.read_line(&mut line)
        .map_err(|e| ClusterError::Ipc(e.to_string()))?;
    serde_json::from_str::<Response>(line.trim())
        .map_err(|e| ClusterError::Ipc(format!("decode: {e}: {}", line.trim())))
}

// ---------------------------------------------------------------------------
// The bridge DTOs — serialize to the frozen ClusterStatus / ClusterPeer shapes.
// ---------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterStatusDto {
    group_id: String,
    online: usize,
    total: usize,
    shared_files: Vec<String>,
}

#[derive(Serialize)]
pub struct ClusterPeerDto {
    address: String,
    online: bool,
    /// HUP-S8.1: set when this peer is a linked device; the member it acts for.
    #[serde(skip_serializing_if = "Option::is_none")]
    member: Option<String>,
    /// V60 MESH-4: `direct` or `relayed` for an online peer when the daemon reports it; absent
    /// otherwise (the Cluster screen then says only "online").
    #[serde(skip_serializing_if = "Option::is_none")]
    link: Option<&'static str>,
    /// L7-WP12d: this peer's own link protection from the daemon's `linkPq`; absent when the peer is
    /// offline or the daemon does not report it (`net::link_security::classify_peer`).
    #[serde(rename = "linkSecurity", skip_serializing_if = "Option::is_none")]
    link_security: Option<crate::fleet::net::link_security::LinkSecurity>,
}

impl From<PeerView> for ClusterPeerDto {
    fn from(p: PeerView) -> Self {
        // Only the two kinds the daemon defines are passed on, and only for an online peer.
        let link = match (p.online, p.link.as_deref()) {
            (true, Some("direct")) => Some("direct"),
            (true, Some("relayed")) => Some("relayed"),
            _ => None,
        };
        let link_security =
            crate::fleet::net::link_security::classify_peer(p.online, p.link_pq.as_deref());
        ClusterPeerDto {
            address: p.address,
            online: p.online,
            member: p.member,
            link,
            link_security,
        }
    }
}

// ---------------------------------------------------------------------------
// The lazy-start singleton + roster feed from comms.
// ---------------------------------------------------------------------------

/// A process-wide value that is built once, shared, and can be replaced.
///
/// First-time init runs under the slot's lock, so `mgr.start()` (mint bearer → write the bearer file →
/// spawn the daemon) happens for EXACTLY ONE manager. Without that, two concurrent first calls (e.g.
/// the cluster tab opening + a roster/file load) each build + start their own manager, spawning two
/// daemons and overwriting `cluster.bearer`, and the committed manager's bearer no longer matches the
/// surviving daemon's file → "unauthorized". Mirrors the comms.rs fix.
///
/// HUP-S8.1 follow-on: unlike the `OnceLock` it replaces, the slot can be emptied
/// ([`take_if`](Self::take_if)), so a new mesh identity (this machine just linked, or was removed)
/// takes effect on the next cluster call instead of after an app restart.
/// [`Slot::try_get`] found the slot held by a start or a reload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SlotHeld;

pub(crate) struct Slot<T> {
    inner: Mutex<Option<Arc<T>>>,
}

impl<T> Slot<T> {
    pub(crate) const fn new() -> Self {
        Slot {
            inner: Mutex::new(None),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Arc<T>>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The current value, if any.
    pub(crate) fn get(&self) -> Option<Arc<T>> {
        self.lock().clone()
    }

    /// The current value without waiting: `Err(SlotHeld)` while the slot is held (a start or a
    /// reload is running under its lock), so a read-only caller never blocks behind it.
    pub(crate) fn try_get(&self) -> std::result::Result<Option<Arc<T>>, SlotHeld> {
        match self.inner.try_lock() {
            Ok(g) => Ok(g.clone()),
            Err(std::sync::TryLockError::Poisoned(p)) => Ok(p.into_inner().clone()),
            Err(std::sync::TryLockError::WouldBlock) => Err(SlotHeld),
        }
    }

    /// The current value, or the one `init` builds (run at most once per empty slot, under the lock).
    #[cfg(test)]
    pub(crate) fn get_or_try_insert(
        &self,
        init: impl FnOnce() -> std::result::Result<T, String>,
    ) -> std::result::Result<Arc<T>, String> {
        self.get_or_try_insert_ensured(init, |_| Ok(()))
    }

    /// Like [`get_or_try_insert`](Self::get_or_try_insert), and `ensure` runs on the existing value
    /// under the same lock (e.g. restart a daemon that died). A value [`take_if`](Self::take_if) has
    /// taken out is therefore never handed to `ensure` again: a reload cannot race a restart of the
    /// old manager.
    pub(crate) fn get_or_try_insert_ensured(
        &self,
        init: impl FnOnce() -> std::result::Result<T, String>,
        ensure: impl FnOnce(&T) -> std::result::Result<(), String>,
    ) -> std::result::Result<Arc<T>, String> {
        let mut g = self.lock();
        if let Some(v) = g.as_ref() {
            ensure(v)?;
            return Ok(Arc::clone(v));
        }
        let v = Arc::new(init()?);
        *g = Some(Arc::clone(&v));
        Ok(v)
    }

    /// Empty the slot when `pred` holds for the current value; returns the value taken out.
    pub(crate) fn take_if(&self, pred: impl FnOnce(&T) -> bool) -> Option<Arc<T>> {
        let mut g = self.lock();
        if g.as_deref().is_some_and(pred) {
            g.take()
        } else {
            None
        }
    }
}

static MANAGER: Slot<ClusterDaemonManager> = Slot::new();

/// The manager if this session built one, without building or starting it (the services registry,
/// K1a-2). `Err(SlotHeld)` while a start or reload holds the slot.
pub(crate) fn existing_manager() -> std::result::Result<Option<Arc<ClusterDaemonManager>>, SlotHeld>
{
    MANAGER.try_get()
}

/// Stop the cluster-daemon if this session started it (called on graceful app teardown). Removes the
/// seed file and drops the mesh cleanly. Idempotent and a no-op if the daemon was never started.
pub fn shutdown() {
    if let Some(m) = MANAGER.get() {
        m.stop();
    }
}

/// HUP-S8.1 follow-on: when the identity this machine should mesh as has changed (it was just linked,
/// or its link was removed), stop the running daemon so the next cluster call starts it under the
/// new identity. No restart of the app. Returns whether a daemon was stopped; a no-op when none runs
/// or the identity is unchanged.
pub(crate) fn reload_mesh_identity(app: &tauri::AppHandle) -> std::result::Result<bool, String> {
    if MANAGER.get().is_none() {
        return Ok(false);
    }
    let want = crate::device_link::mesh_identity(app, libp2p_requested(app))?;
    match MANAGER.take_if(|m| m.self_addr != want.address) {
        Some(old) => {
            old.stop();
            Ok(true)
        }
        None => Ok(false),
    }
}

/// The opt-in libp2p transport config, paired with the mesh seed. The listen address comes from the
/// mesh policy (`cluster_mesh::current`): today exactly the operator's `CITRATE_CLUSTER_LISTEN` (CL-S3,
/// soak-gated), or `None` = in-process. The policy's on-by-default branch stays unreachable until the
/// CL-S4 transport sign-off and a multi-group daemon are recorded in `cluster_mesh` (HUP-S8.4), so it
/// cannot be flipped on for partner traffic before the soak + the Rule-8 transport sign-off.
/// Whether the cross-machine transport is on for this app run.
fn libp2p_requested(app: &tauri::AppHandle) -> bool {
    crate::cluster_mesh::current(app).listen.is_some()
}

fn libp2p_opts(
    mesh: &crate::cluster_mesh::MeshDecision,
    seed_hex: Zeroizing<String>,
) -> Option<Libp2pOpts> {
    let listen = mesh.listen.clone().filter(|s| !s.trim().is_empty())?;
    let bootstrap = std::env::var(ENV_BOOTSTRAP)
        .ok()
        .filter(|s| !s.trim().is_empty());
    let mdns = mdns_requested(std::env::var(ENV_MDNS).ok().as_deref());
    Some(Libp2pOpts {
        listen,
        bootstrap,
        seed_hex,
        mdns,
        private_only: mesh.private_only,
        forward_relays: mesh.forward_relays,
    })
}

/// HUP-S8.4: the operator's `CITRATE_CLUSTER_MDNS`: on only for `1`, `true` or `on` (anything else,
/// including unset, is off, so a typo never turns discovery on).
fn mdns_requested(v: Option<&str>) -> bool {
    matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "on")
    )
}

/// HUP-S8.4: the longest seed text core forwards (the daemon's own cap, `cluster_core::seed`).
const MAX_SEED_TEXT: usize = 2048;

/// The seed text as the daemon should see it: trimmed, non-empty, within the cap.
fn seed_text(seed: &str) -> std::result::Result<String, String> {
    let s = seed.trim();
    if s.is_empty() {
        return Err("Paste the group link first.".into());
    }
    if s.len() > MAX_SEED_TEXT {
        return Err("That group link is too long.".into());
    }
    Ok(s.to_string())
}

/// Whether the cluster daemon is already running (never starts it). For callers that must not start
/// a daemon as a side effect of a read, such as the node MCP server.
pub fn is_daemon_running() -> bool {
    MANAGER.get().is_some_and(|m| m.is_running())
}

/// Ensure the daemon is built + started; returns the process-wide manager. Lazy singleton.
fn ensure_started(
    app: &tauri::AppHandle,
) -> std::result::Result<Arc<ClusterDaemonManager>, String> {
    // First-time init and any restart run under the slot's lock: only ONE thread builds + starts +
    // commits the manager (the surviving daemon's bearer always matches the committed manager's), and
    // a manager a mesh-identity reload took out is never restarted behind it.
    MANAGER.get_or_try_insert_ensured(
        || build_and_start(app),
        |m| {
            if !m.is_running() {
                m.start().map_err(|e| e.to_string())?;
            }
            Ok(())
        },
    )
}

/// Build the manager for this machine's current mesh identity and start its daemon.
fn build_and_start(app: &tauri::AppHandle) -> std::result::Result<ClusterDaemonManager, String> {
    use tauri::Manager;
    let data_root = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("cluster");
    // Identity = the device-sealed COMMS key (comms.rs), NOT the wallet — the roster keys on the comms
    // address, so self_addr and (for libp2p) the Noise seed must be the comms identity to match it.
    // HUP-S8.1: when the cross-machine transport is on AND this machine holds an active DeviceLink,
    // mesh as this machine's own device key instead (its own PeerId; the daemon admits it through
    // the link). Otherwise nothing changes.
    let mesh = crate::cluster_mesh::current(app);
    let identity = crate::device_link::mesh_identity(app, mesh.listen.is_some())?;
    let libp2p = libp2p_opts(&mesh, identity.seed_hex);
    let bin = resolve_cluster_daemon_bin(app)?;
    let mut mgr = ClusterDaemonManager::new(
        bin,
        data_root.join("cluster.sock"),
        data_root.join("cluster.bearer"),
        data_root.clone(),
        identity.address,
        data_root.join("cluster-crash.jsonl"),
    );
    if let Some(opts) = libp2p {
        mgr = mgr.with_libp2p(opts);
    }
    mgr.start().map_err(|e| e.to_string())?;
    Ok(mgr)
}

/// Route one request to the running daemon.
fn route(app: &tauri::AppHandle, req: Request) -> std::result::Result<Response, String> {
    ensure_started(app)?.ipc(&req).map_err(|e| e.to_string())
}

/// Push the group's current roster (from the comms member-daemon) to the cluster daemon so it
/// reconciles the mesh. The cluster is a Group's cluster — no group/roster means no cluster.
async fn feed_roster(app: &tauri::AppHandle, group: &str) -> std::result::Result<(), String> {
    // The (address, role) roster, read straight from the member-daemon (not the `groups_roster`
    // command, whose row shape belongs to the UI and grows fields, L4-WP04).
    let roster = crate::comms::roster_of(app, group)?;
    // HUP-S8.1: send the device links + revocations this machine knows with the roster, so a link
    // and its revocation are applied in the same reconcile: our own first, then other members' links
    // learned over the group relay (device_link_share), within the daemon's caps and IPC line. A
    // missing store is empty; a corrupt one is an error (never silently dropped, which would lose
    // revocations).
    let own = crate::device_link::DeviceLinkStore::load(&crate::device_link::store_path(app)?)?;
    let peers = crate::device_link_share::PeerLinkStore::load(
        &crate::device_link_share::peer_store_path(app)?,
    )?;
    let (devices, revocations) = crate::device_link_share::roster_update(&own, &peers, &roster);
    match route(
        app,
        Request::SetRoster {
            group: group.to_string(),
            roster,
            devices,
            revocations,
        },
    )? {
        Response::Reconciled { rejected, .. } => {
            if !rejected.is_empty() {
                // Diagnostic only (addresses + reasons, never a signature or key).
                eprintln!(
                    "[cluster] daemon refused device links: {}",
                    rejected.join("; ")
                );
            }
            Ok(())
        }
        Response::Ok => Ok(()),
        Response::Error { message } => Err(message),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

fn parse_ok(r: Response) -> std::result::Result<(), String> {
    match r {
        Response::Ok => Ok(()),
        Response::Error { message } => Err(message),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

// ---------------------------------------------------------------------------
// Tauri command surface — cluster: status / join / peers / shareFile / leave.
// ---------------------------------------------------------------------------

/// **cluster_status** — the group's cluster status (connected / authorized + shared files).
#[tauri::command]
pub async fn cluster_status(
    app: tauri::AppHandle,
    group: String,
) -> std::result::Result<ClusterStatusDto, String> {
    feed_roster(&app, &group).await?;
    match route(
        &app,
        Request::Status {
            group: group.clone(),
        },
    )? {
        Response::Status {
            online,
            total,
            shared_files,
        } => Ok(ClusterStatusDto {
            group_id: group,
            online,
            total,
            shared_files,
        }),
        Response::Error { message } => Err(message),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

/// **cluster_peers** — the group's authorized peers with live connection state.
#[tauri::command]
pub async fn cluster_peers(
    app: tauri::AppHandle,
    group: String,
) -> std::result::Result<Vec<ClusterPeerDto>, String> {
    feed_roster(&app, &group).await?;
    match route(&app, Request::Peers { group })? {
        Response::Peers { peers } => Ok(peers.into_iter().map(ClusterPeerDto::from).collect()),
        Response::Error { message } => Err(message),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

/// **cluster_devices** (HUP-S8.1): the group's members with their linked devices and live state.
#[tauri::command]
pub async fn cluster_devices(
    app: tauri::AppHandle,
    group: String,
) -> std::result::Result<Vec<ClusterMemberDevicesDto>, String> {
    feed_roster(&app, &group).await?;
    match route(&app, Request::Devices { group })? {
        Response::Devices { members } => Ok(members),
        Response::Error { message } => Err(message),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

/// **cluster_join** — this node joins the group's mesh.
#[tauri::command]
pub async fn cluster_join(app: tauri::AppHandle, group: String) -> std::result::Result<(), String> {
    feed_roster(&app, &group).await?;
    parse_ok(route(
        &app,
        Request::Join {
            group: group.clone(),
        },
    )?)?;
    autofill_peers(app, group).await;
    Ok(())
}

/// The operator's relay list (`CITRATE_CLUSTER_RELAYS`, which the daemon inherits): with relays
/// a group swarm runs under its own PeerId (citrate-cluster #17), so device-key dial addresses
/// would be wrong and auto-fill stays off.
const ENV_RELAYS: &str = "CITRATE_CLUSTER_RELAYS";

/// L7-WP07 part d: after a join, ask the daemon to dial the member's linked machines found on the
/// tailnet for this group. Data source (Rule 7): `fleet.json`, `device-links.json`, the Tailscale
/// report (LocalAPI, else the CLI) and this run's mesh decision. Best effort: the join already
/// succeeded, so a failure here is logged (no addresses or keys in the line) and the group falls
/// back to its seeds.
async fn autofill_peers(app: tauri::AppHandle, group: String) {
    let res = crate::blocking::off_main(move || {
        use tauri::Manager;
        let mesh = crate::cluster_mesh::current(&app);
        let listen = mesh.listen;
        // L7-WP10: relays a private-only daemon never receives do not count.
        let relays =
            mesh.forward_relays && std::env::var(ENV_RELAYS).is_ok_and(|v| !v.trim().is_empty());
        let bootstrap = std::env::var(ENV_BOOTSTRAP).ok();
        if !crate::fleet::net::fleet_sync::autofill_applies(
            listen.is_some(),
            relays,
            bootstrap.as_deref(),
        ) {
            return Ok(0);
        }
        let roster = crate::fleet::load_roster(&crate::fleet::roster_path(&app)?)?;
        let links =
            crate::device_link::DeviceLinkStore::load(&crate::device_link::store_path(&app)?)?;
        let member = crate::comms::device_identity(&app)?.address;
        let dir = app.path().app_data_dir().ok();
        let (ts, _) = crate::fleet_tailscale::detect_tailscale_via(dir.as_deref());
        let addrs = crate::fleet::net::fleet_sync::autofill_addrs(
            &roster.devices,
            &links,
            &member,
            &ts,
            &group,
            listen.as_deref(),
            relays,
            bootstrap.as_deref(),
        );
        if addrs.is_empty() {
            return Ok(0);
        }
        match route(&app, Request::AddPeers { group, addrs })? {
            Response::Seeded { dialing } => Ok(dialing),
            Response::Error { message } => Err(message),
            other => Err(format!("unexpected response: {other:?}")),
        }
    })
    .await;
    if let Err(e) = res {
        eprintln!("[cluster] tailnet auto-fill skipped: {e}");
    }
}

/// **cluster_share_file** — announce a co-pinned CID to the group over the mesh.
#[tauri::command]
pub async fn cluster_share_file(
    app: tauri::AppHandle,
    group: String,
    cid: String,
) -> std::result::Result<(), String> {
    parse_ok(route(&app, Request::ShareFile { group, cid })?)
}

/// HUP-S8.4: this machine's group seed: link/QR text another member's machine can use to find
/// this one for `group`, plus the addresses in it. The field is `link`, not `seed`: it holds
/// locations only (never key material), and the invoke secret scan (PBA-L4-008) treats a `seed`
/// field crossing invoke as secret-bearing.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterGroupSeedDto {
    group_id: String,
    link: String,
    addrs: Vec<String>,
}

/// What a mesh-only action (a group link to share or to dial) answers while the cross-machine mesh is
/// off, which is how this release ships. Said plainly, as the state it is, not as a failure to retry.
pub(crate) const MESH_NOT_AVAILABLE: &str = "Mesh is not available yet. The cross-machine mesh \
    is off in this release until its security review is signed off, so machines can't reach each \
    other directly. Your groups and linked machines keep working through the relay.";

/// Refuse a mesh-only action while the mesh is off (`on` = this run's mesh decision has a listen
/// address), before the daemon is asked: its in-process transport can only say it has no address.
pub(crate) fn mesh_gate(on: bool) -> std::result::Result<(), String> {
    if on {
        Ok(())
    } else {
        Err(MESH_NOT_AVAILABLE.to_string())
    }
}

fn mesh_on(app: &tauri::AppHandle) -> bool {
    crate::cluster_mesh::current(app).listen.is_some()
}

/// **cluster_group_seed** (HUP-S8.4): this machine's link/QR text for a group. Needs the
/// cross-machine mesh; without it the daemon says so (no address is invented).
#[tauri::command]
pub async fn cluster_group_seed(
    app: tauri::AppHandle,
    group: String,
) -> std::result::Result<ClusterGroupSeedDto, String> {
    mesh_gate(mesh_on(&app))?;
    feed_roster(&app, &group).await?;
    match route(
        &app,
        Request::Seed {
            group: group.clone(),
        },
    )? {
        Response::Seed { seed, addrs } => Ok(ClusterGroupSeedDto {
            group_id: group,
            link: seed,
            addrs,
        }),
        Response::Error { message } => Err(message),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

/// **cluster_add_seed** (HUP-S8.4): dial the machines named in a group link another member
/// shared. Returns how many addresses are being dialed. A link only says where to knock: each
/// machine is still let in only if the group's roster and DeviceLinks admit it.
#[tauri::command]
pub async fn cluster_add_seed(
    app: tauri::AppHandle,
    group: String,
    seed: String,
) -> std::result::Result<usize, String> {
    mesh_gate(mesh_on(&app))?;
    let seed = seed_text(&seed)?;
    feed_roster(&app, &group).await?;
    match route(&app, Request::AddSeed { group, seed })? {
        Response::Seeded { dialing } => Ok(dialing),
        Response::Error { message } => Err(message),
        other => Err(format!("unexpected response: {other:?}")),
    }
}

/// **cluster_leave** — this node leaves the group's mesh.
#[tauri::command]
pub async fn cluster_leave(
    app: tauri::AppHandle,
    group: String,
) -> std::result::Result<(), String> {
    parse_ok(route(&app, Request::Leave { group })?)
}

#[cfg(test)]
mod tests {
    include!("cluster_tests.rs");
}
