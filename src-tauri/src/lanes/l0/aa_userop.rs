//! TOK1B (ADR_PQ_ACCOUNTS_2026-12-07, owner round 8 item 5): the ERC-4337 v0.7 UserOperation as
//! Core sends it, in both forms.
//!
//! - [`UserOp::to_rpc`]: the unpacked JSON-RPC object (ERC-7769) that the bundler
//!   (`eth_estimateUserOperationGas`, `eth_sendUserOperation`) and the ERC-7677 sponsor
//!   (`pm_getPaymasterStubData`, `pm_getPaymasterData`) read. Quantities are minimal `0x` hex;
//!   `factory`/`factoryData` and the four paymaster fields are left out when unset, and the packed
//!   names (`initCode`, `paymasterAndData`) are never written (the sponsor refuses them).
//! - [`UserOp::packed`]: the on-chain `PackedUserOperation` fields the EntryPoint hashes in
//!   `getUserOpHash` and the paymaster signs over. The hash itself is citrate-wallet-core's
//!   `pq_account::user_op_hash` (one implementation, shared with the chain's goldens).
//!
//! Every field is checked by [`UserOp::check`] before it leaves the app, with the limits the
//! sponsor and the chain apply (citrate-bundler#19: callData up to the chain's 960 KiB
//! large-input cap only for a STARK mint; every other byte field 16 KiB).
//!
//! Nothing here is secret: a UserOp and its signature are public once sent.

// The caller (the in-app STARK membership mint from a member PQAccount) lands in the stacked PR
// on the chain pin bump (CORE-MINT, codex/LOG.md 2026-12-09); until then only the tests call in, and
// the production transport and its limits have no caller.
#![allow(dead_code)]

use serde_json::{Map, Value};

/// The largest callData Core sends: the chain's large-input cap for a STARK membership mint
/// (citrate-chain#627, 960 KiB). The sponsor and the chain admit it only in the mint shape.
pub const MAX_CALL_DATA_BYTES: usize = 960 * 1024;
/// The largest factoryData, paymasterData or signature Core sends (the sponsor's field cap).
pub const MAX_FIELD_BYTES: usize = 16 * 1024;

/// The paymaster half of a UserOp, as the ERC-7677 sponsor returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymasterFields {
    pub address: [u8; 20],
    pub verification_gas_limit: u128,
    pub post_op_gas_limit: u128,
    pub data: Vec<u8>,
}

/// An ERC-4337 v0.7 UserOperation (unpacked). Gas limits and fees are uint128 on chain;
/// `pre_verification_gas` is uint256 on chain and is kept to u128 here (a larger value is refused
/// when read, never truncated).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserOp {
    pub sender: [u8; 20],
    /// uint256, big endian (key in the high 192 bits, sequence in the low 64).
    pub nonce: [u8; 32],
    /// The account factory for the op that deploys the account; `None` once deployed.
    pub factory: Option<[u8; 20]>,
    pub factory_data: Vec<u8>,
    pub call_data: Vec<u8>,
    pub call_gas_limit: u128,
    pub verification_gas_limit: u128,
    pub pre_verification_gas: u128,
    pub max_fee_per_gas: u128,
    pub max_priority_fee_per_gas: u128,
    pub paymaster: Option<PaymasterFields>,
    pub signature: Vec<u8>,
}

/// The `PackedUserOperation` fields (EntryPoint v0.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedFields {
    pub sender: [u8; 20],
    pub nonce: [u8; 32],
    pub init_code: Vec<u8>,
    pub call_data: Vec<u8>,
    /// verificationGasLimit (high 128) || callGasLimit (low 128).
    pub account_gas_limits: [u8; 32],
    pub pre_verification_gas: [u8; 32],
    /// maxPriorityFeePerGas (high 128) || maxFeePerGas (low 128).
    pub gas_fees: [u8; 32],
    pub paymaster_and_data: Vec<u8>,
    pub signature: Vec<u8>,
}

/// Why a UserOp was not sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserOpError {
    FactoryDataWithoutFactory,
    FactoryWithoutData,
    PriorityAboveMaxFee,
    TooLarge(&'static str),
}

impl std::fmt::Display for UserOpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UserOpError::FactoryDataWithoutFactory => {
                f.write_str("the operation carries account set-up data but names no factory")
            }
            UserOpError::FactoryWithoutData => {
                f.write_str("the operation names an account factory but carries no set-up data")
            }
            UserOpError::PriorityAboveMaxFee => {
                f.write_str("the operation's priority fee is above its maximum fee")
            }
            UserOpError::TooLarge(field) => write!(f, "the operation's {field} is too large"),
        }
    }
}

impl std::error::Error for UserOpError {}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

/// A quantity as ERC-7769 writes it: `0x` and the shortest hex (`0x0` for zero).
pub fn quantity(v: u128) -> String {
    format!("0x{v:x}")
}

/// A uint256 word as a minimal hex quantity.
pub fn quantity_word(w: &[u8; 32]) -> String {
    let h = hex::encode(w);
    let t = h.trim_start_matches('0');
    if t.is_empty() {
        "0x0".to_string()
    } else {
        format!("0x{t}")
    }
}

fn u128_pair(high: u128, low: u128) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[..16].copy_from_slice(&high.to_be_bytes());
    w[16..].copy_from_slice(&low.to_be_bytes());
    w
}

fn u128_word(v: u128) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[16..].copy_from_slice(&v.to_be_bytes());
    w
}

impl UserOp {
    /// The limits the EntryPoint and the sponsor enforce, checked before anything is sent.
    pub fn check(&self) -> Result<(), UserOpError> {
        match (&self.factory, self.factory_data.is_empty()) {
            (None, false) => return Err(UserOpError::FactoryDataWithoutFactory),
            (Some(_), true) => return Err(UserOpError::FactoryWithoutData),
            _ => {}
        }
        if self.max_priority_fee_per_gas > self.max_fee_per_gas {
            return Err(UserOpError::PriorityAboveMaxFee);
        }
        if self.call_data.len() > MAX_CALL_DATA_BYTES {
            return Err(UserOpError::TooLarge("callData"));
        }
        if self.factory_data.len() > MAX_FIELD_BYTES {
            return Err(UserOpError::TooLarge("factoryData"));
        }
        if self.signature.len() > MAX_FIELD_BYTES {
            return Err(UserOpError::TooLarge("signature"));
        }
        if self
            .paymaster
            .as_ref()
            .is_some_and(|p| p.data.len() > MAX_FIELD_BYTES)
        {
            return Err(UserOpError::TooLarge("paymasterData"));
        }
        Ok(())
    }

    /// The unpacked JSON-RPC object (ERC-7769, EntryPoint v0.7).
    pub fn to_rpc(&self) -> Value {
        let mut o = Map::new();
        o.insert("sender".into(), hex0x(&self.sender).into());
        o.insert("nonce".into(), quantity_word(&self.nonce).into());
        if let Some(f) = &self.factory {
            o.insert("factory".into(), hex0x(f).into());
            o.insert("factoryData".into(), hex0x(&self.factory_data).into());
        }
        o.insert("callData".into(), hex0x(&self.call_data).into());
        o.insert("callGasLimit".into(), quantity(self.call_gas_limit).into());
        o.insert(
            "verificationGasLimit".into(),
            quantity(self.verification_gas_limit).into(),
        );
        o.insert(
            "preVerificationGas".into(),
            quantity(self.pre_verification_gas).into(),
        );
        o.insert("maxFeePerGas".into(), quantity(self.max_fee_per_gas).into());
        o.insert(
            "maxPriorityFeePerGas".into(),
            quantity(self.max_priority_fee_per_gas).into(),
        );
        if let Some(p) = &self.paymaster {
            o.insert("paymaster".into(), hex0x(&p.address).into());
            o.insert(
                "paymasterVerificationGasLimit".into(),
                quantity(p.verification_gas_limit).into(),
            );
            o.insert(
                "paymasterPostOpGasLimit".into(),
                quantity(p.post_op_gas_limit).into(),
            );
            o.insert("paymasterData".into(), hex0x(&p.data).into());
        }
        o.insert("signature".into(), hex0x(&self.signature).into());
        Value::Object(o)
    }

    /// The `PackedUserOperation` fields.
    pub fn packed(&self) -> PackedFields {
        let init_code = match &self.factory {
            Some(f) => {
                let mut v = Vec::with_capacity(20 + self.factory_data.len());
                v.extend_from_slice(f);
                v.extend_from_slice(&self.factory_data);
                v
            }
            None => Vec::new(),
        };
        let paymaster_and_data = match &self.paymaster {
            Some(p) => {
                let mut v = Vec::with_capacity(52 + p.data.len());
                v.extend_from_slice(&p.address);
                v.extend_from_slice(&p.verification_gas_limit.to_be_bytes());
                v.extend_from_slice(&p.post_op_gas_limit.to_be_bytes());
                v.extend_from_slice(&p.data);
                v
            }
            None => Vec::new(),
        };
        PackedFields {
            sender: self.sender,
            nonce: self.nonce,
            init_code,
            call_data: self.call_data.clone(),
            account_gas_limits: u128_pair(self.verification_gas_limit, self.call_gas_limit),
            pre_verification_gas: u128_word(self.pre_verification_gas),
            gas_fees: u128_pair(self.max_priority_fee_per_gas, self.max_fee_per_gas),
            paymaster_and_data,
            signature: self.signature.clone(),
        }
    }
}

// ------------------------------------------------------------------------------ strict reads

/// A JSON-RPC quantity (`0x` + 1..32 hex digits) that fits u128.
pub fn parse_quantity(v: &Value, name: &str) -> Result<u128, String> {
    let bad = || format!("{name} is not a hex quantity");
    let s = v.as_str().ok_or_else(bad)?;
    let h = s.strip_prefix("0x").ok_or_else(bad)?;
    if h.is_empty() || h.len() > 64 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let t = h.trim_start_matches('0');
    if t.len() > 32 {
        return Err(format!("{name} is out of range"));
    }
    if t.is_empty() {
        return Ok(0);
    }
    u128::from_str_radix(t, 16).map_err(|_| bad())
}

/// `0x` + exactly 40 hex (either case).
pub fn parse_address(v: &Value, name: &str) -> Result<[u8; 20], String> {
    let bad = || format!("{name} is not an address");
    let s = v.as_str().ok_or_else(bad)?;
    let h = s.strip_prefix("0x").ok_or_else(bad)?;
    if h.len() != 40 {
        return Err(bad());
    }
    let b = hex::decode(h).map_err(|_| bad())?;
    <[u8; 20]>::try_from(b.as_slice()).map_err(|_| bad())
}

/// `0x` + even-length hex of at most `max` bytes (the length is checked before decoding).
pub fn parse_bytes(v: &Value, name: &str, max: usize) -> Result<Vec<u8>, String> {
    let bad = || format!("{name} is not 0x-prefixed hex bytes");
    let s = v.as_str().ok_or_else(bad)?;
    let h = s.strip_prefix("0x").ok_or_else(bad)?;
    if h.len() / 2 > max {
        return Err(format!("{name} is too large"));
    }
    if h.len() % 2 != 0 {
        return Err(bad());
    }
    hex::decode(h).map_err(|_| bad())
}

/// `0x` + exactly 64 hex: a 32-byte hash.
pub fn parse_word(v: &Value, name: &str) -> Result<[u8; 32], String> {
    let b = parse_bytes(v, name, 32)?;
    <[u8; 32]>::try_from(b.as_slice()).map_err(|_| format!("{name} is not a 32-byte hash"))
}

#[cfg(test)]
#[path = "aa_userop_tests.rs"]
mod tests;
