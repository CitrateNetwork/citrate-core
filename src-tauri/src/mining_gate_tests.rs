// Tests for the desktop mining gate. Included into `mining_gate::tests`.

use super::*;
use crate::rpc::RpcError;
use std::collections::HashMap;

const ME: &str = "0x88fd000000000000000000000000000000000001";
const FLEET_A: &str = "0x6f24c86bea62e4676217f1cec762c8ebaeff2880";
const FLEET_B: &str = "0x47fb000000000000000000000000000000000002";
const NOW: u64 = 1_800_000_000;

fn tip(number: u64, miner: &str, age: u64) -> BlockRef {
    BlockRef { number, hash: format!("0xh{number}"), miner: miner.into(), timestamp: NOW - age }
}

/// Evidence where every condition holds.
/// The r1007 book as 0.5.x embedded it. `gather` holds on a book with no v1 ValidatorRegistry (the
/// shipped TOK1B book, L0-WP28a), so the network-condition tests below gather under the r1007 book
/// on this thread. Dropping the guard restores the shipped book.
struct R1007Book;
impl R1007Book {
    fn set() -> Self {
        crate::addresses::set_thread_test_book(include_str!("../../src/fl/fixtures/r1007-book.json"))
            .expect("the r1007 book fixture loads");
        R1007Book
    }
}
impl Drop for R1007Book {
    fn drop(&mut self) {
        crate::addresses::clear_thread_test_book();
    }
}

fn healthy() -> MiningEvidence {
    MiningEvidence {
        coinbase: Some(ME.into()),
        local_head: Some(1_000),
        local_peers: Some(4),
        network_tip: Some(tip(1_002, FLEET_A, 3)),
        branch_check: Some((992, Some("0xabc".into()), Some("0xABC".into()))),
        recent_miners: vec![FLEET_A.into(), FLEET_B.into(), FLEET_A.into()],
        producer_eligible: Some(true),
        tok1b_enrollment: None,
        now_secs: NOW,
        no_producer_path: false,
    }
}

#[test]
fn arms_only_when_every_condition_holds() {
    assert_eq!(evaluate(&healthy()), Ok(()));
}

#[test]
fn no_coinbase_holds() {
    let ev = MiningEvidence { coinbase: None, ..healthy() };
    assert_eq!(evaluate(&ev), Err(MiningHold::NoCoinbase));
}

#[test]
fn unreachable_network_holds() {
    let ev = MiningEvidence { network_tip: None, ..healthy() };
    assert_eq!(evaluate(&ev), Err(MiningHold::NetworkUnreachable));
}

/// The 2026-10-14 shape: the public RPC froze while a desktop node kept sealing alone. A
/// stale network tip must hold production even though the local node looks caught up to it.
#[test]
fn stalled_network_tip_holds() {
    let ev = MiningEvidence { network_tip: Some(tip(1_002, FLEET_A, 3_600)), ..healthy() };
    assert_eq!(evaluate(&ev), Err(MiningHold::NetworkStalled { age_secs: 3_600 }));
}

#[test]
fn behind_holds() {
    let ev = MiningEvidence { local_head: Some(500), ..healthy() };
    assert_eq!(evaluate(&ev), Err(MiningHold::Behind { local: 500, tip: 1_002 }));
}

/// Same height, different branch: the height check alone would arm here.
#[test]
fn another_branch_holds() {
    let ev = MiningEvidence {
        branch_check: Some((992, Some("0xaaa".into()), Some("0xbbb".into()))),
        ..healthy()
    };
    assert_eq!(evaluate(&ev), Err(MiningHold::OnAnotherBranch { height: 992 }));
}

#[test]
fn missing_branch_reads_hold() {
    let local_missing = MiningEvidence { branch_check: Some((992, None, Some("0x1".into()))), ..healthy() };
    assert_eq!(evaluate(&local_missing), Err(MiningHold::NodeRpcDown));
    let public_missing = MiningEvidence { branch_check: Some((992, Some("0x1".into()), None)), ..healthy() };
    assert_eq!(evaluate(&public_missing), Err(MiningHold::NetworkUnreachable));
    let none = MiningEvidence { branch_check: None, ..healthy() };
    assert_eq!(evaluate(&none), Err(MiningHold::NetworkUnreachable));
}

#[test]
fn too_few_peers_holds() {
    let ev = MiningEvidence { local_peers: Some(1), ..healthy() };
    assert_eq!(evaluate(&ev), Err(MiningHold::TooFewPeers { peers: 1 }));
    let unknown = MiningEvidence { local_peers: None, ..healthy() };
    assert_eq!(evaluate(&unknown), Err(MiningHold::TooFewPeers { peers: 0 }));
}

/// One fleet producer (today's network) holds desktop production.
#[test]
fn a_single_other_producer_holds() {
    let ev = MiningEvidence { recent_miners: vec![FLEET_A.into(); 24], ..healthy() };
    assert_eq!(evaluate(&ev), Err(MiningHold::TooFewProducers { others: 1 }));
}

/// This node's own blocks never count toward the producer minimum (case-insensitive).
#[test]
fn own_blocks_do_not_count_as_other_producers() {
    let ev = MiningEvidence {
        recent_miners: vec![FLEET_A.into(), ME.to_ascii_uppercase().replace("0X", "0x"), ME.into()],
        ..healthy()
    };
    assert_eq!(evaluate(&ev), Err(MiningHold::TooFewProducers { others: 1 }));
}

#[test]
fn producer_addresses_are_compared_case_insensitively() {
    let ev = MiningEvidence {
        recent_miners: vec![FLEET_A.into(), FLEET_A.to_ascii_uppercase().replace("0X", "0x")],
        ..healthy()
    };
    assert_eq!(evaluate(&ev), Err(MiningHold::TooFewProducers { others: 1 }));
}

/// #1892 hardening: a node whose coinbase is neither bonded nor granted follows, however healthy
/// the network is; an unread eligibility holds too (fail closed).
#[test]
fn a_coinbase_without_bond_or_grant_holds() {
    let ev = MiningEvidence { producer_eligible: Some(false), ..healthy() };
    assert_eq!(evaluate(&ev), Err(MiningHold::NotAProducer));
    let unread = MiningEvidence { producer_eligible: None, ..healthy() };
    assert_eq!(evaluate(&unread), Err(MiningHold::ProducerUnread));
}

#[test]
fn every_hold_names_its_reason() {
    for (hold, needle) in [
        (MiningHold::NetworkStalled { age_secs: 90 }, "90s old"),
        (MiningHold::Behind { local: 5, tip: 9 }, "block 5 of 9"),
        (MiningHold::OnAnotherBranch { height: 7 }, "block 7"),
        (MiningHold::TooFewPeers { peers: 1 }, "1 peer(s)"),
        (MiningHold::TooFewProducers { others: 1 }, "1 other producer(s)"),
        (MiningHold::NotAProducer, "no validator bond or membership grant"),
        (MiningHold::ProducerUnread, "could not be read"),
    ] {
        let text = hold.to_string();
        assert!(text.starts_with("Block production is off"), "{text}");
        assert!(text.contains(needle), "{text} should contain {needle}");
    }
}

#[test]
fn sample_heights_span_the_window_newest_first() {
    let hs = sample_heights(10_000);
    assert_eq!(hs.len() as u64, PRODUCER_SAMPLES);
    assert_eq!(hs.first(), Some(&10_000));
    assert!(hs.windows(2).all(|w| w[0] > w[1]), "strictly descending: {hs:?}");
    assert!(*hs.last().unwrap_or(&0) > 10_000 - PRODUCER_WINDOW, "{hs:?}");
    // Near genesis: never height 0.
    assert_eq!(sample_heights(5), vec![5]);
}

/// A chain served over JSON-RPC: height → (hash, miner, timestamp), plus a peer count.
struct FakeChain {
    blocks: HashMap<u64, (String, String, u64)>,
    peers: u64,
    /// What `eth_call`s read: who the coinbase is on chain.
    bond: Bond,
}

/// The on-chain standing of the coinbase `ME`, as the eligibility reads see it.
#[derive(Clone, Copy)]
enum Bond {
    /// No `eth_call` answers (the reads fail).
    Unread,
    /// `ME` has no code: a wallet, not a member's bond.
    Wallet,
    /// `ME` is `MEMBER`'s bond, with stake in the registry.
    Bonded,
    /// `ME` is `MEMBER`'s bond, carrying the grant, not yet bonded.
    Granted,
    /// `ME` is `MEMBER`'s bond, with neither.
    Neither,
    /// `ME` names `MEMBER`, whose bond is another address.
    Elsewhere,
}

const MEMBER: &str = "0x9858effd232b4033e47d90003d41ec34ecaeda94";
const REQUIREMENT: u128 = 32_000_000_000_000_000_000_000;

fn word_of(n: u128) -> String {
    format!("0x{n:064x}")
}

fn address_word(a: &str) -> String {
    format!("0x{:0>64}", a.trim_start_matches("0x"))
}

impl Bond {
    /// The answer to one `eth_call`, by selector (the gate reads `member()`, then the member's grant).
    fn answer(self, data: &str) -> std::result::Result<String, RpcError> {
        use crate::grant_status as gs;
        let sel = |s: [u8; 4]| format!("0x{}", hex::encode(s));
        let is = |s: [u8; 4]| data.starts_with(&sel(s));
        let (bonded, attributed, sbt, bond_of) = match self {
            Bond::Unread => return Err(RpcError::Transport("eth_call refused".into())),
            Bond::Wallet => return Ok("0x".into()),
            Bond::Bonded => (REQUIREMENT, 0, 0, ME),
            Bond::Granted => (0, REQUIREMENT, 1, ME),
            Bond::Neither => (0, 0, 0, ME),
            Bond::Elsewhere => (REQUIREMENT, REQUIREMENT, 1, FLEET_B),
        };
        let pk = if bonded > 0 { 7 } else { 0 };
        Ok(if is(gs::member_selector()) {
            address_word(MEMBER)
        } else if is(gs::bond_of_selector()) {
            address_word(bond_of)
        } else if is(gs::attributed_stake_selector()) || is(gs::attributed_principal_selector()) {
            word_of(attributed)
        } else if is(gs::sbt_balance_of_selector()) {
            word_of(sbt)
        } else if is(gs::unlock_block_selector()) {
            word_of(300_000)
        } else if is(gs::pubkey_of_staker_selector()) || is(gs::bond_pubkey_selector()) {
            word_of(pk)
        } else if is(gs::stake_of_selector()) {
            word_of(bonded)
        } else if is(gs::activated_selector()) {
            word_of(u128::from(bonded > 0))
        } else if is(gs::validator_stake_requirement_selector()) {
            word_of(REQUIREMENT)
        } else {
            word_of(0) // isUnlocked, isKycVerified
        })
    }
}

impl FakeChain {
    fn new(head: u64, miner_of: impl Fn(u64) -> String, peers: u64) -> Self {
        let blocks = (1..=head).map(|n| (n, (format!("0x{n:064x}"), miner_of(n), NOW - (head - n) * 2))).collect();
        FakeChain { blocks, peers, bond: Bond::Unread }
    }
    fn with_bond(mut self, bond: Bond) -> Self {
        self.bond = bond;
        self
    }
    fn head(&self) -> u64 {
        self.blocks.keys().copied().max().unwrap_or(0)
    }
}

impl RpcTransport for FakeChain {
    fn call(&self, body: Value) -> std::result::Result<Value, RpcError> {
        let method = body.get("method").and_then(Value::as_str).unwrap_or("");
        let params = body.get("params").cloned().unwrap_or(json!([]));
        let result = match method {
            "eth_blockNumber" => json!(format!("0x{:x}", self.head())),
            "net_peerCount" => json!(format!("0x{:x}", self.peers)),
            "eth_getBlockByNumber" => {
                let n = match params.get(0).and_then(Value::as_str) {
                    Some("latest") => self.head(),
                    Some(h) => u64::from_str_radix(h.trim_start_matches("0x"), 16)
                        .map_err(|e| RpcError::Node(e.to_string()))?,
                    None => return Err(RpcError::Node("no block param".into())),
                };
                match self.blocks.get(&n) {
                    Some((hash, miner, ts)) => json!({
                        "number": format!("0x{n:x}"),
                        "hash": hash,
                        "miner": miner,
                        "timestamp": format!("0x{ts:x}"),
                    }),
                    None => Value::Null,
                }
            }
            "eth_call" => {
                let data = params
                    .get(0)
                    .and_then(|c| c.get("data"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                json!(self.bond.answer(data)?)
            }
            other => return Err(RpcError::Node(format!("unexpected method {other}"))),
        };
        Ok(json!({ "jsonrpc": "2.0", "id": 1, "result": result }))
    }
}

struct Down;
impl RpcTransport for Down {
    fn call(&self, _: Value) -> std::result::Result<Value, RpcError> {
        Err(RpcError::Transport("connection refused".into()))
    }
}

fn rotating(n: u64) -> String {
    [FLEET_A, FLEET_B][(n % 2) as usize].to_string()
}

#[test]
fn gather_reads_a_healthy_multi_producer_network_as_ready() {
    let _book = R1007Book::set();
    let public = FakeChain::new(2_000, rotating, 0).with_bond(Bond::Bonded);
    let local = FakeChain::new(1_995, rotating, 3);
    let ev = gather(&local, &public, Some(ME.into()), None, NOW);
    assert_eq!(ev.local_head, Some(1_995));
    assert_eq!(ev.network_tip.as_ref().map(|t| t.number), Some(2_000));
    assert_eq!(ev.branch_check.as_ref().map(|b| b.0), Some(1_995 - BRANCH_CHECK_DEPTH));
    assert_eq!(ev.recent_miners.len() as u64, PRODUCER_SAMPLES);
    assert_eq!(ev.producer_eligible, Some(true));
    assert_eq!(evaluate(&ev), Ok(()));
}

/// The 2026-10-14 incident shape from the desktop side: one fleet producer.
/// Producers taking turns every block are both seen (sampling must not alias with them).
#[test]
fn sampling_sees_producers_in_short_rotations() {
    for period in 2..=6u64 {
        let miners: Vec<String> = sample_heights(10_000)
            .into_iter()
            .map(|h| format!("p{}", h % period))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        assert_eq!(miners.len() as u64, period, "rotation of {period} fully seen");
    }
}

#[test]
fn gather_holds_next_to_a_single_fleet_producer() {
    let _book = R1007Book::set();
    let public = FakeChain::new(2_000, |_| FLEET_A.to_string(), 0);
    let local = FakeChain::new(2_000, |_| FLEET_A.to_string(), 3);
    let ev = gather(&local, &public, Some(ME.into()), None, NOW);
    assert_eq!(evaluate(&ev), Err(MiningHold::TooFewProducers { others: 1 }));
}

#[test]
fn gather_detects_a_local_node_on_another_branch() {
    let _book = R1007Book::set();
    let public = FakeChain::new(2_000, rotating, 0);
    let mut local = FakeChain::new(2_000, rotating, 3);
    for (n, b) in local.blocks.iter_mut() {
        if *n > 1_900 {
            b.0 = format!("0xfork{n}");
        }
    }
    let ev = gather(&local, &public, Some(ME.into()), None, NOW);
    assert_eq!(evaluate(&ev), Err(MiningHold::OnAnotherBranch { height: 2_000 - BRANCH_CHECK_DEPTH }));
}

#[test]
fn gather_holds_when_either_rpc_is_down() {
    let _book = R1007Book::set();
    let public = FakeChain::new(2_000, rotating, 0);
    let local = FakeChain::new(2_000, rotating, 3);
    assert_eq!(evaluate(&gather(&Down, &public, Some(ME.into()), None, NOW)), Err(MiningHold::NodeRpcDown));
    assert_eq!(evaluate(&gather(&local, &Down, Some(ME.into()), None, NOW)), Err(MiningHold::NetworkUnreachable));
}

#[test]
fn gather_without_a_coinbase_reads_nothing() {
    let _book = R1007Book::set();
    let ev = gather(&Down, &Down, None, None, NOW);
    assert_eq!(evaluate(&ev), Err(MiningHold::NoCoinbase));
}

/// L0-WP28a + L0-WP36: a network with neither producer path (no r1007 ValidatorRegistry in the
/// book and no TOK1B membership token in the profile) holds production before any network read;
/// an r1007 book or a TOK1B network does not.
#[test]
fn a_network_without_the_v1_registry_holds_production() {
    assert_eq!(network_hold("", None), Some(MiningHold::NoProducerPathOnNetwork));
    assert_eq!(network_hold("0xf511327ef586908bc34990621e3624d5de4131cd", None), None);
    assert_eq!(network_hold("", Some("0xb35848ea81b1070849641d382b6052b486c7ad3c")), None);
    let text = MiningHold::NoProducerPathOnNetwork.to_string();
    assert!(text.starts_with("Block production is off"), "{text}");
    assert!(!text.contains('\u{2014}'), "no em-dash in member copy");
}

/// The shipped book has no v1 registry. Without a TOK1B membership token in the profile (the
/// L0-WP28a case) `gather` still reads nothing (both transports here refuse every call) and the
/// verdict is the network hold, even on a healthy-looking node and before a missing coinbase.
/// With the token (the shipped profile) the enrollment gate runs instead, pinned below.
#[test]
fn on_the_shipped_book_gather_reads_nothing_and_holds() {
    let book_registry = crate::addresses::validator_registry();
    assert_eq!(book_registry, "");
    assert_eq!(network_hold(book_registry, None), Some(MiningHold::NoProducerPathOnNetwork));
    let public = FakeChain::new(2_000, rotating, 0);
    let local = FakeChain::new(1_995, rotating, 3);
    let ev = gather_on(book_registry, None, &local, &public, Some(ME.into()), None, NOW);
    assert!(ev.no_producer_path);
    assert_eq!(ev.local_head, None, "nothing is read");
    assert_eq!(ev.network_tip, None, "nothing is read");
    assert_eq!(evaluate(&ev), Err(MiningHold::NoProducerPathOnNetwork));
    // The hold comes before every other verdict, including a missing coinbase.
    let ev = gather_on(book_registry, None, &Down, &Down, None, None, NOW);
    assert_eq!(evaluate(&ev), Err(MiningHold::NoProducerPathOnNetwork));
}

/// L0-WP36 replaces #1762's hold on TOK1B: the shipped network (no v1 registry, the profile names
/// MemberSBTv2) is not held as "no producer path"; its gate is the enrollment read.
#[test]
fn on_the_shipped_tok1b_network_the_enrollment_gate_runs_instead_of_the_hold() {
    assert_eq!(crate::addresses::validator_registry(), "");
    assert_eq!(
        network_hold(
            crate::addresses::validator_registry(),
            ne::tok1b_member_sbt().as_deref()
        ),
        None
    );
    let ev = gather(&Down, &Down, None, None, NOW);
    assert!(!ev.no_producer_path);
    assert_eq!(evaluate(&ev), Err(MiningHold::NoCoinbase));
}

/// #1892 hardening: the gate reads who the coinbase is from the public RPC, so the app's arm and
/// the background service's tick (both through this gate) hold a node that is not bonded or granted.
#[test]
fn gather_reads_whether_the_coinbase_may_produce() {
    let _book = R1007Book::set();
    let local = FakeChain::new(1_995, rotating, 3);
    for (bond, verdict) in [
        (Bond::Bonded, Ok(())),
        (Bond::Granted, Ok(())),
        (Bond::Neither, Err(MiningHold::NotAProducer)),
        (Bond::Wallet, Err(MiningHold::NotAProducer)),
        (Bond::Elsewhere, Err(MiningHold::NotAProducer)),
        (Bond::Unread, Err(MiningHold::ProducerUnread)),
    ] {
        let public = FakeChain::new(2_000, rotating, 0).with_bond(bond);
        let ev = gather(&local, &public, Some(ME.into()), None, NOW);
        assert_eq!(evaluate(&ev), verdict);
    }
}

#[test]
fn gather_without_a_coinbase_reads_no_eligibility() {
    let _book = R1007Book::set();
    let public = FakeChain::new(2_000, rotating, 0).with_bond(Bond::Bonded);
    let ev = gather(&public, &public, None, None, NOW);
    assert_eq!(ev.producer_eligible, None);
}

/// Mutants on #1914 (pre-existing boundaries): a tip exactly MAX_TIP_AGE_SECS old and exactly
/// MIN_PEERS peers still pass; gather keeps the clock it was given.
#[test]
fn the_age_and_peer_limits_are_inclusive_and_gather_keeps_the_clock() {
    let _book = R1007Book::set();
    let at_age = MiningEvidence { network_tip: Some(tip(1_002, FLEET_A, MAX_TIP_AGE_SECS)), ..healthy() };
    assert_eq!(evaluate(&at_age), Ok(()));
    let at_peers = MiningEvidence { local_peers: Some(MIN_PEERS), ..healthy() };
    assert_eq!(evaluate(&at_peers), Ok(()));
    let public = FakeChain::new(2_000, rotating, 0).with_bond(Bond::Bonded);
    let local = FakeChain::new(1_995, rotating, 3);
    assert_eq!(gather(&local, &public, Some(ME.into()), None, NOW).now_secs, NOW);
}

// ------------------------------------------------------------------------------ L0-WP36: TOK1B

use crate::lanes::l0::node_enroll::{self as ne, EnrollState};

/// A TOK1B public chain: blocks from [`FakeChain`], `MemberSBTv2` / `ValidatorRegistryV2` reads by
/// selector. `token` 0 = the coinbase holds none.
struct Tok1bChain {
    blocks: FakeChain,
    token: u64,
    live: bool,
    /// The token's live key set is this ed key on this node id.
    key_set: Option<([u8; 32], [u8; 32])>,
    node_registered: bool,
    verifier: bool,
}

fn w(v: u64) -> String {
    format!("{v:064x}")
}

impl RpcTransport for Tok1bChain {
    fn call(&self, body: Value) -> std::result::Result<Value, RpcError> {
        let method = body.get("method").and_then(Value::as_str).unwrap_or("");
        let result = match method {
            "eth_getCode" => json!(if self.verifier { "0x6000" } else { "0x" }),
            "eth_call" => {
                let data = body["params"][0]["data"].as_str().unwrap_or("").to_string();
                let sel = &data[2..10];
                let out = match sel {
                    "3b4c9891" => format!("0x{}{}{}", w(self.token), w(1), w(0)),
                    "27507458" => format!("0x{}", w(u64::from(self.live))),
                    "d86e697d" => {
                        if self.node_registered {
                            format!("0x{}{}{}{}", w(self.token), w(0), w(0), w(1))
                        } else {
                            format!("0x{}", w(0).repeat(4))
                        }
                    }
                    "227f4e1b" => match self.key_set {
                        Some((ed, node)) => format!(
                            "0x{}{}{}{}{}{}{}",
                            hex::encode(node),
                            hex::encode(ed),
                            w(1),
                            w(2),
                            w(1),
                            w(1),
                            w(3)
                        ),
                        None => format!("0x{}", w(0).repeat(7)),
                    },
                    "2ac55094" => format!("0x{}", w(0)),
                    // MemberSBTv2.slasher(): the registry.
                    "b1344271" => format!("0x{}{}", "00".repeat(12), "00076bab33b52ea8423d14074c5e26e9cf3c80b4"),
                    other => return Err(RpcError::Node(format!("unexpected selector {other}"))),
                };
                json!(out)
            }
            _ => return self.blocks.call(body),
        };
        Ok(json!({ "jsonrpc": "2.0", "id": 1, "result": result }))
    }
}

fn node_key() -> [u8; 32] {
    ne::node_keys_from_seed(&[9u8; 32]).expect("keys").ed_key
}

fn tok1b(token: u64, live: bool, key_set: Option<([u8; 32], [u8; 32])>, registered: bool) -> Tok1bChain {
    Tok1bChain {
        blocks: FakeChain::new(2_000, rotating, 0),
        token,
        live,
        key_set,
        node_registered: registered,
        verifier: true,
    }
}

/// L0-WP36: on the shipped TOK1B book the gate arms only a node whose key is the coinbase
/// token's live validator key; every other standing holds with the node card's sentence.
#[test]
fn tok1b_gate_arms_only_the_enrolled_node_and_names_every_other_standing() {
    assert!(ne::tok1b_member_sbt().is_some(), "the shipped network is TOK1B");
    let local = FakeChain::new(1_995, rotating, 3);
    let k = node_key();
    let key_hex = Some(format!("0x{}", hex::encode(k)));
    let mine = (k, ne::node_id_of(&k));
    let other = ([7u8; 32], ne::node_id_of(&[7u8; 32]));
    for (chain, key, verdict) in [
        (tok1b(5, true, Some(mine), true), key_hex.clone(), Ok(())),
        (tok1b(0, false, None, false), key_hex.clone(), Err(MiningHold::NotEnrolled(EnrollState::NoMemberToken))),
        (tok1b(5, false, Some(mine), true), key_hex.clone(), Err(MiningHold::NotEnrolled(EnrollState::TokenNotLive))),
        (tok1b(5, true, None, false), None, Err(MiningHold::NotEnrolled(EnrollState::NodeKeyMissing))),
        (tok1b(5, true, None, false), key_hex.clone(), Err(MiningHold::NotEnrolled(EnrollState::RegisterNode))),
        (tok1b(5, true, None, true), key_hex.clone(), Err(MiningHold::NotEnrolled(EnrollState::BindKeys))),
        (tok1b(5, true, Some(other), true), key_hex.clone(), Err(MiningHold::NotEnrolled(EnrollState::KeysOnAnotherNode))),
    ] {
        let ev = gather(&local, &chain, Some(ME.into()), key, NOW);
        assert_eq!(evaluate(&ev), verdict);
    }
}

#[test]
fn tok1b_gate_holds_until_the_network_accepts_key_bindings() {
    let local = FakeChain::new(1_995, rotating, 3);
    let mut chain = tok1b(5, true, None, false);
    chain.verifier = false;
    let ev = gather(&local, &chain, Some(ME.into()), Some(format!("0x{}", hex::encode(node_key()))), NOW);
    assert_eq!(evaluate(&ev), Err(MiningHold::NotEnrolled(EnrollState::NetworkNotOpen)));
    assert_eq!(
        MiningHold::NotEnrolled(EnrollState::NoMemberToken).to_string(),
        "Not producing: verify your ID to start producing and earning."
    );
}

#[test]
fn tok1b_gate_with_an_unreadable_registry_holds_as_unread() {
    let local = FakeChain::new(1_995, rotating, 3);
    // FakeChain answers no MemberSBTv2 selector: the read fails, nothing is guessed.
    let public = FakeChain::new(2_000, rotating, 0);
    let ev = gather(&local, &public, Some(ME.into()), None, NOW);
    assert_eq!(ev.tok1b_enrollment, None);
    assert_eq!(evaluate(&ev), Err(MiningHold::ProducerUnread));
}

// ---------------------------------------------------------------------------
// 0.6.7: the arm guard (armed-boot hold, re-arm backoff). Pure, on a set clock.
// ---------------------------------------------------------------------------

const MIN_MS: u64 = 60_000;

#[test]
fn arm_guard_holds_a_new_incarnation_through_rpc_down_and_behind_only() {
    let mut g = ArmGuard::default();
    g.on_armed();
    let run = Some((2, 1));
    let behind = Err(MiningHold::Behind { local: 1, tip: 200 });
    assert_eq!(g.armed_verdict(&Err(MiningHold::NodeRpcDown), run, 0), ArmedStep::BootHold);
    assert_eq!(g.armed_verdict(&behind, run, MIN_MS), ArmedStep::BootHold);
    // Holds that say nothing about booting disarm at once.
    for hold in [
        MiningHold::NetworkStalled { age_secs: 90 },
        MiningHold::NetworkUnreachable,
        MiningHold::OnAnotherBranch { height: 5 },
        MiningHold::NotAProducer,
    ] {
        let mut g = ArmGuard::default();
        g.on_armed();
        assert_eq!(g.armed_verdict(&Err(hold.clone()), run, 0), ArmedStep::Disarm, "{hold:?}");
    }
}

#[test]
fn arm_guard_disarms_once_the_incarnation_was_seen_caught_up() {
    let mut g = ArmGuard::default();
    g.on_armed();
    let run = Some((2, 1));
    assert_eq!(g.armed_verdict(&Ok(()), run, 0), ArmedStep::Keep);
    assert_eq!(g.armed_verdict(&Err(MiningHold::NodeRpcDown), run, MIN_MS), ArmedStep::Disarm);
    // A supervised restart (a new incarnation) boots again and is held again.
    let mut g = ArmGuard::default();
    g.on_armed();
    assert_eq!(g.armed_verdict(&Ok(()), run, 0), ArmedStep::Keep);
    assert_eq!(
        g.armed_verdict(&Err(MiningHold::NodeRpcDown), Some((2, 2)), MIN_MS),
        ArmedStep::BootHold
    );
    // No run to read after one was seen caught up: as before (disarm).
    assert_eq!(g.armed_verdict(&Err(MiningHold::NodeRpcDown), None, MIN_MS), ArmedStep::Disarm);
    // A hold the gate reaches only past its caught-up check counts as caught up, and disarms.
    let mut g = ArmGuard::default();
    g.on_armed();
    assert_eq!(
        g.armed_verdict(&Err(MiningHold::TooFewPeers { peers: 1 }), run, 0),
        ArmedStep::Disarm
    );
}

#[test]
fn arm_guard_boot_hold_is_bounded_across_restarts() {
    let mut g = ArmGuard::default();
    g.on_armed();
    let limit = ARMED_BOOT_HOLD_MAX.as_millis() as u64;
    let down = Err(MiningHold::NodeRpcDown);
    assert_eq!(g.armed_verdict(&down, Some((2, 1)), 0), ArmedStep::BootHold);
    assert_eq!(g.armed_verdict(&down, Some((2, 1)), limit - 1), ArmedStep::BootHold);
    assert_eq!(g.armed_verdict(&down, Some((2, 1)), limit), ArmedStep::Disarm);
    // A crash-looping armed node (a new incarnation each time) is not held past the limit.
    let mut g = ArmGuard::default();
    g.on_armed();
    assert_eq!(g.armed_verdict(&down, Some((2, 1)), 0), ArmedStep::BootHold);
    assert_eq!(g.armed_verdict(&down, Some((2, 2)), limit / 2), ArmedStep::BootHold);
    assert_eq!(g.armed_verdict(&down, Some((2, 3)), limit), ArmedStep::Disarm);
    // Seen caught up, then restarted: the new incarnation gets a fresh hold.
    let mut g = ArmGuard::default();
    g.on_armed();
    assert_eq!(g.armed_verdict(&down, Some((2, 1)), 0), ArmedStep::BootHold);
    assert_eq!(g.armed_verdict(&Ok(()), Some((2, 1)), limit - 1), ArmedStep::Keep);
    assert_eq!(g.armed_verdict(&down, Some((2, 2)), limit), ArmedStep::BootHold);
    assert_eq!(g.armed_verdict(&down, Some((2, 2)), 2 * limit - 1), ArmedStep::BootHold);
    assert_eq!(g.armed_verdict(&down, Some((2, 2)), 2 * limit), ArmedStep::Disarm);
}

#[test]
fn arm_guard_rearm_wait_doubles_to_its_cap_and_resets_after_sustained_operation() {
    let mut g = ArmGuard::default();
    let run = Some((1, 1));
    assert_eq!(g.rearm_wait(run, 0), None, "a fresh guard never refuses");
    assert!(g.follower_verdict(true, run, 0));
    let mut gaps = Vec::new();
    let mut now = 0;
    for _ in 0..7 {
        g.on_armed();
        g.on_gate_disarm(now);
        assert!(!g.follower_verdict(true, run, now));
        let Some(RearmWait::Countdown { secs }) = g.rearm_wait(run, now) else {
            panic!("expected retry countdown");
        };
        gaps.push(secs / 60);
        now += secs * 1000;
        assert_eq!(g.rearm_wait(run, now), None);
        assert!(g.follower_verdict(true, run, now));
    }
    assert_eq!(gaps, vec![10, 20, 40, 80, 160, 240, 240]);
    // Armed and caught up for REARM_RESET_AFTER: the next disarm waits 10 minutes again.
    g.on_armed();
    assert_eq!(g.armed_verdict(&Ok(()), Some((9, 1)), now), ArmedStep::Keep);
    now += REARM_RESET_AFTER.as_millis() as u64;
    assert_eq!(g.armed_verdict(&Ok(()), Some((9, 1)), now), ArmedStep::Keep);
    g.on_gate_disarm(now);
    assert_eq!(g.rearm_wait(run, now), Some(RearmWait::AwaitingFollower { secs: 600 }));
    // Shorter than that does not reset the streak.
    g.on_armed();
    now += 600_000;
    assert_eq!(g.armed_verdict(&Ok(()), Some((10, 1)), now), ArmedStep::Keep);
    g.on_gate_disarm(now + 29 * MIN_MS);
    assert_eq!(
        g.rearm_wait(run, now + 29 * MIN_MS),
        Some(RearmWait::AwaitingFollower { secs: 1200 })
    );
}

#[test]
fn recovery_uses_one_live_follower_and_a_passing_retry() {
    let mut guard = ArmGuard::default();
    let first = Some((4, 1));
    let replacement = Some((4, 2));
    let gap = REARM_FIRST_GAP.as_millis() as u64;
    let ready = 17 * MIN_MS;
    assert!(!guard.follower_verdict(true, None, 0), "no child to arm");
    guard.on_gate_disarm(0);
    assert!(!guard.follower_verdict(false, first, ready - 1));
    assert!(!guard.follower_verdict(true, None, ready));
    assert!(!guard.follower_verdict(true, first, ready));
    assert_eq!(guard.rearm_wait(first, ready - 1), Some(RearmWait::Countdown { secs: 600 }));
    assert_eq!(guard.rearm_wait(first, ready + gap - 1), Some(RearmWait::Countdown { secs: 1 }));
    assert_eq!(
        guard.rearm_wait(replacement, ready + gap),
        Some(RearmWait::AwaitingFollower { secs: 600 })
    );
    assert!(!guard.follower_verdict(true, replacement, ready + gap));
    assert!(!guard.follower_verdict(false, replacement, ready + 2 * gap));
    assert!(!guard.follower_verdict(true, replacement, ready + 2 * gap));
    assert!(guard.follower_verdict(true, replacement, ready + 3 * gap));
}

#[test]
fn the_rearm_hold_names_the_minutes_left() {
    let s = MiningHold::RearmBackoff { secs: 61 }.to_string();
    assert!(s.starts_with("Block production is off for about 2 more minute(s)"), "{s}");
    assert!(MiningHold::RearmBackoff { secs: 1 }.to_string().contains("about 1 more"));
}
