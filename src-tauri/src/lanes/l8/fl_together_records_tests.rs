// L8-WP10b2: the real together records over temp dirs and an in-memory keyring (test fixtures,
// Rule 1). apply/withdraw run unchanged from fl_together_consent; only the stores are real.
use super::*;
use crate::custody::{CustodyError, Keyring};
use crate::fl_datasets::{ingest_folder, CreateRequest, CreateSource};
use crate::fl_work::ShareLevel;
use crate::lanes::l8::fl_together::TogetherRounds;
use crate::lanes::l8::fl_together_consent::{apply, build_plan, withdraw, TogetherChoice};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex as StdMutex;

const ROUND: &str = "0x00000000000000000000000000000000000000000000000000000000000000b1";
const NOW_S: u64 = 1_800_000_000;

#[derive(Default)]
struct MemKeyring(StdMutex<HashMap<String, Vec<u8>>>);

impl Keyring for MemKeyring {
    fn get(&self, a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        Ok(self.0.lock().unwrap().get(a).cloned())
    }
    fn set(&self, a: &str, s: &[u8]) -> Result<(), CustodyError> {
        self.0.lock().unwrap().insert(a.into(), s.to_vec());
        Ok(())
    }
    fn delete(&self, a: &str) -> Result<(), CustodyError> {
        self.0.lock().unwrap().remove(a);
        Ok(())
    }
}

struct DeadKeyring;

impl Keyring for DeadKeyring {
    fn get(&self, _a: &str) -> Result<Option<Vec<u8>>, CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn set(&self, _a: &str, _s: &[u8]) -> Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
    fn delete(&self, _a: &str) -> Result<(), CustodyError> {
        Err(CustodyError::KeyringUnavailable)
    }
}

fn tmp(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    // Under an `ai.citrate.core` folder, as core's app data is, so the worker mount is accepted.
    let d = std::env::temp_dir().join("ai.citrate.core").join(format!(
        "fltogether-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn catalogue() -> TogetherRounds {
    let e = serde_json::json!({
        "roundId": ROUND, "title": "Orchard builders", "kind": "open", "groupHash": null,
        "baseModelSha256": format!("0x{}", "aa".repeat(32)),
        "startAdapterSha256": format!("0x{}", "bb".repeat(32)),
        "dataClass": "conversations", "loraRank": 16, "minParticipants": 3,
        "opensAt": NOW_S - 60, "closesAt": NOW_S + 86_400, "leaseHours": 2,
        "frlClusterId": format!("0x{}", "cc".repeat(32)), "ordinal": 1,
        "configHash": format!("0x{}", "dd".repeat(32)), "terms": null,
    });
    TogetherRounds::Listed {
        operator: "Citrate".into(),
        coordinator_url: "https://fl.citrate.example".into(),
        issued_at: NOW_S - 30,
        rounds: vec![serde_json::from_value(e).expect("entry")],
    }
}

fn plan(data: DataChoice, share: ShareLevel) -> TogetherPlan {
    let choice = TogetherChoice {
        round_id: ROUND.into(),
        data,
        share,
    };
    build_plan(&catalogue(), &choice, NOW_S).expect("plan")
}

fn fresh(_p: &TogetherPlan) -> TogetherRounds {
    catalogue()
}

struct Env {
    root: PathBuf,
    fl: FlRounds,
}

impl Env {
    fn new(tag: &str) -> Self {
        let root = tmp(tag);
        let fl = FlRounds::with_store(root.join("fl_rounds.json"));
        Env { root, fl }
    }
    fn hermes(&self) -> PathBuf {
        self.root.join("hermes")
    }
    fn mount(&self) -> PathBuf {
        self.root.join("fl-worker").join("mount")
    }
}

fn traj_on(dir: &Path) -> bool {
    fl_trajectories::load(dir).unwrap().enabled
}

#[test]
fn apply_writes_the_three_real_records_and_withdraw_takes_the_round_back() {
    let env = Env::new("conv");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    let p = plan(DataChoice::Conversations { max: 50 }, ShareLevel::Light);
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    let got = apply(&p, &p.consent_hash, &fresh(&p), &mut r, false, NOW_S).unwrap();
    assert!(!got.training_scheduled);
    assert!(traj_on(&env.hermes()));
    let t = work.terms().unwrap().unwrap();
    assert_eq!(t.level, Some(ShareLevel::Light));
    assert_eq!(t.floor_salt_per_unit, None, "no money value is written");
    assert_eq!(env.fl.consented_rounds().unwrap(), vec![ROUND.to_string()]);
    assert!(r.has_round_consent(ROUND).unwrap());

    let w = withdraw(ROUND, &mut r);
    assert_eq!(w.problems, Vec::<String>::new());
    assert!(env.fl.consented_rounds().unwrap().is_empty());
    assert_eq!(r.notes, vec![NO_WORKER_RUNS.to_string()]);
}

#[test]
fn the_share_keeps_the_members_floor_and_classes() {
    let env = Env::new("keep");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    let mine = preset(
        ShareLevel::Full,
        Some("2.50"),
        vec!["hermes-conversations".into()],
    );
    work.save_terms(mine, 1).unwrap();
    let p = plan(DataChoice::Conversations { max: 5 }, ShareLevel::Balanced);
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    apply(&p, &p.consent_hash, &fresh(&p), &mut r, true, NOW_S).unwrap();
    let t = work.terms().unwrap().unwrap();
    assert_eq!(t.level, Some(ShareLevel::Balanced));
    assert_eq!(t.floor_salt_per_unit.as_deref(), Some("2.50"));
    assert_eq!(t.data_classes, vec!["hermes-conversations".to_string()]);
}

#[test]
fn a_failed_share_write_puts_the_conversations_switch_back_and_writes_no_round() {
    let env = Env::new("deadwork");
    let k = MemKeyring::default();
    let dead = DeadKeyring;
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &dead);
    let p = plan(DataChoice::Conversations { max: 5 }, ShareLevel::Light);
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    let e = apply(&p, &p.consent_hash, &fresh(&p), &mut r, false, NOW_S).unwrap_err();
    assert!(e.starts_with("nothing was changed"), "{e}");
    assert!(!traj_on(&env.hermes()), "the switch is back off");
    assert!(env.fl.consented_rounds().unwrap().is_empty());
}

/// The real records, with the last write (the round consent) made to fail.
struct FailRound<'a, 'b>(&'b mut AppRecords<'a>);

impl Records for FailRound<'_, '_> {
    fn has_round_consent(&self, r: &str) -> Result<bool, String> {
        self.0.has_round_consent(r)
    }
    fn write(&mut self, step: Step, plan: &TogetherPlan) -> Result<(), String> {
        match step {
            Step::RoundConsent => Err("injected".into()),
            _ => self.0.write(step, plan),
        }
    }
    fn undo(&mut self, step: Step, plan: &TogetherPlan) -> Result<(), String> {
        self.0.undo(step, plan)
    }
    fn remove_round_consent(&mut self, r: &str) -> Result<(), String> {
        self.0.remove_round_consent(r)
    }
    fn stop_worker(&mut self, r: &str) -> Result<(), String> {
        self.0.stop_worker(r)
    }
    fn delete_export(&mut self, r: &str) -> Result<(), String> {
        self.0.delete_export(r)
    }
}

#[test]
fn a_failed_round_consent_write_takes_back_the_share_and_the_switch() {
    let env = Env::new("deadround");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    let p = plan(DataChoice::Conversations { max: 5 }, ShareLevel::Full);
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    let e = apply(
        &p,
        &p.consent_hash,
        &fresh(&p),
        &mut FailRound(&mut r),
        false,
        NOW_S,
    )
    .unwrap_err();
    assert_eq!(e, "nothing was changed: injected");
    assert!(!traj_on(&env.hermes()));
    assert_eq!(
        work.terms().unwrap(),
        None,
        "terms written for this join are removed"
    );
    assert!(env.fl.consented_rounds().unwrap().is_empty());
}

#[test]
fn a_take_back_restores_terms_the_member_already_had() {
    let env = Env::new("restore");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    let mine = preset(ShareLevel::Light, None, vec![]);
    work.save_terms(mine.clone(), 1).unwrap();
    let p = plan(DataChoice::Conversations { max: 5 }, ShareLevel::Full);
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    assert!(apply(
        &p,
        &p.consent_hash,
        &fresh(&p),
        &mut FailRound(&mut r),
        false,
        NOW_S
    )
    .is_err());
    assert_eq!(work.terms().unwrap(), Some(mine));
}

#[test]
fn a_dataset_join_writes_its_round_consent_with_the_cards_words_and_withdraw_ends_it() {
    let env = Env::new("ds");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k).with_worker_mount(env.mount());
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    // The member's folder sits outside core's protected data folder.
    let src = std::env::temp_dir().join(format!("fltogether-notes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("LICENSE"), "MIT License\n").unwrap();
    std::fs::write(src.join("a.txt"), "Cut above the bud.\n").unwrap();
    let req = CreateRequest {
        name: "Notes".into(),
        data_class: "orchard-notes".into(),
        source: CreateSource::Folder {
            path: String::new(),
        },
        consent_statement: "Use these notes.".into(),
    };
    let id = ds
        .create(&req, ingest_folder(&src, 1).unwrap(), 1)
        .unwrap()
        .version
        .dataset;
    let p = plan(
        DataChoice::Dataset {
            dataset: id.clone(),
            version: 1,
        },
        ShareLevel::Light,
    );
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    apply(&p, &p.consent_hash, &fresh(&p), &mut r, false, NOW_S).unwrap();
    let rc = ds.round_consents(&id).unwrap();
    assert_eq!(rc.len(), 1);
    assert_eq!(rc[0].statement, AppRecords::statement(&p));
    assert!(rc[0].statement.contains(&p.consent_hash));
    assert!(
        rc[0].statement.contains(&p.words[1]),
        "what is read, in the card's words"
    );
    assert!(
        !traj_on(&env.hermes()),
        "a dataset join leaves the conversations switch alone"
    );

    let w = withdraw(ROUND, &mut r);
    assert_eq!(w.problems, Vec::<String>::new());
    assert!(ds.round_consents(&id).unwrap()[0].withdrawn_at_ms.is_some());
}

// SEC6-04 (lead decision 2026-11-30): Stop turns OFF recording the join turned on, from a flag
// persisted next to the switch, so a restart between join and Stop does not lose it.

const ROUND2: &str = "0x00000000000000000000000000000000000000000000000000000000000000b2";

fn catalogue_two() -> TogetherRounds {
    let mut c = catalogue();
    if let TogetherRounds::Listed { rounds, .. } = &mut c {
        let mut e = rounds[0].clone();
        e.round_id = ROUND2.into();
        e.ordinal = 2;
        rounds.push(e);
    }
    c
}

fn plan_in(cat: &TogetherRounds, round: &str) -> TogetherPlan {
    let choice = TogetherChoice {
        round_id: round.into(),
        data: DataChoice::Conversations { max: 5 },
        share: ShareLevel::Light,
    };
    build_plan(cat, &choice, NOW_S).expect("plan")
}

#[test]
fn withdraw_turns_recording_off_when_the_join_turned_it_on() {
    let env = Env::new("sec604-off");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    let p = plan(DataChoice::Conversations { max: 5 }, ShareLevel::Light);
    {
        let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
        apply(&p, &p.consent_hash, &fresh(&p), &mut r, false, NOW_S).unwrap();
    }
    assert!(traj_on(&env.hermes()));
    assert!(env.hermes().join(RECORDING_FLAG_FILE).exists(), "flag persisted");
    // A new records instance (as after a restart) still knows the join turned it on.
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 9);
    let w = withdraw(ROUND, &mut r);
    assert_eq!(w.problems, Vec::<String>::new());
    assert!(!traj_on(&env.hermes()), "Stop turns recording back off");
    assert_eq!(
        fl_trajectories::load(&env.hermes()).unwrap().changed_at_ms,
        Some(9)
    );
    assert!(!env.hermes().join(RECORDING_FLAG_FILE).exists());
}

#[test]
fn withdraw_keeps_recording_on_when_the_member_had_it_on() {
    let env = Env::new("sec604-had");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    let mine = TrajectorySettings {
        enabled: true,
        changed_at_ms: Some(3),
    };
    fl_trajectories::save(&env.hermes(), &mine).unwrap();
    let p = plan(DataChoice::Conversations { max: 5 }, ShareLevel::Light);
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    apply(&p, &p.consent_hash, &fresh(&p), &mut r, false, NOW_S).unwrap();
    assert!(!env.hermes().join(RECORDING_FLAG_FILE).exists());
    let w = withdraw(ROUND, &mut r);
    assert_eq!(w.problems, Vec::<String>::new());
    assert_eq!(fl_trajectories::load(&env.hermes()).unwrap(), mine);
}

#[test]
fn withdraw_keeps_recording_on_when_the_member_switched_it_since_the_join() {
    let env = Env::new("sec604-since");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    let p = plan(DataChoice::Conversations { max: 5 }, ShareLevel::Light);
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    apply(&p, &p.consent_hash, &fresh(&p), &mut r, false, NOW_S).unwrap();
    // The member turns it off and on again in Settings: now it is their choice.
    let theirs = TrajectorySettings {
        enabled: true,
        changed_at_ms: Some(8),
    };
    fl_trajectories::save(&env.hermes(), &theirs).unwrap();
    let w = withdraw(ROUND, &mut r);
    assert_eq!(w.problems, Vec::<String>::new());
    assert_eq!(fl_trajectories::load(&env.hermes()).unwrap(), theirs);
    assert!(!env.hermes().join(RECORDING_FLAG_FILE).exists());
}

#[test]
fn withdraw_keeps_recording_on_while_another_joined_round_still_reads_conversations() {
    let env = Env::new("sec604-two");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    let cat = catalogue_two();
    let (p1, p2) = (plan_in(&cat, ROUND), plan_in(&cat, ROUND2));
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    apply(&p1, &p1.consent_hash, &cat, &mut r, false, NOW_S).unwrap();
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 8);
    apply(&p2, &p2.consent_hash, &cat, &mut r, false, NOW_S).unwrap();
    assert!(withdraw(ROUND, &mut r).problems.is_empty());
    assert!(traj_on(&env.hermes()), "round 2 still reads conversations");
    assert!(withdraw(ROUND2, &mut r).problems.is_empty());
    assert!(!traj_on(&env.hermes()), "the last Stop turns it off");
    assert!(!env.hermes().join(RECORDING_FLAG_FILE).exists());
}

#[test]
fn a_rolled_back_join_leaves_no_recording_flag() {
    let env = Env::new("sec604-undo");
    let k = MemKeyring::default();
    let ds = DatasetStore::new(env.root.join("fl-datasets"), &k);
    let work = WorkStore::new(env.root.join("fl-work"), &k);
    let p = plan(DataChoice::Conversations { max: 5 }, ShareLevel::Light);
    let mut r = AppRecords::new(&env.fl, env.hermes(), &ds, &work, env.mount(), 7);
    assert!(apply(
        &p,
        &p.consent_hash,
        &fresh(&p),
        &mut FailRound(&mut r),
        false,
        NOW_S
    )
    .is_err());
    assert!(!traj_on(&env.hermes()));
    assert!(!env.hermes().join(RECORDING_FLAG_FILE).exists());
}
