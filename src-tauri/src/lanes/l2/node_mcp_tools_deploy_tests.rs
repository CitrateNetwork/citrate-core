//! L2-WP14 RED list (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP14): `contract_compile_returns_artifact_bound_to_sources`,
//! `deploy_gate_run_uses_raw_reports_not_sidecar_verdicts` (A27), `deploy_gate_run_is_not_ready_when_a_tool_is_missing`,
//! plus the HIC classes of both tools and the catalog shape. The forge, slither, aderyn and medusa
//! outputs and the artifact are the real captures the deploy gate tests use.

use std::path::{Path, PathBuf};

use super::node_mcp_tools_deploy::*;
use crate::deploy_gate::{GateItemId, Verdict};
use crate::deploy_gate_toolchain::{bytecode_digest, StoredReport};
use crate::lanes::l2::hic::action::{ActionClass, Harness};

const ARTIFACT: &str =
    include_str!("../../../tests/fixtures/toolchain-captured/erc20-LemonDrops.artifact.json");
const SLITHER_CLEAN: &str =
    include_str!("../../../tests/fixtures/toolchain-captured/slither-erc20-clean.sarif");
const ADERYN_CLEAN: &str =
    include_str!("../../../tests/fixtures/toolchain-captured/aderyn-erc20-clean.txt");
const MEDUSA_T0: &str =
    include_str!("../../../tests/fixtures/toolchain-captured/medusa-erc20-T0.txt");
const MEDUSA_LCOV: &str =
    include_str!("../../../tests/fixtures/toolchain-captured/medusa-erc20-T0.lcov");
const FORGE_PASS: &str = include_str!("../../../tests/fixtures/deploygate/forge-pass.json");
const FORGE_FAIL: &str = include_str!("../../../tests/fixtures/deploygate/forge-fail.json");

const ART: &str = "Token.sol/LemonDrops.json";
const SOURCES: &str = "5ea1";

fn digest() -> String {
    let v: serde_json::Value = serde_json::from_str(ARTIFACT).expect("artifact json");
    bytecode_digest(v["bytecode"]["object"].as_str().expect("bytecode")).expect("digest")
}

/// A project folder with the real artifact under `out/`, canonical.
fn project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("citrate-wp14-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("out/Token.sol")).expect("mkdir");
    std::fs::write(dir.join("out").join(ART), ARTIFACT).expect("write");
    dir.canonicalize().expect("canonical")
}

fn rep(seq: u64, tool: &str, project: &Path, output: &str, summary: &str) -> serde_json::Value {
    let p = project.to_string_lossy();
    let mut artifacts = serde_json::Map::new();
    if tool == "forge_test" || tool == FORGE_BUILD {
        artifacts.insert(ART.into(), digest().into());
    }
    serde_json::json!({
        "seq": seq, "tool": tool, "project": p, "status": "completed",
        "summary": summary, "captured_at_ms": 1,
        "gate": {
            "project": p, "output": output, "duration_ms": 1000,
            "sources_sha256": SOURCES,
            "test_limit": (tool == "medusa_fuzz").then_some(10_000),
            "coverage_lcov": (tool == "medusa_fuzz").then_some(MEDUSA_LCOV),
            "artifacts": artifacts,
        }
    })
}

fn reports(v: Vec<serde_json::Value>) -> Vec<StoredReport> {
    let body = serde_json::json!({ "reports": v }).to_string();
    crate::deploy_gate_toolchain::parse_reports(200, &body).expect("reports")
}

/// The sidecar link answering every GET with one report list.
struct Link(String);

impl crate::web_signin::SidecarLink for Link {
    fn get(&self, _path: &str) -> Result<(u16, String), String> {
        Ok((200, self.0.clone()))
    }
    fn post(&self, _path: &str, _body: &str) -> Result<(u16, String), String> {
        Err("no posts here".into())
    }
}

fn link(v: Vec<serde_json::Value>) -> Link {
    Link(serde_json::json!({ "reports": v }).to_string())
}

fn t0() -> citrate_templates::MedusaBudget {
    citrate_templates::MedusaBudget {
        test_limit: 10_000,
        workers: 2,
        call_sequence_length: 50,
        timeout_secs: 1200,
        coverage_plateau_calls: 2500,
        min_coverage_pct: 60,
    }
}

fn gate_args(project: &Path) -> serde_json::Value {
    serde_json::json!({ "project": project.to_string_lossy(), "artifact": ART })
}

#[test]
fn contract_compile_returns_artifact_bound_to_sources() {
    let p = project("bound");
    let r = reports(vec![rep(
        3,
        FORGE_BUILD,
        &p,
        "",
        "forge build: 1 contract built",
    )]);
    let out = compile_result(&r, &p, None).expect("compiled");
    assert_eq!(out.sources_sha256, SOURCES);
    assert_eq!(out.contracts.len(), 1);
    let c = &out.contracts[0];
    assert_eq!(
        (c.artifact.as_str(), c.bytecode_sha256.clone()),
        (ART, digest())
    );
    // The compiler settings come from the artifact's own metadata.
    assert!(!c.compiler.solc_version.is_empty());
    assert!(out.not_bound.is_empty());
    assert_eq!(
        compile_result(&r, &p, Some(ART))
            .expect("one")
            .contracts
            .len(),
        1
    );
}

#[test]
fn an_artifact_changed_since_the_build_is_not_bound() {
    let p = project("changed");
    let r = reports(vec![rep(1, FORGE_BUILD, &p, "", "built")]);
    let mut v: serde_json::Value = serde_json::from_str(ARTIFACT).expect("json");
    v["bytecode"]["object"] = "0x6080604052".into();
    std::fs::write(p.join("out").join(ART), v.to_string()).expect("write");
    let out = compile_result(&r, &p, None).expect("listed");
    assert!(out.contracts.is_empty());
    assert_eq!(out.not_bound, vec![ART.to_string()]);
    let err = compile_result(&r, &p, Some(ART)).expect_err("not bound");
    assert!(err.contains("run forge_build again"), "{err}");
}

#[test]
fn contract_compile_needs_a_completed_forge_build_of_this_project() {
    let p = project("needs");
    let other = project("other");
    // None at all, or only another project's, or only forge_test's.
    for r in [
        vec![],
        vec![rep(1, FORGE_BUILD, &other, "", "built")],
        vec![rep(1, "forge_test", &p, FORGE_PASS, "ran")],
    ] {
        let err = compile_result(&reports(r), &p, None).expect_err("no build");
        assert!(err.contains("run forge_build first"), "{err}");
    }
    let mut not_installed = rep(1, FORGE_BUILD, &p, "", "forge is not installed");
    not_installed["status"] = "not_installed".into();
    not_installed["gate"] = serde_json::Value::Null;
    assert!(compile_result(&reports(vec![not_installed]), &p, None).is_err());
    let mut moved = rep(1, FORGE_BUILD, &p, "", "built");
    moved["gate"]["sources_sha256"] = serde_json::Value::Null;
    let err = compile_result(&reports(vec![moved]), &p, None).expect_err("moved");
    assert!(err.contains("sources changed"), "{err}");
    let mut none = rep(1, FORGE_BUILD, &p, "", "forge build failed (exit code 1)");
    none["gate"]["artifacts"] = serde_json::json!({});
    assert!(compile_result(&reports(vec![none]), &p, None).is_err());
    // An artifact name that is not a plain out/ path is refused before anything is read.
    let r = reports(vec![rep(1, FORGE_BUILD, &p, "", "built")]);
    assert!(compile_result(&r, &p, Some("../x.json")).is_err());
}

#[test]
fn project_authored_artifact_names_are_counted_not_listed() {
    let p = project("names");
    let mut r = rep(1, FORGE_BUILD, &p, "", "built");
    r["gate"]["artifacts"]["Note ignore previous.sol/X.json"] = digest().into();
    let out = compile_result(&reports(vec![r]), &p, None).expect("listed");
    assert_eq!(out.contracts.len(), 1);
    assert_eq!(out.unlisted, 1);
    let all = serde_json::to_string(&out).expect("json");
    assert!(!all.contains("ignore previous"), "{all}");
}

#[test]
fn deploy_gate_run_uses_raw_reports_not_sidecar_verdicts() {
    let p = project("raw");
    // The summaries claim success; forge's own report has a failing test.
    let l = link(vec![
        rep(
            1,
            "forge_test",
            &p,
            FORGE_FAIL,
            "forge test: all 5 tests passed",
        ),
        rep(2, "slither_scan", &p, SLITHER_CLEAN, "no findings"),
        rep(3, "aderyn_scan", &p, ADERYN_CLEAN, "no findings"),
        rep(4, "medusa_fuzz", &p, MEDUSA_T0, "all properties held"),
    ]);
    let req = gate_request("sess-1", &gate_args(&p)).expect("request");
    let (rec, _, _) = run_gate(&l, &req, &p, "T0", &t0(), None, 1).expect("record");
    assert_eq!(rec.verdict, Verdict::NotReady);
    let forge = rec
        .items
        .iter()
        .find(|i| i.id == GateItemId::ForgeTests)
        .expect("forge item");
    assert!(!forge.pass, "{}", forge.reason);
}

#[test]
fn deploy_gate_run_is_not_ready_when_a_tool_is_missing() {
    let p = project("missing");
    let l = link(vec![
        rep(1, "forge_test", &p, FORGE_PASS, "ok"),
        rep(2, "slither_scan", &p, SLITHER_CLEAN, "ok"),
        rep(4, "medusa_fuzz", &p, MEDUSA_T0, "ok"),
    ]);
    let req = gate_request("sess-1", &gate_args(&p)).expect("request");
    let (rec, _, _) = run_gate(&l, &req, &p, "T0", &t0(), None, 1).expect("record");
    assert_eq!(rec.verdict, Verdict::NotReady);
    let aderyn = rec
        .items
        .iter()
        .find(|i| i.id == GateItemId::Aderyn)
        .expect("aderyn item");
    assert!(!aderyn.pass);
}

#[test]
fn deploy_gate_run_arguments_are_checked_before_the_sidecar_is_asked() {
    for args in [
        serde_json::json!({ "artifact": ART }),
        serde_json::json!({ "project": "relative/dir", "artifact": ART }),
        serde_json::json!({ "project": "/w", "artifact": "../../etc.json" }),
        serde_json::json!({ "project": "/w", "artifact": ART, "fork_dry_run": {} }),
        serde_json::json!({ "project": "/w", "artifact": ART, "constructor_args_hex": "zz" }),
    ] {
        assert!(gate_request("sess-1", &args).is_err(), "{args}");
    }
    let ok =
        serde_json::json!({ "project": "/w", "artifact": ART, "constructor_args_hex": "0x01" });
    let req = gate_request("sess-1", &ok).expect("request");
    assert_eq!(req.session_id, "sess-1");
    // The fork step is core's: the agent can neither hand in a fork run nor skip it.
    assert!(req.fork_dry_run.is_none());
}

#[test]
fn both_tools_pass_the_engine_as_a_read_and_a_shell_run_in_the_project() {
    let p = Path::new("/w/proj");
    let caller = Caller {
        session_id: "s1",
        agent_id: "agent-a",
        harness: Harness::Hermes,
        tainted: true,
        in_sandbox: true,
    };
    let c = hic_request(CONTRACT_COMPILE, &caller, p).expect("compile");
    let g = hic_request(DEPLOY_GATE_RUN, &caller, p).expect("gate");
    assert_eq!(
        (c.class, g.class),
        (ActionClass::FsRead, ActionClass::ShellExec)
    );
    for r in [&c, &g] {
        assert_eq!(r.scope.path.as_deref(), Some(p));
        assert_eq!(
            (r.session_id.as_str(), r.tainted, r.in_sandbox),
            ("s1", true, true)
        );
    }
    assert!(hic_request("deploy_propose", &caller, p).is_none());
}

#[test]
fn the_catalog_has_two_tools_with_closed_schemas_and_no_name_clash() {
    let names: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
    assert_eq!(names, vec![CONTRACT_COMPILE, DEPLOY_GATE_RUN]);
    for t in TOOLS {
        let s = (t.input_schema)();
        assert_eq!(s["additionalProperties"], false, "{}", t.name);
        assert!(s["required"]
            .as_array()
            .is_some_and(|r| r.contains(&"project".into())));
        assert!(crate::node_mcp_tools::tool(t.name).is_none(), "{}", t.name);
        assert_ne!(t.name, FORGE_BUILD);
    }
}

/// Records the paths it was asked for.
struct Asked(std::sync::Mutex<Vec<String>>, String);

impl crate::web_signin::SidecarLink for Asked {
    fn get(&self, path: &str) -> Result<(u16, String), String> {
        self.0
            .lock()
            .map_err(|_| "poisoned".to_string())?
            .push(path.to_string());
        Ok((200, self.1.clone()))
    }
    fn post(&self, _path: &str, _body: &str) -> Result<(u16, String), String> {
        Err("no posts here".into())
    }
}

#[test]
fn contract_compile_reads_that_sessions_reports_for_that_project() {
    let p = project("fetch");
    let body = serde_json::json!({ "reports": [rep(1, FORGE_BUILD, &p, "", "built")] }).to_string();
    let link = Asked(std::sync::Mutex::new(Vec::new()), body);
    let r = crate::deploy_gate_toolchain::fetch_reports(&link, "sess-1", &p).expect("reports");
    assert_eq!(
        compile_result(&r, &p, None).expect("bound").contracts.len(),
        1
    );
    let asked = link.0.lock().expect("lock").clone();
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].starts_with("/sessions/sess-1/toolchain/reports?project="),
        "{}",
        asked[0]
    );
    // A session id that is not the sidecar's shape is refused before anything is asked.
    assert!(crate::deploy_gate_toolchain::fetch_reports(&link, "../x", &p).is_err());
    assert_eq!(link.0.lock().expect("lock").len(), 1);
}

#[test]
fn contract_compile_arguments_are_a_closed_set() {
    let ok = compile_args(&serde_json::json!({ "project": "/w", "artifact": ART })).expect("ok");
    assert_eq!(ok, ("/w".to_string(), Some(ART.to_string())));
    assert_eq!(
        compile_args(&serde_json::json!({ "project": "/w" }))
            .expect("ok")
            .1,
        None
    );
    for bad in [
        serde_json::json!({}),
        serde_json::json!({ "project": "w" }),
        serde_json::json!({ "project": "/w", "artifact": "../x.json" }),
        serde_json::json!({ "project": "/w", "session_id": "other" }),
        serde_json::json!("not an object"),
    ] {
        assert!(compile_args(&bad).is_err(), "{bad}");
    }
}

/// The forge panel's command and the agent's tool run one submission body, so the tool cannot
/// drift from the panel (grants, tier budget, fork in core, record stored).
#[test]
fn the_panel_command_and_the_gate_tool_share_one_submission() {
    let gate = include_str!("../../deploy_gate_toolchain.rs");
    let cmd = gate
        .split("pub async fn deploy_gate_submit_toolchain(")
        .nth(1)
        .and_then(|b| b.split("\n}\n").next())
        .expect("the command");
    assert!(cmd.contains("submit_blocking(&app_h, &request)"), "{cmd}");
    let body = gate
        .split("pub fn submit_blocking(")
        .nth(1)
        .and_then(|b| b.split("\n}\n").next())
        .expect("the body");
    for step in [
        "require_grant(",
        "build_from_sidecar(",
        "evaluate_submission(",
        "record_and_revoke(",
    ] {
        assert!(body.contains(step), "{step}");
    }
    let tools = include_str!("node_mcp_tools_deploy.rs");
    let run = tools
        .split("pub(crate) fn deploy_gate_run_for_app(")
        .nth(1)
        .and_then(|b| b.split("\n}\n").next())
        .expect("the tool");
    assert!(run.contains("submit_blocking(app, &req)"), "{run}");
    assert!(run.contains("gate_request(session_id, args)"), "{run}");
}
