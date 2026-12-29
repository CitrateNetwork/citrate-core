//! SDK-TOK1B R3. Recover a journaled sponsored call after a lost bundler reply.
//!
//! Data source: the active profile's verified chain RPC. Search exact EntryPoint logs near
//! the submission, check the matching log in the transaction receipt, then check that
//! transaction at its index in the canonical accepting block. No signer or submission path.
//! A partial read, absent event, reorg or ambiguity never establishes an outcome.

use super::{hex0x, AaStack, EarlierOutcome, RpcClient, RpcTransport, Unresolved};
use crate::lanes::l0::aa_userop::{parse_address, parse_bytes, parse_quantity, parse_word};
use serde_json::{json, Value};
use sha3::{Digest, Keccak256};
use std::time::{Duration, Instant};

const READ_BUDGET: Duration = Duration::from_secs(12);
const PAGE: u64 = 96;
const MAX_PAGES: usize = 8;
const EVENT: &[u8] = b"UserOperationEvent(bytes32,address,address,uint256,bool,uint256,uint256)";

fn number(value: &Value) -> Option<u64> {
    u64::try_from(parse_quantity(value, "quantity").ok()?).ok()
}

fn nonzero_hash(value: &Value) -> Option<[u8; 32]> {
    parse_word(value, "hash").ok().filter(|h| *h != [0; 32])
}

fn topic(address: &[u8; 20]) -> String {
    let mut padded = [0u8; 32];
    padded[12..].copy_from_slice(address);
    hex0x(&padded)
}

struct Reader<'a, T: RpcTransport> {
    rpc: &'a RpcClient<T>,
    started: Instant,
}

impl<T: RpcTransport> Reader<'_, T> {
    // These methods need the full log location, omitted by the kit's lightweight log type.
    fn read(&self, method: &str, params: Value) -> Option<Value> {
        if self.started.elapsed() >= READ_BUDGET {
            return None;
        }
        let request = self.rpc.build_request(method, params);
        let id = request["id"].clone();
        let response = self.rpc.transport().call(request).ok()?;
        if response["jsonrpc"] != "2.0" || response["id"] != id || response.get("error").is_some() {
            return None;
        }
        response.get("result").cloned()
    }

    fn block(&self, height: u64) -> Option<Value> {
        let block = self.read(
            "eth_getBlockByNumber",
            json!([format!("0x{height:x}"), false]),
        )?;
        (number(&block["number"])? == height).then_some(block)
    }

    // The journal predates height recording. Locate a small time neighbourhood, even after
    // a restart many thousands of blocks later. TOK1B's approximate one-second cadence is
    // only a search hint. Correct it from actual timestamps. Never infer inclusion from time.
    fn window(&self, u: &Unresolved) -> Option<(u64, u64)> {
        let latest = self.read("eth_getBlockByNumber", json!(["latest", false]))?;
        let head = number(&latest["number"])?;
        let head_time = number(&latest["timestamp"])?;
        let sent = if u.checked_at_secs != 0
            && !(u.checked_at_secs..=u.valid_until_secs).contains(&u.sent_at_secs)
        {
            u.checked_at_secs
        } else {
            u.sent_at_secs
        };
        if head_time.saturating_sub(sent) <= PAGE / 3 {
            return Some((head.saturating_sub(PAGE / 2), head));
        }
        // Measure the observed cadence against the head. At two seconds per block,
        // correcting by seconds alone would bounce between two wrong heights forever.
        let age = head_time - sent;
        let mut height = head.saturating_sub(age).max(1);
        let (mut lo, mut hi) = (1, head);
        for _ in 0..4 {
            let block = self.block(height)?;
            let time = number(&block["timestamp"])?;
            if time.abs_diff(sent) <= PAGE / 3 {
                break;
            }
            if time < sent {
                lo = height.saturating_add(1);
            } else {
                hi = height.saturating_sub(1);
            }
            if lo > hi {
                break;
            }
            let elapsed = head_time.saturating_sub(time);
            let projected = u128::from(age) * u128::from(head.saturating_sub(height));
            let offset = projected
                .checked_div(u128::from(elapsed))
                .and_then(|n| u64::try_from(n).ok());
            height = offset
                .map(|n| head.saturating_sub(n))
                .filter(|h| (lo..=hi).contains(h))
                .unwrap_or_else(|| lo + (hi - lo) / 2);
        }
        Some((height.saturating_sub(PAGE / 2), head))
    }
}

pub(super) fn recover<T: RpcTransport>(
    rpc: &RpcClient<T>,
    stack: &AaStack,
    u: &Unresolved,
) -> Option<EarlierOutcome> {
    let reader = Reader {
        rpc,
        started: Instant::now(),
    };
    let network = crate::network_profile::active_gate();
    if u.chain_id != stack.chain_id || network.chain_id != Some(stack.chain_id) {
        return None;
    }
    let op = nonzero_hash(&json!(u.user_op_hash))?;
    let sender = parse_address(&json!(u.account), "account").ok()?;
    let nonce = parse_word(&json!(u.nonce), "nonce").ok()?;
    rpc.verify_network(&network).ok()?;
    let topics = json!([
        hex0x(&Keccak256::digest(EVENT)),
        hex0x(&op),
        topic(&sender),
        topic(&stack.paymaster)
    ]);
    let (mut from, head) = reader.window(u)?;
    for _ in 0..MAX_PAGES {
        let to = head.min(from.saturating_add(PAGE - 1));
        let logs = reader.read(
            "eth_getLogs",
            json!([{
                "address":hex0x(&stack.entry_point), "topics":topics,
                "fromBlock":format!("0x{from:x}"), "toBlock":format!("0x{to:x}")
            }]),
        )?;
        let log = match logs.as_array()?.as_slice() {
            [] if to < head => {
                from = to + 1;
                continue;
            }
            [one] => one,
            _ => return None,
        };
        let height = number(&log["blockNumber"])?;
        let index = usize::try_from(number(&log["transactionIndex"])?).ok()?;
        let tx = nonzero_hash(&log["transactionHash"])?;
        let block_hash = nonzero_hash(&log["blockHash"])?;
        let data = parse_bytes(&log["data"], "event", 128).ok()?;
        if height == 0
            || tx == op
            || !(from..=to).contains(&height)
            || log["removed"] != false
            || parse_address(&log["address"], "EntryPoint").ok()? != stack.entry_point
            || log["topics"] != topics
            || data.len() != 128
            || data[..32] != nonce
            || data[32..63] != [0; 31]
            || data[63] > 1
        {
            return None;
        }
        let receipt = reader.read("eth_getTransactionReceipt", json!([hex0x(&tx)]))?;
        if number(&receipt["status"])? != 1
            || parse_address(&receipt["to"], "EntryPoint").ok()? != stack.entry_point
            || nonzero_hash(&receipt["transactionHash"])? != tx
            || nonzero_hash(&receipt["blockHash"])? != block_hash
            || number(&receipt["blockNumber"])? != height
            || usize::try_from(number(&receipt["transactionIndex"])?).ok()? != index
        {
            return None;
        }
        // AccountDeployed and UserOperationRevertReason can have the same indexed
        // operation hash. Only a second UserOperationEvent makes the result ambiguous.
        let mut matching = receipt["logs"].as_array()?.iter().filter(|l| {
            l["address"] == log["address"]
                && l["topics"].get(0) == topics.get(0)
                && l["topics"].get(1) == topics.get(1)
        });
        let nested = matching.next()?;
        if matching.next().is_some()
            || nested["topics"] != topics
            || nested["data"] != log["data"]
            || nested["removed"] != false
            || number(&nested["logIndex"])? != number(&log["logIndex"])?
            || nonzero_hash(&nested["blockHash"])? != block_hash
            || number(&nested["blockNumber"])? != height
            || nonzero_hash(&nested["transactionHash"])? != tx
            || usize::try_from(number(&nested["transactionIndex"])?).ok()? != index
        {
            return None;
        }
        let block = reader.block(height)?;
        if nonzero_hash(&block["hash"])? != block_hash
            || nonzero_hash(block["transactions"].as_array()?.get(index)?)? != tx
        {
            return None;
        }
        return Some(EarlierOutcome::Included {
            success: data[63] == 1,
            transaction_hash: hex0x(&tx),
            block_number: height.to_string(),
        });
    }
    None
}
