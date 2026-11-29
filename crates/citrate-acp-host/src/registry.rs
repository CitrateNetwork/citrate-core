//! Agent specs and their pins (L1-WP03 step 2). A spec names the program Core runs and the file
//! whose sha256 must equal the reviewed pin; nothing is spawned until that check passes. A Node
//! agent's interpreter is pinned too (L1-WP13b): its command must be the pinned runtime, whose own
//! sha256 is checked at spawn.
//! Data source: `release/agents.lock.json` (WP13) rows, read by [`locked_launch`], and its
//! `runtimes` section, read by [`locked_runtime`].

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// What the host runs for one agent.
#[derive(Debug, Clone)]
pub struct AgentSpec {
    /// The `agents.lock.json` id (`codex`, `claude`, ...).
    pub id: String,
    /// The program, run with a cleared environment (the caller passes the whole env).
    pub command: PathBuf,
    pub args: Vec<String>,
    /// The file the pin covers: the native binary, or a Node agent's installed entry script.
    pub pinned_file: PathBuf,
    pub sha256: [u8; 32],
    /// The pinned interpreter that runs `pinned_file` (a Node agent), or `None` for a native agent,
    /// whose command must then be the pinned file itself.
    pub runtime: Option<RuntimePin>,
}

/// A file the launch runs or loads, with the sha256 it must have at spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedFile {
    pub path: PathBuf,
    pub sha256: [u8; 32],
}

/// A pinned interpreter: the launch's command must be this file, and it must hash to `sha256`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimePin {
    /// The lock's runtime id (`node`).
    pub id: String,
    pub path: PathBuf,
    pub sha256: [u8; 32],
    /// A script the runtime loads first (`--require <path>` before the entry script), pinned too:
    /// Core's Node preload that drops the home's global module folders.
    pub preload: Option<PinnedFile>,
}

/// A Node agent's entry script from its lock row: its path inside the installed package and the
/// sha256 of that file in the pinned package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedEntry {
    pub path: String,
    pub sha256: [u8; 32],
}

/// One runtime's pin for one platform, from the lock's `runtimes` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedRuntime {
    pub id: String,
    pub version: String,
    /// The interpreter's path inside its install folder (`bin/node`), plain components only.
    pub binary: String,
    /// The sha256 of that binary as extracted from the pinned artifact (not the archive's).
    pub sha256: [u8; 32],
}

/// The launch row of one locked agent: its command, arguments and fixed environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedLaunch {
    pub id: String,
    pub version: String,
    /// `native`, or the id of the lock runtime that runs the agent (`node`).
    pub runtime: String,
    pub cmd: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The entry script an interpreter runs (`entry` in the row), if the row names one.
    pub entry: Option<LockedEntry>,
}

/// A plain relative path (no root, `.` or `..`), as the lock writes paths inside a package.
fn plain_relative(p: &str) -> bool {
    !p.is_empty()
        && !p.contains('\\')
        && Path::new(p)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// `id`'s launch row in an `agents.lock.json` document; refused when the lock has no such row, or
/// when the row is malformed: a missing or empty `version`, `runtime` or `launch.cmd`, an `args` that is not
/// an array of strings, or an `env` that is not an object of string values. A malformed row never
/// becomes a different launch (for example one missing its mode argument).
pub fn locked_launch(lock_json: &str, id: &str) -> Result<LockedLaunch, String> {
    let lock: Value =
        serde_json::from_str(lock_json).map_err(|e| format!("agents.lock.json: {e}"))?;
    let row = lock["agents"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"].as_str() == Some(id)))
        .ok_or_else(|| format!("\"{id}\" is not in agents.lock.json"))?;
    let bad = |what: &str| format!("{id}: malformed lock row: {what}");
    let version = row["version"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| bad("no version"))?;
    let runtime = row["runtime"]
        .as_str()
        .filter(|r| !r.is_empty())
        .ok_or_else(|| bad("no runtime"))?;
    let launch = row["launch"]
        .as_object()
        .ok_or_else(|| bad("launch is not an object"))?;
    let cmd = launch
        .get("cmd")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
        .ok_or_else(|| format!("{id}: no launch.cmd"))?;
    let args = match launch.get("args") {
        None => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| x.as_str().map(String::from))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("launch.args holds a value that is not a string"))?,
        Some(_) => return Err(bad("launch.args is not an array")),
    };
    let env = match launch.get("env") {
        None => Vec::new(),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("launch.env holds a value that is not a string"))?,
        Some(_) => return Err(bad("launch.env is not an object")),
    };
    let entry = match row.get("entry") {
        None => None,
        Some(e) => {
            let path = e["path"]
                .as_str()
                .filter(|p| plain_relative(p))
                .ok_or_else(|| bad("entry.path is not a plain relative path"))?;
            let sha256 = e["sha256"]
                .as_str()
                .ok_or_else(|| bad("entry has no sha256"))
                .and_then(parse_sha256)?;
            Some(LockedEntry {
                path: path.to_string(),
                sha256,
            })
        }
    };
    Ok(LockedLaunch {
        id: id.to_string(),
        version: version.to_string(),
        runtime: runtime.to_string(),
        cmd: cmd.to_string(),
        args,
        env,
        entry,
    })
}

/// The lock's platform key for this build (`release/agents.lock.json` runtime artifact
/// `platform`), or `None` where no agent runtime is pinned.
pub fn host_platform() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("darwin-aarch64")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("darwin-x86_64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux-x86_64")
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        Some("linux-aarch64")
    } else {
        None
    }
}

/// Runtime `id`'s pin for `platform` (a lock platform key such as `linux-x86_64`), from the lock's
/// `runtimes` section; refused when there is no such runtime or platform row, or when its version,
/// binary path or `binary_sha256` is missing or malformed.
pub fn locked_runtime(lock_json: &str, id: &str, platform: &str) -> Result<LockedRuntime, String> {
    let lock: Value =
        serde_json::from_str(lock_json).map_err(|e| format!("agents.lock.json: {e}"))?;
    let row = lock["runtimes"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["id"].as_str() == Some(id)))
        .ok_or_else(|| format!("runtime \"{id}\" is not in agents.lock.json"))?;
    let bad = |what: &str| format!("runtime {id}: malformed lock row: {what}");
    let version = row["version"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| bad("no version"))?;
    let binary = row["binary"]
        .as_str()
        .filter(|b| plain_relative(b))
        .ok_or_else(|| bad("binary is not a plain relative path"))?;
    let art = row["artifacts"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["platform"].as_str() == Some(platform)))
        .ok_or_else(|| format!("runtime {id} {version} has no pin for {platform}"))?;
    let sha256 = art["binary_sha256"]
        .as_str()
        .ok_or_else(|| bad("no binary_sha256"))
        .and_then(parse_sha256)?;
    Ok(LockedRuntime {
        id: id.to_string(),
        version: version.to_string(),
        binary: binary.to_string(),
        sha256,
    })
}

/// The sha256 of a file, read in full.
pub fn sha256_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

/// A 64-hex sha256 as bytes.
pub fn parse_sha256(hex_str: &str) -> Result<[u8; 32], String> {
    let v = hex::decode(hex_str).map_err(|_| format!("not a sha256: {hex_str:?}"))?;
    v.try_into()
        .map_err(|_| format!("not a sha256: {hex_str:?}"))
}

/// A bare or relative command would be resolved through PATH or the spawn folder, not the file
/// the pin was checked against: refused.
fn check_absolute(spec: &AgentSpec) -> Result<(), String> {
    if spec.command.is_absolute() {
        return Ok(());
    }
    Err(format!(
        "{}: the agent command must be an absolute path, not {}; not started",
        spec.id,
        spec.command.display()
    ))
}

/// The file a launch actually runs that the pin must cover. A native agent (no runtime): the
/// command itself. An interpreter launch: the command must be the pinned runtime, followed by
/// `--require <preload>` when the runtime has a pinned preload, then (absolute) the pinned file.
/// The command must be absolute. Anything else is refused, so a valid pin for one file can never
/// vouch for a launch that runs another, and no interpreter named on the command line runs
/// unpinned. Not covered here: a native pinned file that is a `#!` script runs the interpreter its
/// first line names, which is not pinned; native agents ship as executables from their pinned
/// archives, and the installer (WP13) must refuse a script there.
pub fn check_binding(spec: &AgentSpec) -> Result<(), String> {
    check_absolute(spec)?;
    let canon = |p: &Path| std::fs::canonicalize(p).ok();
    let same = |a: &Path, b: &Path| canon(a).is_some() && canon(a) == canon(b);
    let Some(rt) = &spec.runtime else {
        if same(&spec.command, &spec.pinned_file) {
            return Ok(());
        }
        return Err(format!(
            "{}: the pin covers {}, but the launch runs {} with no pinned runtime; not started",
            spec.id,
            spec.pinned_file.display(),
            spec.command.display()
        ));
    };
    if !rt.path.is_absolute() || !same(&spec.command, &rt.path) {
        return Err(format!(
            "{}: the launch runs {}, not the pinned {} runtime {}; not started",
            spec.id,
            spec.command.display(),
            rt.id,
            rt.path.display()
        ));
    }
    let mut args = spec.args.iter().map(Path::new);
    if let Some(pre) = &rt.preload {
        let flag = args.next();
        let file = args.next();
        let bound = flag == Some(Path::new("--require"))
            && file.is_some_and(|f| f.is_absolute() && same(f, &pre.path));
        if !bound {
            return Err(format!(
                "{}: the {} runtime must load its pinned preload {} first; not started",
                spec.id,
                rt.id,
                pre.path.display()
            ));
        }
    }
    match args.next() {
        Some(first) if first.is_absolute() && same(first, &spec.pinned_file) => Ok(()),
        _ => Err(format!(
            "{}: the pin covers {}, but the {} runtime is not given it as its entry script; not started",
            spec.id,
            spec.pinned_file.display(),
            rt.id
        )),
    }
}

/// `path`'s sha256 must be `want`; the reason names both values.
fn check_hash(id: &str, what: &str, path: &Path, want: &[u8; 32]) -> Result<(), String> {
    let got = sha256_file(path)
        .map_err(|e| format!("{id}: cannot read {what} {}: {e}", path.display()))?;
    if &got != want {
        return Err(format!(
            "{id}: {what} {} has sha256 {}, which does not match the pinned {}; not started",
            path.display(),
            hex::encode(got),
            hex::encode(want)
        ));
    }
    Ok(())
}

/// Refuses unless `spec.pinned_file` hashes to `spec.sha256`, the runtime and its preload (if any)
/// hash to their pins, and the launch runs exactly those files ([`check_binding`]). Each reason names both values.
pub fn verify_pin(spec: &AgentSpec) -> Result<(), String> {
    check_absolute(spec)?;
    check_hash(&spec.id, "pinned file", &spec.pinned_file, &spec.sha256)?;
    if let Some(rt) = &spec.runtime {
        check_hash(
            &spec.id,
            &format!("{} runtime", rt.id),
            &rt.path,
            &rt.sha256,
        )?;
        if let Some(pre) = &rt.preload {
            check_hash(
                &spec.id,
                &format!("{} preload", rt.id),
                &pre.path,
                &pre.sha256,
            )?;
        }
    }
    check_binding(spec)
}
