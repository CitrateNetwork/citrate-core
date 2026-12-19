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
            "GOOSE_MODE=auto",
        ] {
            assert!(!t.contains(w), "{h:?} at HIC-0: {t}");
        }
    }
    let codex = text(&launch_policy(&Harness::Codex, HicLevel::Observe, true).expect("codex"));
    assert!(codex.contains("sandbox_mode=read-only"), "{codex}");
    let claude =
        text(&launch_policy(&Harness::ClaudeAgent, HicLevel::Observe, true).expect("claude"));
    assert!(claude.contains("plan"), "{claude}");
    // 0.6.3 (AI-1): goose 1.63.0 loads `chat` as `approve`, so HIC-0 says `approve` plainly and
    // its permission file never allows a tool that writes, edits or runs a command.
    let gp = launch_policy(&Harness::Goose, HicLevel::Observe, true).expect("goose");
    let goose = text(&gp);
    assert!(goose.contains("GOOSE_MODE=approve"), "{goose}");
    assert!(!goose.contains("GOOSE_MODE=chat"), "{goose}");
    let perms = gp
        .goose_permissions
        .expect("HIC-0 goose writes its permission file");
    assert!(perms.always_allow.is_empty(), "{perms:?}");
    for t in GOOSE_EFFECT_TOOLS {
        assert!(
            perms.never_allow.iter().any(|x| x == t),
            "{t} at HIC-0: {perms:?}"
        );
    }
}

// 0.6.3 (AUTONOMY-IMPL AI-1, owner D4): goose runs `approve` at every level, so goose asks and
// Core's engine decides. `chat` is a retired alias, `smart_approve` lets an LLM classifier decide
// and `auto` allows everything; no cell names any of them.
#[test]
fn every_goose_cell_is_approve_and_never_a_goose_decided_mode() {
    for l in LEVELS {
        let c = cell(&Harness::Goose, l).expect("cell");
        let modes: Vec<&str> = c
            .policy
            .env
            .iter()
            .filter(|(k, _)| k == "GOOSE_MODE")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(modes, ["approve"], "{l:?}");
        for in_sandbox in [false, true] {
            let p = launch_policy(&Harness::Goose, l, in_sandbox).expect("launchable");
            let t = text(&p);
            for w in [
                "GOOSE_MODE=chat",
                "GOOSE_MODE=smart_approve",
                "GOOSE_MODE=auto",
            ] {
                assert!(!t.contains(w), "{l:?} sandbox {in_sandbox}: {t}");
            }
        }
    }
}

// 0.6.3 (AI-1): goose's own permission file never pre-allows a tool that changes anything, at any
// level; above HIC-0 those tools ask, so each one reaches Core as session/request_permission.
#[test]
fn goose_permission_file_never_pre_allows_an_effect() {
    for l in LEVELS {
        let p = cell(&Harness::Goose, l)
            .expect("cell")
            .policy
            .goose_permissions
            .expect("every goose cell writes its permission file");
        assert!(p.always_allow.is_empty(), "{l:?}: {p:?}");
        let listed = if l == HicLevel::Observe {
            &p.never_allow
        } else {
            &p.ask_before
        };
        for t in GOOSE_EFFECT_TOOLS {
            assert!(listed.iter().any(|x| x == t), "{l:?}: {t} in {p:?}");
        }
        let y = p.to_yaml().expect("yaml");
        assert!(y.contains("\nuser:\n  always_allow: []\n"), "{l:?}: {y}");
    }
    for h in [
        Harness::Hermes,
        Harness::Codex,
        Harness::ClaudeAgent,
        Harness::GeminiCli,
    ] {
        for l in LEVELS {
            let c = cell(&h, l).expect("cell");
            assert!(c.policy.goose_permissions.is_none(), "{h:?} {l:?}");
        }
    }
}

#[test]
fn goose_permission_yaml_refuses_a_name_it_would_have_to_quote() {
    for bad in ["", "developer__shell: x", "a\nb", "Developer__Write", "x]"] {
        let p = GoosePermissions {
            always_allow: vec![bad.to_string()],
            ..GoosePermissions::default()
        };
        assert!(p.to_yaml().is_err(), "{bad:?}");
    }
}

// 0.6.3 (AI-1): every Codex cell sends its escalations to the member (`approvals_reviewer =
// "user"`, not Codex's AI reviewer) and starts codex-acp in the cell's own mode
// (`INITIAL_AGENT_MODE`), so no session runs in codex-acp's `agent` mode before set_mode lands.
#[test]
fn every_codex_cell_asks_the_member_and_starts_in_cores_mode() {
    for l in LEVELS {
        let p = cell(&Harness::Codex, l).expect("cell").policy;
        assert!(
            p.config_overrides
                .iter()
                .any(|(k, v)| k == "approvals_reviewer" && v == "user"),
            "{l:?}: {:?}",
            p.config_overrides
        );
        let mode = p.acp_mode.clone().expect("a Codex cell names its mode");
        assert_eq!(
            p.env,
            vec![(CODEX_INITIAL_MODE_ENV.to_string(), mode)],
            "{l:?}"
        );
        assert!(!text(&p).contains("auto_review"), "{l:?}");
    }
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

/// Today's Hermes launch is verified, and (0.6.4, owner B1, after one acceptance run of the pinned
/// Codex through Core's ACP host, evidence sha256 85aac656...) Codex at HIC-2; every other cell
/// waits for the WP08 spike against the pinned harness versions, and so runs at HIC-1 at most.
/// Renamed from `only_hermes_at_hic1_is_verified_until_the_spike` (ADR-2026-12-19).
#[test]
fn hermes_at_hic1_and_codex_at_hic2_are_the_verified_cells() {
    assert_eq!(
        verified_cells(),
        vec![
            (Harness::Hermes, HicLevel::ApproveEach),
            (Harness::Codex, HicLevel::Envelope)
        ]
    );
}

// ACP-061 (live check 2026-12-12, evidence sha256 f8c794bf...): Codex 0.177.3 refuses
// approval_policy "untrusted", and codex-acp's own default mode ("agent") overrides the config, so
// every Codex cell is on-request with Core's ACP session mode for its level.
#[test]
fn codex_cells_are_on_request_with_the_levels_sandbox_and_session_mode() {
    use HicLevel::*;
    for (l, mode) in [
        (Observe, "read-only"),
        (ApproveEach, "read-only"),
        (Envelope, "workspace-write"),
        (Sandboxed, "workspace-write"),
    ] {
        let p = cell(&Harness::Codex, l).expect("cell").policy;
        let t = text(&p);
        assert!(t.contains("approval_policy=on-request"), "{l:?}: {t}");
        assert!(
            !t.contains("untrusted") && !t.contains("approval_policy=never"),
            "{l:?}: {t}"
        );
        assert!(t.contains(&format!("sandbox_mode={mode}")), "{l:?}: {t}");
        assert_eq!(p.acp_mode.as_deref(), Some(mode), "{l:?}");
    }
    // Outside Core's sandbox: HIC-2 is verified (0.6.4, owner B1), so Codex starts in
    // workspace-write in its session folder; every other level launches at HIC-1 at most.
    for l in LEVELS {
        let p = launch_policy(&Harness::Codex, l, false).expect("launchable");
        let want = if l == Envelope {
            "workspace-write"
        } else {
            "read-only"
        };
        assert_eq!(p.acp_mode.as_deref(), Some(want), "{l:?}");
    }
    // HIC-3 still needs Core's sandbox: without it, read-only.
    let p = launch_policy(&Harness::Codex, Sandboxed, false).expect("launchable");
    assert!(!p.verified);
}

#[test]
fn no_cell_names_an_acp_mode_outside_the_allowlist() {
    for h in RELEASE {
        for l in LEVELS {
            let p = cell(&h, l).expect("cell").policy;
            assert!(
                check_acp_mode(&h, p.acp_mode.as_deref()).is_ok(),
                "{h:?} {l:?}: {:?}",
                p.acp_mode
            );
        }
    }
    assert_eq!(
        acp_modes_allowed(&Harness::Codex),
        &["read-only", "workspace-write"]
    );
}

#[test]
fn a_non_allowlisted_acp_mode_is_refused() {
    for m in ["agent", "agent-full-access", "", "Read-Only", "full-access"] {
        let e = check_acp_mode(&Harness::Codex, Some(m)).unwrap_err();
        assert!(
            e.contains("may not run in the ACP session mode"),
            "{m:?}: {e}"
        );
    }
    assert!(
        check_acp_mode(&Harness::Goose, Some("read-only")).is_err(),
        "no mode is allowed for goose"
    );
    assert!(check_acp_mode(&Harness::Codex, None).is_ok());
}
