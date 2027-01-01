//! When a desktop node may produce blocks.
//!
//! Being caught up to the public RPC's height is not enough. A node can sit at the right height
//! on another branch, the public RPC can itself be stalled, and a desktop producer next to a
//! single fleet producer is the case the network does not yet handle well. So the producer is
//! armed only when ALL of these hold, and disarmed again by the watchdog when one stops holding:
//!
//! 1. the network's newest block is recent (the public RPC is not stalled);
//! 2. this node is within [`crate::node::is_caught_up`] of the network tip;
//! 3. this node's own chain (synced from its peers) has the SAME block hash as the public RPC at
//!    a common height, so two sources agree on the branch, not just the height;
//! 4. this node has at least [`MIN_PEERS`] peers;
//! 5. at least [`MIN_OTHER_PRODUCERS`] producers other than this node sealed blocks recently;
//! 6. the coinbase may produce at all: it is a member's bond with stake in the validator registry
//!    or carrying the member's grant ([`crate::grant_status::may_produce`], #1892 hardening). This
//!    is the app's own arming condition, read here so the app's arm and the background service's
//!    tick, which both run this gate, decide alike. On a TOK1B book (L0-WP36) the condition is
//!    instead the consensus payout's own: the coinbase holds a live member token whose live
//!    validator key set in `ValidatorRegistryV2` is THIS node's proposer key
//!    ([`crate::lanes::l0::node_enroll`]). A node that is not enrolled stays a full node that
//!    does not produce, and the hold names why (owner decision 2026-12-20).
//!
//! Every input is read from a real RPC (Rule 1); any read that fails holds production.

use serde_json::{json, Value};

use crate::rpc::RpcTransport;

/// The public RPC's newest block must be at most this old (seconds). 40204 seals every ~2s;
/// a minute of silence means the network (or the public RPC) is not progressing.
pub const MAX_TIP_AGE_SECS: u64 = 60;

/// The minimum live peer count of this node.
pub const MIN_PEERS: u64 = 2;

/// How many producers other than this node must have sealed blocks in the recent window.
pub const MIN_OTHER_PRODUCERS: usize = 2;

/// How many recent public blocks the producer count reads.
pub const PRODUCER_SAMPLES: u64 = 24;

/// The spacing of those reads, in blocks. Prime, so producers that take turns in a short
/// rotation (every 2nd or 3rd block, …) are not all missed by sampling in step with them.
pub const PRODUCER_STEP: u64 = 13;

/// The recent window the producer count spans (~10 minutes at 2s blocks).
pub const PRODUCER_WINDOW: u64 = PRODUCER_SAMPLES * PRODUCER_STEP;

/// How far below the lower of the two heads the branch check compares hashes, so both sides
/// have the block and a fresh tip that has not propagated yet is not a false mismatch.
pub const BRANCH_CHECK_DEPTH: u64 = 8;

/// One block as the gate needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockRef {
    pub number: u64,
    pub hash: String,
    pub miner: String,
    pub timestamp: u64,
}

/// What the gate reads. `None` means the read failed.
#[derive(Debug, Clone, Default)]
pub struct MiningEvidence {
    /// This node's coinbase (its own blocks are not counted as other producers).
    pub coinbase: Option<String>,
    pub local_head: Option<u64>,
    pub local_peers: Option<u64>,
    pub network_tip: Option<BlockRef>,
    /// `(height, local hash, public hash)` at the branch-check height.
    pub branch_check: Option<(u64, Option<String>, Option<String>)>,
    /// Miners of the sampled recent public blocks (empty when the reads failed).
    pub recent_miners: Vec<String>,
    /// Whether the coinbase may produce ([`crate::grant_status::read_producer_eligibility`]).
    pub producer_eligible: Option<bool>,
    /// L0-WP36: on a TOK1B book, where this node's producer enrollment stands for the coinbase
    /// (`None` on an r1007 book, or when it could not be read).
    pub tok1b_enrollment: Option<crate::lanes::l0::node_enroll::EnrollState>,
    /// Wall clock, unix seconds.
    pub now_secs: u64,
    /// L0-WP28a: this build has no producer path for the active network ([`network_hold`]).
    /// Set by [`gather`] before any read; then nothing else is read.
    pub no_producer_path: bool,
}

/// Why production is held. The text is shown to the member as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MiningHold {
    /// L0-WP28a: this build has no producer path for the active network (see [`network_hold`]).
    NoProducerPathOnNetwork,
    NoCoinbase,
    NodeRpcDown,
    NetworkUnreachable,
    NetworkStalled {
        age_secs: u64,
    },
    Behind {
        local: u64,
        tip: u64,
    },
    OnAnotherBranch {
        height: u64,
    },
    TooFewPeers {
        peers: u64,
    },
    TooFewProducers {
        others: usize,
    },
    /// The coinbase has no validator bond or membership grant on chain.
    NotAProducer,
    /// Whether the coinbase may produce could not be read.
    ProducerUnread,
    /// L0-WP36: on TOK1B this node is not (yet) the coinbase's enrolled producer.
    NotEnrolled(crate::lanes::l0::node_enroll::EnrollState),
    /// 0.6.7: the gate turned production off a short while ago; turning it back on waits this
    /// many more seconds ([`ArmGuard`]'s re-arm backoff).
    RearmBackoff {
        secs: u64,
    },
}

impl std::fmt::Display for MiningHold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MiningHold::NoProducerPathOnNetwork => write!(
                f,
                "Block production is off: this version cannot register a desktop node as a block producer on this network."
            ),
            MiningHold::NoCoinbase => write!(f, "Block production is off: no wallet address yet."),
            MiningHold::NodeRpcDown => write!(f, "Block production is off: the node is not answering yet."),
            MiningHold::NetworkUnreachable => {
                write!(f, "Block production is off: the network could not be reached to confirm the chain head.")
            }
            MiningHold::NetworkStalled { age_secs } => write!(
                f,
                "Block production is off: the network's newest block is {age_secs}s old, so the chain is not progressing."
            ),
            MiningHold::Behind { local, tip } => write!(
                f,
                "Block production is off until this node catches up (block {local} of {tip})."
            ),
            MiningHold::OnAnotherBranch { height } => write!(
                f,
                "Block production is off: at block {height} this node's chain differs from the network's."
            ),
            MiningHold::TooFewPeers { peers } => write!(
                f,
                "Block production is off: this node has {peers} peer(s), it needs at least {MIN_PEERS}."
            ),
            MiningHold::TooFewProducers { others } => write!(
                f,
                "Block production is off: {others} other producer(s) are live, at least {MIN_OTHER_PRODUCERS} are needed first."
            ),
            MiningHold::NotAProducer => write!(
                f,
                "Block production is off: this wallet has no validator bond or membership grant on chain."
            ),
            MiningHold::ProducerUnread => write!(
                f,
                "Block production is off: this wallet's validator bond and membership grant could not be read."
            ),
            MiningHold::NotEnrolled(s) => write!(f, "{}", s.sentence()),
            MiningHold::RearmBackoff { secs } => write!(
                f,
                "Block production is off for about {} more minute(s): it was turned off a short while ago, and turning it back on waits so the node is not restarted over and over.",
                secs.div_ceil(60).max(1)
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// The arm guard (0.6.7): the armed-boot hold and the re-arm backoff.
// ---------------------------------------------------------------------------

/// The longest an armed incarnation that has not yet been seen caught up is held armed while the
/// gate says [`MiningHold::NodeRpcDown`] or [`MiningHold::Behind`]. A node reopening its chain
/// database took 2.5 to 4.5 minutes on member machines under memory pressure, then has the blocks
/// it missed meanwhile to apply; 20 minutes covers that several times over. A node that has not
/// caught up by then is disarmed as before.
pub const ARMED_BOOT_HOLD_MAX: std::time::Duration = std::time::Duration::from_secs(20 * 60);

/// After a disarm the recovered follower waits this long before the first retry.
pub const REARM_FIRST_GAP: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The cap on the re-arm wait, which doubles after each disarm in a streak.
pub const REARM_MAX_GAP: std::time::Duration = std::time::Duration::from_secs(4 * 60 * 60);

/// The streak ends once the producer has been armed and seen caught up, without a break in one
/// incarnation, for this long: 30 minutes is about 900 blocks at 2 s, far past any boot or
/// catch-up, so a node that got there was producing normally and its next disarm starts again at
/// [`REARM_FIRST_GAP`].
pub const REARM_RESET_AFTER: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// One run of the node: the supervisor's instance and incarnation (as
/// [`crate::node_liveness`] reads them). An arm or disarm respawn is a new supervisor instance;
/// a supervised restart of the same supervisor is a new incarnation.
pub type NodeRun = (u64, u64);

/// A follower that is still restoring the database has no retry deadline yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RearmWait {
    AwaitingFollower { secs: u64 },
    Countdown { secs: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Retry {
    gap_ms: u64,
    /// First passing gate on a live follower, bound to that exact child.
    ready: Option<(NodeRun, u64)>,
}

/// What an ARMED producer does with a gate verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmedStep {
    /// The gate allows production: stay armed.
    Keep,
    /// This incarnation is still booting or catching up after the arm (the node is not answering
    /// yet, or is behind) and has not been seen caught up: stay armed, do not restart it. The
    /// chain node itself refuses to seal while it is syncing (see [`ArmGuard`]).
    BootHold,
    /// Disarm (the gate's behaviour before 0.6.7).
    Disarm,
}

/// A hold the gate can only reach after its caught-up check passed: the local head was within
/// [`crate::node::is_caught_up`] of the network tip when it was read.
fn hold_implies_caught_up(hold: &MiningHold) -> bool {
    matches!(
        hold,
        MiningHold::OnAnotherBranch { .. }
            | MiningHold::TooFewPeers { .. }
            | MiningHold::TooFewProducers { .. }
            | MiningHold::NotAProducer
            | MiningHold::ProducerUnread
            | MiningHold::NotEnrolled(_)
    )
}

/// A hold an armed incarnation that has not been seen caught up yet is held through.
fn is_boot_hold(hold: &MiningHold) -> bool {
    matches!(hold, MiningHold::NodeRpcDown | MiningHold::Behind { .. })
}

/// The armed-boot hold and the re-arm backoff (0.6.7). Pure: time is the `now_ms` it is given.
///
/// The loop it ends (0.6.6): the gate armed a caught-up follower, the arm respawned the node with
/// `--mine`, and 30 s later the watchdog read the new process, still reopening its chain database
/// (minutes), as [`MiningHold::NodeRpcDown`] and disarmed it, which respawned it again as a
/// follower; that one caught up, was armed again, and so on with no pause.
///
/// - **Armed-boot hold:** after an arm, an incarnation that has not yet been seen caught up is
///   not disarmed for [`MiningHold::NodeRpcDown`] or [`MiningHold::Behind`] (at most
///   [`ARMED_BOOT_HOLD_MAX`] from the first such hold, across supervised restarts). Any other hold disarms at once, and once the incarnation has been
///   seen caught up every hold disarms as before (a node that falls behind after catching up, a
///   branch mismatch, a lost enrollment or key). Safe because the bundled chain node does not seal
///   a block while it is booting or syncing, whatever `--mine` says: its producer refuses until
///   its DAG has hydrated, until initial sync since start has completed (within 3 blocks of the
///   heads its peers sent), and while it is more than 3 blocks behind the best validly signed peer
///   head that chains to a block it holds (citrate-chain `node/src/producer.rs`,
///   `ProduceCatchupGate`).
/// - **Re-arm backoff:** after a disarm, the first passing follower check starts
///   [`REARM_FIRST_GAP`], doubling with each disarm up to [`REARM_MAX_GAP`]. Restoring the
///   database can take longer than the gap. Count only time after recovery and require a
///   passing check in the same run at expiry. The streak ends after [`REARM_RESET_AFTER`]
///   of armed, caught-up operation in one incarnation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArmGuard {
    /// The armed incarnation that has been seen caught up.
    caught_up_run: Option<NodeRun>,
    /// Since when (unix ms) the armed producer has been seen caught up in that incarnation.
    caught_up_since_ms: Option<u64>,
    /// Since when (unix ms) the boot hold has been holding. Not restarted by a new incarnation
    /// (a crash-looping armed node is not held past the limit), only by an arm or by the node
    /// being seen caught up.
    boot_hold: Option<u64>,
    /// Gate disarms in the current streak.
    streak: u32,
    retry: Option<Retry>,
}

impl ArmGuard {
    /// The producer was just armed: nothing of the new incarnation has been seen yet.
    pub fn on_armed(&mut self) {
        self.caught_up_run = None;
        self.caught_up_since_ms = None;
        self.boot_hold = None;
        self.retry = None;
    }

    /// Read-only status. Neither a poll nor a child start can begin the countdown.
    pub(crate) fn rearm_wait(&self, run: Option<NodeRun>, now_ms: u64) -> Option<RearmWait> {
        let retry = self.retry.as_ref()?;
        if let Some((ready_run, since)) = retry.ready {
            if run == Some(ready_run) {
                let left = retry.gap_ms.saturating_sub(now_ms.saturating_sub(since));
                return (left > 0).then(|| RearmWait::Countdown {
                    secs: left.div_ceil(1000),
                });
            }
        }
        Some(RearmWait::AwaitingFollower {
            secs: retry.gap_ms.div_ceil(1000),
        })
    }

    /// Only a successful gate can arm. A failed retry or replacement child must
    /// establish recovery again. The first promotion has no extra delay.
    pub(crate) fn follower_verdict(
        &mut self,
        allowed: bool,
        run: Option<NodeRun>,
        now_ms: u64,
    ) -> bool {
        let Some(run) = run else {
            return false;
        };
        let Some(retry) = self.retry.as_mut() else {
            return allowed;
        };
        if !allowed {
            retry.ready = None;
            return false;
        }
        if let Some((ready_run, since)) = retry.ready {
            if ready_run == run {
                return now_ms.saturating_sub(since) >= retry.gap_ms;
            }
        }
        retry.ready = Some((run, now_ms));
        false
    }

    /// The re-arm wait the next gate disarm sets.
    pub fn next_gap(&self) -> std::time::Duration {
        let factor = 1u32.checked_shl(self.streak.min(31)).unwrap_or(u32::MAX);
        REARM_FIRST_GAP
            .checked_mul(factor)
            .unwrap_or(REARM_MAX_GAP)
            .min(REARM_MAX_GAP)
    }

    /// Decide what an armed producer does with `verdict`, read while the node ran as `run`
    /// (`None`: no supervised run could be read).
    pub fn armed_verdict(
        &mut self,
        verdict: &Result<(), MiningHold>,
        run: Option<NodeRun>,
        now_ms: u64,
    ) -> ArmedStep {
        let caught_up = match verdict {
            Ok(()) => true,
            Err(hold) => hold_implies_caught_up(hold),
        };
        if caught_up {
            if let Some(r) = run {
                if self.caught_up_run != Some(r) {
                    self.caught_up_run = Some(r);
                    self.caught_up_since_ms = Some(now_ms);
                }
            }
            self.boot_hold = None;
            if verdict.is_ok() {
                let since = *self.caught_up_since_ms.get_or_insert(now_ms);
                if now_ms.saturating_sub(since) >= REARM_RESET_AFTER.as_millis() as u64 {
                    self.streak = 0;
                }
                return ArmedStep::Keep;
            }
            return ArmedStep::Disarm;
        }
        let Err(hold) = verdict else {
            return ArmedStep::Keep;
        };
        // Seen caught up in this incarnation (or no run to tell, after one was): as before.
        let seen = match run {
            Some(r) => self.caught_up_run == Some(r),
            None => self.caught_up_run.is_some(),
        };
        if seen || !is_boot_hold(hold) {
            return ArmedStep::Disarm;
        }
        let started = *self.boot_hold.get_or_insert(now_ms);
        if now_ms.saturating_sub(started) >= ARMED_BOOT_HOLD_MAX.as_millis() as u64 {
            return ArmedStep::Disarm;
        }
        ArmedStep::BootHold
    }

    /// Reserve the next gap at disarm. Its clock starts on follower recovery.
    pub fn on_gate_disarm(&mut self, now_ms: u64) {
        let sustained = self
            .caught_up_since_ms
            .is_some_and(|s| now_ms.saturating_sub(s) >= REARM_RESET_AFTER.as_millis() as u64);
        if sustained {
            self.streak = 0;
        }
        let gap = self.next_gap();
        self.streak = self.streak.saturating_add(1);
        self.on_armed();
        self.retry = Some(Retry {
            gap_ms: gap.as_millis() as u64,
            ready: None,
        });
    }
}

/// L0-WP28a: the hold that comes before every network read. This build's r1007 producer path
/// (grant read, bond activation, coinbase) is written against the r1007 `ValidatorRegistry`; the
/// TOK1B producer path (L0-WP36, `lanes::l0::node_enroll`: ValidatorRegistryV2 enrollment, the
/// member PQAccount as coinbase) is written against the membership token the profile names. A
/// network with neither is one where a desktop node here is not a registered producer and must not
/// produce blocks, whatever the network conditions are and whichever path asks (the app, a
/// command, the background service). `v1_registry` is `crate::addresses::validator_registry()`
/// (empty when the book has none); `tok1b_token` is `node_enroll::tok1b_member_sbt()`.
/// [`gather`] applies it.
pub fn network_hold(v1_registry: &str, tok1b_token: Option<&str>) -> Option<MiningHold> {
    if v1_registry.is_empty() && tok1b_token.is_none() {
        Some(MiningHold::NoProducerPathOnNetwork)
    } else {
        None
    }
}

/// The decision. Pure: every input is in `ev`.
pub fn evaluate(ev: &MiningEvidence) -> Result<(), MiningHold> {
    if ev.no_producer_path {
        return Err(MiningHold::NoProducerPathOnNetwork);
    }
    let Some(coinbase) = ev.coinbase.as_deref() else {
        return Err(MiningHold::NoCoinbase);
    };
    let Some(local) = ev.local_head else {
        return Err(MiningHold::NodeRpcDown);
    };
    let Some(tip) = ev.network_tip.as_ref() else {
        return Err(MiningHold::NetworkUnreachable);
    };
    let age_secs = ev.now_secs.saturating_sub(tip.timestamp);
    if age_secs > MAX_TIP_AGE_SECS {
        return Err(MiningHold::NetworkStalled { age_secs });
    }
    if !crate::node::is_caught_up(local, tip.number) {
        return Err(MiningHold::Behind {
            local,
            tip: tip.number,
        });
    }
    match &ev.branch_check {
        Some((height, Some(l), Some(p))) => {
            if !l.eq_ignore_ascii_case(p) {
                return Err(MiningHold::OnAnotherBranch { height: *height });
            }
        }
        Some((_, None, _)) => return Err(MiningHold::NodeRpcDown),
        _ => return Err(MiningHold::NetworkUnreachable),
    }
    let peers = ev.local_peers.unwrap_or(0);
    if peers < MIN_PEERS {
        return Err(MiningHold::TooFewPeers { peers });
    }
    let mut others: Vec<String> = ev
        .recent_miners
        .iter()
        .map(|m| m.to_ascii_lowercase())
        .filter(|m| !m.eq_ignore_ascii_case(coinbase))
        .collect();
    others.sort();
    others.dedup();
    if others.len() < MIN_OTHER_PRODUCERS {
        return Err(MiningHold::TooFewProducers {
            others: others.len(),
        });
    }
    if let Some(s) = ev.tok1b_enrollment {
        if s != crate::lanes::l0::node_enroll::EnrollState::Enrolled {
            return Err(MiningHold::NotEnrolled(s));
        }
    }
    match ev.producer_eligible {
        Some(true) => Ok(()),
        Some(false) => Err(MiningHold::NotAProducer),
        None => Err(MiningHold::ProducerUnread),
    }
}

/// The heights the producer count reads: `PRODUCER_SAMPLES` heights `PRODUCER_STEP` apart,
/// ending at `tip`, newest first, never below 1.
pub fn sample_heights(tip: u64) -> Vec<u64> {
    (0..PRODUCER_WINDOW)
        .step_by(PRODUCER_STEP as usize)
        .map(|offset| tip.saturating_sub(offset))
        .filter(|h| *h >= 1)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .rev()
        .collect()
}

fn rpc_result<T: RpcTransport>(t: &T, method: &str, params: Value) -> Option<Value> {
    let resp = t
        .call(json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .ok()?;
    if resp.get("error").is_some() {
        return None;
    }
    resp.get("result").cloned()
}

fn hex_u64(v: &Value) -> Option<u64> {
    u64::from_str_radix(v.as_str()?.trim_start_matches("0x"), 16).ok()
}

fn block_number<T: RpcTransport>(t: &T) -> Option<u64> {
    hex_u64(&rpc_result(t, "eth_blockNumber", json!([]))?)
}

/// `eth_getBlockByNumber(n | "latest", false)` reduced to a [`BlockRef`].
pub fn block_ref<T: RpcTransport>(t: &T, number: Option<u64>) -> Option<BlockRef> {
    let tag = match number {
        Some(n) => json!(format!("0x{n:x}")),
        None => json!("latest"),
    };
    let b = rpc_result(t, "eth_getBlockByNumber", json!([tag, false]))?;
    Some(BlockRef {
        number: hex_u64(b.get("number")?)?,
        hash: b.get("hash")?.as_str()?.to_string(),
        miner: b.get("miner")?.as_str()?.to_string(),
        timestamp: hex_u64(b.get("timestamp")?)?,
    })
}

/// Read every input of [`evaluate`] from this node's RPC (`local`) and the public RPC
/// (`public`). Stops reading at the first failed prerequisite; [`evaluate`] then names it.
/// `node_key` is this node's proposer key (`0x` + 64 hex), read by the caller from the node's
/// `proposer.key`; `None` before the node minted it.
pub fn gather<L: RpcTransport, P: RpcTransport>(
    local: &L,
    public: &P,
    coinbase: Option<String>,
    node_key: Option<String>,
    now_secs: u64,
) -> MiningEvidence {
    let tok1b_token = crate::lanes::l0::node_enroll::tok1b_member_sbt();
    gather_on(
        crate::addresses::validator_registry(),
        tok1b_token.as_deref(),
        local,
        public,
        coinbase,
        node_key,
        now_secs,
    )
}

/// [`gather`] for a network given by its two producer-path inputs: the book's v1 registry (empty
/// when it has none) and the profile's TOK1B membership token (`None` when it names none).
fn gather_on<L: RpcTransport, P: RpcTransport>(
    v1_registry: &str,
    tok1b_token: Option<&str>,
    local: &L,
    public: &P,
    coinbase: Option<String>,
    node_key: Option<String>,
    now_secs: u64,
) -> MiningEvidence {
    let mut ev = MiningEvidence {
        coinbase,
        now_secs,
        ..MiningEvidence::default()
    };
    // L0-WP28a: first, and before any read. `gather` is the one place every arm path's evidence
    // comes from (`NodeManager::mining_gate`: the app, `node_arm_mining`, the background service).
    // L0-WP36: a TOK1B network has a producer path (enrollment), so only a network with neither
    // path holds here; the TOK1B conditions are read below.
    if network_hold(v1_registry, tok1b_token).is_some() {
        ev.no_producer_path = true;
        return ev;
    }
    if ev.coinbase.is_none() {
        return ev;
    }
    ev.local_head = block_number(local);
    let Some(local_head) = ev.local_head else {
        return ev;
    };
    ev.network_tip = block_ref(public, None);
    let Some(tip) = ev.network_tip.clone() else {
        return ev;
    };
    let height = local_head
        .min(tip.number)
        .saturating_sub(BRANCH_CHECK_DEPTH);
    ev.branch_check = Some((
        height,
        block_ref(local, Some(height)).map(|b| b.hash),
        block_ref(public, Some(height)).map(|b| b.hash),
    ));
    ev.local_peers = rpc_result(local, "net_peerCount", json!([])).and_then(|v| hex_u64(&v));
    ev.recent_miners = sample_heights(tip.number)
        .into_iter()
        .filter_map(|h| block_ref(public, Some(h)).map(|b| b.miner))
        .collect();
    // L0-WP36: on a TOK1B network the coinbase must be the member account holding a live token
    // whose live key set is this node's key (the consensus payout's rule). Data source (Rule 7):
    // the public RPC, via node_enroll (MemberSBTv2 from the profile, its slasher() registry).
    if tok1b_token.is_some() {
        let rpc = crate::rpc::RpcClient::with_transport(Borrowed(public));
        ev.tok1b_enrollment = ev
            .coinbase
            .as_deref()
            .and_then(|c| tok1b_enrollment(&rpc, c, node_key.as_deref()));
        ev.producer_eligible = ev
            .tok1b_enrollment
            .map(|s| s == crate::lanes::l0::node_enroll::EnrollState::Enrolled);
        return ev;
    }
    // Data source (Rule 7): the public 40204 RPC, via grant_status::read_producer_eligibility.
    ev.producer_eligible = ev.coinbase.as_deref().and_then(|c| {
        let rpc = crate::rpc::RpcClient::with_transport(Borrowed(public));
        crate::grant_status::read_producer_eligibility(&rpc, c).ok()
    });
    ev
}

/// L0-WP36: this node's enrollment for `coinbase` on the TOK1B registry. `None` off a TOK1B network
/// or when a read fails (the gate then holds as unread).
pub fn tok1b_enrollment<T: RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    coinbase: &str,
    node_key: Option<&str>,
) -> Option<crate::lanes::l0::node_enroll::EnrollState> {
    use crate::lanes::l0::node_enroll as ne;
    let (sbt, registry) = ne::tok1b_contracts(rpc).ok()??;
    let holder = ne::parse_addr(coinbase).ok()?;
    let key = match node_key {
        Some(k) => Some(ne::parse_word(k).ok()?),
        None => None,
    };
    let standing = ne::read_standing(rpc, &sbt, &registry, &holder, key.as_ref()).ok()?;
    Some(ne::decide(&standing, key.as_ref()))
}

/// A borrowed transport, so [`gather`] can read through an `RpcClient` over its `public` RPC.
struct Borrowed<'a, P>(&'a P);

impl<P: RpcTransport> RpcTransport for Borrowed<'_, P> {
    fn call(&self, body: Value) -> Result<Value, crate::rpc::RpcError> {
        self.0.call(body)
    }
}

/// Unix seconds now (0 if the clock is before 1970, which then reads as a stalled network).
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    include!("mining_gate_tests.rs");
}
