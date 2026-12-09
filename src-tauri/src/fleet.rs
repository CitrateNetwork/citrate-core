//! HUP-S8.2 + S8.3 (US-8.1) — the fleet wizard backend: "Connect my machines".
//!
//! The wizard (src/fleet/) walks the member through:
//! 1. **This machine.** The local tier probe (`tier.rs`, the S1.6 subset of a sizeup receipt)
//!    and the role that tier suggests ([`role_for`]).
//! 2. **Discovery (opt-in).** mDNS lists other machines running Citrate Core
//!    (`fleet_mdns.rs`). Off by default, off again at the next start.
//! 3. **Pairing by link or QR.** A short-lived, single-use, signed link (`fleet_pairing.rs`).
//!    While a link is open this app listens on TCP [`PAIRING_PORT`] (L7-WP03) on its private
//!    addresses only (a port the OS picks where that one is taken); the other machine opens the
//!    link, verifies it, connects to one of its address hints and presents it inside a hybrid
//!    post-quantum session the issuer's pairing key signs (L7-WP12, `net::pq_pair`; a v1 machine
//!    pairing in the clear is refused). The issuer redeems it (once), and both sides record each
//!    other in their local fleet roster with tier + role.
//! 4. **Connectivity (S8.3).** When the other machine cannot be reached, read-only Tailscale
//!    detection (`fleet_tailscale.rs`) drives plain-language guidance; tailnet addresses are
//!    added to the link's hints.
//!
//! **DeviceLinks travel with the pairing (HUP-S8.1 follow-on).** The roster here is a LOCAL list
//! of paired machines. The wallet-signed `DeviceLink` that binds a device to the member on the
//! cluster roster (D-31) is issued on each machine through the SignatureCeremony
//! (`device_link.rs`); when a machine is linked, its link code rides in the pairing exchange (both
//! directions) and the other machine verifies all three signatures and stores it only if it names
//! the same member (`device_link::import_paired_code`). Pairing never signs anything. No key here
//! is a wallet key and nothing here signs a transaction (Rule 3). The pairing key is an ed25519
//! key (in the keychain since L7-WP02) used only to sign pairing links, replies and pairing
//! session transcripts.
//!
//! Pending owner sign-off (defaults, marked where they live): the role names per tier, the
//! pairing link lifetime, and discovery consent not being remembered across restarts.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::device_link::PairedLink;
use crate::fleet_mdns::{Advert, Discovery, Seen};
use crate::fleet_pairing::{
    confirmation_code, decode_link, qr_matrix, reply_bytes, verify_link, verify_reply,
    verify_transcript, PairClaim, PairError, PairIssuer, QrMatrix, MAX_LABEL_LEN,
};
use crate::fleet_tailscale::{GuidanceStep, Reach, TailscaleReport};

/// L7 networking (`src-tauri/src/net/`, L7-WP01): declared here, in an L7 file, until L0's per-lane
/// module tree (L0-WP04) gives it a lane home.
#[path = "net/mod.rs"]
pub(crate) mod net;

/// The local fleet roster, in the app data dir.
pub const ROSTER_FILE: &str = "fleet.json";
/// L7-WP03: the documented pairing port (TCP), bound on private addresses only. Owner-approved
/// 2026-11-26 (10_OWNER_QUESTIONS L7-Q1..4).
pub const PAIRING_PORT: u16 = 4210;
/// Most devices the local roster keeps.
pub const MAX_DEVICES: usize = 64;
/// Connect deadline per address hint when joining.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(2500);
/// Read/write deadline on a pairing connection.
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest request/reply line on the pairing port (a pairing link plus a DeviceLink code).
const MAX_LINE: u64 = 8192;
/// L7-WP12: longest sealed line (hex of one frame carrying a request or reply of up to MAX_LINE).
const MAX_SEALED_LINE: u64 = 4 * MAX_LINE;
/// L7-WP12: the pairing protocol a join request speaks. v1 (JSON in the clear) is refused.
pub const PAIR_PROTOCOL: u8 = 2;
/// Longest DeviceLink code carried in a pairing (matches `device_link`'s import cap).
pub const MAX_LINK_CODE: usize = 4096;
/// The page that installs Citrate Core on the matching platform (same link as the network gate).
pub const INSTALL_URL: &str = "https://citrate.ai/download";
/// How long a browse waits for answers.
const BROWSE_WAIT: Duration = Duration::from_millis(1500);

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The role a tier suggests. DEFAULT PENDING OWNER SIGN-OFF (names and mapping):
/// T0 = light (chat, small jobs), T1 = worker, T2 = heavy (serves the larger models).
pub fn role_for(tier: Option<&str>) -> &'static str {
    match tier {
        Some("T0") => "light",
        Some("T1") => "worker",
        Some("T2") => "heavy",
        _ => "unknown",
    }
}

fn tier_ok(t: &Option<String>) -> bool {
    t.as_deref().is_none_or(|t| matches!(t, "T0" | "T1" | "T2"))
}

fn label_ok(l: &str) -> bool {
    !l.trim().is_empty() && l.chars().count() <= MAX_LABEL_LEN && !l.chars().any(char::is_control)
}

fn id_ok(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

// ---- roster ---------------------------------------------------------------------------------

/// How a roster entry came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PairVia {
    /// This machine issued the link; the other machine joined.
    Issued,
    /// This machine opened another machine's link.
    Joined,
}

/// A paired machine, as recorded locally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetDevice {
    pub id: String,
    pub label: String,
    pub tier: Option<String>,
    pub role: String,
    /// The IP it was reached at / connected from.
    pub addr: Option<String>,
    pub paired_at: u64,
    pub via: PairVia,
    /// HUP-S8.1: what happened to the other machine's DeviceLink code in this pairing
    /// (absent in rosters written before links travelled with pairings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_link: Option<PairedLink>,
    /// The six-digit code both screens showed for this pairing (absent for older entries).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// L7-WP05: the other machine's device address (its DeviceLink `device`, canonical), kept only
    /// when its link code verified and was stored under this member ([`PairedLink::Added`]). It
    /// is what names the machine's mesh PeerId later (`net::mesh_addr::device_peer_id`). Absent in
    /// older rosters and for machines that are not linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_address: Option<String>,
}

/// `fleet.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RosterFile {
    pub v: u8,
    /// This machine's fleet id (random, not a key, not derived from the wallet).
    pub device_id: String,
    /// The label the member gave this machine.
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub devices: Vec<FleetDevice>,
}

impl RosterFile {
    pub fn fresh() -> Self {
        let mut r = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut r);
        Self {
            v: 1,
            device_id: hex::encode(r),
            label: None,
            devices: Vec::new(),
        }
    }
}

/// Load the roster; a missing file is a fresh roster (not written until saved). A file that
/// cannot be parsed is an error and is left untouched.
pub fn load_roster(path: &Path) -> Result<RosterFile, String> {
    match std::fs::read(path) {
        Ok(b) => {
            let r: RosterFile = serde_json::from_slice(&b)
                .map_err(|_| "The fleet roster file could not be read.".to_string())?;
            if r.v != 1 || !id_ok(&r.device_id) {
                return Err("The fleet roster file could not be read.".into());
            }
            Ok(r)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(RosterFile::fresh()),
        Err(e) => Err(format!("fleet roster: {e}")),
    }
}

/// Save atomically (temp file + rename).
pub fn save_roster(path: &Path, r: &RosterFile) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(r).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("fleet roster: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("fleet roster: {e}"))
}

/// Insert or replace by id; keeps the newest [`MAX_DEVICES`].
/// HUP-S8.1 + L7-WP05: what happened to the other machine's link code, recorded on its roster
/// entry. The device address is kept only for a link that was verified and stored (`Added`);
/// any other outcome leaves none, so an unverified code never names a machine.
pub(crate) fn record_paired_link(dev: &mut FleetDevice, outcome: PairedLink, code: Option<&str>) {
    dev.device_link = Some(outcome).filter(|r| *r != PairedLink::None);
    dev.device_address = match outcome {
        PairedLink::Added => code.and_then(crate::device_link::code_device_address),
        _ => None,
    };
}

pub fn upsert(r: &mut RosterFile, d: FleetDevice) {
    r.devices.retain(|x| x.id != d.id);
    r.devices.push(d);
    if r.devices.len() > MAX_DEVICES {
        r.devices.sort_by_key(|x| std::cmp::Reverse(x.paired_at));
        r.devices.truncate(MAX_DEVICES);
    }
}

// ---- the pairing wire protocol (one JSON line each way) -------------------------------------

/// This machine as it presents itself while pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSelf {
    pub device_id: String,
    pub label: String,
    pub tier: Option<String>,
    /// This machine's DeviceLink code, when it is linked (public attestation; HUP-S8.1).
    pub link_code: Option<String>,
}

/// joiner → issuer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JoinRequest {
    pub v: u8,
    pub link: String,
    pub device_id: String,
    pub label: String,
    pub tier: Option<String>,
    /// HUP-S8.1: the joiner's DeviceLink code, when it is linked. Omitted otherwise, so an unlinked
    /// joiner sends the exact request it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_link: Option<String>,
}

impl JoinRequest {
    pub fn valid(&self) -> bool {
        self.v == PAIR_PROTOCOL
            && self.link.len() <= crate::fleet_pairing::MAX_LINK_LEN
            && id_ok(&self.device_id)
            && label_ok(&self.label)
            && tier_ok(&self.tier)
            && self
                .device_link
                .as_ref()
                .is_none_or(|c| c.len() <= MAX_LINK_CODE)
    }
}

/// issuer → joiner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinReply {
    pub ok: bool,
    pub error: Option<PairError>,
    pub device_id: Option<String>,
    pub label: Option<String>,
    pub tier: Option<String>,
    /// HUP-S8.1: the issuer's DeviceLink code, when it is linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_link: Option<String>,
    /// The issuer's pairing-key signature over [`reply_bytes`]: the joiner checks it against the
    /// key in the link, so only the machine that minted the link can complete the pairing.
    #[serde(default)]
    pub proof: Option<String>,
}

impl JoinReply {
    fn refuse(e: PairError) -> Self {
        Self {
            ok: false,
            error: Some(e),
            device_id: None,
            label: None,
            tier: None,
            device_link: None,
            proof: None,
        }
    }
}

/// What the issuer does with the joiner's DeviceLink code (production: verify + store through
/// `device_link::store_paired_code`). Never signs.
pub type LinkHook = Arc<dyn Fn(Option<&str>) -> PairedLink + Send + Sync>;
/// Addresses a pairing link may point the joiner at: private (RFC 1918), CGNAT / tailnet
/// (100.64.0.0/10), link-local, and IPv6 unique-local or link-local. Never this machine's loopback,
/// a public address, or the cloud metadata address, so a pasted link cannot make Core probe them.
pub fn hint_ip_allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            if v == std::net::Ipv4Addr::new(169, 254, 169, 254) {
                return false;
            }
            v.is_private() || v.is_link_local() || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(v) => {
            let seg = v.segments()[0];
            (seg & 0xfe00) == 0xfc00 || (seg & 0xffc0) == 0xfe80
        }
    }
}

/// Peers the pairing port answers: this machine and the local networks [`hint_ip_allowed`] covers.
/// The listeners bind only private addresses (L7-WP03); this accept-time check is the second
/// layer, so anything else that reaches them is dropped unanswered.
pub fn peer_allowed(ip: IpAddr) -> bool {
    ip.is_loopback() || hint_ip_allowed(ip)
}

/// Shared state of a running pairing server.
pub struct PairCtx {
    pub issuer: Arc<Mutex<PairIssuer>>,
    pub roster_path: PathBuf,
    pub me: Mutex<DeviceSelf>,
    /// HUP-S8.1: handles the joiner's DeviceLink code; `None` ignores it.
    pub link_hook: Option<LinkHook>,
}

fn read_bounded_line<R: BufRead>(r: &mut R, limit: u64) -> std::io::Result<String> {
    let mut line = String::new();
    r.take(limit).read_line(&mut line)?;
    Ok(line)
}

fn write_line(mut w: impl Write, line: &str) -> std::io::Result<()> {
    w.write_all(line.as_bytes())?;
    w.write_all(b"\n")
}

fn refusal_line(e: PairError) -> std::io::Result<String> {
    serde_json::to_string(&JoinReply::refuse(e)).map_err(std::io::Error::other)
}

fn handle_conn(stream: TcpStream, ctx: &PairCtx) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let peer_ip = stream.peer_addr().ok().map(|a| a.ip().to_string());
    let mut reader = BufReader::new(stream.try_clone()?);
    let line = read_bounded_line(&mut reader, MAX_LINE)?;
    let line = line.trim();
    match net::pq_pair::parse_hello(line) {
        Some(Ok(hello)) => serve_hybrid(&stream, &mut reader, &hello, peer_ip, ctx),
        Some(Err(_)) => write_line(&stream, &refusal_line(PairError::Malformed)?),
        None if line.starts_with('{') => {
            // L7-WP12: a v1 machine sent its link in the clear. Never pair over that; close the
            // link if it is ours, since anyone on the path may now hold it.
            if let Ok(req) = serde_json::from_str::<JoinRequest>(line) {
                if let Ok(mut iss) = ctx.issuer.lock() {
                    iss.retire(&req.link, now_secs());
                }
            }
            write_line(&stream, &refusal_line(PairError::UpdateRequired)?)
        }
        None => write_line(&stream, &refusal_line(PairError::Malformed)?),
    }
}

/// L7-WP12: answer a v2 hello inside the hybrid session. A frame that does not open closes the
/// connection unanswered (nothing was redeemed).
fn serve_hybrid(
    stream: &TcpStream,
    reader: &mut BufReader<TcpStream>,
    hello: &net::pq_pair::Hello,
    peer_ip: Option<String>,
    ctx: &PairCtx,
) -> std::io::Result<()> {
    let responded = match ctx.issuer.lock() {
        Ok(iss) => {
            // A hello only for a link this machine has open: no session (and no signature) for
            // an unknown, used or expired one.
            if let Err(e) = iss.check_open(&hello.nonce, now_secs()) {
                return write_line(stream, &refusal_line(e)?);
            }
            let secret = iss.link_secret(&hello.nonce);
            net::pq_pair::respond(hello, &iss.public_hex(), &secret, |t| {
                iss.sign_transcript(t)
            })
        }
        Err(_) => return write_line(stream, &refusal_line(PairError::Unavailable)?),
    };
    let Ok((line, mut session)) = responded else {
        return write_line(stream, &refusal_line(PairError::Malformed)?);
    };
    write_line(stream, &line)?;
    let sealed = read_bounded_line(reader, MAX_SEALED_LINE)?;
    let Ok(request) = net::pq_pair::open_line(&mut session, sealed.trim()) else {
        return Ok(());
    };
    let reply = match std::str::from_utf8(&request) {
        Ok(text) if request.len() as u64 <= MAX_LINE => answer(text, &hello.nonce, peer_ip, ctx),
        _ => JoinReply::refuse(PairError::Malformed),
    };
    let json =
        zeroize::Zeroizing::new(serde_json::to_string(&reply).map_err(std::io::Error::other)?);
    let out = net::pq_pair::seal_line(&mut session, json.as_bytes())
        .map_err(|_| std::io::Error::other("pairing session closed"))?;
    write_line(stream, &out)
}

/// `bound_nonce` is the link nonce the hybrid session was bound to: a request for another link
/// is refused before anything is redeemed.
fn answer(line: &str, bound_nonce: &str, peer_ip: Option<String>, ctx: &PairCtx) -> JoinReply {
    let Ok(req) = serde_json::from_str::<JoinRequest>(line) else {
        return JoinReply::refuse(PairError::Malformed);
    };
    if !req.valid() {
        return JoinReply::refuse(PairError::Malformed);
    }
    let bound = decode_link(&req.link).is_ok_and(|(_, c, _)| c.nonce == bound_nonce);
    if !bound {
        return JoinReply::refuse(PairError::Malformed);
    }
    let Ok(me) = ctx.me.lock().map(|g| g.clone()) else {
        return JoinReply::refuse(PairError::Malformed);
    };
    if req.device_id == me.device_id {
        return JoinReply::refuse(PairError::SameDevice);
    }
    // Load before consuming the token, so a broken roster file never burns a link.
    let Ok(mut roster) = load_roster(&ctx.roster_path) else {
        return JoinReply::refuse(PairError::Malformed);
    };
    let redeemed = match ctx.issuer.lock() {
        Ok(mut iss) => iss.redeem(&req.link, now_secs()).map(|claim| {
            let proof = iss.sign_reply(&reply_bytes(
                &claim.nonce,
                &req.device_id,
                &me.device_id,
                &me.label,
                me.tier.as_deref(),
            ));
            (claim, proof)
        }),
        Err(_) => Err(PairError::Malformed),
    };
    let (claim, proof) = match redeemed {
        Ok(x) => x,
        Err(e) => return JoinReply::refuse(e),
    };
    let mut dev = FleetDevice {
        id: req.device_id.clone(),
        label: req.label.trim().to_string(),
        tier: req.tier.clone(),
        role: role_for(req.tier.as_deref()).to_string(),
        addr: peer_ip,
        paired_at: now_secs(),
        via: PairVia::Issued,
        device_link: None,
        code: Some(confirmation_code(
            &claim.nonce,
            &claim.issuer_pub,
            &req.device_id,
        )),
        device_address: None,
    };
    if let Some(hook) = &ctx.link_hook {
        let code = req.device_link.as_deref();
        record_paired_link(&mut dev, hook(code), code);
    }
    upsert(&mut roster, dev);
    // The roster file lives beside the issuer's; keep its own id/label.
    roster.device_id = me.device_id.clone();
    let _ = save_roster(&ctx.roster_path, &roster);
    JoinReply {
        ok: true,
        error: None,
        device_id: Some(me.device_id),
        label: Some(me.label),
        tier: me.tier,
        device_link: me.link_code,
        proof: Some(proof),
    }
}

/// Accept pairing connections until `stop(now)` says so. One connection at a time.
pub fn serve_pairing<F: Fn(u64) -> bool>(listener: TcpListener, ctx: Arc<PairCtx>, stop: F) {
    if listener.set_nonblocking(true).is_err() {
        return;
    }
    loop {
        if stop(now_secs()) {
            return;
        }
        match listener.accept() {
            Ok((s, peer)) => {
                if peer_allowed(peer.ip()) {
                    let _ = handle_conn(s, &ctx);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(150));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(150)),
        }
    }
}

/// Why joining failed. Shown in the wizard; `Unreachable` triggers the connectivity guidance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinError {
    /// The link itself is bad (offline check).
    Link(PairError),
    /// The issuer answered and refused.
    Refused(PairError),
    /// No address hint answered (the `ip:port`s tried).
    Unreachable(Vec<String>),
    /// Something answered but did not speak the pairing protocol.
    Protocol,
    /// L7-WP12: the answer was not signed by the link's pairing key, so the session may run
    /// through a machine in the middle. Nothing secret was sent.
    NotAuthentic,
}

/// A successful join: the issuer as recorded in the joiner's roster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinOutcome {
    pub device: FleetDevice,
    /// HUP-S8.1: the issuer's DeviceLink code, for core to verify and store.
    #[serde(skip)]
    pub peer_link_code: Option<String>,
    /// The six-digit code this screen shows; the other machine shows the same one.
    pub code: String,
}

/// L7-WP12: present `req` inside the hybrid session (see `net::pq_pair`). The request (which
/// carries the link) is sealed only after the issuer's transcript signature verifies.
fn exchange(
    addr: SocketAddr,
    req: &JoinRequest,
    claim: &PairClaim,
) -> Result<JoinReply, JoinError> {
    use net::pq_pair::PqPairError;
    let s = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
        .map_err(|_| JoinError::Unreachable(vec![addr.to_string()]))?;
    let _ = s.set_read_timeout(Some(IO_TIMEOUT));
    let _ = s.set_write_timeout(Some(IO_TIMEOUT));
    let mut secret = zeroize::Zeroizing::new([0u8; 32]);
    hex::decode_to_slice(&claim.k, secret.as_mut())
        .map_err(|_| JoinError::Link(PairError::Malformed))?;
    let (hs, msg1, hello) = net::pq_pair::start(&claim.nonce).map_err(|_| JoinError::Protocol)?;
    write_line(&s, &hello).map_err(|_| JoinError::Protocol)?;
    let mut reader = BufReader::new(&s);
    let line = read_bounded_line(&mut reader, MAX_LINE).map_err(|_| JoinError::Protocol)?;
    let line = line.trim();
    if line.starts_with('{') {
        // Refused before any session. A v1 issuer answers the hello line as a malformed request.
        let r: JoinReply = serde_json::from_str(line).map_err(|_| JoinError::Protocol)?;
        return match r.error {
            _ if r.ok => Err(JoinError::Protocol),
            None | Some(PairError::Malformed) => Ok(JoinReply::refuse(PairError::UpdateRequired)),
            Some(_) => Ok(r),
        };
    }
    let mut session = net::pq_pair::finish(
        hs,
        &claim.nonce,
        &claim.issuer_pub,
        &secret,
        &msg1,
        line,
        |t, sig| verify_transcript(&claim.issuer_pub, sig, t),
    )
    .map_err(|e| match e {
        PqPairError::NotAuthentic => JoinError::NotAuthentic,
        _ => JoinError::Protocol,
    })?;
    let json =
        zeroize::Zeroizing::new(serde_json::to_string(req).map_err(|_| JoinError::Protocol)?);
    let sealed =
        net::pq_pair::seal_line(&mut session, json.as_bytes()).map_err(|_| JoinError::Protocol)?;
    write_line(&s, &sealed).map_err(|_| JoinError::Protocol)?;
    let line = read_bounded_line(&mut reader, MAX_SEALED_LINE).map_err(|_| JoinError::Protocol)?;
    let reply =
        net::pq_pair::open_line(&mut session, line.trim()).map_err(|_| JoinError::Protocol)?;
    serde_json::from_slice(&reply).map_err(|_| JoinError::Protocol)
}

/// **Join** another machine's link: verify it offline, then present it at each hint in turn.
/// Only local-network hints are tried ([`hint_ip_allowed`]). Blocking (network): call off the
/// main thread.
pub fn join_link(link: &str, me: &DeviceSelf, now: u64) -> Result<JoinOutcome, JoinError> {
    join_link_with(link, me, now, &hint_ip_allowed)
}

/// [`join_link`] with the address rule given (tests run both ends on loopback).
pub fn join_link_with(
    link: &str,
    me: &DeviceSelf,
    now: u64,
    allowed: &dyn Fn(IpAddr) -> bool,
) -> Result<JoinOutcome, JoinError> {
    let claim = verify_link(link, now).map_err(JoinError::Link)?;
    let req = JoinRequest {
        v: PAIR_PROTOCOL,
        link: link.to_string(),
        device_id: me.device_id.clone(),
        label: me.label.clone(),
        tier: me.tier.clone(),
        device_link: me.link_code.clone(),
    };
    let mut tried = Vec::new();
    for hint in &claim.hints {
        let Ok(addr) = hint.parse::<SocketAddr>() else {
            continue;
        };
        if !allowed(addr.ip()) {
            continue;
        }
        match exchange(addr, &req, &claim) {
            Err(JoinError::Unreachable(_)) => tried.push(hint.clone()),
            Err(e) => return Err(e),
            Ok(reply) if reply.ok => {
                let (Some(id), Some(label)) = (reply.device_id, reply.label) else {
                    return Err(JoinError::Protocol);
                };
                if !id_ok(&id) || !label_ok(&label) || !tier_ok(&reply.tier) {
                    return Err(JoinError::Protocol);
                }
                // Only the holder of the link's pairing key can answer for it.
                let signed = reply_bytes(
                    &claim.nonce,
                    &me.device_id,
                    &id,
                    &label,
                    reply.tier.as_deref(),
                );
                let proven = reply
                    .proof
                    .as_deref()
                    .is_some_and(|p| verify_reply(&claim.issuer_pub, p, &signed));
                if !proven {
                    return Err(JoinError::Protocol);
                }
                let peer_link_code = reply.device_link.filter(|c| c.len() <= MAX_LINK_CODE);
                let code = confirmation_code(&claim.nonce, &claim.issuer_pub, &me.device_id);
                return Ok(JoinOutcome {
                    code: code.clone(),
                    device: FleetDevice {
                        role: role_for(reply.tier.as_deref()).to_string(),
                        id,
                        label,
                        tier: reply.tier,
                        addr: Some(addr.ip().to_string()),
                        paired_at: now,
                        via: PairVia::Joined,
                        device_link: None,
                        code: Some(code),
                        device_address: None,
                    },
                    peer_link_code,
                });
            }
            Ok(reply) => {
                return Err(JoinError::Refused(
                    reply.error.unwrap_or(PairError::Malformed),
                ))
            }
        }
    }
    Err(JoinError::Unreachable(tried))
}

/// The addresses this machine may be reached at: its primary LAN address, then tailnet IPv4s.
/// Deduped, in order; unparseable entries dropped.
pub fn candidate_ips(lan: Option<IpAddr>, tailnet: &[String]) -> Vec<IpAddr> {
    let mut ips: Vec<IpAddr> = Vec::new();
    for ip in lan
        .into_iter()
        .chain(tailnet.iter().filter_map(|s| s.parse::<IpAddr>().ok()))
    {
        if !ips.contains(&ip) {
            ips.push(ip);
        }
    }
    ips
}

/// `ip:port` hints, one per bound pairing address (L7-WP03: each address carries the port it is
/// actually bound on). Deduped, capped.
pub fn build_hints(bound: &[SocketAddr]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in bound {
        let h = a.to_string();
        if !out.contains(&h) && out.len() < crate::fleet_pairing::MAX_HINTS {
            out.push(h);
        }
    }
    out
}

/// The primary LAN address: the local end of a UDP "connect" (sends no packet).
pub(crate) fn primary_lan_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// L7-WP03: the pairing listeners that are bound, and whether any of them is not on the port asked.
pub(crate) struct BoundPairing {
    pub listeners: Vec<TcpListener>,
    pub addrs: Vec<SocketAddr>,
    /// `port` was taken on at least one address, so that address uses a port the OS picked.
    pub fallback: bool,
}

/// L7-WP03: one listener per address on `port`, or on a port the OS picks for an address where
/// `port` is taken. An unspecified address, or one [`peer_allowed`] would not answer, is never
/// bound; an address that cannot be bound (or made nonblocking) for another reason is skipped. Production passes only
/// `net::private_links::private_listen_addrs` output. Err when nothing could be bound.
pub(crate) fn bind_pairing_listeners(addrs: &[IpAddr], port: u16) -> Result<BoundPairing, String> {
    let mut b = BoundPairing {
        listeners: Vec::new(),
        addrs: Vec::new(),
        fallback: false,
    };
    for ip in addrs {
        if ip.is_unspecified() || !peer_allowed(*ip) {
            continue;
        }
        let l = match TcpListener::bind(SocketAddr::new(*ip, port)) {
            Ok(l) => l,
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && port != 0 => {
                match TcpListener::bind(SocketAddr::new(*ip, 0)) {
                    Ok(l) => {
                        b.fallback = true;
                        l
                    }
                    Err(_) => continue,
                }
            }
            Err(_) => continue,
        };
        let Ok(a) = l.local_addr() else {
            continue;
        };
        // L7-WP03e: configured here, before the address can be offered in a link; a socket that
        // cannot be made nonblocking is never offered (the serving thread used to do this after
        // its grace and drop the socket on failure, with the address possibly already offered).
        if l.set_nonblocking(true).is_err() {
            continue;
        }
        b.addrs.push(a);
        b.listeners.push(l);
    }
    if b.listeners.is_empty() {
        return Err(
            "This machine has no network address to pair on. Connect to a network \
                    (or Tailscale) and try again."
                .into(),
        );
    }
    Ok(b)
}

/// L7-WP03: the addresses in `wanted` (this machine's private addresses now) that no pairing
/// listener is bound on yet, in `wanted` order. A network that came up after the listener started
/// (the tailnet, a second LAN) shows up here.
pub(crate) fn unbound_pairing_addrs(bound: &[SocketAddr], wanted: &[IpAddr]) -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = Vec::new();
    for ip in wanted {
        if !bound.iter().any(|a| a.ip() == *ip) && !out.contains(ip) {
            out.push(*ip);
        }
    }
    out
}

/// L7-WP03: the bound pairing addresses that are still this machine's private addresses, in
/// `wanted` order (the order hints are tried). A listener on an address that went away stays bound
/// until the server closes, but is not offered.
pub(crate) fn live_pairing_addrs(bound: &[SocketAddr], wanted: &[IpAddr]) -> Vec<SocketAddr> {
    let mut out: Vec<SocketAddr> = Vec::new();
    for ip in wanted {
        for a in bound.iter().filter(|a| a.ip() == *ip) {
            if !out.contains(a) {
                out.push(*a);
            }
        }
    }
    out
}

/// L7-WP03: one pairing listener the server started, and whether its thread still runs (cleared
/// by the thread when it stops).
pub(crate) struct Listening {
    pub addr: SocketAddr,
    pub alive: Arc<AtomicBool>,
}

/// L7-WP03: drop listeners whose thread has stopped and return the addresses still listening. A
/// stopped listener's address is then bound again by the next rebind instead of being offered.
pub(crate) fn prune_listening(listening: &mut Vec<Listening>) -> Vec<SocketAddr> {
    listening.retain(|l| l.alive.load(Ordering::SeqCst));
    listening.iter().map(|l| l.addr).collect()
}

/// L7-WP03: listeners for the addresses in `wanted` that are not bound yet, on `port` (or a port
/// the OS picks where `port` is taken). None when there is no new address that could be bound.
pub(crate) fn rebind_pairing_listeners(
    bound: &[SocketAddr],
    wanted: &[IpAddr],
    port: u16,
) -> Option<BoundPairing> {
    let new = unbound_pairing_addrs(bound, wanted);
    if new.is_empty() {
        return None;
    }
    bind_pairing_listeners(&new, port).ok()
}

/// L7-WP03: one `fleet-pair` thread per bound listener, all sharing `ctx`; each stops once no link
/// is outstanding in `ctx.issuer`. `live` counts the running threads; each started listener is
/// recorded in `out` as it starts (so a later spawn failure keeps the record of earlier ones).
pub(crate) fn spawn_pairing_listeners(
    bound: BoundPairing,
    live: &Arc<AtomicUsize>,
    ctx: &Arc<PairCtx>,
    out: &mut Vec<Listening>,
) -> Result<(), String> {
    for (listener, addr) in bound.listeners.into_iter().zip(bound.addrs) {
        let alive = Arc::new(AtomicBool::new(true));
        let (n, c, a) = (live.clone(), ctx.clone(), alive.clone());
        n.fetch_add(1, Ordering::SeqCst);
        let spawned = std::thread::Builder::new()
            .name("fleet-pair".into())
            .spawn(move || {
                // Grace so the first link can be issued before the "none open" check.
                std::thread::sleep(Duration::from_millis(300));
                let iss = c.issuer.clone();
                let done = a.clone();
                serve_pairing(listener, c, |now| pairing_listener_done(&iss, &done, now));
                a.store(false, Ordering::SeqCst);
                n.fetch_sub(1, Ordering::SeqCst);
            });
        if let Err(e) = spawned {
            live.fetch_sub(1, Ordering::SeqCst);
            return Err(format!("pairing listener: {e}"));
        }
        out.push(Listening { addr, alive });
    }
    Ok(())
}

/// L7-WP03b: a pairing listener thread's stop check: stop once no link is outstanding. The
/// listener is marked stopped (`alive` cleared) inside the same issuer lock that decided it, so a
/// link issued under that lock ([`offer_on_running_server`]) never offers a listener that has
/// already decided to stop: either the check ran first and the listener reads as stopped (its
/// address is bound again), or the link was issued first and the check sees it outstanding.
pub(crate) fn pairing_listener_done(
    issuer: &Mutex<PairIssuer>,
    alive: &AtomicBool,
    now: u64,
) -> bool {
    let Ok(iss) = issuer.lock() else {
        alive.store(false, Ordering::SeqCst);
        return true;
    };
    let done = iss.outstanding(now) == 0;
    if done {
        alive.store(false, Ordering::SeqCst);
    }
    drop(iss);
    done
}

/// L7-WP03b: on a running pairing server, the addresses a new link offers: listeners whose thread
/// stopped are dropped, the addresses in `addrs` not listened on are bound and started, and the
/// result is the listening addresses that are still this machine's, in `addrs` order.
///
/// `_held` is the issuer's lock guard, and the caller issues the link before releasing it: no
/// listener can decide to stop between this choice and the issue ([`pairing_listener_done`]).
pub(crate) fn offer_on_running_server(
    _held: &PairIssuer,
    listening: &mut Vec<Listening>,
    live: &Arc<AtomicUsize>,
    ctx: &Arc<PairCtx>,
    addrs: &[IpAddr],
    port: u16,
) -> Result<Vec<SocketAddr>, String> {
    let now_listening = prune_listening(listening);
    if let Some(b) = rebind_pairing_listeners(&now_listening, addrs, port) {
        spawn_pairing_listeners(b, live, ctx, listening)?;
    }
    Ok(live_pairing_addrs(&prune_listening(listening), addrs))
}

/// The shared state of a new pairing server for this machine.
fn pair_ctx(
    app: &tauri::AppHandle,
    issuer: Arc<Mutex<PairIssuer>>,
    roster_path: PathBuf,
    me: &FleetSelf,
    link_code: Option<String>,
) -> Arc<PairCtx> {
    let app = app.clone();
    Arc::new(PairCtx {
        issuer,
        roster_path,
        me: Mutex::new(DeviceSelf {
            device_id: me.device_id.clone(),
            label: me.label.clone(),
            tier: me.tier.clone(),
            link_code,
        }),
        link_hook: Some(Arc::new(move |code: Option<&str>| {
            crate::device_link::store_paired_code(&app, code)
        })),
    })
}

/// Bind and start a pairing server on `addrs` at `port` ([`PAIRING_PORT`] in production) and
/// record it in `rt`. Returns the bound addresses and whether any of them fell back to a port the
/// OS picked.
fn start_pairing_server(
    rt: &mut Runtime,
    ctx: Arc<PairCtx>,
    addrs: &[IpAddr],
    port: u16,
) -> Result<(Vec<SocketAddr>, bool), String> {
    let b = bind_pairing_listeners(addrs, port)?;
    let live = Arc::new(AtomicUsize::new(0));
    let (offered, fallback) = (b.addrs.clone(), b.fallback);
    let mut listening = Vec::new();
    let spawned = spawn_pairing_listeners(b, &live, &ctx, &mut listening);
    // Recorded even when a later spawn failed, so the started listeners are known.
    rt.server = Some(PairServer {
        listening,
        live,
        ctx,
        advert_port: offered.first().map(|a| a.port()).unwrap_or(0),
    });
    spawned?;
    Ok((offered, fallback))
}

/// L7-WP05b: after a restart, listen again while a link this machine made is still open, so the
/// other machine can use it ("A restarts, B opens the link, A accepts", L7-WP02). `make_ctx` and
/// `addrs` are only asked for when a listener is needed. Returns whether one was started.
fn resume_pairing_server(
    rt: &mut Runtime,
    issuer: &Arc<Mutex<PairIssuer>>,
    now: u64,
    make_ctx: impl FnOnce() -> Arc<PairCtx>,
    addrs: impl FnOnce() -> Vec<IpAddr>,
    port: u16,
) -> Result<bool, String> {
    if rt
        .server
        .as_ref()
        .is_some_and(|s| s.live.load(Ordering::SeqCst) > 0)
    {
        return Ok(false);
    }
    let open = issuer
        .lock()
        .map(|i| i.outstanding(now) > 0)
        .map_err(|_| "pairing state unavailable".to_string())?;
    if !open {
        return Ok(false);
    }
    start_pairing_server(rt, make_ctx(), &addrs(), port)?;
    Ok(true)
}

/// L7-WP05b: the start-up step (called off the main thread by `lanes/l7/hooks.rs`). Reads the
/// pairing ledger first and touches the keychain only when it names an open link. The listener
/// binds the same private addresses and documented port a new link would.
pub(crate) fn resume_pairing_at_launch(app: &tauri::AppHandle) -> Result<bool, String> {
    let path = roster_path(app)?;
    let ledger = path.with_file_name(crate::fleet_pairing::LEDGER_FILE);
    let now = now_secs();
    if !crate::fleet_pairing::ledger_has_open_link(&ledger, now) {
        return Ok(false);
    }
    let (me, _) = self_view(app)?;
    let link_code = crate::device_link::own_link_code(app);
    let tailnet = crate::fleet_tailscale::tailnet_ipv4s(&crate::fleet_tailscale::detect_tailscale(
        app_data_dir(app).as_deref(),
    ));
    let mut rt = lock_rt()?;
    let issuer = issuer_for(&mut rt, &path);
    resume_pairing_server(
        &mut rt,
        &issuer,
        now,
        || pair_ctx(app, issuer.clone(), path.clone(), &me, link_code),
        || {
            crate::fleet::net::private_links::private_listen_addrs(
                crate::fleet::net::private_links::PrivateLinkPolicy::ALL,
                &candidate_ips(primary_lan_ip(), &tailnet),
            )
        },
        PAIRING_PORT,
    )
}

// ---- runtime state + commands ---------------------------------------------------------------

struct Runtime {
    /// L7-WP02: built on first use from the keychain and the ledger (see [`issuer_for`]).
    issuer: Option<Arc<Mutex<PairIssuer>>>,
    /// Random per-run mDNS instance id (not the roster id, so adverts are not linkable).
    instance_id: String,
    discovery: Option<Discovery>,
    /// The open pairing server.
    server: Option<PairServer>,
}

/// L7-WP03: the open pairing server: its listeners (including ones bound after a network came
/// up), how many listener threads still run, its shared state, and the port the discovery advert
/// names (the first address the latest link offered).
struct PairServer {
    listening: Vec<Listening>,
    live: Arc<AtomicUsize>,
    ctx: Arc<PairCtx>,
    advert_port: u16,
}

fn runtime() -> &'static Mutex<Runtime> {
    static RT: OnceLock<Mutex<Runtime>> = OnceLock::new();
    RT.get_or_init(|| {
        let mut r = [0u8; 8];
        rand::rngs::OsRng.fill_bytes(&mut r);
        Mutex::new(Runtime {
            issuer: None,
            instance_id: hex::encode(r),
            discovery: None,
            server: None,
        })
    })
}

fn lock_rt() -> Result<std::sync::MutexGuard<'static, Runtime>, String> {
    runtime()
        .lock()
        .map_err(|_| "fleet state unavailable".to_string())
}

/// L7-WP02: the pairing issuer for this run. The key comes from the keychain and the token sets
/// from `<app data>/fleet-pair-ledger.json`, so a link survives a restart and stays single use.
/// If the keychain cannot be used, an in-memory key for this run, which the pairing offer reports
/// (`ephemeralKey`), never silently: the second value is a warning naming the keychain error, for
/// the log. It never carries key material (the errors from `PairIssuer::from_keyring` are the
/// keychain's own message or a fixed text).
pub(crate) fn pairing_issuer(
    keyring: &dyn crate::custody::Keyring,
    ledger: &Path,
) -> (PairIssuer, Option<String>) {
    match PairIssuer::from_keyring(keyring, ledger) {
        Ok(i) => (i, None),
        Err(e) => (
            PairIssuer::new_random(),
            Some(format!(
                "{e}; pairing uses a key held in memory for this run, so open links stop working \
                 if Citrate Core restarts"
            )),
        ),
    }
}

fn issuer_for(rt: &mut Runtime, roster: &Path) -> Arc<Mutex<PairIssuer>> {
    rt.issuer
        .get_or_insert_with(|| {
            let ledger = roster.with_file_name(crate::fleet_pairing::LEDGER_FILE);
            let keyring = crate::custody::OsKeyring::legacy();
            let (issuer, warn) = pairing_issuer(&keyring, &ledger);
            if let Some(w) = warn {
                eprintln!("[fleet] pairing key: {w}");
            }
            Arc::new(Mutex::new(issuer))
        })
        .clone()
}

fn default_label() -> String {
    match std::env::consts::OS {
        "macos" => "This Mac".into(),
        "windows" => "This Windows PC".into(),
        "linux" => "This Linux machine".into(),
        _ => "This machine".into(),
    }
}

/// This machine in the wizard.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetSelf {
    pub device_id: String,
    pub label: String,
    pub tier: Option<String>,
    pub role: String,
}

/// What `fleet_probe` returns: this machine + its full tier report.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FleetProbe {
    pub device: FleetSelf,
    pub tier: crate::tier::TierReport,
}

/// The app data dir, for L7's `net/flags.json` (None when the OS gives no app data dir; the
/// flags then keep their defaults).
fn app_data_dir(app: &tauri::AppHandle) -> Option<PathBuf> {
    use tauri::Manager;
    app.path().app_data_dir().ok()
}

pub(crate) fn roster_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(ROSTER_FILE))
}

fn self_view(app: &tauri::AppHandle) -> Result<(FleetSelf, crate::tier::TierReport), String> {
    let roster = load_roster(&roster_path(app)?)?;
    let report = crate::tier::tier_recommend_sync(app.clone())?;
    let tier = Some(report.effective.id().to_string());
    Ok((
        FleetSelf {
            device_id: roster.device_id.clone(),
            label: roster.label.clone().unwrap_or_else(default_label),
            role: role_for(tier.as_deref()).to_string(),
            tier,
        },
        report,
    ))
}

fn ensure_roster_saved(path: &Path) -> Result<RosterFile, String> {
    let r = load_roster(path)?;
    if !path.exists() {
        save_roster(path, &r)?;
    }
    Ok(r)
}

fn advert_for(rt: &Runtime, me: &FleetSelf) -> Advert {
    Advert {
        id: rt.instance_id.clone(),
        label: me.label.clone(),
        tier: me.tier.clone(),
        role: me.role.clone(),
        port: rt.server.as_ref().map(|s| s.advert_port).unwrap_or(0),
    }
}

/// **Command — fleet_probe.** This machine: fleet id, label, tier report, role. Local only.
#[tauri::command]
pub async fn fleet_probe(app_h: tauri::AppHandle) -> Result<FleetProbe, String> {
    crate::blocking::off_main(move || fleet_probe_sync(app_h.clone())).await
}

pub fn fleet_probe_sync(app: tauri::AppHandle) -> Result<FleetProbe, String> {
    ensure_roster_saved(&roster_path(&app)?)?;
    let (device, tier) = self_view(&app)?;
    Ok(FleetProbe { device, tier })
}

/// **Command — fleet_set_label.** Name this machine (shown to the member's other machines).
#[tauri::command]
pub async fn fleet_set_label(app_h: tauri::AppHandle, label: String) -> Result<FleetSelf, String> {
    crate::blocking::off_main(move || fleet_set_label_sync(app_h.clone(), label)).await
}

pub fn fleet_set_label_sync(app: tauri::AppHandle, label: String) -> Result<FleetSelf, String> {
    if !label_ok(&label) {
        return Err(format!(
            "A name of 1 to {MAX_LABEL_LEN} characters, please."
        ));
    }
    let path = roster_path(&app)?;
    let mut r = load_roster(&path)?;
    r.label = Some(label.trim().to_string());
    save_roster(&path, &r)?;
    let (me, _) = self_view(&app)?;
    if let Ok(rt) = lock_rt() {
        if let Some(d) = &rt.discovery {
            d.set_advert(advert_for(&rt, &me));
        }
        if let Some(srv) = &rt.server {
            if let Ok(mut g) = srv.ctx.me.lock() {
                g.label = me.label.clone();
            }
        }
    }
    Ok(me)
}

/// **Command — fleet_roster.** The machines paired with this one (local record).
#[tauri::command]
pub async fn fleet_roster(app_h: tauri::AppHandle) -> Result<Vec<FleetDevice>, String> {
    crate::blocking::off_main(move || fleet_roster_sync(app_h.clone())).await
}

pub fn fleet_roster_sync(app: tauri::AppHandle) -> Result<Vec<FleetDevice>, String> {
    let mut d = load_roster(&roster_path(&app)?)?.devices;
    d.sort_by_key(|x| std::cmp::Reverse(x.paired_at));
    Ok(d)
}

/// Discovery on/off state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryState {
    pub enabled: bool,
}

/// **Command — fleet_discovery_set.** Turn opt-in mDNS discovery on or off.
#[tauri::command]
pub async fn fleet_discovery_set(
    app_h: tauri::AppHandle,
    enabled: bool,
) -> Result<DiscoveryState, String> {
    crate::blocking::off_main(move || fleet_discovery_set_sync(app_h.clone(), enabled)).await
}

pub fn fleet_discovery_set_sync(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<DiscoveryState, String> {
    if !enabled {
        let mut rt = lock_rt()?;
        if let Some(d) = rt.discovery.take() {
            d.stop();
        }
        return Ok(DiscoveryState { enabled: false });
    }
    let (me, _) = self_view(&app)?;
    let mut rt = lock_rt()?;
    if rt.discovery.is_none() {
        let advert = advert_for(&rt, &me);
        rt.discovery = Some(Discovery::start(advert)?);
    }
    Ok(DiscoveryState { enabled: true })
}

/// **Command — fleet_discovery_browse.** Ask the local network once and list what answered.
/// Errors when discovery is off (the member has not opted in).
#[tauri::command]
pub async fn fleet_discovery_browse() -> Result<Vec<Seen>, String> {
    crate::blocking::off_main(fleet_discovery_browse_sync).await
}

pub fn fleet_discovery_browse_sync() -> Result<Vec<Seen>, String> {
    {
        let rt = lock_rt()?;
        let d = rt
            .discovery
            .as_ref()
            .ok_or_else(|| "Discovery is off. Turn it on to look for your machines.".to_string())?;
        d.query()?;
    }
    std::thread::sleep(BROWSE_WAIT);
    let rt = lock_rt()?;
    Ok(rt.discovery.as_ref().map(|d| d.seen()).unwrap_or_default())
}

/// What `fleet_pair_create` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairOffer {
    pub link: String,
    pub qr: QrMatrix,
    pub expires_at: u64,
    pub hints: Vec<String>,
    /// For a machine without Citrate Core: the install page and its QR (S8.2 install link).
    pub install_url: String,
    pub install_qr: QrMatrix,
    /// Whether this machine's DeviceLink travels with the pairing (it is linked).
    pub carries_device_link: bool,
    /// L7-WP02: the pairing key is held in memory for this run only (the keychain could not be
    /// used), so this link stops working if Citrate Core restarts.
    pub ephemeral_key: bool,
    /// L7-WP02: this link could not be written to the pairing ledger, so it may stop working if
    /// Citrate Core restarts before it is used.
    pub ledger_unsaved: bool,
    /// L7-WP03: the pairing port asked for ([`PAIRING_PORT`]).
    pub port: u16,
    /// L7-WP03: that port was taken on some address, so that address uses a port the OS picked
    /// (its hint carries the real one).
    pub port_fallback: bool,
}

/// **Command — fleet_pair_create.** Open a pairing link (and QR). Starts the pairing listener
/// for as long as any link is open; it closes when the last link is used or expires.
#[tauri::command]
pub async fn fleet_pair_create(app_h: tauri::AppHandle) -> Result<PairOffer, String> {
    crate::blocking::off_main(move || fleet_pair_create_sync(app_h.clone())).await
}

pub fn fleet_pair_create_sync(app: tauri::AppHandle) -> Result<PairOffer, String> {
    let path = roster_path(&app)?;
    ensure_roster_saved(&path)?;
    let (me, _) = self_view(&app)?;
    // HUP-S8.1: this machine's link code (if linked) rides in the pairing reply.
    let link_code = crate::device_link::own_link_code(&app);
    let tailnet = crate::fleet_tailscale::tailnet_ipv4s(&crate::fleet_tailscale::detect_tailscale(
        app_data_dir(&app).as_deref(),
    ));
    let mut rt = lock_rt()?;
    let issuer = issuer_for(&mut rt, &path);
    // L7-WP03: private addresses only (LAN, tailnet), on the documented port. Read on every
    // link, so a network that came up since the listener started is bound and offered.
    let addrs = crate::fleet::net::private_links::private_listen_addrs(
        crate::fleet::net::private_links::PrivateLinkPolicy::ALL,
        &candidate_ips(primary_lan_ip(), &tailnet),
    );
    // The machine may have been linked since the listener started.
    if let Some(srv) = rt.server.as_ref() {
        if let Ok(mut g) = srv.ctx.me.lock() {
            g.link_code = link_code.clone();
        }
    }
    // L7-WP03b: the issuer lock is held from choosing the offered addresses until the link is
    // issued, so no listener can stop in between (see `pairing_listener_done`).
    let mut iss = issuer
        .lock()
        .map_err(|_| "pairing state unavailable".to_string())?;
    let (bound, fallback) = match rt.server.as_mut() {
        Some(srv) if srv.live.load(Ordering::SeqCst) > 0 => {
            // A listener whose thread stopped is dropped, so its address is bound again here.
            let offered = offer_on_running_server(
                &iss,
                &mut srv.listening,
                &srv.live,
                &srv.ctx,
                &addrs,
                PAIRING_PORT,
            )?;
            let fallback = offered.iter().any(|a| a.port() != PAIRING_PORT);
            srv.advert_port = offered.first().map(|a| a.port()).unwrap_or(0);
            (offered, fallback)
        }
        _ => start_pairing_server(
            &mut rt,
            pair_ctx(&app, issuer.clone(), path.clone(), &me, link_code.clone()),
            &addrs,
            PAIRING_PORT,
        )?,
    };
    let hints = build_hints(&bound);
    if hints.is_empty() {
        return Err(
            "This machine has no network address to pair on. Connect to a network \
                    (or Tailscale) and try again."
                .into(),
        );
    }
    let (claim, link, persistent, unrecorded) = {
        let (claim, link) = iss
            .issue(&me.label, me.tier.as_deref(), hints.clone(), now_secs())
            .map_err(|e| e.message().to_string())?;
        (claim, link, iss.persistent(), iss.last_issue_unrecorded())
    };
    drop(iss);
    if let Some(kind) = unrecorded {
        eprintln!("[fleet] pairing ledger: the new link could not be saved ({kind}); it may not survive a restart");
    }
    if let Some(d) = &rt.discovery {
        d.set_advert(advert_for(&rt, &me));
    }
    Ok(PairOffer {
        qr: qr_matrix(&link)?,
        link,
        expires_at: claim.expires_at,
        hints,
        install_url: INSTALL_URL.to_string(),
        install_qr: qr_matrix(INSTALL_URL)?,
        carries_device_link: link_code.is_some(),
        ephemeral_key: !persistent,
        ledger_unsaved: unrecorded.is_some(),
        port: PAIRING_PORT,
        port_fallback: fallback,
    })
}

/// What `fleet_pair_inspect` returns: the link's verified claim, and the six-digit code both
/// machines will show if THIS machine pairs with it. The joiner can compute the code before it
/// connects (it is derived from the link's nonce and issuer key and this machine's fleet id), so
/// the member can read it out and compare it the moment the other machine shows the new machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairInspect {
    #[serde(flatten)]
    pub claim: PairClaim,
    pub code: String,
}

/// The inspect answer for `claim` when this machine's fleet id is `joiner_id`.
pub fn pair_inspect(claim: PairClaim, joiner_id: &str) -> PairInspect {
    let code = confirmation_code(&claim.nonce, &claim.issuer_pub, joiner_id);
    PairInspect { claim, code }
}

/// **Command — fleet_pair_inspect.** Check a pasted/scanned link offline (signature, expiry), and
/// say which code pairing with it will show. Sends nothing.
#[tauri::command]
pub async fn fleet_pair_inspect(
    app_h: tauri::AppHandle,
    link: String,
) -> Result<PairInspect, String> {
    crate::blocking::off_main(move || fleet_pair_inspect_sync(app_h.clone(), link)).await
}

pub fn fleet_pair_inspect_sync(app: tauri::AppHandle, link: String) -> Result<PairInspect, String> {
    let claim = verify_link(link.trim(), now_secs()).map_err(|e| e.message().to_string())?;
    // The same fleet id `fleet_pair_join` presents (saved first, so the code cannot change).
    let roster = ensure_roster_saved(&roster_path(&app)?)?;
    Ok(pair_inspect(claim, &roster.device_id))
}

/// Remove machine `id` from a roster. False when it was not there.
pub fn forget(r: &mut RosterFile, id: &str) -> bool {
    let before = r.devices.len();
    r.devices.retain(|d| d.id != id);
    r.devices.len() != before
}

/// **Command — fleet_forget.** Remove a paired machine from this machine's record (for example
/// when the six-digit codes did not match). It changes nothing on the other machine and revokes
/// no device key; those are their own actions.
#[tauri::command]
pub async fn fleet_forget(app_h: tauri::AppHandle, id: String) -> Result<Vec<FleetDevice>, String> {
    crate::blocking::off_main(move || fleet_forget_sync(app_h.clone(), id)).await
}

pub fn fleet_forget_sync(app: tauri::AppHandle, id: String) -> Result<Vec<FleetDevice>, String> {
    let path = roster_path(&app)?;
    let mut r = load_roster(&path)?;
    if !forget(&mut r, id.trim()) {
        return Err("That machine is not in this machine's paired machines.".into());
    }
    save_roster(&path, &r)?;
    fleet_roster_sync(app)
}

/// What `fleet_pair_join` returns: success with the paired machine, or a typed failure the
/// wizard can act on (`unreachable` opens the connectivity step).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinResult {
    pub ok: bool,
    pub device: Option<FleetDevice>,
    /// `link` | `refused` | `unreachable` | `protocol`.
    pub error_kind: Option<String>,
    pub message: Option<String>,
    pub tried: Vec<String>,
}

pub fn join_result(r: Result<JoinOutcome, JoinError>) -> JoinResult {
    let fail = |kind: &str, msg: String, tried: Vec<String>| JoinResult {
        ok: false,
        device: None,
        error_kind: Some(kind.to_string()),
        message: Some(msg),
        tried,
    };
    match r {
        Ok(o) => JoinResult {
            ok: true,
            device: Some(o.device),
            error_kind: None,
            message: None,
            tried: Vec::new(),
        },
        Err(JoinError::Link(e)) => fail("link", e.message().into(), Vec::new()),
        Err(JoinError::Refused(e)) => fail("refused", e.message().into(), Vec::new()),
        Err(JoinError::Unreachable(t)) => fail(
            "unreachable",
            "The other machine could not be reached at any of its addresses.".into(),
            t,
        ),
        Err(JoinError::Protocol) => fail(
            "protocol",
            "Something answered, but it is not a Citrate Core pairing listener.".into(),
            Vec::new(),
        ),
        Err(JoinError::NotAuthentic) => fail(
            "protocol",
            "The answer did not come from the machine that made this link, so nothing was sent. Pair on your own network and make a new link.".into(),
            Vec::new(),
        ),
    }
}

/// **Command — fleet_pair_join.** Pair with another machine using its link. Records it locally.
#[tauri::command]
pub async fn fleet_pair_join(app_h: tauri::AppHandle, link: String) -> Result<JoinResult, String> {
    crate::blocking::off_main(move || fleet_pair_join_sync(app_h.clone(), link)).await
}

pub fn fleet_pair_join_sync(app: tauri::AppHandle, link: String) -> Result<JoinResult, String> {
    let path = roster_path(&app)?;
    let mut roster = ensure_roster_saved(&path)?;
    let (me, _) = self_view(&app)?;
    // A link this app minted is refused before any connection.
    let own_pub = {
        let path = roster_path(&app)?;
        let mut rt = lock_rt()?;
        let issuer = issuer_for(&mut rt, &path);
        drop(rt);
        issuer
            .lock()
            .map(|i| i.public_hex())
            .map_err(|_| "pairing state unavailable".to_string())?
    };
    if verify_link(link.trim(), now_secs()).is_ok_and(|c| c.issuer_pub == own_pub) {
        return Ok(join_result(Err(JoinError::Refused(PairError::SameDevice))));
    }
    let res = join_link(
        link.trim(),
        &DeviceSelf {
            device_id: me.device_id,
            label: me.label,
            tier: me.tier,
            link_code: crate::device_link::own_link_code(&app),
        },
        now_secs(),
    );
    let res = res.map(|mut o| {
        // HUP-S8.1: the issuer's link (if it is one of this member's devices) is verified + stored.
        let r = crate::device_link::store_paired_code(&app, o.peer_link_code.as_deref());
        record_paired_link(&mut o.device, r, o.peer_link_code.as_deref());
        o
    });
    if let Ok(o) = &res {
        upsert(&mut roster, o.device.clone());
        save_roster(&path, &roster)?;
    }
    Ok(join_result(res))
}

/// What `fleet_tailscale` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleView {
    pub report: TailscaleReport,
    pub guidance: Vec<GuidanceStep>,
    /// L7-WP06: where the report was read from (the LocalAPI, the CLI, or neither).
    pub via: crate::fleet_tailscale::TailscaleVia,
}

/// **Command — fleet_tailscale.** Read-only Tailscale status + guidance for the wizard's
/// reachability (`lan_peers` found by discovery; `unreachable` after a failed join).
#[tauri::command]
pub async fn fleet_tailscale(
    app_h: tauri::AppHandle,
    lan_peers: u32,
    unreachable: bool,
) -> Result<TailscaleView, String> {
    crate::blocking::off_main(move || {
        let (report, via) =
            crate::fleet_tailscale::detect_tailscale_via(app_data_dir(&app_h).as_deref());
        let guidance = crate::fleet_tailscale::guidance(
            &report,
            &Reach {
                lan_peers: lan_peers as usize,
                unreachable,
            },
        );
        Ok(TailscaleView {
            report,
            guidance,
            via,
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    include!("fleet_tests.rs");
}
