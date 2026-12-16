// CX-S1.4 — model catalog resolver tests. Included into `model_catalog::tests` (private access).
//
// The resolver is pure over an injected HttpClient, so these drive canned HF/GitHub API bodies
// through the real parsers — no network. They pin the two invariants that matter: (1) the shape
// mapping onto ModelDescriptor is correct, and (2) a file with no trustworthy sha256 is SKIPPED,
// never surfaced as an unverifiable download (Rule 1).

use super::*;

/// A fixture HttpClient that answers `get` from the first route whose fragment the URL contains.
/// Routes are checked in order, so put more-specific fragments first.
struct FixtureHttp {
    routes: Vec<(String, String)>,
}
impl FixtureHttp {
    fn new(routes: &[(&str, &str)]) -> Self {
        FixtureHttp {
            routes: routes
                .iter()
                .map(|(f, b)| (f.to_string(), b.to_string()))
                .collect(),
        }
    }
}
impl crate::oidc::HttpClient for FixtureHttp {
    fn get(
        &self,
        url: &str,
        _bearer: Option<&str>,
    ) -> std::result::Result<String, crate::oidc::AuthError> {
        for (frag, body) in &self.routes {
            if url.contains(frag.as_str()) {
                return Ok(body.clone());
            }
        }
        Err(crate::oidc::AuthError::Network)
    }
    fn post_form(
        &self,
        _url: &str,
        _form: &[(&str, &str)],
    ) -> std::result::Result<String, crate::oidc::AuthError> {
        Err(crate::oidc::AuthError::Network)
    }
}

/// 64 hex chars (upper) → normalized to lowercase; a stand-in real sha256.
fn hex64(c: char) -> String {
    std::iter::repeat_n(c, 64).collect()
}

/// A commit sha for the fixture repo `acme/cool-gguf`, and its repo facts (`/api/models/{repo}?`).
const COMMIT_A: &str = "0123456789abcdef0123456789abcdef01234567";
const INFO_A: &str = r#"{"id":"acme/cool-gguf","sha":"0123456789abcdef0123456789abcdef01234567","gated":false,"tags":["gguf"],"config":{}}"#;

#[test]
fn pct_encodes_query_reserved_chars_only() {
    assert_eq!(pct("gemma"), "gemma");
    assert_eq!(pct("q4 gguf"), "q4%20gguf");
    assert_eq!(pct("a/b?c=1&d"), "a%2Fb%3Fc%3D1%26d");
    assert_eq!(pct("keep-._~"), "keep-._~"); // unreserved set stays literal
}

#[test]
fn normalize_sha256_accepts_bare_and_prefixed_rejects_junk() {
    let a = hex64('A');
    assert_eq!(normalize_sha256(&a).as_deref(), Some(a.to_lowercase().as_str()));
    assert_eq!(
        normalize_sha256(&format!("sha256:{a}")).as_deref(),
        Some(a.to_lowercase().as_str())
    );
    assert_eq!(normalize_sha256("  short  "), None);
    assert_eq!(normalize_sha256(&"z".repeat(64)), None); // 'z' not hex
    assert_eq!(normalize_sha256(&hex64('a').repeat(2)), None); // too long
}

#[test]
fn hf_search_resolves_gguf_files_and_skips_unverifiable() {
    let sha = hex64('A');
    let tree = format!(
        r#"[
          {{"path":"README.md","size":10,"oid":"deadbeef"}},
          {{"path":"model-q4.gguf","size":135,"lfs":{{"oid":"sha256:{sha}","size":4590807392}}}},
          {{"path":"model-q8.gguf","size":50}},
          {{"path":"model-bad.gguf","size":9,"lfs":{{"oid":"nothex","size":5}}}}
        ]"#
    );
    let http = FixtureHttp::new(&[
        (format!("/tree/{COMMIT_A}").as_str(), tree.as_str()),
        ("/models/acme/cool-gguf?", INFO_A),
        ("search=", r#"[{"id":"acme/cool-gguf"}]"#),
    ]);

    let out = hf_search(&http, "cool", None).expect("search resolves");
    // Only the one GGUF with a real LFS sha256 survives; README, no-lfs, and bad-oid are dropped.
    assert_eq!(out.len(), 1, "got {out:?}");
    assert!(out[0].companions.is_empty());
    let d = &out[0].model;
    assert_eq!(d.id, format!("hf:acme/cool-gguf/model-q4.gguf@{COMMIT_A}"));
    assert_eq!(d.source, ModelSource::Hf);
    assert_eq!(d.repo, "acme/cool-gguf");
    assert_eq!(d.file, "model-q4.gguf");
    assert_eq!(d.revision.as_deref(), Some(COMMIT_A));
    assert_eq!(d.size_bytes, 4_590_807_392); // the LFS size, not the pointer size
    assert_eq!(d.sha256, sha.to_lowercase());
    assert_eq!(d.kind, ModelKind::Gguf);
    // The derived download URL is the HF resolve path for this repo, at its commit, and file.
    assert_eq!(
        d.download_url(),
        Some(format!("https://huggingface.co/acme/cool-gguf/resolve/{COMMIT_A}/model-q4.gguf"))
    );
}

#[test]
fn github_releases_requires_a_sha256_sidecar() {
    let sha = hex64('B');
    let releases = r#"[{"tag_name":"v1.0","assets":[
        {"name":"m.gguf","size":100},
        {"name":"m.gguf.sha256","size":80},
        {"name":"nosidecar.gguf","size":200}
    ]}]"#;
    let sidecar_body = format!("{sha}  m.gguf\n");
    let http = FixtureHttp::new(&[
        ("releases/download/", sidecar_body.as_str()),
        ("api.github.com", releases),
    ]);

    let out = github_releases(&http, "owner/repo", None).expect("resolves");
    // Only the asset WITH a sidecar is catalog-addable; the bare .gguf is skipped.
    assert_eq!(out.len(), 1, "got {out:?}");
    let d = &out[0];
    assert_eq!(d.id, "github:owner/repo/m.gguf@v1.0");
    assert_eq!(d.source, ModelSource::Github);
    assert_eq!(d.file, "m.gguf");
    assert_eq!(d.revision.as_deref(), Some("v1.0"));
    assert_eq!(d.size_bytes, 100);
    assert_eq!(d.sha256, sha.to_lowercase());
    assert_eq!(
        d.download_url().as_deref(),
        Some("https://github.com/owner/repo/releases/download/v1.0/m.gguf")
    );
}

#[test]
fn github_source_rejects_a_non_slug_query() {
    let http = FixtureHttp::new(&[]);
    assert!(github_releases(&http, "notaslug", None).is_err());
    assert!(github_releases(&http, "", None).is_err());
}

#[test]
fn search_dispatches_by_source_and_bundled_is_empty() {
    let http = FixtureHttp::new(&[("search=", "[]")]);
    // Bundled is not a searchable source.
    assert!(search(&http, ModelSource::Bundled, "anything", None)
        .unwrap()
        .is_empty());
    // Hf routes to hf_search (empty repo list → empty result, no error).
    assert!(search(&http, ModelSource::Hf, "gemma", None).unwrap().is_empty());
}

#[test]
fn resolver_surfaces_transport_errors_as_err() {
    // No routes match → the fixture returns AuthError::Network, which the resolver maps to Err.
    let http = FixtureHttp::new(&[]);
    assert!(hf_search(&http, "x", None).is_err());
}

#[test]
fn model_file_from_id_extracts_the_filename() {
    assert_eq!(
        model_file_from_id("hf:acme/cool-gguf/model-q4.gguf").unwrap(),
        "model-q4.gguf"
    );
    assert_eq!(
        model_file_from_id("github:owner/repo/m.gguf@v1.0").unwrap(),
        "m.gguf"
    );
    // Bundled ids map to the app's default model file (no network, no parse).
    assert_eq!(
        model_file_from_id("bundled:gemma-4-e4b-it-q4_0").unwrap(),
        crate::model::MODEL_FILE
    );
    assert!(model_file_from_id("nonsense").is_err());
    assert!(model_file_from_id("github:no-at-sign").is_err());
}

#[test]
fn resolve_by_id_reresolves_a_fresh_descriptor() {
    let sha = hex64('C');
    let tree = format!(
        r#"[{{"path":"model-q4.gguf","size":1,"lfs":{{"oid":"{sha}","size":1234}}}}]"#
    );
    let http = FixtureHttp::new(&[
        (format!("/tree/{COMMIT_A}").as_str(), tree.as_str()),
        ("/models/acme/cool-gguf?", INFO_A),
    ]);

    // hf id → re-resolves via hf_files at the repo's commit, matching by filename.
    let d = resolve_by_id(&http, "hf:acme/cool-gguf/model-q4.gguf", None).expect("resolves");
    assert_eq!(d.repo, "acme/cool-gguf");
    assert_eq!(d.file, "model-q4.gguf");
    assert_eq!(d.sha256, sha.to_lowercase());
    assert_eq!(d.size_bytes, 1234);

    // A file the repo doesn't expose → an honest not-found error, not a fabricated descriptor.
    assert!(resolve_by_id(&http, "hf:acme/cool-gguf/missing.gguf", None).is_err());
    assert!(resolve_by_id(&http, "bundled:x", None).is_err()); // bundled has no catalog source
}

// --- #63: read_local_models — scan the models dir for verified on-disk GGUFs ---
#[test]
fn read_local_models_lists_only_verified_gguf_files() {
    let dir = std::env::temp_dir().join(format!("cc-local-models-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // a.gguf — verified (has a status.json recording the earned verify) → listed
    std::fs::write(dir.join("a.gguf"), vec![0u8; 10]).unwrap();
    std::fs::write(dir.join("a.gguf.status.json"), r#"{"verified":true}"#).unwrap();
    // b.gguf — present but NOT verified (no status.json) → skipped (router treats local as ready)
    std::fs::write(dir.join("b.gguf"), vec![0u8; 20]).unwrap();
    // c.gguf — status.json says NOT verified (interrupted verify) → skipped
    std::fs::write(dir.join("c.gguf"), vec![0u8; 30]).unwrap();
    std::fs::write(dir.join("c.gguf.status.json"), r#"{"verified":false}"#).unwrap();
    // noise: a partial download + a non-model file → ignored
    std::fs::write(dir.join("d.gguf.part"), vec![0u8; 5]).unwrap();
    std::fs::write(dir.join("notes.txt"), b"nope").unwrap();

    let models = read_local_models(&dir).expect("scan ok");
    assert_eq!(models.len(), 1, "only the verified a.gguf is listed");
    let m = &models[0];
    assert_eq!(m.file, "a.gguf");
    assert_eq!(m.id, "local:a.gguf");
    assert_eq!(m.size_bytes, 10);
    assert!(matches!(m.kind, crate::model::ModelKind::Gguf));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn read_local_models_missing_dir_is_honest_empty_not_error() {
    let missing = std::path::Path::new("/no/such/models/dir/xyz");
    assert_eq!(read_local_models(missing).unwrap().len(), 0);
}

/// PBA-L7b-013: a GGUF in an HF sub-directory resolves against the RIGHT repo (the first two
/// segments) instead of `owner/name/subdir`, and lands locally as a single flat file.
#[test]
fn pba_l7b_013_hf_subdirectory_ggufs_resolve_and_select() {
    let sha = hex64('D');
    let tree = format!(
        r#"[{{"path":"Q4/model-q4.gguf","size":1,"lfs":{{"oid":"{sha}","size":99}}}}]"#
    );
    // Only answers the CORRECT repo's facts and tree URL.
    let http = FixtureHttp::new(&[
        (format!("/models/acme/cool-gguf/tree/{COMMIT_A}").as_str(), tree.as_str()),
        ("/models/acme/cool-gguf?", INFO_A),
    ]);
    let d = resolve_by_id(&http, "hf:acme/cool-gguf/Q4/model-q4.gguf", None)
        .expect("a sub-directory GGUF resolves against owner/name");
    assert_eq!(d.repo, "acme/cool-gguf");
    assert_eq!(d.file, "Q4/model-q4.gguf");
    assert_eq!(
        model_file_from_id("hf:acme/cool-gguf/Q4/model-q4.gguf").unwrap(),
        "model-q4.gguf"
    );
    // Traversal / empty segments are malformed, never a path.
    for bad in ["hf:acme/cool-gguf/../x.gguf", "hf:acme//x.gguf", "hf:acme/x", "hf:../x/y.gguf"] {
        assert!(model_file_from_id(bad).is_err(), "{bad}");
    }
}

// HUP-S0.3 — a catalog download interrupted by an app restart is listed as resumable (it used to
// vanish: the in-memory slice was lost and read_local_models skips `.part` files).
#[test]
fn interrupted_catalog_downloads_are_listed_as_resumable() {
    let dir = std::env::temp_dir().join(format!("cc-partials-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A tracked partial: 10 of 40 bytes.
    write_download_marker(&dir, "qwen.gguf", "hf:org/repo/qwen.gguf", 40).unwrap();
    std::fs::write(dir.join("qwen.gguf.part"), [0u8; 10]).unwrap();
    // An untracked stray .part (no marker → unknown origin → not offered).
    std::fs::write(dir.join("stray.gguf.part"), [0u8; 5]).unwrap();
    // A marker whose download has not written a byte yet.
    write_download_marker(&dir, "new.gguf", "hf:org/repo/new.gguf", 100).unwrap();

    let mut got = read_partial_downloads(&dir);
    got.sort_by(|a, b| a.file.cmp(&b.file));
    assert_eq!(got.len(), 2, "tracked partials only: {got:?}");
    assert_eq!(got[1].id, "hf:org/repo/qwen.gguf");
    assert_eq!(got[1].downloaded_bytes, 10);
    assert_eq!(got[1].total_bytes, 40);
    assert_eq!(got[1].pct, 25);
    assert_eq!(got[0].downloaded_bytes, 0);

    // Finishing clears the marker, so a completed model is never offered as a resume.
    clear_download_marker(&dir, "qwen.gguf");
    assert!(read_partial_downloads(&dir).iter().all(|p| p.file != "qwen.gguf"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_models_dir_has_no_partials() {
    assert!(read_partial_downloads(std::path::Path::new("/nonexistent/citrate/models")).is_empty());
}

/// Bug (owner, 2026-10-01): "Use this model" on a downloaded model failed with
/// "unknown model id source: local:Qwen3.8-27B-GSQ-RCO-IQ2_S-mtp.gguf". `read_local_models` emits
/// `local:<file>` ids, so select must map them to their on-disk file (and nothing else).
#[test]
fn local_ids_from_the_models_list_map_to_their_file() {
    assert_eq!(
        model_file_from_id("local:Qwen3.8-27B-GSQ-RCO-IQ2_S-mtp.gguf").unwrap(),
        "Qwen3.8-27B-GSQ-RCO-IQ2_S-mtp.gguf"
    );
    assert_eq!(model_file_from_id("local:a.gguf").unwrap(), "a.gguf");
    // Every id the listing produces is accepted back by select.
    let dir = std::env::temp_dir().join(format!("local-ids-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    for m in read_local_models(&dir).unwrap() {
        assert_eq!(model_file_from_id(&m.id).unwrap(), m.file);
    }
}

#[test]
fn local_ids_are_a_single_plain_gguf_filename() {
    for bad in [
        "local:",
        "local:../x.gguf",
        "local:sub/x.gguf",
        "local:sub\\x.gguf",
        "local:/etc/x.gguf",
        "local:.hidden.gguf",
        "local:x.gguf.part",
        "local:x.bin",
        "local:..",
        "local:x\0.gguf",
        "local:C:evil.gguf",
        "local:x.gguf:ads.gguf",
        "local:NUL.gguf",
    ] {
        assert!(model_file_from_id(bad).is_err(), "{bad:?}");
    }
    let long = format!("local:{}.gguf", "a".repeat(300));
    assert!(model_file_from_id(&long).is_err());
}

// ---- #489: the resume marker is written only once the file's download lock is held -----------

fn gguf_body(fill: u8) -> Vec<u8> {
    let mut b = b"GGUF".to_vec();
    b.extend_from_slice(&[fill; 40]);
    b
}

fn tiny_descriptor(id: &str, body: &[u8]) -> crate::model::ModelDescriptor {
    use sha2::Digest as _;
    crate::model::ModelDescriptor {
        id: id.to_string(),
        source: crate::model::ModelSource::Hf,
        repo: "org/repo".to_string(),
        file: "tiny.gguf".to_string(),
        revision: None,
        size_bytes: body.len() as u64,
        sha256: hex::encode(sha2::Sha256::digest(body)),
        kind: crate::model::ModelKind::Gguf,
    }
}

/// Serves `body`, and records whether the marker was on disk, under a held lock, when the bytes
/// were requested.
struct MarkerProbe {
    dir: std::path::PathBuf,
    body: Vec<u8>,
    seen: std::sync::Arc<std::sync::Mutex<Option<bool>>>,
}

impl crate::model::ModelTransport for MarkerProbe {
    fn total_size(&self) -> std::result::Result<u64, crate::model::ModelError> {
        Ok(self.body.len() as u64)
    }
    fn get_from(
        &self,
        offset: u64,
    ) -> std::result::Result<Box<dyn std::io::Read + Send>, crate::model::ModelError> {
        let tracked = marker_path(&self.dir, "tiny.gguf").exists()
            && crate::model::download_in_flight(&self.dir.join("tiny.gguf.part"));
        *self.seen.lock().unwrap() = Some(tracked);
        let start = (offset as usize).min(self.body.len());
        Ok(Box::new(std::io::Cursor::new(self.body[start..].to_vec())))
    }
}

fn catalog_tmp(tag: &str) -> std::path::PathBuf {
    let n: u64 = rand::random();
    std::env::temp_dir().join(format!("citrate-core-catalog-{tag}-{n:016x}"))
}

#[test]
fn a_catalog_download_is_tracked_while_it_streams_and_forgotten_once_verified() {
    let dir = catalog_tmp("tracked");
    std::fs::create_dir_all(&dir).unwrap();
    let body = gguf_body(4);
    let desc = tiny_descriptor("hf:org/repo/tiny.gguf", &body);
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let probe = MarkerProbe { dir: dir.clone(), body: body.clone(), seen: seen.clone() };
    download_tracked(&dir, &desc.id, &desc, Box::new(probe), |_, _| {}).expect("downloaded and verified");
    assert_eq!(*seen.lock().unwrap(), Some(true), "the marker is there, under the lock, while bytes stream");
    assert!(!marker_path(&dir, "tiny.gguf").exists(), "and gone once verified");
    assert!(crate::model::is_file_ready(&dir, "tiny.gguf"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_catalog_download_refused_by_the_lock_writes_no_marker() {
    let dir = catalog_tmp("refused");
    std::fs::create_dir_all(&dir).unwrap();
    // Another download (the Store's) holds the file's lock.
    let lock = crate::model::DownloadGuard::acquire(&dir.join("tiny.gguf.part")).expect("lock");
    let body = gguf_body(5);
    let desc = tiny_descriptor("hf:org/repo/tiny.gguf", &body);
    let probe = MarkerProbe { dir: dir.clone(), body, seen: Default::default() };
    let err = download_tracked(&dir, &desc.id, &desc, Box::new(probe), |_, _| {}).unwrap_err();
    assert_eq!(err, crate::model::ModelError::AlreadyDownloading.to_string());
    assert!(!marker_path(&dir, "tiny.gguf").exists(), "no marker for a download that never got the lock");
    drop(lock);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_refused_catalog_download_leaves_the_running_downloads_marker_as_it_was() {
    let dir = catalog_tmp("refused-keep");
    std::fs::create_dir_all(&dir).unwrap();
    // A Models download of model A is running: its marker is written and it holds the lock.
    let lock = crate::model::DownloadGuard::acquire(&dir.join("tiny.gguf.part")).expect("lock");
    write_download_marker(&dir, "tiny.gguf", "hf:org/a/tiny.gguf", 44).unwrap();
    let before = std::fs::read(marker_path(&dir, "tiny.gguf")).unwrap();
    let body = gguf_body(6);
    let desc = tiny_descriptor("hf:org/b/tiny.gguf", &body);
    let probe = MarkerProbe { dir: dir.clone(), body, seen: Default::default() };
    assert!(download_tracked(&dir, &desc.id, &desc, Box::new(probe), |_, _| {}).is_err());
    assert_eq!(std::fs::read(marker_path(&dir, "tiny.gguf")).ok(), Some(before), "A's marker is untouched");
    drop(lock);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whether every resume-marker write in `src` (model_catalog.rs's production part) is the claim
/// `download_and_verify` runs once it holds the file's download lock. L5-WP03: every writer counts
/// (`write_download_marker` and `write_download_marker_pinned`), not only the first.
fn markers_written_under_the_lock(src: &str) -> Result<(), String> {
    let prod = src.split("#[cfg(test)]\nmod tests").next().unwrap_or(src);
    let calls: Vec<usize> = prod
        .match_indices("write_download_marker")
        .map(|(i, _)| i)
        .filter(|&i| !prod[..i].ends_with("pub fn "))
        .collect();
    if calls.is_empty() {
        return Err("no marker write found".into());
    }
    for i in calls {
        let Some(dv) = prod[..i].rfind(".download_and_verify(") else {
            return Err(format!("marker write at byte {i} is not inside a download_and_verify call"));
        };
        if prod[dv..i].contains(';') {
            return Err(format!("marker write at byte {i} runs outside the locked claim"));
        }
    }
    Ok(())
}

/// Tripwire (#489): a Models download writes its marker only as the claim `download_and_verify`
/// runs under the file's download lock; and that claim runs right after the lock is taken.
#[test]
fn tripwire_the_models_marker_is_written_only_under_the_download_lock() {
    markers_written_under_the_lock(include_str!("model_catalog.rs")).expect("model_catalog.rs");
    // Negative control: the order #489 fixed (marker first, then the locked download) is caught.
    let before_the_lock = "fn f() {\n    write_download_marker(&dir, &file, &id, size)?;\n    mgr.download_and_verify(ExistingFile::ResumeUnverified, || Ok(()), |_, _| {})?;\n}\n";
    assert!(markers_written_under_the_lock(before_the_lock).is_err());
    let model = include_str!("model.rs");
    let f = &model[model.find("pub fn download_and_verify(").expect("fn")..];
    let f = &f[..f.find("\n    }\n").expect("ends")];
    let guard = f.find("DownloadGuard::acquire(").expect("guard");
    let claim = f.find("on_claimed()").expect("claim");
    assert!(guard < claim && claim < f.find("self.final_path().exists()").expect("check"), "lock, claim, check");
}

// L5-CATALOG characterization (L5-WP01, made stricter by L5-WP03; registry
// ci/characterization.d/l5.json).
include!("lanes/l5/characterization/catalog_commit_tests.rs");

// ---- L5-WP03: commit pin, file roles, inspection, no repo code ---------------------------------

/// A fixture client that answers exact URL prefixes in order and records every URL asked for, so a
/// test can prove what was (and was never) fetched.
struct Routes {
    routes: Vec<(String, std::result::Result<String, crate::oidc::AuthError>)>,
    seen: std::sync::Mutex<Vec<String>>,
}

impl Routes {
    fn new(routes: Vec<(String, std::result::Result<String, crate::oidc::AuthError>)>) -> Self {
        Routes { routes, seen: std::sync::Mutex::new(Vec::new()) }
    }
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl crate::oidc::HttpClient for Routes {
    fn get(&self, url: &str, _bearer: Option<&str>) -> std::result::Result<String, crate::oidc::AuthError> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).push(url.to_string());
        for (prefix, answer) in &self.routes {
            if url.starts_with(prefix.as_str()) {
                return match answer {
                    Ok(body) => Ok(body.clone()),
                    Err(crate::oidc::AuthError::Unauthorized) => Err(crate::oidc::AuthError::Unauthorized),
                    Err(crate::oidc::AuthError::Rejected(code)) => Err(crate::oidc::AuthError::Rejected(*code)),
                    Err(_) => Err(crate::oidc::AuthError::Network),
                };
            }
        }
        Err(crate::oidc::AuthError::Network)
    }
    fn post_form(&self, _url: &str, _form: &[(&str, &str)]) -> std::result::Result<String, crate::oidc::AuthError> {
        Err(crate::oidc::AuthError::Network)
    }
}

const COMMIT_B: &str = "89abcdef0123456789abcdef0123456789abcdef";

fn info_url(repo: &str) -> String {
    format!("https://huggingface.co/api/models/{repo}?")
}

fn tree_url(repo: &str, commit: &str) -> String {
    format!("https://huggingface.co/api/models/{repo}/tree/{commit}")
}

fn lfs(path: &str, sha: &str, size: u64) -> String {
    format!(r#"{{"type":"file","path":"{path}","size":134,"lfs":{{"oid":"{sha}","size":{size}}}}}"#)
}

fn plain(path: &str) -> String {
    format!(r#"{{"type":"file","path":"{path}","size":10,"oid":"abc"}}"#)
}

fn facts(repo: &str, commit: &str, extra: &str) -> String {
    format!(r#"{{"id":"{repo}","sha":"{commit}"{extra}}}"#)
}

#[test]
fn role_classifier_names_mmproj_draft_adapter() {
    // Projectors: the `mmproj-*` prefix, any `mmproj` name part, or a header that says so.
    assert_eq!(classify_role("mmproj-gemma-4-E4B-it-Q8_0.gguf", None), FileRole::Mmproj);
    assert_eq!(classify_role("Q8/mmproj-model-f16.gguf", None), FileRole::Mmproj);
    assert_eq!(classify_role("llava-v1.6-mmproj-f16.gguf", None), FileRole::Mmproj);
    assert_eq!(classify_role("vision.gguf", Some("mmproj")), FileRole::Mmproj);
    // Draft models: the `mtp-*` prefix.
    assert_eq!(classify_role("mtp-gemma-4-E4B-it-Q4_0.gguf", None), FileRole::Draft);
    assert_eq!(classify_role("MTP-gemma-4-E4B-it-Q4_0.gguf", None), FileRole::Draft);
    // Adapters: `general.type = adapter` in the header.
    assert_eq!(classify_role("my-lora.gguf", Some("adapter")), FileRole::Adapter);
    // Weights: everything else that is a GGUF, including a model whose own name ends in `-mtp`
    // (the owner's 2026-10-01 model: weights with built-in MTP heads, not a draft file).
    assert_eq!(classify_role("gemma-4-E4B-it-Q4_0.gguf", None), FileRole::Weights);
    assert_eq!(classify_role("Qwen3.8-27B-GSQ-RCO-IQ2_S-mtp.gguf", None), FileRole::Weights);
    assert_eq!(classify_role("model.gguf", Some("model")), FileRole::Weights);
    // Not a GGUF at all: other.
    for p in ["README.md", "config.json", "model.safetensors", "pytorch_model.bin", "modeling_x.py"] {
        assert_eq!(classify_role(p, None), FileRole::Other, "{p}");
    }
    // The quant tag is read from the file name.
    assert_eq!(quant_of("gemma-4-E4B-it-Q4_0.gguf").as_deref(), Some("Q4_0"));
    assert_eq!(quant_of("mmproj-gemma-4-E4B-it-BF16.gguf").as_deref(), Some("BF16"));
    assert_eq!(quant_of("Qwen3.8-27B-GSQ-RCO-IQ2_S-mtp.gguf").as_deref(), Some("IQ2_S"));
    assert_eq!(quant_of("llama-3-8b.Q5_K_M.gguf").as_deref(), Some("Q5_K_M"));
    assert_eq!(quant_of("model.gguf"), None);
}

#[test]
fn resolve_by_id_refuses_a_changed_sha_at_the_same_commit() {
    let repo = "acme/cool-gguf";
    let first = hex64('a');
    let now = hex64('b');
    let id = format!("hf:{repo}/m.gguf@{COMMIT_B}");
    let http = Routes::new(vec![(
        tree_url(repo, COMMIT_B),
        Ok(format!("[{}]", lfs("m.gguf", &now, 1234))),
    )]);
    // The download began against `first`; the same commit now reports `now`: refused, honestly.
    let err = resolve_by_id_expecting(&http, &id, Some(&first), None).expect_err("refused");
    assert!(err.contains("different checksum"), "{err}");
    assert!(err.contains(&COMMIT_B[..7]), "{err}");
    // The same sha resolves; no expectation (a fresh download) resolves too.
    assert_eq!(resolve_by_id_expecting(&http, &id, Some(&now), None).expect("same").sha256, now);
    assert_eq!(resolve_by_id(&http, &id, None).expect("fresh").sha256, now);

    // The expectation comes from the resume marker the download wrote for that pinned id.
    let dir = catalog_tmp("pinned-marker");
    std::fs::create_dir_all(&dir).unwrap();
    write_download_marker_pinned(&dir, "m.gguf", &id, 1234, Some(&first)).unwrap();
    assert_eq!(expected_sha_for(&dir, "m.gguf", &id).as_deref(), Some(first.as_str()));
    // A marker for another id (another commit, or an old unpinned one) sets no expectation.
    assert_eq!(expected_sha_for(&dir, "m.gguf", &format!("hf:{repo}/m.gguf@{COMMIT_A}")), None);
    write_download_marker(&dir, "old.gguf", "hf:acme/cool-gguf/old.gguf", 9).unwrap();
    assert_eq!(expected_sha_for(&dir, "old.gguf", "hf:acme/cool-gguf/old.gguf"), None);
    // The resume rows still read a marker without a sha (written before 0.6.0).
    assert!(read_partial_downloads(&dir).iter().any(|p| p.file == "old.gguf"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn custom_code_is_flagged_and_never_fetched() {
    let repo = "acme/custom";
    let tree = format!(
        "[{},{},{},{}]",
        plain("config.json"),
        plain("modeling_custom.py"),
        plain("configuration_custom.py"),
        lfs("custom-Q4_0.gguf", &hex64('c'), 4000)
    );
    let auto_map = r#","config":{"auto_map":{"AutoModelForCausalLM":"modeling_custom.CustomForCausalLM"}},"tags":["custom_code"]"#;
    let http = Routes::new(vec![
        (info_url(repo), Ok(facts(repo, COMMIT_B, auto_map))),
        (tree_url(repo, COMMIT_B), Ok(tree.clone())),
    ]);
    let ins = inspect(&http, repo, None, false, 1).expect("inspects");
    assert!(ins.custom_code);
    assert!(ins.warnings.iter().any(|w| w.contains("code") && w.contains("never")), "{:?}", ins.warnings);
    for f in ins.files.iter().filter(|f| f.path.ends_with(".py")) {
        assert_eq!(f.role, FileRole::Other, "{}", f.path);
    }
    // Only the repo facts and the tree were read: no `.py` file and no resolve URL, ever.
    let seen = http.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen.iter().all(|u| !u.contains(".py") && !u.contains("/resolve/")), "{seen:?}");
    // The GGUF weights stay the only thing offered.
    let hits = hf_files(&http, repo, COMMIT_B, None).expect("tree");
    assert_eq!(hits.iter().map(|h| h.model.file.as_str()).collect::<Vec<_>>(), vec!["custom-Q4_0.gguf"]);

    // Each signal alone is enough: a `.py` in the tree, `config.auto_map`, the `custom_code` tag.
    let cases = [
        ("", tree.clone(), true),
        (r#","config":{"auto_map":{"AutoConfig":"x.Y"}}"#, format!("[{}]", plain("config.json")), true),
        (r#","tags":["custom_code"]"#, format!("[{}]", plain("config.json")), true),
        (r#","config":{"model_type":"llama"},"tags":["gguf"]"#, format!("[{}]", plain("config.json")), false),
    ];
    for (extra, tree, want) in cases {
        let http = Routes::new(vec![
            (info_url(repo), Ok(facts(repo, COMMIT_B, extra))),
            (tree_url(repo, COMMIT_B), Ok(tree)),
        ]);
        assert_eq!(inspect(&http, repo, None, false, 1).expect("inspects").custom_code, want, "{extra}");
    }
}

#[test]
fn pickle_and_bin_files_are_never_descriptors() {
    let repo = "acme/pickles";
    let tree = format!(
        "[{},{},{},{},{}]",
        lfs("pytorch_model.bin", &hex64('1'), 100),
        lfs("model.pt", &hex64('2'), 100),
        lfs("model.ckpt", &hex64('3'), 100),
        lfs("tokenizer.pkl", &hex64('4'), 100),
        lfs("model.safetensors", &hex64('5'), 100)
    );
    let http = Routes::new(vec![
        ("https://huggingface.co/api/models?search=".to_string(), Ok(format!(r#"[{{"id":"{repo}"}}]"#))),
        (info_url(repo), Ok(facts(repo, COMMIT_B, ""))),
        (tree_url(repo, COMMIT_B), Ok(tree)),
    ]);
    assert!(hf_files(&http, repo, COMMIT_B, None).expect("tree").is_empty());
    assert!(hf_search(&http, "pickles", None).expect("search").is_empty());
    assert!(resolve_by_id(&http, &format!("hf:{repo}/pytorch_model.bin@{COMMIT_B}"), None).is_err());
    let ins = inspect(&http, repo, None, false, 1).expect("inspects");
    assert_eq!(ins.files.len(), 5);
    assert!(ins.files.iter().all(|f| f.role == FileRole::Other), "{:?}", ins.files);
    assert!(ins.warnings.iter().any(|w| w.contains("pickle")), "{:?}", ins.warnings);
    assert!(ins.warnings.iter().any(|w| w.contains("No GGUF weights")), "{:?}", ins.warnings);
    assert!(http.seen().iter().all(|u| !u.contains("/resolve/")));
}

#[test]
fn inspect_without_token_on_gated_repo_says_token_needed() {
    let repo = "acme/gated";
    let needs_token = crate::hf_auth::FetchError::Gated { token_sent: false }.to_string();
    let tree = format!("[{}]", lfs("gated-Q4_0.gguf", &hex64('9'), 99));
    // A gated repo: its facts and tree read without a token (Hugging Face answers 200), and the
    // inspection says a token is needed before the download.
    let http = Routes::new(vec![
        (info_url(repo), Ok(facts(repo, COMMIT_B, r#","gated":"manual","cardData":{"license":"llama3.2"}"#))),
        (tree_url(repo, COMMIT_B), Ok(tree.clone())),
    ]);
    let ins = inspect(&http, repo, None, false, 1).expect("inspects");
    assert_eq!(ins.license.gated, Some(true));
    assert!(ins.warnings.contains(&needs_token), "{:?}", ins.warnings);
    // With Hugging Face connected the warning says the connected token is used instead.
    let ins = inspect(&http, repo, None, true, 1).expect("inspects");
    assert!(!ins.warnings.contains(&needs_token), "{:?}", ins.warnings);
    assert!(ins.warnings.iter().any(|w| w.contains("connected Hugging Face token")), "{:?}", ins.warnings);

    // A private (or missing) repo: Hugging Face answers 401 or 403 to the facts read.
    for refusal in [crate::oidc::AuthError::Unauthorized, crate::oidc::AuthError::Rejected(403)] {
        let http = Routes::new(vec![(info_url(repo), Err(refusal))]);
        assert_eq!(inspect(&http, repo, None, false, 1).expect_err("gated"), needs_token);
        assert_eq!(resolve_by_id(&http, &format!("hf:{repo}/gated-Q4_0.gguf"), None).expect_err("gated"), needs_token);
    }
}

#[test]
fn inspect_lists_roles_sizes_licence_and_capabilities() {
    let repo = "acme/vision-gguf";
    let tree = format!(
        "[{},{},{}]",
        plain("README.md"),
        lfs("vision-Q4_0.gguf", &hex64('e'), 4_000_000_000),
        lfs("mmproj-vision-F16.gguf", &hex64('f'), 600_000_000)
    );
    let extra = r#","pipeline_tag":"image-text-to-text","gated":false,"cardData":{"license":"apache-2.0"},"gguf":{"architecture":"gemma3","context_length":131072},"tags":["gguf"],"config":{}"#;
    let http = Routes::new(vec![
        (info_url(repo), Ok(facts(repo, COMMIT_B, extra))),
        (tree_url(repo, COMMIT_B), Ok(tree)),
    ]);
    let ins = inspect(&http, repo, None, false, 7).expect("inspects");
    assert_eq!(ins.repo, repo);
    assert_eq!(ins.commit, COMMIT_B);
    assert!(!ins.custom_code);
    let rows: Vec<(&str, FileRole, u64, Option<&str>)> = ins
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.role, f.size_bytes, f.quant.as_deref()))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("README.md", FileRole::Other, 10, None),
            ("vision-Q4_0.gguf", FileRole::Weights, 4_000_000_000, Some("Q4_0")),
            ("mmproj-vision-F16.gguf", FileRole::Mmproj, 600_000_000, Some("F16")),
        ]
    );
    assert_eq!(ins.files[1].sha256.as_deref(), Some(hex64('e').as_str()));
    assert_eq!(ins.files[0].sha256, None, "a non-LFS file carries no sha256 claim");
    assert_eq!(ins.license.spdx.as_deref(), Some("Apache-2.0"));
    assert_eq!(ins.license.gated, Some(false));
    // The capability record is WP02's derive over these facts, for the weights at this commit.
    assert_eq!(ins.caps.id, format!("hf:{repo}/vision-Q4_0.gguf@{COMMIT_B}"));
    assert_eq!(ins.caps.caps.vision, crate::lanes::l5::model_caps::CapState::Yes);
    assert_eq!(ins.caps.context.trained_tokens, Some(131_072));
    assert!(ins.warnings.is_empty(), "{:?}", ins.warnings);
    // The JSON is the frozen camelCase shape (L5 section 3.1).
    let json = serde_json::to_value(&ins).expect("json");
    for k in ["repo", "commit", "files", "license", "caps", "customCode", "warnings"] {
        assert!(json.get(k).is_some(), "{k}");
    }
    assert_eq!(json["files"][2]["role"], "mmproj");
    assert_eq!(json["files"][1]["sizeBytes"], 4_000_000_000u64);
}

#[test]
fn inspect_at_a_revision_reads_that_commit_and_refuses_another() {
    let repo = "acme/cool-gguf";
    let at = format!("https://huggingface.co/api/models/{repo}/revision/{COMMIT_B}?");
    let tree = format!("[{}]", lfs("m-Q4_0.gguf", &hex64('a'), 5));
    let http = Routes::new(vec![
        (at.clone(), Ok(facts(repo, COMMIT_B, ""))),
        (tree_url(repo, COMMIT_B), Ok(tree.clone())),
    ]);
    assert_eq!(inspect(&http, repo, Some(COMMIT_B), false, 1).expect("inspects").commit, COMMIT_B);
    assert!(http.seen()[0].starts_with(&at));
    // Hugging Face answering for another commit than the one asked for is refused.
    let http = Routes::new(vec![(at, Ok(facts(repo, COMMIT_A, ""))), (tree_url(repo, COMMIT_A), Ok(tree))]);
    let err = inspect(&http, repo, Some(COMMIT_B), false, 1).expect_err("another commit");
    assert!(err.contains("commit"), "{err}");
}

#[test]
fn bad_repos_revisions_and_commits_are_refused_before_any_fetch() {
    let http = Routes::new(vec![]);
    for repo in ["", "acme", "acme/", "/x", "acme/x/y", "../x", "acme/..", "acme/x?y=1", "acme/x#y", "acme/x y", "acme\\x"] {
        assert!(inspect(&http, repo, None, false, 1).is_err(), "{repo:?}");
    }
    for rev in ["main", "v1.0", &COMMIT_B[..39], &COMMIT_B.to_uppercase(), "../../x"] {
        assert!(inspect(&http, "acme/x", Some(rev), false, 1).is_err(), "{rev:?}");
    }
    assert!(http.seen().is_empty(), "{:?}", http.seen());
    // Hugging Face answering without a commit (an API shape change) fails resolution honestly.
    for extra in [r#"{"id":"acme/x"}"#, r#"{"id":"acme/x","sha":"main"}"#, r#"{"id":"acme/x","sha":"0123"}"#] {
        let http = Routes::new(vec![(info_url("acme/x"), Ok(extra.to_string()))]);
        let err = resolve_by_id(&http, "hf:acme/x/m.gguf", None).expect_err("no commit");
        assert!(err.contains("commit"), "{err}");
        assert_eq!(http.seen().len(), 1, "no tree read without a commit");
    }
    // A search hit whose id is not an `owner/name` slug is skipped, never fetched.
    let http = Routes::new(vec![(
        "https://huggingface.co/api/models?search=".to_string(),
        Ok(r#"[{"id":"../../etc"},{"id":"a/b?x=1"}]"#.to_string()),
    )]);
    assert!(hf_search(&http, "x", None).expect("search").is_empty());
    assert_eq!(http.seen().len(), 1);
    // A tree path that could escape the repo or break the URL is never offered.
    let tree = format!(
        "[{},{},{}]",
        lfs("../evil.gguf", &hex64('1'), 1),
        lfs("a/./b.gguf", &hex64('2'), 1),
        lfs("x?y.gguf", &hex64('3'), 1)
    );
    let http = Routes::new(vec![(tree_url("acme/x", COMMIT_B), Ok(tree))]);
    assert!(hf_files(&http, "acme/x", COMMIT_B, None).expect("tree").is_empty());
    assert!(hf_files(&http, "acme/x", "main", None).is_err(), "a tree is read at a commit only");
}

#[test]
fn ids_with_a_commit_map_to_their_file() {
    assert_eq!(model_file_from_id(&format!("hf:acme/x/m.gguf@{COMMIT_B}")).unwrap(), "m.gguf");
    assert_eq!(model_file_from_id(&format!("hf:acme/x/Q4/m.gguf@{COMMIT_B}")).unwrap(), "m.gguf");
    // Back-compat: an id without a commit still maps (resume markers and the Models list).
    assert_eq!(model_file_from_id("hf:acme/x/m.gguf").unwrap(), "m.gguf");
    // A suffix that is not a commit is not stripped, and a path that is not a .gguf is malformed.
    for bad in ["hf:acme/x/m.gguf@main", "hf:acme/x/m.gguf@", "hf:acme/x/m.bin", &format!("hf:acme/x/m.py@{COMMIT_B}")] {
        assert!(model_file_from_id(bad).is_err(), "{bad}");
    }
}

#[test]
fn hf_strings_are_bounded_and_links_are_https_only() {
    let repo = "acme/noisy";
    let long = "x".repeat(10_000);
    let tags: Vec<String> = (0..500).map(|i| format!("\"t{i}\"")).collect();
    let extra = format!(
        r#","pipeline_tag":"{long}","cardData":{{"license":"other","license_name":"{long}","license_link":"http://example.com/l"}},"tags":[{}],"gguf":{{"chat_template":"{}"}}"#,
        tags.join(","),
        "y".repeat(300 * 1024)
    );
    let http = Routes::new(vec![
        (info_url(repo), Ok(facts(repo, COMMIT_B, &extra))),
        (tree_url(repo, COMMIT_B), Ok("[]".to_string())),
    ]);
    let r = hf_repo(&http, repo, None, None).expect("facts");
    assert_eq!(r.info.pipeline_tag, None, "an oversized field is dropped, not trusted");
    assert_eq!(r.info.license_name, None);
    assert_eq!(r.info.license_link, None, "only an https link is kept");
    assert_eq!(r.info.chat_template, None, "a template over 256 KiB is dropped");
    assert!(r.info.tags.len() <= 64, "{}", r.info.tags.len());
    assert_eq!(r.info.license.as_deref(), Some("other"));
    assert_eq!(r.commit, COMMIT_B);
}

#[test]
fn a_catalog_hit_serializes_as_the_descriptor_plus_companions() {
    let repo = "acme/vision-gguf";
    let tree = format!(
        "[{},{}]",
        lfs("vision-Q4_0.gguf", &hex64('e'), 40),
        lfs("mmproj-vision-F16.gguf", &hex64('f'), 6)
    );
    let http = Routes::new(vec![(tree_url(repo, COMMIT_B), Ok(tree))]);
    let hits = hf_files(&http, repo, COMMIT_B, None).expect("tree");
    let json = serde_json::to_value(&hits[0]).expect("json");
    // The ModelDescriptor fields stay where the webview reads them (flattened, camelCase).
    assert_eq!(json["id"], format!("hf:{repo}/vision-Q4_0.gguf@{COMMIT_B}"));
    assert_eq!(json["revision"], COMMIT_B);
    assert_eq!(json["sizeBytes"], 40);
    assert_eq!(json["kind"], "gguf");
    assert_eq!(json["companions"][0]["path"], "mmproj-vision-F16.gguf");
    assert_eq!(json["companions"][0]["role"], "mmproj");
    assert_eq!(json["companions"][0]["sha256"], hex64('f'));
    // A hit without companions has no companions key (the pre-WP03 descriptor shape).
    let gh = CatalogHit { model: hits[0].model.clone(), companions: Vec::new() };
    assert!(serde_json::to_value(&gh).expect("json").get("companions").is_none());
}

// ---- L5-WP03 review fixes: path syntax, recursive tree, adapters, the lock, ------------------

#[test]
fn github_ids_and_assets_with_path_syntax_are_refused() {
    // A GitHub asset segment is one plain file name on every OS: a backslash, a drive or a
    // rooted path (Windows), a hidden file or a traversal never maps to a file in the models dir.
    for bad in [
        "github:o/r/..\\evil.gguf@v1",
        "github:o/r/C:\\evil.gguf@v1",
        "github:o/r/C:evil.gguf@v1",
        "github:o/r/\\\\srv\\share\\evil.gguf@v1",
        "github:o/r/.hidden.gguf@v1",
        "github:o/r/evil.bin@v1",
        "github:o/r/..@v1",
        "github:o/r/x\0.gguf@v1",
        "github:o/r/m.gguf@../v1",
        "github:o/r/m.gguf@v1\\x",
        "github:o/r/NUL.gguf@v1",
        "github:o/r/com1.Q4.gguf@v1",
        "github:o/r/Lpt9.gguf@v1",
        "github:o/r/CON .gguf@v1",
        "github:o/r/nul..gguf@v1",
        "github:o/r/CONIN$.gguf@v1",
        "github:o/r/a|b.gguf@v1",
        "github:o/r/a*b.gguf@v1",
        "github:o/r/a?b.gguf@v1",
        "github:o/r/a#b.gguf@v1",
        "github:o/r/a%2fb.gguf@v1",
        "github:o/r/a b.gguf@v1",
        "github:o/r/m.gguf@v1@x",
        "hf:acme/x/a:b.gguf",
        "hf:acme/x/Q4/CON.gguf@0123456789abcdef0123456789abcdef01234567",
        "hf:acme/x/aux.gguf",
    ] {
        assert!(model_file_from_id(bad).is_err(), "{bad:?}");
    }
    assert_eq!(model_file_from_id("github:o/r/m.gguf@v1.0").unwrap(), "m.gguf");
    let long = format!("github:o/r/{}.gguf@v1", "a".repeat(200));
    assert!(model_file_from_id(&long).is_ok(), "a 205-byte asset name is a plain name");
    for ok in ["github:o/r/console.gguf@v1", "github:o/r/com10.gguf@v1", "hf:acme/x/Q4/nully.gguf"] {
        assert!(model_file_from_id(ok).is_ok(), "{ok:?}");
    }
    // An HF tree entry whose file name is not plain on every OS is never offered.
    let tree = format!("[{},{},{}]", lfs("NUL.gguf", &hex64('1'), 1), lfs("a:b.gguf", &hex64('2'), 1), lfs("ok.gguf", &hex64('3'), 1));
    let http = Routes::new(vec![(tree_url("acme/x", COMMIT_B), Ok(tree))]);
    let hits = hf_files(&http, "acme/x", COMMIT_B, None).expect("tree");
    assert_eq!(hits.iter().map(|h| h.model.file.as_str()).collect::<Vec<_>>(), vec!["ok.gguf"]);
    // A release asset whose name is not a plain file name is skipped, sidecar or not.
    let sha = hex64('c');
    let releases = r#"[{"tag_name":"v1","assets":[
        {"name":"..\\evil.gguf","size":1},{"name":"..\\evil.gguf.sha256","size":1},
        {"name":"C:evil.gguf","size":1},{"name":"C:evil.gguf.sha256","size":1},
        {"name":"ok.gguf","size":1},{"name":"ok.gguf.sha256","size":1}
    ]},{"tag_name":"../v2","assets":[{"name":"t.gguf","size":1},{"name":"t.gguf.sha256","size":1}]}]"#;
    let http = FixtureHttp::new(&[("releases/download/", sha.as_str()), ("api.github.com", releases)]);
    let out = github_releases(&http, "o/r", None).expect("resolves");
    assert_eq!(out.iter().map(|d| d.file.as_str()).collect::<Vec<_>>(), vec!["ok.gguf"]);
}

#[test]
fn tripwire_the_download_reads_no_marker_before_the_id_resolves() {
    // The catalog transport also refuses a Content-Range total other than the pinned size.
    let src0 = include_str!("model_catalog.rs");
    let cmd0 = &src0[src0.find("pub async fn model_catalog_download(").expect("fn")..];
    assert!(cmd0[..cmd0.find("\n}\n").expect("ends")].contains(".with_expected_total(desc.size_bytes)"));
    // The download command resolves the id first; the marker is read only under the file's
    // download lock (download_tracked's claim), never from a name taken from the raw id.
    let src = include_str!("model_catalog.rs");
    let f = &src[src.find("pub async fn model_catalog_download(").expect("fn")..];
    let f = &f[..f.find("\n}\n").expect("ends")];
    assert!(!f.contains("expected_sha_for("), "no marker read in the command body");
    assert!(!f.contains("model_file_from_id("), "no file name from the raw id");
    let t = &src[src.find("pub(crate) fn download_tracked(").expect("fn")..];
    let t = &t[..t.find("\n}\n").expect("ends")];
    let claim = t.find("|| {").expect("claim");
    let check = t.find("refuse_changed_sha(").expect("check under the lock");
    let write = t.find("write_download_marker_pinned(").expect("write");
    assert!(claim < check && check < write, "lock, check, then write");
}

#[test]
fn a_changed_sha_is_refused_under_the_lock_and_the_stale_partial_discarded() {
    let dir = catalog_tmp("changed-sha");
    std::fs::create_dir_all(&dir).unwrap();
    let body = gguf_body(7);
    let desc = tiny_descriptor("hf:org/repo/tiny.gguf@0123456789abcdef0123456789abcdef01234567", &body);
    // Another request began this file against another sha and left its partial behind.
    let other = hex64('d');
    write_download_marker_pinned(&dir, "tiny.gguf", &desc.id, body.len() as u64, Some(&other)).unwrap();
    std::fs::write(dir.join("tiny.gguf.part"), &body[..8]).unwrap();
    // An unverified final file from that stale download (renamed, never verified) goes too; a
    // verified file never does (the next test shows the verified fast path is untouched).
    std::fs::write(dir.join("tiny.gguf"), b"stale").unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let probe = MarkerProbe { dir: dir.clone(), body: body.clone(), seen: seen.clone() };
    let err = download_tracked(&dir, &desc.id, &desc, Box::new(probe), |_, _| {}).unwrap_err();
    assert!(err.contains("different checksum"), "{err}");
    assert!(err.contains("Start the download again"), "{err}");
    assert_eq!(*seen.lock().unwrap(), None, "refused before any byte is requested");
    // The old bytes belong to another file: they are discarded with their marker, under the lock,
    // never continued and never verified against the new sha.
    assert!(!marker_path(&dir, "tiny.gguf").exists(), "stale marker discarded");
    assert!(!dir.join("tiny.gguf.part").exists(), "stale partial discarded");
    assert!(!dir.join("tiny.gguf").exists(), "stale unverified final file discarded");
    assert!(!crate::model::is_file_ready(&dir, "tiny.gguf"));
    // The next attempt starts fresh and verifies.
    let probe = MarkerProbe { dir: dir.clone(), body, seen: Default::default() };
    download_tracked(&dir, &desc.id, &desc, Box::new(probe), |_, _| {}).expect("a fresh attempt verifies");
    assert!(crate::model::is_file_ready(&dir, "tiny.gguf"));
    let _ = std::fs::remove_dir_all(&dir);
}

fn tree_page_url(repo: &str, commit: &str) -> String {
    format!("https://huggingface.co/api/models/{repo}/tree/{commit}?recursive=true&limit=1000")
}

#[test]
fn the_tree_is_read_recursively_at_the_commit() {
    let repo = "acme/nested";
    // A recursive listing names the directory and every file under it.
    let tree = format!(
        r#"[{{"type":"directory","path":"Q4","size":0}},{},{},{}]"#,
        lfs("Q4/nested-Q4_0.gguf", &hex64('a'), 10),
        lfs("Q4/mmproj-nested-F16.gguf", &hex64('b'), 5),
        plain("code/sub/modeling_x.py")
    );
    let http = Routes::new(vec![
        (info_url(repo), Ok(facts(repo, COMMIT_B, ""))),
        (tree_page_url(repo, COMMIT_B), Ok(tree)),
    ]);
    let hits = hf_files(&http, repo, COMMIT_B, None).expect("tree");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].model.file, "Q4/nested-Q4_0.gguf");
    assert_eq!(hits[0].companions.len(), 1);
    let d = resolve_by_id(&http, &format!("hf:{repo}/Q4/nested-Q4_0.gguf@{COMMIT_B}"), None).expect("nested");
    assert_eq!(d.sha256, hex64('a'));
    let ins = inspect(&http, repo, None, false, 1).expect("inspects");
    assert!(ins.custom_code, "a .py in a subdirectory is code");
    assert!(http.seen().iter().filter(|u| u.contains("/tree/")).all(|u| u == &tree_page_url(repo, COMMIT_B)), "{:?}", http.seen());
}

#[test]
fn a_full_tree_page_is_reported_incomplete() {
    let repo = "acme/huge";
    let mut entries: Vec<String> = (0..999).map(|i| plain(&format!("shard/f{i}.json"))).collect();
    entries.push(lfs("huge-Q4_0.gguf", &hex64('a'), 10));
    let http = Routes::new(vec![
        (info_url(repo), Ok(facts(repo, COMMIT_B, ""))),
        (tree_page_url(repo, COMMIT_B), Ok(format!("[{}]", entries.join(",")))),
    ]);
    // A full page may have more files after it: the inspection says it could not check them all.
    let ins = inspect(&http, repo, None, false, 1).expect("inspects");
    assert!(ins.warnings.iter().any(|w| w.contains("more than 1000 files")), "{:?}", ins.warnings);
    // A file the page does not list is "not listed", not "not found".
    let err = resolve_by_id(&http, &format!("hf:{repo}/later.gguf@{COMMIT_B}"), None).expect_err("not listed");
    assert!(err.contains("more than 1000 files"), "{err}");
    // A file on the page still resolves.
    assert!(resolve_by_id(&http, &format!("hf:{repo}/huge-Q4_0.gguf@{COMMIT_B}"), None).is_ok());
}

/// A GGUF v3 header whose only key is `general.type = <ty>` (tensor count 0).
fn typed_gguf(ty: &str) -> Vec<u8> {
    let mut b = b"GGUF".to_vec();
    b.extend_from_slice(&3u32.to_le_bytes());
    b.extend_from_slice(&0u64.to_le_bytes());
    b.extend_from_slice(&1u64.to_le_bytes());
    let key = "general.type";
    b.extend_from_slice(&(key.len() as u64).to_le_bytes());
    b.extend_from_slice(key.as_bytes());
    b.extend_from_slice(&8u32.to_le_bytes()); // string
    b.extend_from_slice(&(ty.len() as u64).to_le_bytes());
    b.extend_from_slice(ty.as_bytes());
    b
}

#[test]
fn an_adapter_named_like_weights_is_never_offered_or_served() {
    // Adapter names: a `lora` or `adapter` name part.
    for p in ["gemma-lora-F16.gguf", "my_adapter-Q8_0.gguf", "Q4/x.LoRA.gguf"] {
        assert_eq!(classify_role(p, None), FileRole::Adapter, "{p}");
    }
    assert_eq!(classify_role("explorer-Q4_0.gguf", None), FileRole::Weights);
    let repo = "acme/lora";
    let tree = format!("[{}]", lfs("gemma-lora-F16.gguf", &hex64('a'), 10));
    let http = Routes::new(vec![(tree_page_url(repo, COMMIT_B), Ok(tree))]);
    assert!(hf_files(&http, repo, COMMIT_B, None).expect("tree").is_empty());
    let err = resolve_by_id(&http, &format!("hf:{repo}/gemma-lora-F16.gguf@{COMMIT_B}"), None).expect_err("adapter");
    assert!(err.contains("adapter"), "{err}");

    // An adapter whose file name looks like weights: its header says so once its bytes are
    // verified, and the download reports it as an adapter, never as a ready model to select.
    let dir = catalog_tmp("adapter-header");
    std::fs::create_dir_all(&dir).unwrap();
    let body = typed_gguf("adapter");
    let desc = tiny_descriptor("hf:org/repo/tiny.gguf", &body);
    let probe = MarkerProbe { dir: dir.clone(), body: body.clone(), seen: Default::default() };
    let err = download_tracked(&dir, &desc.id, &desc, Box::new(probe), |_, _| {}).unwrap_err();
    assert!(err.contains("adapter"), "{err}");
    assert!(!marker_path(&dir, "tiny.gguf").exists());
    assert!(!crate::model::is_file_ready(&dir, "tiny.gguf"), "never left as a ready model");
    assert!(!dir.join("tiny.gguf").exists(), "the adapter's bytes are removed");
    assert!(read_local_models(&dir).expect("local").is_empty());
    // Selecting one as the base model is refused by its header; weights and an untyped GGUF pass.
    std::fs::write(dir.join("tiny.gguf"), &body).unwrap();
    let err = refuse_non_base(&dir.join("tiny.gguf")).unwrap_err();
    assert!(err.contains("adapter"), "{err}");
    std::fs::write(dir.join("p.gguf"), typed_gguf("mmproj")).unwrap();
    assert!(refuse_non_base(&dir.join("p.gguf")).unwrap_err().contains("projector"));
    std::fs::write(dir.join("w.gguf"), typed_gguf("model")).unwrap();
    assert!(refuse_non_base(&dir.join("w.gguf")).is_ok());
    std::fs::write(dir.join("u.gguf"), gguf_body(1)).unwrap();
    assert!(refuse_non_base(&dir.join("u.gguf")).is_ok(), "an unreadable header is left to the serve path");
    let src = include_str!("model_catalog.rs");
    let sel = &src[src.find("pub fn model_catalog_select_sync(").expect("fn")..];
    assert!(sel[..sel.find("\n}\n").expect("ends")].contains("refuse_non_base("), "select checks the header");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- L5-WP04: the download preflight (licence, sheet, disk) -----------------------------------

#[test]
fn preflight_names_the_licence_and_offers_a_sheet_only_when_needed() {
    let dir = catalog_tmp("preflight");
    std::fs::create_dir_all(&dir).unwrap();
    let repo = "acme/restricted";
    let tree = format!("[{}]", lfs("r-Q4_0.gguf", &hex64('a'), 1_000));
    let card = r#","cardData":{"license":"other","license_name":"acme-community","license_link":"https://example.com/l"},"gated":false"#;
    let http = Routes::new(vec![
        (format!("https://huggingface.co/api/models/{repo}/revision/{COMMIT_B}?"), Ok(facts(repo, COMMIT_B, card))),
        (tree_url(repo, COMMIT_B), Ok(tree.clone())),
    ]);
    let id = format!("hf:{repo}/r-Q4_0.gguf@{COMMIT_B}");
    let p = preflight(&http, &dir, &id, false, Some(10_000_000_000), 1).expect("preflight");
    assert_eq!((p.repo.as_str(), p.commit.as_str(), p.size_bytes), (repo, COMMIT_B, 1_000));
    assert_eq!(p.license_key, "acme-community");
    assert_eq!(p.license.url.as_deref(), Some("https://example.com/l"));
    let sheet = p.sheet_id.clone().expect("a sheet is needed");
    assert_eq!(p.disk_error, None);
    // No byte was asked for: only the tree and the repo facts were read.
    assert!(http.seen().iter().all(|u| !u.contains("/resolve/")), "{:?}", http.seen());
    // The download refuses until the member accepts; then the gate passes and no sheet is offered.
    let lic = crate::lanes::l5::model_license::license_of(Some(&hf_repo(&http, repo, Some(COMMIT_B), None).expect("facts").info));
    assert!(crate::lanes::l5::model_license::require_accepted(&dir, repo, COMMIT_B, &lic).is_err());
    crate::lanes::l5::model_license::accept(&dir, &sheet, repo, COMMIT_B, "acme-community", 2).expect("accept");
    let p = preflight(&http, &dir, &id, false, Some(10_000_000_000), 3).expect("preflight");
    assert_eq!(p.sheet_id, None);
    // An open licence never offers a sheet; too little disk is said before any byte.
    let open = Routes::new(vec![
        (format!("https://huggingface.co/api/models/{repo}/revision/{COMMIT_B}?"), Ok(facts(repo, COMMIT_B, r#","cardData":{"license":"apache-2.0"},"gated":false"#))),
        (tree_url(repo, COMMIT_B), Ok(tree)),
    ]);
    let p = preflight(&open, &catalog_tmp("preflight-open"), &id, false, Some(1_000), 1).expect("preflight");
    assert_eq!(p.sheet_id, None);
    assert!(p.disk_error.as_deref().is_some_and(|e| e.starts_with("DiskFull:")), "{:?}", p.disk_error);
    assert_eq!(p.need_bytes, 1_000 + crate::lanes::l5::model_license::DISK_MARGIN_BYTES);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_licence_gate_needs_a_pinned_revision() {
    // An acceptance is bound to a commit: a descriptor without one (never produced by the
    // resolver, which pins every HF id) is refused rather than bound to an empty commit.
    let mut d = tiny_descriptor("hf:org/repo/tiny.gguf", &gguf_body(1));
    d.revision = None;
    let err = pinned_revision(&d).expect_err("no revision");
    assert!(err.contains("pinned"), "{err}");
    d.revision = Some(COMMIT_B.to_string());
    assert_eq!(pinned_revision(&d).expect("pinned"), COMMIT_B);
    let src = include_str!("model_catalog.rs");
    assert!(!src.contains("desc.revision.clone().unwrap_or_default()"), "no empty-commit fallback");
}

// ---------------------------------------------------------------------------------------------
// L5-WP08m (0.6.2 MEDIA): an image or video model is never served as the chat model. Owner report
// 2026-12-15: an Ideogram GGUF downloaded, was selected, and llama-server exited on every start.
// ---------------------------------------------------------------------------------------------

/// The owner's Ideogram file's header: four keys, no tokenizer.
fn ideogram_gguf() -> Vec<u8> {
    use crate::lanes::l5::gguf_fixture::{gguf, V};
    gguf(
        3,
        &[
            ("general.architecture", V::s("ideogram")),
            ("general.quantization_version", V::U32(2)),
            ("general.file_type", V::U32(15)),
            ("general.name", V::s("Ideogram-4.6-dev-Q4_K_M")),
        ],
    )
}

#[test]
fn an_image_model_is_refused_as_the_chat_model_and_its_file_is_kept() {
    use crate::lanes::l5::gguf_fixture::{gemma4_weights, gguf, V};
    let dir = catalog_tmp("image-model-select");
    std::fs::create_dir_all(&dir).unwrap();
    let file = "Ideogram-4.6-dev-Q4_K_M.gguf";
    std::fs::write(dir.join(file), ideogram_gguf()).unwrap();
    let err = refuse_non_chat(&dir.join(file)).expect_err("an image model is not a chat model");
    assert!(err.contains("an image model"), "{err}");
    assert!(err.contains("Chat needs a text model"), "{err}");
    assert!(dir.join(file).exists(), "a verified download is never deleted for this");
    // It is still a base model by the older rule (not an adapter or projector): only the chat
    // rule catches it, which is why select needs both.
    assert!(refuse_non_base(&dir.join(file)).is_ok());

    std::fs::write(dir.join("gemma.gguf"), gemma4_weights()).unwrap();
    assert!(refuse_non_chat(&dir.join("gemma.gguf")).is_ok());
    let llama = gguf(3, &[("general.architecture", V::s("llama")), ("tokenizer.ggml.model", V::s("llama"))]);
    std::fs::write(dir.join("llama.gguf"), llama).unwrap();
    assert!(refuse_non_chat(&dir.join("llama.gguf")).is_ok());
    std::fs::write(dir.join("u.gguf"), gguf_body(1)).unwrap();
    assert!(refuse_non_chat(&dir.join("u.gguf")).is_ok(), "an unreadable header is left to the serve path");
    assert!(refuse_non_chat(&dir.join("absent.gguf")).is_ok(), "a missing file is the readiness gate's job");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The body of `fn <name>(` in `src`, up to its closing line.
fn fn_body<'a>(src: &'a str, sig: &str) -> &'a str {
    let at = &src[src.find(sig).unwrap_or_else(|| panic!("{sig} not found"))..];
    &at[..at.find("\n}\n").expect("fn ends")]
}

#[test]
fn tripwire_select_refuses_a_non_chat_model_before_anything_is_served() {
    let src = include_str!("model_catalog.rs");
    let sel = fn_body(src, "pub fn model_catalog_select_sync(");
    let chat = sel.find("refuse_non_chat(&path)").expect("select checks the chat rule");
    let serve = sel.find(".select_model_with_projector(").expect("select serves");
    assert!(chat < serve, "the check runs before the server is switched");
}

#[test]
fn tripwire_the_restart_refuses_a_non_chat_model_before_starting() {
    // The selected model survives a restart: without this, a member who selected an image model
    // before 0.6.2 would keep a crash loop after the upgrade.
    let src = include_str!("serve.rs");
    let start = fn_body(src, "pub async fn model_serve_start(");
    let chat = start
        .find("refuse_non_chat(&current)")
        .expect("start checks the chat rule");
    let spawn = start.find("model_serve_start_sync(").expect("start spawns");
    assert!(chat < spawn, "the check runs before llama-server is spawned");
    assert!(start.contains("refuse_non_base(&current)"), "and the base rule");
}

#[test]
fn hf_search_leaves_out_image_and_video_generation_repos() {
    let sha = hex64('A');
    let tree = format!(r#"[{{"path":"model-q4.gguf","size":135,"lfs":{{"oid":"sha256:{sha}","size":4590807392}}}}]"#);
    let pics_tree = format!(r#"[{{"path":"Pics-Q4_K_M.gguf","size":135,"lfs":{{"oid":"sha256:{sha}","size":6182887808}}}}]"#);
    let pics_info = format!(r#"{{"id":"acme/pics-gguf","sha":"{COMMIT_B}","pipeline_tag":"text-to-image","tags":["gguf"],"config":{{}}}}"#);
    let clip_info = format!(r#"{{"id":"acme/clip-gguf","sha":"{COMMIT_B}","tags":["gguf","text-to-video"],"config":{{}}}}"#);
    let http = FixtureHttp::new(&[
        (format!("/tree/{COMMIT_A}").as_str(), tree.as_str()),
        (format!("/tree/{COMMIT_B}").as_str(), pics_tree.as_str()),
        ("/models/acme/cool-gguf?", INFO_A),
        ("/models/acme/pics-gguf?", pics_info.as_str()),
        ("/models/acme/clip-gguf?", clip_info.as_str()),
        ("search=", r#"[{"id":"acme/pics-gguf"},{"id":"acme/cool-gguf"},{"id":"acme/clip-gguf"}]"#),
    ]);
    let out = hf_search(&http, "q", None).expect("search resolves");
    let repos: Vec<&str> = out.iter().map(|h| h.model.repo.as_str()).collect();
    assert_eq!(repos, vec!["acme/cool-gguf"], "only the chat model is offered");
}
