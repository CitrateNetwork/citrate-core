//! TOK1B I3-4: membership proofs made in core. A proof made here carries the chain #525 vector's
//! public inputs and verifies like the chain verifier; a wrong secret makes no proof; a tampered or
//! mismatched artifact is refused before use; secrets never print.
//!
//! The depth-2 production artifacts (pinned, 3.3 MB) are committed under tests/fixtures so CI runs
//! the prover; the depth-20 run (the depth of the chain vectors) uses CITRATE_ZK_ARTIFACT_DIR.

use citrate_zk_membership::artifact::{self, ArtifactError, ArtifactKind, PinnedArtifact};
use citrate_zk_membership::field::{mint_message, parse_address, sbt_scope, U256};
use citrate_zk_membership::prove::{prove_membership, MembershipStatement, ProveError};
use citrate_zk_membership::secret::{SecretScalar, BABYJUB_SUBGROUP_ORDER};
use citrate_zk_membership::witness::{self, PublicPathInputs, WitnessError};
use citrate_zk_membership::zkey::ZkeyError;
use citrate_zk_membership::{verify_membership, verify_proof, VerifyingKeys};
use serde_json::Value;

const INPUTS: &str = include_str!("fixtures/prover_inputs_member_a.json");
const CHAIN: &str = include_str!("fixtures/chain525_semaphore_fixtures.json");
const WASM2: &[u8] = include_bytes!("fixtures/semaphore-4.13.0/semaphore-2.wasm");
const ZKEY2: &[u8] = include_bytes!("fixtures/semaphore-4.13.0/semaphore-2.zkey");

fn inputs() -> Value {
    serde_json::from_str(INPUTS).unwrap()
}

fn u(v: &Value) -> U256 {
    U256::from_dec(v.as_str().unwrap()).unwrap()
}

fn chain_mint_a_alice() -> Value {
    let c: Value = serde_json::from_str(CHAIN).unwrap();
    c["proofs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "MINT_A_ALICE")
        .unwrap()
        .clone()
}

fn artifacts2() -> (PinnedArtifact, PinnedArtifact) {
    (
        artifact::check(ArtifactKind::Wasm, 2, WASM2.to_vec()).expect("pinned depth-2 wasm"),
        artifact::check(ArtifactKind::Zkey, 2, ZKEY2.to_vec()).expect("pinned depth-2 zkey"),
    )
}

fn secret(key: &str) -> SecretScalar {
    SecretScalar::from_dec(inputs()[key].as_str().unwrap()).unwrap()
}

fn siblings(depth: u32) -> Vec<U256> {
    inputs()["by_depth"][depth.to_string()]["siblings"]
        .as_array()
        .unwrap()
        .iter()
        .map(u)
        .collect()
}

fn statement(sibs: &[U256]) -> MembershipStatement<'_> {
    let i = inputs();
    MembershipStatement {
        expected_root: u(&i["root_1"]),
        merkle_proof_length: 2,
        merkle_proof_index: 0,
        merkle_proof_siblings: sibs,
        message: u(&i["message"]),
        scope: u(&i["scope"]),
    }
}

fn path(sibs: &[U256], msg: U256, scope: U256) -> PublicPathInputs<'_> {
    PublicPathInputs {
        merkle_proof_length: 2,
        merkle_proof_index: 0,
        merkle_proof_siblings: sibs,
        message_hash: citrate_zk_membership::field::hash_to_field(&msg),
        scope_hash: citrate_zk_membership::field::hash_to_field(&scope),
    }
}

#[test]
fn the_core_witness_equals_the_snarkjs_witness() {
    let (wasm, _) = artifacts2();
    let i = inputs();
    let sibs = siblings(2);
    let w = witness::calculate(
        &wasm,
        &secret("member_a_secret_scalar"),
        &path(&sibs, u(&i["message"]), u(&i["scope"])),
    )
    .unwrap();
    assert_eq!(
        w.len() as u64,
        i["by_depth"]["2"]["witness_len"].as_u64().unwrap()
    );
    assert_eq!(
        w.fingerprint(),
        i["by_depth"]["2"]["witness_sha256"].as_str().unwrap()
    );
}

#[test]
fn a_core_proof_carries_the_chain_vector_inputs_and_verifies() {
    let (wasm, zkey) = artifacts2();
    let vks = VerifyingKeys::embedded().unwrap();
    let sibs = siblings(2);
    let st = statement(&sibs);
    let p = prove_membership(&wasm, &zkey, &vks, &secret("member_a_secret_scalar"), &st).unwrap();

    // the chain vector MINT_A_ALICE: same root, nullifier, scope and message
    let chain = chain_mint_a_alice();
    assert_eq!(p.merkle_tree_root, u(&chain["root"]));
    assert_eq!(p.nullifier, u(&chain["nullifier"]));
    assert_eq!(p.scope, u(&chain["scope"]));
    assert_eq!(st.message, u(&chain["message"]));
    assert_eq!(p.merkle_tree_depth, U256::from_u64(2));

    // the message and scope the app reads from chain are the ones the chain verifier derives
    let consumer = parse_address("0x000000000000000000000000000000000000c17a").unwrap();
    let alice = parse_address("0x00000000000000000000000000000000000A11cE").unwrap();
    assert_eq!(st.message, mint_message(31337, &consumer, &alice));
    assert_eq!(st.scope, sbt_scope(31337));

    // verifies with the chain's checks; not for another wallet; not on another chain
    assert_eq!(
        verify_membership(&vks, &p, &st.message, &sbt_scope(31337)),
        Ok(())
    );
    let bob = parse_address("0x0000000000000000000000000000000000000B0b").unwrap();
    assert!(verify_proof(&vks, &p, &mint_message(31337, &consumer, &bob)).is_err());
    assert!(verify_membership(&vks, &p, &st.message, &sbt_scope(40204)).is_err());
}

#[test]
fn proofs_are_blinded_each_time() {
    let (wasm, zkey) = artifacts2();
    let vks = VerifyingKeys::embedded().unwrap();
    let sibs = siblings(2);
    let st = statement(&sibs);
    let s = secret("member_a_secret_scalar");
    let p1 = prove_membership(&wasm, &zkey, &vks, &s, &st).unwrap();
    let p2 = prove_membership(&wasm, &zkey, &vks, &s, &st).unwrap();
    assert_ne!(p1.points, p2.points);
    assert_eq!(p1.nullifier, p2.nullifier);
    assert_eq!(verify_proof(&vks, &p2, &st.message), Ok(()));
}

#[test]
fn a_wrong_secret_makes_no_proof() {
    let (wasm, zkey) = artifacts2();
    let vks = VerifyingKeys::embedded().unwrap();
    let sibs = siblings(2);
    let st = statement(&sibs);
    // member B's secret on member A's path: the circuit's root is not the posted root
    let got = prove_membership(&wasm, &zkey, &vks, &secret("member_b_secret_scalar"), &st);
    assert_eq!(got.err(), Some(ProveError::RootMismatch));
    // a stale or wrong expected root is refused the same way
    let mut st2 = statement(&sibs);
    st2.expected_root = st2.expected_root.wrapping_add(&U256::from_u64(1));
    let got = prove_membership(&wasm, &zkey, &vks, &secret("member_a_secret_scalar"), &st2);
    assert_eq!(got.err(), Some(ProveError::RootMismatch));
}

#[test]
fn a_secret_outside_the_subgroup_is_rejected_by_the_circuit() {
    let (wasm, _) = artifacts2();
    let i = inputs();
    let sibs = siblings(2);
    let l = SecretScalar::from_dec(BABYJUB_SUBGROUP_ORDER).unwrap();
    let got = witness::calculate(&wasm, &l, &path(&sibs, u(&i["message"]), u(&i["scope"])));
    assert!(
        matches!(got, Err(WitnessError::CircuitRejected(_))),
        "{got:?}"
    );
}

#[test]
fn a_tampered_artifact_is_refused_before_use() {
    let mut z = ZKEY2.to_vec();
    let mid = z.len() / 2;
    z[mid] ^= 0x01;
    assert!(matches!(
        artifact::check(ArtifactKind::Zkey, 2, z),
        Err(ArtifactError::PinMismatch { .. })
    ));
    let mut w = WASM2.to_vec();
    w[100] ^= 0x01;
    assert!(matches!(
        artifact::check(ArtifactKind::Wasm, 2, w),
        Err(ArtifactError::PinMismatch { .. })
    ));
    // the right bytes under another depth's pin
    assert!(matches!(
        artifact::check(ArtifactKind::Zkey, 3, ZKEY2.to_vec()),
        Err(ArtifactError::PinMismatch { .. })
    ));
    // a wasm where a zkey belongs and the reverse
    assert!(matches!(
        artifact::check(ArtifactKind::Zkey, 2, WASM2.to_vec()),
        Err(ArtifactError::PinMismatch { .. })
    ));
}

#[test]
fn artifacts_of_the_wrong_kind_are_refused() {
    let (wasm, zkey) = artifacts2();
    let vks = VerifyingKeys::embedded().unwrap();
    let i = inputs();
    let sibs = siblings(2);
    let got = witness::calculate(
        &zkey,
        &secret("member_a_secret_scalar"),
        &path(&sibs, u(&i["message"]), u(&i["scope"])),
    );
    assert_eq!(got.err(), Some(WitnessError::WrongArtifact));
    let st = statement(&sibs);
    let got = prove_membership(&zkey, &wasm, &vks, &secret("member_a_secret_scalar"), &st);
    assert_eq!(got.err(), Some(ProveError::Zkey(ZkeyError::WrongArtifact)));
}

#[test]
fn bad_paths_are_refused_before_the_circuit_runs() {
    let (wasm, zkey) = artifacts2();
    let vks = VerifyingKeys::embedded().unwrap();
    let sibs = siblings(2);
    let s = secret("member_a_secret_scalar");
    // length above the depth (would prove root 0, chain A2K-05)
    let mut st = statement(&sibs);
    st.merkle_proof_length = 3;
    assert!(matches!(
        prove_membership(&wasm, &zkey, &vks, &s, &st),
        Err(ProveError::Witness(WitnessError::BadInput(_)))
    ));
    let mut st = statement(&sibs);
    st.merkle_proof_length = 0;
    assert!(matches!(
        prove_membership(&wasm, &zkey, &vks, &s, &st),
        Err(ProveError::Witness(WitnessError::BadInput(_)))
    ));
    // index beyond the path
    let mut st = statement(&sibs);
    st.merkle_proof_index = 4;
    assert!(matches!(
        prove_membership(&wasm, &zkey, &vks, &s, &st),
        Err(ProveError::Witness(WitnessError::BadInput(_)))
    ));
    // sibling count not the circuit depth
    let short = &sibs[..1];
    let st = statement(short);
    assert!(matches!(
        prove_membership(&wasm, &zkey, &vks, &s, &st),
        Err(ProveError::Witness(WitnessError::BadInput(_)))
    ));
}

#[test]
fn secrets_and_witnesses_never_print() {
    let s = secret("member_a_secret_scalar");
    assert_eq!(format!("{s:?}"), "SecretScalar(redacted)");
    let (wasm, _) = artifacts2();
    let i = inputs();
    let sibs = siblings(2);
    let w = witness::calculate(&wasm, &s, &path(&sibs, u(&i["message"]), u(&i["scope"]))).unwrap();
    let shown = format!("{w:?}");
    assert_eq!(shown, "Witness(redacted, 2008 values)");
    // the bytes constructor wipes the caller's copy
    let mut raw = U256::from_dec(i["member_a_secret_scalar"].as_str().unwrap())
        .unwrap()
        .0;
    let _s = SecretScalar::from_be_bytes(&mut raw);
    assert_eq!(raw, [0u8; 32]);
}

/// Depth 20 (the chain vectors' depth): the same witness as snarkjs and a verifying proof. Runs
/// when CITRATE_ZK_ARTIFACT_DIR holds semaphore-20.{wasm,zkey}; the build-host run records it.
#[test]
fn depth_20_core_proof_matches_snarkjs_and_verifies() {
    let Some(dir) = std::env::var_os("CITRATE_ZK_ARTIFACT_DIR") else {
        eprintln!("CITRATE_ZK_ARTIFACT_DIR unset: depth-20 prover run not done");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let wasm = artifact::load(ArtifactKind::Wasm, 20, &dir.join("semaphore-20.wasm")).unwrap();
    let zkey = artifact::load(ArtifactKind::Zkey, 20, &dir.join("semaphore-20.zkey")).unwrap();
    let vks = VerifyingKeys::embedded().unwrap();
    let i = inputs();
    let sibs = siblings(20);
    let w = witness::calculate(
        &wasm,
        &secret("member_a_secret_scalar"),
        &path(&sibs, u(&i["message"]), u(&i["scope"])),
    )
    .unwrap();
    assert_eq!(
        w.fingerprint(),
        i["by_depth"]["20"]["witness_sha256"].as_str().unwrap()
    );
    let st = statement(&sibs);
    let p = prove_membership(&wasm, &zkey, &vks, &secret("member_a_secret_scalar"), &st).unwrap();
    let chain = chain_mint_a_alice();
    assert_eq!(p.merkle_tree_root, u(&chain["root"]));
    assert_eq!(p.nullifier, u(&chain["nullifier"]));
    assert_eq!(p.merkle_tree_depth, U256::from_u64(20));
    assert_eq!(
        verify_membership(&vks, &p, &st.message, &sbt_scope(31337)),
        Ok(())
    );
}
