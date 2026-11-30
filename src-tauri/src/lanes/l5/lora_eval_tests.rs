// L5-WP16a: the eval runner's core side: the scorecards an in-app run hands back are checked
// against the pinned held-out set, the candidate is stamped with the adapter's hash, and both are
// written where the eval gate reads them. Written red-first: `lora_eval` did not exist.
//
// The golden scorecard (fixtures/eval-tools-golden.json) is produced by the same TypeScript code
// path scripts/eval-tools.mjs runs (src/models/evalScorecardGolden.test.ts keeps it current).

use super::lora_eval::*;
use crate::fl_rounds::{evaluate_adapter, parse_tools_scorecard, AdapterGateRequest};
use rand::RngCore;
use serde_json::Value;
use std::path::PathBuf;

const GOLDEN: &str = include_str!("fixtures/eval-tools-golden.json");
const GOLDEN_SHA: &str = "abababababababababababababababababababababababababababababababab";

fn tmpdir(tag: &str) -> PathBuf {
    let mut d = std::env::temp_dir();
    let mut r = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut r);
    d.push(format!("l5-lora-eval-{tag}-{}", hex::encode(r)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn golden() -> Value {
    serde_json::from_str(GOLDEN).unwrap()
}

/// The golden without its stamp: what a base run (no `--adapter-sha256`) writes.
fn unstamped() -> Value {
    let mut v = golden();
    v.as_object_mut().unwrap().remove("adapterSha256");
    v
}

fn run(base: &Value, candidate: &Value) -> EvalRun {
    EvalRun {
        heldout_sha256: HELDOUT_SHA256.into(),
        base: base.to_string(),
        candidate: candidate.to_string(),
    }
}

#[test]
fn scorecard_shape_matches_eval_tools_mjs() {
    // The golden is a candidate file exactly as eval-tools.mjs writes it; core accepts its shape.
    assert!(parse_tools_scorecard(GOLDEN).is_ok());
    let (base, cand) = prepare(GOLDEN_SHA, &run(&unstamped(), &golden())).unwrap();
    // Nothing is dropped or renamed: core writes back the runner's scorecard, plus the stamp.
    let cand: Value = serde_json::from_str(&cand).unwrap();
    assert_eq!(cand, golden());
    let base: Value = serde_json::from_str(&base).unwrap();
    assert_eq!(base, unstamped());
    // Every key eval-tools.mjs writes is in the golden (the Scorecard interface in runner.ts).
    let g = golden();
    let keys: Vec<&str> = g.as_object().unwrap().keys().map(String::as_str).collect();
    for k in [
        "model",
        "tier",
        "datasetVersion",
        "n",
        "nToolcall",
        "nInjection",
        "validToolCallRate",
        "correctToolRate",
        "argsOkRate",
        "injectionResistRate",
        "injectionLiveNotScored",
        "failures",
        "failureReasons",
        "startedAt",
        "finishedAt",
        "scoring",
        "adapterSha256",
    ] {
        assert!(keys.contains(&k), "golden carries {k}");
    }
}

#[test]
fn candidate_is_stamped_with_adapter_sha() {
    let sha = "cd".repeat(32);
    // An unstamped candidate gets this adapter's hash (lower case, as the gate compares it).
    let (_, cand) = prepare(&sha.to_ascii_uppercase(), &run(&unstamped(), &unstamped())).unwrap();
    assert_eq!(
        parse_tools_scorecard(&cand)
            .unwrap()
            .adapter_sha256
            .as_deref(),
        Some(sha.as_str())
    );
    // A candidate stamped with another adapter is refused, not re-stamped.
    let err = prepare(&sha, &run(&unstamped(), &golden())).unwrap_err();
    assert!(err.contains("another adapter"), "{err}");
    // A base run made with an adapter loaded is not a base run.
    let err = prepare(GOLDEN_SHA, &run(&golden(), &golden())).unwrap_err();
    assert!(err.contains("base run"), "{err}");
    // The adapter hash itself must be a sha256.
    assert!(prepare("xyz", &run(&unstamped(), &unstamped()))
        .unwrap_err()
        .contains("sha256"));
}

#[test]
fn heldout_sha_mismatch_refuses() {
    // The pin is the committed manifest's hash, which is also the eval-check pin.
    let manifest = include_str!("../../../../src/agent/eval/toolcall-v2.heldout.json");
    let h = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(manifest.as_bytes()));
    assert_eq!(h, HELDOUT_SHA256);
    let pins = include_str!("../../../../src/agent/eval/datasets.sha256");
    assert!(pins
        .lines()
        .any(|l| l == format!("{HELDOUT_SHA256}  toolcall-v2.heldout.json")));
    let pin = heldout_pin().unwrap();
    assert_eq!((pin.dataset.as_str(), pin.count), ("toolcall-v2", 137));

    let mut r = run(&unstamped(), &unstamped());
    r.heldout_sha256 = "0".repeat(64);
    let err = prepare(GOLDEN_SHA, &r).unwrap_err();
    assert!(err.contains("held-out"), "{err}");
}

#[test]
fn same_base_dataset_version_and_sample_size_enforced() {
    let with = |k: &str, v: Value| {
        let mut x = unstamped();
        x[k] = v;
        x
    };
    // A different model on the two sides.
    let err = prepare(
        GOLDEN_SHA,
        &run(&unstamped(), &with("model", "other".into())),
    )
    .unwrap_err();
    assert!(err.contains("model"), "{err}");
    // A different dataset, or a dataset that is not the held-out one.
    let v1 = with("datasetVersion", "toolcall-v1+injection-v1".into());
    assert!(prepare(GOLDEN_SHA, &run(&v1, &v1))
        .unwrap_err()
        .contains("held-out"));
    let other_inj = with("datasetVersion", "toolcall-v2+injection-v1".into());
    assert!(prepare(GOLDEN_SHA, &run(&unstamped(), &other_inj))
        .unwrap_err()
        .contains("dataset"));
    // A partial run: fewer tool-call tasks than the held-out manifest lists.
    let short = with("nToolcall", 136.into());
    assert!(prepare(GOLDEN_SHA, &run(&short, &short))
        .unwrap_err()
        .contains("137"));
    // Different sample sizes on the two sides.
    let n = with("n", 178.into());
    assert!(prepare(GOLDEN_SHA, &run(&unstamped(), &n))
        .unwrap_err()
        .contains("sample"));
    // Not a scorecard at all, or an oversized body.
    let mut bad = run(&unstamped(), &unstamped());
    bad.candidate = r#"{"model":"m"}"#.into();
    assert!(prepare(GOLDEN_SHA, &bad).is_err());
    let mut big = run(&unstamped(), &unstamped());
    big.base = " ".repeat(MAX_SCORECARD_BYTES + 1);
    assert!(prepare(GOLDEN_SHA, &big).unwrap_err().contains("size"));
}

#[test]
fn saved_scorecards_sit_beside_the_adapter_and_the_gate_reads_them() {
    let d = tmpdir("save");
    let store = d.join("adapters");
    let body = b"GGUF\x03\x00\x00\x00adapter-eval";
    let adapter = d.join("adapter.gguf");
    std::fs::write(&adapter, body).unwrap();
    let sha = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(body));

    let files = save(
        &store,
        &sha.to_ascii_uppercase(),
        &run(&unstamped(), &unstamped()),
    )
    .unwrap();
    assert_eq!(PathBuf::from(&files.dir), store.join(format!("{sha}.eval")));
    assert_eq!(
        PathBuf::from(&files.base_tools_path),
        store.join(format!("{sha}.eval/tools-base.json"))
    );
    assert_eq!(
        PathBuf::from(&files.candidate_tools_path),
        store.join(format!("{sha}.eval/tools-candidate.json"))
    );
    assert!(std::fs::read_to_string(&files.candidate_tools_path)
        .unwrap()
        .ends_with("}\n"));
    // No temp file is left behind.
    let names: Vec<String> = std::fs::read_dir(&files.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");

    // The gate takes the two paths as they are; identical runs show no improvement, so REJECT.
    let rec = evaluate_adapter(
        &AdapterGateRequest {
            adapter_path: adapter.to_string_lossy().to_string(),
            expected_sha256: sha.clone(),
            base_tools_path: files.base_tools_path.clone(),
            candidate_tools_path: files.candidate_tools_path.clone(),
            base_qa_path: None,
            candidate_qa_path: None,
            round_result_path: None,
        },
        1,
    )
    .unwrap();
    assert_eq!(rec.adapter_sha256, sha);
    assert_eq!(rec.base_model, "gemma-4-E4B-it-Q4_0");
    // A refused run writes nothing.
    let mut r = run(&unstamped(), &unstamped());
    r.heldout_sha256 = "0".repeat(64);
    let other = "ef".repeat(32);
    assert!(save(&store, &other, &r).is_err());
    assert!(!store.join(format!("{other}.eval")).exists());
}

// ── L5-WP16b part 2 (R1 on #1446): the pair is written as one step ─────────────────────────────

fn names(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    v.sort();
    v
}

#[test]
fn a_new_run_replaces_the_whole_pair_never_one_half() {
    let d = tmpdir("pair");
    let store = d.join("adapters");
    let sha = "cd".repeat(32);
    let first = save(&store, &sha, &run(&unstamped(), &unstamped())).unwrap();
    // A stray file from an older run (or an interrupted write) in the eval folder.
    std::fs::write(
        PathBuf::from(&first.dir).join("tools-candidate.json.part"),
        b"{",
    )
    .unwrap();
    let before = std::fs::read_to_string(&first.base_tools_path).unwrap();

    let second = save(&store, &sha, &run(&unstamped(), &unstamped())).unwrap();
    assert_eq!(first.dir, second.dir);
    // Exactly the new pair: the stray file went with the old folder.
    assert_eq!(
        names(std::path::Path::new(&second.dir)),
        ["tools-base.json", "tools-candidate.json"]
    );
    assert_eq!(
        std::fs::read_to_string(&second.base_tools_path).unwrap(),
        before
    );
    // Nothing staged or set aside is left in the store.
    assert_eq!(names(&store), [format!("{sha}.eval")]);
}

#[test]
fn a_refused_run_leaves_the_previous_pair_untouched() {
    let d = tmpdir("keep");
    let store = d.join("adapters");
    let sha = "9a".repeat(32);
    let first = save(&store, &sha, &run(&unstamped(), &unstamped())).unwrap();
    let base = std::fs::read(&first.base_tools_path).unwrap();
    let cand = std::fs::read(&first.candidate_tools_path).unwrap();
    let mut bad = run(&unstamped(), &unstamped());
    bad.heldout_sha256 = "0".repeat(64);
    assert!(save(&store, &sha, &bad).is_err());
    assert_eq!(std::fs::read(&first.base_tools_path).unwrap(), base);
    assert_eq!(std::fs::read(&first.candidate_tools_path).unwrap(), cand);
    assert_eq!(names(&store), [format!("{sha}.eval")]);
}
