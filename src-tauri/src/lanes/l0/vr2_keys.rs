//! TOK1B C1-3 (core half): the consensus key set a member token has bound in ValidatorRegistryV2.
//! A PURE READ: it never signs, never sends and never sees key material.
//!
//! On the TOK1B genesis a member's node casts consensus weight only through the key set its token
//! bound in the registry (`bindKeys`: the validator ed25519 key, the ECVRF-P256 key and the
//! BLS12-381 aggregation key with its proof of possession, one live set per token, X7). This read
//! tells the app whether a token has a live set and whether THIS node's validator key is the one
//! that signs for it, so a card can say "your node signs for your membership" or what is missing.
//!
//! **Data sources (Rule 7).** `ValidatorRegistryV2` (citrate-chain chain#548,
//! `contracts/src/consensus/ValidatorRegistryV2.sol`), by `eth_call` at `latest` on the RPC the
//! caller passes:
//!
//! | Field                     | Source                                                     |
//! |---------------------------|------------------------------------------------------------|
//! | `keySet`                  | `keySetOf(uint256 tokenId)` (struct KeySet)                |
//! | `nodeKeySignsForToken`    | `keySet.edKey` == this node's `proposer.key` public key    |
//! | `nodeKeyHolder`           | `keyHolderOf(bytes32 edKey)` for this node's key           |
//!
//! The registry address is the book's optional `ValidatorRegistryV2` pin, which only the TOK1B
//! block-0 book carries (X22). Without it the read is [`KeyBinding::NotOnThisNetwork`] and makes no
//! call, so r1007 and its v1 `ValidatorRegistry` paths (`validator_activation.rs`,
//! `grant_status.rs`) are unchanged. Unknown is not "not bound" (contract rule 2): a revert, a
//! codeless target or any malformed return is [`KeyBinding::Unknown`].
//!
//! The BLS proof of possession is stored, not checked, by the registry (the Citrate EVM has no
//! BLS12-381 precompile); every node checks it in registry_sync (INV-C4). This read only checks the
//! lengths, so a set it reports as bound may still carry no weight if its PoP fails there.

// The first caller is the activate-validator card (L4+L3, X7) once the TOK1B book pins the
// registry; until then the read is reached from its tests only.
#![cfg_attr(not(test), allow(dead_code))]

use serde_json::{json, Value};

use crate::rpc::RpcTransport;

/// `keySetOf(uint256)`.
pub const KEY_SET_OF: [u8; 4] = [0x22, 0x7f, 0x4e, 0x1b];
/// `keyHolderOf(bytes32)`.
pub const KEY_HOLDER_OF: [u8; 4] = [0xd2, 0xdc, 0x20, 0x9c];
/// A BLS12-381 G1 public key, compressed.
pub const BLS_KEY_LEN: usize = 48;
/// Its proof of possession, a compressed G2 signature.
pub const BLS_POP_LEN: usize = 96;

/// The registry's `KeySet`, hex as read (lowercase `0x`), never re-derived.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeySet {
    pub node_id: String,
    /// The validator ed25519 key.
    pub ed_key: String,
    /// The ECVRF-P256 key, affine coordinates.
    pub vrf_x: String,
    pub vrf_y: String,
    pub bls_key: String,
    pub bls_pop: String,
    /// The registry's global binding order (A2C-01).
    pub bind_seq: u64,
    pub live: bool,
}

/// `keyHolderOf(edKey)`: what a validator key casts for.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum KeyHolder {
    /// KEY_NONE: the key is bound to nothing.
    None,
    /// KEY_TOKEN: the individual weight of `token_id` (decimal).
    Token { token_id: String },
    /// KEY_INSTITUTION: the institution weight of an owner group.
    Institution { owner_group: String },
}

/// The read's answer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum KeyBinding {
    /// The book has no ValidatorRegistryV2 (every network before the TOK1B genesis).
    NotOnThisNetwork { reason: String },
    /// The read failed or returned something that is not a KeySet.
    Unknown { reason: String },
    /// The token has no live key set (never bound, or unbound for a rotation).
    NotBound,
    /// The token has a live key set.
    #[serde(rename_all = "camelCase")]
    Bound {
        key_set: KeySet,
        /// Whether this node's validator key is the set's ed25519 key; `None` without a node key.
        node_key_signs_for_token: Option<bool>,
        /// `keyHolderOf` for this node's key; `None` without a node key or when that read failed.
        node_key_holder: Option<KeyHolder>,
    },
}

/// Why [`KeyBinding::NotOnThisNetwork`] is returned.
pub const NOT_ON_THIS_NETWORK: &str =
    "consensus key binding is not available on this network (no ValidatorRegistryV2 in its address book)";

/// The book's v2 registry pin (`None` on every network before the TOK1B genesis).
#[cfg_attr(not(test), allow(dead_code))]
pub fn book_registry() -> Option<&'static str> {
    crate::addresses::validator_registry_v2()
}

/// keccak256(signature)[..4].
pub fn selector(signature: &str) -> [u8; 4] {
    use sha3::{Digest, Keccak256};
    let h = Keccak256::digest(signature.as_bytes());
    [h[0], h[1], h[2], h[3]]
}

fn word(ret: &[u8], index: usize) -> Option<&[u8]> {
    let start = index.checked_mul(32)?;
    ret.get(start..start.checked_add(32)?)
}

/// A word as a u64; refuses a value above u64 (never truncates).
fn word_u64(w: &[u8]) -> Option<u64> {
    if w[..24].iter().any(|b| *b != 0) {
        return None;
    }
    let mut lo = [0u8; 8];
    lo.copy_from_slice(&w[24..]);
    Some(u64::from_be_bytes(lo))
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

/// One ABI `bytes` tail at byte `at` of `ret`: its length word, its data, zero padding to the word.
/// Returns the data and the byte just past the padded tail.
fn bytes_tail(ret: &[u8], at: usize) -> Result<(&[u8], usize), String> {
    let data_start = at.checked_add(32).ok_or("a bytes offset overflows")?;
    let len_word = ret
        .get(at..data_start)
        .ok_or("a bytes length outside the return")?;
    let len = usize::try_from(word_u64(len_word).ok_or("a bytes length above u64")?)
        .map_err(|_| "a bytes length above usize")?;
    // The data must lie inside the return before any padding arithmetic.
    let data_end = data_start
        .checked_add(len)
        .ok_or("a bytes length overflows")?;
    let data = ret
        .get(data_start..data_end)
        .ok_or("bytes data outside the return")?;
    let padded_end = data_start + len.div_ceil(32) * 32;
    let pad = ret
        .get(data_end..padded_end)
        .ok_or("bytes padding outside the return")?;
    if pad.iter().any(|b| *b != 0) {
        return Err("non-zero padding after a bytes value".into());
    }
    Ok((data, padded_end))
}

/// Decode `keySetOf`'s return strictly: the canonical encoding of one dynamic `KeySet`
/// (head offset 0x20, eight head words, the BLS key then the PoP tail, nothing after). A live set
/// must carry a 48-byte BLS key and a 96-byte PoP.
pub fn decode_key_set(ret: &[u8]) -> Result<KeySet, String> {
    let w = |i: usize| {
        word(ret, i)
            .ok_or_else(|| format!("the return is {} bytes, too short for a KeySet", ret.len()))
    };
    if word_u64(w(0)?) != Some(32) {
        return Err("the KeySet head offset is not 0x20".into());
    }
    let base = 32usize;
    let bls_off = word_u64(w(5)?).ok_or("the BLS key offset is above u64")? as usize;
    let pop_off = word_u64(w(6)?).ok_or("the PoP offset is above u64")? as usize;
    // The canonical layout: the BLS tail right after the 8 head words, the PoP tail right after it.
    if bls_off != 8 * 32 {
        return Err(format!("the BLS key offset is {bls_off:#x}, not 0x100"));
    }
    let (bls, bls_end) = bytes_tail(ret, base + bls_off)?;
    if base.checked_add(pop_off) != Some(bls_end) {
        return Err(format!(
            "the PoP offset is {pop_off:#x}, not right after the BLS key"
        ));
    }
    let (pop, end) = bytes_tail(ret, base + pop_off)?;
    if end != ret.len() {
        return Err(format!(
            "{} bytes after the KeySet",
            ret.len().saturating_sub(end)
        ));
    }
    let bind_seq = word_u64(w(7)?).ok_or("bindSeq is above u64")?;
    let live = match word_u64(w(8)?) {
        Some(0) => false,
        Some(1) => true,
        _ => return Err("live is not a bool".into()),
    };
    if live && (bls.len() != BLS_KEY_LEN || pop.len() != BLS_POP_LEN) {
        return Err(format!(
            "a live key set with a {}-byte BLS key and a {}-byte PoP (want {BLS_KEY_LEN} and {BLS_POP_LEN})",
            bls.len(),
            pop.len()
        ));
    }
    Ok(KeySet {
        node_id: hex0x(w(1)?),
        ed_key: hex0x(w(2)?),
        vrf_x: hex0x(w(3)?),
        vrf_y: hex0x(w(4)?),
        bls_key: hex0x(bls),
        bls_pop: hex0x(pop),
        bind_seq,
        live,
    })
}

/// Decode `keyHolderOf`'s return: exactly three words (uint8 kind, uint256 tokenId, bytes32 group).
pub fn decode_key_holder(ret: &[u8]) -> Result<KeyHolder, String> {
    if ret.len() != 96 {
        return Err(format!(
            "the KeyHolder return is {} bytes, not 96",
            ret.len()
        ));
    }
    let kind = word_u64(&ret[..32]).ok_or("kind is not a uint8")?;
    let token = &ret[32..64];
    match kind {
        0 => Ok(KeyHolder::None),
        1 => {
            if token[..16].iter().any(|b| *b != 0) {
                return Err("tokenId is above u128".into());
            }
            let mut lo = [0u8; 16];
            lo.copy_from_slice(&token[16..]);
            Ok(KeyHolder::Token {
                token_id: u128::from_be_bytes(lo).to_string(),
            })
        }
        2 => Ok(KeyHolder::Institution {
            owner_group: hex0x(&ret[64..96]),
        }),
        k => Err(format!("unknown key holder kind {k}")),
    }
}

/// One `eth_call` at `latest`: the raw return, or why not (an `error` object or transport error).
fn eth_call<T: RpcTransport>(t: &T, to: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    let resp = t
        .call(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "eth_call",
            "params": [{ "to": to, "data": hex0x(data) }, "latest"],
        }))
        .map_err(|e| format!("eth_call failed: {e:?}"))?;
    if let Some(err) = resp.get("error") {
        return Err(format!(
            "eth_call error: {}",
            err.get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
        ));
    }
    let raw = resp
        .get("result")
        .and_then(Value::as_str)
        .ok_or("eth_call returned no result")?;
    hex::decode(raw.trim_start_matches("0x")).map_err(|_| "eth_call returned non-hex".to_string())
}

fn is_address(a: &str) -> bool {
    a.strip_prefix("0x")
        .is_some_and(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// **The read.** `registry` is the book's v2 pin ([`book_registry`]; `None` before the TOK1B
/// genesis), `token_id` the member token (32-byte big-endian), `node_ed_key` this node's validator
/// key when it has one.
pub fn read_key_binding<T: RpcTransport>(
    t: &T,
    registry: Option<&str>,
    token_id: [u8; 32],
    node_ed_key: Option<[u8; 32]>,
) -> KeyBinding {
    let Some(registry) = registry else {
        return KeyBinding::NotOnThisNetwork {
            reason: NOT_ON_THIS_NETWORK.into(),
        };
    };
    if !is_address(registry) {
        return KeyBinding::Unknown {
            reason: format!("the ValidatorRegistryV2 pin {registry:?} is not an address"),
        };
    }
    let to = registry.to_ascii_lowercase();
    let mut data = KEY_SET_OF.to_vec();
    data.extend_from_slice(&token_id);
    let key_set = match eth_call(t, &to, &data).and_then(|r| decode_key_set(&r)) {
        Ok(ks) => ks,
        Err(reason) => {
            return KeyBinding::Unknown {
                reason: format!("keySetOf: {reason}"),
            }
        }
    };
    if !key_set.live {
        return KeyBinding::NotBound;
    }
    let (node_key_signs_for_token, node_key_holder) = match node_ed_key {
        None => (None, None),
        Some(k) => {
            let mut data = KEY_HOLDER_OF.to_vec();
            data.extend_from_slice(&k);
            let holder = eth_call(t, &to, &data)
                .and_then(|r| decode_key_holder(&r))
                .ok();
            (Some(key_set.ed_key == hex0x(&k)), holder)
        }
    };
    KeyBinding::Bound {
        key_set,
        node_key_signs_for_token,
        node_key_holder,
    }
}

#[cfg(test)]
#[path = "vr2_keys_tests.rs"]
mod tests;
