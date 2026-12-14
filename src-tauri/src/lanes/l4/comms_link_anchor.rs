//! 0.6.0 L4-WP09 part a (planset v060 L4 section 4, AR-E5.3 on-chain half; F-14): **the group
//! identity link, anchored on AnchorRegistry, at the member's choice.** Off by default: the flag
//! [`FLAG`] (`CITRATE_COMMS_LINK_ANCHOR`) is on only when set to an on word, until the owner signs
//! off (a chain transaction from the member's wallet costs gas).
//!
//! **What is anchored**: [`anchor_value`], a domain-separated keccak256 of the signed link (the
//! exact statement the wallet signed plus its signature). The chain never holds the wallet or the
//! comms address in clear; the committer is the member's wallet (AnchorRegistry records
//! `msg.sender`), so the anchor sits under the wallet's namespace. The call is the deployed
//! `anchor(AnchorKind.PerApproval, value)` ([`anchor_calldata`]): an existing kind, no contract
//! change.
//!
//! **What a peer reads** ([`peer_anchor_state`]): `getAnchorBy(wallet, value)` first (the next
//! registry version keeps one record per committer); the deployed version has no such function, so
//! a revert falls through to `getAnchor(value)` (the first committer). "On chain" only when the
//! record's kind is PerApproval, its root is the value and its committer is the link's wallet;
//! anything else is "not anchored", never "verified on chain". Known limit on the deployed
//! registry: anyone holding the shared payload can anchor its value first, which makes the
//! first-committer read show "not anchored" (a denial, never a false "on chain"); the per-committer
//! read removes it.
//!
//! **Part b** (lead decision 2026-11-30, owner-delegated; still behind [`FLAG`], default off, and
//! turning it on is the owner's after the audit): [`anchor_request`] builds the member's
//! `anchor(PerApproval, value)` transaction from their own stored link ([`anchor_intent`]) and
//! opens it as a PENDING request in the existing Signature Ceremony. It signs and sends nothing:
//! the member approves (or rejects) it on the approval card like every other wallet transaction,
//! and that card shows the gas. The "Anchor on Citrate" choice in the thread and the revocation
//! anchor (after the WP08d unlink lands) follow in part c.
//!
//! Rule 7, data sources: the peer's link as this device stored it after the WP08 checks
//! (`comms_link.rs` peers.json; never a payload the webview passes, review B1); AnchorRegistry on 40204
//! at its 40204 book address (`chain_agent::anchor_registry`), read with `eth_call`. Part b: this
//! member's own link (`comms_link.rs` own.json, re-verified against the custody wallet and this
//! device's comms identity) and the same book address; the Signature Ceremony holds the request.
use serde::Serialize;
use serde_json::{json, Value};
use sha3::{Digest, Keccak256};

use super::comms_link::{link_statement, CommsLinkPayload, LinkStore};
use crate::anchor_proof::{
    anchor_not_found_selector, decode_anchor, get_anchor_by_calldata, get_anchor_calldata,
    revert_data_in_message,
};
use crate::ceremony::{CeremonyView, IntentKind, SignatureCeremony, SignatureIntent};
use crate::comms::canonical_address;
use crate::rpc::{RpcClient, RpcTransport};

/// The switch: OFF unless set to an on word (owner sign-off pending).
pub(crate) const FLAG: &str = "CITRATE_COMMS_LINK_ANCHOR";
/// `AnchorRegistry.AnchorKind.PerApproval`.
pub(crate) const PER_APPROVAL: u8 = 1;
/// Domain of the anchored value.
const DOMAIN: &[u8] = b"citrate.comms-link.anchor.v1\n";
/// Shown on the approval card as who is asking (part b).
pub(crate) const ANCHOR_ORIGIN: &str = "groups:identity-link-anchor";

/// Whether the anchor is turned on: only an explicit on word.
pub(crate) fn anchor_flag_on(v: Option<&str>) -> bool {
    matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "on" | "true" | "yes")
    )
}

/// What the member reads where the anchor cannot be sent: the anchor is one transaction signed by
/// the wallet key alone, and a network with post-quantum accounts admits none.
pub(crate) const ANCHOR_NOT_ON_NETWORK: &str = "Anchoring the group identity link is not available on this network: account actions here go through post-quantum accounts, and an anchor is a single-key transaction. Your signed link still works without it.";

/// The two switches in front of an anchor request, in order: the flag, then the network
/// ([`crate::chain_agent::anchor_available`]). Nothing is read, opened or signed when either is off.
pub(crate) fn anchor_request_allowed(flag_on: bool, network_allows: bool) -> Result<(), String> {
    if !flag_on {
        return Err(format!("anchoring the group identity link is off ({FLAG})"));
    }
    if !network_allows {
        return Err(ANCHOR_NOT_ON_NETWORK.into());
    }
    Ok(())
}

/// The value anchored for a signed link: keccak256(domain || statement || 0x00 || signature hex,
/// lower case). The statement is rebuilt from canonical addresses, so address case does not matter.
pub(crate) fn anchor_value(p: &CommsLinkPayload) -> [u8; 32] {
    let stmt = link_statement(&p.wallet, &p.comms, p.chain_id, &p.nonce);
    let sig = p.signature.trim_start_matches("0x").to_ascii_lowercase();
    let mut h = Keccak256::new();
    h.update(DOMAIN);
    h.update(stmt.as_bytes());
    h.update([0u8]);
    h.update(sig.as_bytes());
    h.finalize().into()
}

/// Calldata for `AnchorRegistry.anchor(AnchorKind.PerApproval, value)`.
pub(crate) fn anchor_calldata(value: &[u8; 32]) -> Vec<u8> {
    let mut out = crate::ceremony::anchor::ANCHOR_SELECTOR.to_vec();
    let mut kind = [0u8; 32];
    kind[31] = PER_APPROVAL;
    out.extend_from_slice(&kind);
    out.extend_from_slice(value);
    out
}

/// The member's anchor transaction for their signed link `own` (part b): `anchor(PerApproval,
/// anchor_value(own))` to `registry`, from the link's wallet, value 0, on `chain_id` (the active
/// network profile's, so it follows the reroll), as the `{from, to, value, data, chainId}` JSON
/// the ceremony decodes and signs. A link signed for another chain is refused. Signs nothing.
pub(crate) fn anchor_intent(
    own: &CommsLinkPayload,
    registry: &str,
    chain_id: u64,
) -> Result<SignatureIntent, String> {
    if own.chain_id != chain_id {
        return Err(format!(
            "the signed link is for chain {}, the active network is chain {chain_id}",
            own.chain_id
        ));
    }
    let wallet = canonical_address(&own.wallet).ok_or("the signed link names no valid wallet")?;
    let to = canonical_address(registry).ok_or("the AnchorRegistry address is not valid")?;
    let tx = json!({
        "from": format!("0x{wallet}"),
        "to": format!("0x{to}"),
        "value": "0x0",
        "data": format!("0x{}", hex::encode(anchor_calldata(&anchor_value(own)))),
        "chainId": format!("0x{chain_id:x}"),
    });
    Ok(SignatureIntent {
        origin: ANCHOR_ORIGIN.to_string(),
        kind: IntentKind::Transaction,
        chain_id,
        raw: tx.to_string(),
    })
}

/// Open the member's anchor transaction as a PENDING ceremony request (part b). Refused while the
/// flag is off, and unless this member's own link is stored, names `wallet` and `comms`, and
/// verifies (`LinkStore::export`). It holds no RPC handle: nothing is signed or sent here.
pub(crate) fn anchor_request(
    flag_on: bool,
    ceremony: &SignatureCeremony,
    store: &LinkStore,
    wallet: &str,
    comms: &str,
    registry: &str,
    chain_id: u64,
) -> Result<CeremonyView, String> {
    if !flag_on {
        return Err(format!("anchoring the group identity link is off ({FLAG})"));
    }
    let own = store
        .export(wallet, comms)?
        .ok_or("there is no signed group identity link for this wallet to anchor")?;
    Ok(ceremony.request(anchor_intent(&own, registry, chain_id)?))
}

/// What a peer shows for a link's anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub(crate) enum LinkAnchor {
    /// "wallet verified on chain": the wallet anchored this link's value at `block`.
    OnChain { block: u64 },
    /// "wallet signed, not anchored yet".
    NotAnchored,
    /// No AnchorRegistry in the 40204 book, or no contract at its address.
    NoRegistry,
    /// The chain could not be read; shown as not anchored, with a reason.
    Unreadable,
}

enum Call {
    Data(Vec<u8>),
    Reverted(Vec<u8>),
}

fn rpc_call<T: RpcTransport>(rpc: &RpcClient<T>, method: &str, params: Value) -> Option<Value> {
    rpc.transport().call(rpc.build_request(method, params)).ok()
}

fn hex_of(v: &Value) -> Option<Vec<u8>> {
    let s = v.as_str()?;
    hex::decode(s.strip_prefix("0x").unwrap_or(s)).ok()
}

fn eth_call<T: RpcTransport>(rpc: &RpcClient<T>, to: &str, data: &[u8]) -> Option<Call> {
    let r = rpc_call(
        rpc,
        "eth_call",
        json!([{"to": to, "data": format!("0x{}", hex::encode(data))}, "latest"]),
    )?;
    if let Some(e) = r.get("error") {
        let msg = e.get("message").and_then(Value::as_str).unwrap_or("");
        let data = e
            .get("data")
            .and_then(hex_of)
            .or_else(|| revert_data_in_message(msg));
        return match data {
            Some(d) => Some(Call::Reverted(d)),
            None if msg.contains("revert") => Some(Call::Reverted(Vec::new())),
            None => None,
        };
    }
    r.get("result").and_then(hex_of).map(Call::Data)
}

/// Whether one registry answer is this wallet's PerApproval anchor of `value`.
fn matches(ret: &[u8], value: &[u8; 32], wallet: &str) -> Option<u64> {
    let a = decode_anchor(ret).ok()?;
    let root = hex::decode(a.root.trim_start_matches("0x")).ok()?;
    let same_root = root.as_slice() == value.as_slice();
    let by_wallet = canonical_address(&a.committer).as_deref() == Some(wallet);
    (a.kind == PER_APPROVAL && same_root && by_wallet).then_some(a.block_number)
}

/// Read AnchorRegistry for a peer's link. Read-only; nothing is signed or sent.
pub(crate) fn peer_anchor_state<T: RpcTransport>(
    rpc: &RpcClient<T>,
    registry: Option<&str>,
    p: &CommsLinkPayload,
) -> LinkAnchor {
    let Some(registry) = registry else {
        return LinkAnchor::NoRegistry;
    };
    let Some(wallet) = canonical_address(&p.wallet) else {
        return LinkAnchor::NotAnchored;
    };
    let Some(code) = rpc_call(rpc, "eth_getCode", json!([registry, "latest"])) else {
        return LinkAnchor::Unreadable;
    };
    match code.get("result").and_then(Value::as_str) {
        Some("0x" | "0x0" | "") => return LinkAnchor::NoRegistry,
        Some(_) => {}
        None => return LinkAnchor::Unreadable,
    }
    let value = anchor_value(p);
    let mut w20 = [0u8; 20];
    if hex::decode_to_slice(&wallet, &mut w20).is_err() {
        return LinkAnchor::NotAnchored;
    }
    match eth_call(rpc, registry, &get_anchor_by_calldata(&w20, &value)) {
        Some(Call::Data(d)) => {
            if let Some(block) = matches(&d, &value, &wallet) {
                return LinkAnchor::OnChain { block };
            }
        }
        Some(Call::Reverted(_)) => {}
        None => return LinkAnchor::Unreadable,
    }
    match eth_call(rpc, registry, &get_anchor_calldata(&value)) {
        Some(Call::Data(d)) => match matches(&d, &value, &wallet) {
            Some(block) => LinkAnchor::OnChain { block },
            None => LinkAnchor::NotAnchored,
        },
        Some(Call::Reverted(d)) if d.starts_with(&anchor_not_found_selector()) || d.is_empty() => {
            LinkAnchor::NotAnchored
        }
        Some(Call::Reverted(_)) => LinkAnchor::NotAnchored,
        None => LinkAnchor::Unreadable,
    }
}

/// The anchor of the link this device holds for the peer `comms` (review B1): only a stored link,
/// which passed the WP08 checks at ingest, is read on chain. No stored link is "not anchored"
/// and reads nothing.
pub(crate) fn stored_link_anchor_state<T: RpcTransport>(
    rpc: &RpcClient<T>,
    registry: Option<&str>,
    store: &LinkStore,
    comms: &str,
) -> LinkAnchor {
    match store.peer_link(comms) {
        Some(p) => peer_anchor_state(rpc, registry, &p),
        None => LinkAnchor::NotAnchored,
    }
}

/// **comms_link_anchor_status**: what the link this device verified for the peer `comms` shows
/// for its anchor. Refused while [`FLAG`] is off (the thread then shows "wallet signed, not
/// anchored yet"). The webview names the peer, never the payload judged (review B1).
/// Data source: `<app data>/comms-link/peers.json` (verified links); AnchorRegistry on 40204
/// (`eth_call`), the 40204 book address.
#[tauri::command]
pub async fn comms_link_anchor_status(
    app: tauri::AppHandle,
    comms: String,
) -> Result<LinkAnchor, String> {
    crate::blocking::off_main(move || {
        if !anchor_flag_on(std::env::var(FLAG).ok().as_deref()) {
            return Err(format!("anchoring the group identity link is off ({FLAG})"));
        }
        let Some(store) = super::comms_link::link_store_for(&app) else {
            return Ok(LinkAnchor::NotAnchored);
        };
        let rpc = crate::rpc::RpcClient::citrate();
        Ok(stored_link_anchor_state(
            &rpc,
            crate::chain_agent::anchor_registry().as_deref(),
            &store,
            &comms,
        ))
    })
    .await
}

/// **comms_link_anchor_request**: open "Anchor on Citrate" for this member's signed link as a
/// pending transaction in the Signature Ceremony (part b). Returns the [`CeremonyView`] the
/// approval card renders; the member approves or rejects it there. Refused while [`FLAG`] is off,
/// and on a network where the anchor transaction cannot be sent ([`ANCHOR_NOT_ON_NETWORK`]).
/// Data source: `<app data>/comms-link/own.json`, the custody wallet address, this device's comms
/// identity, and AnchorRegistry's 40204 book address.
#[tauri::command]
pub async fn comms_link_anchor_request(app: tauri::AppHandle) -> Result<CeremonyView, String> {
    crate::blocking::off_main(move || {
        use tauri::Manager;
        let flag_on = anchor_flag_on(std::env::var(FLAG).ok().as_deref());
        anchor_request_allowed(flag_on, crate::chain_agent::anchor_available())?;
        let store = super::comms_link::link_store_for(&app)
            .ok_or("the group identity link is off on this device")?;
        let registry = crate::chain_agent::anchor_registry()
            .ok_or("there is no AnchorRegistry in the 40204 book")?;
        let chain_id = crate::network_profile::active()
            .ok()
            .and_then(|p| p.chain_id)
            .ok_or("the active network profile names no chain id")?;
        let wallet = super::comms_link::wallet_address(&app)?;
        let comms = crate::comms::device_identity(&app)?.address;
        let ceremony = app
            .try_state::<crate::ceremony::CeremonyState>()
            .ok_or("internal: managed state unavailable")?;
        anchor_request(
            flag_on,
            &ceremony.0,
            &store,
            &wallet,
            &comms,
            &registry,
            chain_id,
        )
    })
    .await
}

#[cfg(test)]
#[path = "comms_link_anchor_tests.rs"]
mod tests;
