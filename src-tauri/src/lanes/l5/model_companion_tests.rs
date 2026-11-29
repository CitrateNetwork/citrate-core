// L5-WP07 (planset v060, L5 section 4): the pinned Gemma 4 vision projectors (E5) and their
// download through the same pinned, resumable, sha-verified path as the model. Nothing here
// touches the network: the transport is in memory.

use super::model_companion::{
    companion_for, companion_url, download_companion, verified_companion, COMPANIONS,
};

/// Serves `body` from any offset (a resumable source).
struct Mem(Vec<u8>);

impl crate::model::ModelTransport for Mem {
    fn total_size(&self) -> std::result::Result<u64, crate::model::ModelError> {
        Ok(self.0.len() as u64)
    }
    fn get_from(
        &self,
        offset: u64,
    ) -> std::result::Result<Box<dyn std::io::Read + Send>, crate::model::ModelError> {
        let start = (offset as usize).min(self.0.len());
        Ok(Box::new(std::io::Cursor::new(self.0[start..].to_vec())))
    }
}

fn tmp(tag: &str) -> std::path::PathBuf {
    let n: u64 = rand::random();
    let d = std::env::temp_dir().join(format!("citrate-core-companion-{tag}-{n:016x}"));
    std::fs::create_dir_all(&d).expect("tmp");
    d
}

#[test]
fn companion_pins_match_the_hf_tree_fixture() {
    // E5: the projector of each pinned onboarding model, at the same repo and commit.
    let e4b = companion_for(crate::model::DEFAULT_PIN.file).expect("E4B projector");
    assert_eq!(e4b.file, "mmproj-gemma-4-E4B-it-Q8_0.gguf");
    assert_eq!(e4b.size_bytes, 559_874_848);
    assert_eq!(
        e4b.sha256,
        "9257f21a0f5358204b4a612cff83fad2e56412f4f607f0049331ce60c0cf9d34"
    );
    assert_eq!(
        (e4b.hf_repo, e4b.hf_revision),
        (
            crate::model::DEFAULT_PIN.hf_repo,
            crate::model::DEFAULT_PIN.hf_revision
        )
    );
    let e2b = companion_for(crate::model::SMALL_PIN.file).expect("E2B projector");
    assert_eq!(e2b.file, "mmproj-gemma-4-E2B-it-Q8_0.gguf");
    assert_eq!(e2b.size_bytes, 557_368_096);
    assert_eq!(
        e2b.sha256,
        "042cc2561806cd3b5cb5efb25cab76911e3100c43cc09d854904f921924b1429"
    );
    assert_eq!(
        (e2b.hf_repo, e2b.hf_revision),
        (
            crate::model::SMALL_PIN.hf_repo,
            crate::model::SMALL_PIN.hf_revision
        )
    );
    assert_eq!(COMPANIONS.len(), 2);
    assert!(
        companion_for("other-Q4_0.gguf").is_none(),
        "no projector is guessed for another model"
    );
    for c in COMPANIONS {
        assert!(
            c.sha256.len() == 64
                && c.sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert!(c.hf_revision.len() == 40);
    }
}

#[test]
fn companion_download_uses_pinned_revision_and_sidecar() {
    let e4b = companion_for(crate::model::DEFAULT_PIN.file).expect("pin");
    assert_eq!(
        companion_url(e4b),
        "https://huggingface.co/ggml-org/gemma-4-E4B-it-GGUF/resolve/8903cb408c7df39cde2ed15fac397e6d7be92951/mmproj-gemma-4-E4B-it-Q8_0.gguf"
    );
    // Through the model download path: bytes that do not match the pinned sha never verify.
    let dir = tmp("dl");
    let wrong = b"GGUF not the projector".to_vec();
    assert!(download_companion(&dir, e4b, Box::new(Mem(wrong)), |_, _| {}).is_err());
    assert!(verified_companion(&dir, crate::model::DEFAULT_PIN.file).is_none());
    assert!(!dir.join(e4b.file).exists() || !crate::model::is_file_ready(&dir, e4b.file));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unverified_companion_is_never_passed() {
    let dir = tmp("unverified");
    let e4b = companion_for(crate::model::DEFAULT_PIN.file).expect("pin");
    // A file under the projector's name that was never verified is not offered to llama-server.
    std::fs::write(dir.join(e4b.file), b"GGUF").expect("write");
    assert!(verified_companion(&dir, crate::model::DEFAULT_PIN.file).is_none());
    // Verified, but against another sha (another file under the same name): not offered either.
    std::fs::write(
        dir.join(format!("{}.status.json", e4b.file)),
        br#"{"verified":true,"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}"#,
    )
    .expect("status");
    assert!(verified_companion(&dir, crate::model::DEFAULT_PIN.file).is_none());
    // Verified against the pinned sha: offered, as the path in the models dir.
    std::fs::write(
        dir.join(format!("{}.status.json", e4b.file)),
        format!(r#"{{"verified":true,"sha256":"{}"}}"#, e4b.sha256),
    )
    .expect("status");
    assert_eq!(
        verified_companion(&dir, crate::model::DEFAULT_PIN.file),
        Some(dir.join(e4b.file))
    );
    // A model without a pinned projector never gets one.
    assert!(verified_companion(&dir, "other-Q4_0.gguf").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn status_names_the_projector_of_the_selected_model() {
    let dir = tmp("status");
    let base = crate::model::DEFAULT_PIN.file;
    let s = super::model_companion::status_of(&dir, base, None);
    assert_eq!(s.file.as_deref(), Some("mmproj-gemma-4-E4B-it-Q8_0.gguf"));
    assert_eq!(s.size_bytes, Some(559_874_848));
    assert!(!s.verified && !s.in_use);
    // No pinned projector for another model: nothing to offer.
    let other = super::model_companion::status_of(&dir, "other.gguf", None);
    assert_eq!(
        (other.file, other.size_bytes, other.verified),
        (None, None, false)
    );
    // In use only when the served --mmproj is this verified projector.
    let c = companion_for(base).expect("pin");
    std::fs::write(dir.join(c.file), b"GGUF").expect("write");
    std::fs::write(
        dir.join(format!("{}.status.json", c.file)),
        format!(r#"{{"verified":true,"sha256":"{}"}}"#, c.sha256),
    )
    .expect("status");
    let s = super::model_companion::status_of(&dir, base, Some(&dir.join(c.file)));
    assert!(s.verified && s.in_use);
    assert!(!super::model_companion::status_of(&dir, base, Some(&dir.join("x.gguf"))).in_use);
    let src = include_str!("model_companion.rs");
    for c in [
        "pub async fn model_companion_status(",
        "pub async fn model_companion_download(",
    ] {
        assert!(src.contains(c), "{c}");
    }
    assert!(include_str!("../../../permissions/l5-commands.toml")
        .contains("\"model_companion_download\""));
    let _ = std::fs::remove_dir_all(&dir);
}
