//! L7-WP04 (AR-E9.5): which programs and ports the member's firewall must let in, and what it says
//! about them now. Read-only: nothing here changes a firewall, ever.
//!
//! Data sources (Rule 7), fixed argv lists pinned by tests, each run with a 4 s deadline and a
//! 4 MiB output cap:
//! - macOS: `socketfilterfw --getglobalstate`, `--getblockall`, `--listapps` (checked on macOS 15:
//!   "Firewall is enabled. (State = 1)", "... block all state set to enabled.", and per app
//!   "<n> : <path>" then "(Allow incoming connections)" or "(Block incoming connections)").
//! - Windows: `netsh advfirewall firewall show rule name=all dir=in verbose` (English field names;
//!   any other layout reads as unknown). Not yet run on a Windows machine: fixture-tested only.
//! - Linux: `ufw status verbose`, which normally needs root; then the state is unknown.
//!
//! A state is `allowed` only when the firewall says so (it is off, or a rule lets the program or
//! port in). Anything not read, not matched or not understood is `unknown`, never `allowed`.
//!
//! The port table is lanes/L7_NETWORKING.md section 3.7. Loopback-only ports (node MCP 47204, the
//! L7 ingress 47205, node RPC 8545) need no firewall rule and are not listed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

/// The macOS application firewall tool.
pub(crate) const MAC_FW: &str = "/usr/libexec/ApplicationFirewall/socketfilterfw";
/// The only argv lists passed to [`MAC_FW`].
pub(crate) const MAC_ARGS: [&[&str]; 3] =
    [&["--getglobalstate"], &["--getblockall"], &["--listapps"]];
/// The only argv passed to `netsh`.
pub(crate) const WIN_ARGS: [&str; 7] = [
    "advfirewall",
    "firewall",
    "show",
    "rule",
    "name=all",
    "dir=in",
    "verbose",
];
/// The only argv passed to `ufw`.
pub(crate) const UFW_ARGS: [&str; 2] = ["status", "verbose"];
/// Where `ufw` is looked for (never through PATH).
const UFW_PATHS: [&str; 2] = ["/usr/sbin/ufw", "/sbin/ufw"];
/// Deadline per probe command.
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
/// Largest probe output read (a machine with many rules prints a few hundred KiB).
pub(crate) const MAX_PROBE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Os {
    Macos,
    Windows,
    Linux,
}

impl Os {
    /// This build's OS, or `None` where L7 gives no firewall guidance.
    pub(crate) fn current() -> Option<Os> {
        match std::env::consts::OS {
            "macos" => Some(Os::Macos),
            "windows" => Some(Os::Windows),
            "linux" => Some(Os::Linux),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Proto {
    Tcp,
    Udp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FwState {
    Allowed,
    Blocked,
    Unknown,
}

/// One port, or an inclusive range (serialized as `n` or `[lo, hi]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub(crate) enum PortSpec {
    One(u16),
    Range([u16; 2]),
}

impl PortSpec {
    fn bounds(self) -> (u16, u16) {
        match self {
            PortSpec::One(p) => (p, p),
            PortSpec::Range([a, b]) => (a, b),
        }
    }

    /// The `ufw` spelling (`4210`, `4211:5234`).
    fn ufw(self) -> String {
        match self {
            PortSpec::One(p) => p.to_string(),
            PortSpec::Range([a, b]) => format!("{a}:{b}"),
        }
    }
}

/// Which program listens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Program {
    /// Citrate Core itself (the pairing listener).
    App,
    /// The bundled node (`citrate`).
    Node,
    /// The bundled IPFS daemon.
    Ipfs,
    /// The bundled cluster daemon (the mesh).
    ClusterDaemon,
}

/// A row of the section 3.7 port table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PortEntry {
    pub program: Program,
    pub port: PortSpec,
    pub protos: &'static [Proto],
    pub why: &'static str,
}

/// The ports another machine reaches this one on (section 3.7, inbound only).
pub(crate) const PORTS: [PortEntry; 4] = [
    PortEntry {
        program: Program::Node,
        port: PortSpec::One(30303),
        // TCP only: the node's UDP use is an outbound STUN probe from an ephemeral port.
        protos: &[Proto::Tcp],
        why: "Chain sync with other nodes.",
    },
    PortEntry {
        program: Program::Ipfs,
        port: PortSpec::One(4001),
        protos: &[Proto::Tcp, Proto::Udp],
        why: "Sharing files with other machines.",
    },
    PortEntry {
        program: Program::App,
        port: PortSpec::One(crate::fleet::PAIRING_PORT),
        protos: &[Proto::Tcp],
        why: "Pairing your other machines with this one.",
    },
    PortEntry {
        program: Program::ClusterDaemon,
        // The default mesh port plus keccak256(group) mod 1024 (citrate-cluster per-group port).
        port: PortSpec::Range([4211, 4211 + 1023]),
        protos: &[Proto::Tcp],
        why: "The cross-machine mesh between your machines, when it is on.",
    },
];

/// Where each program is installed (None when not resolved).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ProgramPaths {
    pub app: Option<PathBuf>,
    pub node: Option<PathBuf>,
    pub ipfs: Option<PathBuf>,
    pub cluster: Option<PathBuf>,
}

impl ProgramPaths {
    fn of(&self, p: Program) -> Option<&Path> {
        match p {
            Program::App => self.app.as_deref(),
            Program::Node => self.node.as_deref(),
            Program::Ipfs => self.ipfs.as_deref(),
            Program::ClusterDaemon => self.cluster.as_deref(),
        }
    }
}

/// The macOS application firewall, as read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MacFw {
    pub enabled: Option<bool>,
    pub block_all: Option<bool>,
    /// Listed apps: path, and whether incoming connections are allowed.
    pub apps: Vec<(String, bool)>,
}

/// One inbound-relevant Windows firewall rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WinRule {
    pub program: String,
    pub enabled: bool,
    pub inbound: bool,
    pub allow: bool,
    /// `Profiles:` as printed (`Private`, `Domain,Private,Public`, `Any`).
    pub profiles: String,
}

impl WinRule {
    /// The rule applies on a Private network (the profile the guidance asks for).
    fn covers_private(&self) -> bool {
        self.profiles
            .split(',')
            .map(str::trim)
            .any(|p| p == "Private" || p == "Any" || p == "All")
    }
}

/// What an inbound `ufw` rule line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UfwKind {
    /// `ALLOW IN` or `LIMIT IN` (an allow with rate limiting).
    Allow,
    /// `DENY IN` or `REJECT IN`.
    Deny,
    /// A rule line this reader does not understand (an app profile, `Anywhere`, an interface rule,
    /// an unknown action or target). It may decide any port, so it never lets one read allowed.
    Opaque,
}

/// An inbound `ufw` rule line: its ports (a list of ranges), protocol (None = both) and kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UfwRule {
    pub ports: Vec<(u16, u16)>,
    pub proto: Option<Proto>,
    pub kind: UfwKind,
}

impl UfwRule {
    fn opaque() -> Self {
        Self {
            ports: Vec::new(),
            proto: None,
            kind: UfwKind::Opaque,
        }
    }

    fn matches(&self, port: u16, proto: Proto) -> bool {
        self.proto.is_none_or(|x| x == proto)
            && self.ports.iter().any(|(a, b)| *a <= port && port <= *b)
    }
}

/// `ufw status verbose`, as read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ufw {
    pub active: Option<bool>,
    pub default_incoming_allowed: Option<bool>,
    pub rules: Vec<UfwRule>,
}

/// What the probe read on this OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reading {
    Macos(MacFw),
    Windows(Vec<WinRule>),
    Linux(Ufw),
    /// Nothing could be read.
    None,
}

/// One program and port the member's firewall should let in (L7 section 3.2 `FirewallHint`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FirewallHint {
    pub os: Os,
    pub program: String,
    #[serde(skip)]
    pub program_id: Program,
    pub port: PortSpec,
    pub proto: Proto,
    pub why: String,
    pub state: FwState,
    pub steps: Vec<String>,
}

pub(crate) fn parse_mac_global(text: &str) -> Option<bool> {
    if text.contains("(State = 0)") || text.contains("is disabled") {
        Some(false)
    } else if text.contains("(State = 1)")
        || text.contains("(State = 2)")
        || text.contains("is enabled")
    {
        Some(true)
    } else {
        None
    }
}

pub(crate) fn parse_mac_blockall(text: &str) -> Option<bool> {
    let t = text.trim_end().trim_end_matches('.');
    if t.ends_with("set to enabled") || t.ends_with("ENABLED") {
        Some(true)
    } else if t.ends_with("set to disabled") || t.ends_with("DISABLED") {
        Some(false)
    } else {
        None
    }
}

pub(crate) fn parse_mac_listapps(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut path: Option<String> = None;
    for line in text.lines() {
        let l = line.trim();
        if let Some(p) = path.take() {
            if l.starts_with("(Allow incoming") {
                out.push((p, true));
                continue;
            }
            if l.starts_with("(Block incoming") {
                out.push((p, false));
                continue;
            }
        }
        if let Some((n, p)) = l.split_once(" : ") {
            if n.trim().parse::<u32>().is_ok() && !p.trim().is_empty() {
                path = Some(p.trim().to_string());
            }
        }
    }
    out
}

pub(crate) fn parse_windows_rules(text: &str) -> Vec<WinRule> {
    let mut out = Vec::new();
    let mut cur: Option<WinRule> = None;
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "Rule Name" => out.extend(cur.replace(WinRule::default())),
            "Enabled" => cur.iter_mut().for_each(|r| r.enabled = v == "Yes"),
            "Direction" => cur.iter_mut().for_each(|r| r.inbound = v == "In"),
            "Program" => cur.iter_mut().for_each(|r| r.program = v.to_string()),
            "Action" => cur.iter_mut().for_each(|r| r.allow = v == "Allow"),
            "Profiles" => cur.iter_mut().for_each(|r| r.profiles = v.to_string()),
            _ => {}
        }
    }
    out.extend(cur);
    out
}

/// One line of the rules table. `None`: a line that says nothing about inbound traffic on this
/// machine's IPv4 rules (a `(v6)` copy, an `OUT` or `FWD` rule). Anything else that is not
/// understood is [`UfwKind::Opaque`].
fn parse_ufw_rule(line: &str) -> Option<UfwRule> {
    if line.contains("(v6)") {
        return None;
    }
    let t: Vec<&str> = line.split_whitespace().collect();
    let target = t.first().copied()?;
    // `30303/tcp on eth0 DENY IN Anywhere`: an interface rule applies to one interface only.
    let (action, dir) = if t.get(1) == Some(&"on") {
        (t.get(3).copied(), t.get(4).copied())
    } else {
        (t.get(1).copied(), t.get(2).copied())
    };
    match dir {
        Some("OUT") | Some("FWD") => return None,
        _ => {}
    }
    if t.get(1) == Some(&"on") {
        return Some(UfwRule::opaque());
    }
    let kind = match action {
        Some("ALLOW") | Some("LIMIT") => UfwKind::Allow,
        Some("DENY") | Some("REJECT") => UfwKind::Deny,
        _ => return Some(UfwRule::opaque()),
    };
    let (ports, proto) = match target.split_once('/') {
        Some((p, "tcp")) => (p, Some(Proto::Tcp)),
        Some((p, "udp")) => (p, Some(Proto::Udp)),
        Some(_) => return Some(UfwRule::opaque()),
        None => (target, None),
    };
    let mut ranges = Vec::new();
    for part in ports.split(',') {
        let r = match part.split_once(':') {
            Some((a, b)) => a.parse().ok().zip(b.parse().ok()),
            None => part.parse().ok().map(|p| (p, p)),
        };
        match r {
            Some(r) => ranges.push(r),
            // An app profile name (`OpenSSH`), `Anywhere`, or anything else.
            None => return Some(UfwRule::opaque()),
        }
    }
    Some(UfwRule {
        ports: ranges,
        proto,
        kind,
    })
}

pub(crate) fn parse_ufw(text: &str) -> Ufw {
    let mut u = Ufw::default();
    // Rule lines follow the `--  ------  ----` header.
    let mut in_rules = false;
    for line in text.lines() {
        let l = line.trim();
        if let Some(s) = l.strip_prefix("Status:") {
            u.active = match s.trim() {
                "active" => Some(true),
                "inactive" => Some(false),
                _ => None,
            };
        } else if let Some(d) = l.strip_prefix("Default:") {
            u.default_incoming_allowed =
                if d.contains("deny (incoming)") || d.contains("reject (incoming)") {
                    Some(false)
                } else if d.contains("allow (incoming)") {
                    Some(true)
                } else {
                    None
                };
        } else if l.starts_with("--") {
            in_rules = true;
        } else if in_rules && !l.is_empty() {
            if let Some(r) = parse_ufw_rule(l) {
                u.rules.push(r);
            }
        }
    }
    u
}

fn mac_state(fw: &MacFw, program: Program, path: Option<&Path>) -> FwState {
    match (fw.enabled, fw.block_all) {
        (Some(false), _) => return FwState::Allowed,
        (None, _) => return FwState::Unknown,
        (Some(true), Some(true)) => return FwState::Blocked,
        // Block-all unread: it would override an app's allow entry, so nothing is known.
        (Some(true), None) => return FwState::Unknown,
        (Some(true), Some(false)) => {}
    }
    let Some(path) = path else {
        return FwState::Unknown;
    };
    // The app is listed by its bundle; a sidecar only by its own path.
    let listed = fw.apps.iter().find(|(p, _)| {
        let p = Path::new(p);
        p == path || (program == Program::App && path.starts_with(p))
    });
    match listed {
        Some((_, true)) => FwState::Allowed,
        Some((_, false)) => FwState::Blocked,
        None => FwState::Unknown,
    }
}

fn windows_state(rules: &[WinRule], path: Option<&Path>) -> FwState {
    let Some(path) = path.and_then(Path::to_str) else {
        return FwState::Unknown;
    };
    let mine = rules
        .iter()
        .filter(|r| r.enabled && r.inbound && r.program.eq_ignore_ascii_case(path));
    let mut state = FwState::Unknown;
    for r in mine {
        if !r.allow {
            return FwState::Blocked;
        }
        // An allow only for Public or Domain does not let the program in on a Private network.
        if r.covers_private() {
            state = FwState::Allowed;
        }
    }
    state
}

/// ufw decides each port by the first listed rule that matches it (protocol and port), else the
/// default incoming policy. A rule this reader does not understand ([`UfwKind::Opaque`]) listed
/// before the deciding rule may have decided it instead: then an allow or an allowing default reads
/// unknown, and a deny stays blocked. A range is allowed only when every port in it is allowed,
/// blocked when any port is blocked, and unknown otherwise.
fn ufw_state(u: &Ufw, port: PortSpec, proto: Proto) -> FwState {
    match u.active {
        Some(false) => return FwState::Allowed,
        None => return FwState::Unknown,
        Some(true) => {}
    }
    let default = match u.default_incoming_allowed {
        Some(true) => FwState::Allowed,
        Some(false) => FwState::Blocked,
        None => FwState::Unknown,
    };
    let (lo, hi) = port.bounds();
    let mut all_allowed = true;
    for p in lo..=hi {
        let mut opaque_before = false;
        let mut decided = None;
        for r in &u.rules {
            match r.kind {
                UfwKind::Opaque => opaque_before = true,
                UfwKind::Allow if r.matches(p, proto) => {
                    decided = Some(FwState::Allowed);
                    break;
                }
                UfwKind::Deny if r.matches(p, proto) => {
                    decided = Some(FwState::Blocked);
                    break;
                }
                _ => {}
            }
        }
        let state = match decided.unwrap_or(default) {
            FwState::Allowed if opaque_before => FwState::Unknown,
            s => s,
        };
        match state {
            FwState::Blocked => return FwState::Blocked,
            FwState::Unknown => all_allowed = false,
            FwState::Allowed => {}
        }
    }
    if all_allowed {
        FwState::Allowed
    } else {
        FwState::Unknown
    }
}

fn program_name(os: Os, p: Program) -> &'static str {
    match (os, p) {
        (_, Program::App) => "Citrate Core",
        (Os::Windows, Program::Node) => "citrate.exe",
        (Os::Windows, Program::Ipfs) => "ipfs.exe",
        (Os::Windows, Program::ClusterDaemon) => "cluster-daemon.exe",
        (_, Program::Node) => "citrate",
        (_, Program::Ipfs) => "ipfs",
        (_, Program::ClusterDaemon) => "cluster-daemon",
    }
}

fn proto_name(p: Proto) -> &'static str {
    match p {
        Proto::Tcp => "tcp",
        Proto::Udp => "udp",
    }
}

fn steps(os: Os, program: &str, port: PortSpec, proto: Proto) -> Vec<String> {
    match os {
        Os::Macos => vec![
            format!("When macOS asks whether {program} may accept incoming network connections, choose Allow."),
            format!("If you chose Deny before: System Settings > Network > Firewall > Options, set {program} to Allow incoming connections."),
        ],
        Os::Windows => vec![
            format!("When Windows Defender Firewall asks about {program}, tick Private networks only and choose Allow."),
            "Leave Public networks unticked: your machines reach each other over your home or office network or your tailnet.".to_string(),
        ],
        Os::Linux => vec![
            // Scoped to one interface (Codex review of #1074): a whole private range on every
            // interface would also admit other routed networks and CGNAT traffic that is not the
            // member's tailnet, and the node and IPFS listen on every interface.
            format!(
                "If you use ufw, allow it on your local network only, for example: sudo ufw allow in on <your network interface, e.g. eth0> from <your local network, e.g. 192.168.1.0/24> to any port {} proto {}",
                port.ufw(),
                proto_name(proto)
            ),
            format!(
                "And from your tailnet if you use Tailscale: sudo ufw allow in on tailscale0 to any port {} proto {}",
                port.ufw(),
                proto_name(proto)
            ),
        ],
    }
}

/// The hints for `os`, one per program, port and protocol in [`PORTS`], with the state `reading`
/// gives.
pub(crate) fn hints(os: Os, reading: &Reading, paths: &ProgramPaths) -> Vec<FirewallHint> {
    let mut out = Vec::new();
    for e in PORTS.iter() {
        for proto in e.protos {
            let state = match reading {
                Reading::Macos(fw) => mac_state(fw, e.program, paths.of(e.program)),
                Reading::Windows(rules) => windows_state(rules, paths.of(e.program)),
                Reading::Linux(u) => ufw_state(u, e.port, *proto),
                Reading::None => FwState::Unknown,
            };
            let program = program_name(os, e.program);
            let mut steps = steps(os, program, e.port, *proto);
            if e.program == Program::App {
                // L7-WP03: a link uses a port the system picks when 4210 is taken, and says so.
                steps.push(
                    "If a pairing link says it uses another port (4210 was taken), allow that port instead."
                        .to_string(),
                );
            }
            out.push(FirewallHint {
                os,
                program: program.to_string(),
                program_id: e.program,
                port: e.port,
                proto: *proto,
                why: e.why.to_string(),
                state,
                steps,
            });
        }
    }
    out
}

/// Run `program` with `args` (one of the pinned lists), no stdin, a deadline and an output cap.
/// `None` when it cannot start, does not finish or hand over its output within [`PROBE_TIMEOUT`]
/// (also when another process keeps its stdout open), exits non-zero, fails to read, or prints
/// more than [`MAX_PROBE_BYTES`].
pub(crate) fn run_capped(program: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window flashes up for a GUI app's child.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let out = child.stdout.take();
    let (tx, rx) = std::sync::mpsc::channel::<Option<Vec<u8>>>();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        // One byte over the cap is read, so an output that passes it is seen and refused.
        let read = out.map(|r| {
            std::io::Read::read_to_end(
                &mut std::io::Read::take(r, MAX_PROBE_BYTES as u64 + 1),
                &mut buf,
            )
            .is_ok()
        });
        let _ = tx.send((read == Some(true)).then_some(buf));
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if started.elapsed() < PROBE_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    status.filter(|s| s.success())?;
    // The output, within what is left of the deadline (a grandchild may hold the pipe open).
    let left = PROBE_TIMEOUT.saturating_sub(started.elapsed());
    let buf = rx.recv_timeout(left).ok().flatten()?;
    (buf.len() <= MAX_PROBE_BYTES).then(|| String::from_utf8_lossy(&buf).into_owned())
}

/// Read this OS's firewall. Blocking (up to three 4 s probes): call off the main thread.
pub(crate) fn probe(os: Os) -> Reading {
    match os {
        Os::Macos => {
            let fw = Path::new(MAC_FW);
            let [g, b, l] = MAC_ARGS.map(|a| run_capped(fw, a));
            let Some(g) = g else {
                return Reading::None;
            };
            Reading::Macos(MacFw {
                enabled: parse_mac_global(&g),
                block_all: b.as_deref().and_then(parse_mac_blockall),
                apps: l.as_deref().map(parse_mac_listapps).unwrap_or_default(),
            })
        }
        Os::Windows => {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            let netsh = PathBuf::from(root).join("System32").join("netsh.exe");
            match run_capped(&netsh, &WIN_ARGS) {
                Some(t) => Reading::Windows(parse_windows_rules(&t)),
                None => Reading::None,
            }
        }
        Os::Linux => {
            let Some(ufw) = UFW_PATHS.iter().map(Path::new).find(|p| p.is_file()) else {
                return Reading::None;
            };
            match run_capped(ufw, &UFW_ARGS) {
                Some(t) => Reading::Linux(parse_ufw(&t)),
                None => Reading::None,
            }
        }
    }
}

/// **Command: net_firewall_hints** (L7 section 3.1, P(WP04)). Which programs and ports this
/// machine's firewall should let in for linking machines, and what the firewall says now.
/// Data source: the OS firewall read through fixed read-only argv (`socketfilterfw` get/list,
/// `netsh ... show rule`, `ufw status verbose`) and the section 3.7 port table; program paths from
/// the app's own executable and the bundled sidecar resolvers.
#[tauri::command]
pub async fn net_firewall_hints(app: tauri::AppHandle) -> Result<Vec<FirewallHint>, String> {
    crate::blocking::off_main(move || {
        let Some(os) = Os::current() else {
            return Ok(Vec::new());
        };
        let paths = ProgramPaths {
            app: std::env::current_exe().ok(),
            node: crate::node::resolve_node_bin(&app).ok(),
            ipfs: crate::ipfs::resolve_ipfs_bin(&app).ok(),
            cluster: crate::cluster::resolve_cluster_daemon_bin(&app).ok(),
        };
        Ok(hints(os, &probe(os), &paths))
    })
    .await
}

#[cfg(test)]
mod tests {
    include!("firewall_tests.rs");
}
