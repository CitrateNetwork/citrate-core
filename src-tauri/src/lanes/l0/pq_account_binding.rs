//! bundler#25 / identity#95: the member PQAccount's identity binding (`POST /aa/pq-account`).
//!
//! Citrate's sponsor pays for a member mint only when identity resolves the sender PQAccount to
//! exactly one KYC-verified identity, and identity resolves it ONLY from the account's own signed
//! binding or its own wallet link (co-signers do not count; REVIEWER-C3 on identity#95). So
//! before the first sponsored mint the member registers the account with their signed-in identity:
//!
//! 1. Core reads `GET /aa/pq-account` (the member's bearer, the pinned issuer only).
//! 2. If there is no binding, Core computes identity's binding hash
//!    `keccak(abi.encode(BIND_TAG, keccak(sub), account, chainId, configHash, uint64 expiresAt))`
//!    and the account's ERC-1271 digest of it, and opens ONE `personal_sign` ceremony over that
//!    digest (the wallet co-signature).
//! 3. After the member approves, the ML-DSA-65 key signs the same digest under `CTX_1271`
//!    (`pq_member_account::complete_signature_for`), and Core posts
//!    `{config, userSalt, expiresAt, signature}`. Identity checks it exactly as
//!    `PQAccount.isValidSignature` would, for the counterfactual account.
//!
//! Every encoder here reproduces citrate-identity's own (`src/pq-account/account.ts`,
//! `src/pq-recovery/config-v2.ts`); the vector is `tests/fixtures/aa/pq-account-bind-v1.json`.
//! Identity accepts a guardianless member config only with identity#96 (recovery delay 0, as the
//! contract requires).
//!
//! Data source: the identity API (`/aa/pq-account`) for the signed-in member. Nothing here is
//! secret: the binding and its signature are public proofs.

use citrate_wallet_core::pq_account::{erc1271_digest, AccountConfig};
use serde_json::Value;
use sha3::{Digest as _, Keccak256};

use super::pq_member_account::{create_account_calldata, MemberAccount, USER_SALT};
use crate::oidc::AuthError;

/// identity's binding route.
pub const BIND_PATH: &str = "/aa/pq-account";
/// How long a binding signature stays acceptable to identity from when Core asks for it
/// (identity's `MAX_BIND_TTL_SEC` is 600).
pub const BIND_TTL_SECS: u64 = 300;
/// identity's `BIND_TAG` preimage.
const BIND_TAG_PREIMAGE: &[u8] = b"citrate-identity.pq-account-bind.v1";

fn keccak(b: &[u8]) -> [u8; 32] {
    Keccak256::digest(b).into()
}

fn word_u64(v: u64) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&v.to_be_bytes());
    w
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

/// `abi.encode(cfg)` (identity's `encodeConfigV2`): the config tuple as `createAccount` carries
/// it, behind a single offset word.
pub fn config_abi(cfg: &AccountConfig) -> Vec<u8> {
    let call = create_account_calldata(cfg, &USER_SALT);
    // createAccount calldata = selector | offset(cfg) | userSalt | cfg tuple.
    let mut out = word_u64(32).to_vec();
    out.extend_from_slice(&call[4 + 64..]);
    out
}

/// identity's `bindingHash(sub, account, chainId, configHash, expiresAt)`.
pub fn binding_hash(
    sub: &str,
    account: &[u8; 20],
    chain_id: u64,
    config_hash: &[u8; 32],
    expires_at: u64,
) -> [u8; 32] {
    let mut acct = [0u8; 32];
    acct[12..].copy_from_slice(account);
    let mut b = Vec::with_capacity(6 * 32);
    b.extend_from_slice(&keccak(BIND_TAG_PREIMAGE));
    b.extend_from_slice(&keccak(sub.as_bytes()));
    b.extend_from_slice(&acct);
    b.extend_from_slice(&word_u64(chain_id));
    b.extend_from_slice(config_hash);
    b.extend_from_slice(&word_u64(expires_at));
    keccak(&b)
}

/// `PQAccount.erc1271Digest(hash)` for `account` on `chain_id`: what both keys sign.
pub fn binding_digest(account: &[u8; 20], chain_id: u64, hash: &[u8; 32]) -> [u8; 32] {
    erc1271_digest(account, chain_id, hash)
}

/// The `POST /aa/pq-account` body.
pub fn bind_body(account: &MemberAccount, expires_at: u64, signature: &[u8]) -> String {
    serde_json::json!({
        "config": hex0x(&config_abi(&account.config)),
        "userSalt": hex0x(&USER_SALT),
        "expiresAt": expires_at,
        "signature": hex0x(signature),
    })
    .to_string()
}

/// Whether identity holds this account's binding for the signed-in member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindState {
    Bound,
    Unbound,
}

fn parse_addr(v: &Value) -> Option<[u8; 20]> {
    let s = v.as_str()?;
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    if h.len() != 40 {
        return None;
    }
    hex::decode(h).ok()?.try_into().ok()
}

/// Check an identity binding answer (`GET` or `POST /aa/pq-account`, both `BindResult`): it must
/// name exactly this account on this chain.
pub fn check_bind_answer(body: &str, account: &[u8; 20], chain_id: u64) -> Result<(), String> {
    let v: Value = serde_json::from_str(body)
        .map_err(|_| "identity's answer about your post-quantum account is not JSON".to_string())?;
    let bound = parse_addr(&v["account"]).ok_or_else(|| {
        "identity's answer about your post-quantum account names no account".to_string()
    })?;
    if v["chainId"].as_u64() != Some(chain_id) {
        return Err(
            "identity's binding of your post-quantum account is for another network; nothing was proved or sent"
                .into(),
        );
    }
    if bound != *account {
        return Err(format!(
            "your Citrate identity is already bound to another post-quantum account ({}), not this device's ({}); nothing was proved or sent",
            hex0x(&bound),
            hex0x(account)
        ));
    }
    Ok(())
}

/// Read `GET /aa/pq-account`: `Bound` when it names this account, `Unbound` on 404.
pub fn read_binding(
    got: Result<String, AuthError>,
    account: &[u8; 20],
    chain_id: u64,
) -> Result<BindState, String> {
    match got {
        Ok(body) => check_bind_answer(&body, account, chain_id).map(|()| BindState::Bound),
        Err(AuthError::Rejected(404)) => Ok(BindState::Unbound),
        Err(e) => Err(bind_error(e)),
    }
}

/// A plain sentence for a refused or failed binding call.
pub fn bind_error(e: AuthError) -> String {
    let cause = match e {
        AuthError::NotSignedIn | AuthError::Unauthorized => {
            "Sign in to your Citrate identity first: Citrate's sponsor pays for the mint only for a verified member whose post-quantum account is registered with their identity".to_string()
        }
        AuthError::Rejected(409) => {
            "identity has this account or your identity bound to another one".to_string()
        }
        AuthError::Rejected(422) => {
            "identity does not accept this account's settings (it needs an identity service with the no-guardian rule of identity#96)".to_string()
        }
        AuthError::Rejected(401) => {
            "identity says the account's signature did not verify".to_string()
        }
        AuthError::Rejected(400) => {
            "identity refused the request (the approval may have expired); start again".to_string()
        }
        AuthError::Rejected(403) => {
            "identity says this app may not register post-quantum accounts".to_string()
        }
        AuthError::Rejected(429) => {
            "too many registration attempts; wait an hour and try again".to_string()
        }
        AuthError::Rejected(503) => {
            "post-quantum account registration is not available on identity right now".to_string()
        }
        AuthError::Rejected(s) => format!("identity answered {s}"),
        AuthError::Network => "Core could not reach identity".to_string(),
        other => format!("identity: {other}"),
    };
    format!("{cause}; nothing was proved or sent.")
}

#[cfg(test)]
#[path = "pq_account_binding_tests.rs"]
mod tests;
