// L8-WP03b: the Train together round read (signed catalogue from the network's coordinator).
// Written red-first. The coordinator here is a fake `CatalogueHttp` returning bodies signed with
// the test key 0x..7001 the coordinator's own tests use; no network.

use super::*;
use crate::lanes::l8::fl_catalog::envelope_digest;
use k256::ecdsa::SigningKey;
use serde_json::{json, Value};

const OPERATOR: &str = "0x1f5a08c54ef5ae68f098eb056183d6e5ba266a85";
const CHAIN: u64 = 40204;
const NOW: u64 = 1_796_001_030;

fn key(n: u64) -> SigningKey {
    let mut b = [0u8; 32];
    b[24..].copy_from_slice(&n.to_be_bytes());
    SigningKey::from_slice(&b).expect("test key")
}

fn entry(id: &str, kind: &str, opens_at: u64) -> Value {
    json!({
        "roundId": format!("0x{}", id.repeat(32)),
        "title": format!("Round {id}"),
        "kind": kind,
        "groupHash": if kind == "group" { json!(format!("0x{}", "ee".repeat(32))) } else { Value::Null },
        "baseModelSha256": format!("0x{}", "aa".repeat(32)),
        "startAdapterSha256": format!("0x{}", "bb".repeat(32)),
        "dataClass": "conversations",
        "loraRank": 16,
        "minParticipants": 2,
        "opensAt": opens_at,
        "closesAt": 1_796_086_400u64,
        "leaseHours": 6,
        "frlClusterId": format!("0x{}", "cc".repeat(32)),
        "ordinal": 7,
        "configHash": format!("0x{}", "dd".repeat(32)),
        "terms": null,
    })
}

fn signed(body: Value, k: u64) -> Vec<u8> {
    let d = envelope_digest(&body).expect("digest");
    let (sig, rec) = key(k).sign_prehash_recoverable(&d).expect("sign");
    let mut raw = sig.to_bytes().to_vec();
    raw.push(27 + rec.to_byte());
    let unsigned = body.clone();
    let mut env = body;
    env["sig"] = json!(format!("0x{}", hex::encode(raw)));
    crate::lanes::l8::fl_catalog::test_pq::add_pq_half(&unsigned, &mut env);
    serde_json::to_vec(&env).expect("json")
}

fn list(rounds: Vec<Value>, issued_at: u64) -> Value {
    json!({"v": 1, "chainId": CHAIN, "rounds": rounds, "issuedAt": issued_at})
}

struct Fake(Result<Vec<u8>, String>, std::cell::Cell<usize>);
impl CatalogueHttp for Fake {
    fn get_rounds(&self, base: &str) -> Result<Vec<u8>, String> {
        assert_eq!(base, "https://fl.citrate.example");
        self.1.set(self.1.get() + 1);
        self.0.clone()
    }
}
fn fake(r: Result<Vec<u8>, String>) -> Fake {
    Fake(r, std::cell::Cell::new(0))
}

fn coordinator() -> Result<Coordinator, String> {
    Ok(Coordinator {
        url: "https://fl.citrate.example".into(),
        operator: "Citrate".into(),
        operator_address: OPERATOR.into(),
        operator_mldsa_pub: Some(crate::lanes::l8::fl_catalog::test_pq::pub_hex().into()),
    })
}

fn read(http: &Fake, floor: &mut u64) -> TogetherRounds {
    read_rounds(http, coordinator(), Ok(CHAIN), floor, &[], NOW)
}

#[test]
fn no_coordinator_published_lists_nothing_and_says_why() {
    let http = fake(Ok(vec![]));
    let mut floor = 0;
    let r = read_rounds(
        &http,
        Err("coordinator not published for this network yet".into()),
        Ok(CHAIN),
        &mut floor,
        &[],
        NOW,
    );
    assert_eq!(
        r,
        TogetherRounds::NotPublished {
            reason: "coordinator not published for this network yet".into()
        }
    );
    assert_eq!(
        http.1.get(),
        0,
        "nothing is fetched without a published coordinator"
    );
}

#[test]
fn a_network_without_a_chain_id_lists_nothing() {
    let http = fake(Ok(vec![]));
    let mut floor = 0;
    let r = read_rounds(
        &http,
        coordinator(),
        Err("this network is not ready".into()),
        &mut floor,
        &[],
        NOW,
    );
    assert!(matches!(r, TogetherRounds::NetworkNotReady { .. }));
    assert_eq!(http.1.get(), 0);
}

#[test]
fn an_unreachable_coordinator_is_named_with_its_operator() {
    let mut floor = 0;
    let r = read(
        &fake(Err("could not reach the coordinator (timeout)".into())),
        &mut floor,
    );
    assert_eq!(
        r,
        TogetherRounds::Unreachable {
            operator: "Citrate".into(),
            reason: "could not reach the coordinator (timeout)".into()
        }
    );
}

#[test]
fn a_list_not_signed_by_the_networks_key_lists_nothing() {
    let mut floor = 0;
    let body = signed(list(vec![entry("11", "open", 1)], NOW - 30), 0x7002);
    let r = read(&fake(Ok(body)), &mut floor);
    assert_eq!(
        r,
        TogetherRounds::NotTrusted {
            operator: "Citrate".into(),
            reason: "the coordinator's list is not signed by Citrate's key for this network".into()
        }
    );
    assert_eq!(floor, 0, "a refused list never moves the replay floor");
}

#[test]
fn the_public_round_is_listed_first_and_group_rounds_wait_for_membership() {
    let mut floor = 0;
    let body = signed(
        list(
            vec![
                entry("33", "cooperative", 5),
                entry("22", "group", 1),
                entry("11", "open", 9),
                entry("44", "open", 3),
            ],
            NOW - 30,
        ),
        0x7001,
    );
    let TogetherRounds::Listed {
        operator,
        rounds,
        issued_at,
        ..
    } = read(&fake(Ok(body)), &mut floor)
    else {
        panic!("listed");
    };
    assert_eq!(operator, "Citrate");
    assert_eq!(issued_at, NOW - 30);
    let ids: Vec<String> = rounds
        .iter()
        .map(|r| r.round_id[2..4].to_string())
        .collect();
    assert_eq!(ids, ["44", "11", "33"], "open rounds first (by opening time), then cooperative; no group round without a member group");
    assert!(
        rounds.iter().all(|r| r.terms.is_none()),
        "terms not published yet"
    );
    assert_eq!(floor, NOW - 30, "the floor moves to the accepted list");
}

#[test]
fn the_floor_only_rises_and_an_older_list_is_refused() {
    let mut floor = NOW - 10;
    let older = signed(list(vec![entry("11", "open", 1)], NOW - 20), 0x7001);
    let r = read(&fake(Ok(older)), &mut floor);
    assert!(
        matches!(r, TogetherRounds::NotTrusted { ref reason, .. } if reason.contains("older list")),
        "{r:?}"
    );
    assert_eq!(floor, NOW - 10);
    let newer = signed(list(vec![entry("11", "open", 1)], NOW - 5), 0x7001);
    assert!(matches!(
        read(&fake(Ok(newer)), &mut floor),
        TogetherRounds::Listed { .. }
    ));
    assert_eq!(floor, NOW - 5);
}

#[test]
fn a_list_for_another_chain_lists_nothing() {
    let mut floor = 0;
    let mut body = list(vec![entry("11", "open", 1)], NOW - 30);
    body["chainId"] = json!(1);
    let r = read(&fake(Ok(signed(body, 0x7001))), &mut floor);
    assert!(
        matches!(r, TogetherRounds::NotTrusted { ref reason, .. } if reason.contains("another network")),
        "{r:?}"
    );
}

#[test]
fn the_floor_file_round_trips_per_network_and_a_bad_file_reads_as_none() {
    let dir = std::env::temp_dir().join(format!("fl-together-floor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = FloorFile::new(dir.join("catalogue-floor.json"));
    assert_eq!(f.get("r1007"), 0);
    f.raise("r1007", 100).expect("raise");
    f.raise("r1007", 50).expect("never lowers");
    f.raise("alpha", 7).expect("other network");
    assert_eq!((f.get("r1007"), f.get("alpha")), (100, 7));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("catalogue-floor.json"))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "owner-only");
    }
    std::fs::write(dir.join("catalogue-floor.json"), b"{not json").expect("corrupt");
    assert_eq!(
        f.get("r1007"),
        0,
        "a corrupt file is no floor (freshness still bounds replay)"
    );
    f.raise("r1007", 120).expect("rewritten");
    assert_eq!(f.get("r1007"), 120);
    let _ = std::fs::remove_dir_all(&dir);
}
