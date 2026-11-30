//! TOK1B I3-4 / I3-9: a circuit artifact or key file that does not hash to its pin is refused
//! before anything parses it; the pin table equals chain PR #525's (docs/tok1b/I3-1 section 3).

use citrate_zk_membership::artifact::{self, ArtifactError, ArtifactKind, MAX_ARTIFACT_BYTES};
use citrate_zk_membership::field::U256;
use citrate_zk_membership::pins::{VK_JSON_SHA256, WASM_SHA256, ZKEY_SHA256};
use citrate_zk_membership::vk::{VerifyingKeys, VkError, EMBEDDED_VK_JSON};
use sha2::{Digest, Sha256};

/// sha256 over "<depth> <wasm sha256> <zkey sha256>\n" for depth 1..32, computed from the rows of
/// citrate-chain docs/tok1b/I3-1_MEMBERSHIP_CIRCUIT.md section 3 at PR #525 head 444e69c2.
const CHAIN525_PIN_TABLE_DIGEST: &str = "8268a7d949c749354436c889615f8503805fd5b91fb66c90b392cae66835d784";

#[test]
fn pin_table_equals_the_chain_doc_table() {
    let mut s = String::new();
    for d in 0..32 {
        s.push_str(&format!("{} {} {}\n", d + 1, WASM_SHA256[d], ZKEY_SHA256[d]));
    }
    assert_eq!(hex::encode(Sha256::digest(s.as_bytes())), CHAIN525_PIN_TABLE_DIGEST);
}

#[test]
fn pins_are_lowercase_sha256_and_distinct() {
    let all: Vec<&str> = WASM_SHA256.iter().chain(ZKEY_SHA256.iter()).copied().chain([VK_JSON_SHA256]).collect();
    for p in &all {
        assert_eq!(p.len(), 64, "{p}");
        assert!(p.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)), "{p}");
    }
    let mut sorted = all.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), all.len());
}

#[test]
fn depth_20_pins_match_x6() {
    // X6 item (1) names d=20: wasm 6f71e555...44ee, zkey 33f9a067...c2cc.
    let w = artifact::pin(ArtifactKind::Wasm, 20).unwrap();
    let z = artifact::pin(ArtifactKind::Zkey, 20).unwrap();
    assert!(w.starts_with("6f71e555") && w.ends_with("44ee"));
    assert!(z.starts_with("33f9a067") && z.ends_with("c2cc"));
}

#[test]
fn embedded_keys_hash_to_the_pin_and_load() {
    assert_eq!(hex::encode(Sha256::digest(EMBEDDED_VK_JSON)), VK_JSON_SHA256);
    VerifyingKeys::embedded().expect("embedded keys");
}

#[test]
fn embedded_keys_equal_the_chain_verifier_constants() {
    // citrate-chain contracts/src/identity/zk/vendor/semaphore-4.14.5/base/SemaphoreVerifier.sol
    let u = |s: &str| U256::from_dec(s).unwrap();
    let k = VerifyingKeys::embedded().unwrap();
    assert_eq!(
        k.alpha_xy(),
        (
            u("16428432848801857252194528405604668803277877773566238944394625302971855135431"),
            u("16846502678714586896801519656441059708016666274385668027902869494772365009666")
        )
    );
    assert_eq!(
        k.beta_solidity(),
        [
            u("3182164110458002340215786955198810119980427837186618912744689678939861918171"),
            u("16348171800823588416173124589066524623406261996681292662100840445103873053252"),
            u("4920802715848186258981584729175884379674325733638798907835771393452862684714"),
            u("19687132236965066906216944365591810874384658708175106803089633851114028275753"),
        ]
    );
    assert_eq!(
        k.gamma_solidity(),
        [
            u("11559732032986387107991004021392285783925812861821192530917403151452391805634"),
            u("10857046999023057135944570762232829481370756359578518086990519993285655852781"),
            u("4082367875863433681332203403145435568316851327593401208105741076214120093531"),
            u("8495653923123431417604973247489272438418190587263600148770280649306958101930"),
        ]
    );
}

#[test]
fn a_tampered_key_file_is_refused_before_it_is_parsed() {
    // one changed byte: refused on the hash, not on content
    let mut bytes = EMBEDDED_VK_JSON.to_vec();
    let i = bytes.iter().position(|&b| b == b'7').unwrap();
    bytes[i] = b'8';
    assert!(matches!(VerifyingKeys::from_pinned_json(&bytes), Err(VkError::PinMismatch(_))));
    // garbage is refused on the hash too, never reaching the JSON parser
    assert!(matches!(VerifyingKeys::from_pinned_json(b"{not json"), Err(VkError::PinMismatch(_))));
    assert!(matches!(VerifyingKeys::from_pinned_json(b""), Err(VkError::PinMismatch(_))));
}

#[test]
fn a_tampered_or_substituted_artifact_is_refused_before_use() {
    for kind in [ArtifactKind::Wasm, ArtifactKind::Zkey] {
        match artifact::check(kind, 20, b"\0asm not the pinned circuit".to_vec()) {
            Err(ArtifactError::PinMismatch { kind: k, depth: 20, got }) => {
                assert_eq!(k, kind);
                assert_eq!(got.len(), 64);
            }
            other => panic!("expected PinMismatch, got {:?}", other.map(|a| a.depth())),
        }
    }
    // the right bytes for one depth are not accepted for another (sha of depth 20's pin is not 19's)
    assert_ne!(artifact::pin(ArtifactKind::Zkey, 19).unwrap(), artifact::pin(ArtifactKind::Zkey, 20).unwrap());
}

#[test]
fn unsupported_depths_have_no_pin_and_no_url() {
    for d in [0u32, 33, u32::MAX] {
        assert_eq!(artifact::pin(ArtifactKind::Wasm, d), Err(ArtifactError::DepthNotSupported(d)));
        assert_eq!(artifact::source_url(ArtifactKind::Zkey, d), Err(ArtifactError::DepthNotSupported(d)));
        assert!(matches!(artifact::check(ArtifactKind::Zkey, d, vec![]), Err(ArtifactError::DepthNotSupported(_))));
    }
    assert_eq!(
        artifact::source_url(ArtifactKind::Zkey, 20).unwrap(),
        "https://snark-artifacts.pse.dev/semaphore/4.13.0/semaphore-20.zkey"
    );
}

#[test]
fn load_refuses_a_missing_oversized_or_tampered_file() {
    let dir = std::env::temp_dir().join(format!("citrate-zk-membership-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let missing = dir.join("missing.wasm");
    assert!(matches!(artifact::load(ArtifactKind::Wasm, 20, &missing), Err(ArtifactError::Io(_))));

    let tampered = dir.join("semaphore-20.wasm");
    std::fs::write(&tampered, b"\0asm\x01\0\0\0").unwrap();
    assert!(matches!(artifact::load(ArtifactKind::Wasm, 20, &tampered), Err(ArtifactError::PinMismatch { .. })));

    let big = dir.join("big.zkey");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(MAX_ARTIFACT_BYTES + 1).unwrap();
    assert_eq!(artifact::load(ArtifactKind::Zkey, 20, &big).err(), Some(ArtifactError::TooLarge(MAX_ARTIFACT_BYTES + 1)));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// With the real files at hand (`CITRATE_ZK_ARTIFACT_DIR` holding semaphore-<d>.{wasm,zkey}, fetched
/// from the source URLs), each passes and the same file with one flipped byte is refused. CI runs
/// the synthetic tests above; the build-host run sets the directory and records the result.
#[test]
fn real_artifacts_pass_and_one_flipped_byte_is_refused() {
    let Some(dir) = std::env::var_os("CITRATE_ZK_ARTIFACT_DIR") else {
        eprintln!("CITRATE_ZK_ARTIFACT_DIR unset: real-artifact check not run");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let mut seen = 0;
    for d in 1..=32u32 {
        for kind in [ArtifactKind::Wasm, ArtifactKind::Zkey] {
            let path = dir.join(format!("semaphore-{d}.{}", kind.extension()));
            if !path.exists() {
                continue;
            }
            seen += 1;
            let ok = artifact::load(kind, d, &path).expect("pinned file loads");
            let mut bytes = ok.bytes().to_vec();
            let mid = bytes.len() / 2;
            bytes[mid] ^= 0x01;
            assert!(matches!(artifact::check(kind, d, bytes), Err(ArtifactError::PinMismatch { .. })));
        }
    }
    assert!(seen > 0, "CITRATE_ZK_ARTIFACT_DIR is set but holds no semaphore-<d> files");
}
