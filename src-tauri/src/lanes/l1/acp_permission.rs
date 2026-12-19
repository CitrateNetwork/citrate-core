//! L1-WP06: an ACP agent's `session/request_permission`, decided by L2's HIC engine.
//!
//! Data sources (Rule 7): the agent's `RequestPermissionRequest` (tool kind, title, locations) as
//! `citrate_acp_host` reads it; the facts Core holds about the session (agent id, harness, the
//! session's worktree from `agent_runtime_ipc`, the sandbox launch record when one exists); L2's
//! level store `<app data>/agent/hic-levels.json` through `HicEngine`; core's HIC outbox
//! (`hic_records`), where the engine records every allow before it is returned.
//!
//! Rules:
//! - Core decides; the agent's offered options only express the decision (an allow is only ever
//!   `allow_once`, `citrate_acp_host::permission::outcome`).
//! - An `Ask` opens an approval card the member answers in the app ([`Cards`]). The card carries
//!   no approve action outside the app: the `hic://approval-requested` event only links to it.
//! - 0.6.3 (AI-6, owner D6): the agent's run is parked on that card with no deadline. It waits
//!   until the member answers, or until the session's agent exits or is stopped, which closes the
//!   session's cards ([`Cards::close_session`]) and answers the agent `cancelled`. A gateway
//!   connector card (L1-WP26a, [`decide_tool`]) is a live HTTP call whose client keeps its own
//!   time limit, so it still ends with the ceremony's pending TTL ([`CARD_TTL_MS`]).
//! - A request whose subject signs (a transaction, a deploy, a faucet call) is never answered from
//!   policy at any level: the engine routes it to the SignatureCeremony, which here is a card; the
//!   tool the agent then calls opens the ceremony itself.
//! - Anything Core cannot place (an unknown session, a path it cannot read cleanly, a full card
//!   list) is a deny.
//! - A path is judged where it lands when Core answers: its deepest existing folder with links
//!   resolved. The agent opens it again when it writes, so a link swapped in between those two
//!   moments is not seen. That gap stays while goose runs commands outside a sandbox (owner D14);
//!   the AI-5 sandbox closes it.
//!
//! Rollback: install no policy ([`install`] is not called) and the host keeps
//! `DenyByDefault`, today's behavior.

use citrate_acp_host::permission::{oneshot, Answer, PermissionAsk, PermissionPolicy, Verdict};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use crate::lanes::l2::hic::action::{ActionClass, ActionCost, ActionRequest, ActionScope, Harness};
use crate::lanes::l2::hic::engine::{ApprovalRoute, Decision, HicEngine};
use crate::lanes::l2::hic::ipc::{approval_requested, HicApprovalRequested};

/// How long a gateway connector card stays open: the SignatureCeremony's pending TTL (the
/// approval inbox's too). An ACP permission card has no deadline (0.6.3 AI-6, owner D6).
pub const CARD_TTL_MS: u64 = crate::ceremony::PENDING_TTL_MS;
/// At most this many cards wait at once (the approval inbox's bound).
pub const MAX_OPEN_CARDS: usize = 16;
/// 0.6.3 (AI-6): at most this many cards wait at once for one session. A parked card has no
/// deadline, so without this one agent could hold every slot until the member answers.
pub const MAX_CARDS_PER_SESSION: usize = 4;

/// Node MCP and wallet calls that sign, whatever kind the agent gives the tool call.
const SIGNING_CALLS: &[&str] = &[
    "eth_sendtransaction",
    "eth_sendrawtransaction",
    "eth_sign",
    "eth_signtypeddata",
    "personal_sign",
];

/// What Core knows about a session (never what the agent says about itself). The session's
/// worktree reaches the engine through its policy source ([`WithWorktree`]).
#[derive(Clone, Debug)]
pub struct SessionFacts {
    pub agent_id: String,
    pub harness: Harness,
    /// From the session's sandbox launch record; false when none exists.
    pub in_sandbox: bool,
    /// Whether the session's context may hold untrusted content. 0.6.4 (owner C1): tracked for
    /// real: the ACP host's record of a web fetch or of a tool whose output Core cannot vouch for,
    /// and Core's own marks ([`crate::lanes::l2::hic::taint`]).
    pub tainted: bool,
    /// 0.6.3 (AI-4): the folder the session works in (its worktree or workspace folder,
    /// canonical), for an ask that names no path.
    pub workdir: Option<PathBuf>,
}

pub trait SessionFactsSource: Send + Sync {
    fn facts(&self, runtime_id: &str, acp_session_id: &str) -> Option<SessionFacts>;
    /// 0.6.4 (owner C1): Core saw session `key` read untrusted content (`why`); its later asks
    /// count as tainted. The app's source keeps the mark ([`crate::lanes::l2::hic::taint`]);
    /// a source that tracks nothing ignores it.
    fn mark_tainted(&self, _key: &str, _why: &'static str) {}
}

/// Where an opened card is announced (the webview in production).
pub trait CardEvents: Send + Sync {
    fn opened(&self, ev: &HicApprovalRequested);
}

/// The harness an agents-lock id runs.
pub fn harness_of(agent_id: &str) -> Harness {
    match agent_id {
        "hermes" => Harness::Hermes,
        "codex" => Harness::Codex,
        "claude" => Harness::ClaudeAgent,
        "gemini" => Harness::GeminiCli,
        "goose" => Harness::Goose,
        "grok" => Harness::GrokBuild,
        "muse" => Harness::MuseCode,
        other => Harness::Other(other.to_string()),
    }
}

/// Whether the tool call's title names a call that signs: a node MCP tool of kind signature or
/// budgeted (matched as the end of a word, so `mcp__citrate__node__tx_propose` counts), or a
/// wallet signing method.
pub fn names_signing_call(title: &str) -> bool {
    use crate::node_mcp_tools::{all_tools, ToolKind};
    let lower = title.to_ascii_lowercase();
    lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .any(|w| {
            SIGNING_CALLS.contains(&w)
                || all_tools().any(|t| {
                    matches!(t.kind, ToolKind::Signature | ToolKind::Budgeted)
                        && (w == t.name || w.ends_with(&format!("_{}", t.name)))
                })
        })
}

/// 0.6.3 (HERMES-CODEX): a read-only task is default deny. Its ask passes on to the HIC engine
/// only when it is a plain read: `class_of` is `FsRead` with the kind compared in lower case
/// (`Read`, `SEARCH`), which a title naming a signing call never is. Every other kind (`fetch`,
/// `other`, `switch_mode`, an unknown kind, none) is refused here, before the engine or a card.
pub fn read_only_refusal(ask: &PermissionAsk) -> Option<String> {
    let kind = ask
        .tool_kind
        .as_deref()
        .map(|k| k.trim().to_ascii_lowercase());
    let mut plain = ask.clone();
    plain.tool_kind = kind.clone();
    if class_of(&plain) == ActionClass::FsRead {
        return None;
    }
    let what = kind
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| "unnamed".into());
    Some(format!(
        "this task is read-only: the member allowed Codex to read only, and this action ({what}) is not a read"
    ))
}

/// The HIC class of an ACP tool call. Unknown kinds are judged as an MCP write (they ask).
pub fn class_of(ask: &PermissionAsk) -> ActionClass {
    if ask.title.as_deref().is_some_and(names_signing_call) {
        return ActionClass::ChainTxPropose;
    }
    match ask.tool_kind.as_deref() {
        Some("read" | "search" | "think") => ActionClass::FsRead,
        Some("edit" | "move") => ActionClass::FsWrite,
        Some("delete") => ActionClass::FsDelete,
        Some("execute") => ActionClass::ShellExec,
        Some("fetch") => ActionClass::NetEgress,
        _ => ActionClass::McpWrite,
    }
}

/// What [`canonical_location`] gives for a path it cannot place. It is relative, so the engine
/// refuses it as outside every scope.
pub const UNPLACED_LOCATION: &str = "unplaced-location";

/// A location as the engine must see it, with every link resolved. The deepest part of the path
/// that exists (a folder, a file, or a link) is resolved through the file system, and the parts
/// that do not exist yet are added back by name. So a link anywhere along the path, even above
/// folders the agent has yet to create, is judged where it points. A relative path, a path with
/// `..` or `.` among its parts, a link that points at nothing, or a part Core cannot read gives a
/// path the engine refuses ([`UNPLACED_LOCATION`], or the path as written when it is relative or
/// climbs).
pub fn canonical_location(p: &str) -> PathBuf {
    use std::path::Component;
    let raw = PathBuf::from(p);
    if !raw.is_absolute()
        || raw
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return raw;
    }
    let mut existing = raw.as_path();
    let mut missing: Vec<&std::ffi::OsStr> = Vec::new();
    loop {
        match std::fs::symlink_metadata(existing) {
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match (existing.parent(), existing.file_name()) {
                    (Some(parent), Some(name)) => {
                        missing.push(name);
                        existing = parent;
                    }
                    _ => return PathBuf::from(UNPLACED_LOCATION),
                }
            }
            Err(_) => return PathBuf::from(UNPLACED_LOCATION),
        }
    }
    // A dangling link fails here: the write would create whatever it points at.
    let Ok(mut out) = std::fs::canonicalize(existing) else {
        return PathBuf::from(UNPLACED_LOCATION);
    };
    for name in missing.into_iter().rev() {
        out.push(name);
    }
    out
}

/// 0.6.3 (AI-4): where a goose ask lands. goose 1.63.0 sends its asks with no kind and no location
/// (`acp/server/tool_calls/conversion.rs` `build_permission_tool_call_update`): the title is
/// `<extension>: <tool> · <detail>` and the arguments (`rawInput`) carry the path. The developer
/// extension's tools are placed: `write` and `edit` as a file write at their `path` (a relative
/// path is taken from the session's folder, as goose does); `shell` as a command in the session's
/// folder (goose's shell has no folder argument). Anything else, or a write whose path is
/// missing, is not placed and is judged by [`class_of`] (an MCP write: it asks).
pub fn goose_placement(
    ask: &PermissionAsk,
    workdir: Option<&std::path::Path>,
) -> Option<(ActionClass, Option<PathBuf>)> {
    let head = ask.title.as_deref()?.split(" \u{b7} ").next()?.trim();
    match head {
        "developer: write" | "developer: edit" => {
            let p = ask.raw_input.as_ref()?.get("path")?.as_str()?;
            let raw = std::path::Path::new(p);
            let abs = if raw.is_absolute() {
                raw.to_path_buf()
            } else {
                workdir?.join(raw)
            };
            Some((
                ActionClass::FsWrite,
                Some(canonical_location(&abs.to_string_lossy())),
            ))
        }
        "developer: shell" => {
            // The command must be readable for the check below; one Core cannot read asks.
            ask.raw_input.as_ref()?.get("command")?.as_str()?;
            Some((ActionClass::ShellExec, Some(workdir?.to_path_buf())))
        }
        // `tree` lists a folder; it reads only (goose 1.63.0 `developer/tree.rs`).
        "developer: tree" => {
            let abs = match ask.raw_input.as_ref()?.get("path").and_then(|v| v.as_str()) {
                Some(p) if std::path::Path::new(p).is_absolute() => PathBuf::from(p),
                Some(p) => workdir?.join(p),
                None => workdir?.to_path_buf(),
            };
            Some((
                ActionClass::FsRead,
                Some(canonical_location(&abs.to_string_lossy())),
            ))
        }
        _ => None,
    }
}

/// 0.6.3 (review of #1878, lead decision: owner D1 and D12 come before D14). A goose command is
/// read for actions that always ask: pushing, opening or changing a pull request or release,
/// publishing, installing, sending to a chain or signing, using keys or the keychain, reaching a
/// remote machine, uploading or sending a message, and touching an agent's or Core's own settings
/// and permission files. Such a command is judged as that action instead of a command in the
/// folder, so it asks.
///
/// This check is best effort. It reads the words of the command; a command can hide what it does
/// (a script it runs, a variable, an encoding), and then it runs as any other command in the
/// folder. It only ever turns an allow into an ask ([`requests`] keeps the command's own request
/// too), never the reverse. The sandbox (AI-5) is the boundary that holds.
pub fn goose_command_escalation(command: &str) -> Option<ActionClass> {
    let mut found: Vec<ActionClass> = needle_classes(command);
    for segment in command.split(|c: char| {
        matches!(
            c,
            '\n' | '\r' | ';' | '&' | '|' | '(' | ')' | '`' | '{' | '}' | '$' | '<' | '>'
        )
    }) {
        let words: Vec<String> = segment
            .split_whitespace()
            .map(|w| {
                w.trim_matches(|c| matches!(c, '\'' | '"' | '\\'))
                    .to_string()
            })
            .filter(|w| !w.is_empty())
            .collect();
        for (i, w) in words.iter().enumerate() {
            let prog = w
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if let Some(c) = command_class(&prog, &words[i + 1..]) {
                found.push(c);
            }
        }
    }
    strongest(&found)
}

/// The strongest of `found`: a chain effect or key use, then a change to settings, then the rest.
fn strongest(found: &[ActionClass]) -> Option<ActionClass> {
    const ORDER: [ActionClass; 6] = [
        ActionClass::ChainTxPropose,
        ActionClass::KeyOp,
        ActionClass::GrantChange,
        ActionClass::GitPush,
        ActionClass::NetEgress,
        ActionClass::PackageInstall,
    ];
    ORDER.into_iter().find(|c| found.contains(c))
}

/// What the text of a command names wherever it stands: a signing call, an agent's or Core's own
/// settings, keys or where they are kept.
fn needle_classes(text: &str) -> Vec<ActionClass> {
    let mut found = Vec::new();
    let lower = text.to_ascii_lowercase();
    if names_signing_call(text) {
        found.push(ActionClass::ChainTxPropose);
    }
    if SETTINGS_NEEDLES.iter().any(|n| lower.contains(n)) {
        found.push(ActionClass::GrantChange);
    }
    if KEY_NEEDLES.iter().any(|n| lower.contains(n)) {
        found.push(ActionClass::KeyOp);
    }
    found
}

/// 0.6.4: [`needle_classes`]' strongest, for a command Core reads as a program and its arguments
/// (`hic::command_check::read_argv`).
pub(crate) fn needle_class(text: &str) -> Option<ActionClass> {
    strongest(&needle_classes(text))
}

/// Parts of a path that name an agent's or Core's own settings, permissions or start-up files.
const SETTINGS_NEEDLES: &[&str] = &[
    // UI automation by script text (AppleScript's System Events, Windows SendKeys).
    "system events",
    "sendkeys",
    "sendwait",
    ".goose",
    "goose/config",
    "permission.yaml",
    ".codex",
    ".citrate",
    // Core's app data folder, in every flavour (the identifier ends in .core or .core.devnet).
    "citrate.core",
    "citrate core",
    "hic-levels",
    "runtime-profiles",
    "agents-lock",
    "agent-grants",
    ".claude",
    "launchagents",
    "launchctl",
    "crontab",
    "systemctl",
    ".bashrc",
    ".zshrc",
    ".profile",
    ".bash_profile",
    ".zprofile",
    ".gitconfig",
    ".git/config",
    ".git/hooks",
];

/// Parts of a command that name keys or where they are kept.
const KEY_NEEDLES: &[&str] = &[
    ".ssh/",
    "authorized_keys",
    "id_rsa",
    "id_ed25519",
    ".gnupg",
    "keystore",
    ".foundry/",
    ".aws/",
    ".npmrc",
    ".pypirc",
    ".netrc",
    "--private-key",
    "--mnemonic",
    "--keystore",
    "private_key",
];

/// The class of one program and the words after it, when it is one that always asks.
pub(crate) fn command_class(prog: &str, args: &[String]) -> Option<ActionClass> {
    let lower: Vec<String> = args.iter().map(|a| a.to_ascii_lowercase()).collect();
    let has = |w: &str| lower.iter().any(|a| a == w);
    let sub = |n: usize| {
        lower
            .iter()
            .filter(|a| !a.starts_with('-'))
            .nth(n)
            .map(String::as_str)
    };
    match prog {
        "git" if has("push") || has("send-email") || has("request-pull") => {
            Some(ActionClass::GitPush)
        }
        "gh" => match (sub(0), sub(1)) {
            (Some("auth" | "secret" | "ssh-key" | "gpg-key"), _) => Some(ActionClass::KeyOp),
            (Some("api"), _) => Some(ActionClass::GitPush),
            (_, Some("view" | "list" | "ls" | "status" | "diff" | "checks")) => None,
            (Some(_), _) => Some(ActionClass::GitPush),
            (None, _) => None,
        },
        "npm" | "pnpm" | "yarn" | "bun" => match sub(0) {
            Some(
                "publish" | "unpublish" | "deprecate" | "dist-tag" | "owner" | "token" | "login"
                | "adduser",
            ) => Some(ActionClass::GitPush),
            Some("install" | "i" | "add" | "ci" | "dlx" | "x" | "exec" | "create" | "init") => {
                Some(ActionClass::PackageInstall)
            }
            _ => None,
        },
        "npx" | "bunx" | "pipx" | "uvx" => Some(ActionClass::PackageInstall),
        "cargo" => match sub(0) {
            Some("publish" | "yank" | "owner" | "login") => Some(ActionClass::GitPush),
            Some("install" | "binstall") => Some(ActionClass::PackageInstall),
            _ => None,
        },
        "twine" if has("upload") => Some(ActionClass::GitPush),
        "poetry" | "uv" | "hatch" | "flit" | "gem" | "docker" | "podman" | "helm" => match sub(0) {
            Some("publish" | "push" | "upload" | "login") => Some(ActionClass::GitPush),
            Some("install" | "add") => Some(ActionClass::PackageInstall),
            _ => None,
        },
        "pip" | "pip3" | "brew" | "apt" | "apt-get" | "dnf" | "yum" | "port" | "go" | "conda"
        | "mamba" => match sub(0) {
            Some("install" | "get" | "add" | "upgrade") => Some(ActionClass::PackageInstall),
            _ => None,
        },
        "cast" => match sub(0) {
            Some("send" | "publish" | "mktx" | "wallet") => Some(ActionClass::ChainTxPropose),
            _ => None,
        },
        "forge" if sub(0) == Some("create") || has("--broadcast") => {
            Some(ActionClass::ChainTxPropose)
        }
        p if p.starts_with("citrate")
            && lower.iter().any(|a| {
                matches!(
                    a.as_str(),
                    "send" | "transfer" | "deploy" | "sign" | "stake" | "tx"
                )
            }) =>
        {
            Some(ActionClass::ChainTxPropose)
        }
        // 0.6.3 AI-7 (hardening): programs that drive the screen, keyboard or other apps could
        // operate Core's own window (a confirm screen), so they are judged as a change to the
        // member's grants and ask.
        "osascript" | "cliclick" | "xdotool" | "ydotool" | "wtype" | "automator" | "xte"
        | "dotool" => Some(ActionClass::GrantChange),
        // 0.6.4 (owner A1): screen capture, opening another app by name, and Shortcuts drive or
        // read other apps; a program run as another user (`sudo` and its kin) goes beyond what
        // the member granted. Each asks as a change to the member's grants.
        "screencapture" | "shortcuts" | "sudo" | "doas" | "su" | "pkexec" | "runas" | "gsudo" => {
            Some(ActionClass::GrantChange)
        }
        "open" if has("-a") || has("-b") => Some(ActionClass::GrantChange),
        "security" | "op" | "pass" | "gopass" | "secret-tool" | "keyctl" | "ssh-add"
        | "ssh-keygen" | "gpg" | "gpg2" | "bw" | "lpass" | "vault" | "age-keygen" => {
            Some(ActionClass::KeyOp)
        }
        "ssh" | "scp" | "sftp" | "mosh" | "telnet" | "nc" | "ncat" | "netcat" | "socat" | "ftp"
        | "lftp" | "mail" | "mailx" | "sendmail" | "mutt" | "msmtp" => Some(ActionClass::NetEgress),
        "rsync" if args.iter().any(|a| remote_spec(a)) => Some(ActionClass::NetEgress),
        "curl" if curl_sends(args) => Some(ActionClass::NetEgress),
        "wget"
            if lower.iter().any(|a| {
                [
                    "--post-data",
                    "--post-file",
                    "--method",
                    "--body-data",
                    "--body-file",
                ]
                .iter()
                .any(|f| a.starts_with(f))
            }) =>
        {
            Some(ActionClass::NetEgress)
        }
        "http" | "https" | "xh" | "xhs"
            if lower.iter().any(|a| {
                matches!(a.as_str(), "post" | "put" | "patch" | "delete") || a.contains('=')
            }) =>
        {
            Some(ActionClass::NetEgress)
        }
        _ => None,
    }
}

/// `host:path` or `rsync://`, as rsync and scp read a remote.
fn remote_spec(a: &str) -> bool {
    a.contains("://")
        || (!a.starts_with('-')
            && !a.starts_with('/')
            && !a.starts_with('.')
            && a.split_once(':')
                .is_some_and(|(h, _)| !h.is_empty() && !h.contains('/')))
}

/// Whether curl's flags send data (a body, a form, a file, or a method other than GET or HEAD),
/// or read more flags from a file Core does not see.
fn curl_sends(args: &[String]) -> bool {
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        let long = |f: &str| a == f || a.starts_with(&format!("{f}="));
        if a.starts_with("--data")
            || long("--form")
            || long("--form-string")
            || long("--upload-file")
            || long("--json")
            || long("--config")
            || a.starts_with("--mail-")
        {
            return true;
        }
        let method = match a.as_str() {
            "-X" | "--request" => Some(it.peek().map(|s| s.to_ascii_uppercase())),
            x => x
                .strip_prefix("--request=")
                .or_else(|| x.strip_prefix("-X"))
                .map(|m| Some(m.to_ascii_uppercase())),
        };
        if let Some(m) = method {
            if !matches!(m.as_deref(), Some("GET" | "HEAD")) {
                return true;
            }
            continue;
        }
        if let Some(flags) = a.strip_prefix('-').filter(|f| !f.starts_with('-')) {
            // Short flags may be grouped (`-sSd`); a value may follow the last one.
            if flags.chars().any(|c| matches!(c, 'd' | 'F' | 'T' | 'K')) {
                return true;
            }
        }
    }
    false
}

/// One engine request per location (one with no path when the call names none). A goose command
/// that [`goose_command_escalation`] reads as an action that asks gives two requests: that
/// action first, then the command in its folder. [`decide_in_order`] stops at the first that does
/// not allow, so the command's own answer is never wider than before.
pub fn requests(ask: &PermissionAsk, key: &str, facts: &SessionFacts) -> Vec<ActionRequest> {
    let judged = class_of(ask);
    let placed = (facts.harness == Harness::Goose && judged != ActionClass::ChainTxPropose)
        .then(|| goose_placement(ask, facts.workdir.as_deref()))
        .flatten()
        .or_else(|| command_placement(ask, judged, facts.workdir.as_deref()));
    // 0.6.4 (owner A1): every harness's command is read the same way (goose's words since #1878,
    // plus downloads run as installs, `sudo`, screen and app control).
    let escalated = placed
        .as_ref()
        .filter(|(c, _)| *c == ActionClass::ShellExec)
        .and_then(|(_, p)| command_reading(ask, p.as_deref()?))
        .and_then(|r| match r {
            crate::lanes::l2::hic::command_check::CommandReading::Asks(c) => Some(c),
            _ => None,
        });
    let class = placed.as_ref().map_or(judged, |(c, _)| *c);
    let summary = crate::hic_records::fit(
        &format!(
            "{}: {}",
            facts.agent_id,
            ask.title.as_deref().unwrap_or("a tool call")
        ),
        300,
    );
    let base = |path: Option<PathBuf>| ActionRequest {
        session_id: key.to_string(),
        agent_id: facts.agent_id.clone(),
        harness: facts.harness.clone(),
        class,
        scope: ActionScope {
            path,
            host: None,
            chain_id: None,
            tool: ask.tool_kind.clone(),
        },
        cost: ActionCost::default(),
        tainted: facts.tainted,
        in_sandbox: facts.in_sandbox,
        command_checked: false,
        summary: summary.clone(),
    };
    if let Some((_, path)) = placed {
        if let Some(c) = escalated {
            let mut first = base(path.clone());
            first.class = c;
            return vec![first, base(path)];
        }
        return vec![base(path)];
    }
    if ask.locations.is_empty() {
        return vec![base(None)];
    }
    ask.locations
        .iter()
        .map(|l| base(Some(canonical_location(l))))
        .collect()
}

/// 0.6.4: where a command another harness asks to run (kind `execute`, no location) lands: the
/// absolute folder its arguments name (`rawInput.cwd`, links resolved), else the session's folder.
/// `None` when Core knows neither; the command then asks as before.
pub fn command_placement(
    ask: &PermissionAsk,
    judged: ActionClass,
    workdir: Option<&std::path::Path>,
) -> Option<(ActionClass, Option<PathBuf>)> {
    if judged != ActionClass::ShellExec || !ask.locations.is_empty() {
        return None;
    }
    let named = ask
        .raw_input
        .as_ref()
        .and_then(|r| r.get("cwd")?.as_str().map(str::to_string))
        .filter(|c| std::path::Path::new(c).is_absolute())
        .map(|c| canonical_location(&c));
    let path = named.or_else(|| workdir.map(std::path::Path::to_path_buf))?;
    Some((ActionClass::ShellExec, Some(path)))
}

/// 0.6.4 (owner A1): Core's reading of the command an ask runs (`rawInput.command`, a line of
/// text or a program and its arguments) in folder `cwd`. `None` when the ask carries no command
/// Core can read; such a command is never checked, so outside Core's sandbox it asks.
pub fn command_reading(
    ask: &PermissionAsk,
    cwd: &std::path::Path,
) -> Option<crate::lanes::l2::hic::command_check::CommandReading> {
    use crate::lanes::l2::hic::command_check::{read_argv, read_text};
    match ask.raw_input.as_ref()?.get("command")? {
        serde_json::Value::String(line) if !line.trim().is_empty() => Some(read_text(line, cwd)),
        serde_json::Value::Array(words) => {
            let argv: Vec<String> = words
                .iter()
                .map(|w| w.as_str().map(str::to_string))
                .collect::<Option<_>>()?;
            (!argv.is_empty()).then(|| read_argv(&argv, cwd))
        }
        _ => None,
    }
}

/// Each request's decision, in order. Stops after an escalated command's first request when it
/// does not allow, so nothing is recorded as allowed for a command the member must decide.
pub fn decide_in_order(engine: &HicEngine, reqs: &[ActionRequest], now_ms: u64) -> Vec<Decision> {
    let gated = reqs.len() >= 2
        && reqs[0].class != ActionClass::ShellExec
        && reqs[1..].iter().all(|r| r.class == ActionClass::ShellExec);
    let mut out = Vec::with_capacity(reqs.len());
    for (i, r) in reqs.iter().enumerate() {
        let d = engine.decide(r, now_ms);
        let stop = gated && i == 0 && !matches!(d, Decision::Allow { .. });
        out.push(d);
        if stop {
            break;
        }
    }
    out
}

/// The decisions for every location, as one: any deny denies, then a ceremony ask wins over a
/// control ask, and only all allows allow.
pub fn combine(ds: Vec<Decision>) -> Decision {
    let mut ask: Option<Decision> = None;
    let mut allow: Option<Decision> = None;
    for d in ds {
        match d {
            Decision::Deny { .. } => return d,
            Decision::Ask { route, .. } => {
                let replace = match &ask {
                    None => true,
                    Some(Decision::Ask { route: r, .. }) => {
                        *r == ApprovalRoute::ControlDecision
                            && route == ApprovalRoute::SignatureCeremony
                    }
                    Some(_) => false,
                };
                if replace {
                    ask = Some(d);
                }
            }
            Decision::Allow { .. } => {
                allow.get_or_insert(d);
            }
        }
    }
    ask.or(allow).unwrap_or(Decision::Deny {
        code: crate::lanes::l2::hic::engine::DenyCode::OutsideScope,
        reason: "nothing to decide".into(),
    })
}

struct Pending {
    tx: oneshot::Sender<Verdict>,
    view: CardView,
}

/// An open card, as the app lists it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardView {
    pub card_id: String,
    pub session_id: String,
    pub route: &'static str,
    pub summary: String,
    /// When the card ends unanswered; `None` for a parked ACP permission card, which waits for
    /// the member with no deadline (0.6.3 AI-6, owner D6).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
    /// When the card opened (0.6.3 AI-6): how long the run has waited.
    pub opened_at_ms: u64,
    /// L1-WP26a: the decoded call of a gateway tool card (connector, tool, kind, where it goes,
    /// each argument), or its raw arguments with `requiresRawAck`. Absent on an ACP permission
    /// card, whose request carries no arguments Core can vouch for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<super::connector_tools::CardDetail>,
}

/// Why an allow on a card whose arguments could not be decoded is refused without the
/// acknowledgement. The card stays open.
pub const RAW_ACK_NEEDED: &str =
    "this request's arguments could not be decoded; acknowledge the raw data to allow it";

/// The open approval cards. Each is decided at most once; an expired card cannot be decided.
#[derive(Default)]
pub struct Cards {
    open: Mutex<HashMap<String, Pending>>,
}

impl Cards {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Pending>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sweep(open: &mut HashMap<String, Pending>, now_ms: u64) {
        open.retain(|_, p| !expired(&p.view, now_ms) && !p.tx.is_closed());
    }

    /// 0.6.3 (AI-6): close every card of session `session_id` (its agent exited or was stopped).
    /// Each waiting agent request is answered `cancelled`; a later answer finds no card. Returns
    /// how many closed.
    pub fn close_session(&self, session_id: &str) -> usize {
        let mut open = self.lock();
        let ids: Vec<String> = open
            .iter()
            .filter(|(_, p)| p.view.session_id == session_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &ids {
            if let Some(p) = open.remove(id) {
                let _ = p.tx.send(Verdict::Cancelled(
                    "the session ended before the member answered".into(),
                ));
            }
        }
        ids.len()
    }

    fn open_card(&self, view: CardView, now_ms: u64) -> Result<oneshot::Receiver<Verdict>, String> {
        let mut open = self.lock();
        Self::sweep(&mut open, now_ms);
        if open.contains_key(&view.card_id) {
            return Err("this request already has an open card".into());
        }
        if open.len() >= MAX_OPEN_CARDS {
            return Err(format!("{MAX_OPEN_CARDS} approval cards are already open"));
        }
        let mine = open
            .values()
            .filter(|p| p.view.session_id == view.session_id)
            .count();
        if mine >= MAX_CARDS_PER_SESSION {
            return Err(format!(
                "this session already has {MAX_CARDS_PER_SESSION} approval cards waiting for the member"
            ));
        }
        let (tx, rx) = oneshot::channel();
        open.insert(view.card_id.clone(), Pending { tx, view });
        Ok(rx)
    }

    /// The member's answer. Refused for a card that is unknown, already decided or expired.
    #[cfg(test)]
    pub fn decide(&self, card_id: &str, allow: bool, now_ms: u64) -> Result<(), String> {
        self.decide_acked(card_id, allow, false, now_ms)
    }

    /// [`Self::decide`] with the raw acknowledgement (L1-WP26a): a card whose arguments could not
    /// be decoded is allowed only with `raw_ack`. Without it the allow is refused and the card
    /// stays open; a refusal needs no acknowledgement.
    pub fn decide_acked(
        &self,
        card_id: &str,
        allow: bool,
        raw_ack: bool,
        now_ms: u64,
    ) -> Result<(), String> {
        let mut open = self.lock();
        let needs_ack = open
            .get(card_id)
            .is_some_and(|p| p.view.detail.as_ref().is_some_and(|d| d.requires_raw_ack));
        if allow && needs_ack && !raw_ack {
            return Err(RAW_ACK_NEEDED.into());
        }
        let p = open
            .remove(card_id)
            .ok_or("no open card with this id (decided, expired or unknown)")?;
        drop(open);
        if expired(&p.view, now_ms) {
            return Err("this card has expired".into());
        }
        let v = if allow {
            Verdict::Allow("the member allowed it".into())
        } else {
            Verdict::Deny("the member refused it".into())
        };
        p.tx.send(v)
            .map_err(|_| "this card has expired".to_string())
    }

    /// 0.6.4: the session of the open card `card_id` when it is an ACP permission card the member
    /// decides (route `control`, no decoded connector call). `None` for a card that is decided,
    /// expired, unknown, a signature's, or a connector tool's: "Allow for this session" is never
    /// offered there.
    pub fn control_session_of(&self, card_id: &str, now_ms: u64) -> Option<String> {
        let mut open = self.lock();
        Self::sweep(&mut open, now_ms);
        let p = open.get(card_id)?;
        (p.view.route == "control" && p.view.detail.is_none()).then(|| p.view.session_id.clone())
    }

    pub fn list(&self, now_ms: u64) -> Vec<CardView> {
        let mut open = self.lock();
        Self::sweep(&mut open, now_ms);
        let mut v: Vec<CardView> = open.values().map(|p| p.view.clone()).collect();
        v.sort_by(|a, b| (a.opened_at_ms, &a.card_id).cmp(&(b.opened_at_ms, &b.card_id)));
        v
    }
}

/// Whether card `view` has ended unanswered at `now_ms`. A parked card never does.
fn expired(view: &CardView, now_ms: u64) -> bool {
    view.expires_at_ms.is_some_and(|end| now_ms >= end)
}

/// The policy the ACP host asks.
pub struct HicPermissionPolicy {
    pub engine: HicEngine,
    pub sessions: Box<dyn SessionFactsSource>,
    pub cards: Arc<Cards>,
    pub events: Box<dyn CardEvents>,
    pub clock: fn() -> u64,
}

impl PermissionPolicy for HicPermissionPolicy {
    fn decide(&self, _ask: &PermissionAsk) -> Verdict {
        Verdict::Deny("a card cannot be opened here".into())
    }

    fn answer(&self, ask: &PermissionAsk) -> Answer {
        let now = (self.clock)();
        let Some(facts) = self.sessions.facts(&ask.runtime_id, &ask.session_id) else {
            return Answer::Now(Verdict::Deny("Core does not know this session".into()));
        };
        let key = format!("{}:{}", ask.runtime_id, ask.session_id);
        // 0.6.3 (#1872 follow-up): a task whose folder lost its grant mid-session is refused
        // every ask, reads too, and ended; nothing it asks for runs.
        if let Some(why) = super::acp_chat::task_grant_lost_now(&key) {
            // The task stays known until its process is gone, so every later ask is refused too;
            // the process is ended off this thread, which may be the session's own reader.
            let k = key.clone();
            std::thread::spawn(move || {
                let _ = crate::hermes::agent_runtime::end_session(&k);
                super::acp_chat::forget(&k, None);
            });
            return Answer::Now(Verdict::Deny(format!("{why}; the session was ended")));
        }
        // 0.6.3 (HERMES-CODEX): a read-only task's write asks are refused here, before the engine
        // or any card: the member chose read-only on the task's own card.
        if super::acp_chat::is_read_only_session(&key) {
            if let Some(why) = read_only_refusal(ask) {
                return Answer::Now(Verdict::Deny(why));
            }
        }
        let mut reqs = requests(ask, &key, &facts);
        // 0.6.4 (owner A1): a command Core read whole, with nothing in it that always asks and
        // every file it writes inside the session's envelope, is marked checked; only then may
        // the safe-commands rule run it outside Core's sandbox.
        let reading = reqs
            .last()
            .filter(|r| r.class == ActionClass::ShellExec)
            .and_then(|r| command_reading(ask, r.scope.path.as_deref()?));
        if let Some(rd) = &reading {
            for r in reqs
                .iter_mut()
                .filter(|r| r.class == ActionClass::ShellExec)
            {
                r.command_checked =
                    crate::lanes::l2::hic::command_check::checked(&self.engine, r, rd, now);
            }
        }
        let summary = reqs.first().map(|r| r.summary.clone()).unwrap_or_default();
        let decision = combine(decide_in_order(&self.engine, &reqs, now));
        // 0.6.4 (owner C1): what the session reads from now on is untrusted. Marked whatever the
        // answer (the safe direction): a fetch, or a command that reads from the network.
        if class_of(ask) == ActionClass::NetEgress {
            self.sessions
                .mark_tainted(&key, "the agent fetched from the web");
        }
        if reading.as_ref().is_some_and(|r| r.reads_network()) {
            self.sessions
                .mark_tainted(&key, "the agent ran a command that reads from the network");
        }
        match decision {
            Decision::Allow {
                level, record_id, ..
            } => Answer::Now(Verdict::Allow(format!(
                "allowed at {} (record {record_id})",
                level.as_str()
            ))),
            Decision::Deny { reason, .. } => Answer::Now(Verdict::Deny(reason)),
            Decision::Ask {
                approval_id,
                route,
                reason,
            } => {
                let ev = match approval_requested(&approval_id, &key, route, &summary) {
                    Ok(ev) => ev,
                    Err(e) => return Answer::Now(Verdict::Deny(e)),
                };
                // 0.6.3 (AI-6, owner D6): the run is parked on the card with no deadline.
                let view = CardView {
                    card_id: approval_id.clone(),
                    session_id: key,
                    route: ev.route,
                    summary: format!("{summary} ({reason})"),
                    expires_at_ms: None,
                    opened_at_ms: now,
                    detail: None,
                };
                match self.cards.open_card(view, now) {
                    Ok(decided) => {
                        self.events.opened(&ev);
                        Answer::Parked {
                            card_id: approval_id,
                            decided,
                        }
                    }
                    Err(e) => Answer::Now(Verdict::Deny(e)),
                }
            }
        }
    }
}

/// The app's policy once [`install`] ran; until then every request is denied.
static INSTALLED: OnceLock<HicPermissionPolicy> = OnceLock::new();
/// The app's open cards (shared with the commands).
static CARDS: LazyLock<Arc<Cards>> = LazyLock::new(Default::default);

pub fn cards() -> Arc<Cards> {
    CARDS.clone()
}

/// What the host config hands the ACP host: the installed policy, or a deny.
pub struct AppPolicy;

impl PermissionPolicy for AppPolicy {
    fn decide(&self, ask: &PermissionAsk) -> Verdict {
        citrate_acp_host::permission::DenyByDefault.decide(ask)
    }
    fn answer(&self, ask: &PermissionAsk) -> Answer {
        match INSTALLED.get() {
            Some(p) => p.answer(ask),
            None => Answer::Now(self.decide(ask)),
        }
    }
}

struct LiveSessions;

impl SessionFactsSource for LiveSessions {
    fn facts(&self, runtime_id: &str, acp_session_id: &str) -> Option<SessionFacts> {
        let key = format!("{runtime_id}:{acp_session_id}");
        let session = crate::hermes::agent_runtime::session(&key)?;
        Some(SessionFacts {
            agent_id: runtime_id.to_string(),
            harness: harness_of(runtime_id),
            // No ACP launch writes a sandbox launch record yet (L2-WP09 wiring), so no ACP session
            // is in a sandbox and none runs at HIC-3 (the engine caps it). A signed runtime profile
            // runs at HIC-2, inside its envelope, which needs no sandbox (0.6.3 AI-4).
            in_sandbox: false,
            // 0.6.4 (owner C1): tracked for real, no longer always true.
            tainted: session.read_untrusted()
                || crate::lanes::l2::hic::taint::tainted(&key).is_some(),
            workdir: crate::hermes::agent_runtime::session_workdir(&key)
                .and_then(|w| std::fs::canonicalize(w).ok()),
        })
    }

    fn mark_tainted(&self, key: &str, why: &'static str) {
        crate::lanes::l2::hic::taint::mark(key, why);
    }
}

struct AppCardEvents<R: tauri::Runtime>(tauri::AppHandle<R>);

impl<R: tauri::Runtime> CardEvents for AppCardEvents<R> {
    fn opened(&self, ev: &HicApprovalRequested) {
        use tauri::Emitter;
        let _ = self
            .0
            .emit(crate::lanes::l2::hic::ipc::EVENT_APPROVAL_REQUESTED, ev);
    }
}

/// A policy source that adds the session's worktree to the level store's answer, and (0.6.4)
/// the envelope the member granted for that session itself from its card ("Allow for this
/// session"), else (owner C1) the default envelope when the session's folder lies inside one of
/// its folders ("Auto for safe actions" over the workspace).
struct WithWorktree {
    levels: crate::lanes::l2::hic::store::LevelStore,
    /// The sealed envelope store for session envelopes; `None` for forced cards, which always
    /// ask.
    own: Option<OwnEnvelopes>,
}

/// Where a session's own envelope is read and its uses recorded.
struct OwnEnvelopes {
    /// Opens the sealed envelope store (its key is read from the OS keyring, off the main
    /// thread, at the ask).
    open: Box<
        dyn Fn() -> Result<crate::lanes::l2::hic::envelope_store::EnvelopeStore, String>
            + Send
            + Sync,
    >,
    recorder: Box<dyn crate::lanes::l2::hic::store::ChangeRecorder + Send + Sync>,
    /// The folder a session works in (the agent runtime's registry in the app), for the default
    /// envelope's coverage (owner C1).
    workdir: WorkdirOf,
}

/// Looks up the folder a session works in.
type WorkdirOf = Box<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// The app's source for [`OwnEnvelopes::workdir`]: the agent runtime's session folder, canonical.
fn registered_workdir(session_id: &str) -> Option<PathBuf> {
    crate::hermes::agent_runtime::session_workdir(session_id)
        .and_then(|w| std::fs::canonicalize(w).ok())
}

impl WithWorktree {
    fn levels_only(levels: crate::lanes::l2::hic::store::LevelStore) -> Self {
        WithWorktree { levels, own: None }
    }
}

impl crate::lanes::l2::hic::engine::PolicySource for WithWorktree {
    fn policy(
        &self,
        session_id: &str,
        now_ms: u64,
    ) -> crate::lanes::l2::hic::engine::SessionPolicy {
        let mut p = self.levels.policy(session_id, now_ms);
        p.worktree = crate::hermes::agent_runtime::session_worktree(session_id)
            .and_then(|w| std::fs::canonicalize(w).ok());
        if let Some(own) = &self.own {
            let workdir = (own.workdir)(session_id);
            p.envelope = (own.open)()
                .ok()
                .and_then(|s| s.envelope_for_workdir(session_id, workdir.as_deref(), now_ms));
        }
        p
    }

    /// A session envelope's use, write-ahead in the sealed store, with the same check as every
    /// stored envelope, made by the store under its lock: a command runs without asking only
    /// inside Core's sandbox (#1887), or under the safe-commands rule when Core checked it in an
    /// untainted session (0.6.4, owner A1). Without a store this refuses, as the level store does.
    fn consume_envelope(
        &self,
        req: &crate::lanes::l2::hic::action::ActionRequest,
        envelope_id: &str,
        caps: &crate::lanes::l2::hic::envelope::SpendCaps,
        now_ms: u64,
    ) -> Result<u32, String> {
        let Some(own) = &self.own else {
            return self.levels.consume_envelope(req, envelope_id, caps, now_ms);
        };
        (own.open)()?.consume(req, envelope_id, caps, now_ms, own.recorder.as_ref())
    }
}

/// The app's HIC outbox as the engine's recorder.
struct Outbox(&'static crate::hic_records::HicOutbox);

impl crate::lanes::l2::hic::engine::DecisionRecorder for Outbox {
    fn record_allow(
        &self,
        req: &ActionRequest,
        level: crate::lanes::l2::hic::level::HicLevel,
        basis: &crate::lanes::l2::hic::engine::AllowBasis,
        now_ms: u64,
    ) -> Result<String, String> {
        self.0.record_allow(req, level, basis, now_ms)
    }
}

/// Installs the app's policy (L1's start-up hook). Called once; a second call changes nothing.
pub fn install<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<(), String> {
    let store = crate::lanes::l2::hic::store::LevelStore::for_app(app)?;
    let outbox = Outbox(crate::hic_records::outbox_for_app(app)?);
    let _ = FORCED_SOURCE.set(WithWorktree::levels_only(store.clone()));
    // 0.6.3 (AI-4, owner D4): a runtime's signed permission profile answers its asks inside the
    // profile's envelope; everything else is the level store's answer, as before.
    let dir = {
        use tauri::Manager;
        app.path()
            .app_data_dir()
            .map_err(|e| e.to_string())?
            .join("agent")
    };
    let rec_app = app.clone();
    let grants_app = app.clone();
    // 0.6.3 (#1872 follow-up): task sessions check their folder's grant at every ask.
    let task_grants_app = app.clone();
    super::acp_chat::set_grant_reader(Box::new(move || {
        match crate::agent_grants::GrantStore::for_app(&task_grants_app)
            .ok()?
            .load()
        {
            crate::agent_grants::Loaded::Ok(st) => Some(st),
            crate::agent_grants::Loaded::Corrupted(_) => None,
        }
    }));
    let envelopes_app = app.clone();
    let own = OwnEnvelopes {
        open: Box::new(move || {
            let dir = {
                use tauri::Manager;
                envelopes_app
                    .path()
                    .app_data_dir()
                    .map_err(|e| e.to_string())?
                    .join("agent")
            };
            Ok(crate::lanes::l2::hic::envelope_store::EnvelopeStore::open(
                dir,
                Arc::new(crate::ai::OsAiKeyring),
            ))
        }),
        recorder: Box::new(AppHicRecorder(app.clone())),
        workdir: Box::new(registered_workdir),
    };
    let source = crate::lanes::l2::runtime_profile::ProfileSource::new(
        Box::new(WithWorktree {
            levels: store.clone(),
            own: Some(own),
        }),
        store,
        move || {
            crate::lanes::l2::runtime_profile::ProfileStore::open(
                dir.clone(),
                Arc::new(crate::ai::OsAiKeyring),
            )
            .with_rejection_recorder(Arc::new(AppHicRecorder(rec_app.clone())))
        },
    )
    // Review of #1878: the active write grants are read at every answer.
    .with_grants(move |now_ms| {
        crate::lanes::l2::runtime_profile::active_write_grants(&grants_app, now_ms)
    });
    let _ = INSTALLED.set(HicPermissionPolicy {
        engine: HicEngine::new(Box::new(source), Box::new(outbox)),
        sessions: Box::new(LiveSessions),
        cards: cards(),
        events: Box::new(AppCardEvents(app.clone())),
        clock: crate::hic_records::now_ms,
    });
    Ok(())
}

/// Writes a refused-profile record to core's HIC outbox.
struct AppHicRecorder<R: tauri::Runtime>(tauri::AppHandle<R>);

impl<R: tauri::Runtime> crate::lanes::l2::hic::store::ChangeRecorder for AppHicRecorder<R> {
    fn record(&self, ev: crate::hic_records::HicEvent, _now_ms: u64) -> Result<(), String> {
        crate::hic_records::record_for_app(&self.0, ev).map(|_| ())
    }
}

/// **acp_permission_cards**: the open approval cards of ACP sessions.
/// Data source: the in-memory card list ([`Cards`]).
#[tauri::command]
pub fn acp_permission_cards() -> Vec<CardView> {
    cards().list(crate::hic_records::now_ms())
}

/// **acp_permission_decide**: the member's answer on one card, once. `raw_ack` is the member's
/// acknowledgement of raw data, needed to allow a card whose `detail.requiresRawAck` is set.
/// Data source: the in-memory card list ([`Cards`]).
#[tauri::command]
pub fn acp_permission_decide(
    card_id: String,
    allow: bool,
    raw_ack: Option<bool>,
) -> Result<(), String> {
    cards().decide_acked(
        &card_id,
        allow,
        raw_ack == Some(true),
        crate::hic_records::now_ms(),
    )
}

/// L1-WP26a: the HIC decision for one gateway tool call, before it runs.
pub(crate) enum ToolPre {
    /// The member's policy allows it, and its record is written.
    Allow,
    /// A card is open; the member's answer arrives here. `expires_at_ms` is the card's end.
    Card {
        decided: oneshot::Receiver<Verdict>,
        expires_at_ms: u64,
    },
    Deny(String),
}

/// Why a card that Core opens on its own rule is open (every connector write, and another
/// harness's first read of a connector in a session).
pub(crate) const FORCED_REASON: &str = "this call always asks";

/// The policy source a forced card is planned from: the same level store the engine reads.
static FORCED_SOURCE: OnceLock<WithWorktree> = OnceLock::new();

/// What a forced card needs from the member's policy.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Forced {
    Deny(String),
    Card {
        approval_id: String,
        route: ApprovalRoute,
        reason: String,
    },
}

/// Plan a card that opens whatever the matrix says, from the matrix alone. The engine is not
/// asked to decide, so no allow record is written and no envelope use is spent for a call the
/// member may still decline: a refusal stays a refusal, the matrix's own ask keeps its route and
/// reason, and where the matrix would allow, the card says [`FORCED_REASON`].
pub(crate) fn forced_plan(
    source: &dyn crate::lanes::l2::hic::engine::PolicySource,
    req: &ActionRequest,
    now_ms: u64,
) -> Forced {
    use crate::lanes::l2::hic::engine::{approval_id, evaluate, Verdict as Matrix};
    let card = |route, reason| Forced::Card {
        approval_id: approval_id(req, now_ms),
        route,
        reason,
    };
    match evaluate(&source.policy(&req.session_id, now_ms), req, now_ms) {
        Matrix::Deny { reason, .. } => Forced::Deny(reason),
        Matrix::Ask { route, reason } => card(route, reason),
        Matrix::Allow { .. } => card(ApprovalRoute::ControlDecision, FORCED_REASON.to_string()),
    }
}

/// L1-WP26a: decide one gateway tool call with the installed HIC engine and, when it asks or
/// `force_card` is set (every connector write, a first connector read), open the member's card
/// with `detail` on it. A forced card is planned by [`forced_plan`], so the engine records no
/// allow for it. With no policy installed nothing runs.
pub(crate) fn decide_tool(
    req: &ActionRequest,
    detail: super::connector_tools::CardDetail,
    force_card: bool,
) -> ToolPre {
    let Some(p) = INSTALLED.get() else {
        return ToolPre::Deny("no HIC policy is installed, so no connector tool runs".into());
    };
    // 0.6.4 (owner C1): a connected app's tool result is content Core cannot vouch for; the
    // session counts as tainted from this call on, whatever the answer (the safe direction).
    crate::lanes::l2::hic::taint::mark(&req.session_id, "the agent used a connected app's tool");
    let now = (p.clock)();
    let (approval_id, route, reason) = if force_card {
        let Some(source) = FORCED_SOURCE.get() else {
            return ToolPre::Deny("no HIC policy is installed, so no connector tool runs".into());
        };
        match forced_plan(source, req, now) {
            Forced::Deny(reason) => return ToolPre::Deny(reason),
            Forced::Card {
                approval_id,
                route,
                reason,
            } => (approval_id, route, reason),
        }
    } else {
        match p.engine.decide(req, now) {
            Decision::Deny { reason, .. } => return ToolPre::Deny(reason),
            Decision::Allow { .. } => return ToolPre::Allow,
            Decision::Ask {
                approval_id,
                route,
                reason,
            } => (approval_id, route, reason),
        }
    };
    let ev = match approval_requested(&approval_id, &req.session_id, route, &req.summary) {
        Ok(ev) => ev,
        Err(e) => return ToolPre::Deny(e),
    };
    let expires_at_ms = now.saturating_add(CARD_TTL_MS);
    let view = CardView {
        card_id: approval_id,
        session_id: req.session_id.clone(),
        route: ev.route,
        summary: format!("{} ({reason})", req.summary),
        expires_at_ms: Some(expires_at_ms),
        opened_at_ms: now,
        detail: Some(detail),
    };
    match p.cards.open_card(view, now) {
        Ok(decided) => {
            p.events.opened(&ev);
            ToolPre::Card {
                decided,
                expires_at_ms,
            }
        }
        Err(e) => ToolPre::Deny(e),
    }
}

#[cfg(test)]
#[path = "acp_permission_tests.rs"]
mod tests;
