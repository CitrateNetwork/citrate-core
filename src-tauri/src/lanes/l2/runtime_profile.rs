//! 0.6.3 (AUTONOMY-IMPL AI-2): runtime permission profiles (AUTONOMY-REVIEW spec Part 4).
//!
//! A **profile** is a named, versioned document per agent runtime (Codex, goose, Hermes, any
//! later one) that says what that runtime may do without asking. The member signs it once, on the
//! first use of the runtime; any later change is a new version signed the same way (owner D13: an
//! HIC-1 confirm bound to a one-shot id, recorded, anchored nightly). Core compiles the signed
//! profile into the runtime's launch configuration and into the answers it gives the runtime's
//! permission asks (AI-4, AI-5); this module is the store, the terms and their checks.
//!
//! **Data source (Rule 7):** `<app data>/agent/runtime-profiles.json`, owner-only, inside the
//! agent's default-deny list, sealed with an HMAC-SHA256 under a 32-byte key in the OS keyring
//! ([`MAC_ACCOUNT`]) with a committed generation ([`GEN_ACCOUNT`]), the envelope store's pattern
//! (`hic/envelope_store.rs`). Default terms are compiled here per runtime id, never read from the
//! runtime. Records go to core's HIC outbox.
//!
//! **Fail closed.** A file that cannot be read, is not sealed, does not verify, or is not the
//! latest committed generation holds NO profile: the runtime runs at HIC-1 (ask each time), and
//! the app can say why. A permission never widens on a read error.
//!
//! **Never in a profile:** a chain effect, a key operation, a change to grants or HIC level, a
//! push or pull request without asking (D12), Codex `agent-full-access` / `danger-full-access`,
//! goose `auto` or `smart_approve` (D4). A runtime outside the verified set may only hold the
//! "Ask each time" profile.
//!
//! **Audit.** Signing, changing and revoking are recorded as `hic.level_changed` (approved), the
//! kind core's outbox and the sidecar already accept, with one evidence reference whose kind is
//! `runtime_profile.signed`, `runtime_profile.changed` or `runtime_profile.revoked` and whose
//! digest is the terms hash. A dedicated `runtime_profile.*` record kind needs an L0 seam in core
//! and citrate-agent-runtime and is a follow-up. A sign-off whose record cannot be written is
//! refused; a revoke is never refused for its record (it only adds control).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::hic::action::{is_clean_absolute, is_inside};
use super::hic::envelope::{GrantedRoot, ENVELOPE_CLASSES};
use super::hic::store::ChangeRecorder;
use crate::ai::AiKeyring;
use crate::hic_records::{fit, HicEvent, HicEvidence};

/// The store's file inside `<app data>/agent`.
pub const PROFILES_FILE: &str = "runtime-profiles.json";
/// Keyring account for the seal key (hex of 32 random bytes).
pub const MAC_ACCOUNT: &str = "runtime-profiles-mac-v1";
/// Keyring account for the generation of the last saved document (decimal).
pub const GEN_ACCOUNT: &str = "runtime-profiles-gen-v1";
const SEALED_VERSION: u32 = 1;
const DOC_VERSION: u32 = 1;
/// At most this many versions are kept per runtime (the oldest go first; the record chain keeps
/// every one).
pub const MAX_VERSIONS: usize = 64;
/// At most this many runtimes hold a profile.
pub const MAX_RUNTIMES: usize = 32;
/// At most this many hosts in a network allowlist.
pub const MAX_HOSTS: usize = 64;
/// At most this many folders in a profile.
pub const MAX_FOLDERS: usize = 16;
/// How long a prepared sign-off can be confirmed (the level and envelope commands' window).
pub const CONFIRM_WINDOW_MS: u64 = super::hic::store::CONFIRM_WINDOW_SECS * 1000;
/// At most this many prepared sign-offs wait at once; the oldest goes first.
const MAX_PENDING: usize = 16;

/// The runtimes whose harness Core can hold to a profile above "Ask each time" in this build:
/// Codex and goose (their permission asks reach Core over ACP; AI-1 fixed their launch cells) and
/// Hermes (its own switches). Any other runtime is offered "Ask each time" only.
pub const AUTO_RUNTIMES: [&str; 3] = ["codex", "goose", "hermes"];

/// Codex "Coding in a repo": the package registries and GitHub download hosts (owner-approved
/// D11). `github.com` itself is left out on purpose, so a push still asks.
pub const CODEX_REGISTRY_HOSTS: [&str; 9] = [
    "codeload.github.com",
    "crates.io",
    "files.pythonhosted.org",
    "index.crates.io",
    "objects.githubusercontent.com",
    "proxy.golang.org",
    "pypi.org",
    "registry.npmjs.org",
    "static.crates.io",
];

/// What the runtime may do without asking.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProfileMode {
    /// HIC-1: every effect asks.
    AskEachTime,
    /// HIC-2 under an envelope compiled from this profile ("Auto for safe actions").
    AutoSafe,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FolderKind {
    /// No folder: nothing on disk without asking.
    None,
    /// The copy of the repo Core makes for each session (Codex).
    SessionWorktree,
    /// Folders the member granted for writing.
    Granted,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Folders {
    pub kind: FolderKind,
    /// Absolute, clean paths; only with `granted`.
    pub roots: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Commands {
    None,
    /// Builds, tests and local git in its folder.
    BuildTestGit,
    /// Any command in its folder.
    AnyInFolder,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NetworkKind {
    Off,
    Allowlist,
    Open,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Network {
    pub kind: NetworkKind,
    /// Lower-case host names; only with `allowlist`.
    pub hosts: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Installs {
    Ask,
    /// From the hosts in the network allowlist, into the runtime's folder.
    AllowlistedRegistries,
}

/// Pushes and pull requests always ask in 0.6.3 (D12): there is no other value.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GitRemote {
    Ask,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TurnLimit {
    Standard,
    /// Long commands up to an hour.
    Long,
}

/// The terms the member signs. Canonical form: lists sorted and without repeats
/// ([`ProfileTerms::normalized`]); the hash is SHA-256 of the canonical JSON.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileTerms {
    pub runtime_id: String,
    pub profile_id: String,
    pub mode: ProfileMode,
    pub folders: Folders,
    pub commands: Commands,
    pub network: Network,
    pub installs: Installs,
    pub git_remote: GitRemote,
    pub turn_limit: TurnLimit,
    /// Classes the member wants asked even where this profile would allow them (envelope wire
    /// names). The fixed list (signing, money, keys, grant and level changes) always asks and is
    /// never written here.
    pub still_asks: Vec<String>,
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    v
}

impl ProfileTerms {
    /// The canonical form: host names lower-cased, every list sorted and without repeats.
    pub fn normalized(&self) -> ProfileTerms {
        let mut t = self.clone();
        t.folders.roots = sorted(t.folders.roots);
        t.network.hosts = sorted(
            t.network
                .hosts
                .iter()
                .map(|h| h.trim().to_ascii_lowercase())
                .collect(),
        );
        t.still_asks = sorted(t.still_asks);
        t
    }

    /// `0x` and the SHA-256 of the canonical JSON.
    pub fn hash(&self) -> Result<String, String> {
        let body = serde_json::to_vec(&self.normalized()).map_err(|e| e.to_string())?;
        let mut h = Sha256::new();
        h.update(b"citrate-core/runtime-profile/v1\n");
        h.update(&body);
        Ok(format!("0x{}", hex::encode(h.finalize())))
    }
}

/// Whether `id` is an agents-lock runtime id shape (`[a-z0-9-]`, 1 to 32).
pub fn valid_runtime_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Whether this build offers `runtime_id` more than "Ask each time".
pub fn offers_auto(runtime_id: &str) -> bool {
    AUTO_RUNTIMES.contains(&runtime_id)
}

/// The profile id of each runtime's default, and of "Ask each time".
pub fn default_profile_id(runtime_id: &str) -> &'static str {
    match runtime_id {
        "codex" => "coding-in-a-repo",
        "goose" => "long-tasks",
        "hermes" => "everyday-and-projects",
        _ => ASK_EACH_TIME_ID,
    }
}

pub const ASK_EACH_TIME_ID: &str = "ask-each-time";

/// "Ask each time" for `runtime_id`: every effect asks.
pub fn ask_each_time(runtime_id: &str) -> ProfileTerms {
    ProfileTerms {
        runtime_id: runtime_id.to_string(),
        profile_id: ASK_EACH_TIME_ID.to_string(),
        mode: ProfileMode::AskEachTime,
        folders: Folders {
            kind: FolderKind::None,
            roots: vec![],
        },
        commands: Commands::None,
        network: Network {
            kind: NetworkKind::Off,
            hosts: vec![],
        },
        installs: Installs::Ask,
        git_remote: GitRemote::Ask,
        turn_limit: TurnLimit::Standard,
        still_asks: vec![],
    }
}

/// The default profile Core offers on first use (spec 4.4). goose's and Hermes's folders are the
/// member's to pick (`roots`): goose one work folder, Hermes the projects root; the sign-off
/// screen fills them before prepare. Any runtime outside [`AUTO_RUNTIMES`] gets "Ask each time".
pub fn default_terms(runtime_id: &str, roots: &[String]) -> ProfileTerms {
    let mut t = ask_each_time(runtime_id);
    if !offers_auto(runtime_id) {
        return t;
    }
    t.profile_id = default_profile_id(runtime_id).to_string();
    t.mode = ProfileMode::AutoSafe;
    match runtime_id {
        "codex" => {
            t.folders.kind = FolderKind::SessionWorktree;
            t.commands = Commands::AnyInFolder;
            t.network = Network {
                kind: NetworkKind::Allowlist,
                hosts: CODEX_REGISTRY_HOSTS.iter().map(|h| h.to_string()).collect(),
            };
            t.installs = Installs::AllowlistedRegistries;
            t.turn_limit = TurnLimit::Long;
        }
        "goose" => {
            t.folders = Folders {
                kind: FolderKind::Granted,
                roots: roots.to_vec(),
            };
            t.commands = Commands::AnyInFolder;
            t.network.kind = NetworkKind::Open;
            t.turn_limit = TurnLimit::Long;
        }
        _ => {
            // Hermes: build, test and local git through its per-project opt-ins; web search and
            // page reading on; installs ask (no egress proxy yet).
            t.folders = Folders {
                kind: FolderKind::Granted,
                roots: roots.to_vec(),
            };
            t.commands = Commands::BuildTestGit;
            t.network.kind = NetworkKind::Open;
        }
    }
    t.normalized()
}

fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.contains('.')
        && !h.starts_with(['.', '-'])
        && !h.ends_with(['.', '-'])
        && !h.contains("..")
        && h.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}

/// Checks the terms (already [`normalized`](ProfileTerms::normalized)) against what this build
/// offers and the member's write grants of now. Refuses: a runtime id of the wrong shape; a mode
/// above "Ask each time" for a runtime outside [`AUTO_RUNTIMES`] or with a profile id that is not
/// the runtime's; a Codex profile whose folder is not the session worktree; a granted folder that
/// is not absolute and clean or not inside an active write grant; a folder kind and root list that
/// do not agree; a host that is not a lower-case DNS name, or hosts with a network kind other than
/// the allowlist; installs from registries with no allowlist; an unknown or repeated still-asks
/// class; anything but "Ask each time" with no folder.
pub fn validate(t: &ProfileTerms, grants: &[GrantedRoot]) -> Result<(), String> {
    validate_shape(t)?;
    for r in &t.folders.roots {
        if !grants
            .iter()
            .any(|g| g.write && is_inside(&g.root, Path::new(r), false))
        {
            return Err(format!(
                "{r} is not inside a folder you granted for writing"
            ));
        }
    }
    Ok(())
}

/// [`validate`] without the grant check: what this build allows at all for the runtime. Run again
/// on every profile Core loads (review of #1874), so a profile that verifies but was never one
/// this build would sign (a forged seal, a replaced keyring item) is treated as no profile. The
/// per-runtime ceiling is the runtime's default profile: no field may give more than it does
/// (owner D1 and D12 are not expressible at all: push and pull requests only ask, and no field
/// names signing, money, keys or the agent's own permissions).
pub fn validate_shape(t: &ProfileTerms) -> Result<(), String> {
    if !valid_runtime_id(&t.runtime_id) {
        return Err("not a runtime id".into());
    }
    let auto = t.mode == ProfileMode::AutoSafe;
    if auto && !offers_auto(&t.runtime_id) {
        return Err(format!(
            "{} is offered only \"Ask each time\" in this version of Citrate Core",
            t.runtime_id
        ));
    }
    let want_id = if auto {
        default_profile_id(&t.runtime_id)
    } else {
        ASK_EACH_TIME_ID
    };
    if t.profile_id != want_id {
        return Err(format!(
            "{} is not a profile of {}",
            t.profile_id, t.runtime_id
        ));
    }
    if !auto && *t != ask_each_time(&t.runtime_id) {
        return Err("\"Ask each time\" has no folders, commands, network or installs".into());
    }
    match t.folders.kind {
        FolderKind::None | FolderKind::SessionWorktree if !t.folders.roots.is_empty() => {
            return Err("only granted folders list roots".into())
        }
        FolderKind::Granted if t.folders.roots.is_empty() => {
            return Err("pick at least one folder".into())
        }
        _ => {}
    }
    if t.folders.roots.len() > MAX_FOLDERS {
        return Err(format!("at most {MAX_FOLDERS} folders"));
    }
    if auto {
        match (t.runtime_id.as_str(), t.folders.kind) {
            ("codex", FolderKind::SessionWorktree) => {}
            ("codex", _) => {
                return Err("Codex works only in the copy of the repo Core makes".into())
            }
            (_, FolderKind::Granted) => {}
            _ => return Err("pick the folder it works in".into()),
        }
    }
    for r in &t.folders.roots {
        if !is_clean_absolute(Path::new(r)) {
            return Err(format!("{r} is not an absolute path without '..'"));
        }
    }
    match t.network.kind {
        NetworkKind::Allowlist if t.network.hosts.is_empty() => {
            return Err("an allowlist names at least one site".into())
        }
        NetworkKind::Off | NetworkKind::Open if !t.network.hosts.is_empty() => {
            return Err("only an allowlist names sites".into())
        }
        _ => {}
    }
    if t.network.hosts.len() > MAX_HOSTS {
        return Err(format!("at most {MAX_HOSTS} sites"));
    }
    if let Some(h) = t.network.hosts.iter().find(|h| !valid_host(h)) {
        return Err(format!("{h:?} is not a site name"));
    }
    if t.installs == Installs::AllowlistedRegistries && t.network.kind != NetworkKind::Allowlist {
        return Err("installs from registries need the sites listed".into());
    }
    for c in &t.still_asks {
        if !ENVELOPE_CLASSES.iter().any(|(n, _)| n == c) {
            return Err(format!("{c:?} is not an action Core can hold back"));
        }
    }
    if auto {
        let mut ceiling = default_terms(&t.runtime_id, &t.folders.roots);
        ceiling.still_asks = t.still_asks.clone();
        if changes(Some(&ceiling), t).1 {
            return Err(format!(
                "this gives {} more than this version of Citrate Core allows",
                t.runtime_id
            ));
        }
    }
    Ok(())
}

fn mode_rank(m: ProfileMode) -> u8 {
    match m {
        ProfileMode::AskEachTime => 0,
        ProfileMode::AutoSafe => 1,
    }
}

fn commands_rank(c: Commands) -> u8 {
    match c {
        Commands::None => 0,
        Commands::BuildTestGit => 1,
        Commands::AnyInFolder => 2,
    }
}

fn describe_mode(m: ProfileMode) -> &'static str {
    match m {
        ProfileMode::AskEachTime => "asks you before each action",
        ProfileMode::AutoSafe => "acts without asking inside these limits",
    }
}

fn describe_folders(f: &Folders) -> String {
    match f.kind {
        FolderKind::None => "no folder".into(),
        FolderKind::SessionWorktree => {
            "only the copy of the repo Core makes for each session".into()
        }
        FolderKind::Granted => format!("only in {}", f.roots.join(", ")),
    }
}

/// What a commands setting does for `runtime_id` on this build (review of #1875: only what holds).
fn describe_commands(c: Commands, runtime_id: &str) -> &'static str {
    match (c, runtime_id) {
        (Commands::None, _) => "runs no command without asking",
        (Commands::BuildTestGit, _) => {
            "asks before every command on this version, builds, tests and local commits included"
        }
        (Commands::AnyInFolder, "goose") => {
            "runs any command in its folder without asking; commands are not sandboxed and can reach outside the folder"
        }
        (Commands::AnyInFolder, _) => {
            "runs commands that change nothing in its sandbox; a command that changes files, and every commit, asks on this version"
        }
    }
}

fn describe_network(n: &Network) -> String {
    match n.kind {
        NetworkKind::Off => "no internet without asking".into(),
        NetworkKind::Allowlist => format!("listed sites only ({})", n.hosts.join(", ")),
        NetworkKind::Open => "any website".into(),
    }
}

fn describe_installs(i: Installs) -> &'static str {
    match i {
        Installs::Ask => "asks before it installs packages",
        Installs::AllowlistedRegistries => "installs packages from the listed sites",
    }
}

fn describe_turns(t: TurnLimit) -> &'static str {
    match t {
        TurnLimit::Standard => "commands stop after 10 minutes",
        TurnLimit::Long => "long commands can run for up to an hour",
    }
}

/// What a change does, in plain language ("Before: ... Now: ..."), and whether it gives the
/// runtime more freedom anywhere. With no profile before, every field is listed as new and any
/// field above "Ask each time" widens.
pub fn changes(before: Option<&ProfileTerms>, after: &ProfileTerms) -> (Vec<String>, bool) {
    let base = ask_each_time(&after.runtime_id);
    let b = before.unwrap_or(&base);
    let mut out = Vec::new();
    let mut widens = false;
    let mut line = |label: &str, old: String, new: String, wider: bool| {
        if old != new || before.is_none() {
            out.push(if before.is_none() {
                format!("{label}: {new}.")
            } else {
                format!("{label}. Before: {old}. Now: {new}.")
            });
        }
        widens |= wider;
    };
    line(
        "How it works",
        describe_mode(b.mode).into(),
        describe_mode(after.mode).into(),
        mode_rank(after.mode) > mode_rank(b.mode),
    );
    let folder_wider = match (b.folders.kind, after.folders.kind) {
        (FolderKind::None, FolderKind::None) => false,
        (FolderKind::None, _) => true,
        (FolderKind::SessionWorktree, FolderKind::SessionWorktree) => false,
        (FolderKind::Granted, FolderKind::Granted) => after.folders.roots.iter().any(|r| {
            !b.folders
                .roots
                .iter()
                .any(|o| is_inside(Path::new(o), Path::new(r), false))
        }),
        (_, FolderKind::None) => false,
        _ => true,
    };
    line(
        "Folders",
        describe_folders(&b.folders),
        describe_folders(&after.folders),
        folder_wider,
    );
    line(
        "Commands",
        describe_commands(b.commands, &after.runtime_id).into(),
        describe_commands(after.commands, &after.runtime_id).into(),
        commands_rank(after.commands) > commands_rank(b.commands),
    );
    let net_wider = match (b.network.kind, after.network.kind) {
        (_, NetworkKind::Off) => false,
        (NetworkKind::Open, _) => false,
        (_, NetworkKind::Open) => true,
        (NetworkKind::Off, NetworkKind::Allowlist) => true,
        (NetworkKind::Allowlist, NetworkKind::Allowlist) => after
            .network
            .hosts
            .iter()
            .any(|h| !b.network.hosts.contains(h)),
    };
    line(
        "Internet",
        describe_network(&b.network),
        describe_network(&after.network),
        net_wider,
    );
    line(
        "Installs",
        describe_installs(b.installs).into(),
        describe_installs(after.installs).into(),
        b.installs == Installs::Ask && after.installs != Installs::Ask,
    );
    line(
        "Push and pull requests",
        "asks before every push and pull request".into(),
        "asks before every push and pull request".into(),
        false,
    );
    line(
        "Long commands",
        describe_turns(b.turn_limit).into(),
        describe_turns(after.turn_limit).into(),
        b.turn_limit == TurnLimit::Standard && after.turn_limit == TurnLimit::Long,
    );
    let dropped: Vec<&String> = b
        .still_asks
        .iter()
        .filter(|c| !after.still_asks.contains(c))
        .collect();
    if !dropped.is_empty() || b.still_asks != after.still_asks {
        out.push(format!(
            "Also asks before: {}.",
            if after.still_asks.is_empty() {
                "nothing extra".to_string()
            } else {
                after.still_asks.join(", ")
            }
        ));
    }
    widens |= !dropped.is_empty();
    out.push(always_asks(&after.runtime_id).into());
    (out, widens)
}

/// The closing line of the sign-off list, per runtime (review of #1874 and #1875: goose's
/// unsandboxed commands are not bound by the always-asks list, so it does not promise that).
fn always_asks(runtime_id: &str) -> &'static str {
    if runtime_id == "goose" {
        "Always asks you: Core never signs, spends or sends SALT for goose. Commands Core recognises as pushing, opening a pull request, publishing, sending, signing, or touching keys or settings ask you; this check is best effort, and other commands run without asking."
    } else {
        "Always asks you: signing, spending or sending SALT, your keys, and any change to its own permissions."
    }
}

/// One signed version.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileVersion {
    pub version: u32,
    pub terms: ProfileTerms,
    pub terms_hash: String,
    pub signed_at_ms: u64,
    /// The member's wallet address (lower case), or `local-member` before a wallet exists.
    pub signed_by: String,
    /// This device's id (`provisioning::device_id`'s form), or `unknown-device`.
    pub device_id: String,
    /// The terms hash of the version this one replaces.
    pub supersedes: Option<String>,
    /// Set when the member revoked this profile: the runtime asks each time again.
    pub revoked_at_ms: Option<u64>,
    /// Saved but not yet recorded (the first phase of a sign-off): never in force.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProfileDoc {
    version: u32,
    generation: u64,
    runtimes: BTreeMap<String, Vec<ProfileVersion>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sealed {
    v: u32,
    doc: String,
    mac: String,
}

type Mac = hmac::Hmac<sha2::Sha256>;

fn mac(key: &[u8], body: &str) -> Option<Mac> {
    use hmac::Mac as _;
    let mut m = <Mac as hmac::Mac>::new_from_slice(key).ok()?;
    m.update(body.as_bytes());
    Some(m)
}

fn check_doc(doc: &ProfileDoc) -> Result<(), String> {
    if doc.version != DOC_VERSION || doc.runtimes.len() > MAX_RUNTIMES {
        return Err("unknown version or too many runtimes".into());
    }
    for (rt, versions) in &doc.runtimes {
        if !valid_runtime_id(rt) || versions.len() > MAX_VERSIONS {
            return Err(format!("{rt}: malformed"));
        }
        for v in versions {
            if v.terms.runtime_id != *rt || v.terms.hash()? != v.terms_hash {
                return Err(format!(
                    "{rt} v{}: the terms do not match their hash",
                    v.version
                ));
            }
        }
    }
    Ok(())
}

fn write_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub(crate) type WriteFn = fn(&Path, &[u8]) -> std::io::Result<()>;

fn atomic_write(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let staged = crate::atomic_file::stage_secret(file, bytes)?;
    crate::atomic_file::commit_staged(&staged, file)
}

/// What the store says about one runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileRead {
    /// No profile signed (or the last one was revoked): ask each time.
    None,
    /// Boxed: a version is far larger than the other variants (clippy `large_enum_variant`).
    Signed(Box<ProfileVersion>),
    /// The store does not verify: ask each time, and say why.
    Unreadable(String),
}

impl ProfileRead {
    /// The signed version in force, if any.
    pub fn signed(&self) -> Option<&ProfileVersion> {
        match self {
            ProfileRead::Signed(v) => Some(v),
            _ => None,
        }
    }
}

/// Who signs: the member's wallet address and this device's id, read by the IPC layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    pub member: String,
    pub device: String,
}

/// The sealed profile store.
#[derive(Clone)]
pub struct ProfileStore {
    dir: PathBuf,
    key: Option<Arc<Zeroizing<Vec<u8>>>>,
    keyring: Arc<dyn AiKeyring>,
    write: WriteFn,
    /// Where a loaded profile Core refuses is reported (the HIC outbox in the app).
    rejections: Option<Arc<dyn ChangeRecorder + Send + Sync>>,
}

impl ProfileStore {
    /// A store in `dir` (`<app data>/agent`) with its seal key from `keyring`, made on first use.
    /// A keyring that cannot be read or written gives a store with no key (fails closed).
    pub fn open(dir: impl Into<PathBuf>, keyring: Arc<dyn AiKeyring>) -> Self {
        let _w = write_lock();
        let key = match keyring.get(MAC_ACCOUNT) {
            Ok(Some(h)) => {
                let h = Zeroizing::new(h);
                let k = Zeroizing::new(hex::decode(h.trim()).unwrap_or_default());
                (k.len() == 32).then_some(k)
            }
            Ok(None) => {
                let k = Zeroizing::new(rand::random::<[u8; 32]>().to_vec());
                let h = Zeroizing::new(hex::encode(k.as_slice()));
                keyring.set(MAC_ACCOUNT, &h).ok().map(|()| k)
            }
            Err(_) => None,
        };
        ProfileStore {
            dir: dir.into(),
            key: key.map(Arc::new),
            keyring,
            write: atomic_write,
            rejections: None,
        }
    }

    /// The same store writing through `write` (tests drive disk failures with it).
    #[cfg(test)]
    pub(crate) fn with_write(mut self, write: WriteFn) -> Self {
        self.write = write;
        self
    }

    pub fn file(&self) -> PathBuf {
        self.dir.join(PROFILES_FILE)
    }

    /// Whether the store holds its seal key (a store opened while the keyring was down has none).
    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    fn committed(&self) -> Result<u64, String> {
        let down = || "the OS keyring is unavailable, so no profile is in force".to_string();
        match self.keyring.get(GEN_ACCOUNT).map_err(|_| down())? {
            None => Ok(0),
            Some(g) => g
                .trim()
                .parse()
                .map_err(|_| "the runtime profiles generation is damaged".to_string()),
        }
    }

    fn load(&self) -> Result<ProfileDoc, String> {
        use hmac::Mac as _;
        let key = self
            .key
            .as_ref()
            .ok_or("the OS keyring is unavailable, so no profile is in force")?;
        let committed = self.committed()?;
        let bytes = match std::fs::read(self.file()) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ProfileDoc {
                    version: DOC_VERSION,
                    generation: committed,
                    runtimes: BTreeMap::new(),
                })
            }
            Err(_) => return Err("the saved runtime profiles could not be read".into()),
        };
        let bad = || "the saved runtime profiles do not verify".to_string();
        let sealed: Sealed = serde_json::from_slice(&bytes).map_err(|_| bad())?;
        let tag = hex::decode(&sealed.mac).map_err(|_| bad())?;
        let m = mac(key, &sealed.doc).ok_or_else(bad)?;
        if sealed.v != SEALED_VERSION || m.verify_slice(&tag).is_err() {
            return Err(bad());
        }
        let doc: ProfileDoc = serde_json::from_str(&sealed.doc).map_err(|_| bad())?;
        check_doc(&doc).map_err(|e| format!("{} ({e})", bad()))?;
        if doc.generation != committed {
            return Err(format!("{} (not the latest saved state)", bad()));
        }
        Ok(doc)
    }

    fn save(&self, doc: &ProfileDoc) -> Result<(), String> {
        use hmac::Mac as _;
        let key = self.key.as_ref().ok_or("the OS keyring is unavailable")?;
        let next = self
            .committed()?
            .checked_add(1)
            .ok_or("the runtime profiles generation is exhausted")?;
        let doc = ProfileDoc {
            generation: next,
            ..doc.clone()
        };
        check_doc(&doc)?;
        let body = serde_json::to_string(&doc).map_err(|e| e.to_string())?;
        let tag = mac(key, &body).ok_or("seal")?.finalize().into_bytes();
        let sealed = serde_json::to_vec(&Sealed {
            v: SEALED_VERSION,
            doc: body,
            mac: hex::encode(tag),
        })
        .map_err(|e| e.to_string())?;
        (self.write)(&self.file(), &sealed)
            .map_err(|_| "cannot write the runtime profiles".to_string())?;
        self.keyring
            .set(GEN_ACCOUNT, &next.to_string())
            .map_err(|_| {
                "cannot commit the runtime profiles to the OS keyring, so none is in force".into()
            })
    }

    /// The profile in force for `runtime_id`.
    pub fn current(&self, runtime_id: &str) -> ProfileRead {
        let read = {
            let _w = write_lock();
            match self.load() {
                Err(e) => ProfileRead::Unreadable(e),
                Ok(doc) => match live(&doc, runtime_id) {
                    Some(v) => ProfileRead::Signed(Box::new(v.clone())),
                    None => ProfileRead::None,
                },
            }
        };
        // Review of #1874: a profile that verifies is still checked against what this build would
        // sign. One that is not fails closed to "ask each time", with an audit record.
        match read {
            ProfileRead::Signed(v) => match validate_shape(&v.terms) {
                Ok(()) => ProfileRead::Signed(v),
                Err(e) => {
                    self.report_rejected(&v, &e);
                    ProfileRead::Unreadable(format!(
                        "the saved profile for {runtime_id} is outside what this version of \
                         Citrate Core allows ({e}), so it asks you each time"
                    ))
                }
            },
            other => other,
        }
    }

    /// A store that reports a loaded profile it refuses to `rec` (once per terms hash per run).
    pub fn with_rejection_recorder(mut self, rec: Arc<dyn ChangeRecorder + Send + Sync>) -> Self {
        self.rejections = Some(rec);
        self
    }

    fn report_rejected(&self, v: &ProfileVersion, why: &str) {
        static SEEN: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
        let Some(rec) = self.rejections.as_ref() else {
            return;
        };
        let first = SEEN
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(format!("{}|{}", self.file().display(), v.terms_hash));
        if first {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            // A record that cannot be written changes nothing: the profile is refused either way.
            let _ = rec.record(rejected_event(v, why), now);
        }
    }

    /// Every recorded version of `runtime_id`, oldest first (pending ones left out).
    pub fn history(&self, runtime_id: &str) -> Result<Vec<ProfileVersion>, String> {
        let _w = write_lock();
        let doc = self.load()?;
        Ok(doc
            .runtimes
            .get(runtime_id)
            .map(|v| v.iter().filter(|x| !x.pending).cloned().collect())
            .unwrap_or_default())
    }

    /// Sign `terms` as the next version of their runtime. `base` is the terms hash the member saw
    /// as current when the sign-off was prepared (`None`: none): if another version was signed in
    /// between, this one is refused. Two-phase, the envelope store's pattern: saved as pending,
    /// recorded, then made live; a record that fails puts the previous state back, so nothing
    /// takes effect unrecorded.
    pub fn sign_off(
        &self,
        terms: &ProfileTerms,
        base: Option<&str>,
        grants: &[GrantedRoot],
        signer: &Signer,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<ProfileVersion, String> {
        let terms = terms.normalized();
        validate(&terms, grants)?;
        let hash = terms.hash()?;
        let _w = write_lock();
        // No key or no readable generation: nothing can be sealed, and a file that only failed
        // for that reason is not damaged, so it is left where it is.
        if self.key.is_none() {
            return Err("the OS keyring is unavailable, so nothing was signed".into());
        }
        self.committed()?;
        let before = match self.load() {
            Ok(d) => Some(d),
            Err(e) if self.file().exists() => {
                // A damaged file is kept aside, never trusted and never silently replaced.
                let aside = self.dir.join(format!("{PROFILES_FILE}.corrupt-{now_ms}"));
                std::fs::rename(self.file(), &aside).map_err(|_| {
                    format!("{e}; it could not be set aside, so nothing was signed")
                })?;
                None
            }
            Err(e) => return Err(e),
        };
        let mut doc = before.clone().unwrap_or(ProfileDoc {
            version: DOC_VERSION,
            generation: 0,
            runtimes: BTreeMap::new(),
        });
        let current = live(&doc, &terms.runtime_id).map(|v| v.terms_hash.clone());
        if current.as_deref() != base {
            return Err(
                "the profile changed since this sign-off was prepared; open it again".into(),
            );
        }
        let list = doc.runtimes.entry(terms.runtime_id.clone()).or_default();
        list.retain(|v| !v.pending);
        let version = list.last().map_or(1, |v| v.version.saturating_add(1));
        let entry = ProfileVersion {
            version,
            terms: terms.clone(),
            terms_hash: hash.clone(),
            signed_at_ms: now_ms,
            signed_by: fit(&signer.member, 80),
            device_id: fit(&signer.device, 80),
            supersedes: current.clone(),
            revoked_at_ms: None,
            pending: true,
        };
        list.push(entry.clone());
        while list.len() > MAX_VERSIONS {
            list.remove(0);
        }
        if doc.runtimes.len() > MAX_RUNTIMES {
            return Err(format!("at most {MAX_RUNTIMES} runtimes hold a profile"));
        }
        self.save(&doc)?;
        let action = if current.is_some() {
            "runtime_profile.changed"
        } else {
            "runtime_profile.signed"
        };
        let ev = profile_event(&entry, action, signer, current.as_deref());
        if let Err(e) = rec.record(ev, now_ms) {
            let _ = self.put_back(before.as_ref());
            return Err(format!(
                "the sign-off could not be recorded, so it did not take effect: {e}"
            ));
        }
        if let Some(v) = doc
            .runtimes
            .get_mut(&terms.runtime_id)
            .and_then(|l| l.iter_mut().find(|v| v.pending))
        {
            v.pending = false;
        }
        self.save(&doc)?;
        Ok(ProfileVersion {
            pending: false,
            ..entry
        })
    }

    /// Revoke the profile in force: the runtime asks each time again at once. Never refused for
    /// its record (it only adds control); a record that fails is reported in the result.
    pub fn revoke(
        &self,
        runtime_id: &str,
        signer: &Signer,
        now_ms: u64,
        rec: &dyn ChangeRecorder,
    ) -> Result<Option<String>, String> {
        let _w = write_lock();
        let mut doc = self.load()?;
        let Some(v) = doc
            .runtimes
            .get_mut(runtime_id)
            .and_then(|l| l.iter_mut().rev().find(|v| !v.pending))
        else {
            return Ok(None);
        };
        if v.revoked_at_ms.is_some() {
            return Ok(None);
        }
        v.revoked_at_ms = Some(now_ms);
        let ev = profile_event(v, "runtime_profile.revoked", signer, None);
        self.save(&doc)?;
        Ok(rec.record(ev, now_ms).err())
    }

    fn put_back(&self, before: Option<&ProfileDoc>) -> Result<(), String> {
        match before {
            Some(doc) => self.save(doc),
            None => match std::fs::remove_file(self.file()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err("cannot put the runtime profiles back".into())
                }
                _ => Ok(()),
            },
        }
    }
}

/// The latest recorded, unrevoked version of `runtime_id`.
fn live<'a>(doc: &'a ProfileDoc, runtime_id: &str) -> Option<&'a ProfileVersion> {
    doc.runtimes
        .get(runtime_id)?
        .iter()
        .rev()
        .find(|v| !v.pending)
        .filter(|v| v.revoked_at_ms.is_none())
}

/// The audit record for a loaded profile Core refuses (it acts as if none were signed).
fn rejected_event(v: &ProfileVersion, why: &str) -> HicEvent {
    HicEvent {
        kind: "hic.decision".into(),
        decision: "denied".into(),
        subject: fit(
            &format!(
                "runtime profile {} v{} refused at load",
                v.terms.runtime_id, v.version
            ),
            300,
        ),
        reason: fit(
            &format!(
                "the saved profile is outside what this version of Citrate Core allows ({why}); \
                 the runtime asks the member each time"
            ),
            400,
        ),
        outcome: None,
        outcome_detail: None,
        evidence: vec![HicEvidence {
            kind: "runtime_profile.rejected".into(),
            uri: fit(
                &format!(
                    "citrate-core://runtime-profile/{}/v{}",
                    v.terms.runtime_id, v.version
                ),
                300,
            ),
            digest: Some(v.terms_hash.clone()),
        }],
    }
}

fn profile_event(
    v: &ProfileVersion,
    action: &str,
    signer: &Signer,
    previous: Option<&str>,
) -> HicEvent {
    let what = match action {
        "runtime_profile.revoked" => "revoked",
        "runtime_profile.changed" => "signed a new version of",
        _ => "signed",
    };
    HicEvent {
        kind: "hic.level_changed".into(),
        decision: "approved".into(),
        subject: fit(
            &format!(
                "runtime profile {} v{} ({}, {})",
                v.terms.runtime_id,
                v.version,
                v.terms.profile_id,
                match v.terms.mode {
                    ProfileMode::AskEachTime => "ask each time",
                    ProfileMode::AutoSafe => "auto for safe actions",
                }
            ),
            300,
        ),
        reason: fit(
            &format!(
                "the member {what} it (HIC-1 confirm) as {} on {}{}",
                signer.member,
                signer.device,
                previous
                    .map(|p| format!("; replaces {p}"))
                    .unwrap_or_default()
            ),
            400,
        ),
        outcome: Some("completed".into()),
        outcome_detail: Some("saved to the runtime profiles".into()),
        evidence: vec![HicEvidence {
            kind: action.to_string(),
            uri: fit(
                &format!(
                    "citrate-core://runtime-profile/{}/v{}",
                    v.terms.runtime_id, v.version
                ),
                300,
            ),
            digest: Some(v.terms_hash.clone()),
        }],
    }
}

// ---------------------------------------------------------------------------------------------
// AI-4: the signed profile as the engine reads it, for ACP sessions.
// ---------------------------------------------------------------------------------------------

/// Envelope ids compiled from a runtime profile start with this.
pub const PROFILE_ENVELOPE_PREFIX: &str = "profile-";

/// The folders a signed "Auto for safe actions" profile reaches now, or `None`: Codex the
/// session's worktree (no worktree, nothing); goose and Hermes the signed folders still inside an
/// active write grant. `None` too for "Ask each time", a revoked version, or terms this build
/// would not sign. Full autonomy (AI-7) reaches exactly these folders and never more.
pub fn profile_roots(
    v: &ProfileVersion,
    worktree: Option<&Path>,
    grants: &[GrantedRoot],
) -> Option<Vec<PathBuf>> {
    let t = &v.terms;
    // Review of #1878: the loaded terms are checked again against what this build would sign.
    if t.mode != ProfileMode::AutoSafe || v.revoked_at_ms.is_some() || validate_shape(t).is_err() {
        return None;
    }
    let roots: Vec<PathBuf> = match t.folders.kind {
        FolderKind::SessionWorktree => vec![worktree?.to_path_buf()],
        // Review of #1878: a profile never widens a grant (spec 3.4). Only the signed folders
        // still inside an active write grant of now are in scope; a revoked grant stops writes.
        FolderKind::Granted => t
            .folders
            .roots
            .iter()
            .map(PathBuf::from)
            .filter(|r| {
                grants
                    .iter()
                    .any(|g| g.write && is_inside(&g.root, r, false))
            })
            .collect(),
        FolderKind::None => return None,
    };
    if roots.is_empty() || roots.iter().any(|r| !is_clean_absolute(r)) {
        return None;
    }
    Some(roots)
}
/// Operations one session may run under its profile before every effect asks again.
pub const SESSION_MAX_OPS: u32 = 10_000;

/// The per-session envelope a signed "Auto for safe actions" profile gives an ACP session of its
/// runtime, or `None` (ask each time). Scope: Codex the session's worktree (no worktree, no
/// envelope); goose and Hermes the profile's folders. Classes: file writes everywhere; local git
/// for Codex and Hermes; commands only for goose with "any command in its folder" (Codex asks
/// for a command only to leave its own sandbox, so that ask stays with the member; owner D14 for
/// goose). Never a delete, a push, an install, the network, a connector write or anything the
/// engine keeps from envelopes. The member's still-asks classes are taken out. Taint (D2): these
/// undoable local effects keep running after untrusted content; goose's commands too (D14).
pub fn session_envelope(
    v: &ProfileVersion,
    session_id: &str,
    worktree: Option<&Path>,
    grants: &[GrantedRoot],
    ops_used: u32,
    started_ms: u64,
) -> Option<super::hic::envelope::Envelope> {
    use super::hic::action::ActionClass as C;
    use super::hic::envelope::{Envelope, TaintRule, MAX_ENVELOPE_MS};
    let t = &v.terms;
    let roots = profile_roots(v, worktree, grants)?;
    let goose = t.runtime_id == "goose";
    let mut classes = vec![C::FsWrite];
    if !goose {
        classes.push(C::GitLocal);
    }
    if goose && t.commands == Commands::AnyInFolder {
        classes.push(C::ShellExec);
    }
    classes.retain(|c| {
        !t.still_asks.iter().any(|n| {
            ENVELOPE_CLASSES
                .iter()
                .any(|(name, class)| name == n && class == c)
        })
    });
    if classes.is_empty() {
        return None;
    }
    let mut h = Sha256::new();
    h.update(session_id.as_bytes());
    Some(Envelope {
        id: format!(
            "{PROFILE_ENVELOPE_PREFIX}{}-v{}-{}",
            t.runtime_id,
            v.version,
            hex::encode(&h.finalize()[..6])
        ),
        action_classes: classes,
        scope_roots: roots,
        max_ops: SESSION_MAX_OPS,
        ops_used: ops_used.min(SESSION_MAX_OPS),
        max_wall_ms: MAX_ENVELOPE_MS,
        wall_used_ms: 0,
        // Review of #1878: the 24 h ceiling counts from the session's first use (spec 4.5).
        expires_at_ms: started_ms.saturating_add(MAX_ENVELOPE_MS),
        model_spend_micro_usd: 0,
        model_spent_micro_usd: 0,
        faucet: false,
        taint: TaintRule::LocalUndoable {
            shell_unsandboxed: goose,
        },
    })
}

/// The engine's policy source for ACP sessions: `inner`'s answer (the level store and the
/// session's worktree), with a runtime's signed profile laid over it. The profile raises a
/// session to HIC-2 under [`session_envelope`] only when the member set no level for that session
/// itself, the level store reads cleanly with its flag on, and the level in force is not HIC-0 or
/// quarantined: a
/// member's own choice, an observe-only default and a read error all win (a permission never
/// widens on a read error). Uses of a profile envelope are counted here, in memory, per envelope
/// id; the allow record each use writes first (H-8) is the durable trace.
pub struct ProfileSource {
    pub inner: Box<dyn super::hic::engine::PolicySource>,
    pub levels: super::hic::store::LevelStore,
    /// Opens the profile store on first use (the OS keyring is read then, off the main thread),
    /// and again after an open that found no key (a keyring that was down is tried again).
    pub open_profiles: Box<dyn Fn() -> ProfileStore + Send + Sync>,
    pub profiles: Mutex<Option<ProfileStore>>,
    pub used: Mutex<std::collections::HashMap<String, u32>>,
    /// The member's active write grants at a time (ms). Read at every answer, so a revoked
    /// folder grant stops writes there at once; an error gives no envelope.
    pub grants: Box<dyn Fn(u64) -> Result<Vec<GrantedRoot>, String> + Send + Sync>,
    /// When each profile envelope was first used (ms), for its 24 h ceiling.
    pub started: Mutex<std::collections::HashMap<String, u64>>,
    /// Full autonomy (0.6.3 AI-7), laid over a signed profile only, never wider than its folders.
    pub full: Arc<super::full_autonomy::FullAutonomy>,
}

impl ProfileSource {
    /// A source over `inner` and `levels` whose profile store `open` opens on first use.
    pub fn new(
        inner: Box<dyn super::hic::engine::PolicySource>,
        levels: super::hic::store::LevelStore,
        open: impl Fn() -> ProfileStore + Send + Sync + 'static,
    ) -> Self {
        ProfileSource {
            inner,
            levels,
            open_profiles: Box::new(open),
            profiles: Mutex::new(None),
            used: Mutex::default(),
            grants: Box::new(|_| Err("no folder grants are read here".into())),
            started: Mutex::default(),
            full: super::full_autonomy::global(),
        }
    }

    /// Reads Full autonomy from `full` instead of the app's one (tests).
    #[cfg(test)]
    pub fn with_full_autonomy(mut self, full: Arc<super::full_autonomy::FullAutonomy>) -> Self {
        self.full = full;
        self
    }

    /// Reads the member's active write grants with `grants` (none are read by default, so a
    /// profile with granted folders gives no envelope).
    pub fn with_grants(
        mut self,
        grants: impl Fn(u64) -> Result<Vec<GrantedRoot>, String> + Send + Sync + 'static,
    ) -> Self {
        self.grants = Box::new(grants);
        self
    }

    fn profiles(&self) -> ProfileStore {
        let mut held = self.profiles.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = held.as_ref().filter(|s| s.has_key()) {
            return s.clone();
        }
        let s = (self.open_profiles)();
        *held = Some(s.clone());
        s
    }

    fn used(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, u32>> {
        self.used.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl super::hic::engine::PolicySource for ProfileSource {
    fn policy(&self, session_id: &str, now_ms: u64) -> super::hic::engine::SessionPolicy {
        use super::hic::level::{HicLevel, LevelRead};
        use super::hic::store::LevelSource;
        let mut p = self.inner.policy(session_id, now_ms);
        let (read, source, _) = self.levels.read(Some(session_id));
        let open = match (&read, source) {
            (_, LevelSource::Session) => false,
            (LevelRead::Unreadable(_), _) => false,
            (r, _) => matches!(
                r.in_force(),
                HicLevel::ApproveEach | HicLevel::Envelope | HicLevel::Sandboxed
            ),
        };
        // The level store's rollback flag (CITRATE_HIC_LEVELS off) also turns profiles off.
        if !open || !self.levels.enabled() || p.level != read {
            return p;
        }
        let Some(runtime) = session_id.split(':').next().filter(|r| valid_runtime_id(r)) else {
            return p;
        };
        let ProfileRead::Signed(v) = self.profiles().current(runtime) else {
            return p;
        };
        let grants = match v.terms.folders.kind {
            FolderKind::Granted => match (self.grants)(now_ms) {
                Ok(g) => g,
                Err(_) => return p,
            },
            _ => Vec::new(),
        };
        let wt = p.worktree.as_deref();
        // 0.6.3 AI-7: Full autonomy for this runtime, bound to this exact signed version, in the
        // profile's own folders. A revoked or changed profile gives none (`envelope_for`).
        if let Some(roots) = profile_roots(&v, wt, &grants) {
            let full = |used| {
                self.full
                    .envelope_for(&v, session_id, roots.clone(), false, used, now_ms)
            };
            if let Some(probe) = full(0) {
                let used = self.used().get(&probe.id).copied().unwrap_or(0);
                if let Some(env) = full(used) {
                    p.level = LevelRead::Set(HicLevel::Envelope);
                    p.envelope = Some(env);
                    return p;
                }
            }
        }
        let Some(probe) = session_envelope(&v, session_id, wt, &grants, 0, now_ms) else {
            return p;
        };
        let used = self.used().get(&probe.id).copied().unwrap_or(0);
        let started = *self
            .started
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(probe.id.clone())
            .or_insert(now_ms);
        if let Some(env) = session_envelope(&v, session_id, wt, &grants, used, started) {
            p.level = LevelRead::Set(HicLevel::Envelope);
            p.envelope = Some(env);
        }
        p
    }

    fn consume_envelope(
        &self,
        req: &super::hic::action::ActionRequest,
        envelope_id: &str,
        caps: &super::hic::envelope::SpendCaps,
        now_ms: u64,
    ) -> Result<u32, String> {
        if !envelope_id.starts_with(PROFILE_ENVELOPE_PREFIX) {
            return self.inner.consume_envelope(req, envelope_id, caps, now_ms);
        }
        // AI-7: a Full autonomy envelope is used only while that same activation is on, and a
        // push or pull request through a connected app still asks (D12).
        if envelope_id.starts_with(super::full_autonomy::FULL_ENVELOPE_PREFIX) {
            self.full.check_use(req, envelope_id, now_ms)?;
        }
        let mut used = self.used();
        let n = used.entry(envelope_id.to_string()).or_insert(0);
        let next = n
            .checked_add(req.cost.ops.max(1))
            .filter(|x| *x <= SESSION_MAX_OPS)
            .ok_or("the session used every operation its profile allows")?;
        *n = next;
        Ok(SESSION_MAX_OPS - next)
    }
}

// ---------------------------------------------------------------------------------------------
// Two-step sign-off (prepare, confirm), the level and envelope commands' pattern.
// ---------------------------------------------------------------------------------------------

/// What a sign-off changes, and its one-shot id.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProfileConfirmation {
    pub id: String,
    pub runtime_id: String,
    pub version: u32,
    pub terms_hash: String,
    /// The change gives the runtime more freedom somewhere (the screen shows the warnings).
    pub widens: bool,
    pub changes: Vec<String>,
    /// Confirm before this time.
    pub expires_at_ms: u64,
}

struct Pending {
    id: String,
    file: PathBuf,
    terms: ProfileTerms,
    base: Option<String>,
    confirm_by_ms: u64,
}

fn pending() -> &'static Mutex<Vec<Pending>> {
    static P: OnceLock<Mutex<Vec<Pending>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(Vec::new()))
}

fn confirmation_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

/// Step 1: check the terms against what this build offers and the write grants of now; what
/// changes against the profile in force, and a one-shot id valid for [`CONFIRM_WINDOW_MS`]. A
/// store that does not verify is shown as no profile (every field is new).
pub fn prepare(
    store: &ProfileStore,
    terms: &ProfileTerms,
    grants: &[GrantedRoot],
    now_ms: u64,
) -> Result<ProfileConfirmation, String> {
    let terms = terms.normalized();
    validate(&terms, grants)?;
    let current = store.current(&terms.runtime_id);
    let before = current.signed();
    if before.is_some_and(|v| v.terms == terms) {
        return Err("these are already the signed settings".into());
    }
    let (changes, widens) = changes(before.map(|v| &v.terms), &terms);
    let version = store
        .history(&terms.runtime_id)
        .ok()
        .and_then(|h| h.last().map(|v| v.version.saturating_add(1)))
        .unwrap_or(1);
    let id = confirmation_id();
    let mut p = pending().lock().unwrap_or_else(|e| e.into_inner());
    p.retain(|x| now_ms < x.confirm_by_ms);
    if p.len() >= MAX_PENDING {
        p.remove(0);
    }
    p.push(Pending {
        id: id.clone(),
        file: store.file(),
        terms: terms.clone(),
        base: before.map(|v| v.terms_hash.clone()),
        confirm_by_ms: now_ms.saturating_add(CONFIRM_WINDOW_MS),
    });
    Ok(ProfileConfirmation {
        id,
        runtime_id: terms.runtime_id.clone(),
        version,
        terms_hash: terms.hash()?,
        widens,
        changes,
        expires_at_ms: now_ms.saturating_add(CONFIRM_WINDOW_MS),
    })
}

/// Step 2: the member's confirmation. The id is used up by its first confirm, valid or not. The
/// terms are checked again against the grants of now, and the profile in force must still be the
/// one the member saw.
pub fn confirm(
    store: &ProfileStore,
    id: &str,
    grants: &[GrantedRoot],
    signer: &Signer,
    now_ms: u64,
    rec: &dyn ChangeRecorder,
) -> Result<ProfileVersion, String> {
    let taken = {
        let mut p = pending().lock().unwrap_or_else(|e| e.into_inner());
        let at = p
            .iter()
            .position(|x| x.id == id && x.file == store.file())
            .ok_or("no sign-off with this id (confirmed, expired or unknown)")?;
        p.remove(at)
    };
    if now_ms >= taken.confirm_by_ms {
        return Err("this sign-off expired; open it again".into());
    }
    store.sign_off(
        &taken.terms,
        taken.base.as_deref(),
        grants,
        signer,
        now_ms,
        rec,
    )
}

/// Drop a prepared sign-off ("Ask me each time instead" or Cancel). Unknown ids are ignored.
pub fn discard(id: &str) {
    pending()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|x| x.id != id);
}

// ---------------------------------------------------------------------------------------------
// Commands (main window only, `permissions/l2-commands.toml`).
// ---------------------------------------------------------------------------------------------

/// `RuntimeProfileView`: what the sign-off and settings screens show for one runtime.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeProfileView {
    pub runtime_id: String,
    /// `none` (ask each time, offer the sign-off), `signed`, or `unreadable` (ask each time).
    pub state: &'static str,
    /// Why the store could not be read (`unreadable` only).
    pub reason: Option<String>,
    pub current: Option<ProfileVersion>,
    /// The terms the sign-off screen starts from: the runtime's default, with the member's folder
    /// to fill for goose and Hermes.
    pub offered: ProfileTerms,
    /// Whether this build offers more than "Ask each time" for the runtime.
    pub offers_auto: bool,
}

pub(crate) fn view(store: &ProfileStore, runtime_id: &str) -> Result<RuntimeProfileView, String> {
    if !valid_runtime_id(runtime_id) {
        return Err("not a runtime id".into());
    }
    let read = store.current(runtime_id);
    let (state, reason, current) = match read {
        ProfileRead::None => ("none", None, None),
        ProfileRead::Signed(v) => ("signed", None, Some(*v)),
        ProfileRead::Unreadable(e) => ("unreadable", Some(e), None),
    };
    Ok(RuntimeProfileView {
        runtime_id: runtime_id.to_string(),
        state,
        reason,
        current,
        offered: default_terms(runtime_id, &[]),
        offers_auto: offers_auto(runtime_id),
    })
}

pub(crate) fn store_for_app(app: &tauri::AppHandle) -> Result<ProfileStore, String> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("agent");
    Ok(ProfileStore::open(dir, Arc::new(crate::ai::OsAiKeyring))
        .with_rejection_recorder(Arc::new(AppRecorder(app.clone()))))
}

/// The member's active write grants now. An unreadable grants file grants nothing.
fn grants_for_app(app: &tauri::AppHandle, now_ms: u64) -> Result<Vec<GrantedRoot>, String> {
    active_write_grants(app, now_ms)
}

/// The member's active folder grants at `now_ms`, from the grant document (`agent_grants`). An
/// unreadable document is an error, which gives no profile envelope.
pub fn active_write_grants<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    now_ms: u64,
) -> Result<Vec<GrantedRoot>, String> {
    match crate::agent_grants::GrantStore::for_app(app)?.load() {
        crate::agent_grants::Loaded::Ok(st) => {
            Ok(super::hic::envelope::active_roots(&st, now_ms / 1000))
        }
        crate::agent_grants::Loaded::Corrupted(e) => Err(format!(
            "the folder grants cannot be read ({e}), so no profile with a folder can be signed"
        )),
    }
}

/// Who signs: the member's wallet address and this device's id (the form of
/// `provisioning::device_id`: `dev_` and the first 10 hex of SHA-256 over the domain and the
/// wallet's public key). Before a wallet exists: `local-member` on `unknown-device`.
fn signer_for_app(app: &tauri::AppHandle) -> Signer {
    let info = tauri::Manager::try_state::<crate::custody::CustodyState>(app)
        .and_then(|c| crate::wallet::address_auto_unlocked(&c.0).ok());
    match info {
        Some(w) => {
            let mut h = Sha256::new();
            h.update(b"citrate-core/device-id/v1\x00");
            h.update(w.public_key_hex.as_bytes());
            let device = format!("dev_{}", hex::encode(h.finalize()));
            Signer {
                member: w.address.to_ascii_lowercase(),
                device: device.chars().take(14).collect(),
            }
        }
        None => Signer {
            member: "local-member".into(),
            device: "unknown-device".into(),
        },
    }
}

struct AppRecorder(tauri::AppHandle);

impl ChangeRecorder for AppRecorder {
    fn record(&self, ev: HicEvent, _now_ms: u64) -> Result<(), String> {
        crate::hic_records::record_for_app(&self.0, ev).map(|_| ())
    }
}

/// **runtime_profile_get**: the signed profile of one runtime, or none, and the terms the sign-off
/// screen offers.
/// Data source: the sealed `<app data>/agent/runtime-profiles.json`.
#[tauri::command]
pub async fn runtime_profile_get(
    app: tauri::AppHandle,
    runtime_id: String,
) -> Result<RuntimeProfileView, String> {
    crate::blocking::off_main(move || view(&store_for_app(&app)?, &runtime_id)).await
}

/// **runtime_profile_prepare**: what signing `terms` changes, and a one-shot confirm id.
/// Data source: the profile store and the active folder grants (`agent_grants`), read only.
#[tauri::command]
pub async fn runtime_profile_prepare(
    app: tauri::AppHandle,
    terms: ProfileTerms,
) -> Result<ProfileConfirmation, String> {
    crate::blocking::off_main(move || {
        let now = crate::hic_records::now_ms();
        prepare(
            &store_for_app(&app)?,
            &terms,
            &grants_for_app(&app, now)?,
            now,
        )
    })
    .await
}

/// **runtime_profile_confirm**: the member's HIC-1 confirmation of a prepared sign-off, recorded
/// before it takes effect.
/// Data source: the profile store, the active folder grants, the wallet address and device id
/// from custody, core's HIC outbox.
#[tauri::command]
pub async fn runtime_profile_confirm(
    app: tauri::AppHandle,
    id: String,
) -> Result<ProfileVersion, String> {
    crate::blocking::off_main(move || {
        let now = crate::hic_records::now_ms();
        let v = confirm(
            &store_for_app(&app)?,
            &id,
            &grants_for_app(&app, now)?,
            &signer_for_app(&app),
            now,
            &AppRecorder(app.clone()),
        )?;
        // 0.6.3 AI-7: Full autonomy is bound to the version it was turned on with; a new version
        // ends it for this runtime at once (turning it on again binds the new one).
        let _ = super::full_autonomy::end_for_profile_change(
            &app,
            &v.terms.runtime_id,
            "Its profile was signed again; turn Full autonomy on again to use the new settings.",
        );
        Ok(v)
    })
    .await
}

/// **runtime_profile_discard**: drop a prepared sign-off (the member chose "Ask me each time
/// instead" or closed the screen). Nothing is stored.
/// Data source: the in-memory list of prepared sign-offs.
#[tauri::command]
pub async fn runtime_profile_discard(id: String) -> Result<(), String> {
    crate::blocking::off_main(move || {
        discard(&id);
        Ok(())
    })
    .await
}

/// **runtime_profile_revoke**: the runtime asks each time again, at once. Returns why the record
/// could not be written, if it could not (the revoke still holds).
/// Data source: the profile store, custody (who), core's HIC outbox.
#[tauri::command]
pub async fn runtime_profile_revoke(
    app: tauri::AppHandle,
    runtime_id: String,
) -> Result<Option<String>, String> {
    crate::blocking::off_main(move || {
        if !valid_runtime_id(&runtime_id) {
            return Err("not a runtime id".into());
        }
        let out = store_for_app(&app)?.revoke(
            &runtime_id,
            &signer_for_app(&app),
            crate::hic_records::now_ms(),
            &AppRecorder(app.clone()),
        );
        // 0.6.3 AI-7 (review requirement): a revoked profile ends Full autonomy for that runtime
        // at once, whatever the revoke's own record did. The engine already gives no envelope.
        let ended = super::full_autonomy::end_for_profile_change(
            &app,
            &runtime_id,
            "Its profile was revoked, so it asks you each time again.",
        );
        match out {
            Ok(None) => Ok(ended),
            other => other,
        }
    })
    .await
}

#[cfg(test)]
#[path = "runtime_profile_tests.rs"]
mod tests;
