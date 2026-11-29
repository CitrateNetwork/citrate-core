//! L2-WP05 part 1: the HIC-2 envelope terms the member may grant (`lanes/L2_HIC_SANDBOX_DEPLOY.md`
//! WP05 RED list; the store, its records and IPC follow).

use super::action::ActionClass;
use super::envelope::*;
use crate::agent_grants::{Access, Grant, GrantKind, GrantState};
use std::path::PathBuf;

const NOW_MS: u64 = 1_800_000_000_000;
const NOW_S: u64 = NOW_MS / 1000;
const HOUR_MS: u64 = 3_600_000;

fn grant(id: &str, root: &str, access: Access) -> Grant {
    Grant {
        id: id.into(),
        kind: GrantKind::Folder,
        root: root.into(),
        access,
        scope: "subtree".into(),
        granted_at: NOW_S - 10,
        expires_at: None,
        granted_by: "member".into(),
        reason: "test".into(),
        revoked_at: None,
    }
}

fn grants() -> GrantState {
    let mut expired = grant("g3", "/home/m/old", Access::Write);
    expired.expires_at = Some(NOW_S - 1);
    let mut revoked = grant("g4", "/home/m/gone", Access::Write);
    revoked.revoked_at = Some(NOW_S - 1);
    let mut later = grant("g5", "/home/m/later", Access::Write);
    later.granted_at = NOW_S + 60;
    GrantState {
        version: 1,
        next_id: 6,
        grants: vec![
            grant("g1", "/home/m/work", Access::Write),
            grant("g2", "/home/m/docs", Access::Read),
            expired,
            revoked,
            later,
        ],
    }
}

fn terms(classes: &[&str], roots: &[&str]) -> EnvelopeTerms {
    EnvelopeTerms {
        action_classes: classes.iter().map(|c| c.to_string()).collect(),
        scope_roots: roots.iter().map(|r| r.to_string()).collect(),
        max_ops: 50,
        max_wall_ms: HOUR_MS,
        expires_at_ms: NOW_MS + HOUR_MS,
        model_spend_micro_usd: 0,
        faucet: false,
    }
}

fn check(t: &EnvelopeTerms) -> Result<Envelope, String> {
    validate_terms(
        t,
        &active_roots(&grants(), NOW_S),
        1_000_000,
        NOW_MS,
        "env-1",
    )
}

#[test]
fn valid_terms_make_a_fresh_envelope() {
    let e = check(&terms(&["FsWrite", "ShellExec"], &["/home/m/work/lemon"])).expect("valid");
    assert_eq!(e.id, "env-1");
    assert_eq!(
        e.action_classes,
        vec![ActionClass::FsWrite, ActionClass::ShellExec]
    );
    assert_eq!(e.scope_roots, vec![PathBuf::from("/home/m/work/lemon")]);
    assert_eq!(
        (e.ops_used, e.wall_used_ms, e.model_spent_micro_usd),
        (0, 0, 0)
    );
    assert_eq!((e.max_ops, e.expires_at_ms), (50, NOW_MS + HOUR_MS));
}

#[test]
fn envelope_excludes_chain_key_and_grant_classes() {
    for bad in [
        "KeyOp",
        "GrantChange",
        "HicLevelChange",
        "Publish40204",
        "ChainTxPropose",
        "GitPush",
        "ChainRead",
        "fs_write",
        "",
    ] {
        assert!(
            check(&terms(&["FsWrite", bad], &["/home/m/work"])).is_err(),
            "{bad:?}"
        );
    }
    let all = [
        "FsRead",
        "FsWrite",
        "FsDelete",
        "ShellExec",
        "GitLocal",
        "PackageInstall",
        "NetEgress",
        "McpRead",
        "McpWrite",
        "ModelSpend",
        "DevnetDeploy",
        "DevnetTx",
    ];
    let mut every = terms(&all, &["/home/m/work"]);
    every.model_spend_micro_usd = 1;
    check(&every).expect("every allowed class");
    assert!(check(&terms(&[], &["/home/m/work"])).is_err(), "no class");
    assert!(
        check(&terms(&["FsWrite", "FsWrite"], &["/home/m/work"])).is_err(),
        "a class twice"
    );
}

#[test]
fn scope_must_be_inside_active_grants() {
    for root in [
        "/etc",
        "/home/m",
        "/home/m/old/x",
        "/home/m/gone/x",
        "/home/m/later/x",
        "/home/m/work/../docs",
        "home/m/work",
        "/home/m/workshop",
    ] {
        assert!(
            check(&terms(&["FsWrite"], &[root])).is_err(),
            "{root} is not inside an active grant"
        );
    }
    // A read grant covers reads, never writes.
    check(&terms(&["FsRead"], &["/home/m/docs"])).expect("read in a read grant");
    assert!(check(&terms(&["FsWrite"], &["/home/m/docs/a"])).is_err());
    assert!(check(&terms(&["ShellExec"], &["/home/m/docs"])).is_err());
    // A path class needs at least one scope root; a pure MCP or model envelope needs none.
    assert!(check(&terms(&["FsWrite"], &[])).is_err());
    check(&terms(&["McpWrite"], &[])).expect("no path class, no scope");
}

#[test]
fn expiry_at_most_24h() {
    let mut t = terms(&["FsWrite"], &["/home/m/work"]);
    t.expires_at_ms = NOW_MS + MAX_ENVELOPE_MS;
    check(&t).expect("exactly 24 h");
    t.expires_at_ms = NOW_MS + MAX_ENVELOPE_MS + 1;
    assert!(check(&t).is_err(), "over 24 h");
    t.expires_at_ms = NOW_MS;
    assert!(check(&t).is_err(), "already expired");
    t.expires_at_ms = NOW_MS + HOUR_MS;
    t.max_wall_ms = MAX_ENVELOPE_MS + 1;
    assert!(check(&t).is_err(), "wall time over 24 h");
    t.max_wall_ms = 0;
    assert!(check(&t).is_err(), "no wall time");
    t.max_wall_ms = HOUR_MS;
    t.max_ops = 0;
    assert!(check(&t).is_err(), "no operations");
}

#[test]
fn model_spend_never_exceeds_escalation_cap() {
    let mut t = terms(&["ModelSpend"], &[]);
    t.model_spend_micro_usd = 1_000_000;
    check(&t).expect("at the cap");
    t.model_spend_micro_usd = 1_000_001;
    assert!(check(&t).is_err(), "over the escalation daily cap");
    // Spend without the class, or the class without spend, is refused as unclear.
    let mut t = terms(&["FsWrite"], &["/home/m/work"]);
    t.model_spend_micro_usd = 5;
    assert!(check(&t).is_err());
    assert!(check(&terms(&["ModelSpend"], &[])).is_err());
}

#[test]
fn the_faucet_switch_and_class_go_together() {
    let mut t = terms(&["FaucetRequest"], &[]);
    assert!(check(&t).is_err(), "class without the switch");
    t.faucet = true;
    check(&t).expect("both");
    let mut t = terms(&["FsWrite"], &["/home/m/work"]);
    t.faucet = true;
    assert!(check(&t).is_err(), "switch without the class");
}

#[test]
fn full_access_never_makes_a_write_scope() {
    let mut doc = grants();
    let mut full = grant("g9", "/", Access::Read);
    full.kind = GrantKind::FullAccess;
    full.expires_at = Some(NOW_S + 60);
    doc.grants.push(full);
    let roots = active_roots(&doc, NOW_S);
    let t = terms(&["FsWrite"], &["/srv/x"]);
    assert!(validate_terms(&t, &roots, 0, NOW_MS, "e").is_err());
}
