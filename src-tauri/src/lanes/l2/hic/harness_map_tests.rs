//! L2-WP08: how each ACP harness is launched for a session's HIC level
//! (`lanes/L2_HIC_SANDBOX_DEPLOY.md` section 3.6 and the WP08 RED list).

use super::action::Harness;
use super::harness_map::*;
use super::level::HicLevel;

const RELEASE: [Harness; 5] = [
    Harness::Hermes,
    Harness::Codex,
    Harness::ClaudeAgent,
    Harness::GeminiCli,
    Harness::Goose,
];
const LEVELS: [HicLevel; 4] = [
    HicLevel::Observe,
    HicLevel::ApproveEach,
    HicLevel::Envelope,
    HicLevel::Sandboxed,
];

/// HIC-0 or HIC-1 (the derived `Ord` is not an authority order, so it is never used here).
fn at_most_hic1(l: HicLevel) -> bool {
    matches!(l, HicLevel::Observe | HicLevel::ApproveEach)
}

/// Every flag, variable and override of a policy, as one text to search.
fn text(p: &HarnessLaunchPolicy) -> String {
    let mut t = p.args.join(" ");
    for (k, v) in p.env.iter().chain(p.config_overrides.iter()) {
        t.push_str(&format!(" {k}={v}"));
    }
    t
}

#[test]
fn table_covers_every_harness_and_level() {
    for h in RELEASE {
        for l in LEVELS {
            assert!(cell(&h, l).is_some(), "{h:?} at {l:?} has no cell");
        }
    }
}

#[test]
fn no_harness_gets_full_access_outside_core_sandbox() {
    let wide = [
        "danger-full-access",
        "bypassPermissions",
        "yolo",
        "GOOSE_MODE=auto",
        "approval_policy=never",
    ];
    for h in &RELEASE {
        for l in LEVELS {
            let p = launch_policy(h, l, false).expect("launchable");
            let t = text(&p);
            for w in wide {
                assert!(!t.contains(w), "{h:?} at {l:?} outside the sandbox: {t}");
            }
            assert_ne!(
                p.level,
                HicLevel::Sandboxed,
                "{h:?} {l:?} outside the sandbox"
            );
        }
    }
    // The table itself never names danger-full-access, even for HIC-3.
    for h in RELEASE {
        for l in LEVELS {
            let c = cell(&h, l).expect("cell");
            assert!(
                !text(&c.policy).contains("danger-full-access"),
                "{h:?} {l:?}"
            );
        }
    }
}

#[test]
fn unverified_harness_is_capped_at_hic1() {
    for h in RELEASE {
        for l in LEVELS {
            let c = cell(&h, l).expect("cell");
            let p = launch_policy(&h, l, true).expect("launchable");
            if !c.verified {
                assert!(at_most_hic1(p.level), "{h:?} {l:?} -> {:?}", p.level);
            }
        }
    }
}

/// A harness with no cells (Grok Build, Muse Code, any other) would run in its own default mode,
/// which may act without asking: Core does not launch it at any level, HIC-0 included (#1150
/// review: falling back to HIC-1 widened HIC-0).
#[test]
fn a_harness_outside_the_table_is_never_launched() {
    for h in [
        Harness::GrokBuild,
        Harness::MuseCode,
        Harness::Other("x".into()),
    ] {
        for l in LEVELS {
            for in_sandbox in [false, true] {
                assert!(
                    launch_policy(&h, l, in_sandbox).is_err(),
                    "{h:?} at {l:?} (sandbox {in_sandbox}) was launched"
                );
            }
        }
    }
}

#[test]
fn hic0_never_enables_write_tools() {
    for h in RELEASE {
        let p = launch_policy(&h, HicLevel::Observe, true).expect("launchable");
        assert_eq!(p.level, HicLevel::Observe, "{h:?}: HIC-0 is never widened");
        let t = text(&p);
        for w in [
            "workspace-write",
            "acceptEdits",
            "auto_edit",
            "smart_approve",
            "GOOSE_MODE=approve",
        ] {
            assert!(!t.contains(w), "{h:?} at HIC-0: {t}");
        }
    }
    let codex = text(&launch_policy(&Harness::Codex, HicLevel::Observe, true).expect("codex"));
    assert!(codex.contains("sandbox_mode=read-only"), "{codex}");
    let claude =
        text(&launch_policy(&Harness::ClaudeAgent, HicLevel::Observe, true).expect("claude"));
    assert!(claude.contains("plan"), "{claude}");
    let goose = text(&launch_policy(&Harness::Goose, HicLevel::Observe, true).expect("goose"));
    assert!(goose.contains("GOOSE_MODE=chat"), "{goose}");
}

#[test]
fn hic3_cells_need_the_enforced_sandbox() {
    for h in RELEASE {
        let c = cell(&h, HicLevel::Sandboxed).expect("cell");
        assert!(c.needs_sandbox, "{h:?}");
        let outside = launch_policy(&h, HicLevel::Sandboxed, false).expect("launchable");
        assert!(at_most_hic1(outside.level), "{h:?} -> {:?}", outside.level);
    }
}

#[test]
fn a_quarantined_session_is_never_launched() {
    for h in RELEASE {
        assert!(
            launch_policy(&h, HicLevel::Quarantined, true).is_err(),
            "{h:?}"
        );
    }
}

#[test]
fn hermes_at_hic1_is_todays_launch() {
    let p = launch_policy(&Harness::Hermes, HicLevel::ApproveEach, false).expect("hermes");
    assert!(p.verified);
    assert_eq!(p.level, HicLevel::ApproveEach);
    assert!(p.args.is_empty() && p.env.is_empty() && p.config_overrides.is_empty());
}

/// Only today's Hermes launch is verified; every other cell waits for the WP08 spike against the
/// pinned harness versions, and so runs at HIC-1 at most.
#[test]
fn only_hermes_at_hic1_is_verified_until_the_spike() {
    assert_eq!(
        verified_cells(),
        vec![(Harness::Hermes, HicLevel::ApproveEach)]
    );
}
