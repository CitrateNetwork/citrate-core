// L8-WP12a: the live round view's coordinator and chain sources, each checked on its own; a
// source that cannot be checked says why and never shows zeros. Written red-first.
//
// The chain record is fl_frl_tests.rs's golden vector (viem-encoded `getRound` for r1007). The
// report is signed with the catalogue tests' key 0x..7001, whose signatures fl_catalog_tests.rs
// pins against the coordinator's own signer (GOLDEN_SIG).

use super::*;
use crate::lanes::l8::fl_catalog::envelope_digest;
use crate::lanes::l8::fl_frl::tests::{
    status_word, with_word, CHAIN, GOLDEN_DIGEST, GOLDEN_RET, LEDGER, ROUND,
};
use k256::ecdsa::SigningKey;
use serde_json::{json, Value};

const OPERATOR: &str = "0x1f5a08c54ef5ae68f098eb056183d6e5ba266a85";
const ISSUED: u64 = 1_796_001_000;

fn key(n: u64) -> SigningKey {
    let mut b = [0u8; 32];
    b[24..].copy_from_slice(&n.to_be_bytes());
    SigningKey::from_slice(&b).expect("test key")
}

fn entry_json() -> Value {
    json!({
        "roundId": ROUND,
        "title": "Orchard builders",
        "kind": "open",
        "groupHash": null,
        "baseModelSha256": format!("0x{}", "aa".repeat(32)),
        "startAdapterSha256": format!("0x{}", "bb".repeat(32)),
        "dataClass": "conversations",
        "loraRank": 8,
        "minParticipants": 3,
        "opensAt": 1_796_000_000u64,
        "closesAt": 1_796_086_400u64,
        "leaseHours": 6,
        "frlClusterId": format!("0x{}", "cc".repeat(32)),
        "ordinal": 7,
        "configHash": format!("0x{}", "dd".repeat(32)),
        "terms": null,
    })
}

fn entry() -> RoundCatalogEntry {
    serde_json::from_value(entry_json()).unwrap()
}

/// The coordinator's detail body: 8 jobs, 6 verified in the published bundle.
fn body() -> Value {
    json!({
        "v": 1,
        "chainId": CHAIN,
        "round": entry_json(),
        "counts": {"jobs": 8, "pending": 0, "leased": 1, "submitted": 7, "quarantined": 0,
                   "verified": 6, "rejected": 1, "bundlePublished": true},
        "issuedAt": ISSUED,
    })
}

fn signed_by(body: &Value, k: &SigningKey) -> Vec<u8> {
    let d = envelope_digest(body).expect("digest");
    let (sig, rec) = k.sign_prehash_recoverable(&d).expect("sign");
    let mut raw = sig.to_bytes().to_vec();
    raw.push(27 + rec.to_byte());
    let mut env = body.clone();
    env["sig"] = json!(format!("0x{}", hex::encode(raw)));
    serde_json::to_vec(&env).unwrap()
}

fn report(b: &[u8]) -> CoordinatorReport {
    coordinator_report(b, OPERATOR, CHAIN, ROUND, ISSUED + 30)
}

fn unknown_words(r: CoordinatorReport) -> String {
    match r {
        CoordinatorReport::Unknown { unknown } => unknown,
        other => panic!("expected unknown, got {other:?}"),
    }
}

#[test]
fn lease_dots_from_coordinator_labelled() {
    let r = report(&signed_by(&body(), &key(0x7001)));
    assert_eq!(
        r,
        CoordinatorReport::Reported {
            leased: 1,
            submitted: 7,
            verified: 6,
            rejected: 1,
            bundle_published: true,
            read_at: ISSUED,
        }
    );
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(v["verified"], 6);
    assert_eq!(v["readAt"], ISSUED);
}

#[test]
fn a_report_from_another_key_is_unknown() {
    let words = unknown_words(report(&signed_by(&body(), &key(0x7002))));
    assert!(words.contains("not signed by Citrate's key"), "{words}");
    // An edited count after signing breaks the signature.
    let mut env: Value = serde_json::from_slice(&signed_by(&body(), &key(0x7001))).unwrap();
    env["counts"]["verified"] = json!(8);
    assert!(unknown_words(report(&serde_json::to_vec(&env).unwrap())).contains("not signed"));
}

#[test]
fn a_report_for_another_round_chain_or_time_is_unknown() {
    let k = key(0x7001);
    let mut other = body();
    other["round"]["roundId"] = json!(format!("0x{}", "22".repeat(32)));
    assert!(unknown_words(report(&signed_by(&other, &k))).contains("not in the expected form"));
    let mut chain = body();
    chain["chainId"] = json!(1);
    assert!(unknown_words(report(&signed_by(&chain, &k))).contains("another network"));
    let b = signed_by(&body(), &k);
    let late = coordinator_report(&b, OPERATOR, CHAIN, ROUND, ISSUED + MAX_AGE_SECS + 1);
    assert!(unknown_words(late).contains("out of date"));
    let early = coordinator_report(&b, OPERATOR, CHAIN, ROUND, ISSUED - MAX_FUTURE_SECS - 1);
    assert!(unknown_words(early).contains("in the future"));
    let mut extra = body();
    extra["counts"]["paid"] = json!(1);
    assert!(unknown_words(report(&signed_by(&extra, &k))).contains("not in the expected form"));
}

#[test]
fn unknown_source_shows_reason_not_zero() {
    let v = serde_json::to_value(report(b"not json")).unwrap();
    let o = v.as_object().unwrap();
    assert_eq!(o.keys().collect::<Vec<_>>(), vec!["unknown"]);
    assert!(o["unknown"].as_str().unwrap().contains("expected form"));
    let c = serde_json::to_value(chain_record(&entry(), CHAIN, LEDGER, "0x00", 9)).unwrap();
    assert_eq!(
        c.as_object().unwrap().keys().collect::<Vec<_>>(),
        vec!["unknown"]
    );
}

#[test]
fn ring_state_from_frl_only() {
    let accepted = chain_record(&entry(), CHAIN, LEDGER, GOLDEN_RET, 1_210_400);
    assert_eq!(
        accepted,
        ChainRecord::Recorded {
            status: "accepted",
            block: 1_210_400,
            deadline_block: None,
            record_digest: Some(GOLDEN_DIGEST.into()),
        }
    );
    let committed = chain_record(&entry(), CHAIN, LEDGER, &with_word(11, &status_word(1)), 9);
    assert_eq!(
        committed,
        ChainRecord::Recorded {
            status: "committed",
            block: 9,
            deadline_block: Some(1_210_000),
            record_digest: None,
        }
    );
    let rejected = chain_record(&entry(), CHAIN, LEDGER, &with_word(11, &status_word(2)), 9);
    assert!(matches!(
        rejected,
        ChainRecord::Recorded {
            status: "rejected",
            ..
        }
    ));
    let v = serde_json::to_value(&accepted).unwrap();
    assert_eq!(v["recordDigest"], GOLDEN_DIGEST);
    assert!(v.get("deadlineBlock").is_none());
}

#[test]
fn no_record_is_absent_and_another_rounds_record_is_unknown() {
    let zeros = format!("0x{}", "0".repeat(14 * 64));
    assert!(matches!(
        chain_record(&entry(), CHAIN, LEDGER, &zeros, 5),
        ChainRecord::Recorded {
            status: "absent",
            block: 5,
            ..
        }
    ));
    let mut e = entry();
    e.ordinal = 8;
    match chain_record(&e, CHAIN, LEDGER, GOLDEN_RET, 5) {
        ChainRecord::Unknown { unknown } => assert!(unknown.contains("different round")),
        other => panic!("{other:?}"),
    }
}
