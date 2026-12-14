//! `FederatedRoundLedger` reads for Train together (L8-WP14, WP12): the round record as the chain
//! holds it, decoded strictly, and its record digest computed with the ledger's own formula.
//!
//! **Data source.** `FederatedRoundLedger.getRound(bytes32)` (citrate-chain
//! `contracts/src/FederatedRoundLedger.sol:378`), a view call on the network profile's pinned
//! ledger; the caller runs the call (`contract_reader::view_call_at`) and passes the `0x` answer.
//! `getRound` returns the `Round` struct inline (14 static words); the app's TypeScript reads the
//! same struct through viem (`src/fl/workMarketReads.ts`, `FRL_ABI`). `recordDigest(roundId)`
//! (`:387`) is recomputed here from those fields rather than called, so one read at one block
//! gives the record and its digest, and an unknown round (`recordDigest` reverts) is just status
//! `None`. Reads only: nothing here builds a transaction.

#![cfg_attr(not(test), allow(dead_code))]

use serde::Serialize;
use sha3::{Digest as _, Keccak256};

/// `getRound(bytes32)`.
pub const GET_ROUND_SELECTOR: [u8; 4] = [0xdd, 0x2b, 0xe6, 0x1d];
/// `getRound` returns the `Round` struct inline: 14 static words.
const ROUND_WORDS: usize = 14;

pub type B32 = [u8; 32];

/// `FederatedRoundLedger.Status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FrlStatus {
    /// No record: never committed.
    None,
    /// Committed; the challenge window is open or the round is not finalized yet.
    Committed,
    /// A fraud proof succeeded. Terminal.
    Rejected,
    /// The window closed with no successful challenge and the round was finalized. Terminal.
    Accepted,
}

/// The ledger's record of one round (`FederatedRoundLedger.Round`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrlRound {
    pub cluster_id: B32,
    pub ordinal: u64,
    pub config_hash: B32,
    pub participants_root: B32,
    pub participants: u16,
    pub n_values: u64,
    pub input_root: B32,
    pub output_root: B32,
    pub chunks: u32,
    pub adapter_hash: B32,
    pub deadline: u64,
    pub status: FrlStatus,
    pub fault: u8,
    pub fault_chunk: u32,
}

/// A 32-byte hex value, with or without `0x`, in either case.
pub fn parse_b32(s: &str) -> Option<B32> {
    let h = s.trim();
    let h = h
        .strip_prefix("0x")
        .or_else(|| h.strip_prefix("0X"))
        .unwrap_or(h);
    if h.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    hex::decode_to_slice(h, &mut out).ok()?;
    Some(out)
}

/// `0x` + 64 lowercase hex.
pub fn hex0x(b: &B32) -> String {
    format!("0x{}", hex::encode(b))
}

/// Calldata for `getRound(round_id)`.
pub fn get_round_calldata(round_id: &str) -> Result<Vec<u8>, String> {
    let id = parse_b32(round_id).ok_or_else(|| "the round id is not 0x + 64 hex".to_string())?;
    let mut data = GET_ROUND_SELECTOR.to_vec();
    data.extend_from_slice(&id);
    Ok(data)
}

/// A word that holds an unsigned integer of `bytes` bytes: every higher byte must be zero.
fn small(word: &[u8], bytes: usize, name: &str) -> Result<u64, String> {
    let (high, low) = word.split_at(32 - bytes);
    if high.iter().any(|b| *b != 0) {
        return Err(format!("{name} is out of range"));
    }
    Ok(low.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b)))
}

/// Decode the `0x` return data of `getRound`, strictly: exactly 14 words, every integer in its
/// type's range, the status and fault inside their enums.
pub fn decode_get_round(ret: &str) -> Result<FrlRound, String> {
    let h = ret
        .strip_prefix("0x")
        .ok_or_else(|| "the answer is not 0x hex".to_string())?;
    let raw = hex::decode(h).map_err(|_| "the answer is not 0x hex".to_string())?;
    if raw.len() != ROUND_WORDS * 32 {
        return Err(format!(
            "the answer is {} bytes, a round record is {}",
            raw.len(),
            ROUND_WORDS * 32
        ));
    }
    let w: Vec<&[u8]> = raw.chunks(32).collect();
    let b32 = |i: usize| -> B32 {
        let mut o = [0u8; 32];
        o.copy_from_slice(w[i]);
        o
    };
    let status = match small(w[11], 1, "status")? {
        0 => FrlStatus::None,
        1 => FrlStatus::Committed,
        2 => FrlStatus::Rejected,
        3 => FrlStatus::Accepted,
        n => return Err(format!("status {n} is not a ledger status")),
    };
    let fault = small(w[12], 1, "fault")?;
    if fault > 4 {
        return Err(format!("fault {fault} is not a ledger fault"));
    }
    Ok(FrlRound {
        cluster_id: b32(0),
        ordinal: small(w[1], 8, "ordinal")?,
        config_hash: b32(2),
        participants_root: b32(3),
        participants: small(w[4], 2, "participants")? as u16,
        n_values: small(w[5], 8, "nValues")?,
        input_root: b32(6),
        output_root: b32(7),
        chunks: small(w[8], 4, "chunks")? as u32,
        adapter_hash: b32(9),
        deadline: small(w[10], 8, "deadline")?,
        status,
        fault: fault as u8,
        fault_chunk: small(w[13], 4, "faultChunk")? as u32,
    })
}

fn word_u64(v: u64) -> B32 {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&v.to_be_bytes());
    w
}

/// The ledger's `recordDigest(roundId)` for `r`, on chain `chain_id` at ledger address `ledger`:
/// `keccak256(abi.encode(chainid, ledger, roundId, configHash, participantsRoot, inputRoot,
/// outputRoot, adapterHash, nValues, chunks, participants))`.
pub fn record_digest(
    chain_id: u64,
    ledger: &str,
    round_id: &str,
    r: &FrlRound,
) -> Result<B32, String> {
    let addr = ledger
        .trim()
        .strip_prefix("0x")
        .filter(|h| h.len() == 40)
        .and_then(|h| hex::decode(h).ok())
        .ok_or_else(|| "the ledger is not 0x + 40 hex".to_string())?;
    let id = parse_b32(round_id).ok_or_else(|| "the round id is not 0x + 64 hex".to_string())?;
    let mut ledger_word = [0u8; 32];
    ledger_word[12..].copy_from_slice(&addr);
    let mut h = Keccak256::new();
    for part in [
        &word_u64(chain_id),
        &ledger_word,
        &id,
        &r.config_hash,
        &r.participants_root,
        &r.input_root,
        &r.output_root,
        &r.adapter_hash,
        &word_u64(r.n_values),
        &word_u64(u64::from(r.chunks)),
        &word_u64(u64::from(r.participants)),
    ] {
        h.update(part);
    }
    Ok(h.finalize().into())
}

#[cfg(test)]
pub(crate) mod tests {
    include!("fl_frl_tests.rs");
}
