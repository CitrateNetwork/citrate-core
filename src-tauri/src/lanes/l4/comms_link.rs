//! 0.6.0 L4-WP08a (planset v060 L4 section 4, AR-E5.3, F-14): **the group identity link.** A
//! member's wallet signs, once, a statement naming the wallet and this device's group (comms)
//! identity. Peers who receive it over their groups can then tie the comms address that sends
//! group messages to the wallet that holds the member's verified handles (`social.rs`, WP08b).
//!
//! **What is signed** (the text the owner approved, L4-Q2, 10_OWNER_QUESTIONS): [`link_statement`],
//! an EIP-191 `personal_sign` through the unchanged Signature Ceremony. Nothing here signs or holds
//! a key (Rule 3): the vault key signs at `ceremony.approve`. The statement moves nothing and is
//! not a transaction. Its `Chain: 40204` line is checked here, by the verifier; the ceremony's own
//! chain scope only reads `Chain ID:` lines, so it treats this text as not chain-bound.
//!
//! **The nonce carries the issue time**: `<issued_at_ms>.<32 lower-case hex>`. The issue time a
//! peer orders links by is therefore inside the signed text, and the payload's `issuedAtMs` must
//! equal it; an unsigned time could make a replay look newer.
//!
//! **Ingest** (a peer's payload, [`LinkStore::ingest`]) accepts only when, in this order: every
//! field is within its size bound; both addresses parse; the relay sender equals the payload's
//! comms address (the comms daemon authenticated the sender inside MLS); the chain is 40204; the
//! nonce parses and names the payload's issue time; the issue time is at most
//! [`FUTURE_BOUND_MS`] ahead of this device's clock; and the signature recovers, over the exact
//! statement, to the payload's wallet. Any failure is `Ok(false)` and nothing is stored (fail
//! closed: no handle). For one comms address the newest issue time wins; an older one is a
//! replay and refused; the same payload again is accepted and changes nothing.
//!
//! **Unlink** (L4-WP08d, owner-approved text, wording B): [`unlink_statement`], signed the same
//! way; a peer's verified unlink removes the link it ends and is kept as a tombstone
//! (`unlinked.json`), so a link issued at or before it is refused; a newer link is a re-link.
//! An unlink is issued no earlier than one millisecond after the link this device holds
//! ([`unlink_issue_time`], L4-WP08h), whatever the clock says when the member unlinks, so it is
//! never older than the link it ends. A peer whose own clock stepped back by more than
//! [`FUTURE_BOUND_MS`] since it took the link refuses the unlink until its clock catches up.
//! An unlink is accepted only from the group identity it names, and ends whatever link the peer
//! holds for that identity, also one that names another wallet (the peer may have missed a newer
//! link): the holder of the group identity may end any link for it.
//!
//! **Files** (owner-only `0600` in a `0700` folder, written atomically; not secret, but they say
//! which wallets this device has seen in its groups):
//!
//! ```text
//! <app data>/comms-link/own.json    this member's signed payload
//! <app data>/comms-link/peers.json  comms address -> the newest verified link, at most MAX_PEERS
//! ```
//!
//! A file that does not parse fails closed: nothing resolves from it, and ingest refuses to
//! overwrite it.
//!
//! **Flag** [`FLAG`] (`CITRATE_COMMS_LINK`), on unless set to an off word; off refuses every
//! command here, which is the behaviour before this WP (no link).
//!
//! Rule 7, data sources: the wallet address from the custody vault (`wallet::address`); the comms
//! address from the device identity (`comms::device_identity`); the signature from the ceremony;
//! a peer's payload from a group message whose sender the comms daemon authenticated (the caller
//! passes that sender). No network here.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::ceremony::{CeremonyView, IntentKind, SignatureCeremony, SignatureIntent};
use crate::comms::canonical_address;
use crate::custody::CustodyVault;
use crate::rpc::CITRATE_CHAIN_ID as CHAIN_ID;

/// The off switch: on unless set to an off word ([`super::groups_history::flag_on`]).
pub(crate) const FLAG: &str = "CITRATE_COMMS_LINK";
/// How far ahead of this device's clock a peer's issue time may be (the same bound the comms
/// daemon uses for signed names).
pub(crate) const FUTURE_BOUND_MS: u64 = 10 * 60 * 1000;
/// Peers kept; past it the oldest seen is dropped.
pub(crate) const MAX_PEERS: usize = 4096;
/// Open link ceremonies kept; past it the oldest is dropped.
pub(crate) const MAX_PENDING: usize = 8;
/// The longest nonce accepted (13 digits of milliseconds, a dot, 32 hex, with room).
pub(crate) const MAX_NONCE_LEN: usize = 64;
/// `0x` + 65 bytes as hex.
const SIG_HEX_LEN: usize = 132;
/// The longest address field accepted (`0x` + 40 hex, with surrounding space).
const MAX_ADDR_LEN: usize = 64;
const DIR: &str = "comms-link";
const OWN_FILE: &str = "own.json";
pub(crate) const PEERS_FILE: &str = "peers.json";
/// Verified unlinks: comms address -> the newest unlink's issue time (L4-WP08d tombstones).
pub(crate) const UNLINKED_FILE: &str = "unlinked.json";
/// The key in [`UNLINKED_FILE`] holding the newest issue time of a tombstone evicted past the cap
/// (L4-WP08f). Never a canonical address, so it never names a group identity.
const FLOOR_KEY: &str = "*";
/// This member's own signed unlink, shared instead of the link once signed.
pub(crate) const OWN_UNLINK_FILE: &str = "own-unlink.json";
/// Why an approval that finished after sign-out kept nothing.
const CLOSED: &str = "the request was closed by signing out; nothing was kept";
/// Shown in the ceremony as who is asking.
const ORIGIN: &str = "groups:identity-link";
/// L4-WP08e: left in `<app data>` (beside, not inside, the link folder that would not erase) when
/// a sign-out erase failed twice; taken at the next sign-in to show [`ERASE_FAILED_NOTICE`].
const ERASE_FAILED_FILE: &str = "comms-link-erase-failed.json";
/// L4-WP08e: the local error log, in the app log folder.
pub(crate) const ERASE_LOG_FILE: &str = "comms-link.log";
/// L4-WP08e: shown once at the next sign-in after a sign-out whose erase failed (at most 180
/// characters, so the inbox can carry it whole).
pub(crate) const ERASE_FAILED_NOTICE: &str = "When you last signed out, this device could not erase the group identity links it had verified. Sign out again to retry, or remove this app's local data.";

/// The statement the wallet signs (owner-approved text). Addresses are written canonical
/// (`0x` + 40 lower-case hex), so every device derives the same bytes.
pub(crate) fn link_statement(wallet: &str, comms: &str, chain_id: u64, nonce: &str) -> String {
    let w = canonical_address(wallet).unwrap_or_else(|| wallet.to_string());
    let c = canonical_address(comms).unwrap_or_else(|| comms.to_string());
    format!(
        "Citrate group identity link\nWallet: 0x{w}\nGroup identity: 0x{c}\nChain: {chain_id}\nNonce: {nonce}\n\nSigning lets your groups show your verified handles. It moves nothing and is shared only with your groups."
    )
}

/// The unlink statement (L4-WP08d; the owner picked wording B, OQ-1). Same field lines as
/// [`link_statement`]; the distinct first line keeps one signature from ever passing as the other.
pub(crate) fn unlink_statement(wallet: &str, comms: &str, chain_id: u64, nonce: &str) -> String {
    let w = canonical_address(wallet).unwrap_or_else(|| wallet.to_string());
    let c = canonical_address(comms).unwrap_or_else(|| comms.to_string());
    format!(
        "Citrate group identity unlink\nWallet: 0x{w}\nGroup identity: 0x{c}\nChain: {chain_id}\nNonce: {nonce}\n\nSigning ends the link between this wallet and this group identity. Your groups remove it and stop showing your verified handles for it. It moves nothing and is shared only with your groups."
    )
}

/// The payload shared to a member's groups (FROZEN shape, L4 section 3.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommsLinkPayload {
    pub wallet: String,
    pub comms: String,
    pub chain_id: u64,
    pub nonce: String,
    pub issued_at_ms: u64,
    pub signature: String,
}

/// What `comms_link_approve` returns (FROZEN shape). `anchored` is false until WP09.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommsLinkView {
    pub wallet: String,
    pub comms: String,
    pub anchored: bool,
}

/// A link this device verified: the payload plus when it was first seen here.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PeerLink {
    payload: CommsLinkPayload,
    seen_at_ms: u64,
}

/// The issue time a nonce names: `<digits>.<32 lower-case hex>`.
fn nonce_time(nonce: &str) -> Option<u64> {
    let (t, r) = nonce.split_once('.')?;
    let digits = !t.is_empty() && t.len() <= 16 && t.bytes().all(|b| b.is_ascii_digit());
    let random = r.len() == 32 && r.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !(digits && random) {
        return None;
    }
    t.parse().ok()
}

fn fresh_nonce(at_ms: u64) -> String {
    let mut r = [0u8; 16];
    OsRng.fill_bytes(&mut r);
    format!("{at_ms}.{}", hex::encode(r))
}

/// The checks of [`LinkStore::ingest`], before anything is read or stored. `Some((wallet, comms))`,
/// both canonical, when the payload verifies for `sender` at `now_ms`.
fn verify(sender: &str, p: &CommsLinkPayload, now_ms: u64) -> Option<(String, String)> {
    verify_as(link_statement, sender, p, now_ms)
}

/// [`verify`] for an unlink payload: the same checks over [`unlink_statement`].
fn verify_unlink(sender: &str, p: &CommsLinkPayload, now_ms: u64) -> Option<(String, String)> {
    verify_as(unlink_statement, sender, p, now_ms)
}

fn verify_as(
    statement: fn(&str, &str, u64, &str) -> String,
    sender: &str,
    p: &CommsLinkPayload,
    now_ms: u64,
) -> Option<(String, String)> {
    let sized = p.wallet.len() <= MAX_ADDR_LEN
        && p.comms.len() <= MAX_ADDR_LEN
        && sender.len() <= MAX_ADDR_LEN
        && p.nonce.len() <= MAX_NONCE_LEN
        && p.signature.len() <= SIG_HEX_LEN;
    if !sized {
        return None;
    }
    let wallet = canonical_address(&p.wallet)?;
    let comms = canonical_address(&p.comms)?;
    if canonical_address(sender)? != comms {
        return None;
    }
    if p.chain_id != CHAIN_ID {
        return None;
    }
    if nonce_time(&p.nonce)? != p.issued_at_ms {
        return None;
    }
    if p.issued_at_ms > now_ms.saturating_add(FUTURE_BOUND_MS) {
        return None;
    }
    let stmt = statement(&wallet, &comms, p.chain_id, &p.nonce);
    let recovered = crate::wallet::recover_personal_hex(stmt.as_bytes(), &p.signature).ok()?;
    (canonical_address(&recovered)? == wallet).then_some((wallet, comms))
}

/// One lock for every read-check-write of the link files in this process. `comms_link_ingest`
/// runs each call on the blocking pool, so two group messages can be handled at once; without it
/// both read the old map and the later write drops the other's link (or brings back an older one),
/// and both writers would race on the one temp file (review B1, citrate-security#213).
fn files_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the unlink tombstones refuse a link for `comms` issued at `at` (L4-WP08d/WP08f): at or
/// before its own tombstone; or, with no tombstone and no `held` link, at or before the floor of
/// evicted tombstones. The thread history keeps a peer's old link message, so an evicted tombstone
/// would otherwise let it back in on the next pass. The floor is reached only after more than the
/// cap of verified unlinks on this device; a first-seen link older than it fails closed (no handle).
fn refused_by_unlink(unlinked: &HashMap<String, u64>, comms: &str, at: u64, held: bool) -> bool {
    match unlinked.get(comms) {
        Some(t) => at <= *t,
        None => !held && unlinked.get(FLOOR_KEY).is_some_and(|f| at <= *f),
    }
}

/// The device-local link store.
pub(crate) struct LinkStore {
    dir: PathBuf,
    cap: usize,
}

impl LinkStore {
    pub(crate) fn new(dir: impl AsRef<Path>) -> Self {
        Self::with_cap(dir, MAX_PEERS)
    }

    pub(crate) fn with_cap(dir: impl AsRef<Path>, cap: usize) -> Self {
        LinkStore {
            dir: dir.as_ref().to_path_buf(),
            cap,
        }
    }

    fn read<T: for<'de> Deserialize<'de>>(&self, file: &str) -> Result<Option<T>, String> {
        match std::fs::read(self.dir.join(file)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| format!("the group identity link file {file} is damaged")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!(
                "the group identity link file {file} could not be read: {}",
                e.kind()
            )),
        }
    }

    fn write<T: Serialize>(&self, file: &str, v: &T) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| {
            format!(
                "the group identity link folder could not be created: {}",
                e.kind()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("the group identity link folder: {}", e.kind()))?;
        }
        let bytes = serde_json::to_vec(v).map_err(|e| e.to_string())?;
        crate::hermes_mcp::write_private(&self.dir.join(file), &bytes)
            .map_err(|e| format!("the group identity link could not be saved: {}", e.kind()))
    }

    fn peers(&self) -> Result<HashMap<String, PeerLink>, String> {
        Ok(self.read(PEERS_FILE)?.unwrap_or_default())
    }

    /// [`Self::ingest_in_session`] with a session that is always signed in (the store's rules
    /// without the session gate).
    #[cfg(test)]
    pub(crate) fn ingest(
        &self,
        sender: &str,
        payload: &CommsLinkPayload,
        now_ms: u64,
    ) -> Result<bool, String> {
        self.ingest_in_session(|| true, sender, payload, now_ms)
    }

    /// Accept a peer's link from the authenticated relay `sender` (module doc for the rules), only
    /// while `signed_in` says a Citrate session is signed in (L4-WP08e). The session is read after
    /// the files lock is taken, so an ingest that waited while sign-out erased never writes.
    pub(crate) fn ingest_in_session(
        &self,
        signed_in: impl Fn() -> bool,
        sender: &str,
        payload: &CommsLinkPayload,
        now_ms: u64,
    ) -> Result<bool, String> {
        let Some((_wallet, comms)) = verify(sender, payload, now_ms) else {
            return Ok(false);
        };
        let _held = files_lock();
        if !signed_in() {
            return Ok(false);
        }
        let mut peers = self.peers()?;
        // L4-WP08d: a link issued at or before a verified unlink for this group identity is refused.
        // L4-WP08f: so is one at or before the newest evicted tombstone, for an identity with no
        // tombstone and no held link (its tombstone may be the evicted one; fail closed).
        if refused_by_unlink(
            &self.unlinked()?,
            &comms,
            payload.issued_at_ms,
            peers.contains_key(&comms),
        ) {
            return Ok(false);
        }
        if let Some(have) = peers.get(&comms) {
            if have.payload == *payload {
                return Ok(true);
            }
            if payload.issued_at_ms <= have.payload.issued_at_ms {
                return Ok(false);
            }
        }
        peers.insert(
            comms,
            PeerLink {
                payload: payload.clone(),
                seen_at_ms: now_ms,
            },
        );
        while peers.len() > self.cap {
            let oldest = peers
                .iter()
                .min_by_key(|(k, v)| (v.seen_at_ms, (*k).clone()))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => peers.remove(&k),
                None => break,
            };
        }
        self.write(PEERS_FILE, &peers)?;
        Ok(true)
    }

    fn unlinked(&self) -> Result<HashMap<String, u64>, String> {
        Ok(self.read(UNLINKED_FILE)?.unwrap_or_default())
    }

    /// Accept a peer's signed unlink from the authenticated relay `sender` (L4-WP08d): the same
    /// checks as a link, over the unlink statement. It removes a held link issued at or before it
    /// and is kept as a tombstone, so such a link is refused afterwards; a newer link (a deliberate
    /// re-link) is accepted again. Tombstones are capped like peers; the newest evicted one's issue
    /// time is kept as a floor (L4-WP08f, [`refused_by_unlink`]).
    #[cfg(test)]
    pub(crate) fn ingest_unlink(
        &self,
        sender: &str,
        payload: &CommsLinkPayload,
        now_ms: u64,
    ) -> Result<bool, String> {
        self.ingest_unlink_in_session(|| true, sender, payload, now_ms)
    }

    /// [`Self::ingest_unlink`], only while `signed_in` (read under the files lock, L4-WP08e).
    pub(crate) fn ingest_unlink_in_session(
        &self,
        signed_in: impl Fn() -> bool,
        sender: &str,
        payload: &CommsLinkPayload,
        now_ms: u64,
    ) -> Result<bool, String> {
        let Some((_wallet, comms)) = verify_unlink(sender, payload, now_ms) else {
            return Ok(false);
        };
        let _held = files_lock();
        if !signed_in() {
            return Ok(false);
        }
        let mut peers = self.peers()?;
        let mut unlinked = self.unlinked()?;
        let newest = unlinked
            .get(&comms)
            .copied()
            .unwrap_or(0)
            .max(payload.issued_at_ms);
        unlinked.insert(comms.clone(), newest);
        while unlinked.keys().filter(|k| *k != FLOOR_KEY).count() > self.cap {
            let oldest = unlinked
                .iter()
                .filter(|(k, _)| *k != FLOOR_KEY)
                .min_by_key(|(k, t)| (**t, (*k).clone()))
                .map(|(k, t)| (k.clone(), *t));
            let Some((k, t)) = oldest else { break };
            unlinked.remove(&k);
            let floor = unlinked.get(FLOOR_KEY).copied().unwrap_or(0).max(t);
            unlinked.insert(FLOOR_KEY.to_string(), floor);
        }
        let drop_link = peers
            .get(&comms)
            .is_some_and(|have| have.payload.issued_at_ms <= newest);
        if drop_link {
            peers.remove(&comms);
            self.write(PEERS_FILE, &peers)?;
        }
        self.write(UNLINKED_FILE, &unlinked)?;
        Ok(true)
    }

    /// This member's own signed unlink, as stored.
    pub(crate) fn own_unlink(&self) -> Result<Option<CommsLinkPayload>, String> {
        let _held = files_lock();
        self.read(OWN_UNLINK_FILE)
    }

    /// Keep `payload` as this member's unlink and stop sharing the link it ends.
    /// The caller holds [`files_lock`].
    fn save_own_unlink_locked(&self, payload: &CommsLinkPayload) -> Result<(), String> {
        self.write(OWN_UNLINK_FILE, payload)?;
        match std::fs::remove_file(self.dir.join(OWN_FILE)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!(
                "the group identity link could not be removed: {}",
                e.kind()
            )),
        }
    }

    /// This member's unlink to share, only when it names this `wallet` and `comms` and verifies.
    pub(crate) fn export_unlink(
        &self,
        wallet: &str,
        comms: &str,
    ) -> Result<Option<CommsLinkPayload>, String> {
        let Some(p) = self.own_unlink()? else {
            return Ok(None);
        };
        let ok = match verify_unlink(comms, &p, p.issued_at_ms) {
            Some((w, _)) => Some(w) == canonical_address(wallet),
            None => false,
        };
        Ok(ok.then_some(p))
    }

    /// The wallet (canonical) a peer's comms address is linked to, if a verified link is held.
    /// A damaged file resolves nothing.
    pub(crate) fn wallet_for(&self, comms: &str) -> Option<String> {
        let comms = canonical_address(comms)?;
        let peers = {
            let _held = files_lock();
            self.peers().ok()?
        };
        canonical_address(&peers.get(&comms)?.payload.wallet)
    }

    /// A peer's stored link for `comms`: only a payload that passed [`Self::ingest`] (the wallet
    /// signature over the exact statement, the relay sender equal to the comms address) is held
    /// here. None when no link is held or the file is damaged (L4-WP09a, review B1).
    pub(crate) fn peer_link(&self, comms: &str) -> Option<CommsLinkPayload> {
        let comms = canonical_address(comms)?;
        let peers = {
            let _held = files_lock();
            self.peers().ok()?
        };
        Some(peers.get(&comms)?.payload.clone())
    }

    /// This member's own signed payload, as stored.
    pub(crate) fn own(&self) -> Result<Option<CommsLinkPayload>, String> {
        let _held = files_lock();
        self.read(OWN_FILE)
    }

    /// Keep `payload` as this member's own link.
    #[cfg(test)]
    fn save_own(&self, payload: &CommsLinkPayload) -> Result<(), String> {
        let _held = files_lock();
        self.save_own_locked(payload)
    }

    /// The caller holds [`files_lock`].
    fn save_own_locked(&self, payload: &CommsLinkPayload) -> Result<(), String> {
        self.write(OWN_FILE, payload)?;
        // A re-link replaces an earlier unlink of this member's (L4-WP08d).
        match std::fs::remove_file(self.dir.join(OWN_UNLINK_FILE)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!(
                "the earlier group identity unlink could not be removed: {}",
                e.kind()
            )),
        }
    }

    /// This member's payload to share, only when it names this `wallet` and this `comms` identity
    /// and still verifies (a wallet or identity changed since it was signed exports nothing).
    pub(crate) fn export(
        &self,
        wallet: &str,
        comms: &str,
    ) -> Result<Option<CommsLinkPayload>, String> {
        let Some(p) = self.own()? else {
            return Ok(None);
        };
        let ok = match verify(comms, &p, p.issued_at_ms) {
            Some((w, _)) => Some(w) == canonical_address(wallet),
            None => false,
        };
        Ok(ok.then_some(p))
    }

    /// Sign-out (L4-WP08c, review S4): remove this member's link and every peer link this device
    /// verified, so nothing here says which wallets were seen in the member's groups. A damaged
    /// file is removed too; a device that never linked has nothing to remove.
    #[cfg(test)]
    pub(crate) fn erase(&self) -> Result<(), String> {
        let _held = files_lock();
        self.erase_locked(&mut remove_file)
    }

    /// Sign-out: close every open request and erase, under one [`files_lock`], so an approval
    /// that was signing meanwhile finds its request closed and keeps nothing (review N1, WP08c).
    #[cfg(test)]
    pub(crate) fn erase_signed_out(&self, pending: &PendingLinks) -> Result<(), String> {
        self.erase_signed_out_with(pending, &mut remove_file)
    }

    /// [`Self::erase_signed_out`] with the file remover given; a failed erase is retried once,
    /// still under the lock (L4-WP08e).
    pub(crate) fn erase_signed_out_with(
        &self,
        pending: &PendingLinks,
        remove: &mut dyn FnMut(&Path) -> std::io::Result<()>,
    ) -> Result<(), String> {
        let _held = files_lock();
        pending.clear();
        match self.erase_locked(remove) {
            Ok(()) => Ok(()),
            Err(_) => self.erase_locked(remove),
        }
    }

    fn erase_locked(
        &self,
        remove: &mut dyn FnMut(&Path) -> std::io::Result<()>,
    ) -> Result<(), String> {
        for name in [OWN_FILE, PEERS_FILE, UNLINKED_FILE, OWN_UNLINK_FILE] {
            match remove(&self.dir.join(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(format!(
                        "the group identity links could not be erased: {}",
                        e.kind()
                    ))
                }
            }
        }
        Ok(())
    }

    /// Stop sharing this member's link (peers keep what they already verified).
    pub(crate) fn forget_own(&self) -> Result<(), String> {
        let _held = files_lock();
        match std::fs::remove_file(self.dir.join(OWN_FILE)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!(
                "the group identity link could not be removed: {}",
                e.kind()
            )),
        }
    }
}

/// One open link ceremony: what the statement named.
#[derive(Clone)]
struct PendingLink {
    wallet: String,
    comms: String,
    nonce: String,
    issued_at_ms: u64,
    /// An unlink request (L4-WP08d), not a link.
    unlink: bool,
}

/// Open link ceremonies by ceremony id, at most [`MAX_PENDING`].
#[derive(Default)]
pub(crate) struct PendingLinks(Mutex<Vec<(String, PendingLink)>>);

impl PendingLinks {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(String, PendingLink)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.lock().len()
    }
    fn get(&self, id: &str) -> Option<PendingLink> {
        self.lock()
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, v)| v.clone())
    }
    /// Remove an open request; whether it was still open.
    pub(crate) fn take(&self, id: &str) -> bool {
        let mut open = self.lock();
        let before = open.len();
        open.retain(|(k, _)| k != id);
        open.len() != before
    }
    /// Drop every open request (sign-out): a request opened before sign-out must not be approved
    /// after it.
    fn clear(&self) {
        self.lock().clear();
    }
    /// The whole statement an open request asks the wallet to sign (L4-WP08c, review N1: the
    /// approval card previews only its first 120 characters). None once approved or unknown.
    pub(crate) fn statement(&self, id: &str) -> Option<String> {
        self.get(id).map(|p| statement_of(&p))
    }
}

fn statement_of(p: &PendingLink) -> String {
    if p.unlink {
        unlink_statement(&p.wallet, &p.comms, CHAIN_ID, &p.nonce)
    } else {
        link_statement(&p.wallet, &p.comms, CHAIN_ID, &p.nonce)
    }
}

/// Open the ceremony for the link statement. Signs nothing, stores nothing.
pub(crate) fn request_link(
    ceremony: &SignatureCeremony,
    pending: &PendingLinks,
    wallet: &str,
    comms: &str,
    now_ms: u64,
) -> Result<CeremonyView, String> {
    request_with(ceremony, pending, wallet, comms, now_ms, false)
}

/// The issue time of an unlink that ends this device's own link (L4-WP08h): the clock, but never
/// earlier than one millisecond after that link's own issue time. The time is inside the signed
/// nonce, so peers order the unlink after the link whatever this device's clock did in between.
pub(crate) fn unlink_issue_time(store: &LinkStore, now_ms: u64) -> Result<u64, String> {
    Ok(match store.own()? {
        Some(link) => now_ms.max(link.issued_at_ms.saturating_add(1)),
        None => now_ms,
    })
}

/// Open the ceremony for the unlink statement (L4-WP08d). Signs nothing, stores nothing.
pub(crate) fn request_unlink(
    ceremony: &SignatureCeremony,
    pending: &PendingLinks,
    wallet: &str,
    comms: &str,
    now_ms: u64,
) -> Result<CeremonyView, String> {
    request_with(ceremony, pending, wallet, comms, now_ms, true)
}

fn request_with(
    ceremony: &SignatureCeremony,
    pending: &PendingLinks,
    wallet: &str,
    comms: &str,
    now_ms: u64,
    unlink: bool,
) -> Result<CeremonyView, String> {
    let wallet = canonical_address(wallet).ok_or("the wallet address is not an address")?;
    let comms = canonical_address(comms).ok_or("the group identity is not an address")?;
    let p = PendingLink {
        wallet,
        comms,
        nonce: fresh_nonce(now_ms),
        issued_at_ms: now_ms,
        unlink,
    };
    let stmt = statement_of(&p);
    let view = ceremony.request(SignatureIntent {
        origin: ORIGIN.to_string(),
        kind: IntentKind::PersonalSign,
        chain_id: CHAIN_ID,
        raw: hex::encode(stmt.as_bytes()),
    });
    let mut open = pending.lock();
    open.push((view.id.clone(), p));
    let over = open.len().saturating_sub(MAX_PENDING);
    open.drain(..over);
    Ok(view)
}

/// The member approved: sign at the ceremony, check the signature recovers to the wallet the
/// statement names, and keep the payload as this member's link.
pub(crate) fn approve_link(
    ceremony: &SignatureCeremony,
    vault: &CustodyVault,
    pending: &PendingLinks,
    store: &LinkStore,
    id: &str,
    raw_ack: bool,
) -> Result<CommsLinkView, String> {
    let p = pending
        .get(id)
        .filter(|p| !p.unlink)
        .ok_or("no pending group identity link for that request")?;
    let sig = ceremony
        .approve(vault, id, raw_ack)
        .map_err(|e| e.to_string())?;
    let payload = CommsLinkPayload {
        wallet: crate::comms::wire_address(&p.wallet),
        comms: crate::comms::wire_address(&p.comms),
        chain_id: CHAIN_ID,
        nonce: p.nonce,
        issued_at_ms: p.issued_at_ms,
        signature: format!("0x{}", sig.sig_hex),
    };
    // Re-take the request under the files lock: a sign-out while the wallet was signing closed it.
    let _held = files_lock();
    let open = pending.take(id);
    if verify(&p.comms, &payload, p.issued_at_ms).is_none() {
        return Err("the wallet signature does not match the link statement".into());
    }
    if !open {
        return Err(CLOSED.into());
    }
    store.save_own_locked(&payload)?;
    Ok(CommsLinkView {
        wallet: payload.wallet,
        comms: payload.comms,
        anchored: false,
    })
}

/// The member approved an unlink (L4-WP08d): sign at the ceremony, check the signature recovers
/// to the wallet over the unlink statement, keep it to share, and stop sharing the link.
pub(crate) fn approve_unlink(
    ceremony: &SignatureCeremony,
    vault: &CustodyVault,
    pending: &PendingLinks,
    store: &LinkStore,
    id: &str,
    raw_ack: bool,
) -> Result<CommsLinkView, String> {
    let p = pending
        .get(id)
        .filter(|p| p.unlink)
        .ok_or("no pending group identity unlink for that request")?;
    let sig = ceremony
        .approve(vault, id, raw_ack)
        .map_err(|e| e.to_string())?;
    let payload = CommsLinkPayload {
        wallet: crate::comms::wire_address(&p.wallet),
        comms: crate::comms::wire_address(&p.comms),
        chain_id: CHAIN_ID,
        nonce: p.nonce,
        issued_at_ms: p.issued_at_ms,
        signature: format!("0x{}", sig.sig_hex),
    };
    let _held = files_lock();
    let open = pending.take(id);
    if verify_unlink(&p.comms, &payload, p.issued_at_ms).is_none() {
        return Err("the wallet signature does not match the unlink statement".into());
    }
    if !open {
        return Err(CLOSED.into());
    }
    store.save_own_unlink_locked(&payload)?;
    Ok(CommsLinkView {
        wallet: payload.wallet,
        comms: payload.comms,
        anchored: false,
    })
}

// ------------------------------------------------------------------------- sign-out erase

fn remove_file(p: &Path) -> std::io::Result<()> {
    std::fs::remove_file(p)
}

/// What the erase-failure record holds: when, and why (an I/O kind; never an address).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EraseFailed {
    failed_at_ms: u64,
    reason: String,
}

/// Sign-out (L4-WP08e, lead decision b): close every open request and erase the link files under
/// `<app data root>/comms-link`, retrying once. If it still fails, one line goes to the local
/// error log `log` (when the app log folder is known) and a record is left beside the folder so
/// the next sign-in shows [`ERASE_FAILED_NOTICE`]; the error is still returned. An erase that
/// works clears a record left by an earlier one.
pub(crate) fn erase_at_sign_out(
    root: &Path,
    log: Option<&Path>,
    pending: &PendingLinks,
    now_ms: u64,
    remove: &mut dyn FnMut(&Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let marker = root.join(ERASE_FAILED_FILE);
    match LinkStore::new(root.join(DIR)).erase_signed_out_with(pending, remove) {
        Ok(()) => {
            match std::fs::remove_file(&marker) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => eprintln!(
                    "comms-link: an earlier erase-failure record could not be removed: {}",
                    e.kind()
                ),
            }
            Ok(())
        }
        Err(err) => {
            record_erase_failure(&marker, log, now_ms, &err);
            Err(err)
        }
    }
}

fn record_erase_failure(marker: &Path, log: Option<&Path>, now_ms: u64, err: &str) {
    let line = format!("{now_ms} comms-link: sign-out erase failed after one retry: {err}\n");
    eprint!("{line}");
    if let Some(log) = log {
        if let Err(e) = append_line(log, &line) {
            eprintln!(
                "comms-link: the error log could not be written: {}",
                e.kind()
            );
        }
    }
    let record = EraseFailed {
        failed_at_ms: now_ms,
        reason: err.to_string(),
    };
    let saved = serde_json::to_vec(&record)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        .and_then(|bytes| {
            if let Some(parent) = marker.parent() {
                std::fs::create_dir_all(parent)?;
            }
            crate::hermes_mcp::write_private(marker, &bytes)
        });
    if let Err(e) = saved {
        eprintln!(
            "comms-link: the erase-failure record could not be saved: {}",
            e.kind()
        );
    }
}

/// Append one line to the owner-only local error log, creating it and its folder.
fn append_line(log: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(log)?.write_all(line.as_bytes())
}

/// The next sign-in (L4-WP08e): [`ERASE_FAILED_NOTICE`] when a sign-out erase failed, once (the
/// record is removed as it is read). A record that does not parse still shows the notice.
pub(crate) fn take_erase_notice(root: &Path) -> Option<String> {
    let marker = root.join(ERASE_FAILED_FILE);
    if !marker.exists() {
        return None;
    }
    if let Err(e) = std::fs::remove_file(&marker) {
        eprintln!(
            "comms-link: the erase-failure record could not be removed: {}",
            e.kind()
        );
    }
    Some(ERASE_FAILED_NOTICE.to_string())
}

// ------------------------------------------------------------------------------ commands

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn pending_links() -> &'static PendingLinks {
    static P: OnceLock<PendingLinks> = OnceLock::new();
    P.get_or_init(PendingLinks::default)
}

fn store_for(app: &tauri::AppHandle) -> Option<LinkStore> {
    if !super::groups_history::flag_on(std::env::var(FLAG).ok().as_deref()) {
        return None;
    }
    use tauri::Manager;
    let dir = app.path().app_data_dir().ok()?.join(DIR);
    Some(LinkStore::new(dir))
}

/// For `social.rs` (WP08b): the wallet (canonical) a peer's group identity is linked to on this
/// device, or `None` (no verified link, a damaged file, or the flag off).
pub(crate) fn linked_wallet(app: &tauri::AppHandle, comms: &str) -> Option<String> {
    store_for(app)?.wallet_for(comms)
}

/// For `social.rs` (WP08b): this member's own signed link as (comms, wallet), canonical, when it
/// still verifies; `None` otherwise or with the flag off.
pub(crate) fn own_link(app: &tauri::AppHandle) -> Option<(String, String)> {
    let p = store_for(app)?.own().ok()??;
    verify(&p.comms, &p, p.issued_at_ms).map(|(w, c)| (c, w))
}

/// Run `f` off the main thread with the store, refusing while [`FLAG`] is off.
fn with_store<T: Send + 'static>(
    app: tauri::AppHandle,
    f: impl FnOnce(&tauri::AppHandle, &LinkStore) -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, String>> {
    crate::blocking::off_main(move || {
        if !super::groups_history::flag_on(std::env::var(FLAG).ok().as_deref()) {
            return Err(format!(
                "the group identity link is off on this device ({FLAG})"
            ));
        }
        use tauri::Manager;
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join(DIR);
        f(&app, &LinkStore::new(dir))
    })
}

/// Whether a Citrate session is signed in now (L4-WP08e: link ingest only then). No auth state
/// reads as signed out.
fn signed_in(app: &tauri::AppHandle) -> bool {
    use tauri::Manager;
    let auth = app.try_state::<crate::oidc::AuthState>();
    auth.is_some_and(|a| a.0.status().signed_in)
}

/// This device's link store, or None while [`FLAG`] is off or the app data folder is unknown
/// (for the anchor read, L4-WP09a).
pub(crate) fn link_store_for(app: &tauri::AppHandle) -> Option<LinkStore> {
    if !super::groups_history::flag_on(std::env::var(FLAG).ok().as_deref()) {
        return None;
    }
    use tauri::Manager;
    Some(LinkStore::new(app.path().app_data_dir().ok()?.join(DIR)))
}

pub(crate) fn wallet_address(app: &tauri::AppHandle) -> Result<String, String> {
    use tauri::Manager;
    let custody = app
        .try_state::<crate::custody::CustodyState>()
        .ok_or("internal: managed state unavailable")?;
    crate::wallet::address(&custody.0)
        .map(|i| i.address)
        .map_err(|e| e.to_string())
}

/// **comms_link_request**: open the ceremony for "Link my group identity". Returns the
/// [`CeremonyView`] the approval card renders, never a signature.
/// Data source: the custody wallet address (`wallet::address`) and this device's comms identity
/// (`comms::device_identity`); the ceremony holds the request.
#[tauri::command]
pub async fn comms_link_request(app: tauri::AppHandle) -> Result<CeremonyView, String> {
    with_store(app, |app, _| {
        use tauri::Manager;
        let wallet = wallet_address(app)?;
        let comms = crate::comms::device_identity(app)?.address;
        let ceremony = app
            .try_state::<crate::ceremony::CeremonyState>()
            .ok_or("internal: managed state unavailable")?;
        request_link(&ceremony.0, pending_links(), &wallet, &comms, now_ms())
    })
    .await
}

/// **comms_link_approve**: the member approved ceremony `id`; the vault key signs there.
/// Data source: the Signature Ceremony's signature; writes `<app data>/comms-link/own.json`.
#[tauri::command]
pub async fn comms_link_approve(
    app: tauri::AppHandle,
    id: String,
    raw_ack: bool,
) -> Result<CommsLinkView, String> {
    with_store(app, move |app, store| {
        use tauri::Manager;
        let custody = app
            .try_state::<crate::custody::CustodyState>()
            .ok_or("internal: managed state unavailable")?;
        let ceremony = app
            .try_state::<crate::ceremony::CeremonyState>()
            .ok_or("internal: managed state unavailable")?;
        approve_link(
            &ceremony.0,
            &custody.0,
            pending_links(),
            store,
            &id,
            raw_ack,
        )
    })
    .await
}

/// **comms_link_export**: this member's payload to share with their groups, or null when there is
/// none for the current wallet and comms identity.
/// Data source: `<app data>/comms-link/own.json`, checked against the custody wallet address and
/// this device's comms identity.
#[tauri::command]
pub async fn comms_link_export(app: tauri::AppHandle) -> Result<Option<CommsLinkPayload>, String> {
    with_store(app, |app, store| {
        let wallet = wallet_address(app)?;
        let comms = crate::comms::device_identity(app)?.address;
        store.export(&wallet, &comms)
    })
    .await
}

/// **comms_link_ingest**: a peer's payload from a group message; `sender` is the comms address
/// the daemon authenticated for that message. Returns whether it was accepted.
/// Data source: the group message's payload and sender (comms daemon); `<app data>/comms-link/peers.json`.
#[tauri::command]
pub async fn comms_link_ingest(
    app: tauri::AppHandle,
    sender: String,
    payload: CommsLinkPayload,
) -> Result<bool, String> {
    with_store(app, move |app, store| {
        store.ingest_in_session(|| signed_in(app), &sender, &payload, now_ms())
    })
    .await
}

/// **comms_link_forget**: stop sharing this member's link from this device (peers keep what they
/// already verified; a signed revocation waits on owner-approved text).
/// Data source: removes `<app data>/comms-link/own.json`.
#[tauri::command]
pub async fn comms_link_forget(app: tauri::AppHandle) -> Result<(), String> {
    with_store(app, |_, store| store.forget_own()).await
}

/// **comms_unlink_request**: open the ceremony for "Unlink my group identity" (L4-WP08d).
/// Data source: the custody wallet address and this device's comms identity.
#[tauri::command]
pub async fn comms_unlink_request(app: tauri::AppHandle) -> Result<CeremonyView, String> {
    with_store(app, |app, store| {
        use tauri::Manager;
        let wallet = wallet_address(app)?;
        let comms = crate::comms::device_identity(app)?.address;
        let ceremony = app
            .try_state::<crate::ceremony::CeremonyState>()
            .ok_or("internal: managed state unavailable")?;
        // L4-WP08h: never issued earlier than the link it ends.
        let at = unlink_issue_time(store, now_ms())?;
        request_unlink(&ceremony.0, pending_links(), &wallet, &comms, at)
    })
    .await
}

/// **comms_unlink_approve**: the member approved unlink ceremony `id`; the vault key signs there.
/// Data source: the Signature Ceremony's signature; writes `own-unlink.json`, removes `own.json`.
#[tauri::command]
pub async fn comms_unlink_approve(
    app: tauri::AppHandle,
    id: String,
    raw_ack: bool,
) -> Result<CommsLinkView, String> {
    with_store(app, move |app, store| {
        use tauri::Manager;
        let custody = app
            .try_state::<crate::custody::CustodyState>()
            .ok_or("internal: managed state unavailable")?;
        let ceremony = app
            .try_state::<crate::ceremony::CeremonyState>()
            .ok_or("internal: managed state unavailable")?;
        approve_unlink(
            &ceremony.0,
            &custody.0,
            pending_links(),
            store,
            &id,
            raw_ack,
        )
    })
    .await
}

/// **comms_unlink_export**: this member's signed unlink to share with their groups, or null.
/// Data source: `own-unlink.json`, checked against the custody wallet and the comms identity.
#[tauri::command]
pub async fn comms_unlink_export(
    app: tauri::AppHandle,
) -> Result<Option<CommsLinkPayload>, String> {
    with_store(app, |app, store| {
        let wallet = wallet_address(app)?;
        let comms = crate::comms::device_identity(app)?.address;
        store.export_unlink(&wallet, &comms)
    })
    .await
}

/// **comms_unlink_ingest**: a peer's signed unlink from a group message; `sender` is the comms
/// address the daemon authenticated. Returns whether it verified.
/// Data source: the group message; `peers.json` and `unlinked.json`.
#[tauri::command]
pub async fn comms_unlink_ingest(
    app: tauri::AppHandle,
    sender: String,
    payload: CommsLinkPayload,
) -> Result<bool, String> {
    with_store(app, move |app, store| {
        store.ingest_unlink_in_session(|| signed_in(app), &sender, &payload, now_ms())
    })
    .await
}

/// **comms_link_statement**: the whole statement open request `id` asks the wallet to sign, shown
/// in full next to the approval card (whose preview is cut at 120 characters). None when the
/// request is unknown or finished. Signs nothing.
/// Data source: the open link request held here (wallet, group identity, chain, nonce).
#[tauri::command]
pub async fn comms_link_statement(
    app: tauri::AppHandle,
    id: String,
) -> Result<Option<String>, String> {
    with_store(app, move |_, _| Ok(pending_links().statement(&id))).await
}

/// **comms_link_erase**: on sign-out, remove this member's link and every peer link this device
/// verified. Runs with the flag off too, so files written before it was turned off still go. A
/// failure is retried once, then logged locally and noticed at the next sign-in (L4-WP08e).
/// Data source: removes `<app data>/comms-link/*.json`; on failure writes
/// `<app data>/comms-link-erase-failed.json` and a line in `<app log>/comms-link.log`.
#[tauri::command]
pub async fn comms_link_erase(app: tauri::AppHandle) -> Result<(), String> {
    crate::blocking::off_main(move || {
        use tauri::Manager;
        let root = app.path().app_data_dir().map_err(|e| e.to_string())?;
        let log = app
            .path()
            .app_log_dir()
            .ok()
            .map(|d| d.join(ERASE_LOG_FILE));
        erase_at_sign_out(
            &root,
            log.as_deref(),
            pending_links(),
            now_ms(),
            &mut remove_file,
        )
    })
    .await
}

/// **comms_link_erase_notice**: at sign-in, the notice that the last sign-out could not erase the
/// link files, once; null otherwise. Runs with the flag off too.
/// Data source: takes `<app data>/comms-link-erase-failed.json`.
#[tauri::command]
pub async fn comms_link_erase_notice(app: tauri::AppHandle) -> Result<Option<String>, String> {
    crate::blocking::off_main(move || {
        use tauri::Manager;
        let root = app.path().app_data_dir().map_err(|e| e.to_string())?;
        Ok(take_erase_notice(&root))
    })
    .await
}

#[cfg(test)]
#[path = "comms_link_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "comms_unlink_tests.rs"]
mod unlink_tests;

#[cfg(test)]
#[path = "comms_link_signout_tests.rs"]
mod signout_tests;

#[cfg(test)]
#[path = "comms_unlink_time_tests.rs"]
mod unlink_time_tests;
