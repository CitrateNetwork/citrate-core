//! L2-WP14: the compile and gate steps as agent tools (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP14).
//!
//! The sidecar runs the toolchain (`forge_build`, `forge_test`, `slither_scan`, `aderyn_scan`,
//! `medusa_fuzz`; citrate-agent-runtime `agent-sidecar/src/toolchain.rs`) inside the session's
//! sandbox. These two core tools read that session's raw reports back over the sidecar link and
//! decide here, never taking over a sidecar verdict (retro A27):
//!
//! - `contract_compile` (read): the contracts the session's latest `forge_build` of a project
//!   built, each bound to the creation bytecode that build recorded, with the compiler settings
//!   from the artifact's own metadata. An artifact that changed on disk since the build is listed
//!   in `notBound`, never as built. The sidecar cannot be asked to run a tool outside a turn, so
//!   the agent runs `forge_build` first and this tool reads its result (the WP text has the
//!   compile tool run forge itself; the sandboxed sidecar run is the one that may execute project
//!   code).
//! - `deploy_gate_run` (action): the D-4 deploy gate for one artifact over the session's four raw
//!   reports, with the fork step on the Citrate-aware fork in core
//!   ([`crate::deploy_gate_toolchain::build_from_sidecar`] then
//!   [`crate::deploy_gate::evaluate_submission`]), the same path as the forge panel's
//!   `deploy_gate_submit_toolchain`. The agent cannot hand in a fork run or skip it.
//!
//! Both pass the HIC engine first ([`hic_request`]): `contract_compile` is an `FsRead` of the
//! project and `deploy_gate_run` a `ShellExec` in it (core starts citrate-fork there), so free at
//! HIC-3 inside the session worktree, an envelope at HIC-2 and a card at HIC-1.
//!
//! Status: implemented and unit-tested, not wired. L1 includes [`TOOLS`] in the node MCP catalog
//! and, per call, builds [`hic_request`], asks `engine::decide`, and on `Allow` calls
//! [`contract_compile_for_app`] or [`deploy_gate_run_for_app`] (lane file section 2). Rule 3: nothing
//! here signs or holds a key, and a READY record opens no ceremony by itself.
#![cfg_attr(not(test), allow(dead_code))]

use std::path::Path;

use serde::Serialize;
use serde_json::{json, Value};

use crate::deploy_gate::{CompilerSettings, GateRecord};
use crate::deploy_gate_toolchain::{
    build_from_sidecar, bytecode_digest, check_artifact_name, read_artifact, MedusaBudgetCheck,
    StoredReport, ToolchainGateRequest,
};
use crate::lanes::l2::hic::action::{ActionClass, ActionCost, ActionRequest, ActionScope, Harness};
use crate::node_mcp_tools::{ToolDef, ToolKind};

/// The sidecar's compile tool (citrate-agent-runtime `toolchain::FORGE_BUILD_TOOL`).
pub(crate) const FORGE_BUILD: &str = "forge_build";
pub(crate) const CONTRACT_COMPILE: &str = "contract_compile";
pub(crate) const DEPLOY_GATE_RUN: &str = "deploy_gate_run";

/// The largest artifact JSON read (the gate's own limit).
const MAX_ARTIFACT_BYTES: u64 = 32 * 1024 * 1024;
/// At most this many contracts are listed by one `contract_compile`.
const MAX_LISTED: usize = 20;

fn schema(props: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": props,
        "required": required,
        "additionalProperties": false,
    })
}

fn project_prop() -> Value {
    json!({"type": "string", "description": "Absolute path of the Foundry project folder (inside a folder the member granted)"})
}

fn compile_schema() -> Value {
    schema(
        json!({
            "project": project_prop(),
            "artifact": {"type": "string", "description": "optional: only this contract, as File.sol/Contract.json under out/"},
        }),
        &["project"],
    )
}

fn gate_schema() -> Value {
    schema(
        json!({
            "project": project_prop(),
            "artifact": {"type": "string", "description": "the contract to gate, as File.sol/Contract.json under out/ (from contract_compile)"},
            "constructor_args_hex": {"type": "string", "description": "optional 0x-prefixed ABI-encoded constructor arguments"},
        }),
        &["project", "artifact"],
    )
}

/// The catalog entries L1 includes in the node MCP server.
pub(crate) const TOOLS: &[ToolDef] = &[
    ToolDef { name: CONTRACT_COMPILE, title: "Read a contract build", kind: ToolKind::Read, input_schema: compile_schema,
        description: "List the contracts this session's latest forge_build of a project built, each with its bytecode digest and compiler settings. Run forge_build first. A contract changed on disk since that build is listed as not bound, never as built." },
    ToolDef { name: DEPLOY_GATE_RUN, title: "Run the deploy gate", kind: ToolKind::Action, input_schema: gate_schema,
        description: "Run the deploy gate for one compiled contract on this session's forge_test, slither_scan, aderyn_scan and medusa_fuzz reports (run them first), with the fork dry run on the Citrate-aware fork. Core parses every raw report itself. Returns the gate record: READY, or NOT READY naming each failing item. Nothing is signed or sent." },
];

/// Who is calling: from the session, never from the agent's arguments.
pub(crate) struct Caller<'a> {
    pub session_id: &'a str,
    pub agent_id: &'a str,
    pub harness: Harness,
    pub tainted: bool,
    /// From the session's launch record.
    pub in_sandbox: bool,
}

/// The HIC request for one call of `tool` on `project` (canonical), or `None` for a tool that is
/// not in this catalog.
pub(crate) fn hic_request(
    tool: &str,
    caller: &Caller<'_>,
    project: &Path,
) -> Option<ActionRequest> {
    let class = match tool {
        CONTRACT_COMPILE => ActionClass::FsRead,
        DEPLOY_GATE_RUN => ActionClass::ShellExec,
        _ => return None,
    };
    Some(ActionRequest {
        session_id: caller.session_id.to_string(),
        agent_id: caller.agent_id.to_string(),
        harness: caller.harness.clone(),
        class,
        scope: ActionScope {
            path: Some(project.to_path_buf()),
            tool: Some(tool.to_string()),
            ..Default::default()
        },
        cost: ActionCost {
            ops: 1,
            ..Default::default()
        },
        tainted: caller.tainted,
        in_sandbox: caller.in_sandbox,
        command_checked: false,
        summary: format!("{tool} in {}", project.display()),
    })
}

/// One contract the build produced, bound to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompiledContract {
    pub artifact: String,
    pub bytecode_sha256: String,
    pub compiler: CompilerSettings,
}

/// What `contract_compile` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompileResult {
    pub project: String,
    /// The project's sources as that build saw them (unchanged while it ran).
    pub sources_sha256: String,
    pub contracts: Vec<CompiledContract>,
    /// Built by that run, but the artifact on disk no longer matches it (or cannot be read).
    pub not_bound: Vec<String>,
    /// Artifacts not listed: a name that is not a plain `File.sol/Contract.json`, or past the cap.
    pub unlisted: usize,
}

/// A name safe to hand the model: a plain out/ path of identifier characters.
fn plain_name(name: &str) -> bool {
    check_artifact_name(name).is_ok()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./".contains(c))
}

/// The artifact `name` under `project/out/`, if it still holds the bytecode with `digest`.
fn read_bound(project: &Path, name: &str, digest: &str) -> Option<CompiledContract> {
    let path = project.join("out").join(name);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_ARTIFACT_BYTES {
        return None;
    }
    let json = std::fs::read_to_string(&path).ok()?;
    let (object, compiler) = read_artifact(&json).ok()?;
    let now = bytecode_digest(&object)?;
    (now == digest).then(|| CompiledContract {
        artifact: name.to_string(),
        bytecode_sha256: now,
        compiler,
    })
}

/// `contract_compile` over the session's reports for `project` (canonical and granted).
pub(crate) fn compile_result(
    reports: &[StoredReport],
    project: &Path,
    only: Option<&str>,
) -> Result<CompileResult, String> {
    if let Some(a) = only {
        check_artifact_name(a)?;
    }
    let p = project.to_string_lossy().into_owned();
    let last = reports
        .iter()
        .filter(|r| r.tool == FORGE_BUILD && r.project == p)
        .max_by_key(|r| r.seq)
        .ok_or("this session has no forge_build of that project; run forge_build first")?;
    if last.status != "completed" {
        return Err(format!(
            "the last forge_build did not complete ({}); run forge_build again",
            last.status
        ));
    }
    let gate = last
        .gate
        .as_ref()
        .ok_or("the last forge_build left no report; run forge_build again")?;
    let sources = gate
        .sources_sha256
        .clone()
        .ok_or("the sources changed while forge_build ran; run forge_build again")?;
    if gate.artifacts.is_empty() {
        return Err("the last forge_build built no contract (see its result)".into());
    }
    let mut out = CompileResult {
        project: p,
        sources_sha256: sources,
        contracts: Vec::new(),
        not_bound: Vec::new(),
        unlisted: 0,
    };
    for (name, digest) in &gate.artifacts {
        if only.is_some_and(|a| a != name) {
            continue;
        }
        if !plain_name(name) || out.contracts.len() + out.not_bound.len() >= MAX_LISTED {
            out.unlisted += 1;
            continue;
        }
        match read_bound(project, name, digest) {
            Some(c) => out.contracts.push(c),
            None => out.not_bound.push(name.clone()),
        }
    }
    match only {
        Some(a) if out.contracts.is_empty() && out.not_bound.is_empty() => Err(format!(
            "the last forge_build did not build {a}; run forge_build again"
        )),
        Some(a) if out.contracts.is_empty() => Err(format!(
            "{a} changed since the last forge_build; run forge_build again"
        )),
        _ => Ok(out),
    }
}

/// The gate request for a `deploy_gate_run` call. The fork step is always core's (`forkInCore`
/// by default): the arguments cannot carry a fork run of their own.
pub(crate) fn gate_request(session_id: &str, args: &Value) -> Result<ToolchainGateRequest, String> {
    let obj = args
        .as_object()
        .ok_or("the arguments must be a JSON object")?;
    if let Some(k) = obj
        .keys()
        .find(|k| !["project", "artifact", "constructor_args_hex"].contains(&k.as_str()))
    {
        return Err(format!("unknown argument {k}"));
    }
    let text = |k: &str| obj.get(k).and_then(Value::as_str);
    let project = text("project").ok_or("project is required")?;
    if !Path::new(project).is_absolute() {
        return Err("project must be an absolute path inside a granted folder".into());
    }
    let artifact = text("artifact").ok_or("artifact is required")?;
    check_artifact_name(artifact)?;
    let constructor_args_hex = match obj.get("constructor_args_hex") {
        None | Some(Value::Null) => None,
        Some(v) => Some(crate::node_mcp_tools::parse_data(
            v.as_str().ok_or("constructor_args_hex must be a string")?,
        )?),
    };
    Ok(ToolchainGateRequest {
        session_id: session_id.to_string(),
        project: project.to_string(),
        artifact: artifact.to_string(),
        constructor_args_hex,
        fork_dry_run: None,
        fork_in_core: None,
    })
}

/// `deploy_gate_run` once the project is canonical and granted: fetch the raw reports, bind them
/// to the artifact, evaluate (with the fork step in core; without `bin` the fork item fails as not
/// installed). The caller stores the record (`GateStore::record_and_revoke`).
pub(crate) fn run_gate(
    link: &dyn crate::web_signin::SidecarLink,
    req: &ToolchainGateRequest,
    project: &Path,
    tier: &str,
    budget: &citrate_templates::MedusaBudget,
    bin: Option<&Path>,
    now_ms: u64,
) -> Result<(GateRecord, Option<String>, MedusaBudgetCheck), String> {
    let (inputs, sources, medusa) = build_from_sidecar(link, req, project, tier, budget)?;
    let rec = crate::deploy_gate::evaluate_submission(
        &inputs,
        bin,
        crate::fork_dry_run::FORK_TIMEOUT,
        now_ms,
    )?;
    Ok((rec, sources, medusa))
}

/// The `contract_compile` arguments: an absolute project and, optionally, one artifact.
pub(crate) fn compile_args(args: &Value) -> Result<(String, Option<String>), String> {
    let obj = args
        .as_object()
        .ok_or("the arguments must be a JSON object")?;
    if let Some(k) = obj
        .keys()
        .find(|k| !["project", "artifact"].contains(&k.as_str()))
    {
        return Err(format!("unknown argument {k}"));
    }
    let project = obj
        .get("project")
        .and_then(Value::as_str)
        .ok_or("project is required")?;
    if !Path::new(project).is_absolute() {
        return Err("project must be an absolute path inside a granted folder".into());
    }
    let artifact = match obj.get("artifact") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let a = v.as_str().ok_or("artifact must be a string")?;
            check_artifact_name(a)?;
            Some(a.to_string())
        }
    };
    Ok((project.to_string(), artifact))
}

// Called by the app (L1 MCP gateway), never by a unit test.
#[cfg_attr(test, allow(dead_code))]
fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

/// One `contract_compile` call in the app (after the engine allowed it): the project must be
/// inside a folder the member granted for reading; the session's reports come over the sidecar
/// link.
// Called by the app (L1 MCP gateway), never by a unit test.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn contract_compile_for_app(
    app: &tauri::AppHandle,
    session_id: &str,
    args: &Value,
) -> Result<Value, String> {
    let (project, only) = compile_args(args)?;
    let store = crate::agent_grants::GrantStore::for_app(app)?;
    let project = crate::template_forge::require_grant(
        &store,
        Path::new(&project),
        crate::agent_grants::Access::Read,
        now_secs(),
    )?;
    let mgr = crate::hermes::manager(app)?;
    let reports = crate::deploy_gate_toolchain::fetch_reports(mgr, session_id, &project)?;
    let out = compile_result(&reports, &project, only.as_deref())?;
    serde_json::to_value(out).map_err(|e| e.to_string())
}

/// One `deploy_gate_run` call in the app (after the engine allowed it): the same submission as
/// the forge panel's `deploy_gate_submit_toolchain`, record stored.
// Called by the app (L1 MCP gateway), never by a unit test.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn deploy_gate_run_for_app(
    app: &tauri::AppHandle,
    session_id: &str,
    args: &Value,
) -> Result<Value, String> {
    let req = gate_request(session_id, args)?;
    let out = crate::deploy_gate_toolchain::submit_blocking(app, &req)?;
    serde_json::to_value(out).map_err(|e| e.to_string())
}
