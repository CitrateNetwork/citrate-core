//! The live round view's two outside sources, each read and checked on its own (L8-WP12,
//! AR-E11.1, O-10): what the coordinator reports about a round, and what the chain records.
//!
//! **Data sources** (Rule 7):
//! - the coordinator's `GET /v1/rounds/{id}` (citrate-compute-pool
//!   `training-coordinator/src/fl_catalog.rs` `detail`, L8-WP20): `{"v":1,"chainId":N,
//!   "round":RoundCatalogEntry,"counts":{...},"issuedAt":N,"sig":"0x..."}`, signed by the network
//!   profile's `flCoordinator` operator key and pinned ML-DSA-65 key with the catalogue's hybrid
//!   rule (`fl_catalog::verify_signed`, both halves required).
//!   Its counts are what the coordinator reports, never a chain fact, and the view labels them
//!   "coordinator-reported";
//! - `FederatedRoundLedger.getRound(roundId)` on the profile's pinned ledger, read at one block
//!   (`contract_reader::view_call_at`) and decoded by `fl_frl`. The ring's state comes from this
//!   alone.
//!
//! A source that cannot be read or checked is an `Unknown` with the reason, never zeros, so the
//! view keeps the other source and says why this one is missing.
//!
//! **The command** (`fl_round_detail`, L8-WP12b): the round's entry from the coordinator's
//! signed list read now (`fl_together::read_active`; a round that list does not carry is
//! refused, and nothing else is read), then the coordinator's report about that entry's id at the
//! profile's coordinator URL, then `getRound(id)` on the ledger the active profile pins
//! (`flCodePins.FederatedRoundLedger`). The member's own timeline (`mine`) is the worker's events
//! for the round; the worker is not in this build (its supervisor is L8-WP06b), so `mine` is
//! empty until then. Reads only: no write, no key, no payout.
//!
//! **A round that left the list.** The list drops a round once its `closesAt` passes, and the
//! ledger accepts it only after the challenge window, so a joined round is usually delisted
//! before it is accepted. Each entry the command finds in the verified list is kept in
//! `<app data>/fl-together/seen-rounds.json` ([`SeenRounds`]: per network profile, at most
//! [`MAX_SEEN_ROUNDS`], owner-only); a round not in today's list (or when the list cannot be
//! read) is read from that entry, and the detail says `listed: false`. The entry was verified
//! when it was listed; the chain record is still checked against its cluster, ordinal and config.
//! The only write is that file.
//!
//! **Freshness.** A report older than `fl_catalog::MAX_AGE_SECS` or ahead of this computer's
//! clock by more than `fl_catalog::MAX_FUTURE_SECS` is refused. There is no replay floor: a
//! captured report shows counts at most that old, and the chain source is read fresh each time.

use serde::{Deserialize, Serialize};

use super::fl_catalog::{
    check_entry, verify_signed, CatalogueError, RoundCatalogEntry, MAX_AGE_SECS, MAX_FUTURE_SECS,
};
use super::fl_frl::{
    decode_get_round, get_round_calldata, hex0x, parse_b32, record_digest, FrlStatus,
};
use super::fl_together::TogetherRounds;
use super::fl_worker_events::WorkerEvent;

const DETAIL_VERSION: u64 = 1;

/// The coordinator's counts for one round (the `counts` object it signs).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WireCounts {
    jobs: u64,
    pending: u64,
    leased: u64,
    submitted: u64,
    quarantined: u64,
    verified: u64,
    rejected: u64,
    bundle_published: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct WireDetail {
    v: u64,
    chain_id: u64,
    round: RoundCatalogEntry,
    counts: WireCounts,
    issued_at: u64,
}

/// What the coordinator reports (lane L8 3.1 `RoundDetail.coordinator`), or why it is unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum CoordinatorReport {
    #[serde(rename_all = "camelCase")]
    Reported {
        leased: u64,
        submitted: u64,
        verified: u64,
        rejected: u64,
        bundle_published: bool,
        /// `issuedAt` of the signed report, Unix seconds.
        read_at: u64,
    },
    Unknown {
        unknown: String,
    },
}

/// What the chain records (lane L8 3.1 `RoundDetail.frl`), or why it is unknown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum ChainRecord {
    #[serde(rename_all = "camelCase")]
    Recorded {
        /// `absent`, `committed`, `accepted` or `rejected`. A successful challenge makes the
        /// ledger's record `rejected` at once, so the chain has no separate challenged state.
        status: &'static str,
        /// The block the record was read at.
        block: u64,
        /// The ledger's `deadline` block for a committed record (the end of its challenge window).
        #[serde(skip_serializing_if = "Option::is_none")]
        deadline_block: Option<u64>,
        /// The record digest, for an accepted record (what settlement anchors).
        #[serde(skip_serializing_if = "Option::is_none")]
        record_digest: Option<String>,
    },
    Unknown {
        unknown: String,
    },
}

fn detail_reason(e: &CatalogueError) -> String {
    match e {
        CatalogueError::BadSignature
        | CatalogueError::WrongSigner
        | CatalogueError::Unsigned
        | CatalogueError::PqUnsigned
        | CatalogueError::BadPqSignature => {
            "the coordinator's round report is not signed by Citrate's key for this network".into()
        }
        CatalogueError::BadOperator => {
            "this network's coordinator key is not a valid address".into()
        }
        CatalogueError::NoPqKey => {
            "this network's coordinator has no post-quantum key pinned yet, so its report is not trusted"
                .into()
        }
        CatalogueError::Stale => {
            "the coordinator's round report is out of date; check this computer's clock".into()
        }
        CatalogueError::FromFuture => {
            "the coordinator's round report is dated in the future; check this computer's clock"
                .into()
        }
        CatalogueError::OtherChain => {
            "the coordinator's round report is for another network".into()
        }
        CatalogueError::TooLarge => "the coordinator's round report is too large".into(),
        _ => "the coordinator's round report is not in the expected form".into(),
    }
}

fn check_detail(
    body: &[u8],
    operator: &str,
    operator_mldsa_pub: Option<&str>,
    chain_id: u64,
    round_id: &str,
    now: u64,
) -> Result<CoordinatorReport, CatalogueError> {
    let v = verify_signed(body, operator, operator_mldsa_pub)?;
    let wire: WireDetail =
        serde_json::from_value(v).map_err(|e| CatalogueError::Shape(e.to_string()))?;
    if wire.v != DETAIL_VERSION {
        return Err(CatalogueError::Version);
    }
    if wire.chain_id != chain_id {
        return Err(CatalogueError::OtherChain);
    }
    let mut round = wire.round;
    check_entry(&mut round).map_err(CatalogueError::Shape)?;
    if !round.round_id.eq_ignore_ascii_case(round_id) {
        return Err(CatalogueError::Shape(
            "the report is for another round".into(),
        ));
    }
    if wire.issued_at.saturating_add(MAX_AGE_SECS) < now {
        return Err(CatalogueError::Stale);
    }
    if wire.issued_at > now.saturating_add(MAX_FUTURE_SECS) {
        return Err(CatalogueError::FromFuture);
    }
    let c = wire.counts;
    Ok(CoordinatorReport::Reported {
        leased: c.leased,
        submitted: c.submitted,
        verified: c.verified,
        rejected: c.rejected,
        bundle_published: c.bundle_published,
        read_at: wire.issued_at,
    })
}

/// The coordinator's report for `round_id`: signed by `operator` and `operator_mldsa_pub` (both
/// halves) for `chain_id`, about that round, and fresh at `now` (Unix seconds). Anything else is
/// `Unknown` with the view's words.
pub fn coordinator_report(
    body: &[u8],
    operator: &str,
    operator_mldsa_pub: Option<&str>,
    chain_id: u64,
    round_id: &str,
    now: u64,
) -> CoordinatorReport {
    check_detail(body, operator, operator_mldsa_pub, chain_id, round_id, now).unwrap_or_else(|e| {
        CoordinatorReport::Unknown {
            unknown: detail_reason(&e),
        }
    })
}

/// The chain's record of `entry`'s round from the `getRound` answer `ret`, read at `block` on
/// the pinned ledger `ledger` of chain `chain_id`. A record for another cluster, ordinal or
/// config than the catalogue's round is `Unknown`, never shown as this round's.
pub fn chain_record(
    entry: &RoundCatalogEntry,
    chain_id: u64,
    ledger: &str,
    ret: &str,
    block: u64,
) -> ChainRecord {
    let unknown = |why: &str| ChainRecord::Unknown {
        unknown: why.to_string(),
    };
    let r = match decode_get_round(ret) {
        Ok(r) => r,
        Err(_) => return unknown("the round's chain record could not be read"),
    };
    let recorded = |status, deadline_block, record_digest| ChainRecord::Recorded {
        status,
        block,
        deadline_block,
        record_digest,
    };
    if r.status == FrlStatus::None {
        return recorded("absent", None, None);
    }
    let same = |want: &str, got: &[u8; 32]| parse_b32(want).is_some_and(|w| &w == got);
    if !same(&entry.frl_cluster_id, &r.cluster_id)
        || !same(&entry.config_hash, &r.config_hash)
        || entry.ordinal != r.ordinal
    {
        return unknown("the chain's record is for a different round than the coordinator lists");
    }
    match r.status {
        FrlStatus::Committed => recorded("committed", Some(r.deadline), None),
        FrlStatus::Rejected => recorded("rejected", None, None),
        FrlStatus::Accepted => match record_digest(chain_id, ledger, &entry.round_id, &r) {
            Ok(d) => recorded("accepted", None, Some(hex0x(&d))),
            Err(_) => unknown("the round's chain record could not be read"),
        },
        FrlStatus::None => recorded("absent", None, None),
    }
}

/// The coordinator's `GET {base}/v1/rounds/{id}`. A trait so the decision is testable offline.
pub trait DetailHttp {
    /// The body of a 2xx reply.
    fn get_detail(&self, base: &str, round_id: &str) -> Result<Vec<u8>, String>;
}

/// `getRound(id)` on the ledger, pinned to one block: `(0x return data, block)`.
pub trait LedgerRead {
    fn get_round(&self, ledger: &str, calldata: &[u8]) -> Result<(String, u64), String>;
}

/// One round as the live view shows it (lane L8 3.1 `RoundDetail`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundDetail {
    pub entry: RoundCatalogEntry,
    pub coordinator: CoordinatorReport,
    pub frl: ChainRecord,
    /// The worker's events for this round; empty while the worker is not in this build.
    pub mine: Vec<WorkerEvent>,
    /// The round is in the coordinator's list read now; false when the entry is the one this
    /// computer saw while it was listed (the round has closed, or the list could not be read).
    pub listed: bool,
}

/// What [`round_detail`] decides from.
pub struct DetailInputs<'a> {
    /// The coordinator's verified list, read now.
    pub rounds: TogetherRounds,
    /// The active profile's coordinator (URL and operator address).
    pub coordinator: &'a crate::network_profile::FlCoordinator,
    pub chain_id: u64,
    /// The pinned ledger address, or why there is none.
    pub ledger: Result<String, String>,
    /// The round the member asked about.
    pub round_id: &'a str,
    /// The entry this computer saw for `round_id` while it was listed ([`SeenRounds`]).
    pub seen: Option<RoundCatalogEntry>,
    pub now: u64,
    pub http: &'a dyn DetailHttp,
    pub ledger_read: &'a dyn LedgerRead,
}

/// The ledger the profile pins, from its `flCodePins`.
pub fn ledger_from_pins(pins: &[crate::network_profile::FlCodePin]) -> Result<String, String> {
    match pins.iter().find(|p| p.name == "FederatedRoundLedger") {
        Some(crate::network_profile::FlCodePin {
            address: Some(a), ..
        }) => Ok(a.to_ascii_lowercase()),
        Some(crate::network_profile::FlCodePin {
            pending: Some(why), ..
        }) => Err(format!(
            "This network's round ledger is not pinned yet ({why})."
        )),
        _ => Err("This network's round ledger is not pinned yet.".to_string()),
    }
}

/// The entry for `round_id`: from the list read now (`listed` true), else the entry this computer
/// saw while it was listed (`seen`, only when it is that round). Also used by `fl_adapter_fetch`.
pub fn resolve_entry(
    rounds: TogetherRounds,
    round_id: &str,
    seen: Option<RoundCatalogEntry>,
) -> Result<(RoundCatalogEntry, bool), String> {
    let same = |e: &RoundCatalogEntry| e.round_id.eq_ignore_ascii_case(round_id);
    let seen = seen.filter(|e| same(e));
    match rounds {
        TogetherRounds::Listed { rounds, .. } => match rounds.into_iter().find(|e| same(e)) {
            Some(e) => Ok((e, true)),
            None => seen
                .map(|e| (e, false))
                .ok_or_else(|| "That round is not in the coordinator's list.".to_string()),
        },
        TogetherRounds::NotPublished { reason } | TogetherRounds::NetworkNotReady { reason } => {
            seen.map(|e| (e, false))
                .ok_or_else(|| format!("No round is listed: {reason}"))
        }
        TogetherRounds::Unreachable { reason, .. } | TogetherRounds::NotTrusted { reason, .. } => {
            seen.map(|e| (e, false))
                .ok_or_else(|| format!("The round list could not be read: {reason}"))
        }
    }
}

/// The detail of one listed round: each outside source read and checked on its own.
pub fn round_detail(i: DetailInputs<'_>) -> Result<RoundDetail, String> {
    let (entry, listed) = resolve_entry(i.rounds, i.round_id, i.seen)?;
    let coordinator = match i.http.get_detail(&i.coordinator.url, &entry.round_id) {
        Ok(body) => coordinator_report(
            &body,
            &i.coordinator.operator_address,
            i.coordinator.operator_mldsa_pub.as_deref(),
            i.chain_id,
            &entry.round_id,
            i.now,
        ),
        Err(e) => CoordinatorReport::Unknown {
            unknown: format!("Coordinator not answering: {e}"),
        },
    };
    let frl = match i.ledger {
        Err(why) => ChainRecord::Unknown { unknown: why },
        Ok(ledger) => match get_round_calldata(&entry.round_id) {
            Err(_) => ChainRecord::Unknown {
                unknown: "the round's chain record could not be read".into(),
            },
            Ok(data) => match i.ledger_read.get_round(&ledger, &data) {
                Ok((ret, block)) => chain_record(&entry, i.chain_id, &ledger, &ret, block),
                Err(e) => ChainRecord::Unknown {
                    unknown: format!("The chain could not be read: {e}"),
                },
            },
        },
    };
    Ok(RoundDetail {
        entry,
        coordinator,
        frl,
        mine: Vec::new(),
        listed,
    })
}

/// The most entries [`SeenRounds`] keeps per network profile.
pub const MAX_SEEN_ROUNDS: usize = 64;
pub(crate) const SEEN_DIR: &str = "fl-together";
pub(crate) const SEEN_FILE: &str = "seen-rounds.json";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeenEntry {
    seen_at: u64,
    entry: RoundCatalogEntry,
}

/// The verified list entries this computer saw, per network profile:
/// `{"<profile>": {"<roundId>": {"seenAt": N, "entry": {...}}}}`.
pub struct SeenRounds {
    path: std::path::PathBuf,
}

type SeenMap = std::collections::BTreeMap<String, std::collections::BTreeMap<String, SeenEntry>>;

impl SeenRounds {
    pub fn new(path: std::path::PathBuf) -> Self {
        Self { path }
    }

    fn load(&self) -> SeenMap {
        std::fs::read(&self.path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// The entry seen for `round_id` on `profile`; none when the file is missing or unreadable.
    pub fn get(&self, profile: &str, round_id: &str) -> Option<RoundCatalogEntry> {
        self.load()
            .get(profile)?
            .get(&round_id.to_ascii_lowercase())
            .map(|s| s.entry.clone())
    }

    /// Keep `entry` for `profile`, seen at `now`; the least recently seen beyond
    /// [`MAX_SEEN_ROUNDS`] is dropped. Written atomically, owner-only.
    pub fn put(&self, profile: &str, entry: &RoundCatalogEntry, now: u64) -> Result<(), String> {
        let mut m = self.load();
        let rounds = m.entry(profile.to_string()).or_default();
        rounds.insert(
            entry.round_id.to_ascii_lowercase(),
            SeenEntry {
                seen_at: now,
                entry: entry.clone(),
            },
        );
        while rounds.len() > MAX_SEEN_ROUNDS {
            let oldest = rounds
                .iter()
                .min_by_key(|(id, s)| (s.seen_at, (*id).clone()))
                .map(|(id, _)| id.clone());
            match oldest {
                Some(id) => {
                    rounds.remove(&id);
                }
                None => break,
            }
        }
        let dir = self
            .path
            .parent()
            .ok_or("the seen-rounds file has no folder")?
            .to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(&m).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        {
            use std::io::Write;
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&tmp).map_err(|e| e.to_string())?;
            f.write_all(&bytes).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }
}

const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Production coordinator client: blocking ureq, no redirects, a short timeout, a capped body.
struct UreqDetailHttp;

impl DetailHttp for UreqDetailHttp {
    fn get_detail(&self, base: &str, round_id: &str) -> Result<Vec<u8>, String> {
        let url = format!("{}/v1/rounds/{round_id}", base.trim_end_matches('/'));
        let mut resp = ureq::get(&url)
            .config()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(FETCH_TIMEOUT))
            .build()
            .call()
            .map_err(|e| format!("could not reach the coordinator ({e})"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "the coordinator answered HTTP {}",
                resp.status().as_u16()
            ));
        }
        resp.body_mut()
            .with_config()
            .limit(super::fl_catalog::MAX_CATALOGUE_BYTES as u64 + 1)
            .read_to_vec()
            .map_err(|e| format!("could not read the coordinator's report ({e})"))
    }
}

/// Production ledger read: a view call on the network's RPC at one block.
pub(crate) struct RpcLedgerRead;

impl LedgerRead for RpcLedgerRead {
    fn get_round(&self, ledger: &str, calldata: &[u8]) -> Result<(String, u64), String> {
        crate::contract_reader::view_call_at(&crate::rpc::RpcClient::citrate(), ledger, calldata)
    }
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// **fl_round_detail**: one listed round's live view, each source checked on its own.
/// Data source: the coordinator's signed round list read now (fl_together), its signed
/// GET /v1/rounds/{id} report, and FederatedRoundLedger.getRound(id) on the active profile's
/// pinned ledger, read at one block over the network's RPC.
#[tauri::command]
pub async fn fl_round_detail(
    app: tauri::AppHandle,
    round_id: String,
) -> Result<RoundDetail, String> {
    use tauri::Manager;
    let seen_path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join(SEEN_DIR)
        .join(SEEN_FILE);
    tauri::async_runtime::spawn_blocking(move || {
        let rounds = super::fl_together::read_active(&app)?;
        let profile = crate::network_profile::active_id()
            .map_err(|e| e.to_string())?
            .to_string();
        let seen_file = SeenRounds::new(seen_path);
        let coordinator = crate::network_profile::active_fl_coordinator()?;
        let chain_id = crate::network_profile::active_ready()
            .map_err(|e| e.to_string())?
            .chain_id;
        let ledger = crate::network_profile::active()
            .map_err(|e| e.to_string())
            .and_then(|p| ledger_from_pins(&p.fl_code_pins));
        round_detail(DetailInputs {
            rounds,
            coordinator: &coordinator,
            chain_id,
            ledger,
            round_id: &round_id,
            seen: seen_file.get(&profile, &round_id),
            now: now_secs(),
            http: &UreqDetailHttp,
            ledger_read: &RpcLedgerRead,
        })
        .inspect(|d| {
            if d.listed {
                // Best effort: a failed write only means a later delisted read has no entry.
                let _ = seen_file.put(&profile, &d.entry, now_secs());
            }
        })
    })
    .await
    .map_err(|_| "the round read stopped unexpectedly".to_string())?
}

#[cfg(test)]
mod tests {
    include!("fl_round_detail_tests.rs");
}
