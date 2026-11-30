//! 256-bit words and the on-chain encodings the membership proof binds to.
//!
//! Every function here mirrors a line of chain `CitrateMembershipVerifier.sol` (PR #525):
//! `_hash`, `sbtScope`, `mintMessage`, `reproofMessage`. The tests check each against the chain's
//! fixture values, so a drift on either side fails here.

use sha3::{Digest, Keccak256};

/// An unsigned 256-bit word, big-endian (the EVM's `uint256`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct U256(pub [u8; 32]);

/// A decimal string that is not a canonical `uint256`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Empty, a non-digit character, or a leading zero (other than "0" itself).
    NotDecimal,
    /// The value does not fit in 256 bits.
    Overflow,
}

impl U256 {
    pub const ZERO: U256 = U256([0u8; 32]);

    /// Parses a canonical decimal string (the snarkjs and Solidity fixture form). Leading zeros,
    /// signs, spaces and values of 2^256 or more are refused.
    pub fn from_dec(s: &str) -> Result<U256, ParseError> {
        let b = s.as_bytes();
        if b.is_empty() || b.len() > 78 || (b.len() > 1 && b[0] == b'0') {
            return Err(ParseError::NotDecimal);
        }
        // Little-endian u64 limbs: x = x * 10 + digit, refusing any carry out of the top limb.
        let mut limbs = [0u64; 4];
        for &c in b {
            if !c.is_ascii_digit() {
                return Err(ParseError::NotDecimal);
            }
            let mut carry = u128::from(c - b'0');
            for limb in limbs.iter_mut() {
                let v = u128::from(*limb) * 10 + carry;
                *limb = v as u64;
                carry = v >> 64;
            }
            if carry != 0 {
                return Err(ParseError::Overflow);
            }
        }
        Ok(U256::from_limbs_le(limbs))
    }

    pub fn from_u64(v: u64) -> U256 {
        U256::from_limbs_le([v, 0, 0, 0])
    }

    /// Little-endian u64 limbs (the arkworks `BigInt` layout).
    pub fn to_limbs_le(&self) -> [u64; 4] {
        let mut out = [0u64; 4];
        for (i, limb) in out.iter_mut().enumerate() {
            let start = 32 - 8 * (i + 1);
            let mut w = [0u8; 8];
            w.copy_from_slice(&self.0[start..start + 8]);
            *limb = u64::from_be_bytes(w);
        }
        out
    }

    pub fn from_limbs_le(limbs: [u64; 4]) -> U256 {
        let mut out = [0u8; 32];
        for (i, limb) in limbs.iter().enumerate() {
            let start = 32 - 8 * (i + 1);
            out[start..start + 8].copy_from_slice(&limb.to_be_bytes());
        }
        U256(out)
    }

    pub fn is_zero(&self) -> bool {
        self.0 == [0u8; 32]
    }

    /// Wrapping addition (used by tests to build non-canonical values such as n + r).
    pub fn wrapping_add(&self, other: &U256) -> U256 {
        let (a, b) = (self.to_limbs_le(), other.to_limbs_le());
        let mut out = [0u64; 4];
        let mut carry = 0u128;
        for i in 0..4 {
            let v = u128::from(a[i]) + u128::from(b[i]) + carry;
            out[i] = v as u64;
            carry = v >> 64;
        }
        U256::from_limbs_le(out)
    }

    /// Decimal rendering (for messages and fixtures).
    pub fn to_dec(&self) -> String {
        let mut limbs = self.to_limbs_le();
        if limbs == [0; 4] {
            return "0".to_string();
        }
        let mut digits = Vec::new();
        while limbs != [0; 4] {
            let mut rem = 0u128;
            for limb in limbs.iter_mut().rev() {
                let v = (rem << 64) | u128::from(*limb);
                *limb = (v / 10) as u64;
                rem = v % 10;
            }
            digits.push(b'0' + rem as u8);
        }
        digits.reverse();
        String::from_utf8(digits).unwrap_or_default()
    }
}

fn keccak(bytes: &[u8]) -> [u8; 32] {
    let mut h = Keccak256::new();
    h.update(bytes);
    h.finalize().into()
}

fn word_u64(v: u64) -> [u8; 32] {
    U256::from_u64(v).0
}

fn word_address(a: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

/// Semaphore's public-input hash: `uint256(keccak256(abi.encodePacked(uint256 x))) >> 8`.
/// The result is below 2^248, so always a canonical BN254 scalar.
pub fn hash_to_field(x: &U256) -> U256 {
    let h = keccak(&x.0);
    let mut out = [0u8; 32];
    out[1..].copy_from_slice(&h[..31]);
    U256(out)
}

/// `sbtScope = uint256(keccak256(abi.encode("citrate-sbt/v1", block.chainid)))`: one scope per
/// chain, so one secret has exactly one nullifier on that chain (INV-I2, INV-I3).
pub fn sbt_scope(chain_id: u64) -> U256 {
    const TAG: &[u8] = b"citrate-sbt/v1";
    let mut enc = Vec::with_capacity(32 * 4);
    enc.extend_from_slice(&word_u64(0x40)); // offset of the string
    enc.extend_from_slice(&word_u64(chain_id));
    enc.extend_from_slice(&word_u64(TAG.len() as u64));
    let mut data = [0u8; 32];
    data[..TAG.len()].copy_from_slice(TAG);
    enc.extend_from_slice(&data);
    U256(keccak(&enc))
}

/// `mintMessage(consumer, to) = keccak256(abi.encode(MINT_TAG, chainid, consumer, to))`, so a mint
/// proof cannot be redirected to another wallet, contract or chain.
pub fn mint_message(chain_id: u64, consumer: &[u8; 20], to: &[u8; 20]) -> U256 {
    let mut enc = Vec::with_capacity(32 * 4);
    enc.extend_from_slice(&keccak(b"citrate-sbt/v1/mint"));
    enc.extend_from_slice(&word_u64(chain_id));
    enc.extend_from_slice(&word_address(consumer));
    enc.extend_from_slice(&word_address(to));
    U256(keccak(&enc))
}

/// `reproofMessage(consumer, tokenId, nonce) = keccak256(abi.encode(REPROOF_TAG, chainid, consumer,
/// tokenId, nonce))`; the nonce is `memberSbtV2.reproofNonce(tokenId)`, read from chain.
pub fn reproof_message(chain_id: u64, consumer: &[u8; 20], token_id: &U256, nonce: &U256) -> U256 {
    let mut enc = Vec::with_capacity(32 * 5);
    enc.extend_from_slice(&keccak(b"citrate-sbt/v1/reproof"));
    enc.extend_from_slice(&word_u64(chain_id));
    enc.extend_from_slice(&word_address(consumer));
    enc.extend_from_slice(&token_id.0);
    enc.extend_from_slice(&nonce.0);
    U256(keccak(&enc))
}

/// Parses a 0x-prefixed 20-byte hex address (checksum case is ignored).
pub fn parse_address(s: &str) -> Option<[u8; 20]> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    let v = hex::decode(h).ok()?;
    v.try_into().ok()
}
