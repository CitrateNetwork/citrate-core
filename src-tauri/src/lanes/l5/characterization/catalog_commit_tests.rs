// L5-CATALOG (characterization; L5-WP01 #812, made stricter by L5-WP03). Included into
// `model_catalog::tests` from model_catalog_tests.rs; registry ci/characterization.d/l5.json.
//
// L5-WP01 pinned two catalog behaviours as they were at a826e441 so that L5-WP03 had to replace
// them on purpose: resolution at `main` (E3) and the projector listed as a model (E4). L5-WP03
// replaces both with the stricter tests below, under new names (ADR
// docs/adr/ADR-2026-11-28-l5-catalog-superseded.md):
//
// * `catalog_resolves_at_main_today` -> `catalog_resolves_at_the_commit_sha`: search and
//   download-by-id read the repo's commit sha first and resolve the tree at that commit, so an
//   upstream re-upload can no longer turn a download into a checksum mismatch (#767, catalog side).
// * `catalog_lists_mmproj_as_a_model_today` -> `search_offers_only_weights_and_attaches_companions`:
//   only weights are offered; the projector (`mmproj-*`) and the draft models (`mtp-*`) are listed
//   as companions of those weights.
//
// The fixtures are the real Hugging Face API answers for `ggml-org/gemma-4-E4B-it-GGUF` at commit
// 8903cb40 (read 2026-11-28; lane L5 evidence E1, E5): the repo facts and the whole tree, with each
// file's LFS sha256 and size. No network: an injected client answers.

mod lq_l5_catalog {
    use crate::model::{ModelKind, ModelSource};
    use crate::model_catalog::{hf_files, hf_search, resolve_by_id, FileRole};
    use crate::oidc::{AuthError, HttpClient};
    use std::sync::Mutex;

    const REPO: &str = "ggml-org/gemma-4-E4B-it-GGUF";
    const COMMIT: &str = "8903cb408c7df39cde2ed15fac397e6d7be92951";
    const WEIGHTS: &str = "gemma-4-E4B-it-Q4_0.gguf";
    const WEIGHTS_SHA: &str = "a555b900214b477d8880e7832e0b8925e139b0159640036b09fe472b6f2097f2";
    const MMPROJ: &str = "mmproj-gemma-4-E4B-it-Q8_0.gguf";
    const MMPROJ_SHA: &str = "9257f21a0f5358204b4a612cff83fad2e56412f4f607f0049331ce60c0cf9d34";

    /// `GET /api/models/{REPO}?expand[]=sha&expand[]=gguf&...` (chat template left out).
    const INFO: &str = r#"{"_id":"69ccf46adde35a707bce8754","id":"ggml-org/gemma-4-E4B-it-GGUF",
      "sha":"8903cb408c7df39cde2ed15fac397e6d7be92951",
      "gguf":{"total":7518069290,"architecture":"gemma4","context_length":131072,"bos_token":"<bos>","eos_token":"<eos>","totalFileSize":15053092064},
      "cardData":{"license":"apache-2.0","pipeline_tag":"any-to-any","tags":["gguf","quantized"],"base_model":["google/gemma-4-E4B-it"]},
      "tags":["gguf","quantized","any-to-any","base_model:google/gemma-4-E4B-it","base_model:quantized:google/gemma-4-E4B-it","license:apache-2.0","endpoints_compatible","region:us","conversational"],
      "pipeline_tag":"any-to-any","gated":false,"config":{}}"#;

    /// `GET /api/models/{REPO}/tree/{COMMIT}` (xetHash and pointerSize left out).
    const TREE: &str = r#"[
      {"type":"file","path":".gitattributes","size":2604,"oid":"85016e36343b1acb2882b5114e768ce460567db7"},
      {"type":"file","path":".src_sha","size":212,"oid":"72b34cd01fb85bcf75a1ed7eda28ca84eae77ca8"},
      {"type":"file","path":"README.md","size":648,"oid":"ccb1885823d39278ded13bd6ebd70e0e24e3bdb3"},
      {"type":"file","path":"convert.log","size":707620,"oid":"865cfbf7388e4623a4e3e7b9a99019fe0ccea343"},
      {"type":"file","path":"gemma-4-E4B-it-BF16.gguf","size":136,"lfs":{"oid":"490e8b2163d5ce7f816b41960d8262b733a5edf3cd25b399ccdd1a548a9d2089","size":15053092064}},
      {"type":"file","path":"gemma-4-E4B-it-Q4_0.gguf","size":135,"lfs":{"oid":"a555b900214b477d8880e7832e0b8925e139b0159640036b09fe472b6f2097f2","size":4590807392}},
      {"type":"file","path":"gemma-4-E4B-it-Q8_0.gguf","size":135,"lfs":{"oid":"49008e7cc7edadf154c8748904a89ee86eb6905d220aac568f6b7b92ca6aa0c6","size":8031237344}},
      {"type":"file","path":"mmproj-gemma-4-E4B-it-BF16.gguf","size":134,"lfs":{"oid":"fc1c6a1b566041bf41268b388bf59f0431ab86b3f4a7e34e996c0b4772509e37","size":991552288}},
      {"type":"file","path":"mmproj-gemma-4-E4B-it-Q8_0.gguf","size":134,"lfs":{"oid":"9257f21a0f5358204b4a612cff83fad2e56412f4f607f0049331ce60c0cf9d34","size":559874848}},
      {"type":"file","path":"mtp-gemma-4-E4B-it-BF16.gguf","size":134,"lfs":{"oid":"5fe3a6c5ebd2f241d9f27d2529fbf023564a6ac4c3db501fa7837887f37ece77","size":171766880}},
      {"type":"file","path":"mtp-gemma-4-E4B-it-Q4_0.gguf","size":133,"lfs":{"oid":"d19a11e4fd5019967d9296f77f4d3e139c8903909f70c3a9cf009c9af4b9b88d","size":59678240}},
      {"type":"file","path":"mtp-gemma-4-E4B-it-Q8_0.gguf","size":133,"lfs":{"oid":"f38ae62962657c7a6303c49bbb147e9ae23634e911cfa532fac0818c2e18b665","size":98653280}}
    ]"#;

    /// Answers the HF search, repo-facts and tree-at-COMMIT endpoints (nothing else, `main` least
    /// of all) and records every URL it was asked for.
    struct Recording {
        seen: Mutex<Vec<String>>,
    }

    impl Recording {
        fn new() -> Self {
            Recording {
                seen: Mutex::new(Vec::new()),
            }
        }

        fn seen(&self) -> Vec<String> {
            self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
    }

    fn info_prefix() -> String {
        format!("https://huggingface.co/api/models/{REPO}?")
    }

    fn tree_at_commit() -> String {
        format!("https://huggingface.co/api/models/{REPO}/tree/{COMMIT}?recursive=true&limit=1000")
    }

    impl HttpClient for Recording {
        fn get(&self, url: &str, _bearer: Option<&str>) -> Result<String, AuthError> {
            self.seen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(url.to_string());
            if url.starts_with("https://huggingface.co/api/models?search=") {
                return Ok(format!(r#"[{{"id":"{REPO}"}}]"#));
            }
            if url.starts_with(&info_prefix()) {
                return Ok(INFO.to_string());
            }
            if url == tree_at_commit() {
                return Ok(TREE.to_string());
            }
            Err(AuthError::Network)
        }

        fn post_form(&self, _url: &str, _form: &[(&str, &str)]) -> Result<String, AuthError> {
            Err(AuthError::Network)
        }
    }

    #[test]
    fn catalog_resolves_at_the_commit_sha() {
        let pinned_id = format!("hf:{REPO}/{WEIGHTS}@{COMMIT}");
        let pinned_url = format!("https://huggingface.co/{REPO}/resolve/{COMMIT}/{WEIGHTS}");

        // An id without a commit (a resume marker from before 0.6.0) still resolves: the repo's
        // commit is read first, then the tree at that commit. Never `main`.
        let http = Recording::new();
        let d = resolve_by_id(&http, &format!("hf:{REPO}/{WEIGHTS}"), None).expect("resolves");
        let seen = http.seen();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen[0].starts_with(&info_prefix()), "{seen:?}");
        assert!(seen[0].contains("expand%5B%5D=sha"), "{seen:?}");
        assert_eq!(seen[1], tree_at_commit());
        assert_eq!(d.revision.as_deref(), Some(COMMIT));
        assert_eq!(d.id, pinned_id, "the id grows @<commit>");
        assert_eq!(d.sha256, WEIGHTS_SHA);
        assert_eq!(d.size_bytes, 4_590_807_392);
        assert_eq!(d.download_url().as_deref(), Some(pinned_url.as_str()));

        // A pinned id resolves at its own commit, with no repo-facts read at all.
        let http = Recording::new();
        let d = resolve_by_id(&http, &pinned_id, None).expect("resolves");
        assert_eq!(http.seen(), vec![tree_at_commit()]);
        assert_eq!(d.id, pinned_id);
        assert_eq!(d.download_url().as_deref(), Some(pinned_url.as_str()));

        // Search reads each hit's commit, then its tree at that commit.
        let http = Recording::new();
        let hits = hf_search(&http, "gemma", None).expect("search");
        let seen = http.seen();
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(seen[0].contains("/api/models?search=gemma&filter=gguf"), "{seen:?}");
        assert!(seen[1].starts_with(&info_prefix()), "{seen:?}");
        assert_eq!(seen[2], tree_at_commit());
        assert!(!hits.is_empty());
        for h in &hits {
            assert_eq!(h.model.revision.as_deref(), Some(COMMIT), "{}", h.model.id);
            assert!(h.model.id.ends_with(&format!("@{COMMIT}")), "{}", h.model.id);
            let url = h.model.download_url().unwrap_or_default();
            assert!(url.contains(&format!("/resolve/{COMMIT}/")), "{url}");
        }
        for u in http.seen() {
            assert!(!u.contains("/main"), "nothing resolves at main: {u}");
        }
    }

    #[test]
    fn search_offers_only_weights_and_attaches_companions() {
        let http = Recording::new();
        let hits = hf_search(&http, "gemma", None).expect("search");
        let names: Vec<&str> = hits.iter().map(|h| h.model.file.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "gemma-4-E4B-it-BF16.gguf",
                WEIGHTS,
                "gemma-4-E4B-it-Q8_0.gguf"
            ],
            "only weights are offered as models"
        );
        for h in &hits {
            assert!(matches!(h.model.source, ModelSource::Hf), "{}", h.model.id);
            assert!(matches!(h.model.kind, ModelKind::Gguf), "{}", h.model.id);
            assert_eq!(h.model.repo, REPO);
            let companions: Vec<(&str, FileRole)> = h
                .companions
                .iter()
                .map(|c| (c.path.as_str(), c.role))
                .collect();
            assert_eq!(
                companions,
                vec![
                    ("mmproj-gemma-4-E4B-it-BF16.gguf", FileRole::Mmproj),
                    (MMPROJ, FileRole::Mmproj),
                    ("mtp-gemma-4-E4B-it-BF16.gguf", FileRole::Draft),
                    ("mtp-gemma-4-E4B-it-Q4_0.gguf", FileRole::Draft),
                    ("mtp-gemma-4-E4B-it-Q8_0.gguf", FileRole::Draft),
                ],
                "{}",
                h.model.id
            );
        }
        // The projector keeps its real size and hash, as a companion.
        let mmproj = hits[1]
            .companions
            .iter()
            .find(|c| c.path == MMPROJ)
            .expect("mmproj companion");
        assert_eq!(mmproj.size_bytes, 559_874_848);
        assert_eq!(mmproj.sha256.as_deref(), Some(MMPROJ_SHA));
        assert_eq!(mmproj.quant.as_deref(), Some("Q8_0"));

        // The same at the tree level, and a projector id is refused as a model.
        let files = hf_files(&Recording::new(), REPO, COMMIT, None).expect("tree");
        assert_eq!(files.len(), 3);
        assert!(files
            .iter()
            .all(|h| !h.model.file.starts_with("mmproj-") && !h.model.file.starts_with("mtp-")));
        let err = resolve_by_id(&Recording::new(), &format!("hf:{REPO}/{MMPROJ}@{COMMIT}"), None)
            .expect_err("a projector is not a model");
        assert!(err.contains("projector"), "{err}");
    }
}
