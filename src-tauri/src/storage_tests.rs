// CX-S2.1 — kubo storage seam tests. Included into `storage::tests` (private access).
//
// A fake in-memory kubo (blobs + a pin set) drives the manager through add → pin → list →
// unpin → retrieve, so the orchestration + the index/live-pin reconciliation are proven with no
// real daemon. Parser tests pin the two kubo response shapes the production transport depends on.

use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// An in-memory kubo: content-addressed blobs + a recursive pin set. `fail` flips every op to a
/// transport error (the daemon-down path).
struct FakeKubo {
    blobs: Mutex<BTreeMap<String, Vec<u8>>>,
    pins: Mutex<BTreeSet<String>>,
    fail: bool,
}
impl FakeKubo {
    fn new() -> Arc<Self> {
        Arc::new(FakeKubo {
            blobs: Mutex::new(BTreeMap::new()),
            pins: Mutex::new(BTreeSet::new()),
            fail: false,
        })
    }
    fn failing() -> Arc<Self> {
        Arc::new(FakeKubo {
            blobs: Mutex::new(BTreeMap::new()),
            pins: Mutex::new(BTreeSet::new()),
            fail: true,
        })
    }
    /// A deterministic fake CID (content-ish, collision-free for the distinct test inputs).
    fn cid_for(bytes: &[u8]) -> String {
        format!(
            "bafyfake{}x{}",
            bytes.len(),
            bytes.first().copied().unwrap_or(0)
        )
    }
}
/// Share the fake with the manager (which takes a `Box<dyn KuboTransport>`) while keeping a handle
/// for direct manipulation — mirrors connections_tests' SharedHttp.
struct SharedKubo(Arc<FakeKubo>);
impl KuboTransport for SharedKubo {
    fn add(&self, _filename: &str, bytes: &[u8]) -> Result<AddOutcome> {
        if self.0.fail {
            return Err(StorageError::Transport("kubo down".into()));
        }
        let cid = FakeKubo::cid_for(bytes);
        self.0
            .blobs
            .lock()
            .unwrap()
            .insert(cid.clone(), bytes.to_vec());
        Ok(AddOutcome {
            cid,
            size_bytes: bytes.len() as u64,
        })
    }
    fn pin_add(&self, cid: &str) -> Result<()> {
        if self.0.fail {
            return Err(StorageError::Transport("kubo down".into()));
        }
        self.0.pins.lock().unwrap().insert(cid.to_string());
        Ok(())
    }
    fn pin_rm(&self, cid: &str) -> Result<()> {
        self.0.pins.lock().unwrap().remove(cid);
        Ok(())
    }
    fn pin_ls(&self) -> Result<Vec<String>> {
        if self.0.fail {
            return Err(StorageError::Transport("kubo down".into()));
        }
        Ok(self.0.pins.lock().unwrap().iter().cloned().collect())
    }
    fn cat(&self, cid: &str) -> Result<Vec<u8>> {
        self.0
            .blobs
            .lock()
            .unwrap()
            .get(cid)
            .cloned()
            .ok_or_else(|| StorageError::Transport(format!("no such object: {cid}")))
    }
}

fn tmp_dir(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("citrate-storage-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn manager(tag: &str, fake: Arc<FakeKubo>) -> (StorageManager, PathBuf) {
    let dir = tmp_dir(tag);
    let mgr = StorageManager::new(Box::new(SharedKubo(fake)), dir.clone()).with_clock(|| 1000);
    (mgr, dir)
}

/// Write a temp file to add.
fn temp_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

#[test]
fn add_records_the_file_but_does_not_pin_it() {
    let fake = FakeKubo::new();
    let (mgr, dir) = manager("add", fake);
    let file = temp_file(&dir, "notes.txt", b"hello commons");
    let out = mgr.add_file(&file).expect("add");
    assert_eq!(out.size_bytes, 13);

    let rows = mgr.list().expect("list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cid, out.cid);
    assert_eq!(rows[0].size_bytes, 13);
    assert_eq!(rows[0].bond_salt, ""); // no bond until pinned
    assert_eq!(rows[0].added_at, 1000); // the injected clock
                                        // Added is NOT pinning — a bare add leaves the object unpinned until the bonded step.
    assert_eq!(rows[0].pin_state, PinState::Unpinned);
}

#[test]
fn pin_marks_pinned_and_records_the_bond_then_unpin_flips_back() {
    let fake = FakeKubo::new();
    let (mgr, dir) = manager("pin", fake);
    let file = temp_file(&dir, "data.bin", b"\x01\x02\x03\x04");
    let out = mgr.add_file(&file).unwrap();

    mgr.pin(&out.cid, "salt-bond-42").expect("pin");
    let row = &mgr.list().unwrap()[0];
    assert_eq!(row.pin_state, PinState::Pinned);
    assert_eq!(row.bond_salt, "salt-bond-42");

    mgr.unpin(&out.cid).expect("unpin");
    let row = &mgr.list().unwrap()[0];
    // The record survives; truth-from-daemon says it is no longer pinned.
    assert_eq!(row.pin_state, PinState::Unpinned);
    assert_eq!(row.bond_salt, "salt-bond-42"); // the bond record is retained
}

#[test]
fn retrieve_roundtrips_the_bytes_to_a_local_file() {
    let fake = FakeKubo::new();
    let (mgr, dir) = manager("retrieve", fake);
    let content = b"the quick brown fox".to_vec();
    let file = temp_file(&dir, "src.txt", &content);
    let out = mgr.add_file(&file).unwrap();

    let path = mgr.retrieve(&out.cid).expect("retrieve");
    assert!(path.exists());
    assert_eq!(std::fs::read(&path).unwrap(), content);
}

/// CORE-B-005 tripwire: `retrieve` must reject a `cid` that is not a single normal
/// path component — an absolute path (discards the base dir), a `..` traversal, or
/// an embedded separator — BEFORE it is joined onto the retrieval dir. The fake
/// kubo is seeded so `cat` succeeds for the hostile strings, isolating the path
/// guard as the only thing standing between this and an arbitrary-location write.
#[test]
fn retrieve_rejects_path_traversal_and_absolute_cids() {
    let fake = FakeKubo::new();
    let (mgr, dir) = manager("traversal", Arc::clone(&fake));
    let escape = dir.parent().unwrap().join("agentb-escape");

    for evil in [
        "/tmp/agentb-pwned",
        "../../../agentb-escape",
        "../agentb-escape",
        "a/b",
        "..",
        "",
    ] {
        // Make `cat` succeed for the hostile cid so the path guard is the gate.
        fake.blobs
            .lock()
            .unwrap()
            .insert(evil.to_string(), b"pwned".to_vec());
        let r = mgr.retrieve(evil);
        assert!(
            r.is_err(),
            "retrieve must reject a non-single-component cid: {evil:?}"
        );
    }
    // Nothing escaped the retrieval dir.
    assert!(!escape.exists(), "no file was written outside the base dir");
    assert!(!Path::new("/tmp/agentb-pwned").exists());

    // A legitimate single-component cid still round-trips.
    let out = mgr.add_file(&temp_file(&dir, "ok.txt", b"legit")).unwrap();
    assert!(
        mgr.retrieve(&out.cid).is_ok(),
        "a normal cid still retrieves"
    );
}

#[test]
fn list_surfaces_a_live_pin_the_app_never_tracked() {
    let fake = FakeKubo::new();
    // Pin a CID directly on the daemon (out-of-band), never through the manager's index.
    fake.pins
        .lock()
        .unwrap()
        .insert("bafyexternalpin".to_string());
    let (mgr, _dir) = manager("untracked", fake);

    let rows = mgr.list().expect("list");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cid, "bafyexternalpin");
    assert_eq!(rows[0].pin_state, PinState::Pinned);
    assert_eq!(rows[0].size_bytes, 0); // honest: unknown metadata for an untracked pin
    assert_eq!(rows[0].bond_salt, "");
}

#[test]
fn a_down_daemon_surfaces_a_transport_error() {
    let (mgr, dir) = manager("down", FakeKubo::failing());
    let file = temp_file(&dir, "x.txt", b"x");
    let r = mgr.add_file(&file);
    assert!(matches!(r, Err(StorageError::Transport(_))), "got {r:?}");
    assert!(matches!(mgr.list(), Err(StorageError::Transport(_))));
}

#[test]
fn parse_add_response_takes_the_last_object_and_string_size() {
    // kubo streams one JSON object per file; the LAST is the root add, and Size is a STRING.
    let body = "{\"Name\":\"a\",\"Hash\":\"bafychild\",\"Size\":\"10\"}\n{\"Name\":\"dir\",\"Hash\":\"bafyroot\",\"Size\":\"4590807392\"}";
    let out = parse_add_response(body).expect("parse");
    assert_eq!(out.cid, "bafyroot");
    assert_eq!(out.size_bytes, 4_590_807_392);
    assert!(parse_add_response("").is_err());
}

#[test]
fn parse_pin_ls_extracts_the_keys() {
    let body = r#"{"Keys":{"bafyA":{"Type":"recursive"},"bafyB":{"Type":"recursive"}}}"#;
    let mut cids = parse_pin_ls(body).expect("parse");
    cids.sort();
    assert_eq!(cids, vec!["bafyA".to_string(), "bafyB".to_string()]);
    // An empty pin set is valid, not an error.
    assert_eq!(
        parse_pin_ls(r#"{"Keys":{}}"#).unwrap(),
        Vec::<String>::new()
    );
}

// CX-S2.2 — the bond commitments must match citrate-chain's frozen CommD vectors BYTE-FOR-BYTE.
// A drift here would register a slashable bond, so this is a hard money-path gate, not a nicety.
// Source: citrate-chain crates/citrate-commd/tests/commd_frozen_v1.rs.
#[test]
fn bond_commitments_match_the_chain_frozen_vectors() {
    let cases: &[(&str, Vec<u8>, &str, &str)] = &[
        (
            "empty",
            vec![],
            "0000000000000000000000000000000000000000000000000000000000000000",
            "294d5514bcdc323b146ef99c58c637945d2d3b43a5cb5efc0b0c057c36f28d3a",
        ),
        (
            "one_byte_0x01",
            vec![1],
            "0000000000000000000000000000000000000000000000000000000000000001",
            "0403682fea89ee0ec92726d683e023ebd8c5b78f6ab3098175e81455620f48b7",
        ),
        (
            "hello_pin",
            b"hello pin".to_vec(),
            "00000000000000000000000000000000000000000000006e6970206f6c6c6568",
            "2b0894c438660404477b872ced1b10a5ebc3d83263238cb38eae09355c202d7f",
        ),
        (
            "100_incrementing",
            (0..100u32).map(|i| i as u8).collect(),
            "02765621f5f7e5c569458c89aff1f46adf4d6bf58a135d66eb2dc9c3a6e64290",
            "03f2fcdf67adea13e3d76eed02265bc432473b09c5bd89d26b7d6a275ffe1216",
        ),
    ];
    for (label, data, commd, dc) in cases {
        let c = bond_commitments(data);
        assert_eq!(hex::encode(c.comm_d), *commd, "commD drift at {label}");
        assert_eq!(
            hex::encode(c.data_commit),
            *dc,
            "dataCommit drift at {label}"
        );
        // dataHash is plain keccak256(data).
        assert_eq!(c.data_hash, keccak256(data));
    }
}

// B21 (owner 2026-12-07; ADR_BN254_DEPRECATION 2026-12-07): no BN254 or other pairing-curve /
// SNARK code ships in the 0.6.0 app. citrate-commd (Poseidon over the BN254 field, used only by the
// S2.2 bond builders above, which have no caller until bonds go live) is a dev-dependency, so its
// arkworks stack (ark-bn254, ark-ec, ark-snark, ...) stays out of the release build. This fails if
// any of those crates re-enters citrate-core's normal or build dependency graph on any target.
const RELEASE_BANNED_CRATES: &[&str] = &[
    "ark-bn254",
    "ark-bls12-381",
    "ark-groth16",
    "bls12_381",
    "blst",
    "c-kzg",
    "halo2_proofs",
    "halo2curves",
    "nova-snark",
    "substrate-bn",
];

/// A crate the release graph must not hold: every arkworks crate, and the curve/SNARK crates above.
fn release_banned(name: &str) -> bool {
    name.starts_with("ark-") || RELEASE_BANNED_CRATES.contains(&name)
}

#[test]
fn release_banned_names_cover_the_arkworks_and_curve_crates() {
    for name in [
        "ark-bn254",
        "ark-ec",
        "ark-snark",
        "ark-crypto-primitives",
        "halo2curves",
        "blst",
    ] {
        assert!(release_banned(name), "{name}");
    }
    for name in [
        "sha3",
        "k256",
        "citrate-pqc",
        "citrate-commd",
        "arkworks-free",
    ] {
        assert!(!release_banned(name), "{name}");
    }
}

#[test]
fn release_dependency_graph_has_no_bn254() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let out = std::process::Command::new(env!("CARGO"))
        .args([
            "tree",
            "--locked",
            "--manifest-path",
            manifest,
            "-p",
            "citrate-core",
        ])
        .args([
            "-e",
            "normal,build",
            "--target",
            "all",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .output()
        .expect("run cargo tree");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let crates: BTreeSet<&str> = stdout
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    // The tree really is citrate-core's (a silent empty run must not pass).
    assert!(
        crates.contains("citrate-core"),
        "no citrate-core in:\n{stdout}"
    );
    assert!(
        crates.contains("tauri"),
        "no tauri in the release graph:\n{stdout}"
    );
    let found: Vec<&str> = crates.into_iter().filter(|c| release_banned(c)).collect();
    assert!(
        found.is_empty(),
        "pairing-curve / SNARK crates in citrate-core's release dependency graph (B21): {found:?}"
    );
}

#[test]
fn register_model_calldata_is_abi_well_formed() {
    let c = bond_commitments(b"hello pin");
    let data_uri = "ipfs://bafytestcid";
    let cd = register_model_calldata(bond_cid(data_uri), &c, data_uri);

    // selector = keccak256("registerModel(bytes32,bytes32,bytes32,bytes32,string)")[..4]
    assert_eq!(
        &cd[0..4],
        &keccak256(b"registerModel(bytes32,bytes32,bytes32,bytes32,string)")[..4]
    );
    // cid, commD, dataHash, dataCommit are words 0..4 (after the selector).
    assert_eq!(&cd[4..36], &bond_cid(data_uri));
    assert_eq!(&cd[36..68], &c.comm_d);
    assert_eq!(&cd[68..100], &c.data_hash);
    assert_eq!(&cd[100..132], &c.data_commit);
    // word 4 = string offset = 0xa0 (5 head words).
    assert_eq!(cd[132 + 31], 0xa0);
    // tail: length word then the right-padded uri bytes.
    let uri = data_uri.as_bytes();
    assert_eq!(cd[164 + 31], uri.len() as u8);
    assert_eq!(&cd[196..196 + uri.len()], uri);
    // The args (everything after the 4-byte selector) are 32-byte aligned.
    assert_eq!((cd.len() - 4) % 32, 0);
}

// Reroll-proofing: the bond target address is sourced from the pinned address book (addresses.rs),
// never hardcoded — so a genesis reroll is a book update, not a code change.
#[test]
fn bond_target_address_is_book_sourced_and_wellformed() {
    // The shipped TOK1B book leaves IPFSIncentivesV3 out (it deploys later by governance), so the
    // bond target is not available on this network.
    assert_eq!(crate::addresses::ipfs_incentives_v3(), None);
    // A book that pins it (r1007's, checksummed as the canonical book writes it) hands the bond
    // path a well-formed, lowercased address.
    let r1007_book = serde_json::json!({
        "chainId": 40204,
        "genesisHash": "0xcf68634502b4fca1e977ac8dd35aa006bb40c04208d5cd55f1c2b508bba96631",
        "addresses": {
            "CitrateMemberSBT": "0x883165132776171fbcfde2d3c789ef5bdb0d060d",
            "MembershipStakeVault": "0xd6632ea2179d047d2460f1de90abcc519839555e",
            "ValidatorRegistry": "0xf511327ef586908bc34990621e3624d5de4131cd",
            "CitrateWalletFactory": "0x6ee3b59099c9c812cdf1c9e7e6ff166b2558434c",
            "ContributionAccounting": "0x621395beb46a6f59c0e3a94ba5248db94af1896f",
            "IPFSIncentivesV3": "0xC596CAAB803219F0F5B7E8639C0CFD3B3248B268",
        }
    })
    .to_string();
    crate::addresses::set_thread_test_book(&r1007_book).expect("the r1007 test book loads");
    let addr = crate::addresses::ipfs_incentives_v3()
        .expect("the r1007 book pins it")
        .to_string();
    crate::addresses::clear_thread_test_book();
    assert_eq!(addr, "0xc596caab803219f0f5b7e8639c0cfd3b3248b268");
    assert!(
        addr.starts_with("0x") && addr.len() == 42,
        "not a 20-byte hex: {addr}"
    );
    assert!(addr[2..].bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(
        addr,
        addr.to_ascii_lowercase(),
        "book addresses are normalized lowercase"
    );
}

// ---------------------------------------------------------------------------
// PBA-L7b-010 — the webview-supplied CID is validated before it reaches a kubo
// query string, and `/cat` is read with a hard size cap.
// ---------------------------------------------------------------------------

/// A transport that records every CID it is asked about (so a test can prove an
/// invalid CID never reaches kubo).
struct RecordingKubo(Arc<Mutex<Vec<String>>>);
impl KuboTransport for RecordingKubo {
    fn add(&self, _f: &str, _b: &[u8]) -> Result<AddOutcome> {
        Err(StorageError::Transport("unused".into()))
    }
    fn pin_add(&self, cid: &str) -> Result<()> {
        self.0.lock().unwrap().push(cid.to_string());
        Ok(())
    }
    fn pin_rm(&self, cid: &str) -> Result<()> {
        self.0.lock().unwrap().push(cid.to_string());
        Ok(())
    }
    fn pin_ls(&self) -> Result<Vec<String>> {
        Ok(vec![])
    }
    fn cat(&self, cid: &str) -> Result<Vec<u8>> {
        self.0.lock().unwrap().push(cid.to_string());
        Ok(b"x".to_vec())
    }
}

#[test]
fn pba_l7b_010_hostile_cids_never_reach_the_kubo_query_string() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let dir = tmp_dir("cid-validate");
    let mgr = StorageManager::new(Box::new(RecordingKubo(Arc::clone(&seen))), dir);
    let long = "b".repeat(10_000);
    for evil in [
        "bafyok&recursive=false",
        "bafyok#frag",
        "bafy ok",
        "bafy%26x",
        "",
        long.as_str(),
    ] {
        assert!(mgr.pin(evil, "1").is_err(), "pin must reject {evil:?}");
        assert!(mgr.unpin(evil).is_err(), "unpin must reject {evil:?}");
        assert!(mgr.cat(evil).is_err(), "cat must reject {evil:?}");
        assert!(mgr.retrieve(evil).is_err(), "retrieve must reject {evil:?}");
    }
    assert!(
        seen.lock().unwrap().is_empty(),
        "no hostile cid reached kubo: {:?}",
        seen.lock().unwrap()
    );
    // Real CIDv0 / CIDv1 still pass.
    for ok in [
        "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG",
        "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
    ] {
        assert!(mgr.cat(ok).is_ok(), "{ok} must be accepted");
    }
}

#[test]
fn pba_l7b_010_cat_is_read_with_a_hard_cap() {
    // Under the cap: returned whole.
    let small = read_capped(std::io::Cursor::new(vec![1u8; 100]), 100).expect("at cap is ok");
    assert_eq!(small.len(), 100);
    // One byte over the cap: refused, and never buffers more than cap+1.
    assert!(read_capped(std::io::Cursor::new(vec![1u8; 101]), 100).is_err());
    // An endless stream terminates at the cap instead of exhausting memory.
    assert!(read_capped(std::io::repeat(0u8), 4096).is_err());
    assert_eq!(MAX_CAT_BYTES, 1 << 30);
}

// ---------------------------------------------------------------- K4: local pins + V3 parameters

#[test]
fn local_pin_records_the_local_marker_and_never_a_bond() {
    let fake = FakeKubo::new();
    let (mgr, dir) = manager("local-pin", fake);
    let file = temp_file(&dir, "a.txt", b"kept on this node");
    let out = mgr.add_file(&file).unwrap();
    mgr.pin_local(&out.cid).expect("local pin");
    let row = &mgr.list().unwrap()[0];
    assert_eq!(row.pin_state, PinState::Pinned);
    assert_eq!(row.bond_salt, LOCAL_PIN_MARKER);
    // An invalid CID is refused before kubo is asked.
    assert!(mgr.pin_local("x&recursive=false").is_err());
}

#[test]
fn add_bytes_adds_and_indexes_without_a_path() {
    let fake = FakeKubo::new();
    let (mgr, _dir) = manager("add-bytes", fake);
    let out = mgr
        .add_bytes("restored", b"from a backup")
        .expect("add bytes");
    assert_eq!(out.size_bytes, 13);
    let rows = mgr.list().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cid, out.cid);
    assert_eq!(rows[0].size_bytes, 13);
}

/// The three V3 getter selectors, pinned (keccak256 of the signature, first four bytes).
#[test]
fn pin_param_selectors_match_the_contract_getters() {
    assert_eq!(BOND_SELECTOR, keccak256(b"BOND()")[..4]);
    assert_eq!(REWARD_SELECTOR, keccak256(b"REWARD()")[..4]);
    assert_eq!(ROUNDS_SELECTOR, keccak256(b"ROUNDS()")[..4]);
    assert_eq!(hex::encode(BOND_SELECTOR), "c1c1d218");
    assert_eq!(hex::encode(REWARD_SELECTOR), "cab34c08");
    assert_eq!(hex::encode(ROUNDS_SELECTOR), "c7abf755");
}

fn word(n: u128) -> String {
    format!("0x{n:064x}")
}

#[test]
fn pin_params_decode_the_three_reads_and_are_never_live() {
    let p = read_pin_params("0xf5c1", |sel| {
        Ok(match sel {
            s if s == BOND_SELECTOR => word(10_000_000_000_000_000_000),
            s if s == REWARD_SELECTOR => word(4_000_000_000_000_000_000),
            _ => word(4),
        })
    });
    assert_eq!(p.bond_wei.as_deref(), Some("10000000000000000000"));
    assert_eq!(p.reward_wei.as_deref(), Some("4000000000000000000"));
    assert_eq!(p.rounds, Some(4));
    assert!(p.errors.is_empty());
    assert!(
        !p.bonds_live,
        "pin bonds are not live until the contract is funded at genesis"
    );
    assert_eq!(p.contract, "0xf5c1");
}

#[test]
fn pin_params_unknown_is_not_zero() {
    // A failed read and an empty (no code) answer both leave the value unknown, never 0.
    let p = read_pin_params("0xf5c1", |sel| {
        if sel == BOND_SELECTOR {
            Err("the RPC could not be reached: timeout".into())
        } else if sel == REWARD_SELECTOR {
            Ok("0x".into())
        } else {
            Ok("0x1234".into()) // short word
        }
    });
    assert_eq!(p.bond_wei, None);
    assert_eq!(p.reward_wei, None);
    assert_eq!(p.rounds, None);
    assert_eq!(p.errors.len(), 3);
    assert!(p.errors[0].starts_with("BOND()"), "{:?}", p.errors);
}

#[test]
fn pin_params_refuse_an_out_of_range_word() {
    let p = read_pin_params("0xf5c1", |_| Ok(format!("0x{}", "f".repeat(64))));
    assert_eq!(p.bond_wei, None);
    assert_eq!(p.rounds, None);
    assert_eq!(p.errors.len(), 3);
}

/// #461: the storage commands are stateless (a manager per call, on the blocking pool) and a pin is
/// also reachable from the node MCP and a backup restore, so index writers overlap. Every writer's
/// record must land, no call may fail on the shared index file, and nothing may be set aside as
/// damaged when nothing crashed.
#[test]
fn concurrent_pins_keep_every_record_and_never_set_the_index_aside() {
    const THREADS: usize = 8;
    const PINS: usize = 25;
    let fake = FakeKubo::new();
    let dir = tmp_dir("concurrent-pins");
    let errors: Vec<String> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..THREADS)
            .map(|t| {
                let fake = fake.clone();
                let dir = dir.clone();
                s.spawn(move || {
                    let mut errs = Vec::new();
                    for i in 0..PINS {
                        // A manager per call, as the stateless commands build one.
                        let mgr =
                            StorageManager::new(Box::new(SharedKubo(fake.clone())), dir.clone())
                                .with_clock(|| 1000);
                        if let Err(e) = mgr.pin_local(&format!("bafyt{t}c{i}")) {
                            errs.push(e.to_string());
                        }
                    }
                    errs
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("pin thread"))
            .collect()
    });
    assert!(
        errors.is_empty(),
        "no pin call fails; {} of {} failed, first: {:?}",
        errors.len(),
        THREADS * PINS,
        errors.first()
    );
    let idx = PinIndex::read(&dir.join("pins.json")).expect("the index parses");
    let missing: Vec<String> = (0..THREADS)
        .flat_map(|t| (0..PINS).map(move |i| format!("bafyt{t}c{i}")))
        .filter(|cid| !idx.records.contains_key(cid))
        .collect();
    assert!(
        missing.is_empty(),
        "every pinned CID is in the index; missing {missing:?}"
    );
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .expect("read ipfs dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n != "pins.json")
        .collect();
    assert!(
        leftovers.is_empty(),
        "no damaged-aside or temp file is left beside the index: {leftovers:?}"
    );
}

/// #461: adds and pins of the same CIDs from overlapping writers merge into one record each
/// (the add's size and the pin's marker both survive), not whichever write landed last.
#[test]
fn overlapping_add_and_pin_of_the_same_cid_keep_both_fields() {
    const ROUNDS: usize = 40;
    let fake = FakeKubo::new();
    let dir = tmp_dir("add-and-pin");
    let errors: Vec<String> = std::thread::scope(|s| {
        let adder = {
            let (fake, dir) = (fake.clone(), dir.clone());
            s.spawn(move || {
                let mut errs = Vec::new();
                for i in 0..ROUNDS {
                    let mgr = StorageManager::new(Box::new(SharedKubo(fake.clone())), dir.clone())
                        .with_clock(|| 1000);
                    if let Err(e) = mgr.add_bytes("f", &vec![i as u8 + 1; i + 1]) {
                        errs.push(format!("add: {e}"));
                    }
                }
                errs
            })
        };
        let pinner = {
            let (fake, dir) = (fake.clone(), dir.clone());
            s.spawn(move || {
                let mut errs = Vec::new();
                for i in 0..ROUNDS {
                    let mgr = StorageManager::new(Box::new(SharedKubo(fake.clone())), dir.clone())
                        .with_clock(|| 1000);
                    let cid = FakeKubo::cid_for(&vec![i as u8 + 1; i + 1]);
                    if let Err(e) = mgr.pin_local(&cid) {
                        errs.push(format!("pin: {e}"));
                    }
                }
                errs
            })
        };
        let mut errs = adder.join().expect("adder");
        errs.extend(pinner.join().expect("pinner"));
        errs
    });
    assert!(
        errors.is_empty(),
        "no add or pin call fails; {} failed, first: {:?}",
        errors.len(),
        errors.first()
    );
    let idx = PinIndex::read(&dir.join("pins.json")).expect("the index parses");
    for i in 0..ROUNDS {
        let cid = FakeKubo::cid_for(&vec![i as u8 + 1; i + 1]);
        let rec = idx
            .records
            .get(&cid)
            .unwrap_or_else(|| panic!("record for {cid} is present"));
        assert_eq!(
            rec.size_bytes,
            (i + 1) as u64,
            "{cid}: the add's size survives"
        );
        assert_eq!(
            rec.bond_salt, LOCAL_PIN_MARKER,
            "{cid}: the pin's marker survives"
        );
    }
}

/// L0-WP10t (TOK1B block 0, lead decision 2026-11-30): a network whose address book has no
/// IPFSIncentivesV3 reads nothing and says the contract is not available on this network; no
/// eth_call to a zero or guessed address, no error line.
#[test]
fn pin_params_without_the_contract_are_not_available_and_read_nothing() {
    let p = pin_params_for(None, |_| {
        panic!("no eth_call when the network has no contract")
    });
    assert!(!p.available);
    assert_eq!(p.contract, "");
    assert_eq!((p.bond_wei, p.reward_wei, p.rounds), (None, None, None));
    assert!(
        p.errors.is_empty(),
        "absent is a state, not a failed read: {:?}",
        p.errors
    );
    assert!(!p.bonds_live);
    assert!(
        p.source.contains("not available on this network"),
        "{}",
        p.source
    );
}

#[test]
fn pin_params_with_the_contract_are_read_and_available() {
    let p = pin_params_for(Some("0xf5c1"), |_| Ok(format!("0x{:064x}", 4)));
    assert!(p.available);
    assert_eq!(p.contract, "0xf5c1");
    assert_eq!(p.rounds, Some(4));
}

// ---- L9-WP15 part 2: private files are ciphertext in kubo (red first: add_file_sealed and
// retrieve_with did not exist; every add put the plain bytes into the store). ----

#[derive(Default)]
struct MemKr(std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>);
impl crate::custody::Keyring for MemKr {
    fn get(&self, a: &str) -> std::result::Result<Option<Vec<u8>>, crate::custody::CustodyError> {
        Ok(self.0.lock().unwrap().get(a).cloned())
    }
    fn set(&self, a: &str, s: &[u8]) -> std::result::Result<(), crate::custody::CustodyError> {
        self.0.lock().unwrap().insert(a.into(), s.to_vec());
        Ok(())
    }
    fn delete(&self, a: &str) -> std::result::Result<(), crate::custody::CustodyError> {
        self.0.lock().unwrap().remove(a);
        Ok(())
    }
}

#[test]
fn a_private_file_is_ciphertext_in_the_kubo_store_and_opens_here() {
    let fake = FakeKubo::new();
    let (mgr, dir) = manager("private-add", fake.clone());
    let src = dir.join("private-src.txt");
    let secret = b"salary review notes, private".to_vec();
    std::fs::write(&src, &secret).unwrap();
    let kr = MemKr::default();
    let out = mgr.add_file_sealed(&src, &kr).expect("add sealed");
    let stored = fake.blobs.lock().unwrap().get(&out.cid).cloned().unwrap();
    assert!(
        !stored.windows(secret.len()).any(|w| w == secret.as_slice()),
        "plaintext in kubo"
    );
    let path = mgr.retrieve_with(&out.cid, Some(&kr)).expect("retrieve");
    assert_eq!(std::fs::read(&path).unwrap(), secret);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "an opened private file is owner-only");
    }
}

#[test]
fn a_private_object_without_this_devices_key_is_refused_and_nothing_is_written() {
    let fake = FakeKubo::new();
    let (mgr, dir) = manager("private-other", fake.clone());
    let src = dir.join("p.txt");
    std::fs::write(&src, b"private").unwrap();
    let out = mgr.add_file_sealed(&src, &MemKr::default()).unwrap();
    assert!(mgr
        .retrieve_with(&out.cid, Some(&MemKr::default()))
        .is_err());
    assert!(
        mgr.retrieve(&out.cid).is_err(),
        "no keyring: refused, never the sealed bytes as a file"
    );
    assert!(!dir.join("retrieved").join(&out.cid).exists());
}

#[test]
fn a_public_object_still_retrieves_unchanged_with_a_keyring() {
    let fake = FakeKubo::new();
    let (mgr, dir) = manager("public-kr", fake);
    let src = dir.join("pub.txt");
    std::fs::write(&src, b"public artifact").unwrap();
    let out = mgr.add_file(&src).unwrap();
    let path = mgr
        .retrieve_with(&out.cid, Some(&MemKr::default()))
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"public artifact");
}
