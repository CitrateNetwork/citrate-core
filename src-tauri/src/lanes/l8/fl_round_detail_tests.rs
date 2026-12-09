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
    crate::lanes::l8::fl_catalog::test_pq::add_pq_half(body, &mut env);
    serde_json::to_vec(&env).unwrap()
}

fn report(b: &[u8]) -> CoordinatorReport {
    coordinator_report(b, OPERATOR, Some(crate::lanes::l8::fl_catalog::test_pq::pub_hex()), CHAIN, ROUND, ISSUED + 30)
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
    let late = coordinator_report(&b, OPERATOR, Some(crate::lanes::l8::fl_catalog::test_pq::pub_hex()), CHAIN, ROUND, ISSUED + MAX_AGE_SECS + 1);
    assert!(unknown_words(late).contains("out of date"));
    let early = coordinator_report(&b, OPERATOR, Some(crate::lanes::l8::fl_catalog::test_pq::pub_hex()), CHAIN, ROUND, ISSUED - MAX_FUTURE_SECS - 1);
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

// ---- L8-WP12b: the fl_round_detail command's decision, from its inputs (red-first). ----

use crate::lanes::l8::fl_together::TogetherRounds;
use std::cell::RefCell;

struct FakeHttp {
    answer: Result<Vec<u8>, String>,
    asked: RefCell<Vec<(String, String)>>,
}

impl DetailHttp for FakeHttp {
    fn get_detail(&self, base: &str, round_id: &str) -> Result<Vec<u8>, String> {
        self.asked.borrow_mut().push((base.into(), round_id.into()));
        self.answer.clone()
    }
}

struct FakeLedger {
    answer: Result<(String, u64), String>,
    asked: RefCell<Vec<(String, Vec<u8>)>>,
}

impl LedgerRead for FakeLedger {
    fn get_round(&self, ledger: &str, calldata: &[u8]) -> Result<(String, u64), String> {
        self.asked
            .borrow_mut()
            .push((ledger.into(), calldata.to_vec()));
        self.answer.clone()
    }
}

fn http(answer: Result<Vec<u8>, String>) -> FakeHttp {
    FakeHttp {
        answer,
        asked: RefCell::new(Vec::new()),
    }
}

fn ledger_answer(answer: Result<(String, u64), String>) -> FakeLedger {
    FakeLedger {
        answer,
        asked: RefCell::new(Vec::new()),
    }
}

fn coordinator() -> crate::network_profile::FlCoordinator {
    crate::network_profile::FlCoordinator {
        url: "https://fl.example".into(),
        operator: "Citrate".into(),
        operator_address: OPERATOR.into(),
        operator_mldsa_pub: Some(crate::lanes::l8::fl_catalog::test_pq::pub_hex().into()),
    }
}

fn listed() -> TogetherRounds {
    TogetherRounds::Listed {
        operator: "Citrate".into(),
        coordinator_url: "https://fl.example".into(),
        issued_at: ISSUED,
        rounds: vec![entry()],
    }
}

fn detail(
    rounds: TogetherRounds,
    id: &str,
    h: &FakeHttp,
    l: &FakeLedger,
    ledger: Result<String, String>,
) -> Result<RoundDetail, String> {
    round_detail(DetailInputs {
        rounds,
        coordinator: &coordinator(),
        chain_id: CHAIN,
        ledger,
        round_id: id,
        seen: None,
        now: ISSUED + 30,
        http: h,
        ledger_read: l,
    })
}

#[test]
fn detail_joins_the_listed_entry_the_signed_report_and_the_chain_record() {
    let h = http(Ok(signed_by(&body(), &key(0x7001))));
    let l = ledger_answer(Ok((GOLDEN_RET.into(), 1_210_400)));
    let d = detail(
        listed(),
        &ROUND.to_uppercase().replace("0X", "0x"),
        &h,
        &l,
        Ok(LEDGER.into()),
    )
    .expect("detail");
    assert_eq!(d.entry, entry());
    assert!(matches!(
        d.coordinator,
        CoordinatorReport::Reported { verified: 6, .. }
    ));
    assert!(matches!(
        d.frl,
        ChainRecord::Recorded {
            status: "accepted",
            block: 1_210_400,
            ..
        }
    ));
    assert!(d.mine.is_empty(), "no worker in this build, so no events");
    // The coordinator is asked about the listed entry's id, at the profile's URL; the ledger
    // gets getRound(that id).
    assert_eq!(
        h.asked.borrow()[0],
        ("https://fl.example".to_string(), entry().round_id)
    );
    let (to, data) = l.asked.borrow()[0].clone();
    assert_eq!(to, LEDGER);
    assert_eq!(
        data,
        crate::lanes::l8::fl_frl::get_round_calldata(ROUND).unwrap()
    );
    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(v["frl"]["status"], "accepted");
    assert_eq!(v["coordinator"]["verified"], 6);
    assert_eq!(v["mine"], json!([]));
}

#[test]
fn a_round_not_in_the_list_is_refused_and_nothing_is_read() {
    let h = http(Ok(Vec::new()));
    let l = ledger_answer(Ok((GOLDEN_RET.into(), 1)));
    let other = format!("0x{}", "22".repeat(32));
    let e = detail(listed(), &other, &h, &l, Ok(LEDGER.into())).unwrap_err();
    assert!(e.contains("is not in the coordinator's list"), "{e}");
    let none = TogetherRounds::NotPublished {
        reason: "coordinator not published for this network yet".into(),
    };
    let e = detail(none, ROUND, &h, &l, Ok(LEDGER.into())).unwrap_err();
    assert!(e.contains("coordinator not published"), "{e}");
    assert!(h.asked.borrow().is_empty());
    assert!(l.asked.borrow().is_empty());
}

#[test]
fn coordinator_not_answering_keeps_the_chain_record() {
    let h = http(Err("could not reach the coordinator (timeout)".into()));
    let l = ledger_answer(Ok((GOLDEN_RET.into(), 7)));
    let d = detail(listed(), ROUND, &h, &l, Ok(LEDGER.into())).unwrap();
    assert_eq!(
        d.coordinator,
        CoordinatorReport::Unknown {
            unknown: "Coordinator not answering: could not reach the coordinator (timeout)".into()
        }
    );
    assert!(matches!(
        d.frl,
        ChainRecord::Recorded {
            status: "accepted",
            ..
        }
    ));
}

#[test]
fn chain_not_readable_or_ledger_not_pinned_keeps_the_report() {
    let h = http(Ok(signed_by(&body(), &key(0x7001))));
    let l = ledger_answer(Err("the node refused: busy".into()));
    let d = detail(listed(), ROUND, &h, &l, Ok(LEDGER.into())).unwrap();
    assert_eq!(
        d.frl,
        ChainRecord::Unknown {
            unknown: "The chain could not be read: the node refused: busy".into()
        }
    );
    assert!(matches!(d.coordinator, CoordinatorReport::Reported { .. }));
    let l2 = ledger_answer(Ok((GOLDEN_RET.into(), 7)));
    let d = detail(
        listed(),
        ROUND,
        &h,
        &l2,
        Err("FederatedRoundLedger is not pinned".into()),
    )
    .unwrap();
    assert_eq!(
        d.frl,
        ChainRecord::Unknown {
            unknown: "FederatedRoundLedger is not pinned".into()
        }
    );
    assert!(
        l2.asked.borrow().is_empty(),
        "no read without a pinned ledger"
    );
}

#[test]
fn the_round_ledger_is_the_profiles_pinned_address() {
    use crate::network_profile::FlCodePin;
    let pin = |name: &'static str, address: Option<&str>, pending: Option<&str>| FlCodePin {
        name,
        address: address.map(String::from),
        code_hash: None,
        pending: pending.map(String::from),
    };
    let pins = vec![
        pin("WorkMarket", None, Some("0.6.0 genesis")),
        pin("FederatedRoundLedger", Some(LEDGER), None),
    ];
    assert_eq!(ledger_from_pins(&pins), Ok(LEDGER.to_string()));
    let pending = vec![pin("FederatedRoundLedger", None, Some("set at the reroll"))];
    assert_eq!(
        ledger_from_pins(&pending),
        Err("This network's round ledger is not pinned yet (set at the reroll).".to_string())
    );
    assert_eq!(
        ledger_from_pins(&[]),
        Err("This network's round ledger is not pinned yet.".to_string())
    );
}

// ---- #1409 review (R2): a joined round leaves the signed list when it closes, before the chain
// accepts it. Its detail is then read from the entry this computer saw while it was listed. ----

#[test]
fn a_round_that_left_the_list_is_read_from_the_entry_seen_while_listed() {
    let h = http(Ok(signed_by(&body(), &key(0x7001))));
    let l = ledger_answer(Ok((GOLDEN_RET.into(), 1_210_400)));
    let closed = TogetherRounds::Listed {
        operator: "Citrate".into(),
        coordinator_url: "https://fl.example".into(),
        issued_at: ISSUED,
        rounds: vec![],
    };
    let d = round_detail(DetailInputs {
        rounds: closed,
        coordinator: &coordinator(),
        chain_id: CHAIN,
        ledger: Ok(LEDGER.into()),
        round_id: ROUND,
        seen: Some(entry()),
        now: ISSUED + 30,
        http: &h,
        ledger_read: &l,
    })
    .expect("detail from the seen entry");
    assert!(!d.listed);
    assert_eq!(d.entry, entry());
    assert!(matches!(
        d.frl,
        ChainRecord::Recorded {
            status: "accepted",
            ..
        }
    ));
    // The list cannot be read at all: the seen entry still gives the chain record.
    let down = TogetherRounds::Unreachable {
        operator: "Citrate".into(),
        reason: "timeout".into(),
    };
    let d = round_detail(DetailInputs {
        rounds: down,
        coordinator: &coordinator(),
        chain_id: CHAIN,
        ledger: Ok(LEDGER.into()),
        round_id: ROUND,
        seen: Some(entry()),
        now: ISSUED + 30,
        http: &h,
        ledger_read: &l,
    })
    .expect("detail from the seen entry");
    assert!(!d.listed);
    // A seen entry for another round is never used for this one.
    let mut other = entry();
    other.round_id = format!("0x{}", "22".repeat(32));
    let e = round_detail(DetailInputs {
        rounds: listed(),
        coordinator: &coordinator(),
        chain_id: CHAIN,
        ledger: Ok(LEDGER.into()),
        round_id: &other.round_id.clone(),
        seen: Some(entry()),
        now: ISSUED + 30,
        http: &h,
        ledger_read: &l,
    })
    .unwrap_err();
    assert!(e.contains("not in the coordinator's list"), "{e}");
}

#[test]
fn a_listed_round_is_listed_and_the_list_wins_over_the_seen_entry() {
    let h = http(Ok(signed_by(&body(), &key(0x7001))));
    let l = ledger_answer(Ok((GOLDEN_RET.into(), 7)));
    let mut stale = entry();
    stale.title = "An older title".into();
    let d = round_detail(DetailInputs {
        rounds: listed(),
        coordinator: &coordinator(),
        chain_id: CHAIN,
        ledger: Ok(LEDGER.into()),
        round_id: ROUND,
        seen: Some(stale),
        now: ISSUED + 30,
        http: &h,
        ledger_read: &l,
    })
    .unwrap();
    assert!(d.listed);
    assert_eq!(d.entry.title, "Orchard builders");
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("l8-seen-{name}-{}-{}", std::process::id(), ISSUED));
    let _ = std::fs::remove_dir_all(&d);
    d.join("seen-rounds.json")
}

#[test]
fn seen_rounds_are_kept_per_network_capped_and_owner_only() {
    let path = scratch("keep");
    let f = SeenRounds::new(path.clone());
    assert_eq!(f.get("r1007", ROUND), None);
    f.put("r1007", &entry(), ISSUED).unwrap();
    assert_eq!(
        f.get("r1007", &ROUND.to_uppercase().replace("0X", "0x")),
        Some(entry())
    );
    assert_eq!(f.get("other-network", ROUND), None);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    // At most MAX_SEEN_ROUNDS per network; the least recently seen goes first.
    for i in 0..(MAX_SEEN_ROUNDS as u64 + 3) {
        let mut e = entry();
        e.round_id = format!("0x{:064x}", 1000 + i);
        f.put("r1007", &e, ISSUED + 1 + i).unwrap();
    }
    assert_eq!(f.get("r1007", ROUND), None, "the oldest was dropped");
    assert!(f
        .get(
            "r1007",
            &format!("0x{:064x}", 1000 + MAX_SEEN_ROUNDS as u64 + 2)
        )
        .is_some());
    // A file that does not parse is no entries, never an error that blocks the view.
    std::fs::write(&path, b"not json").unwrap();
    assert_eq!(f.get("r1007", ROUND), None);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}


/// L0-WP10k: a round detail with only the classical half is refused (hybrid only).
#[test]
fn a_classical_only_detail_is_refused() {
    let b = signed_by(&detail(), &key(0x7001));
    let mut env: Value = serde_json::from_slice(&b).unwrap();
    env.as_object_mut().unwrap().remove("sigMldsa65");
    let b = serde_json::to_vec(&env).unwrap();
    assert!(check_detail(&b, OPERATOR, Some(crate::lanes::l8::fl_catalog::test_pq::pub_hex()), CHAIN, ROUND, ISSUED + 30).is_err());
    let ok = signed_by(&detail(), &key(0x7001));
    assert!(check_detail(&ok, OPERATOR, None, CHAIN, ROUND, ISSUED + 30).is_err(), "no pinned key: fail closed");
    assert!(check_detail(&ok, OPERATOR, Some(crate::lanes::l8::fl_catalog::test_pq::pub_hex()), CHAIN, ROUND, ISSUED + 30).is_ok());
}
