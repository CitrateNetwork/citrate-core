//! A round's merged adapter, fetched only once the chain accepted the round (L8-WP14,
//! AR-E11.2, F-16 seam).
//!
//! **Data sources.** The round as the chain records it: `FederatedRoundLedger.getRound(roundId)`
//! (citrate-chain `contracts/src/FederatedRoundLedger.sol:378`, a view call on the network
//! profile's pinned ledger), and the merged adapter the coordinator serves at
//! `GET /v1/rounds/{id}/adapter` (citrate-compute-pool `training-coordinator/src/fl_catalog.rs`,
//! L8-WP20) with its headers `x-citrate-sha256` and `x-citrate-record-digest`. The coordinator
//! does not read the chain and does not claim to (its module header), so nothing it says is
//! trusted on its own: every check below is against the chain's record.
//!
//! **The accept rule.** An adapter reaches the agent's models only when all of these hold, in
//! this order, and the first that fails names the reason:
//! 1. the ledger's record for the round is `Accepted` (the challenge window closed with no
//!    successful challenge). Before that nothing is downloaded at all ([`plan_fetch`]);
//! 2. the record is the catalogue's round: same FRL cluster, ordinal and config hash;
//! 3. the coordinator's record digest equals the chain record's digest. This is the same
//!    predicate settlement uses before it pays (citrate-settlement
//!    `crates/settlement-core/src/fl_gate.rs` `settle_allowed`: Accepted, non-zero 32-byte digest,
//!    equal ignoring case and `0x`), so an adapter the member's agent loads is exactly the round
//!    settlement would settle. The chain's digest is computed from the `getRound` fields with
//!    the ledger's own formula (`fl_frl::record_digest`);
//! 4. the file is at most [`MAX_ADAPTER_BYTES`] (the coordinator's own cap), starts with the GGUF
//!    magic, and its SHA-256 is the record's `adapterHash`. The digest commits to `adapterHash`,
//!    so (3) and (4) together bind the bytes to the accepted record.
//!
//! **Storage.** The body is streamed into a temporary file beside the adapter store, hashed on
//! the way, and renamed to `<store>/<sha256>.gguf` (`fl_rounds::adapter_store_path`, where the
//! eval gate and the load path already look) only after every check passed. A refused body is
//! deleted, so no unverified byte is ever at a path the loader reads. Nothing here loads an
//! adapter: the eval gate (`fl_adapter_gate`, L5's intake) still decides that.
//!
//! The HTTP read, the `fl_adapter_fetch` command and the `fl://adapter-ready` offer to L5
//! (`lora_adapter_offer`, not on main yet) come next (WP14b); this slice is the verifier and the
//! store they call. Until then nothing outside the tests calls it, hence the `dead_code`
//! allowance below, which WP14b removes.

#![cfg_attr(not(test), allow(dead_code))]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use super::fl_catalog::RoundCatalogEntry;
use super::fl_frl::{decode_get_round, hex0x, parse_b32, record_digest, FrlStatus, B32};

/// Largest merged adapter accepted (the coordinator serves at most this, `MAX_ADAPTER_BYTES`).
pub const MAX_ADAPTER_BYTES: u64 = 1 << 30;
const GGUF_MAGIC: &[u8; 4] = b"GGUF";

/// Why no adapter is fetched or kept. Every variant leaves nothing at the store path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// The ledger address or round id is not well formed.
    BadInput(String),
    /// The chain's answer is not a `Round` (`fl_frl::decode_get_round`'s words).
    BadRecord(String),
    NotAccepted(FrlStatus),
    /// The chain's record is for another cluster, ordinal or config than the catalogue's round.
    OtherRound,
    /// The coordinator's record digest is not the chain record's.
    DigestMismatch,
    EmptyDigest,
    Malformed,
    /// The coordinator's stated adapter hash is not the chain record's.
    ServedHashMismatch,
    TooLarge,
    NotGguf,
    /// The bytes do not hash to the chain record's `adapterHash`.
    HashMismatch,
    Io(String),
}

impl FetchError {
    /// The words the round view shows.
    pub fn reason(&self) -> String {
        match self {
            Self::NotAccepted(FrlStatus::Rejected) => {
                "The round was rejected on chain, so its adapter is never used".into()
            }
            Self::NotAccepted(_) => "Waiting for the round to be accepted on chain".into(),
            Self::OtherRound => {
                "The chain's record is for a different round than the coordinator lists".into()
            }
            Self::DigestMismatch | Self::EmptyDigest | Self::Malformed => {
                "The coordinator's round record does not match the chain's".into()
            }
            Self::ServedHashMismatch | Self::HashMismatch => {
                "The downloaded adapter does not match the round recorded on chain".into()
            }
            Self::TooLarge => "The coordinator sent an adapter larger than any round makes".into(),
            Self::NotGguf => "The coordinator sent a file that is not an adapter".into(),
            Self::BadInput(_) | Self::BadRecord(_) => {
                "The round's chain record could not be read".into()
            }
            Self::Io(_) => "The adapter could not be saved on this computer".into(),
        }
    }
}

/// An adapter on disk whose bytes are the accepted round's (lane L8 3.1 `VerifiedAdapter`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedAdapter {
    pub round_id: String,
    pub path: String,
    /// 64 lowercase hex, no `0x` (the form the eval gate and the store use).
    pub sha256: String,
    pub base_model_sha256: String,
    pub record_digest: String,
    pub frl_accepted: bool,
}

/// What may be downloaded for an accepted round: built from the chain record before any byte is
/// read from the coordinator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchPlan {
    pub round_id: String,
    pub adapter_sha256: B32,
    pub record_digest: B32,
    pub base_model_sha256: String,
}

/// The settlement gate's predicate (`fl_gate::settle_allowed`): the record is Accepted, both
/// digests are 32 bytes of hex, the record's is not zero, and they are equal ignoring case and
/// `0x`. Refusals in the same order as settlement's.
pub fn accept_predicate(
    status: FrlStatus,
    record_digest: &str,
    served_digest: &str,
) -> Result<(), FetchError> {
    if status != FrlStatus::Accepted {
        return Err(FetchError::NotAccepted(status));
    }
    if served_digest.trim().is_empty() || record_digest.trim().is_empty() {
        return Err(FetchError::EmptyDigest);
    }
    let want = parse_b32(record_digest).ok_or(FetchError::Malformed)?;
    let got = parse_b32(served_digest).ok_or(FetchError::Malformed)?;
    if want == [0u8; 32] {
        return Err(FetchError::EmptyDigest);
    }
    if want != got {
        return Err(FetchError::DigestMismatch);
    }
    Ok(())
}

/// Decide from the chain record alone whether `entry`'s adapter may be downloaded. `ret` is the
/// `getRound(entry.roundId)` answer from the pinned ledger `ledger` on chain `chain_id`.
pub fn plan_fetch(
    entry: &RoundCatalogEntry,
    chain_id: u64,
    ledger: &str,
    ret: &str,
) -> Result<FetchPlan, FetchError> {
    let r = decode_get_round(ret).map_err(FetchError::BadRecord)?;
    if r.status != FrlStatus::Accepted {
        return Err(FetchError::NotAccepted(r.status));
    }
    let same = |want: &str, got: &B32| parse_b32(want).is_some_and(|w| &w == got);
    if !same(&entry.frl_cluster_id, &r.cluster_id)
        || !same(&entry.config_hash, &r.config_hash)
        || entry.ordinal != r.ordinal
    {
        return Err(FetchError::OtherRound);
    }
    if r.adapter_hash == [0u8; 32] {
        return Err(FetchError::BadRecord(
            "the record has no adapter hash".into(),
        ));
    }
    Ok(FetchPlan {
        round_id: entry.round_id.to_ascii_lowercase(),
        adapter_sha256: r.adapter_hash,
        record_digest: record_digest(chain_id, ledger, &entry.round_id, &r)
            .map_err(FetchError::BadInput)?,
        base_model_sha256: entry.base_model_sha256.to_ascii_lowercase(),
    })
}

/// Check the coordinator's headers against the plan before reading the body: its record digest
/// passes [`accept_predicate`] against the chain's, and its stated adapter hash is the record's.
pub fn check_served(
    plan: &FetchPlan,
    served_sha256: &str,
    served_record_digest: &str,
) -> Result<(), FetchError> {
    accept_predicate(
        FrlStatus::Accepted,
        &hex0x(&plan.record_digest),
        served_record_digest,
    )?;
    match parse_b32(served_sha256) {
        Some(s) if s == plan.adapter_sha256 => Ok(()),
        _ => Err(FetchError::ServedHashMismatch),
    }
}

fn io(e: std::io::Error) -> FetchError {
    FetchError::Io(e.to_string())
}

/// Stream `body` into `store` under the plan's adapter hash. At most [`MAX_ADAPTER_BYTES`] are
/// read; the file must start with the GGUF magic and hash to the chain record's `adapterHash`.
/// Anything else deletes the partial file and returns the reason.
pub fn store_adapter<R: Read>(
    plan: &FetchPlan,
    store: &Path,
    body: R,
) -> Result<VerifiedAdapter, FetchError> {
    store_adapter_capped(plan, store, body, MAX_ADAPTER_BYTES)
}

fn store_adapter_capped<R: Read>(
    plan: &FetchPlan,
    store: &Path,
    body: R,
    cap: u64,
) -> Result<VerifiedAdapter, FetchError> {
    std::fs::create_dir_all(store).map_err(io)?;
    let sha = hex::encode(plan.adapter_sha256);
    let mut nonce = [0u8; 8];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut nonce);
    let part = store.join(format!(".{sha}.{}.part", hex::encode(nonce)));
    let result = write_checked(plan, &part, body, cap).and_then(|()| {
        let dest: PathBuf = crate::fl_rounds::adapter_store_path(store, &sha);
        std::fs::rename(&part, &dest).map_err(io)?;
        Ok(dest)
    });
    match result {
        Ok(dest) => Ok(VerifiedAdapter {
            round_id: plan.round_id.clone(),
            path: dest.to_string_lossy().into_owned(),
            sha256: sha,
            base_model_sha256: plan.base_model_sha256.clone(),
            record_digest: hex0x(&plan.record_digest),
            frl_accepted: true,
        }),
        Err(e) => {
            // Best effort: the partial file is hidden and never at a path the loader reads.
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

fn write_checked<R: Read>(
    plan: &FetchPlan,
    part: &Path,
    body: R,
    cap: u64,
) -> Result<(), FetchError> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(part)
        .map_err(io)?;
    let mut limited = body.take(cap + 1);
    let mut h = Sha256::new();
    let mut head: Vec<u8> = Vec::with_capacity(4);
    let mut total: u64 = 0;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = limited.read(&mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > cap {
            return Err(FetchError::TooLarge);
        }
        if head.len() < 4 {
            let take = (4 - head.len()).min(n);
            head.extend_from_slice(&buf[..take]);
            if head.len() == 4 && head.as_slice() != GGUF_MAGIC {
                return Err(FetchError::NotGguf);
            }
        }
        h.update(&buf[..n]);
        f.write_all(&buf[..n]).map_err(io)?;
    }
    if head.as_slice() != GGUF_MAGIC {
        return Err(FetchError::NotGguf);
    }
    let got: B32 = h.finalize().into();
    if got != plan.adapter_sha256 {
        return Err(FetchError::HashMismatch);
    }
    f.sync_all().map_err(io)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    include!("fl_adapter_fetch_tests.rs");
}
