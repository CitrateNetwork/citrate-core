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
        }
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
