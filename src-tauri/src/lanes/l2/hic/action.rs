//! What an agent asks to do (L2 section 3.1). Core builds an [`ActionRequest`] from the agent's
//! call; `in_sandbox` comes from the session's launch record, never from the agent.

use std::path::{Component, Path, PathBuf};

/// The chain id of the local devnet (anvil's default). A devnet class naming any other chain is a
/// chain effect and goes to the SignatureCeremony.
pub const DEVNET_CHAIN_ID: u64 = 31_337;

/// The kind of effect a request has.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum ActionClass {
    FsRead,
    FsWrite,
    FsDelete,
    ShellExec,
    GitLocal,
    GitPush,
    PackageInstall,
    NetEgress,
    McpRead,
    McpWrite,
    ModelSpend,
    ChainRead,
    ChainTxPropose,
    DevnetDeploy,
    DevnetTx,
    Publish40204,
    FaucetRequest,
    GrantChange,
    KeyOp,
    HicLevelChange,
}

impl ActionClass {
    /// Every class.
    pub const ALL: [ActionClass; 20] = [
        ActionClass::FsRead,
        ActionClass::FsWrite,
        ActionClass::FsDelete,
        ActionClass::ShellExec,
        ActionClass::GitLocal,
        ActionClass::GitPush,
        ActionClass::PackageInstall,
        ActionClass::NetEgress,
        ActionClass::McpRead,
        ActionClass::McpWrite,
        ActionClass::ModelSpend,
        ActionClass::ChainRead,
        ActionClass::ChainTxPropose,
        ActionClass::DevnetDeploy,
        ActionClass::DevnetTx,
        ActionClass::Publish40204,
        ActionClass::FaucetRequest,
        ActionClass::GrantChange,
        ActionClass::KeyOp,
        ActionClass::HicLevelChange,
    ];

    /// Reads: the only classes HIC-0 allows (H-4).
    pub fn is_read_only(self) -> bool {
        matches!(
            self,
            ActionClass::FsRead | ActionClass::McpRead | ActionClass::ChainRead
        )
    }

    /// Chain effects: always the SignatureCeremony, never `Allow` (H-1, 04 L-1).
    pub fn is_chain_effect(self) -> bool {
        matches!(
            self,
            ActionClass::ChainTxPropose | ActionClass::Publish40204 | ActionClass::KeyOp
        )
    }

    /// Changes to the member's own controls: always an HIC-1 control decision (H-2, 04 L-1).
    pub fn is_member_control(self) -> bool {
        matches!(self, ActionClass::GrantChange | ActionClass::HicLevelChange)
    }

    /// Classes an HIC-2 envelope may authorize. Chain effects, key operations, grant changes and
    /// level changes never are.
    pub fn envelope_eligible(self) -> bool {
        !(self.is_read_only() || self.is_chain_effect() || self.is_member_control())
    }

    /// Classes HIC-3 runs freely when they stay inside the sandbox and the session worktree.
    pub fn sandbox_contained(self) -> bool {
        matches!(
            self,
            ActionClass::FsWrite
                | ActionClass::FsDelete
                | ActionClass::ShellExec
                | ActionClass::GitLocal
                | ActionClass::PackageInstall
                | ActionClass::DevnetDeploy
                | ActionClass::DevnetTx
        )
    }

    /// Classes whose `scope.path` is the target (strictly inside a root), as opposed to a working
    /// folder (the root itself is allowed).
    pub fn path_is_target(self) -> bool {
        matches!(self, ActionClass::FsWrite | ActionClass::FsDelete)
    }

    /// Classes that must name a path to be covered by a sandbox or an envelope.
    pub fn needs_path(self) -> bool {
        matches!(
            self,
            ActionClass::FsWrite
                | ActionClass::FsDelete
                | ActionClass::ShellExec
                | ActionClass::GitLocal
                | ActionClass::GitPush
                | ActionClass::PackageInstall
        )
    }
}

/// Where the effect lands.
///
/// `path` must be canonical when Core builds the request (symlinks resolved, as `realpath`
/// gives it): the engine's containment check is lexical, so a symlink inside a worktree or an
/// envelope root that points outside it would otherwise pass. At HIC-3 the OS sandbox is the
/// second wall; at HIC-2 there is none, so the caller's canonical path is the only one.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ActionScope {
    pub path: Option<PathBuf>,
    pub host: Option<String>,
    pub chain_id: Option<u64>,
    pub tool: Option<String>,
}

/// What the effect costs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ActionCost {
    pub micro_usd: u64,
    pub wei: u128,
    pub ops: u32,
    pub wall_ms: u64,
}

/// The agent harness a session runs.
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub enum Harness {
    Hermes,
    Codex,
    ClaudeAgent,
    GeminiCli,
    GrokBuild,
    Goose,
    MuseCode,
    Other(String),
}

impl Harness {
    /// The 0.6.0 ACP set (owner 2026-11-28: Hermes, Codex, Claude Agent, Gemini CLI, goose). Any
    /// other harness runs at HIC-1 at most.
    pub fn in_release_set(&self) -> bool {
        matches!(
            self,
            Harness::Hermes
                | Harness::Codex
                | Harness::ClaudeAgent
                | Harness::GeminiCli
                | Harness::Goose
        )
    }

    fn tag(&self) -> &str {
        match self {
            Harness::Hermes => "hermes",
            Harness::Codex => "codex",
            Harness::ClaudeAgent => "claude-agent",
            Harness::GeminiCli => "gemini-cli",
            Harness::GrokBuild => "grok-build",
            Harness::Goose => "goose",
            Harness::MuseCode => "muse-code",
            Harness::Other(name) => name,
        }
    }
}

/// One request from an agent.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ActionRequest {
    pub session_id: String,
    pub agent_id: String,
    pub harness: Harness,
    pub class: ActionClass,
    pub scope: ActionScope,
    pub cost: ActionCost,
    /// The context holds untrusted content (HGW-1).
    pub tainted: bool,
    /// Set by core from the session's launch record, never by the agent.
    pub in_sandbox: bool,
    /// 0.6.4 (owner A1, 2026-12-18): set only by Core's own request builders, when Core read the
    /// whole command ([`super::command_check`]), found nothing in it that always asks, and every
    /// file it names for writing or deleting is inside the session's envelope. Only then may an
    /// envelope with the safe-commands rule run it outside Core's sandbox. False everywhere else.
    pub command_checked: bool,
    pub summary: String,
}

impl ActionRequest {
    /// The class the engine judges. A request that names any chain other than the local devnet
    /// is a chain effect whatever class it claims (a mislabelled publish never runs as devnet
    /// work), and a devnet class that names no chain is one too; a read stays a read.
    pub fn effective_class(&self) -> ActionClass {
        match self.scope.chain_id {
            Some(id) if id != DEVNET_CHAIN_ID => match self.class {
                c if c.is_chain_effect() || c.is_read_only() => c,
                _ => ActionClass::ChainTxPropose,
            },
            None if matches!(
                self.class,
                ActionClass::DevnetDeploy | ActionClass::DevnetTx
            ) =>
            {
                ActionClass::ChainTxPropose
            }
            _ => self.class,
        }
    }

    /// Bytes that identify this request, for the approval id. Every field is length-prefixed.
    pub(crate) fn identity_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut put = |b: &[u8]| {
            out.extend_from_slice(&(b.len() as u64).to_be_bytes());
            out.extend_from_slice(b);
        };
        put(self.session_id.as_bytes());
        put(self.agent_id.as_bytes());
        put(self.harness.tag().as_bytes());
        put(format!("{:?}", self.class).as_bytes());
        let path = self
            .scope
            .path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        put(format!("{path:?}").as_bytes());
        put(format!("{:?}", self.scope.host).as_bytes());
        put(format!("{:?}", self.scope.chain_id).as_bytes());
        put(format!("{:?}", self.scope.tool).as_bytes());
        put(format!("{:?}", self.cost).as_bytes());
        put(&[
            u8::from(self.tainted),
            u8::from(self.in_sandbox),
            u8::from(self.command_checked),
        ]);
        put(self.summary.as_bytes());
        out
    }
}

/// An absolute path with no `..` component (Rust drops interior `.` when it splits a path). The
/// engine is pure: it never resolves symlinks; the OS sandbox enforces the real boundary.
pub fn is_clean_absolute(p: &Path) -> bool {
    p.is_absolute()
        && p.components().all(|c| {
            matches!(
                c,
                Component::RootDir | Component::Prefix(_) | Component::Normal(_)
            )
        })
}

/// Whether `p` lies under `root`: strictly under it when `strict`, else `root` itself counts.
/// Both must be clean absolute paths.
pub fn is_inside(root: &Path, p: &Path, strict: bool) -> bool {
    is_clean_absolute(root) && is_clean_absolute(p) && p.starts_with(root) && !(strict && p == root)
}
