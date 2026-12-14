// L8-WP14a: a round's merged adapter is fetched only once the chain accepted the round, and only
// bytes that hash to the accepted record are kept. Written red-first.
//
// The chain record is fl_frl_tests.rs's golden vector (viem-encoded `getRound` for r1007).

use super::*;
use crate::lanes::l8::fl_catalog::RoundKind;
use crate::lanes::l8::fl_frl::tests::{
    status_word, with_word, ADAPTER, CHAIN, GOLDEN_DIGEST, GOLDEN_RET, GOLDEN_SHA, LEDGER, ROUND,
};

fn entry() -> RoundCatalogEntry {
    RoundCatalogEntry {
        round_id: ROUND.into(),
        title: "Orchard builders".into(),
        kind: RoundKind::Open,
        group_hash: None,
        base_model_sha256: format!("0x{}", "aa".repeat(32)),
        start_adapter_sha256: format!("0x{}", "bb".repeat(32)),
        data_class: "conversations".into(),
        lora_rank: 8,
        min_participants: 3,
        opens_at: 1_796_000_000,
        closes_at: 1_796_086_400,
        lease_hours: 6,
        frl_cluster_id: format!("0x{}", "cc".repeat(32)),
        ordinal: 7,
        config_hash: format!("0x{}", "dd".repeat(32)),
        terms: None,
    }
}

fn tmpdir(tag: &str) -> PathBuf {
    let mut r = [0u8; 8];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut r);
    let d = std::env::temp_dir().join(format!("l8-adapter-fetch-{tag}-{}", hex::encode(r)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn plan() -> FetchPlan {
    plan_fetch(&entry(), CHAIN, LEDGER, GOLDEN_RET).expect("the golden round is accepted")
}

/// Every file in `dir`, so a refused fetch is shown to leave nothing behind.
fn files(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn fetch_refused_before_frl_accepted() {
    for (code, status) in [
        (0u8, FrlStatus::None),
        (1, FrlStatus::Committed),
        (2, FrlStatus::Rejected),
    ] {
        let ret = with_word(11, &status_word(code));
        let e = plan_fetch(&entry(), CHAIN, LEDGER, &ret).unwrap_err();
        assert_eq!(e, FetchError::NotAccepted(status));
    }
    assert_eq!(
        FetchError::NotAccepted(FrlStatus::Committed).reason(),
        "Waiting for the round to be accepted on chain"
    );
    assert!(FetchError::NotAccepted(FrlStatus::Rejected)
        .reason()
        .contains("rejected"));
}

#[test]
fn plan_binds_the_catalogue_round_to_the_chain_record() {
    let p = plan();
    assert_eq!(p.round_id, ROUND);
    assert_eq!(hex0x(&p.adapter_sha256), GOLDEN_SHA);
    assert_eq!(hex0x(&p.record_digest), GOLDEN_DIGEST);
    let edits: [fn(&mut RoundCatalogEntry); 3] = [
        |e| e.ordinal = 8,
        |e| e.config_hash = format!("0x{}", "de".repeat(32)),
        |e| e.frl_cluster_id = format!("0x{}", "cd".repeat(32)),
    ];
    for edit in edits {
        let mut e = entry();
        edit(&mut e);
        assert_eq!(
            plan_fetch(&e, CHAIN, LEDGER, GOLDEN_RET).unwrap_err(),
            FetchError::OtherRound
        );
    }
    // An accepted record with no adapter hash serves nothing.
    let ret = with_word(9, &"0".repeat(64));
    assert!(matches!(
        plan_fetch(&entry(), CHAIN, LEDGER, &ret),
        Err(FetchError::BadRecord(_))
    ));
}

/// The settlement gate's own cases (citrate-settlement `fl_gate_tests.rs`), with the verdict
/// settlement gives for each: an adapter loads exactly when settlement would settle.
#[test]
fn accept_predicate_matches_settlement_fl_gate() {
    let d = "0x2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a";
    let other = "0x2b2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a";
    let zero = format!("0x{}", "0".repeat(64));
    let upper = d[2..].to_uppercase();
    let bad = format!("0x{}", "zz".repeat(32));
    use FetchError as E;
    use FrlStatus as S;
    let cases: Vec<(S, &str, &str, Result<(), E>)> = vec![
        (S::Accepted, d, d, Ok(())),
        (S::Accepted, d, upper.as_str(), Ok(())),
        (S::Committed, d, d, Err(E::NotAccepted(S::Committed))),
        (S::Rejected, d, d, Err(E::NotAccepted(S::Rejected))),
        (S::None, d, d, Err(E::NotAccepted(S::None))),
        (S::Accepted, d, other, Err(E::DigestMismatch)),
        (
            S::Accepted,
            zero.as_str(),
            zero.as_str(),
            Err(E::EmptyDigest),
        ),
        (S::Accepted, "", "", Err(E::EmptyDigest)),
        (S::Accepted, d, "  ", Err(E::EmptyDigest)),
        (S::Accepted, "", d, Err(E::EmptyDigest)),
        (S::Accepted, "0x2a", "0x2a", Err(E::Malformed)),
        (S::Accepted, bad.as_str(), bad.as_str(), Err(E::Malformed)),
    ];
    for (status, record, served, want) in cases {
        assert_eq!(
            accept_predicate(status, record, served),
            want,
            "{status:?} {record} {served}"
        );
    }
}

#[test]
fn served_headers_must_name_the_chain_record() {
    let p = plan();
    // The coordinator's header form: 64 lowercase hex, no 0x, for the sha; 0x hex for the digest.
    assert_eq!(check_served(&p, &GOLDEN_SHA[2..], GOLDEN_DIGEST), Ok(()));
    let other = format!("0x{}", "ee".repeat(32));
    assert_eq!(
        check_served(&p, &GOLDEN_SHA[2..], &other),
        Err(FetchError::DigestMismatch)
    );
    assert_eq!(
        check_served(&p, &other[2..], GOLDEN_DIGEST),
        Err(FetchError::ServedHashMismatch)
    );
    assert_eq!(
        check_served(&p, "", GOLDEN_DIGEST),
        Err(FetchError::ServedHashMismatch)
    );
}

#[test]
fn verified_bytes_land_at_the_store_path() {
    let store = tmpdir("ok");
    let v = store_adapter(&plan(), &store, ADAPTER).unwrap();
    let want = crate::fl_rounds::adapter_store_path(&store, &GOLDEN_SHA[2..]);
    assert_eq!(v.path, want.to_string_lossy());
    assert_eq!(std::fs::read(&want).unwrap(), ADAPTER);
    assert_eq!(v.sha256, &GOLDEN_SHA[2..]);
    assert_eq!(v.record_digest, GOLDEN_DIGEST);
    assert_eq!(v.base_model_sha256, format!("0x{}", "aa".repeat(32)));
    assert!(v.frl_accepted);
    assert_eq!(files(&store), vec![format!("{}.gguf", &GOLDEN_SHA[2..])]);
    let json = serde_json::to_value(&v).unwrap();
    assert_eq!(json["frlAccepted"], true);
    assert_eq!(json["roundId"], ROUND);
    std::fs::remove_dir_all(&store).ok();
}

#[test]
fn hash_mismatch_discards_file() {
    let store = tmpdir("mismatch");
    let mut body = ADAPTER.to_vec();
    *body.last_mut().unwrap() ^= 1;
    let e = store_adapter(&plan(), &store, body.as_slice()).unwrap_err();
    assert_eq!(e, FetchError::HashMismatch);
    assert!(
        files(&store).is_empty(),
        "nothing is kept: {:?}",
        files(&store)
    );
    std::fs::remove_dir_all(&store).ok();
}

#[test]
fn size_cap_enforced() {
    let store = tmpdir("cap");
    let e = store_adapter_capped(&plan(), &store, ADAPTER, ADAPTER.len() as u64 - 1).unwrap_err();
    assert_eq!(e, FetchError::TooLarge);
    assert!(files(&store).is_empty());
    // At the cap exactly it is kept.
    store_adapter_capped(&plan(), &store, ADAPTER, ADAPTER.len() as u64).unwrap();
    assert_eq!(MAX_ADAPTER_BYTES, 1 << 30);
    std::fs::remove_dir_all(&store).ok();
}

#[test]
fn gguf_magic_checked() {
    let store = tmpdir("magic");
    for body in [&b"GGUX rest"[..], &b"GG"[..], &b""[..]] {
        let e = store_adapter(&plan(), &store, body).unwrap_err();
        assert_eq!(e, FetchError::NotGguf, "{body:?}");
        assert!(files(&store).is_empty());
    }
    std::fs::remove_dir_all(&store).ok();
}

/// A reader that fails part-way leaves nothing either.
#[test]
fn a_broken_download_leaves_nothing() {
    struct Broken(usize);
    impl Read for Broken {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0 == 0 {
                return Err(std::io::Error::other("connection reset"));
            }
            self.0 -= 1;
            let chunk = b"GGUF";
            buf[..4].copy_from_slice(chunk);
            Ok(4)
        }
    }
    let store = tmpdir("broken");
    assert!(matches!(
        store_adapter(&plan(), &store, Broken(2)),
        Err(FetchError::Io(_))
    ));
    assert!(files(&store).is_empty());
    std::fs::remove_dir_all(&store).ok();
}

// ---- L8-WP14b: the fl_adapter_fetch command's decision, from its inputs (red-first). ----

use crate::lanes::l8::fl_round_detail::LedgerRead;
use crate::lanes::l8::fl_together::TogetherRounds;
use std::cell::RefCell;

struct FakeLedger(Result<(String, u64), String>);
impl LedgerRead for FakeLedger {
    fn get_round(&self, _ledger: &str, _calldata: &[u8]) -> Result<(String, u64), String> {
        self.0.clone()
    }
}

struct FakeAdapterHttp {
    sha: String,
    digest: String,
    body: Vec<u8>,
    asked: RefCell<Vec<(String, String)>>,
}
impl AdapterHttp for FakeAdapterHttp {
    fn get_adapter(&self, base: &str, round_id: &str) -> Result<ServedAdapter, String> {
        self.asked.borrow_mut().push((base.into(), round_id.into()));
        Ok(ServedAdapter {
            sha256: self.sha.clone(),
            record_digest: self.digest.clone(),
            body: Box::new(std::io::Cursor::new(self.body.clone())),
        })
    }
}

fn served(sha: &str, digest: &str) -> FakeAdapterHttp {
    FakeAdapterHttp {
        sha: sha.into(),
        digest: digest.into(),
        body: ADAPTER.to_vec(),
        asked: RefCell::new(Vec::new()),
    }
}

fn coordinator() -> crate::network_profile::FlCoordinator {
    crate::network_profile::FlCoordinator {
        url: "https://fl.example".into(),
        operator: "Citrate".into(),
        operator_address: format!("0x{}", "11".repeat(20)),
        operator_mldsa_pub: None,
    }
}

fn listed(rounds: Vec<RoundCatalogEntry>) -> TogetherRounds {
    TogetherRounds::Listed {
        operator: "Citrate".into(),
        coordinator_url: "https://fl.example".into(),
        issued_at: 1,
        rounds,
    }
}

fn fetch(
    rounds: TogetherRounds,
    seen: Option<RoundCatalogEntry>,
    ledger: &FakeLedger,
    http: &FakeAdapterHttp,
    store: &Path,
) -> Result<VerifiedAdapter, String> {
    fetch_adapter(FetchInputs {
        rounds,
        seen,
        coordinator: &coordinator(),
        chain_id: CHAIN,
        ledger: Ok(LEDGER.into()),
        round_id: ROUND,
        store,
        http,
        ledger_read: ledger,
    })
}

#[test]
fn command_fetches_an_accepted_round_and_stores_the_verified_file() {
    let store = tmpdir("cmd-ok");
    let http = served(GOLDEN_SHA, GOLDEN_DIGEST);
    let v = fetch(
        listed(vec![entry()]),
        None,
        &FakeLedger(Ok((GOLDEN_RET.into(), 9))),
        &http,
        &store,
    )
    .expect("accepted and verified");
    assert!(v.frl_accepted);
    assert_eq!(std::fs::read(&v.path).unwrap(), ADAPTER);
    assert_eq!(
        http.asked.borrow()[0],
        ("https://fl.example".to_string(), ROUND.to_string())
    );
    std::fs::remove_dir_all(&store).ok();
}

#[test]
fn command_reads_a_closed_round_from_the_seen_entry() {
    let store = tmpdir("cmd-seen");
    let http = served(GOLDEN_SHA, GOLDEN_DIGEST);
    let v = fetch(
        listed(vec![]),
        Some(entry()),
        &FakeLedger(Ok((GOLDEN_RET.into(), 9))),
        &http,
        &store,
    );
    assert!(v.is_ok(), "{v:?}");
    let none = fetch(
        listed(vec![]),
        None,
        &FakeLedger(Ok((GOLDEN_RET.into(), 9))),
        &served(GOLDEN_SHA, GOLDEN_DIGEST),
        &store,
    )
    .unwrap_err();
    assert!(none.contains("not in the coordinator's list"), "{none}");
    std::fs::remove_dir_all(&store).ok();
}

#[test]
fn command_downloads_nothing_before_the_chain_accepts() {
    let store = tmpdir("cmd-wait");
    let http = served(GOLDEN_SHA, GOLDEN_DIGEST);
    let e = fetch(
        listed(vec![entry()]),
        None,
        &FakeLedger(Ok((with_word(11, &status_word(1)), 9))),
        &http,
        &store,
    )
    .unwrap_err();
    assert_eq!(e, "Waiting for the round to be accepted on chain");
    assert!(http.asked.borrow().is_empty(), "no request before Accepted");
    let e = fetch(
        listed(vec![entry()]),
        None,
        &FakeLedger(Err("busy".into())),
        &http,
        &store,
    )
    .unwrap_err();
    assert!(e.contains("could not be read"), "{e}");
    assert!(http.asked.borrow().is_empty());
    assert!(files(&store).is_empty());
    std::fs::remove_dir_all(&store).ok();
}

#[test]
fn command_refuses_served_headers_that_do_not_match_the_chain() {
    let store = tmpdir("cmd-headers");
    let wrong = format!("0x{}", "ef".repeat(32));
    let e = fetch(
        listed(vec![entry()]),
        None,
        &FakeLedger(Ok((GOLDEN_RET.into(), 9))),
        &served(GOLDEN_SHA, &wrong),
        &store,
    )
    .unwrap_err();
    assert_eq!(e, FetchError::DigestMismatch.reason());
    let e = fetch(
        listed(vec![entry()]),
        None,
        &FakeLedger(Ok((GOLDEN_RET.into(), 9))),
        &served(&wrong, GOLDEN_DIGEST),
        &store,
    )
    .unwrap_err();
    assert_eq!(e, FetchError::ServedHashMismatch.reason());
    assert!(files(&store).is_empty());
    std::fs::remove_dir_all(&store).ok();
}
