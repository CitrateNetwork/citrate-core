// L8-WP14a: FederatedRoundLedger `getRound` decoded strictly and its record digest recomputed. Written
// red-first. The golden vector here is shared with fl_adapter_fetch_tests.rs.
//
// GOLDEN_RET, GOLDEN_SHA and GOLDEN_DIGEST were produced with viem (the library the app's
// `workMarketReads.ts` uses for the same `getRound` read): `encodeFunctionResult` over FRL_ABI's
// `getRound` and `keccak256(encodeAbiParameters(...))` of the ledger's `recordDigest` formula for
// r1007 (chain 40204, the profile's FederatedRoundLedger), so the decode and the digest are pinned
// against an independent ABI implementation, not only against this module.

use super::*;

pub(crate) const CHAIN: u64 = 40204;
pub(crate) const LEDGER: &str = "0x25fc02fbfad9589d0dde84f858d0962bfa0253c5";
pub(crate) const ROUND: &str = "0x1111111111111111111111111111111111111111111111111111111111111111";
/// The merged adapter whose SHA-256 is the golden record's `adapterHash`.
pub(crate) const ADAPTER: &[u8] = b"GGUF\x03\x00\x00\x00 citrate wp14 golden adapter";
pub(crate) const GOLDEN_SHA: &str =
    "0xdd0e623dd23d04e77016a84aa4aadbd883c66707c2ff070e03c56ae687e52422";
pub(crate) const GOLDEN_DIGEST: &str =
    "0xf5bac32db16ed454979dc5b01c0dcb11a5236d4f7c0f1fa317123b1247b7a0de";
pub(crate) const GOLDEN_RET: &str = "0xcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc0000000000000000000000000000000000000000000000000000000000000007dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd414141414141414141414141414141414141414141414141414141414141414100000000000000000000000000000000000000000000000000000000000000030000000000000000000000000000000000000000000000000000000000001000424242424242424242424242424242424242424242424242424242424242424243434343434343434343434343434343434343434343434343434343434343430000000000000000000000000000000000000000000000000000000000000004dd0e623dd23d04e77016a84aa4aadbd883c66707c2ff070e03c56ae687e524220000000000000000000000000000000000000000000000000000000000127690000000000000000000000000000000000000000000000000000000000000000300000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000";

/// GOLDEN_RET with word `i` replaced by `word` (64 hex).
pub(crate) fn with_word(i: usize, word: &str) -> String {
    let h = &GOLDEN_RET[2..];
    format!("0x{}{}{}", &h[..i * 64], word, &h[(i + 1) * 64..])
}

pub(crate) fn status_word(s: u8) -> String {
    format!("{:064x}", s)
}

#[test]
fn selector_and_calldata_are_get_round_bytes32() {
    let want = &Keccak256::digest(b"getRound(bytes32)")[..4];
    assert_eq!(&GET_ROUND_SELECTOR[..], want);
    let data = get_round_calldata(ROUND).unwrap();
    assert_eq!(hex::encode(&data), format!("dd2be61d{}", &ROUND[2..]));
    assert!(get_round_calldata("0x11").is_err());
}

#[test]
fn golden_get_round_decodes_field_for_field() {
    let r = decode_get_round(GOLDEN_RET).unwrap();
    assert_eq!(r.cluster_id, [0xcc; 32]);
    assert_eq!(r.ordinal, 7);
    assert_eq!(r.config_hash, [0xdd; 32]);
    assert_eq!(r.participants_root, [0x41; 32]);
    assert_eq!(r.participants, 3);
    assert_eq!(r.n_values, 4096);
    assert_eq!(r.input_root, [0x42; 32]);
    assert_eq!(r.output_root, [0x43; 32]);
    assert_eq!(r.chunks, 4);
    assert_eq!(hex0x(&r.adapter_hash), GOLDEN_SHA);
    // The record's adapterHash is the SHA-256 of ADAPTER, the bytes the fetch tests serve.
    let sha: B32 = sha2::Sha256::digest(ADAPTER).into();
    assert_eq!(hex0x(&sha), GOLDEN_SHA);
    assert_eq!(r.deadline, 1_210_000);
    assert_eq!(r.status, FrlStatus::Accepted);
    assert_eq!((r.fault, r.fault_chunk), (0, 0));
}

#[test]
fn decode_is_strict() {
    // Short, long, not hex.
    assert!(decode_get_round(&GOLDEN_RET[..GOLDEN_RET.len() - 2]).is_err());
    assert!(decode_get_round(&format!("{GOLDEN_RET}00")).is_err());
    assert!(decode_get_round("cccc").is_err());
    // A status or fault outside the ledger's enums.
    assert!(decode_get_round(&with_word(11, &status_word(4))).is_err());
    assert!(decode_get_round(&with_word(12, &status_word(5))).is_err());
    // A uint16 participants word with a higher byte set.
    assert!(decode_get_round(&with_word(4, &format!("{:064x}", 0x1_0003u64))).is_err());
    // A uint64 ordinal word with a byte above 64 bits set.
    assert!(decode_get_round(&with_word(1, &format!("01{}", "0".repeat(62)))).is_err());
}

#[test]
fn record_digest_matches_the_ledger_formula() {
    let r = decode_get_round(GOLDEN_RET).unwrap();
    assert_eq!(
        hex0x(&record_digest(CHAIN, LEDGER, ROUND, &r).unwrap()),
        GOLDEN_DIGEST
    );
    // Bound to the chain and the ledger: another of either is another digest.
    assert_ne!(
        hex0x(&record_digest(1, LEDGER, ROUND, &r).unwrap()),
        GOLDEN_DIGEST
    );
    let other = "0x25fc02fbfad9589d0dde84f858d0962bfa0253c6";
    assert_ne!(
        hex0x(&record_digest(CHAIN, other, ROUND, &r).unwrap()),
        GOLDEN_DIGEST
    );
}
