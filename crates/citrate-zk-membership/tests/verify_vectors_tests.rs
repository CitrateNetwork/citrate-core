//! TOK1B I3-9: the core verifier against the chain verifier's real test vectors (chain PR #525,
//! `SemaphoreFixtures.sol`, copied to tests/fixtures/chain525_semaphore_fixtures.json), plus every
//! tampering the chain suite refuses.

use citrate_zk_membership::field::{mint_message, parse_address, reproof_message, sbt_scope, U256};
use citrate_zk_membership::{
    verify_membership, verify_proof, MembershipProof, VerifyError, VerifyingKeys,
};
use serde_json::Value;

const FIXTURES: &str = include_str!("fixtures/chain525_semaphore_fixtures.json");

/// BN254 scalar modulus r and base modulus q (chain SemaphoreVerifier constants).
const R: &str = "21888242871839275222246405745257275088548364400416034343698204186575808495617";
const Q: &str = "21888242871839275222246405745257275088696311157297823662689037894645226208583";

fn fixtures() -> Value {
    serde_json::from_str(FIXTURES).expect("fixture JSON")
}

fn u(s: &str) -> U256 {
    U256::from_dec(s).expect("decimal")
}

fn sv(v: &Value) -> U256 {
    u(v.as_str().expect("string"))
}

/// (proof, raw message) for a named fixture.
fn proof(name: &str) -> (MembershipProof, U256) {
    let f = fixtures();
    let p = f["proofs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .expect(name)
        .clone();
    let pts: Vec<U256> = p["points"].as_array().unwrap().iter().map(sv).collect();
    (
        MembershipProof {
            merkle_tree_depth: U256::from_u64(p["depth"].as_u64().unwrap()),
            merkle_tree_root: sv(&p["root"]),
            nullifier: sv(&p["nullifier"]),
            scope: sv(&p["scope"]),
            points: pts.try_into().unwrap(),
        },
        sv(&p["message"]),
    )
}

/// A number the chain #525 vector name carries after `_<tag>` (`REPROOF_A_T1_N0_R2`: token id
/// `T1`, reproof nonce `N0`, root `R2`). Read from the fixture's own name, so the nonce in the
/// reproof message is the vector's, not a constant of this file.
fn vector_param(name: &str, tag: char) -> U256 {
    let entry = fixtures()["proofs"]
        .as_array()
        .and_then(|ps| ps.iter().find(|p| p["name"] == name))
        .map(|p| p["name"].as_str().unwrap().to_string())
        .unwrap_or_else(|| panic!("no chain #525 vector named {name}"));
    let part = entry
        .split('_')
        .find(|seg| {
            seg.len() > 1 && seg.starts_with(tag) && seg[1..].bytes().all(|b| b.is_ascii_digit())
        })
        .unwrap_or_else(|| panic!("vector {name} has no {tag}<n> part"));
    u(&part[1..])
}

fn vks() -> VerifyingKeys {
    VerifyingKeys::embedded().expect("embedded keys load")
}

fn addr(key: &str) -> [u8; 20] {
    parse_address(fixtures()[key].as_str().unwrap()).unwrap()
}

const VALID: [&str; 5] = [
    "MINT_A_ALICE",
    "MINT_A_BOB",
    "MINT_B_BOB",
    "REPROOF_A_T1_N0_R2",
    "REPROOF_A_T1_N0_R1",
];

#[test]
fn every_chain525_proof_verifies_in_core() {
    let k = vks();
    for name in VALID.iter().chain(["MINT_A_ALICE_WRONG_SCOPE"].iter()) {
        let (p, m) = proof(name);
        assert_eq!(verify_proof(&k, &p, &m), Ok(()), "{name}");
    }
}

#[test]
fn the_scope_check_takes_the_citrate_scope_and_refuses_another() {
    let k = vks();
    let scope = sbt_scope(fixtures()["chain_id"].as_u64().unwrap());
    for name in VALID {
        let (p, m) = proof(name);
        assert_eq!(verify_membership(&k, &p, &m, &scope), Ok(()), "{name}");
    }
    let (p, m) = proof("MINT_A_ALICE_WRONG_SCOPE");
    assert_eq!(
        verify_membership(&k, &p, &m, &scope),
        Err(VerifyError::WrongScope)
    );
    // the same proof checked against chain id 40204's scope is refused too
    let (p, m) = proof("MINT_A_ALICE");
    assert_eq!(
        verify_membership(&k, &p, &m, &sbt_scope(40204)),
        Err(VerifyError::WrongScope)
    );
}

#[test]
fn scope_and_messages_equal_the_chain_encodings() {
    let f = fixtures();
    let chain_id = f["chain_id"].as_u64().unwrap();
    let consumer = addr("consumer");
    let (alice_mint, m) = proof("MINT_A_ALICE");
    assert_eq!(sbt_scope(chain_id), alice_mint.scope);
    assert_eq!(mint_message(chain_id, &consumer, &addr("alice")), m);
    assert_eq!(
        mint_message(chain_id, &consumer, &addr("bob")),
        proof("MINT_B_BOB").1
    );
    assert_eq!(
        reproof_message(
            chain_id,
            &consumer,
            &vector_param("REPROOF_A_T1_N0_R2", 'T'),
            &vector_param("REPROOF_A_T1_N0_R2", 'N')
        ),
        proof("REPROOF_A_T1_N0_R2").1
    );
    assert_eq!(alice_mint.merkle_tree_root, sv(&f["root_1"]));
    assert_eq!(
        proof("REPROOF_A_T1_N0_R2").0.merkle_tree_root,
        sv(&f["root_2"])
    );
}

#[test]
fn a_proof_cannot_be_redirected_to_another_message() {
    let k = vks();
    let (p, _) = proof("MINT_A_ALICE");
    let bob = proof("MINT_A_BOB").1;
    assert_eq!(verify_proof(&k, &p, &bob), Err(VerifyError::InvalidProof));
    // a mint proof is not a re-proof
    let reproof = proof("REPROOF_A_T1_N0_R1").1;
    assert_eq!(
        verify_proof(&k, &p, &reproof),
        Err(VerifyError::InvalidProof)
    );
}

#[test]
fn changed_public_inputs_fail() {
    let k = vks();
    let (p, m) = proof("MINT_A_ALICE");
    let one = U256::from_u64(1);

    let mut q = p.clone();
    q.nullifier = q.nullifier.wrapping_add(&one);
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::InvalidProof));

    // another posted root (same members plus D) is not the root the proof was made for
    let mut q = p.clone();
    q.merkle_tree_root = proof("REPROOF_A_T1_N0_R2").0.merkle_tree_root;
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::InvalidProof));

    let mut q = p.clone();
    q.merkle_tree_root = U256::ZERO;
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::RootZero));

    // another scope with the same proof
    let mut q = p.clone();
    q.scope = q.scope.wrapping_add(&one);
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::InvalidProof));
}

#[test]
fn non_canonical_signals_are_refused_not_reduced() {
    let k = vks();
    let (p, m) = proof("MINT_A_ALICE");
    let r = u(R);
    let mut q = p.clone();
    q.nullifier = q.nullifier.wrapping_add(&r); // n + r: congruent, refused like checkField
    assert_eq!(
        verify_proof(&k, &q, &m),
        Err(VerifyError::NonCanonicalSignal("nullifier"))
    );
    let mut q = p.clone();
    q.merkle_tree_root = q.merkle_tree_root.wrapping_add(&r);
    assert_eq!(
        verify_proof(&k, &q, &m),
        Err(VerifyError::NonCanonicalSignal("root"))
    );
}

#[test]
fn depth_outside_1_to_32_or_the_wrong_key_fails() {
    let k = vks();
    let (p, m) = proof("MINT_A_ALICE");
    for d in [0u64, 33, 1 << 40] {
        let mut q = p.clone();
        q.merkle_tree_depth = U256::from_u64(d);
        assert_eq!(
            verify_proof(&k, &q, &m),
            Err(VerifyError::DepthNotSupported),
            "depth {d}"
        );
    }
    let mut q = p.clone();
    q.merkle_tree_depth = U256([0xff; 32]);
    assert_eq!(
        verify_proof(&k, &q, &m),
        Err(VerifyError::DepthNotSupported)
    );
    for d in [19u64, 21, 32, 1] {
        let mut q = p.clone();
        q.merkle_tree_depth = U256::from_u64(d);
        assert_eq!(
            verify_proof(&k, &q, &m),
            Err(VerifyError::InvalidProof),
            "depth {d} key"
        );
    }
}

#[test]
fn every_tampered_point_word_is_refused() {
    let k = vks();
    let (p, m) = proof("MINT_A_ALICE");
    let one = U256::from_u64(1);
    for i in 0..8 {
        let mut q = p.clone();
        q.points[i] = q.points[i].wrapping_add(&one);
        let got = verify_proof(&k, &q, &m);
        assert!(
            matches!(
                got,
                Err(VerifyError::BadPoint(_)) | Err(VerifyError::InvalidProof)
            ),
            "word {i}: {got:?}"
        );
    }
}

#[test]
fn non_canonical_coordinates_zero_points_and_swapped_g2_order_are_refused() {
    let k = vks();
    let (p, m) = proof("MINT_A_ALICE");
    let qm = u(Q);
    // x + q is congruent to x but non-canonical: refused, as the precompile refuses it
    for (i, which) in [(0usize, "A"), (2, "B"), (6, "C")] {
        let mut q = p.clone();
        q.points[i] = q.points[i].wrapping_add(&qm);
        assert_eq!(
            verify_proof(&k, &q, &m),
            Err(VerifyError::BadPoint(which)),
            "word {i}"
        );
    }
    let mut q = p.clone();
    q.points = [U256::ZERO; 8];
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::BadPoint("A")));
    let mut q = p.clone();
    q.points[2..6].copy_from_slice(&[U256::ZERO; 4]);
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::BadPoint("B")));
    // snarkjs order (c0 first) where Solidity order (c1 first) is expected
    let mut q = p.clone();
    q.points.swap(2, 3);
    q.points.swap(4, 5);
    assert!(matches!(
        verify_proof(&k, &q, &m),
        Err(VerifyError::BadPoint("B")) | Err(VerifyError::InvalidProof)
    ));
}

#[test]
fn proof_a_and_c_swapped_or_negated_fails() {
    let k = vks();
    let (p, m) = proof("MINT_A_ALICE");
    let mut q = p.clone();
    q.points.swap(0, 6);
    q.points.swap(1, 7);
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::InvalidProof));
    // -A = (x, q - y): a valid point, an invalid proof
    let mut q = p.clone();
    let y = q.points[1];
    let neg = {
        // q - y via (q + (2^256 - y)) mod 2^256
        let mut inv = [0u8; 32];
        for (o, b) in inv.iter_mut().zip(y.0.iter()) {
            *o = !b;
        }
        u(Q).wrapping_add(&U256(inv))
            .wrapping_add(&U256::from_u64(1))
    };
    q.points[1] = neg;
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::InvalidProof));
}

#[test]
fn proof_from_another_member_does_not_carry_a_different_nullifier() {
    // A and B prove for the same message: their nullifiers differ, and swapping them fails.
    let k = vks();
    let (a, m) = proof("MINT_A_BOB");
    let (b, mb) = proof("MINT_B_BOB");
    assert_eq!(m, mb);
    assert_ne!(a.nullifier, b.nullifier);
    let mut q = a.clone();
    q.nullifier = b.nullifier;
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::InvalidProof));
    // the same secret keeps one nullifier across messages and roots (one secret, one SBT)
    assert_eq!(proof("MINT_A_ALICE").0.nullifier, a.nullifier);
    assert_eq!(proof("REPROOF_A_T1_N0_R2").0.nullifier, a.nullifier);
}

#[test]
fn a_g2_point_on_the_curve_but_outside_the_subgroup_is_refused() {
    // BN254 G2 has a large cofactor: a point on the twist found from an x coordinate is almost
    // never in the prime-order subgroup. The 0x08 precompile refuses it; so does core.
    use ark_bn254::{Fq, Fq2, G2Affine};
    use ark_ff::{BigInteger, PrimeField};
    let k = vks();
    let (p, m) = proof("MINT_A_ALICE");
    let to_u = |v: &Fq| {
        let b = v.into_bigint().to_bytes_be();
        let mut w = [0u8; 32];
        w.copy_from_slice(&b);
        U256(w)
    };
    let mut found = None;
    for i in 1u64..200 {
        let x = Fq2::new(Fq::from(i), Fq::from(7u64));
        if let Some(pt) = G2Affine::get_point_from_x_unchecked(x, false) {
            if pt.is_on_curve() && !pt.is_in_correct_subgroup_assuming_on_curve() {
                found = Some(pt);
                break;
            }
        }
    }
    let pt = found.expect("an on-curve, out-of-subgroup G2 point");
    let mut q = p.clone();
    q.points[2] = to_u(&pt.x.c1);
    q.points[3] = to_u(&pt.x.c0);
    q.points[4] = to_u(&pt.y.c1);
    q.points[5] = to_u(&pt.y.c0);
    assert_eq!(verify_proof(&k, &q, &m), Err(VerifyError::BadPoint("B")));
}
