//! One nonce allocator per wallet (ADR-2026-11-27 amendment 2, D2 #13; owner rules O-7 and O-8 of
//! 2026-11-29). Every transaction core signs for a wallet takes its nonce from here, under one
//! lock held from the choice of the nonce until the signature exists, so no two signing paths
//! (the member's own approvals, the split prepare-then-send path, and later the budgeted-call
//! path) can sign two transactions at one nonce.
//!
//! A *hold* is `(wallet, nonce, path, record id)`. It is written and fsync'd before the signature
//! ([`Held::reserve`]), marked with the transaction hash once signed ([`Held::signed`]), and ends
//! only when a transaction at that nonce is final (the wallet's nonce at the latest final block
//! passed it) or when it is released because no node ever accepted the signed bytes
//! ([`Held::release`], O-7).
//!
//! The next nonce (O-7): the lowest nonce at or above both the wallet's nonce at the latest final
//! block and the node's pending nonce that no hold names. A released nonce below a held one is
//! therefore offered again, so the gap is filled by the wallet's next transaction; and a nonce the
//! node counts as pending that no hold explains (a send this allocator never saw) is never reused.
//!
//! Holds are kept per network, one section per genesis (block-0 hash), like
//! [`crate::submitted_log`]. A section of an earlier network is archived on open. The chain id is
//! the same across a genesis switch, so bytes signed there are valid here: an archived hold counts
//! as held only while its nonce is at or above the node's pending nonce on the current network,
//! and then the allocator offers only nonces above the highest such hold, and the wallet is not
//! settled for budgeted calls (X10 C4, 2026-11-30).
//!
//! On start, [`NonceAllocator::recover`] releases every hold whose transaction may never have been
//! sent (the caller answers that from the fsync'd submitted-transaction record, which every send
//! writes first). A hold record that cannot be read is set aside (never deleted) and the allocator
//! starts *uncertain*: the member path then gets its nonce with [`NonceChoice::confirm`] set (the
//! card shows the nonce for the member to confirm) and no wallet is settled for budgeted calls.
//! If the damaged file cannot be set aside, nothing can be reserved and nothing is signed.
//!
//! Data sources (Rule 7): the node's `eth_getTransactionCount` (pending and at the latest final
//! block) passed in by the caller, the hold file in the app data dir, and the caller's
//! submitted-transaction record for [`NonceAllocator::recover`]. Not wired into the ceremony in
//! this module; the caller is `SignatureCeremony::sign_consumed`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// The hold file's name in the app data dir.
pub const HOLDS_FILE: &str = "nonce-holds.json";

/// The hold file format this build reads and writes. Any other value is unreadable here.
const FORMAT: u32 = 1;

/// Which signing path holds a nonce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignPath {
    /// A transaction the member approved on a card (`approve_and_broadcast`, `approve_and_sign`).
    Member,
    /// A budgeted contract call (ADR-2026-11-27 B-3).
    Budgeted,
}

/// One held nonce.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Hold {
    pub path: SignPath,
    /// The ceremony id or budget decision record that took the nonce.
    pub record: String,
    /// The signed transaction's hash, once a signature exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_hash: Option<String>,
}

/// The nonce to sign at, from [`Held::next`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NonceChoice {
    pub nonce: u64,
    /// The hold record was damaged: the member confirms this nonce on the card before signing.
    pub confirm: bool,
}

/// Why no nonce is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NonceRefused {
    /// O-8: the page supplied another nonce than the next one; `expected` is the one to use.
    NotNext { expected: u64 },
    /// No signable nonce is left at or above the floor: the next one would be 2^64 - 1, which no
    /// transaction may carry (EIP-2681). A node or hold claiming it is refused, never looped on.
    Exhausted,
}

/// Holds per wallet (lower-case 0x address), then per nonce.
type Wallets = BTreeMap<String, BTreeMap<u64, Hold>>;

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct SectionDisk {
    genesis: String,
    #[serde(default)]
    wallets: Wallets,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct RecordDisk {
    format: u32,
    current: SectionDisk,
    #[serde(default)]
    previous_networks: Vec<SectionDisk>,
    #[serde(default)]
    uncertain: bool,
}

#[derive(Debug)]
struct State {
    genesis: String,
    current: Wallets,
    previous: BTreeMap<String, Wallets>,
    uncertain: bool,
}

impl State {
    fn to_disk(&self) -> RecordDisk {
        RecordDisk {
            format: FORMAT,
            current: SectionDisk {
                genesis: self.genesis.clone(),
                wallets: self.current.clone(),
            },
            previous_networks: self
                .previous
                .iter()
                .map(|(g, w)| SectionDisk {
                    genesis: g.clone(),
                    wallets: w.clone(),
                })
                .collect(),
            uncertain: self.uncertain,
        }
    }

    /// The highest archived nonce of `wallet` at or above `pending` (X10 C4), if any.
    fn archived_floor(&self, wallet: &str, pending: u64) -> Option<u64> {
        self.previous
            .values()
            .filter_map(|w| w.get(wallet))
            .flat_map(|holds| holds.keys().copied())
            .filter(|n| *n >= pending)
            .max()
    }
}

/// The per-wallet nonce allocator. `path` = None keeps holds in memory only (tests).
#[derive(Debug)]
pub struct NonceAllocator {
    path: Option<PathBuf>,
    state: Mutex<State>,
    /// Why nothing may be reserved: a damaged hold file could not be set aside.
    blocked: Option<String>,
}

impl NonceAllocator {
    /// Holds kept only as long as the process (tests).
    pub fn in_memory(genesis: &str) -> Self {
        NonceAllocator {
            path: None,
            state: Mutex::new(State {
                genesis: genesis.to_ascii_lowercase(),
                current: Wallets::new(),
                previous: BTreeMap::new(),
                uncertain: false,
            }),
            blocked: None,
        }
    }

    /// Load the holds at `path` for the network whose block-0 hash is `genesis`. A missing file is
    /// empty and certain. Every other network's section is archived. A file that cannot be read or
    /// parsed is renamed aside with a `.unreadable` suffix and the allocator starts uncertain.
    pub fn open(path: PathBuf, genesis: &str) -> Self {
        let genesis = genesis.to_ascii_lowercase();
        let mut blocked = None;
        let mut uncertain = false;
        let mut sections: BTreeMap<String, Wallets> = BTreeMap::new();
        match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            read => {
                let parsed = read
                    .ok()
                    .and_then(|b| serde_json::from_slice::<RecordDisk>(&b).ok())
                    .filter(|d| d.format == FORMAT);
                match parsed {
                    Some(d) => {
                        uncertain = d.uncertain;
                        for s in d.previous_networks.into_iter().chain([d.current]) {
                            sections.insert(s.genesis.to_ascii_lowercase(), s.wallets);
                        }
                    }
                    None => {
                        uncertain = true;
                        if let Err(e) = set_aside(&path) {
                            blocked = Some(format!(
                                "the nonce hold record is damaged and could not be set aside: {e}"
                            ));
                        }
                    }
                }
            }
        }
        let current = sections.remove(&genesis).unwrap_or_default();
        let alloc = NonceAllocator {
            path: Some(path),
            state: Mutex::new(State {
                genesis,
                current,
                previous: sections,
                uncertain,
            }),
            blocked,
        };
        if alloc.blocked.is_none() {
            let st = alloc.lock_state();
            if let Err(e) = alloc.persist(&st) {
                drop(st);
                return NonceAllocator {
                    blocked: Some(e),
                    ..alloc
                };
            }
        }
        alloc
    }

    /// Release every hold of the current network whose transaction may never have been sent.
    /// `may_have_sent(wallet, nonce, tx_hash)` answers from the submitted-transaction record; a
    /// hold with no hash had no signature recorded, and the caller still answers for it (a
    /// signature may exist that the crash did not let this file record). Call once on start,
    /// before the first [`Self::lock`].
    pub fn recover(
        &self,
        mut may_have_sent: impl FnMut(&str, u64, Option<&str>) -> bool,
    ) -> Result<usize, String> {
        let mut st = self.lock_state();
        let mut released = 0;
        for (wallet, holds) in st.current.iter_mut() {
            holds.retain(|n, h| {
                let keep = may_have_sent(wallet, *n, h.tx_hash.as_deref());
                released += usize::from(!keep);
                keep
            });
        }
        st.current.retain(|_, h| !h.is_empty());
        if released > 0 {
            self.persist(&st)?;
        }
        Ok(released)
    }

    /// Take the allocator's lock. Hold it from [`Held::next`] until the signature exists (and
    /// [`Held::signed`] is written) or the reservation is released.
    pub fn lock(&self) -> Held<'_> {
        Held {
            alloc: self,
            st: self.lock_state(),
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn persist(&self, st: &State) -> Result<(), String> {
        if let Some(why) = &self.blocked {
            return Err(why.clone());
        }
        match &self.path {
            None => Ok(()),
            Some(p) => write_atomic(p, &st.to_disk()).map_err(|e| e.to_string()),
        }
    }
}

/// The allocator under its lock.
pub struct Held<'a> {
    alloc: &'a NonceAllocator,
    st: MutexGuard<'a, State>,
}

impl Held<'_> {
    /// The nonce `wallet`'s next transaction signs at. `pending` is the node's pending nonce for
    /// the wallet and `final_nonce` its nonce at the latest final block. Holds below
    /// `final_nonce` are final and are dropped here (in memory; the next write persists it).
    /// Refused with [`NonceRefused::Exhausted`] when the answer would be 2^64 - 1; every step is
    /// checked, so the walk over the holds ends after at most one step per hold.
    pub fn next(
        &mut self,
        wallet: &str,
        pending: u64,
        final_nonce: u64,
    ) -> Result<NonceChoice, NonceRefused> {
        let wallet = wallet.to_ascii_lowercase();
        if let Some(holds) = self.st.current.get_mut(&wallet) {
            holds.retain(|n, _| *n >= final_nonce);
        }
        let mut n = pending.max(final_nonce);
        if let Some(floor) = self.st.archived_floor(&wallet, pending) {
            n = n.max(floor.checked_add(1).ok_or(NonceRefused::Exhausted)?);
        }
        if let Some(holds) = self.st.current.get(&wallet) {
            while holds.contains_key(&n) {
                n = n.checked_add(1).ok_or(NonceRefused::Exhausted)?;
            }
        }
        if n == u64::MAX {
            return Err(NonceRefused::Exhausted);
        }
        Ok(NonceChoice {
            nonce: n,
            confirm: self.st.uncertain,
        })
    }

    /// O-8: a nonce the requesting page supplies is signed only when it equals [`Self::next`];
    /// otherwise [`NonceRefused::NotNext`] names the nonce the page must use. Never overridden
    /// silently.
    pub fn check_supplied(
        &mut self,
        wallet: &str,
        supplied: u64,
        pending: u64,
        final_nonce: u64,
    ) -> Result<NonceChoice, NonceRefused> {
        let choice = self.next(wallet, pending, final_nonce)?;
        if choice.nonce == supplied {
            Ok(choice)
        } else {
            Err(NonceRefused::NotNext {
                expected: choice.nonce,
            })
        }
    }

    /// Hold `nonce` for `wallet`, durably, before anything is signed at it. A nonce already held
    /// is refused; so is any reservation when the record cannot be written (nothing is signed).
    pub fn reserve(
        &mut self,
        wallet: &str,
        nonce: u64,
        path: SignPath,
        record: &str,
    ) -> Result<(), String> {
        let wallet = wallet.to_ascii_lowercase();
        if self
            .st
            .current
            .get(&wallet)
            .is_some_and(|h| h.contains_key(&nonce))
        {
            return Err(format!("nonce {nonce} is already held for this wallet"));
        }
        self.st.current.entry(wallet.clone()).or_default().insert(
            nonce,
            Hold {
                path,
                record: record.to_string(),
                tx_hash: None,
            },
        );
        if let Err(e) = self.alloc.persist(&self.st) {
            self.drop_hold(&wallet, nonce);
            return Err(e);
        }
        Ok(())
    }

    /// Record the hash of the transaction signed at a held nonce.
    pub fn signed(&mut self, wallet: &str, nonce: u64, tx_hash: &str) -> Result<(), String> {
        let wallet = wallet.to_ascii_lowercase();
        let hold = self
            .st
            .current
            .get_mut(&wallet)
            .and_then(|h| h.get_mut(&nonce))
            .ok_or_else(|| format!("nonce {nonce} is not held for this wallet"))?;
        hold.tx_hash = Some(tx_hash.to_string());
        self.alloc.persist(&self.st)
    }

    /// O-7: end the hold on `nonce` because no node ever accepted a transaction signed at it (a
    /// signing that failed, a parked transaction that expired or was rejected, a send every node
    /// refused definitively). Returns whether a hold was released.
    pub fn release(&mut self, wallet: &str, nonce: u64) -> Result<bool, String> {
        let wallet = wallet.to_ascii_lowercase();
        if !self.drop_hold(&wallet, nonce) {
            return Ok(false);
        }
        self.alloc.persist(&self.st).map(|()| true)
    }

    /// D2 #13: no transaction of `wallet` is unsettled, so a budgeted call may be decided. False
    /// while uncertain, while any hold of the wallet is not final, while the node's pending nonce
    /// is ahead of the final one, or while an archived hold may still land (X10 C4).
    pub fn settled(&self, wallet: &str, pending: u64, final_nonce: u64) -> bool {
        let wallet = wallet.to_ascii_lowercase();
        !self.st.uncertain
            && pending == final_nonce
            && self.st.archived_floor(&wallet, pending).is_none()
            && self
                .st
                .current
                .get(&wallet)
                .is_none_or(|h| h.keys().all(|n| *n < final_nonce))
    }

    /// The holds of `wallet` on the current network (for the card and tests).
    pub fn holds(&self, wallet: &str) -> BTreeMap<u64, Hold> {
        self.st
            .current
            .get(&wallet.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    fn drop_hold(&mut self, wallet: &str, nonce: u64) -> bool {
        let Some(holds) = self.st.current.get_mut(wallet) else {
            return false;
        };
        let had = holds.remove(&nonce).is_some();
        if holds.is_empty() {
            self.st.current.remove(wallet);
        }
        had
    }
}

/// Rename a damaged file aside (`<name>.unreadable`, or `.unreadable.<n>` when taken).
fn set_aside(path: &Path) -> std::io::Result<()> {
    let base = path.as_os_str().to_string_lossy().to_string();
    let mut aside = PathBuf::from(format!("{base}.unreadable"));
    let mut i = 1;
    while aside.exists() {
        aside = PathBuf::from(format!("{base}.unreadable.{i}"));
        i += 1;
    }
    std::fs::rename(path, &aside)?;
    sync_parent(path)
}

/// Write `disk` to `path` atomically and durably: temp file, fsync, rename, fsync of the folder.
fn write_atomic(path: &Path, disk: &RecordDisk) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    crate::fsutil::ensure_private_dir(&dir)?;
    let tmp = dir.join(format!(".{HOLDS_FILE}.tmp-{}", std::process::id()));
    let body = serde_json::to_vec(disk).map_err(std::io::Error::other)?;
    {
        let mut f = crate::fsutil::create_secret_file(&tmp)?;
        f.write_all(&body)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    sync_parent(path)
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> std::io::Result<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    std::fs::File::open(dir.unwrap_or(Path::new(".")))?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent(path: &Path) -> std::io::Result<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    std::fs::metadata(dir.unwrap_or(Path::new("."))).map(|_| ())
}

#[cfg(test)]
mod tests {
    include!("nonce_alloc_tests.rs");
}
