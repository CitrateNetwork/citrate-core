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

/// L5-WP07 review (#1151): a projector replaced or corrupted after its verify, with its status
/// record left in place, is never passed to llama-server: the bytes are hashed against the pin
/// right before use.
#[test]
fn a_replaced_projector_is_never_launched() {
    use sha2::{Digest, Sha256};
    let dir = tmp("replaced");
    let p = dir.join("x.gguf");
    let body = b"GGUF projector bytes".to_vec();
    std::fs::write(&p, &body).expect("write");
    let sha = hex::encode(Sha256::digest(&body));
    assert!(super::model_companion::bytes_match(
        &p,
        body.len() as u64,
        &sha
    ));
    // Same length, other bytes: refused.
    std::fs::write(&p, b"GGUF projector bytez").expect("write");
    assert!(!super::model_companion::bytes_match(
        &p,
        body.len() as u64,
        &sha
    ));
    // Other length: refused before hashing.
    std::fs::write(&p, b"GGUF").expect("write");
    assert!(!super::model_companion::bytes_match(
        &p,
        body.len() as u64,
        &sha
    ));
    assert!(!super::model_companion::bytes_match(
        &dir.join("missing.gguf"),
        4,
        &sha
    ));
    // The pinned projector with a status record verified against the pin, but four bytes on disk:
    // the status alone would accept it; the launch check does not.
    let e4b = companion_for(crate::model::DEFAULT_PIN.file).expect("pin");
    std::fs::write(dir.join(e4b.file), b"GGUF").expect("write");
    std::fs::write(
        dir.join(format!("{}.status.json", e4b.file)),
        format!(r#"{{"verified":true,"sha256":"{}"}}"#, e4b.sha256),
    )
    .expect("status");
    assert!(verified_companion(&dir, crate::model::DEFAULT_PIN.file).is_some());
    assert!(
        super::model_companion::launch_companion(&dir, crate::model::DEFAULT_PIN.file).is_none()
    );
    let src = include_str!("model_companion.rs");
    let dl = &src[src
        .find("pub async fn model_companion_download(")
        .expect("fn")..];
    assert!(
        dl.contains("launch_companion(&dir, &base)"),
        "the download command hashes first"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// L5-WP07 review (#1151): projectors are kept in `models/projectors/`, so a verified one is
/// never listed as a local model, and no local model id can name it.
#[test]
fn a_projector_is_never_listed_or_selectable_as_a_model() {
    let models = tmp("listing");
    let pdir = super::model_companion::companion_dir(&models);
    assert_eq!(pdir, models.join("projectors"));
    std::fs::create_dir_all(&pdir).expect("dir");
    let e4b = companion_for(crate::model::DEFAULT_PIN.file).expect("pin");
    for d in [&models, &pdir] {
        let f = if **d == models {
            "base-Q4_0.gguf"
        } else {
            e4b.file
        };
        std::fs::write(d.join(f), b"GGUF").expect("write");
        std::fs::write(
            d.join(format!("{f}.status.json")),
            br#"{"verified":true,"sha256":"00"}"#,
        )
        .expect("status");
    }
    let listed: Vec<String> = crate::model_catalog::read_local_models(&models)
        .expect("list")
        .into_iter()
        .map(|d| d.file)
        .collect();
    assert_eq!(listed, vec!["base-Q4_0.gguf".to_string()]);
    let id = format!(
        "local:{}/{}",
        super::model_companion::PROJECTOR_DIR,
        e4b.file
    );
    assert!(crate::model_catalog::model_file_from_id(&id).is_err());
    let src = include_str!("model_companion.rs");
    let dl = &src[src
        .find("pub async fn model_companion_download(")
        .expect("fn")..];
    assert!(
        dl.contains("companion_dir(&models)"),
        "downloads go to the projector folder"
    );
    let _ = std::fs::remove_dir_all(&models);
}

/// L5-WP07 part b: a verified projector is put back before a start and set on a select of its
/// base, so it survives a restart of the app and a switch away and back.
#[test]
fn the_projector_is_put_back_before_a_start_and_on_select() {
    let dir = tmp("reapply");
    let models = dir.join("models");
    std::fs::create_dir_all(&models).expect("dir");
    let base = crate::model::DEFAULT_PIN.file;
    let mgr = crate::serve::LlamaServerManager::new(
        std::path::PathBuf::from("/nonexistent/llama-server"),
        models.join(base),
        dir.join("crash.jsonl"),
        18_199,
    );
    // No verified projector: nothing is set and the argv is today's.
    super::model_companion::reapply_into(&mgr, &models);
    assert_eq!(mgr.mmproj(), None);
    // The pinned projector's own check (launch_companion) refuses a file whose bytes are not the
    // pin, so a 4-byte stand-in with a pinned status record is still not set.
    let pdir = super::model_companion::companion_dir(&models);
    std::fs::create_dir_all(&pdir).expect("pdir");
    let c = companion_for(base).expect("pin");
    std::fs::write(pdir.join(c.file), b"GGUF").expect("write");
    std::fs::write(
        pdir.join(format!("{}.status.json", c.file)),
        format!(r#"{{"verified":true,"sha256":"{}"}}"#, c.sha256),
    )
    .expect("status");
    super::model_companion::reapply_into(&mgr, &models);
    assert_eq!(
        mgr.mmproj(),
        None,
        "the bytes are checked, not only the record"
    );
    // The start path and the select path both ask for it.
    let serve = include_str!("../../serve.rs");
    let start = &serve[serve.find("pub async fn model_serve_start(").expect("fn")..];
    let start = &start[..start.find("\n}\n").expect("ends")];
    let (reapply, plan) = (
        start
            .find("model_companion::reapply_before_start(")
            .expect("reapplied before a start"),
        start.find("plan_for_model(").expect("plan"),
    );
    assert!(
        reapply < plan,
        "the projector is set before the plan counts it"
    );
    let cat = include_str!("../../model_catalog.rs");
    let sel = &cat[cat.find("pub fn model_catalog_select_sync(").expect("fn")..];
    let sel = &sel[..sel.find("\n}\n").expect("ends")];
    assert!(
        sel.contains("model_companion::launch_companion("),
        "select looks up the target's projector"
    );
    assert!(
        sel.contains("select_model_with_projector("),
        "and starts with it"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
