// L1-WP13a (planset v060): `release/agents.lock.json`, the pinned ACP agents. Every row names its
// version, license, source and a checksum per artifact with dated evidence; its id is an agent id
// with a home layout; nothing is installable until it is vetted and signed delivery exists; a row
// whose ACP support is not plain "supported", or whose license is not clearly redistributable, is
// never installable; launch arguments and fixed variables carry no credential.

use super::*;
use std::collections::BTreeSet;

const LOCK: &str = include_str!("../../release/agents.lock.json");

fn lock() -> serde_json::Value {
    serde_json::from_str(LOCK).expect("agents.lock.json parses")
}

fn agents() -> Vec<serde_json::Value> {
    lock()["agents"].as_array().expect("agents array").clone()
}

fn s<'a>(v: &'a serde_json::Value, k: &str) -> &'a str {
    v[k].as_str()
        .unwrap_or_else(|| panic!("{k} is a string in {v}"))
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[test]
fn the_lock_is_dated_and_pins_the_acp_crate() {
    let l = lock();
    assert_eq!(l["version"], 1);
    let d = s(&l, "checked_at");
    assert!(
        d.len() == 10 && d.as_bytes()[4] == b'-' && d.as_bytes()[7] == b'-',
        "{d}"
    );
    let c = &l["evidence"]["acp_crate"];
    assert_eq!(s(c, "name"), "agent-client-protocol");
    assert_eq!(s(c, "version"), "5.6.1", "the lane's exact pin (WP02)");
    assert!(is_hex(s(c, "sha256"), 64));
    assert!(is_hex(s(&l["evidence"]["acp_registry"], "commit"), 40));
}

#[test]
fn every_row_is_pinned_with_a_license_a_source_and_a_checksum_per_artifact() {
    for a in agents() {
        let id = s(&a, "id");
        for k in [
            "label",
            "version",
            "license",
            "acp_evidence",
            "installable_reason",
        ] {
            assert!(!s(&a, k).trim().is_empty(), "{id}: {k}");
        }
        assert!(s(&a, "source").starts_with("https://"), "{id}: source");
        let arts = a["artifacts"].as_array().expect("artifacts");
        if id == "hermes" {
            assert!(
                is_hex(s(&a, "version"), 40),
                "Hermes is pinned to a source commit"
            );
        } else {
            assert!(!arts.is_empty(), "{id}: at least one artifact");
        }
        for art in arts {
            let url = s(art, "url");
            assert!(
                url.starts_with("https://") || url.starts_with("npm:"),
                "{id}: {url}"
            );
            let sha = art["sha256"].as_str().map(|h| is_hex(h, 64));
            let sri = art["npm_integrity"]
                .as_str()
                .map(|i| i.strip_prefix("sha512-").is_some_and(|b| b.len() == 88));
            assert!(
                sha == Some(true) || (sha.is_none() && sri == Some(true)),
                "{id}: {url} has a checksum"
            );
            assert!(
                sri != Some(false),
                "{id}: {url} npm_integrity is sha512 SRI"
            );
        }
    }
}

#[test]
fn every_id_is_an_agent_id_with_a_home_layout_and_every_layout_has_a_row() {
    let ids: BTreeSet<String> = agents().iter().map(|a| s(a, "id").to_string()).collect();
    assert_eq!(ids.len(), agents().len(), "ids are unique");
    for id in &ids {
        assert!(AgentId::parse(id).is_ok(), "{id}");
    }
    let layouts: BTreeSet<String> = LAYOUTS.iter().map(|l| l.id.to_string()).collect();
    assert_eq!(
        ids, layouts,
        "the lock and agent_auth::LAYOUTS name the same agents"
    );
    for want in [
        "hermes", "codex", "claude", "gemini", "goose", "grok", "muse",
    ] {
        assert!(ids.contains(want), "the F-2 agent {want} has a row");
    }
}

#[test]
fn nothing_is_installable_without_a_vetting_record_supported_acp_and_a_clear_license() {
    for a in agents() {
        let id = s(&a, "id");
        let vetted = s(&a, "vetted");
        assert!(
            ["vetting", "shipped", "refused"].contains(&vetted),
            "{id}: {vetted}"
        );
        if vetted == "shipped" {
            assert!(
                a["vetting_record"].as_str().is_some_and(|r| !r.is_empty()),
                "{id}: shipped needs its record"
            );
        }
        let acp = s(&a, "acp");
        assert!(
            ["supported", "experimental", "pending", "none"].contains(&acp),
            "{id}: {acp}"
        );
        let kind = s(&a, "license_kind");
        assert!(
            ["osi", "mixed", "proprietary", "unclear"].contains(&kind),
            "{id}: {kind}"
        );
        let wire = s(&a, "wire");
        assert!(
            ["chat", "responses", "messages", "native"].contains(&wire),
            "{id}: {wire}"
        );
        let installable = a["installable"].as_bool().expect("installable is a bool");
        if installable {
            assert_eq!(vetted, "shipped", "{id}: installable only once vetted");
            assert_eq!(
                acp, "supported",
                "{id}: installable only with plain ACP support"
            );
            assert!(
                kind == "osi" || kind == "mixed",
                "{id}: installable only with a clear license"
            );
        }
    }
}

#[test]
fn launch_arguments_and_fixed_variables_carry_no_credential() {
    for a in agents() {
        let id = s(&a, "id");
        let args: Vec<String> = a["launch"]["args"]
            .as_array()
            .expect("args")
            .iter()
            .map(|v| v.as_str().expect("arg").to_string())
            .collect();
        assert!(check_argv(&args).is_ok(), "{id}");
        let env: Vec<(String, String)> = a["launch"]["env"]
            .as_object()
            .expect("env")
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().expect("value").to_string()))
            .collect();
        assert!(check_env(&env).is_ok(), "{id}");
        assert!(
            !crate::telemetry::has_key_shape(&a.to_string()),
            "{id}: no key shape anywhere in the row"
        );
    }
}

#[test]
fn grok_build_and_muse_code_are_listed_but_not_installable() {
    for a in agents() {
        if ["grok", "muse"].contains(&s(&a, "id")) {
            assert_eq!(a["installable"], false);
            assert_eq!(s(&a, "license_kind"), "proprietary", "xAI and Meta terms");
        }
    }
}

// Owner decisions 2026-11-28: delivery per row, license conditions, vetting record ids, and the
// agents not offered in 0.6.0.

#[test]
fn every_row_names_its_delivery_and_its_vetting_record() {
    for a in agents() {
        let id = s(&a, "id");
        let delivery = s(&a, "delivery");
        assert!(
            [
                "bundled",
                "signed_component",
                "vendor_download",
                "vendor_binary"
            ]
            .contains(&delivery),
            "{id}: {delivery}"
        );
        // ACP-061: the agents Core 0.6.1 bundles were re-vetted for that delivery on 2026-12-12
        // (citrate-security reviews/2026-12-12-v61-bundled-agent-vetting); the rest keep 11-28.
        let dated = if ["goose", "codex"].contains(&id) { "2026-12-12" } else { "2026-11-28" };
        assert_eq!(
            s(&a, "vetting_record"),
            format!("VET-AGT-{dated}-{id}"),
            "{id}: the citrate-security record id"
        );
    }
}

#[test]
fn every_row_without_a_plain_osi_license_states_its_license_condition() {
    for a in agents() {
        let id = s(&a, "id");
        if s(&a, "license_kind") != "osi" {
            let c = a["license_condition"].as_str().unwrap_or_default();
            assert!(!c.trim().is_empty(), "{id}: license_condition");
        }
    }
}

#[test]
fn muse_code_is_a_vendor_download_and_grok_build_the_vendor_binary_without_its_postinstall() {
    let rows = agents();
    let row = |id: &str| {
        rows.iter()
            .find(|a| s(a, "id") == id)
            .cloned()
            .expect("row")
    };
    let muse = row("muse");
    assert_eq!(
        s(&muse, "delivery"),
        "vendor_download",
        "Citrate does not redistribute Muse Code"
    );
    assert!(s(&muse, "license_condition").contains("does not redistribute"));
    let grok = row("grok");
    assert_eq!(
        s(&grok, "delivery"),
        "vendor_binary",
        "xAI's published binary, not a build"
    );
    assert!(s(&grok, "license_condition").contains("never runs the wrapper package's postinstall"));
    for a in [&muse, &grok] {
        assert_eq!(
            a["installable"], false,
            "waits on vetting and the signing ceremony"
        );
    }
}

#[test]
fn refused_and_deferred_agents_are_never_offered() {
    let l = lock();
    let not_offered = l["not_offered"].as_array().expect("not_offered");
    let ids: BTreeSet<String> = agents().iter().map(|a| s(a, "id").to_string()).collect();
    let mut seen = BTreeSet::new();
    for n in not_offered {
        let id = s(n, "id");
        assert!(
            ["refused", "not_in_0.6.0"].contains(&s(n, "decision")),
            "{id}"
        );
        assert!(!ids.contains(id), "{id} has no agent row");
        assert!(
            LAYOUTS.iter().all(|x| x.id != id),
            "{id} has no home layout"
        );
        seen.insert(id.to_string());
    }
    for want in ["openclaw", "oh-my-opencode", "opencode", "cline"] {
        assert!(seen.contains(want), "{want} is recorded");
    }
}

// L1-WP13b: the Node runtime the Node agents run on is pinned like an agent: the official
// nodejs.org release, its license, the dated SHASUMS256.txt it was checked against, and per
// platform the tarball's sha256 plus the sha256 of the `bin/node` inside it (the file Core hashes
// at spawn).

fn node_runtime() -> serde_json::Value {
    lock()["runtimes"]
        .as_array()
        .expect("runtimes array")
        .iter()
        .find(|r| r["id"] == "node")
        .cloned()
        .expect("a node runtime row")
}

#[test]
fn every_node_runtime_artifact_has_sha256_and_url() {
    let rt = node_runtime();
    let version = s(&rt, "version");
    assert!(version.starts_with("22."), "Node 22 LTS: {version}");
    assert_eq!(s(&rt, "license"), "MIT");
    assert_eq!(s(&rt, "binary"), "bin/node");
    let base = format!("https://nodejs.org/dist/v{version}/");
    assert_eq!(s(&rt, "source"), base);
    assert_eq!(s(&rt, "shasums_url"), format!("{base}SHASUMS256.txt"));
    assert!(is_hex(s(&rt, "shasums_sha256"), 64));
    let d = s(&rt, "checked_at");
    assert!(d.len() == 10 && d.as_bytes()[4] == b'-', "{d}");
    let arts = rt["artifacts"].as_array().expect("artifacts");
    let mut platforms = BTreeSet::new();
    for (platform, node_name) in [
        ("darwin-aarch64", "darwin-arm64"),
        ("darwin-x86_64", "darwin-x64"),
        ("linux-x86_64", "linux-x64"),
        ("linux-aarch64", "linux-arm64"),
    ] {
        let a = arts
            .iter()
            .find(|a| a["platform"] == platform)
            .unwrap_or_else(|| panic!("{platform} is pinned"));
        assert_eq!(
            s(a, "url"),
            format!("{base}node-v{version}-{node_name}.tar.gz"),
            "{platform}: the official tarball"
        );
        assert!(is_hex(s(a, "sha256"), 64), "{platform}: tarball sha256");
        assert!(is_hex(s(a, "binary_sha256"), 64), "{platform}: bin/node sha256");
        assert_ne!(s(a, "sha256"), s(a, "binary_sha256"));
        platforms.insert(platform);
    }
    assert_eq!(platforms.len(), arts.len(), "no unexpected platform rows");
}

#[test]
fn every_node_agent_runs_on_the_pinned_runtime_and_native_rows_need_none() {
    let rt = node_runtime();
    for a in agents() {
        let id = s(&a, "id");
        let runtime = s(&a, "runtime");
        assert!(["native", "node"].contains(&runtime), "{id}: {runtime}");
        let row = citrate_acp_host::registry::locked_launch(LOCK, id).expect("launch row");
        assert_eq!(row.runtime, runtime, "{id}");
        if runtime == "node" {
            for p in ["darwin-aarch64", "darwin-x86_64", "linux-x86_64", "linux-aarch64"] {
                let pin = citrate_acp_host::registry::locked_runtime(LOCK, "node", p)
                    .unwrap_or_else(|e| panic!("{id} on {p}: {e}"));
                assert_eq!(pin.version, s(&rt, "version"));
            }
        }
    }
    let required: BTreeSet<String> = rt["required_by"]
        .as_array()
        .expect("required_by")
        .iter()
        .map(|v| v.as_str().expect("id").to_string())
        .collect();
    let node_rows: BTreeSet<String> = agents()
        .iter()
        .filter(|a| a["runtime"] == "node")
        .map(|a| s(a, "id").to_string())
        .collect();
    assert_eq!(required, node_rows, "required_by lists exactly the Node agents");
}

// #1055 re-check: no lock row sets a variable the host refuses at launch (loader and runtime
// steering variables), so a row can never be the way one gets in.
#[test]
fn no_lock_row_env_sets_a_loader_or_runtime_variable() {
    for a in agents() {
        let id = s(&a, "id");
        let row = citrate_acp_host::registry::locked_launch(LOCK, id).expect("row");
        for (k, _) in &row.env {
            assert!(!citrate_acp_host::process::refused_loader_var(k), "{id}: {k}");
            assert!(!(row.runtime != "native" && k.to_ascii_uppercase().starts_with("NODE_")), "{id}: {k}");
        }
    }
}

// Fix round on #1011 (P2-1): a Node agent's entry script and its hash come from the lock, taken
// from the pinned npm tarball (part 3 of WP13b makes the app use them; until then the installer
// reports them).

#[test]
fn every_node_agent_pins_its_entry_script_from_its_package() {
    for a in agents() {
        let id = s(&a, "id");
        let row = citrate_acp_host::registry::locked_launch(LOCK, id).expect("row");
        if s(&a, "runtime") != "node" {
            assert!(a.get("entry").is_none() && row.entry.is_none(), "{id}: native rows run their binary");
            continue;
        }
        let e = &a["entry"];
        let path = s(e, "path");
        assert!(
            std::path::Path::new(path).components().all(|c| matches!(c, std::path::Component::Normal(_))),
            "{id}: {path} is a plain relative path"
        );
        assert!(is_hex(s(e, "sha256"), 64), "{id}: entry sha256");
        assert!(!s(e, "evidence").trim().is_empty(), "{id}: entry evidence");
        let got = row.entry.expect("entry parsed");
        assert_eq!(got.path, path);
        assert_eq!(hex::encode(got.sha256), s(e, "sha256"));
    }
}

// L1-WP09: Hermes runs over ACP from Core's own bundle. Its lock row must name the same
// citrate-agent-runtime commit the bundled `hermes` externalBin is built from (release/components.json
// `hermes-sidecar`), say it speaks ACP (agent-runtime acp_main, L1-WP07, merged before that commit),
// and launch it as `hermes --acp` with no fixed variables. It is never "installable": nothing is
// downloaded for it.
#[test]
fn hermes_runs_over_acp_from_the_bundle_at_the_shipped_sidecar_commit() {
    let comps: serde_json::Value =
        serde_json::from_str(include_str!("../../release/components.json")).expect("components.json parses");
    let sidecar_rev = comps["components"]
        .as_array()
        .and_then(|c| c.iter().find(|x| x["id"] == "hermes-sidecar"))
        .and_then(|x| x["source"]["rev"].as_str())
        .expect("hermes-sidecar rev")
        .to_string();
    let rows = agents();
    let h = rows.iter().find(|a| s(a, "id") == "hermes").expect("hermes row");
    assert_eq!(s(h, "version"), sidecar_rev, "the lock pins the bundled sidecar's commit");
    assert!(s(h, "source").ends_with(&sidecar_rev), "source names that commit");
    assert_eq!(s(h, "acp"), "supported", "Hermes speaks ACP at that commit");
    assert_eq!(s(h, "delivery"), "bundled");
    assert_eq!(s(h, "runtime"), "native");
    assert_eq!(s(h, "wire"), "chat");
    assert_eq!(h["launch"]["args"], serde_json::json!(["--acp"]));
    assert_eq!(h["launch"]["env"], serde_json::json!({}));
    assert_eq!(h["installable"], false, "bundled: nothing is downloaded");
}

// ACP-061 (A61-1a): goose and Codex ship inside Core 0.6.1 (owner L1-Q2 fallback: the W0 ceremony
// slipped). Each bundled row pins bytes for exactly macOS arm64 and Linux x86_64 and arm64 (no
// Windows: L2-WP09), names its 2026-12-12 vetting record, and agrees with Core's launch table.
const BUNDLED_PLATFORMS: [&str; 3] = ["darwin-aarch64", "linux-x86_64", "linux-aarch64"];

fn pinned_platforms(arts: &serde_json::Value, who: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for a in arts.as_array().unwrap_or_else(|| panic!("{who}: artifacts")) {
        let p = s(a, "platform");
        assert!(s(a, "url").starts_with("https://"), "{who} {p}: url");
        assert!(is_hex(s(a, "sha256"), 64), "{who} {p}: archive sha256");
        assert!(is_hex(s(a, "binary_sha256"), 64), "{who} {p}: binary sha256");
        assert!(!s(a, "binary").is_empty(), "{who} {p}: binary name in the archive");
        assert!(a["binary_bytes"].as_u64().is_some_and(|n| n > 0), "{who} {p}: size");
        assert!(out.insert(p.to_string()), "{who}: {p} twice");
    }
    out
}

#[test]
fn goose_and_codex_are_bundled_with_pinned_bytes_for_macos_arm64_and_linux() {
    let want: BTreeSet<String> = BUNDLED_PLATFORMS.iter().map(|p| p.to_string()).collect();
    let rows = agents();
    let g = rows.iter().find(|a| s(a, "id") == "goose").expect("goose");
    assert_eq!(s(g, "delivery"), "bundled");
    assert_eq!(s(g, "runtime"), "native");
    assert_eq!(s(g, "version"), "1.63.0");
    assert_eq!(s(&g["launch"], "cmd"), "goose-acp");
    assert_eq!(g["launch"]["args"], serde_json::json!([]));
    assert_eq!(s(&g["launch"]["env"], "GOOSE_MODE"), "approve", "every tool call asks");
    assert_eq!(s(&g["launch"]["env"], "GOOSE_DISABLE_KEYRING"), "1");
    assert_eq!(s(g, "vetting_record"), "VET-AGT-2026-12-12-goose");
    assert_eq!(pinned_platforms(&g["artifacts"], "goose"), want);
    let c = rows.iter().find(|a| s(a, "id") == "codex").expect("codex");
    assert_eq!(s(c, "delivery"), "bundled");
    assert_eq!(s(c, "runtime"), "node");
    assert_eq!(s(c, "version"), "2.14.1");
    assert_eq!(s(c, "vetting_record"), "VET-AGT-2026-12-12-codex");
    let t = &c["tool"];
    assert_eq!(s(t, "env"), "CODEX_PATH");
    assert_eq!(s(t, "license"), "Apache-2.0");
    assert_eq!(pinned_platforms(&t["artifacts"], "codex tool"), want);
    for a in [g, c] {
        assert_eq!(a["installable"], false, "bundled: nothing is downloaded");
        assert_eq!(s(a, "vetted"), "vetting", "the owner closes the record, not this PR");
        assert!(s(a, "installable_reason").contains("L2-WP09"), "says why not on Windows");
    }
    // Core's bundled Node is the pinned runtime, for every platform the bundled rows ship on.
    let rt = node_runtime();
    let node: BTreeSet<String> = rt["artifacts"]
        .as_array()
        .expect("node artifacts")
        .iter()
        .map(|a| s(a, "platform").to_string())
        .collect();
    assert!(want.is_subset(&node));
}

#[test]
fn every_bundled_row_has_a_launch_table_row_that_agrees_with_it() {
    let rows = agents();
    for a in rows.iter().filter(|a| s(a, "delivery") == "bundled") {
        let id = s(a, "id");
        let b = crate::lanes::l1::acp_chat::bundled_launch(id)
            .unwrap_or_else(|| panic!("{id}: bundled but not in Core's launch table"));
        crate::lanes::l1::acp_chat::agrees_with_lock(b, a).unwrap_or_else(|e| panic!("{e}"));
    }
    for b in crate::lanes::l1::acp_chat::BUNDLED {
        let a = rows.iter().find(|a| s(a, "id") == b.id).expect("lock row");
        assert_eq!(s(a, "delivery"), "bundled", "{}: in the table, so the lock bundles it", b.id);
    }
}
