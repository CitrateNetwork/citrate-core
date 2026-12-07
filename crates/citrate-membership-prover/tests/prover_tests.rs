//! B21 in-app prover tests. Run in release (`cargo test --release -p citrate-membership-prover`):
//! each B-proven proof is about 0.15 s there and many seconds in a debug build.

use citrate_membership_prover::mint::{self, MintError, MintProof, Stage};
use citrate_membership_prover::registry::{MemberTree, RegistryEvent, RegistryState, TreeError};
use citrate_membership_prover::seed::MemberSeed;
use citrate_membership_prover::stark::{self as m, Limbs as Digest};
use citrate_stark::membership::Statement;
use sha3::{Digest as _, Keccak256};

fn seed(b: u8) -> MemberSeed {
    MemberSeed::from_bytes(&mut [b; 32])
}

fn chain(h: &[u8; 32], c: &[u8; 32]) -> [u8; 32] {
    let mut k = Keccak256::new();
    k.update(h);
    k.update(c);
    k.finalize().into()
}

/// Registry events and state for `leaves` added in batches of 3, then `revoked` revoked.
fn registry(leaves: &[Digest], revoked: &[usize]) -> (Vec<RegistryEvent>, RegistryState) {
    let mut events = vec![];
    let mut log = [0u8; 32];
    for (b, batch) in leaves.chunks(3).enumerate() {
        let cs: Vec<[u8; 32]> = batch.iter().map(m::digest_to_bytes32).collect();
        for c in &cs {
            log = chain(&log, c);
        }
        events.push(RegistryEvent::Added {
            first_index: 3 * b as u64,
            commitments: cs,
            log,
        });
    }
    let mut rev_log = [0u8; 32];
    let mut live = leaves.to_vec();
    if !revoked.is_empty() {
        let cs: Vec<[u8; 32]> = revoked
            .iter()
            .map(|&i| m::digest_to_bytes32(&leaves[i]))
            .collect();
        for (c, &i) in cs.iter().zip(revoked) {
            rev_log = chain(&rev_log, c);
            live[i] = [0; 8];
        }
        events.push(RegistryEvent::Revoked {
            commitments: cs,
            rev_log,
        });
    }
    let root = m::digest_to_bytes32(&m::tree::root(&live).expect("root"));
    let state = RegistryState {
        root,
        count: leaves.len() as u64,
        log,
        revoked: revoked.len() as u64,
        rev_log,
    };
    (events, state)
}

fn others(n: u8) -> Vec<Digest> {
    (0..n).map(|i| seed(100 + i).commitment()).collect()
}

const SCOPE: [u8; 32] = [0x5c; 32];
const MSG: [u8; 32] = [0x3a; 32];

fn honest(member: u8) -> MintProof {
    let mut leaves = others(4);
    leaves.insert(2, seed(member).commitment());
    let (ev, st) = registry(&leaves, &[]);
    let t = MemberTree::rebuild(&ev, &st).expect("tree");
    let path = t.path_for(&seed(member).commitment()).expect("path");
    let mut stages = vec![];
    let p = mint::prove_mint(seed(member), &path, &t.root(), &SCOPE, &MSG, &mut |s| {
        stages.push(s)
    })
    .expect("prove");
    assert_eq!(stages, vec![Stage::Proving, Stage::SelfChecked]);
    p
}

// ------------------------------------------------------------------------------ positive

#[test]
fn honest_mint_proof_verifies_in_the_0x0131_path() {
    let p = honest(1);
    m::verify_precompile_input(&mint::precompile_input(&p)).expect("0x0131 accepts");
    assert!(
        p.proof.len() <= m::MAX_PROOF_BYTES,
        "{} bytes",
        p.proof.len()
    );
    assert_eq!(
        p.nullifier(),
        seed(1).secret().nullifier(&m::scope_from_bytes32(&SCOPE))
    );
    assert_eq!(p.limbs()[23..], m::message_from_bytes32(&MSG));
}

#[test]
fn two_proofs_of_one_member_share_the_nullifier_and_differ_in_bytes() {
    let a = honest(2);
    let b = honest(2);
    assert_eq!(a.statement, b.statement);
    assert_ne!(a.proof, b.proof, "hiding randomness must differ per proof");
}

// ------------------------------------------------------------------------------ negative

#[test]
fn wrong_root_refused_before_proving() {
    let mut leaves = others(3);
    leaves.push(seed(3).commitment());
    let (ev, st) = registry(&leaves, &[]);
    let t = MemberTree::rebuild(&ev, &st).expect("tree");
    let path = t.path_for(&seed(3).commitment()).expect("path");
    let mut bad = t.root();
    bad[0] ^= 1;
    let mut stages = vec![];
    let r = mint::prove_mint(seed(3), &path, &bad, &SCOPE, &MSG, &mut |s| stages.push(s));
    assert_eq!(
        r.err(),
        Some(MintError::Prove(m::MemberProveError::RootMismatch))
    );
}

#[test]
fn another_seed_on_a_members_path_is_refused() {
    let mut leaves = others(3);
    leaves.push(seed(4).commitment());
    let (ev, st) = registry(&leaves, &[]);
    let t = MemberTree::rebuild(&ev, &st).expect("tree");
    let path = t.path_for(&seed(4).commitment()).expect("path");
    let r = mint::prove_mint(seed(5), &path, &t.root(), &SCOPE, &MSG, &mut |_| {});
    assert_eq!(
        r.err(),
        Some(MintError::Prove(m::MemberProveError::RootMismatch))
    );
}

#[test]
fn statement_rebinding_is_rejected() {
    let p = honest(6);
    // One limb changed in each part of the statement: root, nullifier, scope, message.
    let mut cases = vec![];
    for (what, i) in [
        ("root", 1),
        ("nullifier", 15),
        ("scope", 19),
        ("message", 23),
    ] {
        let mut l = p.limbs();
        l[i] ^= 1;
        cases.push((what, Statement::from_u32s(&l).expect("canonical")));
    }
    for (what, st) in cases {
        assert!(
            m::verify(&st, &p.proof).is_err(),
            "{what} rebinding accepted"
        );
        assert!(m::verify_precompile_input(&m::precompile_input(&st, &p.proof)).is_err());
    }
}

#[test]
fn tampered_truncated_and_foreign_inputs_are_rejected() {
    let p = honest(7);
    let input = mint::precompile_input(&p);
    let head = 4 + 4 * 31;
    for pos in [
        head,
        head + 1,
        head + 1000,
        head + p.proof.len() / 2,
        input.len() - 1,
    ] {
        let mut t = input.clone();
        t[pos] ^= 0x10;
        assert!(
            m::verify_precompile_input(&t).is_err(),
            "flip at {pos} accepted"
        );
    }
    assert!(
        m::verify_precompile_input(&input[..input.len() - 1]).is_err(),
        "truncated"
    );
    let mut air = input.clone();
    air[3] = 2;
    assert!(m::verify_precompile_input(&air).is_err(), "other AIR id");
    let mut limb = input.clone();
    limb[1..5].copy_from_slice(&0x7f00_0001u32.to_be_bytes()); // = p, not canonical
    assert!(
        m::verify_precompile_input(&limb).is_err(),
        "non-canonical limb"
    );
    let mut big = input.clone();
    big.resize(head + m::MAX_PROOF_BYTES + 1, 0);
    assert!(
        m::verify_precompile_input(&big).is_err(),
        "over the size cap"
    );
}

// ------------------------------------------------------------------------------ tree

#[test]
fn tree_rebuild_refuses_incomplete_or_invented_history() {
    let leaves = others(7);
    let (ev, st) = registry(&leaves, &[1]);
    assert!(MemberTree::rebuild(&ev, &st).is_ok());
    // a missing batch
    let mut gap = ev.clone();
    gap.remove(1);
    assert!(matches!(
        MemberTree::rebuild(&gap, &st),
        Err(TreeError::Gap { .. })
    ));
    // a missing revocation
    let no_rev: Vec<_> = ev
        .iter()
        .filter(|e| matches!(e, RegistryEvent::Added { .. }))
        .cloned()
        .collect();
    assert_eq!(
        MemberTree::rebuild(&no_rev, &st).err(),
        Some(TreeError::LogMismatch)
    );
    // a state from another history
    let mut other = st.clone();
    other.log[0] ^= 1;
    assert_eq!(
        MemberTree::rebuild(&ev, &other).err(),
        Some(TreeError::LogMismatch)
    );
    // a root the events do not give
    let mut root = st.clone();
    root.root = m::digest_to_bytes32(&others(1)[0]);
    assert_eq!(
        MemberTree::rebuild(&ev, &root).err(),
        Some(TreeError::RootMismatch)
    );
    // a commitment that is not 8 canonical limbs
    let mut bad = ev.clone();
    if let RegistryEvent::Added { commitments, .. } = &mut bad[0] {
        commitments[0] = [0xff; 32];
    }
    assert_eq!(
        MemberTree::rebuild(&bad, &st).err(),
        Some(TreeError::NonCanonical)
    );
}

#[test]
fn revoked_or_unknown_identity_has_no_path() {
    let mut leaves = others(4);
    leaves.push(seed(8).commitment());
    let (ev, st) = registry(&leaves, &[4]);
    let t = MemberTree::rebuild(&ev, &st).expect("tree");
    assert_eq!(
        t.path_for(&seed(8).commitment()).err(),
        Some(TreeError::NotRegistered)
    );
    assert_eq!(
        t.path_for(&seed(9).commitment()).err(),
        Some(TreeError::NotRegistered)
    );
}

#[test]
fn registry_event_data_decodes_from_abi() {
    // CommitmentsAdded data: firstIndex, offset(0x80), newRoot, log, len, items
    let c = m::digest_to_bytes32(&seed(10).commitment());
    let mut d = vec![];
    let w = |n: u64| {
        let mut x = [0u8; 32];
        x[24..].copy_from_slice(&n.to_be_bytes());
        x
    };
    d.extend_from_slice(&w(5));
    d.extend_from_slice(&w(0x80));
    d.extend_from_slice(&[7u8; 32]);
    d.extend_from_slice(&[9u8; 32]);
    d.extend_from_slice(&w(1));
    d.extend_from_slice(&c);
    let ev = citrate_membership_prover::registry::decode_added(&d).expect("decode");
    assert_eq!(
        ev,
        RegistryEvent::Added {
            first_index: 5,
            commitments: vec![c],
            log: [9u8; 32]
        }
    );
    // CommitmentsRevoked data: offset(0x60), newRoot, revLog, len, items
    let mut r = vec![];
    r.extend_from_slice(&w(0x60));
    r.extend_from_slice(&[7u8; 32]);
    r.extend_from_slice(&[8u8; 32]);
    r.extend_from_slice(&w(1));
    r.extend_from_slice(&c);
    let ev = citrate_membership_prover::registry::decode_revoked(&r).expect("decode");
    assert_eq!(
        ev,
        RegistryEvent::Revoked {
            commitments: vec![c],
            rev_log: [8u8; 32]
        }
    );
    assert!(citrate_membership_prover::registry::decode_added(&d[..100]).is_err());
}

// ------------------------------------------------------------------------------ calldata

#[test]
fn mint_calldata_layout() {
    let p = honest(11);
    let attestor = [0xaa; 20];
    let to = [0xbb; 20];
    let cd = mint::mint_calldata(&attestor, &p, &to);
    assert_eq!(&cd[..4], &mint::mint_selector());
    assert_eq!(&cd[4 + 12..4 + 32], &attestor);
    assert_eq!(cd[4 + 32 + 31], 0x60);
    assert_eq!(&cd[4 + 64 + 12..4 + 96], &to);
    let t = 4 + 96;
    assert_eq!(&cd[t..t + 32], &m::digest_to_bytes32(&p.root()));
    assert_eq!(&cd[t + 32..t + 64], &m::digest_to_bytes32(&p.nullifier()));
    assert_eq!(cd[t + 64 + 31], 0x60);
    let len = u64::from_be_bytes(cd[t + 96 + 24..t + 128].try_into().expect("8")) as usize;
    assert_eq!(len, p.proof.len());
    assert_eq!(&cd[t + 128..t + 128 + len], &p.proof[..]);
    assert_eq!((cd.len() - 4) % 32, 0);
    // the whole mint transaction stays under the 1 MiB rule for 0x0131 calls
    assert!(cd.len() < (1 << 20), "{} bytes", cd.len());
}

#[test]
fn mint_selector_is_pinned() {
    assert_eq!(
        mint::MINT_SIGNATURE,
        "mint(address,(bytes32,bytes32,bytes),address)"
    );
    assert_eq!(hex::encode(mint::mint_selector()), PINNED_SELECTOR);
}
const PINNED_SELECTOR: &str = "a5553103";

// ------------------------------------------------------------------------------ seed hygiene

#[test]
fn seed_debug_is_redacted_and_from_bytes_wipes_the_source() {
    let mut raw = [0x42u8; 32];
    let s = MemberSeed::from_bytes(&mut raw);
    assert_eq!(raw, [0u8; 32], "the caller's copy is wiped");
    let dbg = format!("{s:?} {:?}", s.secret());
    assert!(!dbg.contains("42") && !dbg.contains("66"), "{dbg}");
    assert!(dbg.contains("redacted"));
}

// Compile-time: MemberSeed and Secret are neither Clone nor serde-serializable. If either ever
// gains the trait, `<T as NotX<_>>::ok` becomes ambiguous and this test file stops compiling.
trait NotClone<A> {
    fn ok() {}
}
impl<T: ?Sized> NotClone<()> for T {}
struct IsClone;
impl<T: Clone> NotClone<IsClone> for T {}
trait NotSerialize<A> {
    fn ok() {}
}
impl<T: ?Sized> NotSerialize<()> for T {}
struct IsSerialize;
impl<T: ?Sized + serde::Serialize> NotSerialize<IsSerialize> for T {}

#[test]
fn seed_and_secret_are_not_clone_or_serialize() {
    <MemberSeed as NotClone<_>>::ok();
    <MemberSeed as NotSerialize<_>>::ok();
    <m::Secret as NotClone<_>>::ok();
    <m::Secret as NotSerialize<_>>::ok();
}

// ------------------------------------------------------------------------------ golden

/// The core-made proof committed for the cross-repo check: core verifies it here with the chain
/// crate's 0x0131 entry point, and citrate-chain's 0x0131 precompile test reads the same file.
#[test]
fn core_golden_vector_verifies_in_the_chain_verifier() {
    let raw = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/core_proof_v1.json"
    ))
    .expect("tests/fixtures/core_proof_v1.json (write it with `--ignored write_core_golden`)");
    let v: serde_json::Value = serde_json::from_str(&raw).expect("json");
    let input = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/core_proof_v1.bin"
    ))
    .expect("tests/fixtures/core_proof_v1.bin");
    m::verify_precompile_input(&input).expect("the committed core proof verifies");
    let sha: [u8; 32] = sha3::Sha3_256::digest(&input).into();
    assert_eq!(
        hex::encode(sha),
        v["precompileInputSha3_256"].as_str().expect("sha")
    );
    assert_eq!(v["airId"].as_u64(), Some(mint::AIR_ID as u64));
    assert_eq!(v["paramSet"].as_str(), Some(mint::param_set()));
}

#[test]
#[ignore = "writes tests/fixtures/core_proof_v1.{json,bin}"]
fn write_core_golden() {
    let p = honest(12);
    let input = mint::precompile_input(&p);
    let sha: [u8; 32] = sha3::Sha3_256::digest(&input).into();
    let v = serde_json::json!({
        "_comment": "B21 cross-repo golden: core_proof_v1.bin is the 0x0131 input (AIR id, 31 public limbs, proof) of a proof made by Citrate Core's in-app prover (seed 0x0c x 32, member at index 2 of a 5-leaf tree, scope 0x5c x 32, message 0x3a x 32). citrate-chain's 0x0131 precompile test must accept it.",
        "airId": mint::AIR_ID,
        "paramSet": mint::param_set(),
        "statementLimbs": p.limbs().to_vec(),
        "precompileInputSha3_256": hex::encode(sha),
        "precompileInputBytes": input.len(),
    });
    std::fs::write(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/core_proof_v1.bin"
        ),
        &input,
    )
    .expect("write bin");
    std::fs::write(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/core_proof_v1.json"
        ),
        serde_json::to_string_pretty(&v).expect("json") + "\n",
    )
    .expect("write");
}

#[test]
#[ignore = "benchmark: prints prove/verify timings on the 4-thread prover pool"]
fn bench_prove_on_four_threads() {
    let mut ms = vec![];
    let mut size = 0;
    for _ in 0..7 {
        let p = honest(13);
        ms.push(p.prove_ms);
        size = p.proof.len();
    }
    ms.sort();
    let p = honest(13);
    let input = mint::precompile_input(&p);
    let t = std::time::Instant::now();
    for _ in 0..10 {
        m::verify_precompile_input(&input).expect("verify");
    }
    println!(
        "BENCH prove_ms_median={} prove_ms_min={} proof_bytes={} verify_ms_avg={:.2} threads={}",
        ms[ms.len() / 2],
        ms[0],
        size,
        t.elapsed().as_secs_f64() * 100.0,
        mint::PROVER_THREADS
    );
}
