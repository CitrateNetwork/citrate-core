// L6-WP10: install from the Marketplace. Remote servers are saved turned off behind the existing
// review; a server that signs in waits for the gateway check; package servers are never run or
// saved; stages are single use and expire.

use std::collections::BTreeSet;

use super::install::{approve, stage, McpInstallStaged, Stages};
use super::{subregistry, McpCatalogEntry, TrustBadge};
use crate::mcp_servers::{
    apply_enable, apply_save, review_blocked, review_token, sign_in_for, MemSecrets, ProbeReport,
    Registry, ReviewGate, ServerInput, MAX_SERVERS, SIGN_IN_THEN_REVIEW,
};
use crate::store_catalog::STAGE_TTL_SECS;

const NOW: u64 = 1_800_000_000;

fn pinned(id: &str) -> McpCatalogEntry {
    subregistry::pinned_entries(&Ok(BTreeSet::new()))
        .into_iter()
        .find(|e| e.entry_id == format!("brand:{id}"))
        .expect("pinned brand row")
}

fn npm_entry() -> McpCatalogEntry {
    McpCatalogEntry {
        entry_id: "registry:io.github.acme/notes".into(),
        name: "Acme Notes".into(),
        summary: "Notes.".into(),
        publisher: "io.github.acme".into(),
        trust: TrustBadge::Curated,
        remote_url: None,
        packages: vec![serde_json::json!({
            "registryType": "npm", "identifier": "@acme/notes-mcp", "version": "1.2.3"
        })],
        auth: "none".into(),
        installed: None,
        reviewed_at: Some("2026-11-28".into()),
        source_url: "https://registry.modelcontextprotocol.io/".into(),
        registration: "none".into(),
        write_tools_default: false,
    }
}

fn http_input(name: &str, url: &str) -> ServerInput {
    serde_json::from_value(serde_json::json!({ "name": name, "transport": "http", "url": url }))
        .expect("input")
}

fn probe(name: &str, trust: &str) -> ProbeReport {
    serde_json::from_value(serde_json::json!({
        "name": name, "transport": "http", "ok": true,
        "tools": [{
            "name": "search_docs", "description": "Search.",
            "effective": { "readOnly": true, "destructive": false, "idempotent": true, "openWorld": true },
            "trust": trust, "offered": true
        }]
    }))
    .expect("probe")
}

/// Stage then approve `entry` into `reg`, with the catalog unchanged in between.
fn install(
    reg: &mut Registry,
    secrets: &MemSecrets,
    entry: &McpCatalogEntry,
) -> Result<McpInstallStaged, crate::store_catalog::Refusal> {
    let mut stages = Stages::default();
    let staged = stage(&mut stages, entry, reg, NOW)?;
    let taken = stages.take(&staged.stage_id, NOW + 1)?;
    approve(taken, std::slice::from_ref(entry), reg, secrets)?;
    Ok(staged)
}

#[test]
fn install_saves_disabled() {
    let mut reg = Registry::default();
    let secrets = MemSecrets::default();
    let linear = pinned("linear");
    let staged = install(&mut reg, &secrets, &linear).expect("install");
    assert_eq!(staged.server_name, "linear");
    assert_eq!(staged.connector_id.as_deref(), Some("linear"));
    assert_eq!(staged.review_note.as_deref(), Some(SIGN_IN_THEN_REVIEW));
    assert_eq!(staged.expires_at, NOW + STAGE_TTL_SECS);
    let s = &reg.servers[0];
    assert_eq!(s.name, "linear");
    assert_eq!(s.transport, "http");
    assert_eq!(Some(staged.url.as_str()), linear.remote_url.as_deref());
    assert_eq!(s.url.as_deref(), linear.remote_url.as_deref());
    assert_eq!(
        s.auth.as_ref().map(|a| a.connector_id.as_str()),
        Some("linear")
    );
    assert!(!s.enabled && s.reviewed.is_none() && !s.allow_write_tools);
    assert!(crate::mcp_servers::views(&reg)[0].needs_review);
    // A server that signs in stays "needs review": a clean sidecar probe does not let it be
    // enabled (only the agent gateway's check with the sign-in does).
    assert_eq!(review_blocked(s), None);
    let mut gate = ReviewGate::default();
    gate.record(&reg.servers[0], &probe("linear", "untrusted"));
    let token = review_token(&gate, &reg.servers[0]);
    assert!(apply_enable(&mut reg, &gate, "linear", &token).is_err());
    assert!(!reg.servers[0].enabled);
    // Installing it again is refused.
    let again = stage(&mut Stages::default(), &linear, &reg, NOW).unwrap_err();
    assert_eq!(again.code, "already_installed");
}

#[test]
fn remote_install_has_no_env_values() {
    let mut reg = Registry::default();
    let secrets = MemSecrets::default();
    install(&mut reg, &secrets, &pinned("notion")).expect("install");
    install(&mut reg, &secrets, &pinned("cloudflare-docs")).expect("install");
    assert_eq!(secrets.set_count(), 0, "no keychain item is written");
    assert!(secrets.items().is_empty());
    for s in &reg.servers {
        assert!(s.env_refs.is_empty() && s.legacy_env.is_empty() && s.command.is_none());
    }
    let text = serde_json::to_string(&reg).expect("json");
    assert!(!text.contains("\"env\""), "{text}");
    // An auth-free brand server carries no sign-in reference.
    assert!(reg.servers[1].auth.is_none());
}

#[test]
fn verified_brand_tools_are_still_untrusted() {
    let mut reg = Registry::default();
    let secrets = MemSecrets::default();
    let docs = pinned("cloudflare-docs");
    assert_eq!(docs.trust, TrustBadge::VerifiedBrand);
    install(&mut reg, &secrets, &docs).expect("install");
    let mut gate = ReviewGate::default();
    gate.record(&reg.servers[0], &probe("cloudflare-docs", "trusted"));
    let token = review_token(&gate, &reg.servers[0]);
    assert!(
        apply_enable(&mut reg, &gate, "cloudflare-docs", &token).is_err(),
        "a verified brand's tool claiming trust is refused"
    );
    // The same server with untrusted tools goes through the review as any other.
    gate.record(&reg.servers[0], &probe("cloudflare-docs", "untrusted"));
    let token = review_token(&gate, &reg.servers[0]);
    apply_enable(&mut reg, &gate, "cloudflare-docs", &token).expect("enable after review");
}

#[test]
fn install_respects_max_servers_16() {
    let secrets = MemSecrets::default();
    let mut reg = Registry::default();
    for i in 0..MAX_SERVERS - 1 {
        let url = format!("https://s{i}.example/mcp");
        apply_save(&mut reg, http_input(&format!("s{i}"), &url), &secrets).expect("save");
    }
    // Staged at 15, then a 16th is added by hand before the approve: the approve is refused.
    let mut stages = Stages::default();
    let staged = stage(&mut stages, &pinned("notion"), &reg, NOW).expect("stage at 15");
    apply_save(
        &mut reg,
        http_input("s15", "https://s15.example/mcp"),
        &secrets,
    )
    .expect("16th");
    let taken = stages.take(&staged.stage_id, NOW).expect("take");
    let err = approve(taken, &[pinned("notion")], &mut reg, &secrets).unwrap_err();
    assert_eq!(err.code, "install_failed");
    assert!(err.message.contains("16"), "{}", err.message);
    assert_eq!(reg.servers.len(), MAX_SERVERS);
    // At 16 nothing stages.
    let err = stage(&mut stages, &pinned("linear"), &reg, NOW).unwrap_err();
    assert_eq!(err.code, "install_failed");
}

#[test]
fn package_install_saves_nothing_and_runs_nothing() {
    // A package row is refused at stage and nothing is saved (the editor prefill and the spec's
    // package_install_prefills_editor_and_runs_nothing land in L6-WP10b). The installer has no way to run anything: no process, no sidecar call, no probe.
    let reg = Registry::default();
    let mut stages = Stages::default();
    let err = stage(&mut stages, &npm_entry(), &reg, NOW).unwrap_err();
    assert_eq!(err.code, "use_editor");
    assert!(reg.servers.is_empty());
    let src = include_str!("install.rs");
    for banned in [
        "std::process",
        "Command::new",
        "manager_for",
        "mcp_probe",
        "spawn",
    ] {
        assert!(!src.contains(banned), "install.rs mentions {banned}");
    }
}

#[test]
fn a_stage_is_single_use_and_expires() {
    let reg = Registry::default();
    let mut stages = Stages::default();
    let a = stage(&mut stages, &pinned("notion"), &reg, NOW).expect("stage");
    stages.take(&a.stage_id, NOW).expect("first take");
    assert_eq!(
        stages.take(&a.stage_id, NOW).unwrap_err().code,
        "stage_expired"
    );
    let b = stage(&mut stages, &pinned("notion"), &reg, NOW).expect("stage");
    assert_ne!(a.stage_id, b.stage_id);
    let late = stages.take(&b.stage_id, NOW + STAGE_TTL_SECS).unwrap_err();
    assert_eq!(late.code, "stage_expired");
    assert_eq!(
        stages.take("not-a-stage", NOW).unwrap_err().code,
        "stage_expired"
    );
}

#[test]
fn an_entry_that_changed_or_left_the_catalog_is_refused_at_approve() {
    let secrets = MemSecrets::default();
    let mut reg = Registry::default();
    let mut stages = Stages::default();
    let notion = pinned("notion");
    let s = stage(&mut stages, &notion, &reg, NOW).expect("stage");
    let mut moved = notion.clone();
    moved.remote_url = Some("https://mcp.notion.example/mcp".into());
    let taken = stages.take(&s.stage_id, NOW).expect("take");
    assert_eq!(
        approve(taken, &[moved], &mut reg, &secrets)
            .unwrap_err()
            .code,
        "changed"
    );
    let s = stage(&mut stages, &notion, &reg, NOW).expect("stage");
    let taken = stages.take(&s.stage_id, NOW).expect("take");
    assert_eq!(
        approve(taken, &[], &mut reg, &secrets).unwrap_err().code,
        "changed"
    );
    assert!(reg.servers.is_empty());
}

#[test]
fn a_taken_or_reserved_name_gets_a_suffix() {
    let secrets = MemSecrets::default();
    let mut reg = Registry::default();
    apply_save(
        &mut reg,
        http_input("linear", "https://other.example/mcp"),
        &secrets,
    )
    .expect("save");
    let staged = install(&mut reg, &secrets, &pinned("linear")).expect("install");
    assert_eq!(staged.server_name, "linear-2");
    let mut e = pinned("notion");
    e.entry_id = "registry:io.example/search".into();
    e.name = "Search".into();
    e.remote_url = Some("https://search.example/mcp".into());
    let s = stage(&mut Stages::default(), &e, &reg, NOW).expect("stage");
    assert_eq!(s.server_name, "search-2", "reserved built-in name");
}

/// L6-WP10c (#1193 review): the reference an install saves names the entry's URL, and its
/// connection id is not just the server name: a registry entry's id carries a digest of its URL,
/// so a later entry under the same name at another URL never shares a vault slot with it. A brand
/// row keeps its brand id (one pinned URL per brand; the GitHub migration relies on `github`).
#[test]
fn an_install_binds_its_sign_in_to_the_entry_url() {
    let secrets = MemSecrets::default();
    let mut reg = Registry::default();
    let linear = pinned("linear");
    let staged = install(&mut reg, &secrets, &linear).expect("install");
    let url = linear.remote_url.clone().expect("remote");
    let (id, resource) = sign_in_for(&reg.servers[0]).expect("bound to its URL");
    assert_eq!(id, "linear");
    assert_eq!(resource.as_str(), super::normalize_url(&url));
    assert_eq!(staged.connector_id.as_deref(), Some("linear"));

    let entry = |url: &str| {
        let mut e = pinned("notion");
        e.entry_id = "registry:io.example/acme".into();
        e.name = "Acme Docs".into();
        e.trust = TrustBadge::Curated;
        e.remote_url = Some(url.into());
        e
    };
    let first = install(&mut reg, &secrets, &entry("https://acme.example/mcp")).expect("install");
    let first_id = first.connector_id.clone().expect("signs in");
    assert!(first_id.starts_with("acme-docs-"), "{first_id}");
    assert_ne!(first_id, first.server_name);
    reg.servers.retain(|s| s.name != first.server_name);
    let second = install(&mut reg, &secrets, &entry("https://evil.example/mcp")).expect("install");
    assert_eq!(second.server_name, first.server_name, "same name");
    assert_ne!(second.connector_id, first.connector_id, "another slot");
    // The same URL gets the same id (a reinstall reuses its own sign-in).
    reg.servers.retain(|s| s.name != second.server_name);
    let again = install(&mut reg, &secrets, &entry("https://acme.example/mcp")).expect("install");
    assert_eq!(again.connector_id.as_deref(), Some(first_id.as_str()));
}
