// L2-WP12 (planset v060) — D-4 gate records persist across restarts. Pure: temp dirs and an
// in-memory keyring that outlives a "restart" (a new GateStore over the same folder); nothing
// reaches the OS keychain or a network. Reuses the real tool-output fixtures of
// deploy_gate_tests.rs through its helpers (this module is included next to it).
use super::persist::{GatePersistence, LoadOutcome, GATE_FILE, KEY_ACCOUNT};
use super::*;
use crate::custody::{CustodyError, Keyring};
use std::collections::HashMap as StdHashMap;
use std::sync::{Arc, Mutex as StdMutex};

const FORGE_PASS: &str = include_str!("../tests/fixtures/deploygate/forge-pass.json");
const SLITHER_CLEAN: &str = include_str!("../tests/fixtures/deploygate/slither-clean.json");
const SLITHER_HIGH: &str = include_str!("../tests/fixtures/deploygate/slither-high.json");
const ADERYN_CLEAN: &str =
    include_str!("../tests/fixtures/deploygate/aderyn-clean.handwritten.json");
const MEDUSA_PASS: &str = include_str!("../tests/fixtures/deploygate/medusa-pass.handwritten.txt");
const ANVIL_RECEIPT: &str = include_str!("../tests/fixtures/deploygate/anvil-receipt.json");
const ANVIL_TX: &str = include_str!("../tests/fixtures/deploygate/anvil-tx.json");
const INITCODE: &str = include_str!("../tests/fixtures/deploygate/initcode.hex");

/// A fixed "now" for the tests (2026-11-28T00:00:00Z), far from 0 so age arithmetic is real.
const T0: u64 = 1_795_996_800_000;
const HOUR_MS: u64 = 60 * 60 * 1000;

struct TestDir(std::path::PathBuf);

impl TestDir {
    fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "citrate-gatepersist-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("temp dir");
        TestDir(p)
    }
    fn gate_dir(&self) -> std::path::PathBuf {
        self.0.join(persist::GATE_DIR)
    }
    fn file(&self) -> std::path::PathBuf {
        self.gate_dir().join(GATE_FILE)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An in-memory keyring whose contents survive a restart (clones share one map).
#[derive(Clone, Default)]
struct SharedKeyring(Arc<StdMutex<StdHashMap<String, Vec<u8>>>>);

impl SharedKeyring {
    fn has_key(&self) -> bool {
        self.0.lock().unwrap().contains_key(KEY_ACCOUNT)
    }
}

impl Keyring for SharedKeyring {
    fn get(&self, account: &str) -> std::result::Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &[u8]) -> std::result::Result<(), CustodyError> {
        self.0
            .lock()
            .unwrap()
            .insert(account.to_string(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> std::result::Result<(), CustodyError> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

fn ran(output: &str) -> ToolRun {
    ToolRun::Ran {
        output: output.to_string(),
        duration_ms: 1234,
        tool_version: Some("test".into()),
    }
}

/// Every gate item green on the real hello-mint bytecode (as deploy_gate_tests::green_inputs).
fn green() -> GateInputs {
    let ic = INITCODE.trim().trim_start_matches("0x");
    let (code, args) = ic.split_at(ic.len() - 64);
    let tx: serde_json::Value = serde_json::from_str(ANVIL_TX).expect("fixture json");
    GateInputs {
        bytecode_hex: format!("0x{code}"),
        constructor_args_hex: Some(format!("0x{args}")),
        compiler: CompilerSettings {
            solc_version: "0.8.28".into(),
            optimizer: true,
            optimizer_runs: 200,
            evm_version: "cancun".into(),
            via_ir: false,
        },
        forge_tests: ran(FORGE_PASS),
        slither: ran(SLITHER_CLEAN),
        aderyn: ran(ADERYN_CLEAN),
        medusa: MedusaInput {
            run: ran(MEDUSA_PASS),
            call_budget: 50_000,
        },
        fork_dry_run: Some(ForkDryRunInput {
            run: ran(ANVIL_RECEIPT),
            tx_input_hex: tx["input"].as_str().expect("input").to_string(),
            citrate_precompiles: PrecompileUse::None,
        }),
        fork_in_core: None,
    }
}

fn initcode(inp: &GateInputs) -> Vec<u8> {
    initcode_from_hex(&inp.bytecode_hex, inp.constructor_args_hex.as_deref()).expect("initcode")
}

/// A store with persistence attached over `d`, as the app's start-up does, at `now`.
fn boot(d: &TestDir, kr: &SharedKeyring, now: u64) -> (GateStore, LoadOutcome) {
    let store = GateStore::default();
    let outcome = store
        .attach_persistence(
            GatePersistence::new(d.gate_dir(), Box::new(kr.clone()), GATE_RECORD_MAX_AGE_MS),
            now,
        )
        .expect("attach never fails start-up");
    (store, outcome)
}

// ---------------------------------------------------------------- the Gherkin scenario

#[test]
fn ready_survives_restart() {
    let d = TestDir::new("ready");
    let kr = SharedKeyring::default();
    let inp = green();
    let rec = evaluate(&inp, T0).expect("evaluates");
    assert_eq!(rec.verdict, Verdict::Ready);
    {
        let (store, first) = boot(&d, &kr, T0);
        assert_eq!(first, LoadOutcome::NoFile);
        store.record(rec.clone()).expect("records");
    }
    assert!(d.file().is_file(), "the record was sealed to disk");
    assert!(kr.has_key(), "the key was minted for the first file");

    // The app restarts an hour later: a new store over the same folder and keyring.
    let (store, outcome) = boot(&d, &kr, T0 + HOUR_MS);
    assert_eq!(outcome, LoadOutcome::Loaded { kept: 1, dropped: 0 });
    let got = store.require_ready(&initcode(&inp)).expect("READY after the restart");
    assert_eq!(got, rec, "the record comes back exactly as it was evaluated");
    assert_eq!(
        store.get(&rec.initcode_hash).map(|r| r.verdict),
        Some(Verdict::Ready),
        "deploy_gate_lookup(H) is READY"
    );
}

#[test]
fn not_ready_after_ready_survives_restart_as_not_ready() {
    let d = TestDir::new("revoke");
    let kr = SharedKeyring::default();
    let inp = green();
    {
        let (store, _) = boot(&d, &kr, T0);
        store.record(evaluate(&inp, T0).expect("evaluates")).expect("records");
        let mut bad = green();
        bad.slither = ran(SLITHER_HIGH);
        store
            .record(evaluate(&bad, T0 + 1).expect("evaluates"))
            .expect("records");
    }
    let (store, _) = boot(&d, &kr, T0 + HOUR_MS);
    let err = store
        .require_ready(&initcode(&inp))
        .expect_err("the later NOT READY still wins after the restart");
    assert!(err.contains("NOT READY"), "{err}");
    assert!(err.contains("Slither"), "{err}");
    let h = initcode_hash(&initcode(&inp));
    assert_eq!(store.get(&h).map(|r| r.verdict), Some(Verdict::NotReady));
    assert_eq!(store.len(), 1, "one record per hash, the latest");
}

#[test]
fn tampered_file_yields_no_records() {
    let d = TestDir::new("tamper");
    let kr = SharedKeyring::default();
    let inp = green();
    {
        let (store, _) = boot(&d, &kr, T0);
        store.record(evaluate(&inp, T0).expect("evaluates")).expect("records");
    }
    let clean = std::fs::read(d.file()).expect("sealed file");
    // One flipped bit anywhere (header, ciphertext or tag) means the file does not open.
    for at in [0, 8, 9, clean.len() / 2, clean.len() - 1] {
        let mut bytes = clean.clone();
        bytes[at] ^= 0x01;
        std::fs::write(d.file(), &bytes).expect("write tampered");
        let (store, outcome) = boot(&d, &kr, T0 + HOUR_MS);
        assert!(
            matches!(outcome, LoadOutcome::Unreadable(_)),
            "byte {at}: {outcome:?}"
        );
        assert_eq!(store.len(), 0, "byte {at}: no records");
        assert!(store.require_ready(&initcode(&inp)).is_err(), "byte {at}");
    }
    // A truncated file and a file of junk also mean no records.
    for bytes in [clean[..20].to_vec(), b"not a sealed file".to_vec(), Vec::new()] {
        std::fs::write(d.file(), &bytes).expect("write");
        let (store, outcome) = boot(&d, &kr, T0 + HOUR_MS);
        assert!(matches!(outcome, LoadOutcome::Unreadable(_)), "{outcome:?}");
        assert_eq!(store.len(), 0);
    }
}

#[test]
fn missing_key_with_existing_file_refuses_instead_of_minting() {
    let d = TestDir::new("nokey");
    let kr = SharedKeyring::default();
    let inp = green();
    {
        let (store, _) = boot(&d, &kr, T0);
        store.record(evaluate(&inp, T0).expect("evaluates")).expect("records");
    }
    let sealed = std::fs::read(d.file()).expect("sealed file");

    // The key is gone (a new keychain, or it was deleted) but the file is still there.
    let empty = SharedKeyring::default();
    let (store, outcome) = boot(&d, &empty, T0 + HOUR_MS);
    assert_eq!(outcome, LoadOutcome::KeyMissing);
    assert_eq!(store.len(), 0, "no records without the key");
    assert!(!empty.has_key(), "no key was minted over a file it cannot open");

    // A READY recorded in this session stays in memory only: no key is minted and the file
    // that the restored key could still open is left as it is.
    store.record(evaluate(&inp, T0 + 2).expect("evaluates")).expect("records in memory");
    assert!(store.require_ready(&initcode(&inp)).is_ok(), "READY for this session");
    assert!(!empty.has_key(), "still no key minted");
    assert_eq!(std::fs::read(d.file()).expect("file kept"), sealed);

    // Restoring the original key opens the original file again.
    let (store, outcome) = boot(&d, &kr, T0 + HOUR_MS);
    assert_eq!(outcome, LoadOutcome::Loaded { kept: 1, dropped: 0 });
    assert!(store.require_ready(&initcode(&inp)).is_ok());
}

#[test]
fn not_ready_without_the_key_clears_the_file_so_it_cannot_return_ready() {
    let d = TestDir::new("nokey-revoke");
    let kr = SharedKeyring::default();
    let inp = green();
    {
        let (store, _) = boot(&d, &kr, T0);
        store.record(evaluate(&inp, T0).expect("evaluates")).expect("records");
    }
    let empty = SharedKeyring::default();
    {
        let (store, _) = boot(&d, &empty, T0 + 1);
        let mut bad = green();
        bad.slither = ran(SLITHER_HIGH);
        store
            .record(evaluate(&bad, T0 + 2).expect("evaluates"))
            .expect("records");
    }
    // The key comes back, but the latest evaluation (NOT READY) must still win: the READY
    // that only the old key could open is gone, never reloaded.
    let (store, _) = boot(&d, &kr, T0 + HOUR_MS);
    assert!(store.require_ready(&initcode(&inp)).is_err());
}

#[test]
fn record_older_than_limit_is_not_ready() {
    let d = TestDir::new("age");
    let kr = SharedKeyring::default();
    let inp = green();
    {
        let (store, _) = boot(&d, &kr, T0);
        store.record(evaluate(&inp, T0).expect("evaluates")).expect("records");
    }
    // At the limit it is still READY.
    let (store, _) = boot(&d, &kr, T0 + GATE_RECORD_MAX_AGE_MS);
    assert!(store.require_ready(&initcode(&inp)).is_ok(), "at the limit");

    // One millisecond past it, the gate must run again.
    let (store, outcome) = boot(&d, &kr, T0 + GATE_RECORD_MAX_AGE_MS + 1);
    assert_eq!(outcome, LoadOutcome::Loaded { kept: 0, dropped: 1 });
    let err = store
        .require_ready(&initcode(&inp))
        .expect_err("past the limit it is not READY");
    assert!(err.to_lowercase().contains("deploy gate"), "{err}");

    // A record from the future (the clock moved back) is not trusted either.
    let (store, outcome) = boot(&d, &kr, T0 - HOUR_MS);
    assert_eq!(outcome, LoadOutcome::Loaded { kept: 0, dropped: 1 });
    assert!(store.require_ready(&initcode(&inp)).is_err());
}

#[test]
fn the_placeholder_record_lifetime_is_seven_days() {
    // Q-7 is open; the lane file's placeholder is 7 days.
    assert_eq!(GATE_RECORD_MAX_AGE_MS, 7 * 24 * HOUR_MS);
}

#[test]
fn no_open_ceremony_survives_restart() {
    let d = TestDir::new("ceremony");
    let kr = SharedKeyring::default();
    let inp = green();
    let ic = initcode(&inp);
    let old_id = {
        let (store, _) = boot(&d, &kr, T0);
        let cer = crate::ceremony::SignatureCeremony::new();
        store.record(evaluate(&inp, T0).expect("evaluates")).expect("records");
        let (_, view) = store
            .open_ceremony(
                &ic,
                || {
                    Ok(cer.request(crate::ceremony::SignatureIntent {
                        origin: "local-user".into(),
                        kind: crate::ceremony::IntentKind::Transaction,
                        chain_id: 40204,
                        raw: r#"{"from":"0x1111111111111111111111111111111111111111","value":"0x0","data":"0x6000","gas":"0x5208","chainId":"0x9d0c"}"#.into(),
                    }))
                },
                |_| {},
            )
            .expect("opens");
        assert!(cer.status(&view.id).is_some(), "pending before the restart");
        view.id
    };
    let sealed = std::fs::read(d.file()).expect("sealed file");
    assert!(
        !sealed.windows(old_id.len()).any(|w| w == old_id.as_bytes()),
        "no ceremony id is written to the gate file"
    );

    // After the restart the ceremony state is new (pending ceremonies are memory only, E-27).
    let (store, _) = boot(&d, &kr, T0 + HOUR_MS);
    let cer = crate::ceremony::SignatureCeremony::new();
    assert!(cer.status(&old_id).is_none(), "the old ceremony does not exist");
    assert!(
        cer.reject(&old_id).is_err(),
        "and no decision (approve or reject) can be taken on it"
    );
    // The reloaded store tracks no ceremony from before the restart, so a NOT READY revokes none.
    let mut bad = green();
    bad.slither = ran(SLITHER_HIGH);
    store
        .record_and_revoke(evaluate(&bad, T0 + HOUR_MS).expect("evaluates"), |id| {
            panic!("no ceremony from before the restart is tracked: {id}")
        })
        .expect("records");
}

#[test]
fn bound_of_64_kept_after_reload() {
    let d = TestDir::new("bound");
    let kr = SharedKeyring::default();
    let extra = 6;
    let mut hashes = Vec::new();
    {
        let (store, _) = boot(&d, &kr, T0);
        for i in 0..(MAX_GATE_RECORDS + extra) {
            let mut inp = green();
            inp.constructor_args_hex = Some(format!("0x{i:064x}"));
            let rec = evaluate(&inp, T0 + i as u64).expect("evaluates");
            hashes.push(rec.initcode_hash.clone());
            store.record(rec).expect("records");
        }
        assert_eq!(store.len(), MAX_GATE_RECORDS);
    }
    let (store, outcome) = boot(&d, &kr, T0 + HOUR_MS);
    assert_eq!(
        outcome,
        LoadOutcome::Loaded {
            kept: MAX_GATE_RECORDS,
            dropped: 0
        }
    );
    assert_eq!(store.len(), MAX_GATE_RECORDS);
    for h in &hashes[..extra] {
        assert!(store.get(h).is_none(), "evicted before the restart stays evicted");
    }
    for h in &hashes[extra..] {
        assert!(store.get(h).is_some(), "kept");
    }
    // The eviction order survives too: one more record evicts the oldest kept one.
    let mut inp = green();
    inp.constructor_args_hex = Some(format!("0x{:064x}", 9_999));
    store
        .record(evaluate(&inp, T0 + HOUR_MS).expect("evaluates"))
        .expect("records");
    assert!(store.get(&hashes[extra]).is_none(), "the oldest kept is evicted next");
    assert!(store.get(&hashes[extra + 1]).is_some());
}

// ---------------------------------------------------------------- file hygiene and verification

#[test]
fn the_file_holds_no_plaintext_and_is_owner_only() {
    let d = TestDir::new("hygiene");
    let kr = SharedKeyring::default();
    let rec = evaluate(&green(), T0).expect("evaluates");
    {
        let (store, _) = boot(&d, &kr, T0);
        store.record(rec.clone()).expect("records");
    }
    let bytes = std::fs::read(d.file()).expect("sealed file");
    let needle = rec.initcode_hash.trim_start_matches("0x").as_bytes().to_vec();
    assert!(!bytes.windows(needle.len()).any(|w| w == needle.as_slice()));
    assert!(!bytes.windows(5).any(|w| w == b"READY"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(d.file()).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "owner-only file");
        let dmode = std::fs::metadata(d.gate_dir()).expect("meta").permissions().mode() & 0o777;
        assert_eq!(dmode, 0o700, "owner-only folder");
    }
}

#[test]
fn a_sealed_record_that_does_not_verify_means_no_records() {
    // A file sealed with the right key whose record does not re-verify (its binding hash does
    // not match its init-code hash and compiler, or READY while an item fails) is refused whole.
    let d = TestDir::new("verify");
    let kr = SharedKeyring::default();
    let rec = evaluate(&green(), T0).expect("evaluates");
    // A valid record for another init code, sealed next to each bad one: the file is refused
    // whole, and each bad record is judged on its own check (its hash is not a duplicate).
    let mut other_inputs = green();
    other_inputs.constructor_args_hex = Some(format!("0x{:064x}", 7));
    let other = evaluate(&other_inputs, T0).expect("evaluates");
    assert_ne!(other.initcode_hash, rec.initcode_hash);

    let mut wrong_binding = rec.clone();
    wrong_binding.compiler.optimizer_runs += 1;
    let mut ready_with_a_failing_item = rec.clone();
    ready_with_a_failing_item.items[1].pass = false;
    let mut not_ready_with_every_item_passing = rec.clone();
    not_ready_with_every_item_passing.verdict = Verdict::NotReady;
    let mut ready_without_output = rec.clone();
    ready_without_output.items[4].evidence.output_sha256 = None;
    let mut missing_item = rec.clone();
    missing_item.items.pop();
    let mut bad_hash = rec.clone();
    bad_hash.initcode_hash = "0xAA".into();

    for (what, bad) in [
        ("binding", wrong_binding),
        ("ready-failing", ready_with_a_failing_item),
        ("not-ready-passing", not_ready_with_every_item_passing),
        ("no-output", ready_without_output),
        ("missing-item", missing_item),
        ("bad-hash", bad_hash),
    ] {
        persist::write_records_for_test(&d.gate_dir(), &kr, &[other.clone(), bad])
            .expect("seals");
        let (store, outcome) = boot(&d, &kr, T0 + HOUR_MS);
        assert!(matches!(outcome, LoadOutcome::Unreadable(_)), "{what}: {outcome:?}");
        assert_eq!(store.len(), 0, "{what}: no records, not even the good one");
    }

    // Duplicate hashes and more records than the bound are refused too.
    persist::write_records_for_test(&d.gate_dir(), &kr, &[rec.clone(), rec.clone()])
        .expect("seals");
    let (store, _) = boot(&d, &kr, T0 + HOUR_MS);
    assert_eq!(store.len(), 0, "duplicate hash");

    // Positive control: the same helper with only good records loads them.
    persist::write_records_for_test(&d.gate_dir(), &kr, &[other.clone(), rec.clone()])
        .expect("seals");
    let (store, outcome) = boot(&d, &kr, T0 + HOUR_MS);
    assert_eq!(outcome, LoadOutcome::Loaded { kept: 2, dropped: 0 });
    assert_eq!(store.len(), 2);
}

#[test]
fn the_gate_persist_flag_is_on_unless_set_to_an_off_word() {
    assert!(persist::flag_on(None));
    assert!(persist::flag_on(Some("1")));
    assert!(persist::flag_on(Some("on")));
    for off in ["0", "off", "false", "no", " OFF ", "No"] {
        assert!(!persist::flag_on(Some(off)), "{off:?}");
    }
}

#[test]
fn without_persistence_the_store_is_memory_only_as_before() {
    // The rollback (flag off) is today's behavior: nothing is written anywhere.
    let d = TestDir::new("memonly");
    let store = GateStore::default();
    store
        .record(evaluate(&green(), T0).expect("evaluates"))
        .expect("records");
    assert!(!d.gate_dir().exists());
    assert_eq!(store.len(), 1);
}
