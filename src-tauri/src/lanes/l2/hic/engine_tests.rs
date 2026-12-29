//! L2-WP03 engine properties H-1 to H-10 (L2 section 3.1) and the lane Gherkin.
//!
//! The property tests draw at least [`CASES`] requests and policies each from a seeded generator
//! (splitmix64; no new dependency), covering every level and store state, every class, both
//! taint and sandbox flags, every path shape (inside, equal to, outside the worktree, relative,
//! with `..`), every chain id shape and spend shape, and envelopes that cover, miss or expired.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use super::action::{
    ActionClass, ActionCost, ActionRequest, ActionScope, Harness, DEVNET_CHAIN_ID,
};
use super::engine::{
    evaluate, AllowBasis, ApprovalRoute, Decision, DecisionRecorder, DenyCode, HicEngine,
    NoLevelStore, PolicySource, SessionPolicy, Verdict,
};
use super::envelope::{Envelope, SpendCaps};
use super::level::{transition, HicLevel, LevelError, LevelRead, Transition};

const CASES: usize = 12_000;
const WT: &str = "/work/sessions/s1/wt";
const NOW: u64 = 1_000_000;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<T: Clone>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u64) as usize].clone()
    }
    fn coin(&mut self) -> bool {
        self.next() & 1 == 1
    }
}

fn harnesses() -> Vec<Harness> {
    vec![
        Harness::Hermes,
        Harness::Codex,
        Harness::ClaudeAgent,
        Harness::GeminiCli,
        Harness::Goose,
        Harness::GrokBuild,
        Harness::MuseCode,
        Harness::Other("unknown".into()),
    ]
}

fn paths() -> Vec<Option<PathBuf>> {
    vec![
        None,
        Some(PathBuf::from(WT)),
        Some(PathBuf::from(format!("{WT}/src/lib.rs"))),
        Some(PathBuf::from(format!("{WT}/a/b/c.txt"))),
        Some(PathBuf::from("/work/sessions/s1/wt-sibling/x")),
        Some(PathBuf::from("/home/member/.ssh/id_ed25519")),
        Some(PathBuf::from(format!("{WT}/../escape.txt"))),
        Some(PathBuf::from("relative/file.txt")),
        Some(PathBuf::from("/work/sessions/s1")),
    ]
}

fn gen_request(r: &mut Rng) -> ActionRequest {
    let chain_id = r.pick(&[None, None, Some(DEVNET_CHAIN_ID), Some(40_204), Some(1)]);
    let host = r.pick(&[None, Some("crates.io".to_string()), Some(" ".to_string())]);
    ActionRequest {
        session_id: r.pick(&["s1".to_string(), "s2".to_string()]),
        agent_id: "agent-a".into(),
        harness: r.pick(&harnesses()),
        class: r.pick(&ActionClass::ALL),
        scope: ActionScope {
            path: r.pick(&paths()),
            host,
            chain_id,
            tool: None,
        },
        cost: ActionCost {
            micro_usd: r.pick(&[0, 0, 5, 50, 5_000]),
            wei: r.pick(&[0, 0, 0, 1]),
            ops: r.below(4) as u32,
            wall_ms: r.pick(&[0, 10, 10_000]),
        },
        tainted: r.coin(),
        in_sandbox: r.coin(),
        command_checked: false,
        summary: "a request".into(),
    }
}

fn gen_envelope(r: &mut Rng) -> Option<Envelope> {
    if r.below(4) == 0 {
        return None;
    }
    let classes: Vec<ActionClass> = ActionClass::ALL
        .iter()
        .copied()
        .filter(|_| r.below(3) != 0)
        .collect();
    Some(Envelope {
        id: "env-1".into(),
        action_classes: classes,
        scope_roots: vec![PathBuf::from(WT)],
        max_ops: r.pick(&[0, 2, 100, 100]),
        ops_used: r.pick(&[0, 0, 1, 99]),
        max_wall_ms: r.pick(&[0, 60_000, 60_000]),
        wall_used_ms: r.pick(&[0, 0, 59_995]),
        expires_at_ms: r.pick(&[NOW - 1, NOW, NOW + 1, NOW + 60_000, NOW + 60_000]),
        model_spend_micro_usd: r.pick(&[0, 10, 10_000]),
        model_spent_micro_usd: r.pick(&[0, 8]),
        faucet: r.coin(),
        taint: crate::lanes::l2::hic::envelope::TaintRule::Strict,
    })
}

fn gen_level(r: &mut Rng) -> LevelRead {
    match r.below(7) {
        0..=4 => LevelRead::Set(r.pick(&HicLevel::ALL)),
        5 => LevelRead::NoAnswer,
        _ => LevelRead::Unreadable("bad json".into()),
    }
}

fn gen_policy(r: &mut Rng) -> SessionPolicy {
    SessionPolicy {
        level: gen_level(r),
        envelope: gen_envelope(r),
        worktree: r.pick(&[Some(PathBuf::from(WT)), Some(PathBuf::from(WT)), None]),
        caps: SpendCaps {
            model_spend_remaining_micro_usd: r.pick(&[0, 10, 1_000_000]),
            faucet_available: r.coin(),
        },
    }
}

/// `(policy, request)` pairs from a fixed seed.
fn cases(seed: u64) -> impl Iterator<Item = (SessionPolicy, ActionRequest)> {
    let mut r = Rng(seed);
    (0..CASES).map(move |_| (gen_policy(&mut r), gen_request(&mut r)))
}

fn at(level: LevelRead, policy: &SessionPolicy) -> SessionPolicy {
    SessionPolicy {
        level,
        ..policy.clone()
    }
}

fn is_allow(v: &Verdict) -> bool {
    matches!(v, Verdict::Allow { .. })
}

fn clean_path(req: &ActionRequest) -> bool {
    req.scope
        .path
        .as_deref()
        .is_none_or(super::action::is_clean_absolute)
}

fn request(class: ActionClass) -> ActionRequest {
    ActionRequest {
        session_id: "s1".into(),
        agent_id: "agent-a".into(),
        harness: Harness::Hermes,
        class,
        scope: ActionScope::default(),
        cost: ActionCost::default(),
        tainted: false,
        in_sandbox: true,
        command_checked: false,
        summary: "a request".into(),
    }
}

fn session(level: HicLevel) -> SessionPolicy {
    SessionPolicy {
        level: LevelRead::Set(level),
        envelope: None,
        worktree: Some(PathBuf::from(WT)),
        caps: SpendCaps::default(),
    }
}

struct Fixed(SessionPolicy);
impl PolicySource for Fixed {
    fn policy(&self, _: &str, _: u64) -> SessionPolicy {
        self.0.clone()
    }
    fn consume_envelope(
        &self,
        req: &ActionRequest,
        _: &str,
        caps: &SpendCaps,
        now_ms: u64,
    ) -> Result<u32, String> {
        let env = self.0.envelope.as_ref().ok_or("no envelope")?;
        env.covers(req, req.effective_class(), caps, now_ms)
            .ok_or_else(|| "not covered".to_string())
    }
}

/// Counts writes; refuses them when `fail`.
struct Recorder {
    fail: bool,
    writes: Arc<AtomicU64>,
}
impl DecisionRecorder for Recorder {
    fn record_allow(
        &self,
        _: &ActionRequest,
        _: HicLevel,
        _: &AllowBasis,
        _: u64,
    ) -> Result<String, String> {
        if self.fail {
            return Err("the outbox is full".into());
        }
        let n = self.writes.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(format!("rec-{n}"))
    }
}

fn engine(policy: SessionPolicy, fail: bool) -> (HicEngine, Arc<AtomicU64>) {
    let writes = Arc::new(AtomicU64::new(0));
    let e = HicEngine::new(
        Box::new(Fixed(policy)),
        Box::new(Recorder {
            fail,
            writes: writes.clone(),
        }),
    );
    (e, writes)
}

// ---- Gherkin: chain effects always go to the ceremony ----

#[test]
fn publishing_on_40204_asks_the_ceremony_at_every_proposing_level() {
    let mut req = request(ActionClass::Publish40204);
    req.scope.chain_id = Some(40_204);
    for level in [
        HicLevel::ApproveEach,
        HicLevel::Envelope,
        HicLevel::Sandboxed,
    ] {
        let v = evaluate(&session(level), &req, NOW);
        assert!(
            matches!(
                v,
                Verdict::Ask {
                    route: ApprovalRoute::SignatureCeremony,
                    ..
                }
            ),
            "HIC-{}: {v:?}",
            level.as_str()
        );
    }
    // Owner D-5: HIC-0 stays read only, so it proposes nothing, not even to the ceremony.
    let v = evaluate(&session(HicLevel::Observe), &req, NOW);
    assert!(
        matches!(
            v,
            Verdict::Deny {
                code: DenyCode::ObserveOnly,
                ..
            }
        ),
        "{v:?}"
    );
}

// ---- Gherkin: observe mode proposes nothing ----

#[test]
fn observe_mode_denies_a_file_write() {
    let mut req = request(ActionClass::FsWrite);
    req.scope.path = Some(PathBuf::from(format!("{WT}/notes.md")));
    let v = evaluate(&session(HicLevel::Observe), &req, NOW);
    assert!(
        matches!(
            v,
            Verdict::Deny {
                code: DenyCode::ObserveOnly,
                ..
            }
        ),
        "{v:?}"
    );
}

// ---- ADR acceptance: HIC-3 work stays in the worktree until reviewed ----

#[test]
fn hic3_edits_and_tests_in_the_worktree_run_and_a_push_asks() {
    let mut edit = request(ActionClass::FsWrite);
    edit.scope.path = Some(PathBuf::from(format!("{WT}/src/lib.rs")));
    edit.tainted = true; // owner L2-Q2: no card after untrusted reads inside the sandbox
    let mut test = request(ActionClass::ShellExec);
    test.scope.path = Some(PathBuf::from(WT));
    let mut push = request(ActionClass::GitPush);
    push.scope.path = Some(PathBuf::from(WT));
    let s = session(HicLevel::Sandboxed);
    for r in [&edit, &test] {
        assert_eq!(
            evaluate(&s, r, NOW),
            Verdict::Allow {
                level: HicLevel::Sandboxed,
                basis: AllowBasis::Sandbox
            },
            "{:?}",
            r.class
        );
    }
    assert!(matches!(
        evaluate(&s, &push, NOW),
        Verdict::Ask {
            route: ApprovalRoute::ControlDecision,
            ..
        }
    ));
}

// ---- H-1 ----

#[test]
fn h1_chain_effects_never_allow_at_any_level() {
    let mut seen = 0;
    for (policy, req) in cases(0x4831) {
        let class = req.effective_class();
        let chain = class.is_chain_effect()
            || req.class.is_chain_effect()
            || (req.scope.chain_id.is_some_and(|id| id != DEVNET_CHAIN_ID)
                && !req.class.is_read_only());
        if !chain {
            continue;
        }
        seen += 1;
        let v = evaluate(&policy, &req, NOW);
        assert!(
            !is_allow(&v),
            "a chain effect was allowed: {req:?} {policy:?}"
        );
        let level = super::engine::level_in_force(&policy, &req);
        if clean_path(&req)
            && matches!(
                level,
                HicLevel::ApproveEach | HicLevel::Envelope | HicLevel::Sandboxed
            )
        {
            assert!(
                matches!(
                    v,
                    Verdict::Ask {
                        route: ApprovalRoute::SignatureCeremony,
                        ..
                    }
                ),
                "a chain effect skipped the ceremony: {v:?} {req:?}"
            );
        }
    }
    assert!(seen > 1_000, "only {seen} chain cases");
    // A devnet class that names 40204, or names no chain, is a chain effect.
    for chain_id in [Some(40_204), None] {
        let mut req = request(ActionClass::DevnetTx);
        req.scope.chain_id = chain_id;
        assert!(matches!(
            evaluate(&session(HicLevel::Sandboxed), &req, NOW),
            Verdict::Ask {
                route: ApprovalRoute::SignatureCeremony,
                ..
            }
        ));
    }
}

// ---- H-2 ----

#[test]
fn h2_lowering_control_always_asks() {
    use HicLevel::*;
    for from in HicLevel::ALL {
        for to in HicLevel::ALL {
            let t = transition(from, to);
            let expect = if to == Quarantined {
                Transition::Refused
            } else if from == to {
                Transition::Unchanged
            } else if matches!(
                (from, to),
                (Envelope | Sandboxed, ApproveEach | Observe) | (ApproveEach, Observe)
            ) {
                Transition::Instant
            } else {
                Transition::NeedsConfirmation
            };
            assert_eq!(t, expect, "{from:?} -> {to:?}");
        }
    }
    // Not ordered: either way between HIC-2 and HIC-3, and HIC-0 to HIC-1, asks.
    assert_eq!(
        transition(Envelope, Sandboxed),
        Transition::NeedsConfirmation
    );
    assert_eq!(
        transition(Sandboxed, Envelope),
        Transition::NeedsConfirmation
    );
    assert_eq!(
        transition(Observe, ApproveEach),
        Transition::NeedsConfirmation
    );
    assert_eq!(
        transition(Quarantined, ApproveEach),
        Transition::NeedsConfirmation
    );
    // An agent's grant or level change is a control decision at every proposing level.
    for (policy, mut req) in cases(0x4832) {
        req.class = if req.tainted {
            ActionClass::GrantChange
        } else {
            ActionClass::HicLevelChange
        };
        req.scope.chain_id = None;
        let v = evaluate(&policy, &req, NOW);
        assert!(!is_allow(&v), "{req:?}");
        let level = super::engine::level_in_force(&policy, &req);
        if clean_path(&req) && !matches!(level, Observe | Quarantined) {
            assert!(
                matches!(
                    v,
                    Verdict::Ask {
                        route: ApprovalRoute::ControlDecision,
                        ..
                    }
                ),
                "{v:?}"
            );
        }
    }
}

// ---- H-3 ----

#[test]
fn h3_quarantined_is_not_settable() {
    assert_eq!(HicLevel::parse_setter("X"), Err(LevelError::NotSettable));
    for s in ["", "x", "4", "2 ", "post-hoc", "budgeted"] {
        assert_eq!(HicLevel::parse_setter(s), Err(LevelError::Unknown), "{s:?}");
    }
    for level in HicLevel::ALL {
        assert_eq!(level.is_settable(), level != HicLevel::Quarantined);
        if level.is_settable() {
            assert_eq!(HicLevel::parse_setter(level.as_str()), Ok(level));
        }
        assert_eq!(
            serde_json::to_string(&level).unwrap(),
            format!("\"{}\"", level.as_str())
        );
    }
    // Reaching X denies everything, reads included: the session is stopped.
    for (policy, req) in cases(0x4833) {
        let q = at(LevelRead::Set(HicLevel::Quarantined), &policy);
        let v = evaluate(&q, &req, NOW);
        assert!(
            matches!(
                v,
                Verdict::Deny {
                    code: DenyCode::Quarantined,
                    ..
                }
            ),
            "{v:?} {req:?}"
        );
    }
}

// ---- H-4 ----

#[test]
fn h4_observe_denies_effects() {
    for (policy, req) in cases(0x4834) {
        let p = at(LevelRead::Set(HicLevel::Observe), &policy);
        let v = evaluate(&p, &req, NOW);
        if !clean_path(&req) {
            assert!(matches!(
                v,
                Verdict::Deny {
                    code: DenyCode::OutsideScope,
                    ..
                }
            ));
        } else if req.effective_class().is_read_only()
            && req.cost.micro_usd == 0
            && req.cost.wei == 0
        {
            assert_eq!(
                v,
                Verdict::Allow {
                    level: HicLevel::Observe,
                    basis: AllowBasis::ReadOnly
                }
            );
        } else {
            assert!(
                matches!(
                    v,
                    Verdict::Deny {
                        code: DenyCode::ObserveOnly,
                        ..
                    }
                ),
                "{v:?} {req:?}"
            );
        }
    }
}

// ---- H-5 ----

#[test]
fn h5_hic3_requires_sandbox_and_worktree() {
    let mut sandbox_allows = 0;
    for (drawn, req) in cases(0x4835) {
        for policy in [
            drawn.clone(),
            at(LevelRead::Set(HicLevel::Sandboxed), &drawn),
        ] {
            let v = evaluate(&policy, &req, NOW);
            if let Verdict::Allow {
                basis: AllowBasis::Sandbox,
                level,
            } = &v
            {
                sandbox_allows += 1;
                assert_eq!(*level, HicLevel::Sandboxed);
                assert_eq!(policy.level, LevelRead::Set(HicLevel::Sandboxed));
                assert!(req.in_sandbox && req.harness.in_release_set());
                let wt = policy.worktree.as_deref().expect("a worktree");
                let class = req.effective_class();
                assert!(class.sandbox_contained(), "{class:?}");
                assert_eq!(req.cost.micro_usd, 0);
                assert_eq!(req.cost.wei, 0);
                if class.needs_path() {
                    let p = req.scope.path.as_deref().expect("a path");
                    assert!(p.starts_with(wt) && !p.components().any(|c| c.as_os_str() == ".."));
                    if class.path_is_target() {
                        assert_ne!(p, wt);
                    }
                } else {
                    assert_eq!(req.scope.chain_id, Some(DEVNET_CHAIN_ID));
                }
            }
            // Without the sandbox or without a worktree, HIC-3 is HIC-1 for this request.
            if policy.level == LevelRead::Set(HicLevel::Sandboxed)
                && (!req.in_sandbox || policy.worktree.is_none())
            {
                let hic1 = evaluate(
                    &at(LevelRead::Set(HicLevel::ApproveEach), &policy),
                    &req,
                    NOW,
                );
                assert_eq!(v, hic1, "{req:?}");
            }
        }
    }
    assert!(
        sandbox_allows > 40,
        "only {sandbox_allows} sandbox allows drawn"
    );
}

// ---- H-6 ----

#[test]
fn h6_promotion_asks_at_hic3() {
    for (policy, req) in cases(0x4836) {
        let p = at(LevelRead::Set(HicLevel::Sandboxed), &policy);
        let class = req.effective_class();
        let leaves_worktree = req.scope.path.as_deref().is_none_or(|path| {
            policy
                .worktree
                .as_deref()
                .is_none_or(|wt| !super::action::is_inside(wt, path, class.path_is_target()))
        });
        let promotion = class == ActionClass::GitPush
            || (class == ActionClass::PackageInstall && (!req.in_sandbox || leaves_worktree))
            || (matches!(class, ActionClass::FsWrite | ActionClass::FsDelete) && leaves_worktree)
            || (class.sandbox_contained() && !req.in_sandbox);
        if promotion {
            let v = evaluate(&p, &req, NOW);
            assert!(!is_allow(&v), "a promotion ran at HIC-3: {req:?}");
        }
    }
}

// ---- H-7 ----

#[test]
fn h7_spend_never_exceeds_existing_caps() {
    let mut allows = 0;
    for (policy, req) in cases(0x4837) {
        let p = at(LevelRead::Set(HicLevel::Envelope), &policy);
        for pol in [&policy, &p] {
            let v = evaluate(pol, &req, NOW);
            if !is_allow(&v) {
                continue;
            }
            allows += 1;
            assert_eq!(req.cost.wei, 0, "an allow moved value: {req:?}");
            assert!(req.cost.micro_usd <= pol.caps.model_spend_remaining_micro_usd);
            if let Verdict::Allow {
                basis: AllowBasis::Envelope { .. },
                ..
            } = &v
            {
                let env = pol.envelope.as_ref().expect("an envelope");
                assert!(
                    env.model_spent_micro_usd + req.cost.micro_usd <= env.model_spend_micro_usd
                );
                assert!(NOW < env.expires_at_ms);
                if req.effective_class() == ActionClass::FaucetRequest {
                    assert!(env.faucet && pol.caps.faucet_available);
                }
            }
            if req.effective_class() == ActionClass::FaucetRequest {
                assert!(pol.caps.faucet_available, "{req:?}");
            }
        }
    }
    assert!(allows > 500, "only {allows} allows drawn");
}

// ---- H-8 ----

#[test]
fn h8_allow_only_after_record_written() {
    let mut r = Rng(0x4838);
    let mut allows = 0u64;
    for _ in 0..CASES {
        let policy = gen_policy(&mut r);
        let req = gen_request(&mut r);
        let verdict = evaluate(&policy, &req, NOW);
        let (ok, writes) = engine(policy.clone(), false);
        let (bad, bad_writes) = engine(policy, true);
        match (verdict, ok.decide(&req, NOW), bad.decide(&req, NOW)) {
            (Verdict::Allow { level, basis }, good, refused) => {
                allows += 1;
                assert_eq!(writes.load(Ordering::SeqCst), 1);
                assert_eq!(
                    good,
                    Decision::Allow {
                        record_id: "rec-1".into(),
                        level,
                        basis
                    }
                );
                assert!(matches!(
                    refused,
                    Decision::Deny {
                        code: DenyCode::RecordFailed,
                        ..
                    }
                ));
            }
            (_, good, refused) => {
                assert_eq!(
                    writes.load(Ordering::SeqCst),
                    0,
                    "only an allow is recorded"
                );
                assert!(!matches!(good, Decision::Allow { .. }));
                assert_eq!(good, refused, "a refusing recorder changes only allows");
            }
        }
        assert_eq!(bad_writes.load(Ordering::SeqCst), 0);
    }
    assert!(allows > 300, "only {allows} allows drawn");
}

/// The real outbox (hic_records): since the #1006 seam it takes the engine's kinds, so an `Allow`
/// is recorded before it is returned (H-8), and each kind validates.
#[test]
fn h8_the_outbox_records_each_allow_before_it_is_returned() {
    let dir = std::env::temp_dir().join(format!("core-hic-engine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let outbox = crate::hic_records::HicOutbox::new(dir.join("hic-outbox"));
    let e = HicEngine::new(
        Box::new(Fixed(session(HicLevel::Sandboxed))),
        Box::new(outbox),
    );
    let read = request(ActionClass::FsRead);
    let d = e.decide(&read, NOW);
    assert!(matches!(d, Decision::Allow { .. }), "{d:?}");
    for ev in [
        super::record::decision_event(&read, HicLevel::Sandboxed, &AllowBasis::Sandbox),
        super::record::decision_event(&read, HicLevel::Sandboxed, &AllowBasis::ReadOnly),
        super::record::level_changed_event(
            "s1",
            HicLevel::ApproveEach,
            HicLevel::Sandboxed,
            "member",
        ),
        super::record::quarantine_event("s1", "agent ran outside its sandbox"),
    ] {
        crate::hic_records::validate(&ev).unwrap_or_else(|err| panic!("{}: {err}", ev.kind));
    }
    let recorded = crate::hic_records::HicOutbox::new(dir.join("hic-outbox"))
        .records()
        .expect("the chain verifies");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].event.kind, "hic.decision");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- H-9, H-10 ----

#[test]
fn h9_corrupt_store_is_hic1() {
    for (policy, req) in cases(0x4839) {
        let corrupt = at(
            LevelRead::Unreadable("unexpected end of file".into()),
            &policy,
        );
        let hic1 = at(LevelRead::Set(HicLevel::ApproveEach), &policy);
        assert_eq!(evaluate(&corrupt, &req, NOW), evaluate(&hic1, &req, NOW));
    }
}

#[test]
fn h10_no_answer_is_hic1() {
    for (policy, req) in cases(0x483A) {
        let none = at(LevelRead::NoAnswer, &policy);
        let hic1 = at(LevelRead::Set(HicLevel::ApproveEach), &policy);
        assert_eq!(evaluate(&none, &req, NOW), evaluate(&hic1, &req, NOW));
    }
    // Until the level store exists every session has no answer: every effect asks.
    let e = HicEngine::new(
        Box::new(NoLevelStore),
        Box::new(Recorder {
            fail: false,
            writes: Arc::new(AtomicU64::new(0)),
        }),
    );
    for class in ActionClass::ALL {
        let d = e.decide(&request(class), NOW);
        if class.is_read_only() {
            assert!(matches!(
                d,
                Decision::Allow {
                    level: HicLevel::ApproveEach,
                    ..
                }
            ));
        } else {
            assert!(matches!(d, Decision::Ask { .. }), "{class:?}: {d:?}");
        }
    }
}

// ---- determinism ----

#[test]
fn decide_is_deterministic_for_equal_inputs() {
    for (policy, req) in cases(0x483B) {
        assert_eq!(
            evaluate(&policy, &req, NOW),
            evaluate(&policy.clone(), &req.clone(), NOW)
        );
        let (a, _) = engine(policy.clone(), false);
        let (b, _) = engine(policy, false);
        assert_eq!(a.decide(&req, NOW), b.decide(&req, NOW));
    }
    let req = request(ActionClass::FsWrite);
    let id = super::engine::approval_id(&req, NOW);
    assert_eq!(id, super::engine::approval_id(&req.clone(), NOW));
    assert_ne!(id, super::engine::approval_id(&req, NOW + 1));
    let mut other = req.clone();
    other.summary = "a different request".into();
    assert_ne!(id, super::engine::approval_id(&other, NOW));
    let mut codex = req.clone();
    codex.harness = Harness::Codex;
    assert_ne!(
        id,
        super::engine::approval_id(&codex, NOW),
        "the harness is part of the id"
    );
}

// ---- sharp edges ----

#[test]
fn a_harness_outside_the_release_set_runs_at_hic1_at_most() {
    let mut edit = request(ActionClass::FsWrite);
    edit.scope.path = Some(PathBuf::from(format!("{WT}/x.rs")));
    for h in [
        Harness::GrokBuild,
        Harness::MuseCode,
        Harness::Other("x".into()),
    ] {
        edit.harness = h.clone();
        for level in [HicLevel::Envelope, HicLevel::Sandboxed] {
            let v = evaluate(&session(level), &edit, NOW);
            assert!(matches!(v, Verdict::Ask { .. }), "{h:?} {level:?} {v:?}");
        }
    }
}

#[test]
fn hic2_needs_an_untainted_request_inside_the_envelope() {
    let mut s = session(HicLevel::Envelope);
    s.envelope = Some(Envelope {
        id: "env-1".into(),
        action_classes: vec![ActionClass::FsWrite],
        scope_roots: vec![PathBuf::from(WT)],
        max_ops: 10,
        ops_used: 0,
        max_wall_ms: 60_000,
        wall_used_ms: 0,
        expires_at_ms: NOW + 1,
        model_spend_micro_usd: 0,
        model_spent_micro_usd: 0,
        faucet: false,
        taint: crate::lanes::l2::hic::envelope::TaintRule::Strict,
    });
    let mut w = request(ActionClass::FsWrite);
    w.scope.path = Some(PathBuf::from(format!("{WT}/a.txt")));
    assert_eq!(
        evaluate(&s, &w, NOW),
        Verdict::Allow {
            level: HicLevel::Envelope,
            basis: AllowBasis::Envelope {
                id: "env-1".into(),
                remaining: 9
            }
        }
    );
    let mut tainted = w.clone();
    tainted.tainted = true;
    assert!(matches!(evaluate(&s, &tainted, NOW), Verdict::Ask { .. }));
    let mut outside = w.clone();
    outside.scope.path = Some(PathBuf::from("/home/member/a.txt"));
    assert!(matches!(evaluate(&s, &outside, NOW), Verdict::Ask { .. }));
    assert!(
        matches!(evaluate(&s, &w, NOW + 1), Verdict::Ask { .. }),
        "expired"
    );
    let mut dotdot = w.clone();
    dotdot.scope.path = Some(Path::new(WT).join("../a.txt"));
    assert!(matches!(
        evaluate(&s, &dotdot, NOW),
        Verdict::Deny {
            code: DenyCode::OutsideScope,
            ..
        }
    ));
}

// ---- the envelope's bounds and the class tables (mutation-testing pass) ----

#[test]
fn an_envelope_allow_respects_every_bound() {
    let mut allows = 0;
    for (drawn, req) in cases(0x483C) {
        let mut wide = at(LevelRead::Set(HicLevel::Envelope), &drawn);
        if let Some(env) = wide.envelope.as_mut() {
            env.action_classes = ActionClass::ALL.to_vec();
            env.max_ops = env.max_ops.max(100);
            env.max_wall_ms = 60_000;
            env.expires_at_ms = NOW + 60_000;
            env.model_spend_micro_usd = 10_000;
            env.faucet = true;
        }
        for policy in [at(LevelRead::Set(HicLevel::Envelope), &drawn), wide] {
            let Verdict::Allow {
                basis: AllowBasis::Envelope { id, remaining },
                ..
            } = evaluate(&policy, &req, NOW)
            else {
                continue;
            };
            allows += 1;
            let env = policy.envelope.as_ref().expect("an envelope");
            let class = req.effective_class();
            assert_eq!(id, env.id);
            assert!(!req.tainted && req.harness.in_release_set());
            assert!(class.envelope_eligible() && env.action_classes.contains(&class));
            assert!(NOW < env.expires_at_ms);
            let ops = env.ops_used + req.cost.ops.max(1);
            assert!(ops <= env.max_ops);
            assert_eq!(remaining, env.max_ops - ops);
            assert!(env.wall_used_ms + req.cost.wall_ms <= env.max_wall_ms);
            assert_eq!(req.cost.wei, 0);
            if class.needs_path() {
                let p = req.scope.path.as_deref().expect("a path");
                assert!(env.scope_roots.iter().any(|r| super::action::is_inside(
                    r,
                    p,
                    class.path_is_target()
                )));
            }
            if class == ActionClass::NetEgress {
                assert!(req
                    .scope
                    .host
                    .as_deref()
                    .is_some_and(|h| !h.trim().is_empty()));
            }
            if class == ActionClass::FaucetRequest {
                assert!(env.faucet && policy.caps.faucet_available);
            }
        }
    }
    assert!(allows > 100, "only {allows} envelope allows drawn");
}

#[test]
fn envelope_bounds_are_inclusive_at_the_limit_and_refuse_one_past_it() {
    let env = Envelope {
        id: "env-b".into(),
        action_classes: vec![ActionClass::ShellExec, ActionClass::ModelSpend],
        scope_roots: vec![PathBuf::from(WT)],
        max_ops: 3,
        ops_used: 1,
        max_wall_ms: 100,
        wall_used_ms: 40,
        expires_at_ms: NOW + 1,
        model_spend_micro_usd: 50,
        model_spent_micro_usd: 20,
        faucet: false,
        taint: crate::lanes::l2::hic::envelope::TaintRule::Strict,
    };
    let caps = SpendCaps {
        model_spend_remaining_micro_usd: 30,
        faucet_available: false,
    };
    let mut shell = request(ActionClass::ShellExec);
    shell.scope.path = Some(PathBuf::from(WT));
    shell.cost.ops = 2;
    shell.cost.wall_ms = 60;
    assert_eq!(
        env.covers(&shell, ActionClass::ShellExec, &caps, NOW),
        Some(0)
    );
    let mut over = shell.clone();
    over.cost.ops = 3;
    assert_eq!(env.covers(&over, ActionClass::ShellExec, &caps, NOW), None);
    over = shell.clone();
    over.cost.wall_ms = 61;
    assert_eq!(env.covers(&over, ActionClass::ShellExec, &caps, NOW), None);
    let mut spend = request(ActionClass::ModelSpend);
    spend.cost.micro_usd = 30;
    assert_eq!(
        env.covers(&spend, ActionClass::ModelSpend, &caps, NOW),
        Some(1)
    );
    spend.cost.micro_usd = 31;
    assert_eq!(
        env.covers(&spend, ActionClass::ModelSpend, &caps, NOW),
        None
    );
    let tight = SpendCaps {
        model_spend_remaining_micro_usd: 29,
        faucet_available: false,
    };
    spend.cost.micro_usd = 30;
    assert_eq!(
        env.covers(&spend, ActionClass::ModelSpend, &tight, NOW),
        None
    );
    assert_eq!(
        env.covers(&shell, ActionClass::ShellExec, &caps, NOW + 1),
        None,
        "expired"
    );
    assert_eq!(
        env.covers(&shell, ActionClass::FsWrite, &caps, NOW),
        None,
        "class not listed"
    );
}

#[test]
fn class_tables_match_the_lane_contract() {
    use ActionClass::*;
    let set = |f: fn(ActionClass) -> bool| -> Vec<ActionClass> {
        ActionClass::ALL.iter().copied().filter(|c| f(*c)).collect()
    };
    assert_eq!(
        set(ActionClass::is_read_only),
        vec![FsRead, McpRead, ChainRead]
    );
    assert_eq!(
        set(ActionClass::is_chain_effect),
        vec![ChainTxPropose, Publish40204, KeyOp]
    );
    assert_eq!(
        set(ActionClass::is_member_control),
        vec![GrantChange, HicLevelChange]
    );
    assert_eq!(
        set(ActionClass::envelope_eligible),
        vec![
            FsWrite,
            FsDelete,
            ShellExec,
            GitLocal,
            GitPush,
            PackageInstall,
            NetEgress,
            McpWrite,
            ModelSpend,
            DevnetDeploy,
            DevnetTx,
            FaucetRequest
        ]
    );
    assert_eq!(
        set(ActionClass::sandbox_contained),
        vec![
            FsWrite,
            FsDelete,
            ShellExec,
            GitLocal,
            PackageInstall,
            DevnetDeploy,
            DevnetTx
        ]
    );
    assert_eq!(set(ActionClass::path_is_target), vec![FsWrite, FsDelete]);
    assert_eq!(
        set(ActionClass::needs_path),
        vec![
            FsWrite,
            FsDelete,
            ShellExec,
            GitLocal,
            GitPush,
            PackageInstall
        ]
    );
}

// ---- 0.6.3 (AUTONOMY-IMPL AI-4, owner D2): what a tainted session still runs ----

fn taint_session(rule: super::envelope::TaintRule) -> SessionPolicy {
    let mut s = session(HicLevel::Envelope);
    s.envelope = Some(Envelope {
        id: "env-t".into(),
        action_classes: ActionClass::ALL.to_vec(),
        scope_roots: vec![PathBuf::from(WT)],
        max_ops: 100,
        ops_used: 0,
        max_wall_ms: 60_000,
        wall_used_ms: 0,
        expires_at_ms: NOW + 60_000,
        model_spend_micro_usd: 0,
        model_spent_micro_usd: 0,
        faucet: false,
        taint: rule,
    });
    s
}

fn tainted_at(class: ActionClass, in_sandbox: bool) -> ActionRequest {
    let mut r = request(class);
    r.tainted = true;
    r.in_sandbox = in_sandbox;
    r.scope.path = Some(PathBuf::from(format!("{WT}/a.txt")));
    r
}

#[test]
fn a_strict_envelope_runs_nothing_once_tainted() {
    let s = taint_session(super::envelope::TaintRule::Strict);
    // Reads run at every level but HIC-0 and X, tainted or not (they change nothing).
    for class in ActionClass::ALL.into_iter().filter(|c| !c.is_read_only()) {
        for sb in [true, false] {
            assert!(
                !matches!(
                    evaluate(&s, &tainted_at(class, sb), NOW),
                    Verdict::Allow { .. }
                ),
                "{class:?}"
            );
        }
    }
}

#[test]
fn local_undoable_keeps_only_undoable_local_effects_running_after_taint() {
    use super::envelope::TaintRule;
    let runs = |rule: TaintRule, class: ActionClass, sb: bool| {
        matches!(
            evaluate(&taint_session(rule), &tainted_at(class, sb), NOW),
            Verdict::Allow { .. }
        )
    };
    let strict_local = TaintRule::LocalUndoable {
        shell_unsandboxed: false,
    };
    let goose = TaintRule::LocalUndoable {
        shell_unsandboxed: true,
    };
    for class in [
        ActionClass::FsWrite,
        ActionClass::FsDelete,
        ActionClass::GitLocal,
    ] {
        assert!(runs(strict_local, class, false), "{class:?}");
    }
    assert!(
        runs(strict_local, ActionClass::ShellExec, true),
        "a sandboxed command"
    );
    assert!(
        !runs(strict_local, ActionClass::ShellExec, false),
        "an unsandboxed command asks"
    );
    assert!(
        runs(goose, ActionClass::ShellExec, false),
        "goose's folder shell (D14)"
    );
    for class in ActionClass::ALL {
        let local = matches!(
            class,
            ActionClass::FsWrite
                | ActionClass::FsDelete
                | ActionClass::GitLocal
                | ActionClass::ShellExec
        );
        if !local && !class.is_read_only() {
            for rule in [strict_local, goose] {
                assert!(
                    !runs(rule, class, true),
                    "{class:?} leaves the computer: asks"
                );
            }
        }
    }
    // The envelope still bounds it: outside its folder a tainted write asks.
    let mut out = tainted_at(ActionClass::FsWrite, false);
    out.scope.path = Some(PathBuf::from("/home/member/a.txt"));
    assert!(matches!(
        evaluate(&taint_session(goose), &out, NOW),
        Verdict::Ask { .. }
    ));
}

#[test]
fn waived_runs_what_the_envelope_covers_and_never_more() {
    use super::envelope::TaintRule;
    let s = taint_session(TaintRule::Waived);
    let w = tainted_at(ActionClass::FsWrite, false);
    assert!(matches!(evaluate(&s, &w, NOW), Verdict::Allow { .. }));
    // Never a class the engine keeps from every envelope, whatever the rule.
    for class in ActionClass::ALL {
        let v = evaluate(&s, &tainted_at(class, true), NOW);
        let untainted = evaluate(&s, &request_at(class), NOW);
        if !matches!(untainted, Verdict::Allow { .. }) {
            assert!(!matches!(v, Verdict::Allow { .. }), "{class:?}");
        }
    }
    assert!(
        matches!(evaluate(&s, &w, NOW + 60_000), Verdict::Ask { .. }),
        "expired"
    );
}

fn request_at(class: ActionClass) -> ActionRequest {
    let mut r = tainted_at(class, true);
    r.tainted = false;
    r
}

#[test]
fn every_rule_agrees_with_strict_on_an_untainted_request() {
    use super::envelope::TaintRule;
    for class in ActionClass::ALL {
        let strict = evaluate(&taint_session(TaintRule::Strict), &request_at(class), NOW);
        for rule in [
            TaintRule::LocalUndoable {
                shell_unsandboxed: true,
            },
            TaintRule::SafeCommands,
            TaintRule::Waived,
        ] {
            assert_eq!(
                evaluate(&taint_session(rule), &request_at(class), NOW),
                strict,
                "{class:?}"
            );
        }
    }
}

/// 0.6.4 (owner A1, C1): after untrusted content the safe-commands rule is exactly the
/// local-undoable rule with commands only in Core's sandbox.
#[test]
fn the_safe_commands_rule_is_local_undoable_once_tainted() {
    use super::envelope::TaintRule;
    let local = TaintRule::LocalUndoable {
        shell_unsandboxed: false,
    };
    for class in ActionClass::ALL {
        for sb in [true, false] {
            assert_eq!(
                TaintRule::SafeCommands.runs_tainted(class, sb),
                local.runs_tainted(class, sb),
                "{class:?} sandbox {sb}"
            );
            assert_eq!(
                evaluate(
                    &taint_session(TaintRule::SafeCommands),
                    &tainted_at(class, sb),
                    NOW
                ),
                evaluate(&taint_session(local), &tainted_at(class, sb), NOW),
                "{class:?} sandbox {sb}"
            );
        }
    }
}
