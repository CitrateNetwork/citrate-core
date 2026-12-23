//! PROVE-066: the member's path comes from identity (a hint) and is checked against the chain
//! (the authority) before it is proved with. Red first: written before `src/path.rs`.
//!
//! Run in release (`cargo test --release -p citrate-membership-prover`): the end-to-end test makes
//! one B-proven proof.

use citrate_membership_prover::mint;
use citrate_membership_prover::path::{self, ChainCheck, PathError, PathHint};
use citrate_membership_prover::seed::MemberSeed;
use citrate_membership_prover::stark::{self as m, Limbs as Digest};
use serde_json::{json, Value};

const ATTESTOR: [u8; 20] = [0xa7; 20];
const SCOPE: [u8; 32] = [0x5c; 32];
const MSG: [u8; 32] = [0x3a; 32];

fn fixture() -> Value {
    let raw = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/identity_tree_paths.json"
    ))
    .expect("tests/fixtures/identity_tree_paths.json");
    serde_json::from_str(&raw).expect("json")
}

fn bytes48(h: &str) -> [u8; 48] {
    let v = hex::decode(h.trim_start_matches("0x")).expect("hex");
    <[u8; 48]>::try_from(v.as_slice()).expect("48 bytes")
}

fn hex48(b: &[u8; 48]) -> String {
    format!("0x{}", hex::encode(b))
}

fn seed(b: u8) -> MemberSeed {
    MemberSeed::from_bytes(&mut [b; 32])
}

/// identity's `GET /membership/stark/commitment` answer for a committed, verified member
/// (citrate-identity `StarkMembershipView`), built from the shared core fixture: member seed 12
/// at index 2 of five leaves.
fn identity_answer() -> Value {
    let f = fixture();
    let c = &f["coreFixture"];
    let i = c["memberIndex"].as_u64().expect("index");
    json!({
        "status": "committed",
        "kycStatus": "verified",
        "commitment": c["leaves"][i as usize],
        "attestor": format!("0x{}", hex::encode(ATTESTOR)),
        "scope": 1,
        "leafIndex": i,
        "root": c["root"],
        "siblings": c["siblings"],
        "pathIndex": i,
    })
}

fn hint() -> PathHint {
    PathHint::from_identity(&identity_answer().to_string()).expect("identity's path parses")
}

fn ours() -> Digest {
    seed(12).commitment()
}

/// What the registry answers when identity's path is good: the root is current, the commitment
/// was added by this attestor and is live, five leaves posted.
fn chain_ok(h: &PathHint) -> ChainCheck {
    ChainCheck {
        current_root: h.root,
        root_known: true,
        root_superseded_at: 0,
        count: 5,
        committed_by: ATTESTOR,
        revoked: false,
    }
}

// ------------------------------------------------------------------------------ the good path

/// Every live path in identity's shared tree vectors gives its tree's root with the circuit's own
/// node hash (`citrate_stark::member::root_from_path`): the format identity serves and the hash
/// core proves with agree.
#[test]
fn identity_tree_vector_paths_verify_with_the_circuit_hash() {
    let f = fixture();
    let mut checked = 0;
    for t in f["trees"].as_array().expect("trees") {
        let leaves: Vec<String> = t["leaves"]
            .as_array()
            .expect("leaves")
            .iter()
            .map(|l| l.as_str().expect("hex").to_string())
            .collect();
        let revoked: Vec<u64> = t["revoked"]
            .as_array()
            .expect("revoked")
            .iter()
            .map(|r| r.as_u64().expect("index"))
            .collect();
        let root = t["root"].as_str().expect("root");
        for p in t["paths"].as_array().expect("paths") {
            let index = p["index"].as_u64().expect("index");
            let leaf = &leaves[index as usize];
            let answer = json!({
                "status": "committed", "kycStatus": "verified", "commitment": leaf,
                "attestor": format!("0x{}", hex::encode(ATTESTOR)), "scope": 1,
                "leafIndex": index, "root": root, "siblings": p["siblings"], "pathIndex": index,
            });
            let h = PathHint::from_identity(&answer.to_string()).expect("parses");
            let ours = m::digest_from_bytes(&bytes48(leaf)).expect("canonical");
            if revoked.contains(&index) {
                // A revoked leaf is the zero digest in the tree: its old commitment no longer
                // gives the root.
                assert_eq!(
                    path::check_hint(&h, &ours).err(),
                    Some(PathError::PathMismatch),
                    "revoked leaf {index} of a {}-leaf tree",
                    leaves.len()
                );
            } else {
                let (mp, r) = path::check_hint(&h, &ours).expect("a live path verifies");
                assert_eq!(m::digest_to_bytes(&r), bytes48(root));
                assert_eq!(m::root_from_path(&ours, &mp), r);
                assert_eq!(mp.index as u64, index);
                checked += 1;
            }
        }
    }
    assert!(checked >= 15, "checked {checked} live paths");
}

/// End to end: identity's answer for member 12, checked against a chain that agrees, proves, and
/// the proof passes the same check precompile 0x0131 runs.
#[test]
fn a_good_identity_path_checks_out_against_the_chain_and_proves() {
    let h = hint();
    let (mp, root) = path::check_hint(&h, &ours()).expect("the path gives its root");
    path::check_chain(&h, &ATTESTOR, &chain_ok(&h)).expect("the chain agrees");
    let p = mint::prove_mint(seed(12), &mp, &root, &SCOPE, &MSG, &mut |_| {}).expect("prove");
    m::verify_precompile_input(&mint::precompile_input(&p)).expect("0x0131 accepts");
    assert_eq!(
        p.root(),
        root,
        "the proof is against the chain's current root"
    );
}

// ------------------------------------------------------------------------------ refusals

#[test]
fn a_tampered_sibling_is_refused() {
    for level in [0usize, 1, 7, 19] {
        let mut h = hint();
        h.siblings[level][47] ^= 1;
        // Keep the limb canonical: flip the low bit of the last limb (< p either way).
        assert_eq!(
            path::check_hint(&h, &ours()).err(),
            Some(PathError::PathMismatch),
            "sibling at level {level}"
        );
    }
    // A sibling swapped for another level's.
    let mut h = hint();
    h.siblings.swap(2, 3);
    assert_eq!(
        path::check_hint(&h, &ours()).err(),
        Some(PathError::PathMismatch)
    );
}

#[test]
fn a_wrong_root_is_refused() {
    // identity names a root its own path does not give.
    let f = fixture();
    let mut h = hint();
    h.root = bytes48(f["trees"][7]["root"].as_str().expect("root"));
    assert_eq!(
        path::check_hint(&h, &ours()).err(),
        Some(PathError::PathMismatch)
    );
    // The path is self-consistent, but the attestor never posted that root on chain.
    let h = hint();
    let mut c = chain_ok(&h);
    c.current_root = bytes48(f["trees"][7]["root"].as_str().expect("root"));
    c.root_known = false;
    assert_eq!(
        path::check_chain(&h, &ATTESTOR, &c).err(),
        Some(PathError::UnknownRoot)
    );
    // The registry's current root is the empty tree (every leaf revoked).
    let mut c = chain_ok(&h);
    c.current_root = [0u8; 48];
    c.root_known = true;
    c.root_superseded_at = 1_700_000_000;
    assert_eq!(
        path::check_chain(&h, &ATTESTOR, &c).err(),
        Some(PathError::StaleRoot)
    );
    // The zero digest is never a root to prove against.
    let mut h = hint();
    h.root = [0u8; 48];
    assert!(matches!(
        path::check_hint(&h, &ours()).err(),
        Some(PathError::Malformed(_))
    ));
}

#[test]
fn a_stale_root_is_refused() {
    let f = fixture();
    let h = hint();
    let mut c = chain_ok(&h);
    // A later batch replaced the root identity served: posted once, superseded since.
    c.current_root = bytes48(f["trees"][6]["root"].as_str().expect("root"));
    c.root_known = true;
    c.root_superseded_at = 1_766_000_000;
    assert_eq!(
        path::check_chain(&h, &ATTESTOR, &c).err(),
        Some(PathError::StaleRoot)
    );
    // The registry reports the served root superseded even though it still reads as current
    // (inconsistent answers): refused, not trusted.
    let mut c = chain_ok(&h);
    c.root_superseded_at = 1;
    assert_eq!(
        path::check_chain(&h, &ATTESTOR, &c).err(),
        Some(PathError::StaleRoot)
    );
    // The served root reads as current but the registry says it was never posted.
    let mut c = chain_ok(&h);
    c.root_known = false;
    assert_eq!(
        path::check_chain(&h, &ATTESTOR, &c).err(),
        Some(PathError::UnknownRoot)
    );
}

#[test]
fn a_leaf_mismatch_is_refused() {
    // identity answers for another member's commitment.
    assert_eq!(
        path::check_hint(&hint(), &seed(13).commitment()).err(),
        Some(PathError::NotOurs)
    );
    // The path claims another slot (index 3) for this member's commitment (at index 2).
    let mut h = hint();
    h.leaf_index = 3;
    h.path_index = 3;
    assert_eq!(
        path::check_hint(&h, &ours()).err(),
        Some(PathError::PathMismatch)
    );
    // leafIndex and pathIndex disagree.
    let mut h = hint();
    h.leaf_index = 4;
    assert_eq!(
        path::check_hint(&h, &ours()).err(),
        Some(PathError::IndexMismatch)
    );
    // The registry has no such commitment for this attestor.
    let h = hint();
    let mut c = chain_ok(&h);
    c.committed_by = [0u8; 20];
    assert_eq!(
        path::check_chain(&h, &ATTESTOR, &c).err(),
        Some(PathError::NotOnChain)
    );
    // ... or it names another attestor.
    let mut c = chain_ok(&h);
    c.committed_by = [0x11; 20];
    assert_eq!(
        path::check_chain(&h, &ATTESTOR, &c).err(),
        Some(PathError::NotOnChain)
    );
    // The registry has revoked it.
    let mut c = chain_ok(&h);
    c.revoked = true;
    assert_eq!(
        path::check_chain(&h, &ATTESTOR, &c).err(),
        Some(PathError::Revoked)
    );
    // The leaf index is past the registry's commitment count.
    let mut c = chain_ok(&h);
    c.count = 2;
    assert_eq!(
        path::check_chain(&h, &ATTESTOR, &c).err(),
        Some(PathError::IndexOutOfRange)
    );
}

// ------------------------------------------------------------------------------ identity's answer

#[test]
fn identity_answers_without_a_usable_path_are_refused_by_name() {
    // queued, revoked, and committed with the path withheld (no current verification).
    for (status, drop) in [
        ("queued", vec!["leafIndex", "root", "siblings", "pathIndex"]),
        (
            "revoked",
            vec!["leafIndex", "root", "siblings", "pathIndex"],
        ),
        ("committed", vec!["root", "siblings", "pathIndex"]),
    ] {
        let mut a = identity_answer();
        a["status"] = json!(status);
        for k in drop {
            a.as_object_mut().expect("object").remove(k);
        }
        assert_eq!(
            PathHint::from_identity(&a.to_string()).err(),
            Some(PathError::NoPath),
            "{status}"
        );
    }
    let malformed = |f: &dyn Fn(&mut Value)| {
        let mut a = identity_answer();
        f(&mut a);
        PathHint::from_identity(&a.to_string()).err()
    };
    let is_malformed = |e: Option<PathError>| matches!(e, Some(PathError::Malformed(_)));
    assert!(is_malformed(malformed(&|a| {
        a["siblings"].as_array_mut().expect("siblings").pop();
    })));
    assert!(is_malformed(malformed(
        &|a| a["siblings"][0] = json!("0x12")
    )));
    assert!(is_malformed(malformed(&|a| a["root"] = json!("zz"))));
    assert!(is_malformed(malformed(&|a| {
        // a limb of 0xffffffff is not a KoalaBear field element
        a["siblings"][5] = json!(format!("0x{}", "ff".repeat(48)))
    })));
    assert!(is_malformed(malformed(
        &|a| a["pathIndex"] = json!(1u64 << 20)
    )));
    assert!(is_malformed(malformed(&|a| a["commitment"] = json!(42))));
    assert_eq!(
        PathHint::from_identity("not json").err(),
        Some(PathError::Malformed("answer is not JSON"))
    );
    // The good answer round-trips its values.
    let h = hint();
    let a = identity_answer();
    assert_eq!(hex48(&h.root), a["root"].as_str().expect("root"));
    assert_eq!(h.siblings.len(), m::DEPTH);
    assert_eq!((h.leaf_index, h.path_index), (2, 2));
}

#[test]
fn every_refusal_has_its_own_code_and_says_nothing_was_proved() {
    let all = [
        PathError::NoPath,
        PathError::Malformed("x"),
        PathError::NotOurs,
        PathError::IndexMismatch,
        PathError::PathMismatch,
        PathError::UnknownRoot,
        PathError::StaleRoot,
        PathError::IndexOutOfRange,
        PathError::NotOnChain,
        PathError::Revoked,
    ];
    let codes: std::collections::BTreeSet<&str> = all.iter().map(|e| e.code()).collect();
    assert_eq!(codes.len(), all.len(), "codes are distinct");
    for e in &all {
        assert!(
            e.code()
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_'),
            "{}",
            e.code()
        );
        assert!(e.to_string().contains("nothing was proved"), "{e}");
    }
}
