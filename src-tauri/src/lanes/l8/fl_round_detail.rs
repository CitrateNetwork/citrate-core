//! The live round view's two outside sources, each read and checked on its own (L8-WP12,
//! AR-E11.1, O-10): what the coordinator reports about a round, and what the chain records.
//!
//! **Data sources** (Rule 7):
//! - the coordinator's `GET /v1/rounds/{id}` (citrate-compute-pool
//!   `training-coordinator/src/fl_catalog.rs` `detail`, L8-WP20): `{"v":1,"chainId":N,
//!   "round":RoundCatalogEntry,"counts":{...},"issuedAt":N,"sig":"0x..."}`, signed by the network
//!   profile's `flCoordinator` operator key with the catalogue's rule (`fl_catalog::verify_signed`).
//!   Its counts are what the coordinator reports, never a chain fact, and the view labels them
//!   "coordinator-reported";
//! - `FederatedRoundLedger.getRound(roundId)` on the profile's pinned ledger, read at one block
//!   (`contract_reader::view_call_at`) and decoded by `fl_frl`. The ring's state comes from this
//!   alone.
//!
//! A source that cannot be read or checked is an `Unknown` with the reason, never zeros, so the
//! view keeps the other source and says why this one is missing. The member's own timeline
//! (`mine`, from the worker's events file) joins these in the `fl_round_detail` command with
//! the worker supervisor (WP06); until then nothing outside the tests calls this module, hence
//! the `dead_code` allowance below, which that slice removes.
//!
//! **Freshness.** A report older than `fl_catalog::MAX_AGE_SECS` or ahead of this computer's
//! clock by more than `fl_catalog::MAX_FUTURE_SECS` is refused. There is no replay floor: a
//! captured report shows counts at most that old, and the chain source is read fresh each time.

#![cfg_attr(not(test), allow(dead_code))]

use serde::{Deserialize, Serialize};

use super::fl_catalog::{
    check_entry, verify_signed, CatalogueError, RoundCatalogEntry, MAX_AGE_SECS, MAX_FUTURE_SECS,
};
use super::fl_frl::{decode_get_round, hex0x, parse_b32, record_digest, FrlStatus};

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
        CatalogueError::BadSignature | CatalogueError::WrongSigner | CatalogueError::Unsigned => {
            "the coordinator's round report is not signed by Citrate's key for this network".into()
        }
        CatalogueError::BadOperator => {
            "this network's coordinator key is not a valid address".into()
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
    chain_id: u64,
    round_id: &str,
    now: u64,
) -> Result<CoordinatorReport, CatalogueError> {
    let v = verify_signed(body, operator)?;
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

/// The coordinator's report for `round_id`: signed by `operator` for `chain_id`, about that
/// round, and fresh at `now` (Unix seconds). Anything else is `Unknown` with the view's words.
pub fn coordinator_report(
    body: &[u8],
    operator: &str,
    chain_id: u64,
    round_id: &str,
    now: u64,
) -> CoordinatorReport {
    check_detail(body, operator, chain_id, round_id, now).unwrap_or_else(|e| {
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

#[cfg(test)]
mod tests {
    include!("fl_round_detail_tests.rs");
}
