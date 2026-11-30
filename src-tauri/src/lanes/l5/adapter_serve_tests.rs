// L5-WP13: adapter serving moved out of fl_rounds.rs into lanes/l5/adapter_serve.rs (refactor,
// no behaviour change). Written red-first: `adapter_serve` did not exist, so this file did not
// compile. The 63 fl_rounds_tests.rs tests still run against the same functions through
// fl_rounds' re-export; these pin the moved surface from L5's side.
//
// Fixtures: gate records are built directly (the gate itself is L8's and is tested there), over
// real files in a temp dir and a real `LlamaServerManager` that is never started.

use super::adapter_serve::*;
use crate::fl_rounds::{AdapterGateRecord, FlRounds, GateDecision, GateVerdict, STORE_FILE};
use rand::RngCore;
use std::path::{Path, PathBuf};

const NOW: u64 = 1_790_000_000_000;

fn tmpdir(tag: &str) -> PathBuf {
    let mut d = std::env::temp_dir();
    let mut r = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut r);
    d.push(format!("l5-adapter-serve-{tag}-{}", hex::encode(r)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write_adapter(dir: &Path, body: &[u8]) -> (PathBuf, String) {
    let p = dir.join("adapter.gguf");
    std::fs::write(&p, body).unwrap();
    (p, hex::encode(<sha2::Sha256 as sha2::Digest>::digest(body)))
}

fn record(adapter: &Path, sha: &str, base: &str, verdict: GateVerdict) -> AdapterGateRecord {
    AdapterGateRecord {
        adapter_sha256: sha.into(),
        adapter_path: adapter.to_string_lossy().to_string(),
        base_model: base.into(),
        decided_at_ms: NOW,
        round: None,
        decision: GateDecision {
            verdict,
            reasons: vec!["fixture".into()],
            metrics: vec![],
            composite_base: 0.5,
            composite_candidate: 0.6,
        },
    }
}

fn manager(dir: &Path, model: &str, port: u16) -> crate::serve::LlamaServerManager {
    crate::serve::LlamaServerManager::new(
        dir.join("no-such-bin"),
        dir.join(model),
        dir.join("crash.jsonl"),
        port,
    )
}

fn lora_arg(m: &crate::serve::LlamaServerManager) -> Option<String> {
    let args = m.spawn_args_for_test();
    args.iter()
        .position(|a| a == "--lora")
        .map(|i| args[i + 1].clone())
}

#[test]
fn load_unload_reapply_are_unchanged() {
    let d = tmpdir("load");
    let store = d.join("adapters");
    let fl = FlRounds::with_store(d.join(STORE_FILE));
    let (p, h) = write_adapter(&d, b"GGUF\x03\x00\x00\x00adapter-l5");

    // Load: refused before a gate record, then served from the content-addressed copy.
    assert!(authorize_load(&fl, &h, "m.gguf", &store)
        .unwrap_err()
        .contains("eval gate"));
    fl.record_gate(record(&p, &h, "m", GateVerdict::Accept))
        .unwrap();
    let served = authorize_load(&fl, &h, "m.gguf", &store).unwrap();
    assert_eq!(served, adapter_store_path(&store, &h));
    assert_eq!(served, store.join(format!("{h}.gguf")));
    assert_eq!(std::fs::read(&served).unwrap(), std::fs::read(&p).unwrap());
    assert!(authorize_load(&fl, &h, "other.gguf", &store)
        .unwrap_err()
        .contains("base model"));

    // Remembered across a restart: a fresh state over the same file re-applies into the argv.
    fl.set_active(&h, "m.gguf").unwrap();
    let again = FlRounds::with_store(d.join(STORE_FILE));
    let mgr = manager(&d, "m.gguf", 18190);
    reapply_into(&again, &mgr, &store);
    assert_eq!(lora_arg(&mgr), Some(served.to_string_lossy().to_string()));
    assert!(again.restore_error().is_none());
    // Another base: kept remembered, not applied.
    let other = manager(&d, "other.gguf", 18191);
    reapply_into(&again, &other, &store);
    assert_eq!(other.lora(), None);
    assert!(again.active().is_some());

    // Unload: only when something is served or remembered; afterwards nothing is re-applied.
    assert!(!unload_needed(false, false));
    assert!(unload_needed(true, false) && unload_needed(false, true) && unload_needed(true, true));
    again.forget_active().unwrap();
    let after = manager(&d, "m.gguf", 18192);
    reapply_into(&again, &after, &store);
    assert_eq!(after.lora(), None);

    // A base switch drops a set adapter, and only then.
    let (a, b) = (Path::new("/m/a.gguf"), Path::new("/m/b.gguf"));
    assert!(base_switch_drops_adapter(Some(&served), a, b));
    assert!(!base_switch_drops_adapter(Some(&served), a, a));
    assert!(!base_switch_drops_adapter(None, a, b));
}

#[test]
fn gate_reject_unloads_served_adapter() {
    let d = tmpdir("reject");
    let store = d.join("adapters");
    let fl = FlRounds::with_store(d.join(STORE_FILE));
    let (p, h) = write_adapter(&d, b"GGUF\x03\x00\x00\x00adapter-r");
    let accept = record(&p, &h, "m", GateVerdict::Accept);
    fl.record_gate(accept.clone()).unwrap();
    let served = authorize_load(&fl, &h, "m.gguf", &store).unwrap();

    // ACCEPT again on the served base keeps it; a record for nothing served changes nothing.
    assert!(!must_unload_after_gate(
        &accept,
        Some(&served),
        &store,
        "m.gguf"
    ));
    assert!(!must_unload_after_gate(&accept, None, &store, "m.gguf"));
    let other = adapter_store_path(&store, &"2".repeat(64));
    assert!(!must_unload_after_gate(
        &accept,
        Some(&other),
        &store,
        "m.gguf"
    ));
    // ACCEPT measured on another base than the served one (FlRoundGate.tla, LoadedIsAccepted).
    let elsewhere = record(&p, &h, "other", GateVerdict::Accept);
    assert!(must_unload_after_gate(
        &elsewhere,
        Some(&served),
        &store,
        "m.gguf"
    ));
    // REJECT of the served adapter: unload, and the next load is refused with the reasons.
    let reject = record(&p, &h, "m", GateVerdict::Reject);
    assert!(must_unload_after_gate(
        &reject,
        Some(&served),
        &store,
        "M.GGUF"
    ));
    fl.record_gate(reject).unwrap();
    let err = authorize_load(&fl, &h, "m.gguf", &store).unwrap_err();
    assert!(err.contains("rejected") && err.contains("fixture"), "{err}");
    assert_eq!(restore_active(&fl, "m.gguf", &store).unwrap(), None);
}

#[test]
fn toctou_rehash_on_copy() {
    let d = tmpdir("toctou");
    let store = d.join("adapters");
    let fl = FlRounds::with_store(d.join(STORE_FILE));
    let (p, h) = write_adapter(&d, b"GGUF\x03\x00\x00\x00adapter-t");
    fl.record_gate(record(&p, &h, "m", GateVerdict::Accept))
        .unwrap();

    // The source changed between the gate and the load: refused, no copy and no .part left.
    std::fs::write(&p, b"GGUF\x03\x00\x00\x00swapped").unwrap();
    assert!(authorize_load(&fl, &h, "m.gguf", &store)
        .unwrap_err()
        .contains("changed"));
    assert!(!adapter_store_path(&store, &h).exists());
    assert!(!store.join(format!("{h}.gguf.part")).exists());

    // Restored and loaded; then the source changes: the served copy keeps the gated bytes.
    std::fs::write(&p, b"GGUF\x03\x00\x00\x00adapter-t").unwrap();
    let served = authorize_load(&fl, &h, "m.gguf", &store).unwrap();
    std::fs::write(&p, b"GGUF\x03\x00\x00\x00swapped-again").unwrap();
    assert_eq!(
        std::fs::read(&served).unwrap(),
        b"GGUF\x03\x00\x00\x00adapter-t"
    );
    // A good copy is reused without reading the source.
    assert_eq!(authorize_load(&fl, &h, "m.gguf", &store).unwrap(), served);
    // A tampered copy is re-hashed and removed; with a bad source the load is refused.
    std::fs::write(&served, b"GGUF\x03\x00\x00\x00tampered").unwrap();
    assert!(authorize_load(&fl, &h, "m.gguf", &store).is_err());
    assert!(!served.exists());
    // With the source good again the copy is rebuilt from it.
    std::fs::write(&p, b"GGUF\x03\x00\x00\x00adapter-t").unwrap();
    let rebuilt = authorize_load(&fl, &h, "m.gguf", &store).unwrap();
    assert_eq!(
        std::fs::read(&rebuilt).unwrap(),
        b"GGUF\x03\x00\x00\x00adapter-t"
    );
}

#[test]
fn a_hash_that_is_not_sha256_hex_is_refused_before_any_lookup() {
    let d = tmpdir("hex");
    let fl = FlRounds::with_store(d.join(STORE_FILE));
    let err = authorize_load(&fl, "xyz", "m.gguf", &d).unwrap_err();
    assert!(err.contains("sha256 hex"), "{err}");
    // Upper case and surrounding space are normalised, as before the move.
    let (p, h) = write_adapter(&d, b"GGUF\x03\x00\x00\x00adapter-h");
    fl.record_gate(record(&p, &h, "m", GateVerdict::Accept))
        .unwrap();
    let served = authorize_load(
        &fl,
        &format!(" {} ", h.to_ascii_uppercase()),
        "m.gguf",
        &d.join("a"),
    );
    assert_eq!(served.unwrap(), adapter_store_path(&d.join("a"), &h));
}

/// The move kept every name: fl_rounds re-exports the moved functions (its commands, serve.rs,
/// model_catalog.rs and L8's fl_adapter_fetch.rs call them as `fl_rounds::…`), and fl_rounds no
/// longer carries its own copy of any of them.
#[test]
fn fl_rounds_reexports_the_moved_surface_and_keeps_no_copy() {
    let fl = include_str!("../../fl_rounds.rs");
    let marker = "pub(crate) use crate::lanes::l5::adapter_serve::{";
    let list: String = fl
        .match_indices(marker)
        .map(|(i, _)| &fl[i..i + fl[i..].find("};").expect("end of use")])
        .collect();
    assert!(!list.is_empty(), "fl_rounds re-exports adapter_serve");
    for name in [
        "adapter_store_path",
        "authorize_load",
        "base_switch_drops_adapter",
        "forget_after_base_switch",
        "must_unload_after_gate",
        "reapply_before_start",
        "reapply_into",
        "restore_active",
        "unload_needed",
    ] {
        assert!(list.contains(name), "fl_rounds re-exports {name}");
        assert!(
            !fl.contains(&format!("fn {name}(")),
            "fl_rounds keeps no copy of {name}"
        );
    }
    for private in [
        "fn adapter_lock(",
        "enum LoraChoice",
        "fn restart_with_lora(",
        "fn adapter_store(",
    ] {
        assert!(
            !fl.contains(private),
            "fl_rounds keeps no copy of `{private}`"
        );
    }
    // The serving rules hold the one adapter lock with the gate, loads and unloads.
    let me = include_str!("adapter_serve.rs");
    let i = me
        .find("pub fn reapply_before_start(")
        .expect("reapply_before_start");
    let body = &me[i..i + me[i..].find("\n}\n").expect("end")];
    assert!(
        body.contains("adapter_lock()"),
        "the re-apply holds the adapter lock"
    );
}
