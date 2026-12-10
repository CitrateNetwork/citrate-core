//! TOK1B (owner round 8 item 5): the in-app STARK membership mint from the member's
//! post-quantum account, as a sponsored ERC-4337 UserOperation.
//!
//! The mint (`MemberSBTv2.mint(to, (root, nullifier, proof), attestor)`) is called by the member's
//! hybrid `PQAccount` (`pq_member_account`): `to` is that account, the STARK proof is made on this
//! device (`membership_stark::prove_for`, which binds the proof's message to `to`), the call goes
//! as `execute(mint, 0, mint(...))` in a UserOp, Citrate's sponsor pays (`Tok1bVerifyingPaymaster`),
//! and the bundler submits it. The first mint also deploys the account (`initCode`).
//!
//! **HIC-1.** [`membership_pq_mint_prepare`] proves, builds and sponsors the op, then opens ONE
//! pending `personal_sign` SignatureCeremony over its hash (the wallet co-signature the account
//! checks). Nothing is signed or sent until the member approves that ceremony from the mint card,
//! which shows what the op does; [`membership_pq_mint_submit`] then checks that the wallet
//! signature recovers to the account's co-signer over that exact hash, and only then opens the
//! member's ML-DSA-65 key, signs, and sends. A pending mint expires after [`PENDING_TTL`].
//!
//! **Data sources (Rule 7).** `starkMembership` and `pqAccounts` in the active network profile;
//! the chain RPC; the sponsor and the bundler named in `pqAccounts`; the member's wallet address
//! (custody vault). A network without either section refuses with its reason.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::aa_client::{AaClient, AaError, AaStack, UreqPost};
use super::aa_userop::UserOp;
use super::membership_stark::{self, ProgressEvent, PROGRESS_EVENT};
use super::pq_member_account::{
    complete_signature, execute_calldata, member_account, prepare_sponsored_op, MemberAccount,
    PqKeyStore, KEY_DIR,
};
use crate::rpc::RpcClient;

/// How long a prepared mint waits for the member. It is bounded by the sponsor's signature, not by
/// the ceremony: the paymaster data is valid for the sponsor's `SPONSOR_VALIDITY_SEC` (default 600 s,
/// citrate-bundler sponsor config) from prepare, so an op held longer would be refused on chain. The
/// ceremony card itself stays approvable for 15 minutes; an approval after this window gets the
/// "expired, start again" answer and nothing is signed with the member key.
pub const PENDING_TTL: Duration = Duration::from_secs(10 * 60);
/// At most this many prepared mints are held (each holds a ~600 KB proof).
const MAX_PENDING: usize = 2;

struct PendingMint {
    op: UserOp,
    hash: [u8; 32],
    account: MemberAccount,
    stack: AaStack,
    created: Instant,
}

static PENDING: Mutex<Option<HashMap<String, PendingMint>>> = Mutex::new(None);

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

// ------------------------------------------------------------------------------ wire types

/// The member's account as the webview sees it (all public).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqAccountView {
    /// `0x` + 40 hex, or `None` when this device has no member key yet (it is made on the
    /// first mint).
    pub address: Option<String>,
    /// The account has no recovery guardians: losing this device's keychain loses it.
    pub guardians: u32,
}

/// A mint ready for the member's approval.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqMintReady {
    /// The pending `personal_sign` ceremony over `userOpHash` (approve it from the mint card).
    pub ceremony: crate::ceremony::CeremonyView,
    /// The member's post-quantum account (the minted SBT's holder).
    pub account: String,
    /// This op also creates the account on chain.
    pub deploying: bool,
    /// The mint contract called.
    pub mint_contract: String,
    /// The paymaster that pays.
    pub paymaster: String,
    /// The most the sponsor can be charged for this op, in wei (the member pays nothing).
    pub max_cost_wei: String,
    /// `0x` + 64 hex: the hash both keys sign (the ceremony shows the same bytes).
    pub user_op_hash: String,
    pub proof_bytes: usize,
    pub prove_ms: u64,
    /// Seconds the member has to approve.
    pub expires_in_secs: u64,
}

/// A sent mint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqMintSent {
    pub user_op_hash: String,
}

/// The mint's state on chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum PqMintStatus {
    /// The bundler has the op; it is not in a block yet.
    Pending,
    /// In a block: `success` is the call's outcome (a reverted mint is still included).
    Included {
        success: bool,
        transaction_hash: String,
        block_number: String,
    },
}

// ------------------------------------------------------------------------------ helpers

fn stack_and_net() -> Result<(AaStack, crate::network_profile::StarkMembership), String> {
    let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
    let net = membership_stark::gate(profile.stark_membership.as_ref())?.clone();
    let stack = AaStack::from_profile(profile.pq_accounts.as_ref(), profile.chain_id)?;
    Ok((stack, net))
}

fn wallet_address(app: &tauri::AppHandle) -> Result<[u8; 20], String> {
    let custody = tauri::Manager::try_state::<crate::custody::CustodyState>(app)
        .ok_or_else(|| "internal: managed state unavailable".to_string())?;
    membership_stark::parse_addr(
        &crate::wallet::address_auto_unlocked(&custody.0)
            .map_err(|e| e.to_string())?
            .address,
    )
}

fn with_keys<T>(
    app: &tauri::AppHandle,
    f: impl FnOnce(&PqKeyStore<'_>) -> Result<T, String>,
) -> Result<T, String> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join(KEY_DIR);
    if crate::grant_deny::denied_location(&dir).is_none() {
        return Err("the membership folder is outside Citrate Core's protected data folder; the member account key stays closed".into());
    }
    let keyring = crate::custody::OsKeyring::legacy();
    f(&PqKeyStore::new(dir, &keyring))
}

fn pending() -> Result<std::sync::MutexGuard<'static, Option<HashMap<String, PendingMint>>>, String>
{
    PENDING
        .lock()
        .map_err(|_| "membership mint lock poisoned".to_string())
}

/// Hold a prepared mint under its ceremony id, dropping expired ones and the oldest over the cap.
fn hold(id: String, m: PendingMint) -> Result<(), String> {
    let mut g = pending()?;
    let map = g.get_or_insert_with(HashMap::new);
    map.retain(|_, p| p.created.elapsed() < PENDING_TTL);
    while map.len() >= MAX_PENDING {
        let Some(oldest) = map
            .iter()
            .min_by_key(|(_, p)| p.created)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        map.remove(&oldest);
    }
    map.insert(id, m);
    Ok(())
}

/// Take (consume) a prepared mint; refuses an unknown or expired one.
fn take(id: &str) -> Result<PendingMint, String> {
    let mut g = pending()?;
    let m = g
        .as_mut()
        .and_then(|map| map.remove(id))
        .ok_or_else(|| "this mint is no longer pending (sent, cancelled or replaced); nothing was sent. Start the mint again.".to_string())?;
    if m.created.elapsed() >= PENDING_TTL {
        return Err("this mint waited too long for approval and expired; nothing was sent. Start the mint again.".into());
    }
    Ok(m)
}

fn send_error(e: AaError) -> String {
    format!(
        "The mint was signed but not accepted: {}. Nothing is on chain; you can start the mint again.",
        e.explain()
    )
}

/// Whether the sponsor will be able to find the member's identity for this account.
///
/// citrate-bundler#25 sponsors a member mint only when identity (identity#95
/// `GET /membership/kyc-status`) resolves the sender PQAccount to exactly one identity whose KYC is
/// verified, through the account's identity binding or the linked-wallet owner of one of its
/// co-signers; otherwise it refuses (`kyc_no_identity`). The member account's only co-signer is
/// this device's custody wallet, so the account resolves to the signed-in identity exactly when
/// that wallet is linked to it, which the identity's `wallet_address` claim states (the claim
/// names this identity's linked canonical wallet). Checked before the first key is made or any
/// proof is computed, so a member who would be refused learns the step to take first.
///
/// Data source: the signed-in session's identity claims (`auth_status`), never a token.
pub fn identity_resolves_cosigner(
    auth: &crate::oidc::AuthStatus,
    cosigner: &[u8; 20],
) -> Result<(), String> {
    if !auth.signed_in || auth.sub.is_none() {
        return Err("Sign in to your Citrate identity first: Citrate's sponsor pays for the mint only for a verified member it can find through your identity; nothing was proved or sent.".into());
    }
    let linked = auth
        .wallet_addr
        .as_deref()
        .and_then(|w| w.strip_prefix("0x").or_else(|| w.strip_prefix("0X")))
        .filter(|h| h.len() == 40)
        .and_then(|h| hex::decode(h).ok())
        .is_some_and(|b| b.as_slice() == cosigner.as_slice());
    if !linked {
        return Err(format!(
            "Link this device's wallet ({}) to your Citrate identity first: your post-quantum account is found through it, and Citrate's sponsor pays for the mint only for a verified member it can find; nothing was proved or sent.",
            hex0x(cosigner)
        ));
    }
    Ok(())
}

// ------------------------------------------------------------------------------ commands

/// **membership_pq_account**: the member's post-quantum account address on the active network
/// (`None` before the first mint made the key).
/// Data source: the sealed member key's public key hash, the unlocked wallet's address, and the
/// active profile's `pqAccounts` factory and implementation (no chain read).
#[tauri::command]
pub async fn membership_pq_account(app: tauri::AppHandle) -> Result<PqAccountView, String> {
    crate::blocking::off_main(move || {
        let (stack, _) = stack_and_net()?;
        let wallet = wallet_address(&app)?;
        let key = with_keys(&app, |s| s.open())?;
        Ok(PqAccountView {
            address: key
                .map(|k| member_account(&stack, k.public_key_hash(), wallet))
                .transpose()?
                .map(|a| hex0x(&a.address)),
            guardians: 0,
        })
    })
    .await
}

/// **membership_pq_mint_prepare**: prove membership in `attestor`'s tree for the member's account,
/// build the sponsored UserOp and open its `personal_sign` ceremony. Signs and sends nothing.
/// Refuses first unless the custody wallet (the account's co-signer) is linked to the signed-in
/// identity ([`identity_resolves_cosigner`]).
/// Data source: the signed-in session's identity claims, the chain RPC (AttestorRegistry V2
/// events, the MemberSBTv2 verifier's message and scope, the account's code and EntryPoint
/// nonce), the sponsor (`pm_getPaymasterStubData`,
/// `pm_getPaymasterData`) and bundler (`eth_estimateUserOperationGas`) at the active profile's
/// `pqAccounts` URLs, the sealed member seed and the sealed member key.
#[tauri::command]
pub async fn membership_pq_mint_prepare(
    app: tauri::AppHandle,
    attestor: String,
) -> Result<PqMintReady, String> {
    crate::blocking::off_main(move || {
        let (stack, net) = stack_and_net()?;
        let attestor = membership_stark::parse_addr(&attestor)?;
        let wallet = wallet_address(&app)?;
        let auth = tauri::Manager::try_state::<crate::oidc::AuthState>(&app)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        identity_resolves_cosigner(&auth.0.status(), &wallet)?;
        let key = with_keys(&app, |s| s.open_or_create())?;
        let account = member_account(&stack, key.public_key_hash(), wallet)?;
        let public_key = *key.public_key();
        drop(key);

        let rpc = RpcClient::citrate();
        let emitter = app.clone();
        let mut on_stage = move |stage| {
            use tauri::Emitter;
            let _ = emitter.emit(PROGRESS_EVENT, ProgressEvent { stage });
        };
        let (mint_data, proof) = membership_stark::prove_with_app(
            &app,
            &rpc,
            &net,
            &attestor,
            &account.address,
            &mut on_stage,
        )?;
        let mint_contract = membership_stark::parse_addr(&net.mint_contract)?;
        let call_data = execute_calldata(&mint_contract, 0, &mint_data);

        let sponsor = AaClient::sponsor(UreqPost, &stack);
        let bundler = AaClient::bundler(UreqPost, &stack);
        bundler
            .require_entry_point(&stack.entry_point)
            .map_err(|e| format!("{}. Nothing was signed or sent.", e.explain()))?;
        let prepared = prepare_sponsored_op(
            &rpc,
            &sponsor,
            &bundler,
            &stack,
            &account,
            &public_key,
            call_data,
        )
        .map_err(|e| format!("{e}. Nothing was signed or sent."))?;

        let ceremony = tauri::Manager::try_state::<crate::ceremony::CeremonyState>(&app)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let view = ceremony.0.request(crate::ceremony::SignatureIntent {
            origin: "local-user".to_string(),
            kind: crate::ceremony::IntentKind::PersonalSign,
            chain_id: stack.chain_id,
            raw: hex0x(&prepared.hash),
        });
        let paymaster = prepared
            .op
            .paymaster
            .as_ref()
            .map(|p| hex0x(&p.address))
            .unwrap_or_default();
        let ready = PqMintReady {
            ceremony: view.clone(),
            account: hex0x(&account.address),
            deploying: prepared.deploying,
            mint_contract: net.mint_contract.clone(),
            paymaster,
            max_cost_wei: prepared.max_cost_wei.to_string(),
            user_op_hash: hex0x(&prepared.hash),
            proof_bytes: proof.proof.len(),
            prove_ms: proof.prove_ms,
            expires_in_secs: PENDING_TTL.as_secs(),
        };
        hold(
            view.id,
            PendingMint {
                op: prepared.op,
                hash: prepared.hash,
                account,
                stack,
                created: Instant::now(),
            },
        )?;
        Ok(ready)
    })
    .await
}

/// **membership_pq_mint_submit**: finish the hybrid signature for the prepared mint under
/// `ceremony_id` with the wallet signature that ceremony's approval returned (`sig_hex`, 65 bytes),
/// and send it to the bundler. The ML-DSA key signs only if `sig_hex` is the account co-signer's
/// signature over the prepared op's hash.
/// Data source: the prepared mint held in memory under `ceremony_id`, the sealed member key, and
/// the bundler's `eth_sendUserOperation` answer.
#[tauri::command]
pub async fn membership_pq_mint_submit(
    app: tauri::AppHandle,
    ceremony_id: String,
    sig_hex: String,
) -> Result<PqMintSent, String> {
    crate::blocking::off_main(move || {
        let m = take(&ceremony_id)?;
        let wallet_sig = hex::decode(sig_hex.trim_start_matches("0x"))
            .map_err(|_| "the wallet signature is not hex; nothing was sent".to_string())?;
        let key = with_keys(&app, |s| s.open())?
            .ok_or_else(|| "this device's member account key is gone; nothing was sent".to_string())?;
        let mut op = m.op;
        op.signature = complete_signature(&key, &m.account, &m.hash, &wallet_sig)?;
        drop(key);
        op.check().map_err(|e| format!("{e}; nothing was sent"))?;
        let bundler = AaClient::bundler(UreqPost, &m.stack);
        let accepted = bundler.send(&op, &m.stack).map_err(send_error)?;
        if accepted != m.hash {
            return Err(format!(
                "the bundler accepted the mint under another hash ({}), not the one you approved ({}); check its status before trying again",
                hex0x(&accepted),
                hex0x(&m.hash)
            ));
        }
        Ok(PqMintSent {
            user_op_hash: hex0x(&accepted),
        })
    })
    .await
}

/// **membership_pq_mint_cancel**: drop a prepared mint (the card also rejects its ceremony).
/// Data source: the in-memory table of prepared mints only.
#[tauri::command]
pub async fn membership_pq_mint_cancel(ceremony_id: String) -> Result<(), String> {
    crate::blocking::off_main(move || {
        let _ = take(&ceremony_id);
        Ok(())
    })
    .await
}

/// **membership_pq_mint_status**: the sent mint's receipt from the bundler, or `Pending`.
/// Data source: the bundler's `eth_getUserOperationReceipt` at the active profile's `bundlerUrl`.
#[tauri::command]
pub async fn membership_pq_mint_status(user_op_hash: String) -> Result<PqMintStatus, String> {
    crate::blocking::off_main(move || {
        let (stack, _) = stack_and_net()?;
        let h = super::aa_userop::parse_word(&serde_json::Value::from(user_op_hash), "userOpHash")?;
        let bundler = AaClient::bundler(UreqPost, &stack);
        match bundler.receipt(&h).map_err(|e| e.explain())? {
            None => Ok(PqMintStatus::Pending),
            Some(r) => {
                if r.user_op_hash != h {
                    return Err("the bundler answered with another operation's receipt".into());
                }
                Ok(PqMintStatus::Included {
                    success: r.success,
                    transaction_hash: hex0x(&r.transaction_hash),
                    block_number: r.block_number.to_string(),
                })
            }
        }
    })
    .await
}

#[cfg(test)]
#[path = "membership_pq_mint_tests.rs"]
mod tests;
