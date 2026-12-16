//! citrate-core — native SALT transfer intent builder + the `wallet_send` command
//! (@rule8 — a value-bearing write; it signs NOTHING).
//!
//! SALT is the chain's native currency (`chain.ts` nativeCurrency), so a user
//! "Send" is a plain value transfer (no calldata). This module builds the
//! ceremony [`SignatureIntent`] for that transfer and submits it to the
//! [`crate::ceremony::SignatureCeremony`] as a PENDING request — mirroring
//! `agent::user_claim` (which does the same for `claimRewards()`): the command
//! returns only the decoded [`CeremonyView`], and the human then approves it via
//! the ceremony's own `sign_and_broadcast` (B1.4) which fetches nonce+gas from the
//! live 40204 RPC, signs the real EIP-155 tx with the vault key, and broadcasts.
//!
//! HONESTY (Rule 1) / @rule8: this command reads only the wallet's PUBLIC address
//! (never key material — `wallet::address` derives in-process and zeroizes), and
//! returns only the decoded pending view. No signing happens here; a locked vault
//! fails closed. The `raw` payload is the JSON tx-object shape B1.4's
//! `txdecode::decode_transaction` consumes (`{from,to,value,data,gas,chainId}`),
//! identical to the node-agent path so the human sees the real decoded action.

use crate::ceremony::{CeremonyView, IntentKind, SignatureIntent};

// The chain id this build targets (the kit constant pinned to the active network profile).
use crate::rpc::CITRATE_CHAIN_ID;
/// The origin surfaced to the human for a user-initiated Send (displayed verbatim).
const LOCAL_USER_ORIGIN: &str = "local-user";
/// Shown when a plain value transfer (no calldata) names an address that holds code (other than a
/// member's smart wallet): value for a contract goes through that contract's own function.
pub(crate) const CONTRACT_RECIPIENT: &str =
    "This address is a contract, so a plain transfer to it may never be credited to anyone. \
     Use the contract's own deposit function instead.";
/// The runtime code CitrateWalletFactory deploys for every member wallet: Solady LibClone's
/// ERC1967 proxy (codehash `LibClone.ERC1967_CODE_HASH`). Shared with citrate-sdk-python
/// (`identity.wallet.CITRATE_WALLET_PROXY_RUNTIME`).
pub(crate) const CITRATE_WALLET_PROXY_RUNTIME: &str = "0x363d3d373d3d363d7f360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc545af43d6000803e6038573d6000fd5b3d6000f3";
/// ERC1967 implementation slot.
pub(crate) const ERC1967_IMPLEMENTATION_SLOT: &str =
    "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc";
/// `implementation()` on CitrateWalletFactory.
const FACTORY_IMPLEMENTATION_SELECTOR: &str = "0x5c60da1b";

/// Validate a `0x`-prefixed 20-byte hex address; return the lowercased canonical
/// form, or an error (fail closed rather than build a transfer to a malformed to).
fn validate_address(addr: &str) -> Result<String, String> {
    let stripped = addr.strip_prefix("0x").unwrap_or(addr);
    if stripped.len() != 40 || !stripped.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!(
            "wallet: recipient is not a 20-byte 0x address: {addr}"
        ));
    }
    Ok(format!("0x{}", stripped.to_ascii_lowercase()))
}

/// Build the ceremony tx-JSON for a native SALT transfer. Same object shape the
/// node-agent path emits (`{from,to,value,data,gas,chainId}`); `data` is empty
/// (`0x`) because a native transfer carries no calldata, and `gas` is the node's
/// estimate plus the margin (`money_gas`): 21,000 only covers a transfer to a
/// plain account, and a recipient that is a contract costs more. Values are
/// `0x`-hex quantities. Returned as a JSON string — for a `Transaction` intent the
/// ceremony reads `raw` as JSON (not hex bytes).
fn encode_transfer_json(from: &str, to: &str, value_wei: u128, gas: u64) -> String {
    serde_json::json!({
        "from": from,
        "to": to,
        "value": format!("0x{value_wei:x}"),
        "data": "0x",
        "gas": format!("0x{gas:x}"),
        "chainId": format!("0x{CITRATE_CHAIN_ID:x}"),
    })
    .to_string()
}

/// `wallet_send` command — submit a native SALT transfer as a PENDING ceremony
/// and return the decoded view for human approval. Signs NOTHING (the human
/// approves via `sign_and_broadcast`). Requires the vault UNLOCKED to read the
/// sender's public address; a locked/absent vault fails closed. `amount_wei` is a
/// decimal wei string; a zero/garbage amount or malformed recipient is rejected
/// before any ceremony state is created.
#[tauri::command]
pub async fn wallet_send(
    app_h: tauri::AppHandle,
    to: String,
    amount_wei: String,
) -> std::result::Result<CeremonyView, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st2 = tauri::Manager::try_state::<crate::ceremony::CeremonyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st3 = tauri::Manager::try_state::<crate::custody::CustodyState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        wallet_send_sync(to, amount_wei, st2, st3)
    })
    .await
}

/// Blocking body of [`wallet_send`]; reached only through [`crate::blocking::off_main`].
pub fn wallet_send_sync(
    to: String,
    amount_wei: String,
    ceremony: tauri::State<'_, crate::ceremony::CeremonyState>,
    custody: tauri::State<'_, crate::custody::CustodyState>,
) -> std::result::Result<CeremonyView, String> {
    let to = validate_address(&to)?;
    let value_wei: u128 = amount_wei
        .parse()
        .map_err(|_| "wallet: amount is not a u128 wei value".to_string())?;
    if value_wei == 0 {
        return Err("wallet: transfer amount must be greater than zero".to_string());
    }
    // The sender = THIS vault's wallet (public address only; never the key).
    let wallet = crate::wallet::address_auto_unlocked(&custody.0).map_err(|e| e.to_string())?;
    let rpc = crate::rpc::RpcClient::citrate();
    let intent = transfer_intent(&rpc, &wallet.address, &to, value_wei)?;
    // Store PENDING + return the decoded view; the human approves via B1.4.
    Ok(ceremony.0.request(intent))
}

/// A 32-byte storage or return word, left-padded when the node trims it.
fn word32(v: &[u8]) -> Option<[u8; 32]> {
    if v.len() > 32 {
        return None;
    }
    let mut w = [0u8; 32];
    w[32 - v.len()..].copy_from_slice(v);
    Some(w)
}

/// Whether `code` at `to` is a member's smart wallet: the factory's proxy runtime, with the
/// ERC1967 slot holding the book factory's `implementation()`. Reads that fail are errors.
/// A book that names no CitrateWalletFactory (the TOK1B genesis book) has no member wallets, so
/// the answer is "not a wallet" at once, with no storage or factory read.
fn is_citrate_wallet<T: crate::rpc::RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    to: &str,
    code: &[u8],
) -> Result<bool, String> {
    if hex::encode(code) != CITRATE_WALLET_PROXY_RUNTIME[2..] {
        return Ok(false);
    }
    let factory = crate::addresses::citrate_wallet_factory();
    if factory.is_empty() {
        return Ok(false);
    }
    let unreadable = |e: String| format!("wallet: could not check the recipient: {e}");
    let slot = crate::contract_reader::rpc_raw(
        rpc,
        "eth_getStorageAt",
        serde_json::json!([to, ERC1967_IMPLEMENTATION_SLOT, "latest"]),
    )
    .map_err(unreadable)?;
    let slot = slot
        .as_str()
        .and_then(|s| s.strip_prefix("0x"))
        .and_then(|s| hex::decode(s).ok())
        .and_then(|b| word32(&b))
        .ok_or_else(|| unreadable("the implementation slot is not a word".into()))?;
    let implementation = rpc
        .eth_call(serde_json::json!({"to": factory, "data": FACTORY_IMPLEMENTATION_SELECTOR}))
        .map_err(|e| unreadable(e.to_string()))
        .and_then(|b| {
            word32(&b).ok_or_else(|| unreadable("implementation() is not a word".into()))
        })?;
    let is_address = implementation[..12].iter().all(|&b| b == 0)
        && implementation[12..].iter().any(|&b| b != 0);
    Ok(is_address && slot == implementation)
}

/// The body of [`wallet_send`]: the native transfer of `value_wei` from `from` to `to` (both
/// already validated), with the gas the node estimates for it (`money_gas`). A recipient that
/// holds code (`eth_getCode` is not empty) is refused with [`CONTRACT_RECIPIENT`] before the
/// estimate, unless it is a member's smart wallet ([`is_citrate_wallet`]; none on a network whose
/// book names no wallet factory); a recipient whose code or wallet slot cannot be read is refused
/// too (fail closed).
/// Data source: the live 40204 RPC (`eth_getCode`, `eth_getStorageAt`, `eth_call` on the book's
/// CitrateWalletFactory, `eth_estimateGas`).
pub(crate) fn transfer_intent<T: crate::rpc::RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    from: &str,
    to: &str,
    value_wei: u128,
) -> Result<SignatureIntent, String> {
    let code = rpc
        .get_code(to)
        .map_err(|e| format!("wallet: could not check the recipient: {e}"))?;
    if !code.is_empty() && !is_citrate_wallet(rpc, to, &code)? {
        return Err(CONTRACT_RECIPIENT.to_string());
    }
    let gas = crate::money_gas::estimate(rpc, from, to, value_wei, &[])?;
    Ok(SignatureIntent {
        origin: LOCAL_USER_ORIGIN.to_string(),
        kind: IntentKind::Transaction,
        chain_id: CITRATE_CHAIN_ID,
        raw: encode_transfer_json(from, to, value_wei, gas),
    })
}

#[cfg(test)]
mod tests {
    include!("transfer_tests.rs");
}
