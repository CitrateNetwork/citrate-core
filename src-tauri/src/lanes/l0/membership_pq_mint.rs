//! TOK1B (owner round 8 item 5): the in-app STARK membership mint from the member's
//! post-quantum account, as a sponsored ERC-4337 UserOperation.
//!
//! The mint (`MemberSBTv2.mint(to, (root, nullifier, proof), attestor)`) is called by the member's
//! hybrid `PQAccount` (`pq_member_account`): `to` is that account, the STARK proof is made on this
//! device (`membership_stark::prove_for`, which binds the proof's message to `to`), the call goes
//! as `execute(mint, 0, mint(...))` in a UserOp, Citrate's sponsor pays (`Tok1bVerifyingPaymaster`),
//! and the bundler submits it. The first mint also deploys the account (`initCode`).
//!
//! **Identity binding first (bundler#25, identity#95).** The sponsor pays only for an account
//! identity resolves from its OWN signed binding, so before the first mint
//! [`membership_pq_bind_prepare`] / [`membership_pq_bind_submit`] register the account with the
//! signed-in identity (`POST /aa/pq-account`, one more `personal_sign` ceremony, see
//! `pq_account_binding`), and [`membership_pq_mint_prepare`] refuses until identity shows it.
//!
//! **HIC-1.** [`membership_pq_mint_prepare`] proves, builds and sponsors the op, then opens ONE
//! pending `personal_sign` SignatureCeremony over its hash (the wallet co-signature the account
//! checks). Nothing is signed or sent until the member approves that ceremony from the mint card,
//! which shows what the op does; [`membership_pq_mint_submit`] then checks that the wallet
//! signature recovers to the account's co-signer over that exact hash, and only then opens the
//! member's ML-DSA-65 key, signs, and sends. A pending mint expires after [`PENDING_TTL`].
//!
//! **Data sources (Rule 7).** `starkMembership` and `pqAccounts` in the active network profile;
//! the active profile's chain RPC (`membership_stark::chain_rpc`); the sponsor and the bundler
//! named in `pqAccounts`; the member's wallet address (custody vault); the identity API
//! (`/aa/pq-account`) for the signed-in member. A network without either section refuses with its
//! reason.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::aa_client::{AaClient, AaError, AaStack, OpStanding, UreqPost};
use super::aa_userop::UserOp;
use super::membership_stark::{self, ProgressEvent, ProveError, PROGRESS_EVENT};
use super::membership_stark_register::COMMITMENT_PATH;
use super::pq_account_binding::{
    bind_body, bind_error, binding_digest, binding_hash, check_bind_answer, read_binding,
    BindState, BIND_PATH, BIND_TTL_SECS,
};
use super::pq_call::{off_main_refusal, sponsor_valid_until, CallRefusal};
use super::pq_member_account::{
    complete_signature, complete_signature_for, creation_proof, execute_calldata, member_account,
    prepare_op, MemberAccount, OpKind, OpRefusal, PqKeyStore, KEY_DIR,
};

/// The sponsor's paymaster signature validity (citrate-bundler sponsor `SPONSOR_VALIDITY_SEC`,
/// default 600 s), counted from when it signed during prepare.
pub const SPONSOR_VALIDITY_SECS: u64 = 600;
/// How long a prepared mint waits for the member: a minute less than the sponsor's signature
/// validity, so an approval near its end is refused here (nothing signed) rather than by the gate
/// or the EntryPoint. The ceremony card itself stays approvable for 15 minutes; an approval after
/// this window gets the "expired, start again" answer and the member key signs nothing.
pub const PENDING_TTL: Duration = Duration::from_secs(SPONSOR_VALIDITY_SECS - 60);
/// At most this many prepared mints are held (each holds a ~600 KB proof).
const MAX_PENDING: usize = 2;

struct PendingMint {
    op: UserOp,
    hash: [u8; 32],
    account: MemberAccount,
    stack: AaStack,
    created: Instant,
}

/// The prepared mints of this process, by ceremony id. The commands hold and take through
/// [`hold`] and [`take`]; the rules themselves ([`hold_in`], [`take_in`]) work on any book at a
/// given moment, so nothing that checks them shares this one.
static PENDING: Mutex<Option<HashMap<String, PendingMint>>> = Mutex::new(None);

/// A binding signature is not finished within this many seconds of identity's expiry (the post
/// and identity's clock need the slack).
pub const BIND_SUBMIT_MARGIN_SECS: u64 = 30;

/// An identity binding waiting for the member's approval (all public: a hash, an address, a sub).
#[derive(Debug)]
struct PendingBind {
    account: MemberAccount,
    /// The identity subject the binding hash names (the signed-in member when it was prepared).
    sub: String,
    chain_id: u64,
    /// identity's `expiresAt` (unix seconds) inside the signed hash.
    expires_at: u64,
    /// The ERC-1271 digest both keys sign.
    digest: [u8; 32],
}

static PENDING_BINDS: Mutex<Option<HashMap<String, PendingBind>>> = Mutex::new(None);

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

/// The member account's identity binding: done, or waiting for the member's approval.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PqBindReady {
    /// identity holds this account's binding for the signed-in member.
    pub bound: bool,
    /// The member's post-quantum account.
    pub account: String,
    /// The pending `personal_sign` ceremony over `digest` (only when not bound yet).
    pub ceremony: Option<crate::ceremony::CeremonyView>,
    /// `0x` + 64 hex: the account's ERC-1271 digest of identity's binding hash (what both keys sign).
    pub digest: Option<String>,
    /// Seconds the member has to approve (0 when bound).
    pub expires_in_secs: u64,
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
    /// Unix seconds when the sponsor's approval of this operation ends (from its paymaster
    /// data): after that it can no longer be included. 0 when it could not be read.
    pub valid_until_secs: u64,
    /// UI-RECONCILE-066 (#1989): the op was signed and handed to the bundler, but its answer was
    /// unclear (lost, the gate lost the bundler behind it, the gate says it was already sent, or
    /// another hash came back). Not a failure: the card follows the receipt and, when the receipt
    /// cannot be read, the chain (`MemberSBTv2` through `membership_standing`).
    pub outcome_unknown: bool,
    /// The service's own code and text for an unclear send (diagnostics only, never the sentence).
    pub detail: Option<String>,
}

/// The mint's state on chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum PqMintStatus {
    /// The bundler has the op; it is not in a block yet.
    Pending,
    /// The bundler has no record of the op (it keeps its record in memory, so this is its answer
    /// after a restart). Not a refusal and not an outcome: the op can still be included.
    NoRecord { detail: String },
    /// The last send was refused for `reason`; the bundler still holds the op and tries again.
    Retrying { reason: String, detail: String },
    /// The bundler dropped the op for `reason` and will not send it. No membership was minted.
    Dropped { reason: String, detail: String },
    /// Not in a block, for a reason this version does not know.
    Unexplained { detail: String },
    /// In a block: `success` is the call's outcome (a reverted mint is still included).
    Included {
        success: bool,
        transaction_hash: String,
        block_number: String,
    },
}

// ------------------------------------------------------------------------------ helpers

fn stack_and_net() -> Result<(AaStack, crate::network_profile::StarkMembership), String> {
    let (stack, net, _) = stack_net_profile()?;
    Ok((stack, net))
}

/// The active network profile's AA stack and STARK membership section, plus the profile itself
/// (its checked RPC is the one the mint reads the chain through, [`membership_stark::chain_rpc`]).
pub(super) fn stack_net_profile() -> Result<
    (
        AaStack,
        crate::network_profile::StarkMembership,
        &'static crate::network_profile::NetworkProfile,
    ),
    String,
> {
    let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
    let net = membership_stark::gate(profile.stark_membership.as_ref())?.clone();
    let stack = AaStack::from_profile(profile.pq_accounts.as_ref(), profile.chain_id)?;
    Ok((stack, net, profile))
}

/// The unlocked wallet's address (the member account's co-signer). Also used by `pq_call`.
pub(super) fn wallet_address(app: &tauri::AppHandle) -> Result<[u8; 20], String> {
    let custody = tauri::Manager::try_state::<crate::custody::CustodyState>(app)
        .ok_or_else(|| "internal: managed state unavailable".to_string())?;
    membership_stark::parse_addr(
        &crate::wallet::address_auto_unlocked(&custody.0)
            .map_err(|e| e.to_string())?
            .address,
    )
}

/// The sealed member key store in the protected app-data folder. Also used by `pq_call`.
pub(super) fn with_keys<T>(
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
    hold_in(
        pending()?.get_or_insert_with(HashMap::new),
        id,
        m,
        Instant::now(),
    );
    Ok(())
}

/// [`hold`] on `book` at `now`.
fn hold_in(book: &mut HashMap<String, PendingMint>, id: String, m: PendingMint, now: Instant) {
    book.retain(|_, p| now.saturating_duration_since(p.created) < PENDING_TTL);
    while book.len() >= MAX_PENDING {
        let Some(oldest) = book
            .iter()
            .min_by_key(|(_, p)| p.created)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        book.remove(&oldest);
    }
    book.insert(id, m);
}

/// Take (consume) a prepared mint; refuses an unknown or expired one.
fn take(id: &str) -> Result<PendingMint, String> {
    take_in(
        pending()?.get_or_insert_with(HashMap::new),
        id,
        Instant::now(),
    )
}

/// [`take`] on `book` at `now`.
fn take_in(
    book: &mut HashMap<String, PendingMint>,
    id: &str,
    now: Instant,
) -> Result<PendingMint, String> {
    let m = book
        .remove(id)
        .ok_or_else(|| "this mint is no longer pending (sent, cancelled or replaced); nothing was sent. Start the mint again.".to_string())?;
    if now.saturating_duration_since(m.created) >= PENDING_TTL {
        return Err("this mint waited too long for approval and expired; nothing was sent. Start the mint again.".into());
    }
    Ok(m)
}

/// The member's sentence for a failed `eth_sendUserOperation`, with the service's own code and
/// text kept apart as the detail. A refusal the bundler answered means nothing is on chain. A lost
/// or unreadable answer does not, nor does the gate saying it lost the bundler behind it or that
/// this exact operation was already sent: the bundler may have the op. The submit command answers
/// those as sent with the outcome unknown ([`submit_outcome`]) and the card watches the receipt
/// and the chain; the member is never asked to check an operation hash (UI-RECONCILE-066, #1989).
fn send_error(e: AaError, _hash: &[u8; 32]) -> CallRefusal {
    let message = if e.outcome_unknown_on_send() {
        format!(
            "The mint was signed and sent, but Core has no clear answer from the bundler: {}. It may have been accepted: Core watches the network for your member token, so do not start the mint again until it says.",
            e.plain()
        )
    } else {
        format!(
            "The mint was signed but not accepted: {}. Nothing is on chain; you can start the mint again.",
            e.plain()
        )
    };
    CallRefusal {
        message,
        detail: Some(e.detail()),
    }
}

/// What the submit command answers for the bundler's reply to `eth_sendUserOperation` (pure). The
/// approved hash back: sent. A refusal the bundler answered: an error, nothing on chain. Anything
/// unclear (see [`AaError::outcome_unknown_on_send`], or another hash back): sent with the outcome
/// unknown, under the approved hash, with the service's answer as the detail.
fn submit_outcome(
    sent: Result<[u8; 32], AaError>,
    hash: &[u8; 32],
    valid_until_secs: u64,
) -> Result<PqMintSent, CallRefusal> {
    let unknown = |detail: String| PqMintSent {
        user_op_hash: hex0x(hash),
        valid_until_secs,
        outcome_unknown: true,
        detail: Some(detail),
    };
    match sent {
        Ok(accepted) if accepted == *hash => Ok(PqMintSent {
            user_op_hash: hex0x(hash),
            valid_until_secs,
            outcome_unknown: false,
            detail: None,
        }),
        Ok(other) => Ok(unknown(format!(
            "bundler: accepted under another hash {}",
            hex0x(&other)
        ))),
        Err(e) if e.outcome_unknown_on_send() => Ok(unknown(e.detail())),
        Err(e) => Err(send_error(e, hash)),
    }
}

/// The member's sentence when the sent mint's status could not be read. It says nothing about
/// the mint itself: the read failed, the mint may be in a block.
fn status_error(e: AaError) -> CallRefusal {
    CallRefusal {
        message: format!(
            "Core could not read the mint's status: {}. This says nothing about the mint itself; Core will ask again.",
            e.plain()
        ),
        detail: Some(e.detail()),
    }
}

/// What the card is told about a sent mint. `detail` is the bundler's own code and text, for
/// the diagnostics ring; `reason` is the member's sentence.
fn mint_status(standing: OpStanding, h: &[u8; 32]) -> Result<PqMintStatus, CallRefusal> {
    Ok(match standing {
        OpStanding::Waiting => PqMintStatus::Pending,
        OpStanding::Included(r) => {
            if r.user_op_hash != *h {
                return Err("the bundler answered with another operation's receipt".into());
            }
            PqMintStatus::Included {
                success: r.success,
                transaction_hash: hex0x(&r.transaction_hash),
                block_number: r.block_number.to_string(),
            }
        }
        OpStanding::NoRecord { detail } => PqMintStatus::NoRecord { detail },
        OpStanding::SendRefused { cause, detail } => PqMintStatus::Retrying {
            reason: cause.to_string(),
            detail,
        },
        OpStanding::Dropped { cause, detail } => PqMintStatus::Dropped {
            reason: cause.to_string(),
            detail,
        },
        OpStanding::Unexplained { detail } => PqMintStatus::Unexplained { detail },
    })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn pending_binds(
) -> Result<std::sync::MutexGuard<'static, Option<HashMap<String, PendingBind>>>, String> {
    PENDING_BINDS
        .lock()
        .map_err(|_| "membership binding lock poisoned".to_string())
}

/// Hold a prepared binding under its ceremony id, dropping expired ones and the soonest to
/// expire over the cap.
fn hold_bind(id: String, b: PendingBind, now: u64) -> Result<(), String> {
    let mut g = pending_binds()?;
    let map = g.get_or_insert_with(HashMap::new);
    map.retain(|_, p| now + BIND_SUBMIT_MARGIN_SECS < p.expires_at);
    while map.len() >= MAX_PENDING {
        let Some(oldest) = map
            .iter()
            .min_by_key(|(_, p)| p.expires_at)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        map.remove(&oldest);
    }
    map.insert(id, b);
    Ok(())
}

/// Take (consume) a prepared binding at `now`; refuses an unknown one or one too close to
/// identity's expiry to be accepted.
fn take_bind_at(id: &str, now: u64) -> Result<PendingBind, String> {
    let mut g = pending_binds()?;
    let b = g
        .as_mut()
        .and_then(|map| map.remove(id))
        .ok_or_else(|| "this registration is no longer pending (done, cancelled or replaced); nothing was sent. Start again.".to_string())?;
    if now + BIND_SUBMIT_MARGIN_SECS >= b.expires_at {
        return Err("this registration waited too long for approval and expired; nothing was signed or sent. Start again.".into());
    }
    Ok(b)
}

/// The mint needs identity's binding of the account first (bundler#25).
fn require_bound(state: Result<BindState, String>) -> Result<(), String> {
    match state? {
        BindState::Bound => Ok(()),
        BindState::Unbound => Err("Register your member account with your Citrate identity first: Citrate's sponsor pays for the mint only for a verified member whose account is registered; nothing was proved or sent.".into()),
    }
}

/// PROVE-066: what the member's own mint card says when identity's path does not check out
/// against the chain (the card has no automatic retry; the member prepares the mint again).
pub const CARD_NOT_CONFIRMED: &str = "Core could not confirm your membership on the network yet. Try again in a few minutes; nothing was sent.";

/// A proof refusal as the mint card shows it: a path refusal is one plain sentence with its code
/// in "Details for support"; anything else keeps its own sentence.
pub(super) fn prove_refusal(e: ProveError) -> CallRefusal {
    match e {
        ProveError::NotConfirmed(p) => CallRefusal {
            message: CARD_NOT_CONFIRMED.to_string(),
            detail: Some(p.code().to_string()),
        },
        ProveError::Failed(m) => CallRefusal::from(m),
    }
}

fn auth_manager(
    app: &tauri::AppHandle,
) -> Result<tauri::State<'_, crate::oidc::AuthState>, String> {
    tauri::Manager::try_state::<crate::oidc::AuthState>(app)
        .ok_or_else(|| "internal: managed state unavailable".to_string())
}

/// identity's binding state for `account` (the signed-in member's bearer, the pinned issuer).
/// Also used by `member_token_auto`.
pub(super) fn binding_state(
    app: &tauri::AppHandle,
    account: &MemberAccount,
    chain_id: u64,
) -> Result<BindState, String> {
    let auth = auth_manager(app)?;
    read_binding(
        auth.0.get_json_from_authority(BIND_PATH),
        &account.address,
        chain_id,
    )
}

// ------------------------------------------------------------------------------ commands

/// **membership_pq_bind_prepare**: make sure identity holds the member account's binding. When it
/// does, answers `bound`; otherwise opens ONE `personal_sign` ceremony over the account's ERC-1271
/// digest of identity's binding hash (it expires in [`BIND_TTL_SECS`]). Signs and sends nothing.
/// Makes the member key on first use (the account address depends on it).
/// Data source: the identity API (`GET /aa/pq-account`, the signed-in member's session and
/// subject), the sealed member key, the unlocked wallet's address and the active profile's
/// `pqAccounts` section.
#[tauri::command]
pub async fn membership_pq_bind_prepare(app: tauri::AppHandle) -> Result<PqBindReady, String> {
    crate::blocking::off_main(move || {
        let (stack, _) = stack_and_net()?;
        let sub = auth_manager(&app)?
            .0
            .status()
            .sub
            .ok_or_else(|| bind_error(crate::oidc::AuthError::NotSignedIn))?;
        let wallet = wallet_address(&app)?;
        let key = with_keys(&app, |s| s.open_or_create())?;
        let account = member_account(&stack, key.public_key_hash(), wallet)?;
        drop(key);
        if binding_state(&app, &account, stack.chain_id)? == BindState::Bound {
            return Ok(PqBindReady {
                bound: true,
                account: hex0x(&account.address),
                ceremony: None,
                digest: None,
                expires_in_secs: 0,
            });
        }
        let now = now_secs();
        let expires_at = now + BIND_TTL_SECS;
        let hash = binding_hash(
            &sub,
            &account.address,
            stack.chain_id,
            &account.config.config_hash(),
            expires_at,
        );
        let digest = binding_digest(&account.address, stack.chain_id, &hash);
        let ceremony = tauri::Manager::try_state::<crate::ceremony::CeremonyState>(&app)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let view = ceremony.0.request(crate::ceremony::SignatureIntent {
            origin: "local-user".to_string(),
            kind: crate::ceremony::IntentKind::PersonalSign,
            chain_id: stack.chain_id,
            raw: hex0x(&digest),
        });
        let ready = PqBindReady {
            bound: false,
            account: hex0x(&account.address),
            ceremony: Some(view.clone()),
            digest: Some(hex0x(&digest)),
            expires_in_secs: BIND_TTL_SECS - BIND_SUBMIT_MARGIN_SECS,
        };
        hold_bind(
            view.id,
            PendingBind {
                account,
                sub,
                chain_id: stack.chain_id,
                expires_at,
                digest,
            },
            now,
        )?;
        Ok(ready)
    })
    .await
}

/// **membership_pq_bind_submit**: finish the account's ERC-1271 signature for the prepared
/// binding under `ceremony_id` with the wallet signature that ceremony's approval returned, and
/// register it with identity. The ML-DSA key signs (under `CTX_1271`) only if `sig_hex` is the
/// account co-signer's signature over the prepared digest, and only for the same signed-in member.
/// Data source: the prepared binding held in memory, the sealed member key, and the identity API
/// (`POST /aa/pq-account`, the signed-in member's session).
#[tauri::command]
pub async fn membership_pq_bind_submit(
    app: tauri::AppHandle,
    ceremony_id: String,
    sig_hex: String,
) -> Result<PqBindReady, String> {
    crate::blocking::off_main(move || {
        let b = take_bind_at(&ceremony_id, now_secs())?;
        let auth = auth_manager(&app)?;
        if auth.0.status().sub.as_deref() != Some(b.sub.as_str()) {
            return Err("you signed in as another identity since this registration was prepared; nothing was signed or sent. Start again.".into());
        }
        let wallet_sig = hex::decode(sig_hex.trim_start_matches("0x"))
            .map_err(|_| "the wallet signature is not hex; nothing was sent".to_string())?;
        let key = with_keys(&app, |s| s.open())?
            .ok_or_else(|| "this device's member account key is gone; nothing was sent".to_string())?;
        let signature = complete_signature_for(
            &key,
            &b.account,
            &b.digest,
            &wallet_sig,
            citrate_wallet_core::pq_account::PqContext::Erc1271,
        )?;
        drop(key);
        let answer = auth
            .0
            .post_json_to_authority(BIND_PATH, &bind_body(&b.account, b.expires_at, &signature))
            .map_err(bind_error)?;
        check_bind_answer(&answer, &b.account.address, b.chain_id)?;
        Ok(PqBindReady {
            bound: true,
            account: hex0x(&b.account.address),
            ceremony: None,
            digest: None,
            expires_in_secs: 0,
        })
    })
    .await
}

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
/// Refuses first unless identity holds the account's binding ([`membership_pq_bind_prepare`]).
/// Data source: the identity API (`GET /aa/pq-account`, the signed-in member), the active network
/// `GET /membership/stark/commitment` (the member's path, a hint), the active network
/// profile's chain RPC (the AttestorRegistry's `commitmentRoot` / `rootStatus` /
/// `commitmentCount` / `commitmentInfo` checking that path, the MemberSBTv2 verifier's message and scope,
/// the account's code and EntryPoint nonce), the sponsor (`pm_getPaymasterStubData`,
/// `pm_getPaymasterData`) and bundler (`eth_estimateUserOperationGas`) at the active profile's
/// `pqAccounts` URLs, the sealed member seed and the sealed member key.
#[tauri::command]
pub async fn membership_pq_mint_prepare(
    app: tauri::AppHandle,
    attestor: String,
) -> Result<PqMintReady, CallRefusal> {
    off_main_refusal(move || -> Result<PqMintReady, CallRefusal> {
        let (stack, net, profile) = stack_net_profile()?;
        let attestor = membership_stark::parse_addr(&attestor)?;
        let wallet = wallet_address(&app)?;
        let key = with_keys(&app, |s| s.open_or_create())?;
        let account = member_account(&stack, key.public_key_hash(), wallet)?;
        let public_key = *key.public_key();
        drop(key);
        require_bound(binding_state(&app, &account, stack.chain_id))?;

        let rpc = membership_stark::chain_rpc(profile)?;
        let emitter = app.clone();
        let mut on_stage = move |stage| {
            use tauri::Emitter;
            let _ = emitter.emit(PROGRESS_EVENT, ProgressEvent { stage });
        };
        // PROVE-066: identity's path for this member, checked against the chain before proving.
        let got = auth_manager(&app)?
            .0
            .get_json_from_authority_coded(COMMITMENT_PATH);
        let (mint_data, proof) = membership_stark::hint_from_identity(got)
            .and_then(|hint| {
                membership_stark::prove_with_app(
                    &app,
                    &rpc,
                    &net,
                    &attestor,
                    &hint,
                    &account.address,
                    &mut on_stage,
                )
            })
            .map_err(prove_refusal)?;
        let mint_contract = membership_stark::parse_addr(&net.mint_contract)?;
        let call_data = execute_calldata(&mint_contract, 0, &mint_data);

        let sponsor = AaClient::sponsor(UreqPost, &stack);
        let bundler = AaClient::bundler(UreqPost, &stack);
        bundler
            .require_entry_point(&stack.entry_point)
            .map_err(|e| CallRefusal::from(OpRefusal::Service(e)))?;
        let prepared = prepare_op(
            OpKind::Mint,
            &rpc,
            &sponsor,
            &bundler,
            &stack,
            &account,
            &public_key,
            call_data,
        )
        // L0-WP29 (D4): a sponsor kyc_refused is told as the member's own standing.
        .map_err(|e| super::membership_standing::mint_refusal(&app, &account.address, e))?;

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
/// signature over the prepared op's hash. An unclear send answers `outcomeUnknown` (not an error).
/// Data source: the prepared mint held in memory under `ceremony_id`, the sealed member key, and
/// the bundler's `eth_sendUserOperation` answer.
#[tauri::command]
pub async fn membership_pq_mint_submit(
    app: tauri::AppHandle,
    ceremony_id: String,
    sig_hex: String,
) -> Result<PqMintSent, CallRefusal> {
    off_main_refusal(move || -> Result<PqMintSent, CallRefusal> {
        let m = take(&ceremony_id)?;
        let wallet_sig = hex::decode(sig_hex.trim_start_matches("0x"))
            .map_err(|_| "the wallet signature is not hex; nothing was sent".to_string())?;
        let key = with_keys(&app, |s| s.open())?.ok_or_else(|| {
            "this device's member account key is gone; nothing was sent".to_string()
        })?;
        let mut op = m.op;
        op.signature = complete_signature(&key, &m.account, &m.hash, &wallet_sig)?;
        drop(key);
        op.check().map_err(|e| format!("{e}; nothing was sent"))?;
        let valid_until_secs = sponsor_valid_until(&op);
        let bundler = AaClient::bundler(UreqPost, &m.stack);
        submit_outcome(
            bundler.send_for(&op, &m.stack, creation_proof(&op, &m.account)),
            &m.hash,
            valid_until_secs,
        )
    })
    .await
}

/// **membership_pq_mint_cancel**: drop a prepared mint or identity binding (the card also rejects
/// its ceremony).
/// Data source: the in-memory tables of prepared mints and bindings only.
#[tauri::command]
pub async fn membership_pq_mint_cancel(ceremony_id: String) -> Result<(), String> {
    crate::blocking::off_main(move || {
        let _ = take(&ceremony_id);
        if let Some(map) = pending_binds()?.as_mut() {
            map.remove(&ceremony_id);
        }
        Ok(())
    })
    .await
}

/// **membership_pq_mint_status**: where the sent mint stands: its receipt, `Pending`, or what the
/// bundler says about an operation with no receipt (no record of it, the last send refused and
/// tried again, dropped). An older bundler answers only the first two.
/// Data source: the bundler's `eth_getUserOperationReceipt` at the active profile's `bundlerUrl`.
#[tauri::command]
pub async fn membership_pq_mint_status(user_op_hash: String) -> Result<PqMintStatus, CallRefusal> {
    off_main_refusal(move || -> Result<PqMintStatus, CallRefusal> {
        let (stack, _) = stack_and_net()?;
        let h = super::aa_userop::parse_word(&serde_json::Value::from(user_op_hash), "userOpHash")?;
        let bundler = AaClient::bundler(UreqPost, &stack);
        mint_status(bundler.standing(&h).map_err(status_error)?, &h)
    })
    .await
}

#[cfg(test)]
#[path = "membership_pq_mint_tests.rs"]
mod tests;
