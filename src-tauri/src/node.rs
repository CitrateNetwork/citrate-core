//! citrate-core — NodeDomain: the real citrate-node under the SidecarSupervisor
//! (CORE-C1.1). @rule8 · encrypted data dir + keyring storage key.
//!
//! This wires the `NodeDomain { status(); start(); stop() }` bridge seam to a
//! REAL `citrate` node spawned through [`crate::supervisor::Supervisor`]:
//!
//! - **`start`** mints/loads a 32-byte storage master key from the OS keyring
//!   (the A2 custody keyring pattern — never on disk in clear), then spawns the
//!   bundled `citrate` binary under the supervisor with an explicit `--data-dir`
//!   and the storage key handed in through an owner-only key file whose PATH is in
//!   `CITRATE_STORAGE_KEY_FILE` (the key itself is never in the child's env or argv).
//!   The node opens its RocksDB encrypted-at-rest (AES-256-GCM per value) with
//!   that key, so a raw-disk grep of the data dir yields ciphertext.
//! - **`status`** reads the node's REAL sync state from its local JSON-RPC
//!   (`eth_blockNumber` → height, `net_peerCount` → peers) — no fabricated
//!   numbers (Rule 1). When the node is not running or its RPC is not yet up,
//!   status reflects the supervisor state honestly (Off/Starting/Backoff/…).
//! - **`stop`** releases the supervisor: SIGTERM → grace → SIGKILL, no orphan.
//!
//! ## @rule8 — where the storage key lives
//! The key is minted with `OsRng` on first `start`, stored under keyring account
//! [`KEYRING_NODE_STORAGE_ACCOUNT`] in service `ai.citrate.core` (the same
//! service the custody vault uses), and is held in memory only as a
//! [`Zeroizing`] hex string for the duration of the spawn call. It is handed to
//! the child as an owner-only (0600) key file in an owner-only per-install directory inside
//! the per-user runtime directory (`$XDG_RUNTIME_DIR` on Linux, the per-user temporary
//! directory from `confstr(_CS_DARWIN_USER_TEMP_DIR)` on macOS, `%LOCALAPPDATA%\Temp` on
//! Windows), which is not part of backups and is cleared at logout or reboot. Only when no
//! usable runtime directory exists does it fall back to an owner-only directory next to the
//! data dir (`NodeManager::storage_key_path`). It is written at start and removed at stop; the
//! child's env carries only the file's PATH (`CITRATE_STORAGE_KEY_FILE`), so the
//! key is not in the child's process environment, in anything the child starts,
//! or in a crash report that captures env, and argv never carries it (`ps`). The
//! file stays while the supervisor runs because a supervised restart re-reads it.
//! The key is never written to the data dir or a config file.
//!
//! ## C1.0b-1 — node restart policy (decided here)
//! A citrate-node that legitimately restarts (config reload, transient network
//! blip, an OS OOM-kill under memory pressure) must NEVER be driven to a
//! permanent `Failed` state, while a genuinely broken node (bad binary, corrupt
//! data dir, instant crash-loop) must still hit the fork-bomb bound. The
//! supervisor's F-1 sliding-window design already does exactly this: the
//! consecutive-failure counter resets to 0 once a respawned child stays
//! `Running` for `healthy_after`. We therefore tune, for the node specifically,
//! a LONGER `healthy_after` (`NODE_HEALTHY_AFTER`, 90s) than the supervisor
//! default (30s): initial-sync + peer-discovery + genesis-open can take tens of
//! seconds, so 30s risked counting a slow-but-healthy boot as "not yet healthy"
//! and letting the counter climb across legitimate restarts. 90s comfortably
//! exceeds a healthy node's cold-start, so any node that reaches steady state
//! resets its failure budget; a node that cannot stay up 90s is genuinely
//! broken and is still bounded by `max_retries`. We keep the default bounded
//! exponential backoff + `max_retries` (the fork-bomb cap). No change to the
//! supervisor state machine or the TLA+ model is required — this is a config
//! tuning of an existing, already-modelled parameter, not a new transition.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime, State};
use zeroize::Zeroizing;

use crate::custody::{Keyring, OsKeyring};
use crate::mining_gate::{MiningHold, NodeRun, RearmWait};
use crate::node_holder::NodeBlocker;
use crate::rpc::{HttpTransport, RpcClient};
use crate::startup_barrier::StartupBarrier;
use crate::supervisor::{
    BackoffPolicy, LogLine, SidecarSpec, Supervisor, SupervisorConfig, SupervisorState,
};

/// OS keyring account for the node's 32-byte storage-at-rest master key. Lives
/// in the same service (`ai.citrate.core`) as the custody vault master, under a
/// distinct account so the two never collide.
const KEYRING_NODE_STORAGE_ACCOUNT: &str = "node-storage-key";

/// Length of the storage master key (32 bytes = AES-256).
const STORAGE_KEY_LEN: usize = 32;

/// C1.0b-1: the node's sustained-healthy window (see the module doc). Longer
/// than the supervisor default so a slow-but-healthy cold start is not mistaken
/// for a failure, and legitimate restarts always reset the failure budget.
const NODE_HEALTHY_AFTER: Duration = Duration::from_secs(90);

/// 0.6.7: how long a stop waits after SIGTERM before SIGKILL, for the node only. The supervisor
/// default (5 s) is shorter than the node's own shutdown (flushing and closing its chain
/// database), so every stop, arm and disarm respawn killed it mid-shutdown.
const NODE_STOP_GRACE: Duration = Duration::from_secs(30);

/// How long a node stop blocks joining the supervisor's monitor thread: past the stop grace, so
/// the stop returns only once the old process has exited and a respawn never finds the chain
/// database still held by it (the supervisor default, 15 s, is shorter than the grace).
const NODE_JOIN_TIMEOUT: Duration = Duration::from_secs(45);

/// The default local RPC URL the spawned node serves (from the bundled testnet
/// config: `[rpc] listen_addr = "0.0.0.0:8545"`, reachable on loopback). Kept
/// distinct from the remote `rpc.citrate.ai` used by the wallet ceremony — this
/// one points at OUR local node's status surface.
pub(crate) const NODE_LOCAL_RPC_URL: &str = "http://127.0.0.1:8545";

/// The env var naming the owner-only file the node reads its 32-byte storage key
/// from (hex). Matches the node-side `at_rest_encryption_from_env` (citrate-chain
/// node/src/main.rs). The inline `CITRATE_STORAGE_KEY` env is never set by the app.
const NODE_STORAGE_KEY_FILE_ENV: &str = "CITRATE_STORAGE_KEY_FILE";

/// The key file's name, inside an owner-only (0700) directory next to the node data dir
/// (outside it, so a chain-data reset never touches it).
const NODE_STORAGE_KEY_FILE: &str = "storage.key";

/// CONSENSUS-CRITICAL launch env the fleet producer runs (DGX_NODE_SYNC_WEDGE_RESPONSE
/// 2026-07-22). VALIDATOR-S1 / §R' epoch-reward + validator-registry snapshot are OFF
/// by default (`citrate-chain node/src/main.rs:2506`: activates only on
/// `CITRATE_VALIDATOR_REGISTRY` + `_ACTIVATION_HEIGHT`). Without these the app node
/// computes a DIFFERENT state root than the fleet once §R' bites (first divergence at
/// block 2,580, after activation-2000) and the receive-path root check rejects the
/// block — the observed sync wedge. These MUST match the fleet producer's systemd env
/// (`rpc-1` 142.93.58.145) exactly.
const NODE_BLOCK_V2_ENV: &str = "CITRATE_BLOCK_V2";
const NODE_VALIDATOR_ACTIVATION_HEIGHT_ENV: &str = "CITRATE_VALIDATOR_ACTIVATION_HEIGHT";
const NODE_VALIDATOR_REGISTRY_ENV: &str = "CITRATE_VALIDATOR_REGISTRY";
/// v2 execute-on-receive is DEFAULT ON since the 2026-07-21 SRP reroll; set explicitly
/// for parity with the fleet + clarity.
const NODE_BLOCK_V2_VALUE: &str = "1";
/// The fleet's validator activation height (fleet systemd env).
///
/// `2000`, read live from rpc-1 (142.93.58.145) on 2026-09-12 — both the running
/// `citrate-node` process env and the `citrate-node.service.d/reroll.conf` drop-in —
/// after the **`srp-s5-diskfix` reroll** recovered a disk-full halt. That reroll RESET
/// the fleet activation to `2000` (the chain crossed 2000 without the producer halting).
///
/// CONSENSUS-CRITICAL: this MUST equal the fleet's `CITRATE_VALIDATOR_ACTIVATION_HEIGHT`
/// exactly, or the app node computes a different state root once §R' reward settlement
/// bites and SILENTLY FORKS. On THIS chain:
///   - app node at `2000`     → settles §R' from block 2000, matches the fleet → syncs clean.
///   - app node at `1000000`  → does NOT settle the reward the fleet settles from 2000
///     → forks at block 2000. This is exactly why **v0.2.6
///     (which shipped `1000000`) is SUPERSEDED and cannot sync
///     this chain.**
///
/// History: was `1000000` for the 2026-09-07 chain (where the fleet ran `1000000`, so a
/// bundled `2000` forked); the sign flipped with the 2026-09-12 reroll. This value is
/// READ from the fleet, never guessed — a re-roll can move it and the failure mode is a
/// silent fork, so re-verify against the fleet after ANY future reroll.
const NODE_VALIDATOR_ACTIVATION_HEIGHT_VALUE: &str = "2000";
/// The live ValidatorRegistry on chain 40204 — canonical
/// `citrate-chain/contracts/addresses/40204.json` (`ValidatorRegistry`), the same
/// address the fleet producer runs.
/// From the generated 40204 book (`crate::addresses`) — the SAME source
/// `grant_status` reads, so the node env and the app's reads cannot disagree.
fn node_validator_registry_value() -> &'static str {
    crate::addresses::validator_registry()
}
/// SYNC-S1 D3 (`citrate-chain node/src/dag_prune.rs`): bound the in-memory DAG
/// store. D1 removed the Θ(N²) blue-ancestry retention that OOM-killed followers
/// in the 9k–15k range (our node froze at 14840); D3 caps the remaining O(N)
/// growth (~16 KB/block → a desktop follower runs out near 150k blocks). Pruning
/// is opt-in and a no-op unless this env is set, so the app owns it — a long-lived
/// desktop follower must set it or it re-hits the memory wall. The value is a
/// retain window in blocks; the node clamps to a 1_000 floor (10× MAX_REORG_DEPTH),
/// and `block_serve` reads the CHAIN store, so pruning the DAG store never affects
/// what this node can serve to peers. 10_000 = 100× the deepest revertible reorg.
/// ⛔ **DELIBERATELY NOT SET.** Retained as a named constant so the
/// `debug_assert!` in `build_spec` can name it, and so anyone tempted to re-add
/// it lands on this comment first.
///
/// Setting this is what made a fresh node unable to cold-sync past block 54,600
/// on 40204 — the bug escalated as chain PR #144. The reasoning below (bound the
/// DAG store or a desktop follower OOMs) is CORRECT in general and WRONG on this
/// chain, for one specific reason:
///
///   block 54,600  `0xb3b1ee47…`  mergeParentHashes: []
///   block 54,601  `0xa267188c…`  mergeParentHashes: ["0x175fdf2b…"]
///   `0x175fdf2b…` is at **height 32**
///
/// Block 54,601 merges a parent 54,569 blocks below itself — an artefact of the
/// 2026-07-27 concurrent-producer fork, produced before any rule bounded
/// merge-parent depth. With a 10,000 retain window at applied height 54,600 the
/// pruning point is 44,600, so height 32 is deleted and admission of 54,601 fails
/// `MissingParent` FOREVER: blocks stored, applied head frozen, the same range
/// re-imported every ~2 s. No fleet node sets this, which is the only reason the
/// fleet was unaffected.
///
/// Proven both ways by chain PR #145 (`node/src/dag_prune.rs`):
/// `no_pruning_admits_the_deep_merge_parent_that_wedges_a_pruned_node` passes,
/// `merge_block_referencing_a_pruned_parent_is_rejected_not_scored` reproduces
/// the failure. The two differ only in whether a prune pass ran.
///
/// **The memory concern is real and now unmitigated**: an unpruned desktop
/// follower still grows ~16 KB/block and will approach the wall the original
/// comment warned about. Accepted deliberately — a node that cannot sync at all
/// is strictly worse than one that syncs and needs an occasional restart.
///
/// **Before re-enabling**, one of:
///   * chain-side: the bounded blue-set walk from
///     `handoffs/PRUNE_MERGE_PARENT_BOUND_SPEC.md` lands (MP-DEPTH #138 is now
///     active past height 100,000, which was its precondition); or
///   * a retain window proven larger than the deepest merge in pre-100,000
///     history. 60,000 would cover the one known anomaly, but an EXHAUSTIVE scan
///     is required first — the 28-height sample that found 54,601 is not proof
///     that it is the only one, and a block at height 99,000 merging genesis
///     would need a 99,000 window.
const NODE_DAG_PRUNE_RETAIN_ENV: &str = "CITRATE_DAG_PRUNE_RETAIN";

/// The node's log filter. The node (citrate-chain `node/src/logging.rs`) builds its tracing
/// `EnvFilter` from `RUST_LOG` when it is set, and from `info` when it is not.
const NODE_LOG_ENV: &str = "RUST_LOG";

/// The node's own filter when `RUST_LOG` is unset (citrate-chain `LogConfig::default`, `info`,
/// no module levels; Core sets no `LOG_FORMAT`).
const NODE_LOG_DEFAULT: &str = "info";

/// The tracing target of the TOK1B settlement notices: the module path of citrate-chain
/// `core/execution/src/executor/mergeset.rs` (crate `citrate-execution`, `executor::mergeset`),
/// checked at the shipped node rev db6981ac.
const NODE_LOG_QUIET_TARGET: &str = "citrate_execution::executor::mergeset";

/// Owner decision 2026-12-13 (0.6.1, no node rebuild): while TOK1B producers are unbound
/// (runbook J2) the 0.6.0 node logs `TOK1B settlement @ <h>: proposer <key> has no payee (...)`
/// as a WARN on every block (a canary sync: 301k lines, 165 MB over 22.5k blocks). This
/// directive keeps only ERROR from that one module. It also hides that module's other events,
/// none of them an ERROR at db6981ac: the INFO "recorded the genesis hash" and the WARNs for a
/// genesis-hash recorder without code or a panicked recordGenesisHash call, a coinbase that is
/// not the operator owner, no payee resolved, a non-staker coinbase or a codeless coinbase
/// (legacy settlement), REVM value semantics inactive, and a payout call that reverted or
/// panicked. In every one of those cases the share stays in the pool, which is consensus and
/// unchanged; only the log line is dropped. Every other target keeps its WARN and ERROR. The
/// node fix (citrate-chain#660, WARN once per proposer) ships with the next node update, and
/// this directive can go with it.
const NODE_LOG_QUIET_DIRECTIVE: &str = "citrate_execution::executor::mergeset=error";

/// The `RUST_LOG` the node is spawned with, given the member's own `RUST_LOG` (Core's
/// environment, which the child would otherwise inherit).
///
/// - Unset or blank: the node's default (`info`) plus [`NODE_LOG_QUIET_DIRECTIVE`].
/// - Set: the member's value with [`NODE_LOG_QUIET_DIRECTIVE`] appended. EnvFilter applies the
///   most specific target, so the directive wins over a broader one the member sets (`debug`,
///   `citrate_execution=debug`).
/// - Set and naming [`NODE_LOG_QUIET_TARGET`] itself (`...::mergeset=warn`, or the bare target):
///   the member's value as it is. A member who names that exact target asked for its lines.
fn node_log_env(member: Option<&str>) -> (String, String) {
    let value = match member.map(str::trim).filter(|v| !v.is_empty()) {
        None => format!("{NODE_LOG_DEFAULT},{NODE_LOG_QUIET_DIRECTIVE}"),
        Some(v) if names_log_target(v, NODE_LOG_QUIET_TARGET) => v.to_string(),
        Some(v) => format!("{v},{NODE_LOG_QUIET_DIRECTIVE}"),
    };
    (NODE_LOG_ENV.to_string(), value)
}

/// Whether an EnvFilter string has a directive for exactly `target` (`target`, or `target=level`).
fn names_log_target(filter: &str, target: &str) -> bool {
    filter
        .split(',')
        .map(|d| d.trim().split('=').next().unwrap_or_default().trim())
        .any(|t| t == target)
}

/// CONSENSUS-CRITICAL: the consensus env the node is spawned with on `network`.
///
/// `CITRATE_BLOCK_V2` always (v2 execute-on-receive, as the fleet runs). The validator overrides
/// (`CITRATE_VALIDATOR_ACTIVATION_HEIGHT` + `CITRATE_VALIDATOR_REGISTRY`) only where the genesis
/// does not compile them: on r1005 the env is the only source, and the node forks the state root
/// without the fleet's values (see the const docs + DGX_NODE_SYNC_WEDGE_RESPONSE_2026-07-22). On a
/// genesis with compiled activations (r1006: `compiledActivations` in `network/profiles.json`,
/// citrate-chain `genesis::resolve_validator_registry`) the compiled table decides, an env value
/// may only repeat it and any other value refuses to start (r1006 compiles 1000; r1005's 2000
/// would stop the node), so none is passed. This is the only place the overrides are set
/// (tripwire in node_tests.rs).
fn node_consensus_env(
    network: Option<&crate::network_profile::ReadyNetwork>,
) -> Vec<(String, String)> {
    let mut env = vec![(
        NODE_BLOCK_V2_ENV.to_string(),
        NODE_BLOCK_V2_VALUE.to_string(),
    )];
    if !network.is_some_and(|n| n.node_genesis.compiled_activations) {
        env.push((
            NODE_VALIDATOR_ACTIVATION_HEIGHT_ENV.to_string(),
            NODE_VALIDATOR_ACTIVATION_HEIGHT_VALUE.to_string(),
        ));
        env.push((
            NODE_VALIDATOR_REGISTRY_ENV.to_string(),
            node_validator_registry_value().to_string(),
        ));
    }
    env
}

/// Fail closed (RC52): a `node.toml` already in the data dir is kept across restarts (operator
/// edits survive), so the genesis profile it names is checked against the network's before every
/// start. It must name the network's genesis profile, or none where the node builds that genesis
/// by default (`nodeDefault`: every r1005 config written before 0.5.2). Anything else would make
/// the node build another block 0, so the start is refused with what to do.
fn check_node_config_genesis(
    cfg: &str,
    network: &crate::network_profile::ReadyNetwork,
) -> std::result::Result<(), String> {
    let want = &network.node_genesis;
    let table: toml::Table = cfg
        .parse()
        .map_err(|e| format!("node.toml is not valid TOML: {e}"))?;
    let named = table
        .get("chain")
        .and_then(|c| c.get("genesis_profile"))
        .map(|v| v.as_str().map(str::to_string).ok_or_else(|| v.to_string()));
    match named {
        Some(Ok(n)) if n == want.name => Ok(()),
        None if want.node_default => Ok(()),
        other => {
            let got = match other {
                Some(Ok(n)) => format!("genesis_profile = {n:?}"),
                Some(Err(v)) => format!("genesis_profile = {v}"),
                None => "no genesis_profile".to_string(),
            };
            Err(format!(
                "node.toml names {got}, but network {:?} needs [chain] genesis_profile = {:?} \
                 (block 0 {}); move node.toml aside and start again to write a new one",
                network.id, want.name, want.genesis_hash
            ))
        }
    }
}

/// Node-side errors surfaced to the bridge as strings.
#[derive(Debug)]
pub enum NodeError {
    /// The OS keyring is unreachable (fail closed — never spawn without a key).
    Keyring(String),
    /// The bundled node binary could not be located.
    BinaryNotFound(String),
    /// The supervisor refused to start the node (thread/spawn failure).
    Spawn(String),
    /// The node is already running (idempotent-start guard).
    AlreadyRunning,
    /// The node data could not be matched to the book's genesis (bad book
    /// genesis, a live node holding the old chain, or a failed reset). Fail
    /// closed: the node is not started.
    Genesis(crate::node_genesis::GenesisGateError),
    /// SCL-S0.6: another process holds the chain database or a node port. The node was not
    /// started and nothing was deleted; the holder is named in the message and in
    /// [`NodeStatus::blocked`].
    Blocked(NodeBlocker),
    /// SCL-S8.5a: the startup cleanup of processes from an earlier run has not finished, so
    /// no node spawn is admitted yet.
    StartupCleanupPending,
    /// The holder check itself failed (for example the lock file could not be opened).
    HolderCheck(String),
    /// K6: the network this build targets is not set (or its profile is invalid), so there is
    /// nothing to sync. Fail closed: nothing in the data dir is touched and no node starts.
    Network(crate::network_profile::ProfileError),
    /// RC52: the existing `node.toml` names another genesis profile than the network's, so the
    /// node would build another block 0. Fail closed: no node starts.
    NodeConfig(String),
    /// V60 SVC-1 (review M1): another Citrate Core process (the app or the background service)
    /// owns the node; this one does not start a second node over the same data dir.
    Owner(crate::lanes::l0::node_owner::OwnerError),
}

impl std::fmt::Display for NodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NodeError::Keyring(m) => write!(f, "node keyring error: {m}"),
            NodeError::BinaryNotFound(m) => write!(f, "node binary not found: {m}"),
            NodeError::Spawn(m) => write!(f, "node spawn error: {m}"),
            NodeError::AlreadyRunning => write!(f, "node already running"),
            NodeError::Genesis(e) => write!(f, "{e}"),
            NodeError::Blocked(b) => write!(f, "{b}"),
            NodeError::StartupCleanupPending => write!(
                f,
                "the node was not started: startup cleanup of processes from an earlier run \
                 has not finished yet; try again in a moment"
            ),
            NodeError::HolderCheck(m) => write!(
                f,
                "the node was not started: could not check whether another process holds the \
                 chain database: {m}"
            ),
            NodeError::Network(e) => write!(f, "the node was not started: {e}"),
            NodeError::NodeConfig(m) => write!(f, "the node was not started: {m}"),
            NodeError::Owner(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for NodeError {}

type Result<T> = std::result::Result<T, NodeError>;

/// The bridge status shape — mirrors `NodeDomain.status()` in domains.ts:
/// `{ state, peers, height, syncPct }`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NodeStatus {
    /// "stopped" | "starting" | "running" | "restarting" | "failed" — the
    /// supervisor state mapped to the bridge vocabulary.
    pub state: String,
    /// Live peer count from `net_peerCount` (0 when RPC not reachable yet).
    pub peers: u64,
    /// Distinguishes an observed zero from a failed local net_peerCount.
    #[serde(rename = "peersRead", default)]
    pub peers_read: bool,
    /// Head height from `eth_blockNumber` (0 when RPC not reachable yet).
    pub height: u64,
    /// Bounded sync-progress percentage in [0, 100]. Honest: when we cannot
    /// determine a target height over the local RPC we report progress as a
    /// function of the observed head only if a target is known, else 0 while
    /// `starting`/unsynced and 100 once the node reports itself not syncing.
    #[serde(rename = "syncPct")]
    pub sync_pct: f64,
    /// A one-line notice for the member, set after this session's start reset
    /// the chain data for a new genesis ([`crate::node_genesis::CHAIN_RESET_NOTICE`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    /// SCL-S0.6: set when the last start was refused because another process holds the chain
    /// database or a node port; names the holder (pid, path) and the action. Cleared by the
    /// next start attempt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<NodeBlocker>,
    /// Whether the block producer is armed (omitted while it is not).
    #[serde(
        rename = "miningArmed",
        skip_serializing_if = "std::ops::Not::not",
        default
    )]
    pub mining_armed: bool,
    /// Why block production is held, from the last mining-gate check (see
    /// [`crate::mining_gate`]). Omitted when production is armed or was never requested.
    #[serde(rename = "miningHold", skip_serializing_if = "Option::is_none")]
    pub mining_hold: Option<String>,
    /// CORE-N4: the node's own `citrate_nodeIdentity.syncState` (local RPC); omitted when the node
    /// does not report one (nodes before r1007) or is not answering.
    #[serde(rename = "syncState", skip_serializing_if = "Option::is_none", default)]
    pub sync_state: Option<crate::sync_truth::NodeSyncState>,
    /// CORE-N4: the head heights the node's peers announced (`net_peerInfo[].headHeight`, local
    /// RPC); omitted when the node does not expose them.
    #[serde(rename = "peerTips", skip_serializing_if = "Option::is_none", default)]
    pub peer_tips: Option<Vec<u64>>,
    /// 0.5.7: the node keeps exiting on start with the same error (the supervisor's crash records,
    /// read from the node's own stderr): the error line, its kind and how many times in a row.
    /// The supervisor keeps retrying with backoff meanwhile. Omitted when there is no such loop.
    #[serde(rename = "crashLoop", skip_serializing_if = "Option::is_none", default)]
    pub crash_loop: Option<citrate_core_kit::crash_loop::CrashLoop>,
}

/// Map a [`SupervisorState`] to the bridge state vocabulary the surface renders.
fn map_state(state: &SupervisorState) -> &'static str {
    match state {
        SupervisorState::Off => "stopped",
        SupervisorState::Starting => "starting",
        SupervisorState::Running => "running",
        SupervisorState::Backoff { .. } => "restarting",
        SupervisorState::Failed => "failed",
    }
}

/// What a refused mint says (the background service holds the node start with it and retries).
pub(crate) const MINT_REFUSED: &str =
    "the keyring has no node storage key for this data, which is \
     already encrypted; waiting for the keyring to unlock";

/// Whether `data_dir` already holds encrypted node data: the node's at-rest key commitment
/// (`encryption.meta`) or any RocksDB file (`node_genesis::chain_db_entries`; the database sits
/// directly in the data dir). An unreadable dir counts as holding data (refuse, never mint).
pub(crate) fn holds_encrypted_data(data_dir: &Path) -> bool {
    if data_dir.join("encryption.meta").exists() {
        return true;
    }
    if !data_dir.exists() {
        return false;
    }
    crate::node_genesis::chain_db_entries(data_dir).map_or(true, |e| !e.is_empty())
}

/// A network read may complete after a restart or account switch. A stale
/// result cannot authorize a promotion or supply the new account's notice.
/// A safety hold on an armed producer still disarms it.
#[derive(Default)]
struct ProductionNotices {
    generation: u64,
    current: Option<ProductionNotice>,
}

/// A supervised child can change without the manager invoking `start_inner`.
/// A cached success must never certify a replacement follower.
#[derive(Clone)]
struct GateSample {
    run: Option<NodeRun>,
    verdict: std::result::Result<(), MiningHold>,
    at: std::time::Instant,
}

/// Last follower check, or the reason for the current retry window. Keep only
/// typed local evidence. A later retry must not turn a historical gap into
/// a claim that a currently synced follower is still behind.
enum ProductionNotice {
    Check(MiningHold),
    Pause(MiningHold),
}

impl ProductionNotice {
    fn reason(&self) -> String {
        use MiningHold::*;
        let Self::Pause(hold) = self else {
            return String::new();
        };
        match hold {
            Behind { local, tip } => {
                format!("The node fell behind at block {local}. The network was at {tip}.")
            }
            NodeRpcDown => "Core could not read the local node.".into(),
            NetworkUnreachable => "Core could not verify the network head.".into(),
            NetworkStalled { age_secs } => format!("The latest network block was {age_secs}s old."),
            OnAnotherBranch { height } => {
                format!("The block at {height} differed from the network.")
            }
            TooFewPeers { peers: 1 } => "Only one peer was confirmed.".into(),
            TooFewPeers { peers } => format!("Core confirmed {peers} peers."),
            TooFewProducers { others: 1 } => "Only one other producer was confirmed.".into(),
            TooFewProducers { others } => format!("Core confirmed {others} other producers."),
            NoProducerPathOnNetwork => "Production was unavailable on this network.".into(),
            NoCoinbase | NotAProducer | NotEnrolled(_) | ProducerUnread => {
                "Core could not confirm production eligibility.".into()
            }
            RearmBackoff { .. } => String::new(),
        }
    }
}

/// The node manager: owns the keyring seam, the resolved binary + data dir, the
/// local RPC url, and (while running) a live [`Supervisor`]. Managed as Tauri
/// state; `status`/`start`/`stop` are called from the invoke commands.
pub struct NodeManager {
    keyring: Box<dyn Keyring>,
    /// The bundled node binary path (resolved from the Tauri resource dir or a
    /// dev/stub override).
    bin: PathBuf,
    /// The node's encrypted data dir (inside the app data dir).
    data_dir: PathBuf,
    /// Where crash records are appended.
    crash_record_path: PathBuf,
    /// The local RPC url to poll for real height/peers.
    rpc_url: String,
    /// The live supervisor, present only while the node is running.
    sup: Mutex<Option<Supervisor>>,
    /// W1.5 — the coinbase (reward/staker) address the node mines to, when known.
    /// This is the member's own embedded-wallet address (key-safe: the node derives
    /// its ed25519 proposer key from this *public* address and never holds the
    /// wallet's private key). `None` until the wallet is unlocked/available, in
    /// which case the node spawns as a plain follower (no `--mine`).
    coinbase: Mutex<Option<String>>,
    /// Whether the block producer is ARMED. A member node must NOT produce while
    /// it is still catching up: a node tens of thousands of blocks behind that
    /// starts producing builds its own competing block at the fork it is syncing
    /// through (the 2026-07-27 concurrent-producer fork at 54600), whose state no
    /// peer reproduces — its producer fork-choice then diverges from its own
    /// applied tip and the node wedges instead of following the canonical chain.
    /// So `--mine` is gated on this flag (NOT merely on a known coinbase): the
    /// node spawns as a plain FOLLOWER and is only armed once it has caught up to
    /// the network tip (see [`Self::arm_mining_if_synced`]). Off by default.
    mining_armed: AtomicBool,
    /// Cached authoritative network tip + when it was read.
    ///
    /// `node_status` is polled every 2s ON THE MAIN THREAD, so reading the public
    /// RPC there directly would freeze the UI ~240ms per tick — the very defect
    /// the grant-status async change fixed. The tip moves ~30 blocks/min, so a
    /// 15s cache is plenty to drive a progress figure while turning 30 network
    /// round-trips per minute into 4.
    tip_cache: Mutex<Option<(u64, std::time::Instant)>>,
    /// The last mining-gate verdict and when it was read (see [`Self::mining_gate`]).
    gate_cache: Mutex<Option<GateSample>>,
    /// Why production is held, for [`NodeStatus::mining_hold`].
    mining_hold: Mutex<ProductionNotices>,
    /// 0.6.7: the armed-boot hold and the re-arm backoff ([`crate::mining_gate::ArmGuard`]).
    /// One per manager, so the app's watchdog and the background service's tick share it.
    arm_guard: Mutex<crate::mining_gate::ArmGuard>,
    /// The clock the arm guard reads (the system clock; tests set their own).
    arm_clock: Arc<dyn crate::supervisor::Clock>,
    /// 0.6.7 review: one arm or disarm respawn at a time. Held across its stop and start.
    respawn: Mutex<()>,
    /// Set while an arm or disarm respawn is between its stop and its start. The supervisor slot is
    /// empty then (for up to the stop grace while the old process exits), so a plain start would
    /// otherwise spawn a second node (refused as Blocked by our own exiting one) and clear the arm.
    respawning: AtomicBool,
    /// Bumped by every stop that is not a respawn (a member Stop, a hand-off, a release), so a
    /// respawn in flight does not start the node again after it.
    stop_epoch: std::sync::atomic::AtomicU64,
    /// The genesis the node data must belong to: the active network profile's
    /// `genesisHash` (K6; the address book is checked equal to it). Empty when the
    /// profile is not set, which the genesis gate refuses. Tests inject their own.
    book_genesis: String,
    /// K6: the network this node joins (bootnodes, chain id, `--network`), from the
    /// active profile in `network/profiles.json`. An error refuses every start.
    network: std::result::Result<
        crate::network_profile::ReadyNetwork,
        crate::network_profile::ProfileError,
    >,
    /// Set when a start in this session reset the chain data for a new
    /// genesis; surfaced once to the member through [`NodeStatus::notice`].
    chain_reset_notice: Mutex<Option<String>>,
    /// SCL-S0.6: why the last start was refused by a holder, for [`NodeStatus::blocked`].
    blocked: Mutex<Option<NodeBlocker>>,
    /// SCL-S8.5a: no spawn is admitted until the startup cleanup opens this barrier.
    admission: Arc<StartupBarrier>,
    /// How long a start waits for [`Self::admission`] before it is refused.
    admission_wait: Duration,
    /// The node TCP ports to check before a start. `None`: read them from the `node.toml` the
    /// node is launched with (production). Tests inject their own.
    node_ports: Option<Vec<u16>>,
    /// The per-user runtime directory the storage key file is written in (see the module
    /// doc); `None` falls back to the app-data secrets directory.
    key_runtime_dir: Option<PathBuf>,
    /// CORE-D2: the liveness watch's last restart (or refused restart) and its reason, shown on the
    /// node's `sidecars_health` row.
    liveness_note: Mutex<Option<String>>,
    /// V60 SVC-1 (review M1): the node owner lock the app and the background service share
    /// (`<app data>/svc/node.owner`). `None`: no lock (tests that build a bare manager).
    owner_lock_path: Option<PathBuf>,
    /// The held owner lock: taken at the first start, kept across stop and start (arming,
    /// disarming, liveness restarts), given up only by [`Self::release_owner`] or process exit.
    owner: Mutex<Option<crate::lanes::l0::node_owner::OwnerLock>>,
    /// V60 SVC-1 (consensus review P2-2): the app handed its node to the background service; every
    /// start is refused until [`Self::reclaim`] (the service is gone). Read under the sup mutex.
    handed_off: AtomicBool,
    /// V60 SVC-1: refuse to mint a storage key when the keyring has none but the data dir already
    /// holds encrypted data (the background service: a "no entry" there can be spurious).
    refuse_mint_over_data: bool,
    /// Settings › Node "Resource cap · CPU" (`config.cpuCap`, percent): the share of this
    /// computer's cores the node's MAIN tokio runtime may use as worker threads, applied at each
    /// node start. Not capped (no knob in the node at the pinned rev): the RPC runtime's fixed 16
    /// workers (`core/api/src/rpc_runtime.rs`), the blocking pool and RocksDB's threads; the
    /// Settings copy says so. 0 or 100 and above = no cap.
    cpu_cap_percent: AtomicU32,
}

/// The node's worker thread count under a CPU cap: `percent` of `cores`, rounded up, at least one.
/// `None` = no cap (0, 100 or more, or no cores known).
pub(crate) fn capped_worker_threads(cores: usize, percent: u32) -> Option<usize> {
    if percent == 0 || percent >= 100 || cores == 0 {
        return None;
    }
    let n = (cores * percent as usize).div_ceil(100);
    Some(n.clamp(1, cores))
}

/// The environment that holds the node's main worker threads to a CPU cap: its main tokio runtime
/// (`node/src/main.rs` builds a default multi-thread runtime, which reads `TOKIO_WORKER_THREADS`)
/// and any rayon pool. The RPC runtime sets its own 16 workers and is not reached by this.
pub(crate) fn cpu_cap_env(cores: usize, percent: u32) -> Vec<(String, String)> {
    match capped_worker_threads(cores, percent) {
        Some(n) => vec![
            ("TOKIO_WORKER_THREADS".to_string(), n.to_string()),
            ("RAYON_NUM_THREADS".to_string(), n.to_string()),
        ],
        None => Vec::new(),
    }
}

/// How long a node start waits for the startup cleanup barrier (SCL-S8.5a). The cleanup runs
/// in `setup` before any command is served, so in practice the wait is zero.
const ADMISSION_WAIT: Duration = Duration::from_secs(30);

impl NodeManager {
    /// This service's supervisor slot, for the services registry's read-only snapshot (K1a-2).
    pub(crate) fn supervisor_slot(&self) -> &Mutex<Option<Supervisor>> {
        &self.sup
    }

    /// Build a manager over an explicit keyring, binary path, data dir, and RPC
    /// url. Production uses [`NodeManager::from_app`]; tests inject a fake
    /// keyring + a stub binary + a temp data dir + a stub RPC url.
    pub fn new(
        keyring: Box<dyn Keyring>,
        bin: PathBuf,
        data_dir: PathBuf,
        crash_record_path: PathBuf,
        rpc_url: impl Into<String>,
    ) -> Self {
        NodeManager {
            keyring,
            bin,
            data_dir,
            crash_record_path,
            rpc_url: rpc_url.into(),
            sup: Mutex::new(None),
            coinbase: Mutex::new(None),
            mining_armed: AtomicBool::new(false),
            tip_cache: Mutex::new(None),
            gate_cache: Mutex::new(None),
            mining_hold: Mutex::new(ProductionNotices::default()),
            arm_guard: Mutex::new(crate::mining_gate::ArmGuard::default()),
            arm_clock: Arc::new(crate::supervisor::SystemClock),
            respawn: Mutex::new(()),
            respawning: AtomicBool::new(false),
            stop_epoch: std::sync::atomic::AtomicU64::new(0),
            book_genesis: String::new(),
            network: Err(crate::network_profile::ProfileError::UnknownProfile(
                String::new(),
            )),
            chain_reset_notice: Mutex::new(None),
            blocked: Mutex::new(None),
            admission: StartupBarrier::global(),
            admission_wait: ADMISSION_WAIT,
            node_ports: None,
            key_runtime_dir: key_runtime_dir(),
            liveness_note: Mutex::new(None),
            owner_lock_path: None,
            owner: Mutex::new(None),
            refuse_mint_over_data: false,
            handed_off: AtomicBool::new(false),
            cpu_cap_percent: AtomicU32::new(0),
        }
        .with_network(crate::network_profile::active_ready())
    }

    /// Target this network (K6): its genesis becomes the one the data dir must belong to, and
    /// its bootnodes, chain id and `--network` go to the node. Production passes the active
    /// profile; tests pass their own, including a not-set one.
    pub fn with_network(
        mut self,
        network: std::result::Result<
            crate::network_profile::ReadyNetwork,
            crate::network_profile::ProfileError,
        >,
    ) -> Self {
        self.book_genesis = network
            .as_ref()
            .map(|n| n.genesis_hash.clone())
            .unwrap_or_default();
        self.network = network;
        self
    }

    /// Set the CPU cap (percent of cores) the next node start applies. A running node keeps the
    /// threads it started with.
    pub fn set_cpu_cap(&self, percent: u32) {
        self.cpu_cap_percent.store(percent, Ordering::Relaxed);
    }

    /// The CPU cap the next node start applies (percent; 0 = none).
    pub fn cpu_cap(&self) -> u32 {
        self.cpu_cap_percent.load(Ordering::Relaxed)
    }

    /// Tests: use this runtime directory for the storage key file (`None` = the fallback).
    #[cfg(test)]
    pub fn with_key_runtime_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.key_runtime_dir = dir;
        self
    }

    /// Tests: use their own startup barrier and admission wait.
    #[cfg(test)]
    pub fn with_startup_barrier(mut self, barrier: Arc<StartupBarrier>, wait: Duration) -> Self {
        self.admission = barrier;
        self.admission_wait = wait;
        self
    }

    /// Tests: check these ports instead of the ones in `node.toml`.
    #[cfg(test)]
    pub fn with_node_ports(mut self, ports: Vec<u16>) -> Self {
        self.node_ports = Some(ports);
        self
    }

    /// Tests: target another genesis than the compiled-in address book's.
    #[cfg(test)]
    pub fn with_book_genesis(mut self, genesis: impl Into<String>) -> Self {
        self.book_genesis = genesis.into();
        self
    }

    /// Make the node data dir belong to the book's genesis before a spawn (see
    /// [`crate::node_genesis`]): keep it on a marker match, mark a fresh dir,
    /// or delete the chain DB of another genesis while keeping key material.
    /// Fails closed on a bad book genesis or when a node still answers on the
    /// local RPC while a reset is needed.
    fn prepare_data_dir_for_genesis(&self) -> Result<()> {
        use crate::node_genesis::{reconcile_genesis, GenesisOutcome};
        let outcome = reconcile_genesis(&self.data_dir, &self.book_genesis, || {
            self.head_height().is_some()
        })
        .map_err(|e| {
            eprintln!("[node] {e}");
            // SCL-S8.5a: a lock holder that blocked the reset is named in the UI too.
            if let crate::node_genesis::GenesisGateError::ChainDbHeld(b) = &e {
                self.set_blocked(Some(b.clone()));
            }
            NodeError::Genesis(e)
        })?;
        if let GenesisOutcome::Reset {
            previous,
            removed,
            bytes,
            chain_aside,
            retired_config,
        } = outcome
        {
            eprintln!(
                "{}",
                crate::node_genesis::reset_log_message(
                    previous.as_deref(),
                    &self.book_genesis,
                    &removed,
                    bytes,
                    &self.data_dir,
                    &crate::node_genesis::kept_entries(&self.data_dir),
                )
            );
            // K6: reconcile_genesis set the old node.toml (the old network's bootnodes and
            // chain id) aside BEFORE committing the new marker; the spawn writes a fresh one
            // from the active profile. A launch finishing an interrupted switch finds it already
            // set aside. Either way the member is told where it is (RC52 G2: nothing dropped
            // silently).
            let kept = retired_config.or_else(|| {
                crate::node_genesis::set_aside_node_config(&self.data_dir, previous.as_deref())
            });
            if let Some(kept) = &kept {
                eprintln!(
                    "[node] the previous network's node.toml was kept as {}; a new one is written \
                     from the network profile",
                    kept.display()
                );
            }
            // CORE-N3: the previous chain data was set aside, not deleted; the member is told
            // where, so it is never lost silently and can be deleted to free space.
            if let Some(aside) = &chain_aside {
                eprintln!(
                    "[node] the previous network's chain database was set aside in {}",
                    aside.display()
                );
            }
            *self
                .chain_reset_notice
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(crate::node_genesis::reset_notice_with(
                kept.as_deref(),
                chain_aside.as_deref(),
            ));
        }
        Ok(())
    }

    fn set_blocked(&self, blocker: Option<NodeBlocker>) {
        *self.blocked.lock().unwrap_or_else(|e| e.into_inner()) = blocker;
    }

    /// The node TCP ports to check before a start: injected (tests), or read from the
    /// `node.toml` the node is launched with, falling back to the compiled-in member config
    /// when that file does not exist yet (the first start writes it from the same text).
    fn ports_to_check(&self) -> Vec<u16> {
        if let Some(ports) = &self.node_ports {
            return ports.clone();
        }
        let cfg = std::fs::read_to_string(crate::node_holder::node_config_path(&self.data_dir))
            .unwrap_or_else(|_| MEMBER_NODE_CONFIG.to_string());
        // The template is valid TOML, so its ports read the same before and after rendering.
        crate::node_holder::node_ports_from_config(&cfg)
    }

    /// V60 SVC-1 (review M1): take the node owner lock at this path before any start.
    pub fn with_owner_lock(mut self, path: PathBuf) -> Self {
        self.owner_lock_path = Some(path);
        self
    }

    /// The background service's policy (#626 review round 1, P2-1): a keyring with no storage key
    /// over a data dir that already holds encrypted chain data is a hold, never a fresh key. In
    /// the app, inside the member's unlocked session, "no entry" means a first run and a key is
    /// minted, as before.
    pub fn refusing_mint_over_existing_data(mut self) -> Self {
        self.refuse_mint_over_data = true;
        self
    }

    /// Take the node owner lock if this manager does not hold it yet (a no-op without a lock
    /// path). `Err` while the other Citrate Core process owns the node.
    pub fn take_owner(&self) -> Result<()> {
        let Some(path) = &self.owner_lock_path else {
            return Ok(());
        };
        let mut held = self.owner.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_none() {
            *held = Some(
                crate::lanes::l0::node_owner::OwnerLock::acquire(path).map_err(NodeError::Owner)?,
            );
        }
        Ok(())
    }

    /// Whether this manager holds the node owner lock (tests).
    #[cfg(test)]
    pub fn owns_node(&self) -> bool {
        self.owner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// Stop the node (which disarms it) and give up the owner lock (the service's drain). The
    /// next start takes it again.
    pub fn release_owner(&self) {
        self.stop();
        *self.owner.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// The app hands its node to the background service (consensus review P2-1/P2-2): from now
    /// on every start is refused (set under the sup mutex, so a start racing this one either ran
    /// before and is stopped here, or sees the flag), the node stops, the producer is disarmed,
    /// the coinbase is forgotten (a later in-process start resolves it from the wallet again)
    /// and the owner lock is given up. [`Self::reclaim`] undoes the refusal.
    pub fn hand_off(&self) {
        let sup = {
            let mut guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
            self.handed_off.store(true, Ordering::SeqCst);
            self.mining_armed.store(false, Ordering::SeqCst);
            self.stop_epoch.fetch_add(1, Ordering::SeqCst);
            guard.take()
        };
        if let Some(sup) = sup {
            sup.stop();
            drop(sup);
        }
        self.remove_storage_key_file();
        *self.coinbase.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.clear_production_notice();
        *self.owner.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// The background service is gone: the app may run its own node again.
    pub fn reclaim(&self) {
        self.handed_off.store(false, Ordering::SeqCst);
    }

    /// V60 SVC-1 (review M2): forget the coinbase (the wallet is locked, gone or deleted) and
    /// disarm the producer, so a running node restarts as a plain follower. Idempotent.
    pub fn clear_coinbase(&self) {
        *self.coinbase.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.clear_production_notice();
        self.disarm_mining();
    }

    /// W1.5 — set the coinbase (the member's wallet address) the node mines to.
    /// The next spawn (start / supervised restart) arms the block producer with
    /// `--mine --coinbase <addr>`. Idempotent: the last value set wins. Setting it
    /// while the node is already running takes effect on the next restart — callers
    /// that want it live now should stop+start.
    pub fn set_coinbase(&self, addr: String) {
        let changed = {
            let mut cb = self.coinbase.lock().unwrap_or_else(|e| e.into_inner());
            let changed = cb.as_deref() != Some(addr.as_str());
            *cb = Some(addr);
            changed
        };
        // The cached gate verdict was read for the old coinbase (consensus review P3-2). Taken
        // after the coinbase guard is dropped: `mining_gate` holds the cache while it reads it.
        if changed {
            *self.gate_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
            self.clear_production_notice();
        }
    }

    /// The currently-configured coinbase address, if any.
    pub fn coinbase(&self) -> Option<String> {
        self.coinbase
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// This node's local RPC url (the Activate-validator step reads `eth_syncing` there).
    pub fn local_rpc_url(&self) -> String {
        self.rpc_url.clone()
    }

    /// Whether the block producer is currently armed (see [`Self::build_spec`]).
    pub fn is_mining_armed(&self) -> bool {
        self.mining_armed.load(Ordering::Relaxed)
    }

    /// Tests can set up an armed spec even without a supervisor. In production
    /// only a checked promotion of a running follower can set the arm.
    #[cfg(test)]
    pub(crate) fn arm_mining(&self) {
        if !self.mining_armed.swap(true, Ordering::SeqCst) {
            self.respawn_if_running(None);
        }
    }

    /// Stop the running node and start it again. A promotion names the checked
    /// follower and account generation. A disarm has already cleared the flag.
    /// A member stop wins, including when it arrives during the stop grace.
    /// Return true only if the supervisor accepted the requested restart.
    fn respawn_if_running(&self, promotion: Option<(NodeRun, u64)>) -> bool {
        let _one = self.respawn.lock().unwrap_or_else(|e| e.into_inner());
        let epoch = {
            let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
            let Some(supervisor) = guard.as_ref() else {
                return false;
            };
            if let Some((run, generation)) = promotion {
                if self.is_mining_armed()
                    || Self::live_run(supervisor) != Some(run)
                    || self.notice_generation() != generation
                    || self.coinbase().is_none()
                {
                    return false;
                }
            }
            // Under sup, so a plain start either ran before (and the node is running) or sees
            // the flag.
            self.respawning.store(true, Ordering::SeqCst);
            if promotion.is_some() {
                self.mining_armed.store(true, Ordering::SeqCst);
            }
            self.stop_epoch.load(Ordering::SeqCst)
        };
        self.stop_inner(true);
        let started = self.start_inner(Some(epoch)).is_ok();
        if !started {
            // No producer owns this tentative arm. A future manual start
            // remains a follower and must pass the gate on its own run.
            self.mining_armed.store(false, Ordering::SeqCst);
        } else if promotion.is_some() && self.is_mining_armed() {
            self.arm_guard().on_armed();
            self.clear_production_notice();
        }
        self.respawning.store(false, Ordering::SeqCst);
        started
            && self.stop_epoch.load(Ordering::SeqCst) == epoch
            && (promotion.is_none() || self.is_mining_armed())
    }

    /// Whether an arm or disarm respawn is in flight (the node counts as starting).
    pub(crate) fn respawn_in_flight(&self) -> bool {
        self.respawning.load(Ordering::SeqCst)
    }

    /// The network tip, re-read at most every 15s. See `tip_cache`.
    fn cached_network_tip(&self) -> Option<u64> {
        const TTL: std::time::Duration = std::time::Duration::from_secs(15);
        let mut guard = self.tip_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((tip, at)) = *guard {
            if at.elapsed() < TTL {
                return Some(tip);
            }
        }
        match remote_network_tip() {
            Some(tip) => {
                *guard = Some((tip, std::time::Instant::now()));
                Some(tip)
            }
            // Keep serving the last known tip rather than flapping to "unknown"
            // on one failed read; only a never-successful read yields None.
            None => guard.map(|(tip, _)| tip),
        }
    }

    /// Arm the producer IFF the mining gate allows it ([`crate::mining_gate`]): a coinbase is
    /// known, the network tip is recent, this node is caught up to it AND on the same branch
    /// (block hash agreement, not just height), it has peers, and at least two other producers
    /// are live. Best-effort: any RPC error holds production (stays a follower), never panics.
    /// Returns whether it armed on this call; the hold reason is kept for [`NodeStatus`].
    pub fn arm_mining_if_synced(&self) -> bool {
        if self.is_mining_armed() || self.respawn_in_flight() || self.coinbase().is_none() {
            return false;
        }
        // Check for recovery while the follower restores. During the actual
        // countdown there is no need to read the network.
        let run = self.current_run();
        if matches!(
            self.arm_guard()
                .rearm_wait(run, self.arm_clock.now_unix_ms()),
            Some(RearmWait::Countdown { .. })
        ) {
            return false;
        }
        let generation = self.notice_generation();
        let sample = self.mining_gate();
        if self.is_mining_armed() || self.respawn_in_flight() || sample.run != run {
            return false;
        }
        self.apply_checked_verdict(sample.verdict, generation, run)
    }

    /// Re-check an ARMED producer and disarm it when the gate no longer allows production
    /// (the network stalled, this node fell behind or onto another branch, peers or other
    /// producers dropped away). Run by the mining watchdog in `lib.rs` and the background
    /// service's tick. Returns whether it disarmed on this call.
    pub fn recheck_mining(&self) -> bool {
        if !self.is_mining_armed() || self.respawn_in_flight() {
            return false;
        }
        // While armed, a change of state can only be a disarm.
        let generation = self.notice_generation();
        let sample = self.mining_gate();
        if !self.is_mining_armed() {
            return false;
        }
        self.apply_checked_verdict(sample.verdict, generation, sample.run)
    }

    #[cfg(test)]
    pub(crate) fn apply_mining_verdict(
        &self,
        verdict: std::result::Result<(), MiningHold>,
    ) -> bool {
        self.apply_checked_verdict(verdict, self.notice_generation(), self.current_run())
    }

    /// Act on a gate verdict. Unarmed: `Ok` arms unless the re-arm wait runs, a hold records
    /// the reason. Armed: the arm guard decides ([`crate::mining_gate::ArmGuard`]): `Ok` keeps
    /// it, a hold during the armed-boot hold keeps it without a restart, any other hold disarms
    /// it and starts the re-arm wait. Returns whether the armed state changed on this call.
    fn apply_checked_verdict(
        &self,
        verdict: std::result::Result<(), MiningHold>,
        generation: u64,
        sampled_run: Option<NodeRun>,
    ) -> bool {
        use crate::mining_gate::ArmedStep;
        let run = self.current_run();
        if verdict.is_ok() && (generation != self.notice_generation() || sampled_run != run) {
            return false;
        }
        if self.is_mining_armed() {
            let now = self.arm_clock.now_unix_ms();
            let step = {
                let mut g = self.arm_guard();
                let step = g.armed_verdict(&verdict, run, now);
                if step == ArmedStep::Disarm {
                    // Recorded before the respawn, so an arm racing it already sees the wait.
                    g.on_gate_disarm(now);
                    if let Err(hold) = verdict {
                        self.record_notice(generation, ProductionNotice::Pause(hold));
                    }
                }
                step
            };
            match step {
                ArmedStep::Keep | ArmedStep::BootHold => false,
                ArmedStep::Disarm => {
                    self.disarm_mining();
                    true
                }
            }
        } else {
            let now = self.arm_clock.now_unix_ms();
            let mut guard = self.arm_guard();
            let waiting = guard.rearm_wait(run, now).is_some();
            let arm = guard.follower_verdict(verdict.is_ok(), run, now);
            if let Err(hold) = verdict {
                // Keep the original cause through a slow follower restore. A
                // failed retry or a new eligibility problem needs its own reason.
                if !waiting || !matches!(hold, MiningHold::NodeRpcDown | MiningHold::Behind { .. })
                {
                    self.record_notice(generation, ProductionNotice::Check(hold));
                }
                return false;
            }
            if !arm {
                // The check passed. Retain only a historical disarm reason
                // during the countdown, never a previous failed check.
                let mut notice = self.mining_hold.lock().unwrap_or_else(|e| e.into_inner());
                if notice.generation == generation
                    && matches!(notice.current, Some(ProductionNotice::Check(_)))
                {
                    notice.current = None;
                }
                return false;
            }
            drop(guard);
            run.is_some_and(|run| self.respawn_if_running(Some((run, generation))))
        }
    }

    fn notice_generation(&self) -> u64 {
        self.mining_hold
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation
    }

    fn record_notice(&self, generation: u64, next: ProductionNotice) {
        let mut notice = self.mining_hold.lock().unwrap_or_else(|e| e.into_inner());
        if notice.generation == generation {
            notice.current = Some(next);
        }
    }

    fn clear_production_notice(&self) {
        let mut notice = self.mining_hold.lock().unwrap_or_else(|e| e.into_inner());
        notice.generation = notice.generation.wrapping_add(1);
        notice.current = None;
    }

    /// Report the current retry clock even between polls, without another RPC.
    fn production_notice(&self, run: Option<NodeRun>) -> Option<String> {
        let guard = self.arm_guard();
        let wait = guard.rearm_wait(run, self.arm_clock.now_unix_ms());
        let notice = self.mining_hold.lock().unwrap_or_else(|e| e.into_inner());
        match (wait, notice.current.as_ref()) {
            (Some(RearmWait::AwaitingFollower { secs }), reason) => {
                let cause = match reason {
                    Some(ProductionNotice::Check(hold)) => hold.to_string(),
                    Some(pause) => pause.reason(),
                    None => String::new(),
                };
                let minutes = secs.div_ceil(60);
                let recovery = format!(
                    "Core will start a {minutes}-minute retry timer once the follower passes the production checks."
                );
                Some(if cause.is_empty() {
                    recovery
                } else {
                    format!("{cause} {recovery}")
                })
            }
            (Some(RearmWait::Countdown { secs }), reason) => {
                let retry = MiningHold::RearmBackoff { secs }.to_string();
                let cause = reason.map(ProductionNotice::reason).unwrap_or_default();
                Some(if cause.is_empty() {
                    retry
                } else {
                    format!("{cause} {retry}")
                })
            }
            (None, Some(ProductionNotice::Check(hold))) => Some(hold.to_string()),
            _ => None,
        }
    }

    fn arm_guard(&self) -> std::sync::MutexGuard<'_, crate::mining_gate::ArmGuard> {
        self.arm_guard.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn clear_gate_cache(&self) {
        *self.gate_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// The supervised node's run (instance, incarnation) while its child is alive, or `None`:
    /// no supervisor, a contended read, or a spawn not done yet (the spawn bumps the incarnation,
    /// so a run read before it would not name the process the gate reads).
    pub(crate) fn current_run(&self) -> Option<NodeRun> {
        let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().and_then(Self::live_run)
    }

    fn live_run(supervisor: &Supervisor) -> Option<NodeRun> {
        let snap = supervisor.lifecycle()?;
        (snap.phase == crate::supervisor::Phase::Alive).then_some((snap.instance, snap.incarnation))
    }

    /// Tests: read the arm guard's time from this clock.
    #[cfg(test)]
    pub(crate) fn with_arm_clock(mut self, clock: Arc<dyn crate::supervisor::Clock>) -> Self {
        self.arm_clock = clock;
        self
    }

    /// Disarm the producer and, if the node is running, restart it as a plain follower (no
    /// `--mine`). Idempotent.
    pub fn disarm_mining(&self) {
        if !self.mining_armed.swap(false, Ordering::Relaxed) {
            return;
        }
        self.respawn_if_running(None);
    }

    /// The mining-gate verdict, re-read at most every 30s (the arm path is polled every 2s
    /// and one read is ~30 RPC calls).
    fn mining_gate(&self) -> GateSample {
        const TTL: Duration = Duration::from_secs(30);
        let run = self.current_run();
        let mut guard = self.gate_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sample) = guard.as_ref() {
            if sample.run == run && sample.at.elapsed() < TTL {
                return sample.clone();
            }
        }
        let ev = crate::mining_gate::gather(
            &HttpTransport::new(self.rpc_url.clone()),
            &HttpTransport::citrate(),
            self.coinbase(),
            // L0-WP36: the TOK1B gate checks this node's key is the coinbase token's live key.
            self.proposer_pubkey().ok(),
            crate::mining_gate::now_secs(),
        );
        let sample = GateSample {
            run,
            verdict: crate::mining_gate::evaluate(&ev),
            at: std::time::Instant::now(),
        };
        *guard = Some(sample.clone());
        sample
    }

    /// W1.1 (WP-11) — the node's ed25519 proposer pubkey, read from the secret
    /// `proposer.key` the node minted in its data dir. Honest error until the node
    /// has started once (the key is minted on first run). This is the registered
    /// consensus identity, NOT derivable from the coinbase.
    pub fn proposer_pubkey(&self) -> std::result::Result<String, String> {
        crate::validator::read_proposer_pubkey(&self.data_dir)
    }

    /// W1.3 — sign the validator registration with the node's `proposer.key`,
    /// returning `(proposer_pubkey, ed25519_sig)`. The seed never leaves the
    /// validator module (read + zeroized there). Honest error before the node has
    /// minted its key.
    pub fn sign_registration(
        &self,
        chain_id: u64,
        registry: &[u8; 20],
        staker: &[u8; 20],
        nonce: u64,
    ) -> std::result::Result<([u8; 32], [u8; 64]), String> {
        crate::validator::sign_registration_from_data_dir(
            &self.data_dir,
            chain_id,
            registry,
            staker,
            nonce,
        )
    }

    /// Load the 32-byte storage key from the OS keyring, minting it on first use
    /// (@rule8). Returned as a hex `Zeroizing<String>` ready to hand to the child
    /// via env; the raw bytes are zeroized on drop. An unreachable keyring is a
    /// hard fault — we NEVER spawn the node without an encryption key (that would
    /// silently produce a plaintext data dir).
    fn storage_key_hex(&self) -> Result<Zeroizing<String>> {
        // Read an existing key, if present.
        match self
            .keyring
            .get(KEYRING_NODE_STORAGE_ACCOUNT)
            .map_err(|e| NodeError::Keyring(e.to_string()))?
        {
            Some(bytes) => {
                if bytes.len() != STORAGE_KEY_LEN {
                    return Err(NodeError::Keyring(format!(
                        "stored node storage key has wrong length {}",
                        bytes.len()
                    )));
                }
                let hex = Zeroizing::new(hex::encode(&bytes));
                // scrub the transient copy from the keyring read
                let mut bytes = bytes;
                use zeroize::Zeroize;
                bytes.zeroize();
                Ok(hex)
            }
            None if self.refuse_mint_over_data && holds_encrypted_data(&self.data_dir) => {
                Err(NodeError::Keyring(MINT_REFUSED.to_string()))
            }
            None => {
                // Mint a fresh 32-byte key with a CSPRNG and persist it.
                use rand::RngCore;
                let mut key = Zeroizing::new([0u8; STORAGE_KEY_LEN]);
                rand::thread_rng().fill_bytes(key.as_mut());
                self.keyring
                    .set(KEYRING_NODE_STORAGE_ACCOUNT, key.as_ref())
                    .map_err(|e| NodeError::Keyring(e.to_string()))?;
                Ok(Zeroizing::new(hex::encode(&key[..])))
            }
        }
    }

    /// The owner-only file the storage key is handed to the node in (see the module doc):
    /// `<runtime dir>/citrate-core-<install id>/storage.key`, where the install id is derived
    /// from the data dir so two installs never share it; without a usable runtime directory,
    /// `<app data>/node.secrets/storage.key` for the data dir `<app data>/node`.
    pub(crate) fn storage_key_path(&self) -> PathBuf {
        if let Some(rt) = &self.key_runtime_dir {
            return rt
                .join(format!("citrate-core-{}", install_key_id(&self.data_dir)))
                .join(NODE_STORAGE_KEY_FILE);
        }
        let name = self
            .data_dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "node".to_string());
        self.data_dir
            .with_file_name(format!("{name}.secrets"))
            .join(NODE_STORAGE_KEY_FILE)
    }

    /// Build the [`SidecarSpec`] for the node: explicit binary, `--data-dir`,
    /// and the PATH of the storage key file in the env (never the key itself, and
    /// nothing secret in argv). `--network testnet` joins the public testnet.
    fn build_spec(&self) -> SidecarSpec {
        let mut args = Vec::new();
        // K6: `--network` comes from the active profile. A not-set profile is refused by
        // `start` before a spec is built; here it only omits the flag (no guessed value).
        if let Ok(net) = &self.network {
            args.push("--network".to_string());
            args.push(net.node_network.clone());
        }
        args.push("--data-dir".to_string());
        args.push(self.data_dir.to_string_lossy().to_string());
        // Pass our config EXPLICITLY. Without `--config` the node walks its
        // fallback chain ($CITRATE_CONFIG → ~/.citrate/node.toml →
        // /etc/citrate/node.toml → empty default), and `bootstrap_nodes`
        // defaults to `[]` — so a fresh install has nothing to dial and sits at
        // height 0 with 0 peers forever (verified 2026-08-04 on a clean data
        // dir). Developer machines masked this because ~/.citrate/node.toml
        // exists there; `--config` also stops US inheriting a developer's file,
        // which could point a member at the wrong chain entirely.
        //
        // Best-effort: if the config cannot be written we still launch, because
        // a node that starts and reports "0 peers" is far easier to diagnose
        // than one that refuses to start at all. `ensure_node_config` logs.
        let cfg = match &self.network {
            Ok(net) => ensure_node_config(&self.data_dir, net),
            Err(e) => Err(std::io::Error::other(e.to_string())),
        };
        if let Ok(cfg) = cfg {
            args.push("--config".to_string());
            args.push(cfg.to_string_lossy().to_string());
        }
        // W1.5 — arm the block producer ONLY when (a) the member's coinbase is
        // known AND (b) mining has been ARMED (the node has caught up to the
        // network tip; see [`Self::arm_mining_if_synced`] + the `mining_armed` field doc).
        // The node's own active-set self-gating ("proposer not in the active set
        // at minStake") is NOT sufficient here: a registered validator IS in the
        // active set, so eligibility alone would let it produce while still tens
        // of thousands of blocks behind — which is exactly the wedge (a competing
        // block at the 54600 concurrent-producer fork, state no peer reproduces).
        // Until armed the node spawns as a plain FOLLOWER (omits both flags) and
        // just follows the canonical chain to the tip. `--mine` only ever forces
        // mining ON (citrate-chain node/src/main.rs) — there is no CLI off-switch —
        // so gating the flag here is the only lever the app has.
        if self.mining_armed.load(Ordering::Relaxed) {
            if let Some(coinbase) = self.coinbase() {
                args.push("--mine".to_string());
                args.push("--coinbase".to_string());
                args.push(coinbase);
            }
        }
        let mut spec = SidecarSpec::new("citrate-node", self.bin.clone(), args);
        spec.env = vec![
            (
                NODE_STORAGE_KEY_FILE_ENV.to_string(),
                self.storage_key_path().to_string_lossy().to_string(),
            ),
            // The node's `tracing` output is piped (not a TTY) into the log tail the
            // UI renders; emit PLAIN text so ANSI colour escapes don't surface as
            // unrenderable boxes. `NO_COLOR` (https://no-color.org) is honoured by
            // tracing-subscriber + most Rust log stacks. The UI also strips ANSI
            // defensively (src/surfaces/Node.tsx), but killing it at the source is
            // the real fix.
            ("NO_COLOR".to_string(), "1".to_string()),
            ("CLICOLOR".to_string(), "0".to_string()),
            // 0.6.1: drop the per-block TOK1B "has no payee" WARN (see NODE_LOG_QUIET_DIRECTIVE).
            node_log_env(std::env::var(NODE_LOG_ENV).ok().as_deref()),
        ];
        spec.env
            .extend(node_consensus_env(self.network.as_ref().ok()));
        // Settings › Node CPU cap: the node's main worker threads are held to that share of the cores.
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(0);
        spec.env.extend(cpu_cap_env(cores, self.cpu_cap()));
        // DAG pruning is deliberately NOT set — see `NODE_DAG_PRUNE_RETAIN_ENV`.
        debug_assert!(
            !spec.env.iter().any(|(k, _)| k == NODE_DAG_PRUNE_RETAIN_ENV),
            "DAG pruning must not be enabled: it wedges cold sync at block 54,600"
        );
        spec
    }

    /// Start the node under the supervisor. Idempotent-ish: returns
    /// `AlreadyRunning` if a supervisor is already live. @rule8: the storage key
    /// is minted/loaded from the keyring and handed to the child via env.
    ///
    /// Order (SCL-S0.6, S8.5a): wait for the startup cleanup barrier (no spawn is admitted
    /// before the app's startup cleanup has finished); then refuse, naming the holder, while
    /// another process holds the chain database lock or a node port; then the genesis gate,
    /// whose reset takes the database lock itself before deleting anything.
    pub fn start(&self) -> Result<()> {
        self.start_inner(None)
    }

    /// [`Self::start`]; `respawn` (the stop epoch the respawn began in) only for the arm/disarm
    /// respawn, which keeps the arm and does not start after a stop that came meanwhile. Every
    /// other start spawns a
    /// follower (consensus review round 2, P2): an arm set while the node was stopped (the app's
    /// gate reads 127.0.0.1:8545, which can be the background service's node) never reaches a
    /// spawn, so only the mining gate's arm of a running node produces blocks.
    fn start_inner(&self, respawn: Option<u64>) -> Result<()> {
        let keep_arm = respawn.is_some();
        // Waited on without holding `sup`, so status polls are never blocked by it.
        if !self.admission.wait_open(self.admission_wait) {
            return Err(NodeError::StartupCleanupPending);
        }
        // 0.6.7: a gate verdict read from an earlier process says nothing about the next one.
        // Cleared before `sup` is taken (`mining_gate` holds the cache while it reads).
        self.clear_gate_cache();
        let mut guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return Err(NodeError::AlreadyRunning);
        }
        // 0.6.7 review: an arm or disarm respawn is between its stop and its start. The node is
        // running as far as a plain start is concerned: it must neither spawn a second node nor
        // clear the arm the respawn is about to start with.
        if !keep_arm && self.respawning.load(Ordering::SeqCst) {
            return Err(NodeError::AlreadyRunning);
        }
        // A member stop (or hand-off, release) came while the respawn stopped the node: it wins.
        if let Some(epoch) = respawn {
            if self.stop_epoch.load(Ordering::SeqCst) != epoch {
                return Err(NodeError::AlreadyRunning);
            }
        }
        // V60 SVC-1 (consensus review P2-2): the app handed this node to the background service.
        if self.handed_off.load(Ordering::SeqCst) {
            return Err(NodeError::Owner(
                crate::lanes::l0::node_owner::OwnerError::HeldElsewhere,
            ));
        }
        // Consensus review round 2, P2: a start (not the arm respawn) is a follower. Under sup,
        // after the already-running check, so a redundant start never disarms a running node.
        if !keep_arm {
            self.mining_armed.store(false, Ordering::SeqCst);
            // Keep a pause reason, but a new follower must earn its own retry clock.
            let mut notice = self.mining_hold.lock().unwrap_or_else(|e| e.into_inner());
            notice.generation = notice.generation.wrapping_add(1);
            if matches!(notice.current, Some(ProductionNotice::Check(_))) {
                notice.current = None;
            }
        }
        // V60 SVC-1 (review M1): one owner of the data dir and block production, the app or the
        // background service. Taken before the data dir is touched.
        self.take_owner()?;
        // K6: no network set, nothing to sync. Checked before the data dir is touched.
        if let Err(e) = &self.network {
            return Err(NodeError::Network(e.clone()));
        }
        if !self.bin.exists() {
            return Err(NodeError::BinaryNotFound(self.bin.display().to_string()));
        }
        self.set_blocked(None);
        // SCL-S0.6: an older node (or anything else) holding the chain database or a node
        // port is named in the UI instead of a silent wedge. Nothing is deleted or signalled.
        let ports = self.ports_to_check();
        match crate::node_holder::find_blocker(&self.data_dir, &ports) {
            Ok(None) => {}
            Ok(Some(blocker)) => {
                eprintln!("[node] {blocker}");
                self.set_blocked(Some(blocker.clone()));
                return Err(NodeError::Blocked(blocker));
            }
            Err(e) => return Err(NodeError::HolderCheck(e)),
        }
        // Consensus safety (40204 reroll): never open another genesis's chain DB.
        self.prepare_data_dir_for_genesis()?;
        // RC52: a kept node.toml must make the node build this network's block 0.
        if let Ok(net) = &self.network {
            let path = crate::node_holder::node_config_path(&self.data_dir);
            if let Ok(cfg) = std::fs::read_to_string(&path) {
                check_node_config_genesis(&cfg, net).map_err(|e| {
                    eprintln!("[node] {e}");
                    NodeError::NodeConfig(e)
                })?;
            }
        }
        let key_hex = self.storage_key_hex()?;
        if self.key_runtime_dir.is_some() {
            eprintln!("[node] storage key file: per-user runtime directory");
        } else {
            eprintln!(
                "[node] storage key file: app data directory (no per-user runtime directory)"
            );
        }
        // Whatever sits at the key file's path (a stale file, or a symbolic link) is removed
        // first, so the key is always written into a new regular file and never through a link.
        self.remove_storage_key_file();
        citrate_core_kit::fsutil::write_secret_file(&self.storage_key_path(), key_hex.as_bytes())
            .map_err(|e| NodeError::Keyring(format!("cannot write the node storage key file: {e}")))?;
        drop(key_hex);
        let spec = self.build_spec();
        // C1.0b-1: default fork-bomb-bounded backoff, but a node-tuned
        // sustained-healthy window (see the module doc).
        let mut config = SupervisorConfig::new(spec, self.crash_record_path.clone());
        // CORE-D3: after the retry budget is spent, one more try per slow-retry period.
        config.slow_retry = crate::services::slow_retry_every();
        // CORE-D5: keep its output on disk too (rotating files under the app log dir).
        crate::sidecar_logs::attach(&mut config, crate::sidecar_logs::LogPolicy::Full);
        config.backoff = BackoffPolicy::new();
        config.healthy_after = NODE_HEALTHY_AFTER;
        config.stop_grace = NODE_STOP_GRACE;
        config.join_timeout = NODE_JOIN_TIMEOUT;
        let sup = match Supervisor::start(config) {
            Ok(sup) => sup,
            Err(e) => {
                self.remove_storage_key_file();
                return Err(NodeError::Spawn(e.to_string()));
            }
        };
        *guard = Some(sup);
        Ok(())
    }

    /// Remove the storage key file (best-effort; absent is fine).
    fn remove_storage_key_file(&self) {
        let path = self.storage_key_path();
        if let Err(e) = std::fs::remove_file(&path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[node] cannot remove {}: {e}", path.display());
            }
        }
    }

    /// Stop the node: graceful supervisor release (SIGTERM → grace → SIGKILL),
    /// dropping the supervisor so no orphan remains. Idempotent — stopping an
    /// already-stopped node is a no-op.
    ///
    /// V60 SVC-1 (consensus review P1-1): a stop disarms the producer, so the next start spawns
    /// a follower and only the mining gate arms it again once the node has caught up. A node
    /// stopped for hours must never start with `--mine`. Only the arm/disarm respawn keeps the
    /// arm ([`Self::stop_inner`] with `keep_arm`).
    pub fn stop(&self) {
        self.stop_inner(false);
    }

    /// Stop the node. Unless `keep_arm` (the arm/disarm respawn, whose arm state was just set),
    /// the producer is disarmed in the same sup critical section as the supervisor is taken
    /// (consensus review round 2, P1): `start` reads the flag under sup too, so a stop racing an
    /// arm respawn never leaves a `--mine` child behind a flag that says not armed.
    fn stop_inner(&self, keep_arm: bool) {
        let sup = {
            let mut guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
            if !keep_arm {
                self.mining_armed.store(false, Ordering::SeqCst);
                self.stop_epoch.fetch_add(1, Ordering::SeqCst);
            }
            guard.take()
        };
        if let Some(sup) = sup {
            sup.stop();
            // Dropping the supervisor joins the monitor thread (no orphan).
            drop(sup);
        }
        // The node has exited: its storage key file is no longer needed.
        self.remove_storage_key_file();
    }

    /// Read the node's real status: supervisor state + (when running) live
    /// height/peers from the local RPC. NEVER fabricates numbers — if the RPC is
    /// not reachable yet the counts are 0 and the state reflects that honestly.
    pub fn status(&self) -> NodeStatus {
        let (sup_state, crash_loop, run) = {
            let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
            (
                guard.as_ref().map(|s| s.status().state),
                guard.as_ref().and_then(|s| s.crash_loop()),
                guard.as_ref().and_then(Self::live_run),
            )
        };
        let state = match &sup_state {
            Some(s) => map_state(s),
            // 0.6.7 review: between an arm/disarm respawn's stop and start.
            None if self.respawn_in_flight() => "starting",
            None => "stopped",
        };
        // Only poll the RPC when the supervisor thinks the child is Running.
        let running = matches!(sup_state, Some(SupervisorState::Running));
        let (height, peer_count) = if running {
            self.poll_rpc().unwrap_or((0, None))
        } else {
            (0, None)
        };
        // CORE-N4: what the node says about its own sync, only from a node that answers.
        let (sync_state, peer_tips) = if running && height > 0 {
            self.poll_sync_views()
        } else {
            (None, None)
        };
        // REAL sync progress against the AUTHORITATIVE network tip.
        //
        // This was `if running && height > 0 { 100.0 }` — not a percentage at all,
        // just "the node is up and has at least one block". So the app reported
        // "synced" at block 1, `mapNodeState`'s `syncPct < 100` branch was
        // unreachable, and a member 16,000 blocks behind saw NODE: synced while
        // block production correctly refused to arm (observed 2026-08-06 at height
        // 67,824 with the fleet at ~84,000). Claiming synced when we are not is
        // exactly the Rule-1 failure `arm_mining_if_synced` already guards against,
        // which is why that path deliberately compares against the PUBLIC RPC
        // rather than the local node's own `eth_syncing`.
        //
        // Use the same authoritative comparison here so the UI and the mining gate
        // agree. A failed tip read yields `None` — report progress as unknown
        // (-1.0) rather than assert 100, so the surface can honestly render "—".
        let sync_pct = if !running || height == 0 {
            0.0
        } else {
            crate::sync_truth::sync_progress_for(
                height,
                self.cached_network_tip(),
                sync_state.as_ref(),
            )
        };
        // start_inner holds sup while updating the notices. Use the run already
        // sampled above and release each notice lock before taking the next.
        let notice = self
            .chain_reset_notice
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let blocked = self
            .blocked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mining_armed = self.is_mining_armed() && !self.respawn_in_flight();
        NodeStatus {
            state: state.to_string(),
            peers: peer_count.unwrap_or(0),
            peers_read: peer_count.is_some(),
            height,
            sync_pct,
            notice,
            blocked,
            mining_armed,
            mining_hold: if mining_armed {
                None
            } else {
                self.production_notice(run)
            },
            sync_state,
            peer_tips,
            crash_loop,
        }
    }

    /// Q-A.2/Q-B.2 — the REAL recent node log lines, streamed from the
    /// supervised child's stdout+stderr into the supervisor's bounded ring. Newest
    /// lines are last; the ring is capped (`LOG_RING_CAPACITY`), so this returns at
    /// most that many. When the node is not running (no supervisor) it honestly
    /// returns an EMPTY list — never a fabricated template (Rule 1). This is what
    /// fills the Node LOG panel in a packaged build (it was permanently empty
    /// because stdout was inherited-and-dropped in the GUI process).
    pub fn logs(&self) -> Vec<LogLine> {
        let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(sup) => sup.logs(),
            None => Vec::new(),
        }
    }

    /// Keep a valid local height even when the independent peer read fails.
    fn poll_rpc(&self) -> Option<(u64, Option<u64>)> {
        let client = RpcClient::with_transport(HttpTransport::new(self.rpc_url.clone()));
        let height = client.block_number().ok()?;
        let peers = client.peer_count().ok();
        Some((height, peers))
    }

    /// CORE-N4: the node's own `syncState` (`citrate_nodeIdentity`) and its peers' announced head
    /// heights (`net_peerInfo`), from the local RPC. Each is `None` when the node does not have
    /// the read (feature detection: an error or a missing field is "not read", never a guess).
    fn poll_sync_views(&self) -> (Option<crate::sync_truth::NodeSyncState>, Option<Vec<u64>>) {
        let client = RpcClient::with_transport(HttpTransport::new(self.rpc_url.clone()));
        let state = client
            .node_identity()
            .ok()
            .and_then(|v| crate::sync_truth::parse_sync_state(&v));
        let tips = client
            .peer_info()
            .ok()
            .and_then(|v| crate::sync_truth::parse_peer_tips(&v));
        (state, tips)
    }

    /// Core #326: once this node's chain reaches a rollback check height, compare its block
    /// there with the network's canonical one ([`crate::node_withdrawn`]). On a withdrawn
    /// branch: disarm, stop, move only the chain database files aside (keys, `node.toml` and
    /// the genesis marker stay), show a notice, and start again so the node resyncs. Returns
    /// `true` when nothing is left to watch (every check for this genesis passed, or a move
    /// failed and was reported, so it is not retried in a loop).
    pub fn recheck_withdrawn(&self) -> bool {
        let running = {
            let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
            matches!(
                guard.as_ref().map(|s| s.status().state),
                Some(SupervisorState::Running)
            )
        };
        if !running {
            return false;
        }
        self.recheck_withdrawn_via(&HttpTransport::new(self.rpc_url.clone()))
    }

    /// [`Self::recheck_withdrawn`] against `local` (the node's RPC; tests inject a fake).
    pub(crate) fn recheck_withdrawn_via<T: citrate_core_kit::rpc::RpcTransport>(
        &self,
        local: &T,
    ) -> bool {
        use crate::node_withdrawn::{
            assess, checks_for, move_chain_db_aside, today_utc, Verdict, WITHDRAWN_NOTICE,
        };
        let mut done = true;
        for check in checks_for(&self.book_genesis) {
            match assess(local, &check) {
                Verdict::Canonical => {}
                Verdict::Unknown | Verdict::NotReached => done = false,
                Verdict::Withdrawn { local: hash } => {
                    eprintln!(
                        "[node] block {hash} at height {} is not the network's ({}) after {}: \
                         this node followed a withdrawn branch; moving its chain data aside",
                        check.height, check.canonical, check.label
                    );
                    self.mining_armed.store(false, Ordering::Relaxed);
                    self.stop();
                    let moved = move_chain_db_aside(&self.data_dir, &today_utc());
                    match moved {
                        Ok(Some((dest, names))) => {
                            eprintln!(
                                "[node] moved {} chain database file(s) to {}; kept: {}",
                                names.len(),
                                dest.display(),
                                crate::node_genesis::kept_entries(&self.data_dir).join(", ")
                            );
                            *self
                                .chain_reset_notice
                                .lock()
                                .unwrap_or_else(|e| e.into_inner()) =
                                Some(WITHDRAWN_NOTICE.to_string());
                        }
                        Ok(None) => eprintln!("[node] no chain database files to move"),
                        Err(e) => {
                            eprintln!(
                                "[node] could not move the chain data aside: {e}; the node stays \
                                 stopped and the member must move {} aside by hand",
                                self.data_dir.display()
                            );
                            *self
                                .chain_reset_notice
                                .lock()
                                .unwrap_or_else(|e| e.into_inner()) = Some(format!(
                                "This node followed a branch of the chain that the network \
                                 withdrew, and its chain data could not be moved aside ({e}). \
                                 Quit Citrate Core and move the node folder aside, keeping \
                                 proposer.key, noise.key and node.toml."
                            ));
                            return true;
                        }
                    }
                    if let Err(e) = self.start() {
                        eprintln!("[node] restart after the move failed: {e}");
                    }
                    return false;
                }
            }
        }
        done
    }

    /// CORE-D2: the liveness watch's last note (a restart, or a refused one, with its reason).
    pub fn liveness_note(&self) -> Option<String> {
        self.liveness_note
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// CORE-D2: one liveness sample, or `None` unless a supervised node is `Alive`. The run is the
    /// supervisor's instance and incarnation; head and peers come from the node's own RPC (head
    /// `None` when it does not answer); the tip is the public RPC's (15 s cache). The supervisor
    /// slot is released before any RPC call.
    fn liveness_sample(&self) -> Option<crate::node_liveness::Sample> {
        let run = {
            let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
            let snap = guard.as_ref()?.lifecycle()?;
            if snap.phase != crate::supervisor::Phase::Alive {
                return None;
            }
            (snap.instance, snap.incarnation)
        };
        let (head, peers) = match self.poll_rpc() {
            Some((h, p)) => (Some(h), p.unwrap_or(0)),
            None => (None, 0),
        };
        Some(crate::node_liveness::Sample {
            run,
            head,
            peers,
            tip: self.cached_network_tip(),
        })
    }

    /// CORE-D2: ask the supervisor for an automated restart of the running node (graceful
    /// teardown, then a respawn under the same retry budget; never a crash, never a revival of a
    /// `Failed` node).
    fn liveness_restart(&self) -> std::result::Result<(), String> {
        let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
        let Some(sup) = guard.as_ref() else {
            return Err("the node is not supervised".to_string());
        };
        match sup.request_auto_restart() {
            crate::supervisor::ControlResult::Accepted(_) => Ok(()),
            other => Err(format!("{other:?}")),
        }
    }

    /// This node's local head height (`eth_blockNumber` over its own RPC), or
    /// `None` if the RPC is not up. The arm gate reads this as the "how far have I
    /// caught up" side of the comparison.
    fn head_height(&self) -> Option<u64> {
        RpcClient::with_transport(HttpTransport::new(self.rpc_url.clone()))
            .block_number()
            .ok()
    }
}

/// The authoritative network tip: `eth_blockNumber` on the public citrate RPC
/// (`rpc.citrate.ai`). Read from the network, NOT from this node's own view, so
/// a wedged/self-mining local node cannot fool the arm gate into thinking it has
/// caught up. `None` on any transport error (→ no-arm, stay a follower).
fn remote_network_tip() -> Option<u64> {
    network_tip_from(&crate::rpc::RpcClient::citrate())
}

/// The network tip read through `client` (`None` on any transport error). Split out so the
/// offline probe (HUP-S10.5) runs this exact read against an unreachable endpoint.
pub(crate) fn network_tip_from<T: citrate_core_kit::rpc::RpcTransport>(
    client: &citrate_core_kit::rpc::RpcClient<T>,
) -> Option<u64> {
    client.block_number().ok()
}

/// Sync progress of a running node at `height` against the network `tip`: 100 when caught up, a
/// percentage below 100 while behind, and -1.0 (shown as unknown) when the tip could not be read.
/// Never "synced" without a tip (Rule 1). Offline, the tip read fails, so progress is unknown and
/// the node keeps its last synced height.
pub(crate) fn sync_progress(height: u64, tip: Option<u64>) -> f64 {
    match tip {
        Some(tip) if is_caught_up(height, tip) => 100.0,
        Some(tip) if tip > 0 => ((height as f64 / tip as f64) * 100.0).clamp(0.0, 99.9),
        _ => -1.0, // tip unknown — never fabricate "synced"
    }
}

/// The block margin within which the local node counts as "caught up" to the
/// network tip. At 40204's 2.0s block time this is ~1 minute of slack: small
/// enough that a producer armed here is genuinely at the head, large enough to
/// absorb the tip advancing a few blocks during the check itself.
const SYNC_ARM_MARGIN: u64 = 32;

/// Pure gate: is `local` height within [`SYNC_ARM_MARGIN`] of the network `tip`?
/// Extracted as a free function so the arm decision is unit-testable without any
/// RPC. Saturating so a (spurious) `local > tip` can never underflow.
pub fn is_caught_up(local: u64, tip: u64) -> bool {
    local.saturating_add(SYNC_ARM_MARGIN) >= tip
}

/// Managed Tauri state: the process-wide node manager.
pub struct NodeState(pub NodeManager);

/// How often the mining watchdog re-checks an armed producer.
const MINING_WATCHDOG_EVERY: Duration = Duration::from_secs(30);

/// Start the mining watchdog thread: every [`MINING_WATCHDOG_EVERY`] it re-checks an armed
/// producer against the mining gate and disarms it when the gate holds production.
pub fn spawn_mining_watchdog<R: Runtime>(app: AppHandle<R>) {
    let spawned = std::thread::Builder::new()
        .name("mining-watchdog".into())
        .spawn(move || loop {
            std::thread::sleep(MINING_WATCHDOG_EVERY);
            if let Some(state) = app.try_state::<NodeState>() {
                if state.0.recheck_mining() {
                    eprintln!("[node] block production disarmed by the mining gate");
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("[node] mining watchdog did not start: {e}");
    }
}

/// CORE-D2: the node manager as the liveness watch's probe.
struct NodeLiveness<'a>(&'a NodeManager);

impl crate::node_liveness::LivenessProbe for NodeLiveness<'_> {
    fn sample(&self) -> Option<crate::node_liveness::Sample> {
        self.0.liveness_sample()
    }
    fn restart(&self, reason: &str) -> std::result::Result<(), String> {
        eprintln!("[node] liveness: restarting the node: {reason}");
        self.0.liveness_restart()
    }
    fn note(&self, text: String) {
        eprintln!("[node] {text}");
        *self
            .0
            .liveness_note
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(text);
    }
}

/// CORE-D2: start the node liveness watch (see [`crate::node_liveness`]). Every
/// `check_every` it samples the running node and restarts it after a sustained stall. The policy is
/// read once from the environment (`CITRATE_NODE_LIVENESS`, `CITRATE_NODE_STALL_SECS`).
pub fn spawn_liveness_watch<R: Runtime>(app: AppHandle<R>) {
    let policy = crate::node_liveness::policy_from_env(|k| std::env::var(k).ok());
    if !policy.enabled {
        eprintln!(
            "[node] liveness restart is off ({})",
            crate::node_liveness::LIVENESS_ENV
        );
    }
    let spawned = std::thread::Builder::new()
        .name("node-liveness".into())
        .spawn(move || {
            let every = policy.check_every;
            let mut watch = crate::node_liveness::LivenessWatch::new(policy);
            let mut was_stalling = false;
            loop {
                std::thread::sleep(every);
                let Some(state) = app.try_state::<NodeState>() else {
                    continue;
                };
                let verdict = crate::node_liveness::tick(
                    &mut watch,
                    &crate::supervisor::SystemClock,
                    &NodeLiveness(&state.0),
                );
                // One log line when a stall is first seen, not one per sample.
                let stalling = matches!(verdict, crate::node_liveness::Verdict::Stalling { .. });
                if stalling && !was_stalling {
                    eprintln!("[node] liveness: the head has stopped moving while the network is ahead; watching");
                }
                was_stalling = stalling;
            }
        });
    if let Err(e) = spawned {
        eprintln!("[node] liveness watch did not start: {e}");
    }
}

/// How often the withdrawn-branch check runs while it has something to watch.
const WITHDRAWN_CHECK_EVERY: Duration = Duration::from_secs(60);

/// Start the withdrawn-branch watch (core #326): every [`WITHDRAWN_CHECK_EVERY`] it runs
/// [`NodeManager::recheck_withdrawn`] until that reports nothing left to watch.
pub fn spawn_withdrawn_watch<R: Runtime>(app: AppHandle<R>) {
    let spawned = std::thread::Builder::new()
        .name("withdrawn-watch".into())
        .spawn(move || loop {
            std::thread::sleep(WITHDRAWN_CHECK_EVERY);
            if let Some(state) = app.try_state::<NodeState>() {
                if state.0.recheck_withdrawn() {
                    return;
                }
            }
        });
    if let Err(e) = spawned {
        eprintln!("[node] withdrawn-branch watch did not start: {e}");
    }
}

/// The install id in the storage key directory's name: the first 16 hex digits of
/// `sha256("citrate/node-key-dir/v1" || data dir)`, so each install (each app data dir) has its
/// own directory and the name reveals nothing about the path.
pub(crate) fn install_key_id(data_dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"citrate/node-key-dir/v1");
    h.update(data_dir.as_os_str().to_string_lossy().as_bytes());
    let digest = h.finalize();
    hex::encode(&digest[..8])
}

/// Whether `dir` can hold the storage key file: a real directory (not a symbolic link) and,
/// on Unix, owned by this process's user and closed to group and others.
pub(crate) fn usable_key_runtime_dir(dir: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions and cannot fail.
        let euid = unsafe { libc::geteuid() };
        if meta.uid() != euid || meta.mode() & 0o077 != 0 {
            return false;
        }
    }
    true
}

/// The per-user runtime directory for the storage key file, if this platform has a usable
/// one (see the module doc).
pub(crate) fn key_runtime_dir() -> Option<PathBuf> {
    platform_runtime_dir().filter(|d| usable_key_runtime_dir(d))
}

#[cfg(target_os = "linux")]
fn platform_runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

#[cfg(target_os = "macos")]
fn platform_runtime_dir() -> Option<PathBuf> {
    use std::ffi::CStr;
    let mut buf = vec![0u8; 1024];
    // SAFETY: `buf` is a valid writable buffer of `buf.len()` bytes; confstr writes at most that
    // many bytes, NUL-terminated, and returns the length needed (0 on error).
    let n = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if n == 0 || n > buf.len() {
        return None;
    }
    let s = CStr::from_bytes_until_nul(&buf).ok()?.to_str().ok()?;
    let p = PathBuf::from(s);
    p.is_absolute().then_some(p)
}

#[cfg(windows)]
fn platform_runtime_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|v| PathBuf::from(v).join("Temp"))
        .filter(|p| p.is_absolute())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn platform_runtime_dir() -> Option<PathBuf> {
    None
}

/// Resolve the bundled `citrate` sidecar binary path.
///
/// D-C1-1: the node is bundled as a Tauri `externalBin` (`citrate`), which Tauri
/// installs into the app's resource dir as `citrate` (Tauri strips the target
/// triple suffix at bundle time). In dev, and for the stub-node CI path, an
/// override env var `CITRATE_NODE_BIN` points directly at a binary so the app
/// (and the tests) can run without a full bundle.
pub(crate) fn resolve_node_bin<R: Runtime>(
    app: &AppHandle<R>,
) -> std::result::Result<PathBuf, String> {
    if let Ok(p) = std::env::var("CITRATE_NODE_BIN") {
        let path = PathBuf::from(p);
        if path.exists() {
            return Ok(path);
        }
        return Err(format!(
            "CITRATE_NODE_BIN set but not found: {}",
            path.display()
        ));
    }
    // Bundled externalBin: installed next to the main executable (Contents/MacOS).
    crate::supervisor::resolve_external_bin(app, "citrate")
}

/// The member node config, compiled in.
///
/// Embedded rather than bundled as a Tauri resource so it cannot go missing at
/// runtime: a resource lookup that fails leaves the node with no bootnodes,
/// which is silent (0 peers) rather than loud. `include_str!` makes an absent
/// file a BUILD error instead.
const MEMBER_NODE_CONFIG: &str = include_str!("../config/member-node.toml");

/// The `{{DATA_DIR}}` placeholder in [`MEMBER_NODE_CONFIG`].
const DATA_DIR_PLACEHOLDER: &str = "{{DATA_DIR}}";

/// Write the member node config into `data_dir/node.toml` if it is not already
/// there, and return its path.
///
/// Does NOT overwrite an existing file: an operator who hand-edits their
/// bootnodes or ports must keep those edits across restarts and upgrades. The
/// cost is that a shipped bootnode change does not reach existing installs —
/// deliberate, since silently rewriting a user's config is worse. Delete the
/// file to regenerate.
fn ensure_node_config(
    data_dir: &std::path::Path,
    network: &crate::network_profile::ReadyNetwork,
) -> std::io::Result<PathBuf> {
    let path = data_dir.join("node.toml");
    if path.exists() {
        return Ok(path);
    }
    std::fs::create_dir_all(data_dir)?;
    // Escape for TOML basic strings: on Windows the path contains backslashes,
    // which would otherwise be read as escape sequences and yield a broken or
    // (worse) subtly wrong data_dir.
    let escaped = data_dir
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let rendered = crate::network_profile::render_node_network(MEMBER_NODE_CONFIG, network)
        .replace(DATA_DIR_PLACEHOLDER, &escaped);
    std::fs::write(&path, rendered)?;
    Ok(path)
}

#[cfg(test)]
pub(crate) use crate::node_genesis::retire_node_config;

/// Build the managed node state from a live app handle: the real OS keyring, the
/// bundled binary, an encrypted `node` data dir inside the app data dir, and the
/// local RPC url.
pub fn build_node_state<R: Runtime>(app: &AppHandle<R>) -> std::result::Result<NodeState, String> {
    let data_root = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let data_dir = data_root.join("node");
    let crash_record_path = data_root.join("node").join("crash-records.jsonl");
    let bin = resolve_node_bin(app)?;
    let owner = crate::lanes::l0::svc::SvcPaths::under(&data_root).owner;
    Ok(NodeState(
        NodeManager::new(
            // LEGACY namespace on purpose: this is the node's at-rest storage key,
            // not custody. Repointing it would orphan the encrypted node data dir.
            Box::new(OsKeyring::legacy()),
            bin,
            data_dir,
            crash_record_path,
            NODE_LOCAL_RPC_URL,
        )
        // V60 SVC-1 (review M1): the same owner lock the background service takes.
        .with_owner_lock(owner),
    ))
}

// ---------------------------------------------------------------------------
// Tauri commands — the NodeDomain bridge surface. Return status / () only.
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn node_status(app_h: tauri::AppHandle) -> std::result::Result<NodeStatus, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        // V60 SVC-1: while the background service runs the node, its status is the service's.
        if let Some(client) = crate::lanes::l0::svc::attached_client(&app_h) {
            match client.status() {
                Ok(s) => return Ok(s.node),
                Err(e) => {
                    eprintln!("[node] background service status failed: {e}");
                    crate::lanes::l0::svc::invalidate_link(&app_h);
                }
            }
        }
        let st0 = tauri::Manager::try_state::<NodeState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        node_status_sync(st0)
    })
    .await
}

/// Blocking body of [`node_status`]; reached only through [`crate::blocking::off_main`].
pub fn node_status_sync(state: State<'_, NodeState>) -> std::result::Result<NodeStatus, String> {
    Ok(state.0.status())
}

#[tauri::command]
pub async fn node_start(
    app_h: tauri::AppHandle,
    state: State<'_, NodeState>,
    custody: State<'_, crate::custody::CustodyState>,
) -> std::result::Result<(), String> {
    // Settings › Node CPU cap, read fresh so a change applies at this start (a running node
    // keeps its threads). An unreadable config keeps the cap set at app start.
    if let Ok(cfg) = crate::config::config_read_sync(app_h.clone()) {
        state.0.set_cpu_cap(cfg.cpu_cap);
    }
    // L0-WP36: on TOK1B the member PQAccount (token holder and payee), else as before.
    let coinbase = crate::lanes::l0::node_enroll::coinbase_for(&app_h, &custody.0);
    // V60 SVC-1: while the background service runs, it starts the node; the app hands it the
    // coinbase (a public address) and never starts a second node beside it.
    if let Some(client) = crate::lanes::l0::svc::attached_client(&app_h) {
        // Review M2: no wallet to mine to now means the service's node follows.
        client.call(crate::lanes::l0::svc::coinbase_op(coinbase))?;
        client.call(crate::lanes::l0::svc::SvcOp::NodeStart)?;
        return Ok(());
    }
    if let Some(cb) = coinbase {
        state.0.set_coinbase(cb);
    }
    state.0.start().map_err(|e| e.to_string())
}

/// W1.5: the coinbase to mine to, when the vault is unlocked; `None` starts a plain follower.
pub(crate) fn resolve_coinbase(custody: &crate::custody::CustodyVault) -> Option<String> {
    // W1.5 — arm the producer with a coinbase when the vault is unlocked.
    // Best-effort: a locked or absent wallet just starts a plain follower.
    if let Ok(info) = crate::wallet::address_auto_unlocked(custody) {
        // THE COINBASE MUST BE THE REGISTRY'S STAKER, NOT THE MEMBER'S EOA.
        //
        // Under the bond-clone model (#114/#127) the member's MemberBond CLONE is
        // what registers and bonds; §R' settlement enforces `coinbase == registered
        // staker` and rejects the block otherwise. Setting the EOA here meant an
        // armed, correctly-bonded validator failed EVERY block with:
        //
        //   Reward settlement rejected: coinbase e14d2f9d… != registered staker
        //   d9ff524e… for proposer 650609f7…
        //
        // The node looked healthy — synced, mining armed, peers fine — and produced
        // nothing, forever (observed 2026-08-06). This predates the bond-clone
        // retarget: mining to your own wallet was correct under the old self-bond
        // model and silently became wrong when the staker moved to the clone.
        //
        // Pre-grant (no bond deployed) the EOA is still the right coinbase: there is
        // no clone yet, and such a node is not a registered validator anyway.
        let rpc = crate::rpc::RpcClient::citrate();
        let coinbase = match crate::grant_status::read_grant_status(&rpc, &info.address) {
            Ok(g) if g.bond_deployed && !g.bond_address.is_empty() => g.bond_address,
            _ => info.address,
        };
        return Some(coinbase);
    }
    None
}

/// The REAL validator earnings — `(total, claimable)` SALT wei from
/// `ValidatorRegistry.rewardsOf(bytes32 pubkey)` on 40204 (citrate-chain
/// `contracts/src/ValidatorRegistry.sol:542`, a view keyed by any 32-byte key), read with
/// `eth_call` on the public RPC. The block subsidy accrues HERE, keyed by the validator
/// pubkey (W1.4). A key the registry never registered returns `(0, 0)` honestly — never a
/// fabricated number (Rule 1).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatorEarnings {
    pub total_wei: String,
    pub claimable_wei: String,
    /// The key these figures are `rewardsOf` — the requested key, or the node's own
    /// proposer key when none was requested. The app checks it against the member's
    /// validator key before showing the figures (#391).
    #[serde(rename = "proposerPubkey")]
    pub proposer_pubkey: String,
}

/// **Command — node_validator_earnings.** `pubkey` (optional, `0x` + 32 bytes hex) is the
/// validator key to read: the app passes `MemberBond.pubkey()` for a deployed bond (C1-V5),
/// which may differ from this node's key (#394). Without it, the node's own `proposer.key`
/// is read, as before. A malformed key is refused; it never falls back to the node's key.
#[tauri::command]
pub async fn node_validator_earnings(
    state: State<'_, NodeState>,
    pubkey: Option<String>,
) -> std::result::Result<ValidatorEarnings, String> {
    let rpc = crate::rpc::RpcClient::citrate();
    validator_earnings_for(
        &rpc,
        node_validator_registry_value(),
        pubkey.as_deref(),
        || state.0.proposer_pubkey(),
    )
}

/// Parse a validator key: `0x` + exactly 64 hex digits (bytes32).
fn parse_validator_key(hex_key: &str) -> std::result::Result<[u8; 32], String> {
    let raw = hex_key
        .strip_prefix("0x")
        .ok_or_else(|| format!("validator key {hex_key:?} must start with 0x"))?;
    let bytes = hex::decode(raw).map_err(|e| format!("bad validator key hex: {e}"))?;
    if bytes.len() != 32 {
        return Err(format!(
            "validator key is {} bytes, expected 32",
            bytes.len()
        ));
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Ok(key)
}

/// `ValidatorRegistry.rewardsOf(key)` for the requested validator key, or for the node's own
/// proposer key (`node_key`, read only when no key is requested).
pub fn validator_earnings_for<T: crate::rpc::RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    registry: &str,
    requested: Option<&str>,
    node_key: impl FnOnce() -> std::result::Result<String, String>,
) -> std::result::Result<ValidatorEarnings, String> {
    let key_hex = match requested {
        Some(k) => k.to_string(),
        None => node_key()?,
    };
    let key = parse_validator_key(&key_hex)?;
    let (total, claimable) = crate::validator::read_validator_rewards(rpc, registry, &key)?;
    Ok(ValidatorEarnings {
        total_wei: total.to_string(),
        claimable_wei: claimable.to_string(),
        proposer_pubkey: format!("0x{}", hex::encode(key)),
    })
}

/// W1.3 — the validator bond (SALT wei) the member sends as `msg.value` on
/// `registerValidator`. Matches the membership grant + `ValidatorRegistry.minStake`
/// (32,000 SALT). If minStake ever rises above this the register reverts (BadStake)
/// and the app surfaces the honest revert rather than a fabricated success.
const VALIDATOR_STAKE_WEI: u128 = 32_000u128 * 1_000_000_000_000_000_000u128;
/// Build the `{from,to,value,data,gas,chainId}` JSON the ceremony's `Transaction`
/// intent consumes for `MemberBond.activate` (the shape `transfer.rs` builds for a send).
/// `to` is the member's bond CLONE; `value` is 0 — the clone forwards its OWN principal
/// (the 32k is already inside it), so the member EOA only pays gas. A calldata tx must
/// carry explicit gas or the ceremony rejects it as undecodable; `gas` is the node's
/// estimate plus the margin (`money_gas`), never a fixed limit.
fn encode_activate_json(from: &str, bond: &str, calldata: &[u8], gas: u64) -> String {
    serde_json::json!({
        "from": from,
        "to": bond,
        "value": "0x0",
        "data": format!("0x{}", hex::encode(calldata)),
        "gas": format!("0x{gas:x}"),
        "chainId": format!("0x{:x}", crate::rpc::CITRATE_CHAIN_ID),
    })
    .to_string()
}

/// The `MemberBond.activate` tx JSON with the gas the node estimates for it (`money_gas`).
pub(crate) fn activate_tx_json<T: crate::rpc::RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    from: &str,
    bond: &str,
    calldata: &[u8],
) -> std::result::Result<String, String> {
    let gas = crate::money_gas::estimate(rpc, from, bond, 0, calldata)?;
    Ok(encode_activate_json(from, bond, calldata, gas))
}

/// W1.3 (bond-clone model, owner decision 2026-08-05 — reverses ADR-2026-07-27) —
/// activate the member's validator bond. The 32k already lives inside the member's
/// `MemberBond` clone (deployed + funded by `vault.grant` at payment). This reads the
/// live `bondOf(member)` escrow, signs the register digest — binding the CLONE as the
/// staker, because the clone (not the EOA) is what calls `registerValidator`, so the
/// registry sees `msg.sender = clone` — with the node's `proposer.key`, and submits
/// `MemberBond.activate(pubkey, sig)` TO the clone as a PENDING ceremony (Rule 3 — the
/// human approves; `sign_and_broadcast` signs the EIP-155 tx from the member EOA, which
/// is the clone's `onlyMember`). The tx carries NO value — the clone forwards its own
/// principal. Requires the node to have minted its key (started once); each leg errors
/// honestly (no deployed bond / already activated / underfunded).
#[tauri::command]
pub async fn node_register_validator(
    state: State<'_, NodeState>,
    custody: State<'_, crate::custody::CustodyState>,
    ceremony: State<'_, crate::ceremony::CeremonyState>,
) -> std::result::Result<crate::ceremony::CeremonyView, String> {
    let wallet = crate::wallet::address_auto_unlocked(&custody.0).map_err(|e| e.to_string())?;
    let rpc = crate::rpc::RpcClient::citrate();
    let intent = bond_activation_intent(
        &rpc,
        &wallet.address,
        &|chain_id, registry, staker, nonce| {
            // Sign the registration with the node's proposer key (seed stays in validator.rs).
            state.0.sign_registration(chain_id, registry, staker, nonce)
        },
    )?;
    Ok(ceremony.0.request(intent))
}

/// Signs a validator registration `(chain_id, registry, staker, nonce)` with a proposer key,
/// returning `(proposer_pubkey, ed25519_sig)`. Production: [`NodeManager::sign_registration`].
pub(crate) type RegistrationSigner<'a> =
    &'a dyn Fn(u64, &[u8; 20], &[u8; 20], u64) -> std::result::Result<([u8; 32], [u8; 64]), String>;

/// The body of [`node_register_validator`]: every live read and honesty guard, then the
/// `MemberBond.activate` intent the ceremony shows. Signs only the registration digest (through
/// `sign`), never a transaction. `member` is the wallet that sends `activate`.
pub(crate) fn bond_activation_intent<T: crate::rpc::RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    member: &str,
    sign: RegistrationSigner<'_>,
) -> std::result::Result<crate::ceremony::SignatureIntent, String> {
    let registry = crate::validator::parse_address_20(node_validator_registry_value())?;

    // Honesty guard (Rule 1): activation can only bond a clone that is deployed AND
    // funded, and only once. Read the live grant status keyed on the member EOA (the
    // address that will send `activate`, and the one `bondOf` is derived from). A
    // member whose grant has not landed has no deployed bond; one who already activated
    // would revert `AlreadyActivated`. Fail here with a clear reason rather than mint a
    // doomed ceremony that looks like activation succeeded.
    let grant = crate::grant_status::read_grant_status(rpc, member).map_err(|e| e.to_string())?;
    if !grant.bond_deployed {
        return Err(format!(
            "validator bond not ready: no MemberBond escrow is deployed for your wallet ({}). \
             The membership grant deploys and funds it at payment; if it hasn't arrived, the \
             treasury grant step is still pending — activation can't proceed until then.",
            member
        ));
    }
    if grant.has_validator {
        return Err(format!(
            "already a validator: your bond ({}) has already activated its proposer key.",
            grant.bond_address
        ));
    }
    // The clone forwards its principal to `registerValidator`; the funded principal
    // (set to the 32k at grant time) must meet the bond or `registerValidator` reverts.
    let principal: u128 = grant.attributed_principal_wei.parse().unwrap_or(0);
    if principal < VALIDATOR_STAKE_WEI {
        let salt = |w: u128| w / 1_000_000_000_000_000_000u128;
        return Err(format!(
            "validator bond underfunded: your MemberBond ({}) holds {} SALT of attributed \
             principal but activation needs {} (the 32k bond). The treasury grant funds this \
             automatically; if it hasn't fully landed, activation can't proceed yet.",
            grant.bond_address,
            salt(principal),
            salt(VALIDATOR_STAKE_WEI)
        ));
    }

    // The staker bound in the register digest is the CLONE (the `msg.sender` inside
    // `registry.registerValidator`), NOT the member EOA.
    let staker = crate::validator::parse_address_20(&grant.bond_address)?;
    // Live replay-guard nonce for the CLONE's registration digest (real read, never fabricated).
    let nonce =
        crate::validator::read_registration_nonce(rpc, node_validator_registry_value(), &staker)?;
    let (pubkey, sig) = sign(crate::rpc::CITRATE_CHAIN_ID, &registry, &staker, nonce)?;
    let calldata = crate::validator::member_bond_activate_calldata(&pubkey, &sig);
    // Sent FROM the member EOA (the clone's `onlyMember`) TO the clone, value 0.
    let raw = activate_tx_json(rpc, member, &grant.bond_address, &calldata)?;
    Ok(crate::ceremony::SignatureIntent {
        origin: "local-user".to_string(),
        kind: crate::ceremony::IntentKind::Transaction,
        chain_id: crate::rpc::CITRATE_CHAIN_ID,
        raw,
    })
}

/// W1.x — arm the block producer, CONSENSUS-GATED on being synced. Delegates to
/// [`NodeManager::arm_mining_if_synced`], which arms only when a coinbase is known
/// AND the node has caught up to the network tip (arming while behind reintroduces
/// the concurrent-producer wedge that caused the 54600 fork). On arm the node
/// respawns with `--mine --coinbase`, and the chain node then MINTS `proposer.key`
/// — the ed25519 validator identity the bond activation needs. Without this the node
/// stays a plain follower forever, never mints the key, and the bond can never
/// activate. Idempotent + honest: returns `true` iff it armed on THIS call (already
/// armed, no coinbase, or not-yet-synced all return `false`, never a fabricated arm).
#[tauri::command]
pub async fn node_arm_mining(
    app_h: tauri::AppHandle,
    state: State<'_, NodeState>,
) -> std::result::Result<bool, String> {
    // V60 SVC-1: the service's node is armed by the service (it also runs the gate every 30 s).
    if let Some(client) = crate::lanes::l0::svc::attached_client(&app_h) {
        let armed = client.call(crate::lanes::l0::svc::SvcOp::ArmMining)?;
        return Ok(armed.and_then(|v| v.as_bool()).unwrap_or(false));
    }
    // `Result` is required for an async command that borrows `State<'_>`; the
    // arm itself is infallible (a not-synced / no-coinbase node returns false).
    Ok(state.0.arm_mining_if_synced())
}

#[tauri::command]
pub async fn node_stop(app_h: tauri::AppHandle) -> std::result::Result<(), String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        // V60 SVC-1: a member Stop reaches the service's node (and is kept there until a Start).
        if let Some(client) = crate::lanes::l0::svc::attached_client(&app_h) {
            client.call(crate::lanes::l0::svc::SvcOp::NodeStop)?;
            return Ok(());
        }
        let st0 = tauri::Manager::try_state::<NodeState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        node_stop_sync(st0)
    })
    .await
}

/// Blocking body of [`node_stop`]; reached only through [`crate::blocking::off_main`].
pub fn node_stop_sync(state: State<'_, NodeState>) -> std::result::Result<(), String> {
    state.0.stop();
    Ok(())
}

/// Q-A.2/Q-B.2 — return the REAL recent node log lines (streamed stdout+stderr
/// from the supervised child's bounded ring). Honest empty when the node is not
/// running. The webview folds these into the Node LOG panel so a packaged build
/// shows live node output, never a fabricated template (Rule 1).
#[tauri::command]
pub async fn node_logs(app_h: tauri::AppHandle) -> std::result::Result<Vec<LogLine>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st0 = tauri::Manager::try_state::<NodeState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        node_logs_sync(st0)
    })
    .await
}

/// Blocking body of [`node_logs`]; reached only through [`crate::blocking::off_main`].
pub fn node_logs_sync(state: State<'_, NodeState>) -> std::result::Result<Vec<LogLine>, String> {
    Ok(state.0.logs())
}

/// CORE-N3 follow-up: the previous networks' chain data set aside in the node data dir
/// (`chain.<profile>.bak`), with sizes. Data source: the node data dir ([`crate::chain_backup`]).
#[tauri::command]
pub async fn node_old_network_data(
    app_h: tauri::AppHandle,
) -> std::result::Result<Vec<crate::chain_backup::ChainBackup>, String> {
    crate::blocking::off_main(move || {
        let st = tauri::Manager::try_state::<NodeState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        crate::chain_backup::list_chain_backups(&st.0.data_dir)
    })
    .await
}

/// CORE-N3 follow-up: remove one set-aside chain backup, at the size the member confirmed.
/// Refuses anything that is not a chain backup in the node data dir ([`crate::chain_backup`]).
/// Returns the bytes freed.
#[tauri::command]
pub async fn node_remove_old_network_data(
    app_h: tauri::AppHandle,
    name: String,
    confirmed_bytes: u64,
) -> std::result::Result<u64, String> {
    crate::blocking::off_main(move || {
        let st = tauri::Manager::try_state::<NodeState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        crate::chain_backup::remove_chain_backup(&st.0.data_dir, &name, confirmed_bytes)
            .map_err(|e| e.to_string())
    })
    .await
}

#[cfg(test)]
mod tests {
    include!("node_tests.rs");
}

/// The most recent supervised-node crash, or `None` if it has never crashed.
#[derive(serde::Serialize)]
pub struct LastCrash {
    /// Human-readable cause, taken from the node's own stderr tail (falling back
    /// to the exit status when stderr was empty). Never a generic placeholder.
    pub reason: String,
    #[serde(rename = "atUnixMs")]
    pub at_unix_ms: u64,
}

/// **Command — node_last_crash.** Read the last line of `crash-records.jsonl`.
///
/// The supervisor restarts a crashed node with backoff and, at the cap, gives up
/// and writes a record — but nothing surfaced it, so a validator could sit down
/// indefinitely while the app looked idle. The watchdog uses this to tell the
/// member WHY their node stopped ("LOCK: Resource temporarily unavailable",
/// "No space left on device") instead of a generic failure line (Rule 1).
///
/// Read-only and best-effort: a missing/short/corrupt file is `None`, never an
/// error that would itself need explaining.
#[tauri::command]
pub async fn node_last_crash<R: Runtime>(
    app_h: tauri::AppHandle<R>,
) -> std::result::Result<Option<LastCrash>, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || Ok(node_last_crash_sync(app_h.clone()))).await
}

/// Blocking body of [`node_last_crash`]; reached only through [`crate::blocking::off_main`].
pub fn node_last_crash_sync<R: Runtime>(app: AppHandle<R>) -> Option<LastCrash> {
    let path = app
        .path()
        .app_data_dir()
        .ok()?
        .join("node")
        .join("crash-records.jsonl");
    let contents = std::fs::read_to_string(path).ok()?;
    let last = contents.lines().rev().find(|l| !l.trim().is_empty())?;
    let v: serde_json::Value = serde_json::from_str(last).ok()?;
    let stderr_tail = v
        .get("stderr_tail")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim();
    let exit = v.get("exit").and_then(|x| x.as_str()).unwrap_or("").trim();
    // Prefer the node's own words; fall back to the exit status.
    let reason = if stderr_tail.is_empty() {
        exit
    } else {
        stderr_tail
    };
    if reason.is_empty() {
        return None;
    }
    // Keep it to one readable line for a toast.
    let reason: String = reason
        .lines()
        .next()
        .unwrap_or(reason)
        .chars()
        .take(180)
        .collect();
    Some(LastCrash {
        reason,
        at_unix_ms: v.get("at_unix_ms").and_then(|x| x.as_u64()).unwrap_or(0),
    })
}
