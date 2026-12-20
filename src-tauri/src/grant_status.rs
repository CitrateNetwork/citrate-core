//! citrate-core — BC-1.3: the REAL on-chain membership grant-status read.
//! @rule8 · T1 money-path surface.
//!
//! The S5 onboarding step (membership grant ceremony) settles ONLY when the
//! membership grant is genuinely on-chain. This module reads that
//! truth from the live 40204 RPC via `eth_call` — it NEVER fabricates a settlement
//! (Rule 1). A fresh/never-granted member honestly reads 0 stake / 0 shares / no
//! SBT, and S5 stays in its honest "still settling" state.
//!
//! ## What "granted" means (grounded against live 40204)
//! The settle decision (`isGrantOnChain`, grantReads.ts) gates on exactly two reads:
//! - `MembershipStakeVault.attributedStake(member) >= VALIDATOR_STAKE_REQUIREMENT()`, the
//!   requirement as READ from the vault in this same read (`stake_requirement_wei`), never a
//!   number the app holds (TOK1B X8, SALT SUPPLY SCALE: the TOK1B genesis divides every SALT
//!   amount by 1,000) — the treasury deposited the grant into the vault attributed to
//!   the member's AA wallet and staked it.
//! - `CitrateMemberSBT.balanceOf(member) == 1` — the member holds the SBT.
//!
//! Under the ADR 2026-07-27 bond-fund model the grant instead funds the member's
//! OWN EOA with the bond (replacing `vault.grant`). That model's two extra legs (a native
//! balance and `ValidatorRegistry.stakeOf`) were dropped again under M-2 (citrate-chain #141):
//! the vault attributes the principal from grant time, so attribution alone settles. See
//! `isGrantOnChain` for why keeping either leg would be wrong.
//!
//! `attributedShares(member)` is ALSO read and returned (a granted member reads
//! `> 0`), but it is NOT part of the settle gate — stake + SBT is the actual gate.
//! It is surfaced for display/telemetry only.
//!
//! The store combines these with the `/userinfo` entitlement leg (paid tier +
//! active) to decide S5 "fully settled".
//!
//! The `member` address is the AA smart-wallet the grant targets = the OIDC
//! `wallet_address` claim, NOT the custody EOA. The frontend passes that claim
//! address to `membership_grant_status`.
//!
//! ## Secret discipline (@rule8 / Rule 3)
//! This module is a PURE READ. It never sees key material, never signs, and its
//! `#[tauri::command]` returns only decoded PUBLIC chain data. Coarse, secret-free
//! errors. House style: validate_address, `agent_sbt::decode_u128`, pinned selectors + keccak
//! drift tests, injectable RpcClient.

// Some helper surface (calldata builders, selector accessors) is reached only by
// tests until the full frontend round-trip lands (mirrors earnings.rs).
#![allow(dead_code)]

use crate::agent_sbt::decode_u128;

/// The `MembershipStakeVault` on 40204 (canonical address book:
/// `contracts/addresses/40204.json`). Lowercase `0x`-hex; the `eth_call` target for
/// `attributedStake`, `attributedShares`, and `VALIDATOR_STAKE_REQUIREMENT`.
/// From the generated 40204 book — see `crate::addresses`. Was hardcoded here AND
/// in `node.rs`; a reroll moved it and the stale pin cost a day (2026-07-28).
pub fn membership_stake_vault() -> &'static str {
    crate::addresses::membership_stake_vault()
}

/// The `CitrateMemberSBT` on 40204 (canonical address book). Lowercase `0x`-hex;
/// the `eth_call` target for the SBT `balanceOf(member)` membership read.
/// RE-PINNED 2026-07-27 to the WP-11 reroll book (was `0x4ce39f89…0cf1`).
/// From the generated 40204 book — see `crate::addresses`.
pub fn citrate_member_sbt() -> &'static str {
    crate::addresses::citrate_member_sbt()
}

/// 4-byte selector for `attributedStake(address)` —
/// `keccak256("attributedStake(address)")[..4]`. PINNED here + proven by the
/// `attributed_stake_selector_is_keccak_of_signature` drift test (Rule 11), so this
/// lean tree needs no runtime keccak. A drift would read the WRONG function and
/// mis-settle S5 (@rule8).
const ATTRIBUTED_STAKE_SELECTOR: [u8; 4] = [0xb9, 0x2e, 0x7e, 0xcb];

/// 4-byte selector for `attributedPrincipal(address)` —
/// `keccak256("attributedPrincipal(address)")[..4]`. PINNED + drift-tested.
///
/// M-2 (citrate-chain #141) REPLACED `attributedShares` with this. The old name
/// was a pool SHARE COUNT from the old model; there are no shares under
/// bonding, so the old selector would hit a function the vault no longer has and
/// return empty — a drift that reads as "0 shares" rather than as an error.
const ATTRIBUTED_PRINCIPAL_SELECTOR: [u8; 4] = [0x60, 0xde, 0xc6, 0xe8];

/// 4-byte selector for `bondOf(address)` — `keccak256("bondOf(address)")[..4]`.
/// PINNED + drift-tested. Returns the member's `MemberBond` escrow address,
/// CREATE2-deterministic so it resolves even before the bond is deployed.
const BOND_OF_SELECTOR: [u8; 4] = [0x72, 0xd2, 0xb6, 0xc0];

/// `MemberBond.unlockBlock()` — `keccak256("unlockBlock()")[..4]`. PINNED.
const UNLOCK_BLOCK_SELECTOR: [u8; 4] = [0xea, 0x35, 0xdf, 0x16];

/// `MemberBond.isUnlocked()` — `keccak256("isUnlocked()")[..4]`. PINNED. True
/// once EITHER lock leg has elapsed (height or wall-clock).
const IS_UNLOCKED_SELECTOR: [u8; 4] = [0x83, 0x80, 0xed, 0xb7];

/// `MemberBond.isKycVerified()` — `keccak256("isKycVerified()")[..4]`. PINNED.
/// Reads through to the SBT attestation; gates money OUT, never participation.
const IS_KYC_VERIFIED_SELECTOR: [u8; 4] = [0xb2, 0x0e, 0xa7, 0x04];

/// `MemberBond.activated()` — `keccak256("activated()")[..4]`. PINNED. True once
/// the member has bonded their principal into the registry via the ceremony.
const ACTIVATED_SELECTOR: [u8; 4] = [0x18, 0x66, 0x01, 0xca];
/// `MemberBond.pubkey()` — keccak256("pubkey()")[..4].
const BOND_PUBKEY_SELECTOR: [u8; 4] = [0x48, 0x4d, 0x59, 0xe6];
/// `MemberBond.member()`: `keccak256("member()")[..4]`. PINNED + drift-tested. The member a bond
/// belongs to; the producer-eligibility read starts from the coinbase with it.
const MEMBER_SELECTOR: [u8; 4] = [0xe3, 0xf6, 0xb5, 0x44];

/// 4-byte selector for `VALIDATOR_STAKE_REQUIREMENT()` (no args) —
/// `keccak256("VALIDATOR_STAKE_REQUIREMENT()")[..4]`. PINNED + drift-tested. The
/// getter's value is read on every grant-status read ([`read_grant_status`], last) and
/// returned as `stake_requirement_wei`; the store compares attributedStake against THAT.
const VALIDATOR_STAKE_REQUIREMENT_SELECTOR: [u8; 4] = [0xa3, 0xea, 0xc0, 0x15];

/// The ValidatorRegistry. Under the bond-fund model (ADR 2026-07-27) the member's
/// bond lives HERE, not in the vault — see the note on [`read_grant_status`]. Same
/// address the node is configured with (`node::NODE_VALIDATOR_REGISTRY_VALUE`).
/// From the generated 40204 book — see `crate::addresses`.
pub fn citrate_validator_registry() -> &'static str {
    crate::addresses::validator_registry()
}

/// 4-byte selector for `pubkeyOfStaker(address)` —
/// `keccak256("pubkeyOfStaker(address)")[..4]`. PINNED + drift-tested (Rule 11).
const PUBKEY_OF_STAKER_SELECTOR: [u8; 4] = [0xe7, 0xbe, 0x52, 0x9e];

/// 4-byte selector for `stakeOf(bytes32)` — `keccak256("stakeOf(bytes32)")[..4]`.
/// Returns the validator's `bondedStake`. PINNED + drift-tested (Rule 11).
const STAKE_OF_SELECTOR: [u8; 4] = [0x07, 0x17, 0x7c, 0x9c];

/// Selector for `pubkeyOfStaker(address)`.
pub fn pubkey_of_staker_selector() -> [u8; 4] {
    PUBKEY_OF_STAKER_SELECTOR
}

/// Selector for `stakeOf(bytes32)`.
pub fn stake_of_selector() -> [u8; 4] {
    STAKE_OF_SELECTOR
}

/// 4-byte selector for `balanceOf(address)` — `keccak256("balanceOf(address)")[..4]`.
/// The canonical ERC-20/721 `balanceOf`; PINNED + drift-tested. Reused here for the
/// `CitrateMemberSBT.balanceOf(member)` membership read (== 1 for a member).
const SBT_BALANCE_OF_SELECTOR: [u8; 4] = [0x70, 0xa0, 0x82, 0x31];

/// Selector for `attributedStake(address)`.
pub fn attributed_stake_selector() -> [u8; 4] {
    ATTRIBUTED_STAKE_SELECTOR
}

/// Selector for `attributedPrincipal(address)`.
pub fn attributed_principal_selector() -> [u8; 4] {
    ATTRIBUTED_PRINCIPAL_SELECTOR
}

/// Selector for `bondOf(address)`.
pub fn bond_of_selector() -> [u8; 4] {
    BOND_OF_SELECTOR
}

/// Selector for `MemberBond.unlockBlock()`.
pub fn unlock_block_selector() -> [u8; 4] {
    UNLOCK_BLOCK_SELECTOR
}

/// Selector for `MemberBond.isUnlocked()`.
pub fn is_unlocked_selector() -> [u8; 4] {
    IS_UNLOCKED_SELECTOR
}

/// Selector for `MemberBond.isKycVerified()`.
pub fn is_kyc_verified_selector() -> [u8; 4] {
    IS_KYC_VERIFIED_SELECTOR
}

/// Selector for `MemberBond.activated()`.
pub fn activated_selector() -> [u8; 4] {
    ACTIVATED_SELECTOR
}

/// Selector for `MemberBond.pubkey()`.
pub fn bond_pubkey_selector() -> [u8; 4] {
    BOND_PUBKEY_SELECTOR
}

/// Selector for `MemberBond.member()`.
pub fn member_selector() -> [u8; 4] {
    MEMBER_SELECTOR
}

/// Selector for `VALIDATOR_STAKE_REQUIREMENT()`.
pub fn validator_stake_requirement_selector() -> [u8; 4] {
    VALIDATOR_STAKE_REQUIREMENT_SELECTOR
}

/// Selector for the SBT `balanceOf(address)` read.
pub fn sbt_balance_of_selector() -> [u8; 4] {
    SBT_BALANCE_OF_SELECTOR
}

/// Errors from the grant-status reader. Coarse + secret-free (this module never sees
/// key material — it does public `eth_call` reads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantStatusError {
    /// The address was not a `0x`-prefixed 20-byte hex string.
    BadAddress(String),
    /// The live RPC read failed (transport / node error / missing field).
    Rpc(String),
    /// The `eth_call` return did not decode to a `uint256` (short, or beyond u128 —
    /// grant amounts fit in u128, so a larger value means the return is not a plain
    /// balance and we refuse to truncate).
    Decode(String),
    /// L0-WP28a: this build's address book has no `MembershipStakeVault` (a TOK1B network).
    /// Nothing was read: an `eth_call` to an empty address is refused by the node, and "no vault"
    /// is not "no grant". The TOK1B grant is read by `lanes::l0::node_grant`.
    NotOnNetwork,
}

impl std::fmt::Display for GrantStatusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GrantStatusError::BadAddress(m) => write!(f, "grant-status: bad address: {m}"),
            GrantStatusError::Rpc(m) => write!(f, "grant-status: rpc error: {m}"),
            GrantStatusError::Decode(m) => write!(f, "grant-status: decode error: {m}"),
            GrantStatusError::NotOnNetwork => write!(
                f,
                "grant-status: this network has no membership stake vault; its node grant is read from the node grant pool"
            ),
        }
    }
}

impl std::error::Error for GrantStatusError {}

/// The on-chain membership grant status the store folds into the S5 settle decision.
/// Every field is a live chain read (Rule 1). Serde camelCase; wei as decimal
/// strings so a value beyond JS number range
/// survives the bridge.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct GrantStatus {
    /// `MembershipStakeVault.attributedStake(member)` in wei (decimal string). The
    /// store settles the grant leg when this `>= VALIDATOR_STAKE_REQUIREMENT`.
    #[serde(rename = "attributedStakeWei")]
    pub attributed_stake_wei: String,
    /// `MembershipStakeVault.attributedPrincipal(member)` in wei (decimal string).
    /// M-2 replaced `attributedShares` (a pool share count) with raw bonded
    /// principal. A granted member reads `> 0`.
    #[serde(rename = "attributedPrincipalWei")]
    pub attributed_principal_wei: String,
    /// `MembershipStakeVault.bondOf(member)` — the member's bond escrow. Always
    /// present (CREATE2-deterministic); `bond_deployed` says whether it is real.
    #[serde(rename = "bondAddress")]
    pub bond_address: String,
    /// Whether the escrow at `bond_address` actually exists on chain yet. The
    /// address alone would imply a bond that may never have been created.
    #[serde(rename = "bondDeployed")]
    pub bond_deployed: bool,
    /// `MemberBond.unlockBlock()` — the height leg of the 1-year lock. `None`
    /// until the bond exists.
    #[serde(rename = "unlockBlock")]
    pub unlock_block: Option<u64>,
    /// `MemberBond.isUnlocked()` — true once EITHER lock leg has elapsed (height
    /// or wall-clock). Unlock makes exit ELIGIBLE; it never moves funds itself.
    #[serde(rename = "isUnlocked")]
    pub is_unlocked: bool,
    /// `MemberBond.isKycVerified()` — the SBT attestation the bond reads FIRST on
    /// every value-out path. Gates money OUT only: an unverified member keeps
    /// membership, access and their validator slot (owner decision A.7).
    #[serde(rename = "isKycVerified")]
    pub is_kyc_verified: bool,
    /// `CitrateMemberSBT.balanceOf(member) == 1` — the member holds the SBT.
    #[serde(rename = "hasSbt")]
    pub has_sbt: bool,
    /// `ValidatorRegistry.stakeOf(pubkeyOfStaker(bond))` in wei (decimal string) —
    /// the principal actually bonded in the registry. Zero until the member runs
    /// the activation ceremony; the vault's attribution is set from grant time, so
    /// this is NOT the settle signal.
    #[serde(rename = "bondedStakeWei")]
    pub bonded_stake_wei: String,
    /// `pubkeyOfStaker(bondOf(member)) != 0` — the member has ACTIVATED a
    /// validator. NOTE the staker is the member's BOND CLONE, not the member.
    #[serde(rename = "hasValidator")]
    pub has_validator: bool,
    /// `MemberBond.activated()`: the bond bonded its principal into the registry. It stays true
    /// after a full exit or a slash, when the registry has cleared `pubkeyOfStaker` and
    /// `has_validator` reads false, and the bond can still claim that key's matured rewards
    /// (`MemberBond.claimRewards`). None = no bond, or the read failed.
    #[serde(rename = "bondActivated")]
    pub bond_activated: Option<bool>,
    /// C1-V5 — `MemberBond.pubkey()`: the validator key the bond activated with, kept after an
    /// exit (unlike `pubkeyOfStaker`, which the registry clears). None = zero (not activated), no
    /// bond, or the read failed.
    #[serde(rename = "bondPubkey")]
    pub bond_pubkey: Option<String>,
    /// `MemberBond.isUnlocked()` as read (chain#331: `activate` reverts `ActivationWindowClosed`
    /// once it is true). None = no bond, or the value did not decode: unread, never "locked".
    #[serde(rename = "bondUnlocked")]
    pub bond_unlocked: Option<bool>,
    /// `MembershipStakeVault.VALIDATOR_STAKE_REQUIREMENT()` in wei (decimal string): the threshold
    /// `attributed_stake_wei` must meet, read from the contract, never held in the app (TOK1B X8,
    /// SALT SUPPLY SCALE). None = the read failed or returned zero; the store then fails closed.
    #[serde(rename = "stakeRequirementWei")]
    pub stake_requirement_wei: Option<String>,
}

/// Whether the member's validator rewards are claimed through their bond
/// (`MemberBond.claimRewards()`, which calls `ValidatorRegistry.claimRewards(bond.pubkey)`).
/// The same signal the app uses to read and show those rewards.
pub fn claims_through_bond(g: &GrantStatus) -> bool {
    g.bond_deployed && (g.has_validator || g.bond_activated == Some(true))
}

/// Validate a `0x`-prefixed 20-byte hex address; return the lowercased canonical
/// form (fail closed rather than read with a malformed address).
fn validate_address(addr: &str) -> Result<String, GrantStatusError> {
    let stripped = addr.strip_prefix("0x").unwrap_or(addr);
    if stripped.len() != 40 || !stripped.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(GrantStatusError::BadAddress(addr.to_string()));
    }
    Ok(format!("0x{}", stripped.to_ascii_lowercase()))
}

/// Build `selector ++ 32-byte left-padded address` calldata (36 bytes) for a
/// single-address getter. `addr` must already be validated.
fn encode_address_calldata(selector: [u8; 4], addr: &str) -> Vec<u8> {
    let stripped = addr.strip_prefix("0x").unwrap_or(addr);
    let bytes = hex::decode(stripped).unwrap_or_default();
    let mut calldata = Vec::with_capacity(36);
    calldata.extend_from_slice(&selector);
    let mut word = [0u8; 32];
    if bytes.len() == 20 {
        word[12..32].copy_from_slice(&bytes);
    }
    calldata.extend_from_slice(&word);
    calldata
}

/// The `eth_call` object for `attributedStake(member)` on the vault: `{to, data}`.
fn attributed_stake_call(addr: &str) -> serde_json::Value {
    let calldata = encode_address_calldata(attributed_stake_selector(), addr);
    serde_json::json!({
        "to": membership_stake_vault(),
        "data": format!("0x{}", hex::encode(calldata)),
    })
}

/// The `eth_call` object for `attributedPrincipal(member)` on the vault.
fn attributed_principal_call(addr: &str) -> serde_json::Value {
    let calldata = encode_address_calldata(attributed_principal_selector(), addr);
    serde_json::json!({
        "to": membership_stake_vault(),
        "data": format!("0x{}", hex::encode(calldata)),
    })
}

/// The `eth_call` object for `bondOf(member)` on the vault: `{to, data}`.
fn bond_of_call(addr: &str) -> serde_json::Value {
    let calldata = encode_address_calldata(bond_of_selector(), addr);
    serde_json::json!({
        "to": membership_stake_vault(),
        "data": format!("0x{}", hex::encode(calldata)),
    })
}

/// An `eth_call` object for a no-argument getter on the member's bond escrow.
fn bond_nullary_call(bond: &str, selector: [u8; 4]) -> serde_json::Value {
    serde_json::json!({
        "to": bond,
        "data": format!("0x{}", hex::encode(selector)),
    })
}

/// The `eth_call` object for `VALIDATOR_STAKE_REQUIREMENT()` on the vault (no args).
fn stake_requirement_call() -> serde_json::Value {
    serde_json::json!({
        "to": membership_stake_vault(),
        "data": format!("0x{}", hex::encode(validator_stake_requirement_selector())),
    })
}

/// The `eth_call` object for `pubkeyOfStaker(staker)` on the registry.
///
/// The staker under M-2 is the member's BOND CLONE, not the member — passing the
/// member address here reads zero forever.
fn pubkey_of_staker_call(addr: &str) -> serde_json::Value {
    let calldata = encode_address_calldata(pubkey_of_staker_selector(), addr);
    serde_json::json!({
        "to": citrate_validator_registry(),
        "data": format!("0x{}", hex::encode(calldata)),
    })
}

/// The `eth_call` object for `stakeOf(pubkey)` on the registry: `{to, data}`.
/// `pubkey_word` is the raw 32-byte word returned by `pubkeyOfStaker`.
fn stake_of_call(pubkey_word: &[u8; 32]) -> serde_json::Value {
    let mut calldata = Vec::with_capacity(36);
    calldata.extend_from_slice(&stake_of_selector());
    calldata.extend_from_slice(pubkey_word);
    serde_json::json!({
        "to": citrate_validator_registry(),
        "data": format!("0x{}", hex::encode(calldata)),
    })
}

/// Decode a 32-byte word from an `eth_call` return, or `None` if it is short.
/// Mirrors `decode_u128`'s input shape (the transport returns raw bytes).
fn decode_word32(ret: &[u8]) -> Option<[u8; 32]> {
    if ret.len() < 32 {
        return None;
    }
    let mut word = [0u8; 32];
    word.copy_from_slice(&ret[..32]);
    Some(word)
}

/// The `eth_call` object for `balanceOf(member)` on the SBT contract: `{to, data}`.
fn sbt_balance_of_call(addr: &str) -> serde_json::Value {
    let calldata = encode_address_calldata(sbt_balance_of_selector(), addr);
    serde_json::json!({
        "to": citrate_member_sbt(),
        "data": format!("0x{}", hex::encode(calldata)),
    })
}

/// **The real grant-status read.** Read, on the live 40204 RPC via `eth_call`:
/// - `MembershipStakeVault.attributedStake(member)` → wei,
/// - `MembershipStakeVault.attributedShares(member)` → wei,
/// - `CitrateMemberSBT.balanceOf(member)` → `has_sbt = (balance == 1)`,
/// - `ValidatorRegistry.pubkeyOfStaker(member)` → `has_validator`, and when set,
///   `ValidatorRegistry.stakeOf(pubkey)` → `bonded_stake_wei`.
///
/// WHY BOTH STAKE READS. Before ADR 2026-07-27 the grant staked into the vault, so
/// `attributedStake` was the member's principal. Under the bond-fund model the
/// treasury funds the member's EOA and the member self-bonds, so the principal
/// lives in the ValidatorRegistry and the vault reads 0 FOREVER. Reading only the
/// vault made a correctly-bonded validator display 0 stake and never settle its
/// grant leg — working, but indistinguishable from broken. Both are read so members
/// granted under EITHER model report honestly; the caller settles on either.
///
/// Rule 1: every value comes from chain, not a sim; a fresh/never-granted member
/// honestly reads 0 / 0 / false. `rpc` is injected so tests script a mock transport;
/// production wires [`crate::rpc::RpcClient::citrate`]. Decodes refuse to truncate a
/// value beyond u128 (never a wrong, silently-truncated stake).
pub fn read_grant_status<T: crate::rpc::RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    member_address: &str,
) -> Result<GrantStatus, GrantStatusError> {
    let addr = validate_address(member_address)?;
    // L0-WP28a: every read below targets an r1007 contract. With no vault in the book there is
    // nothing to read, and an empty `to` must never reach the node.
    if membership_stake_vault().is_empty() {
        return Err(GrantStatusError::NotOnNetwork);
    }

    let stake_ret = rpc
        .eth_call(attributed_stake_call(&addr))
        .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
    let attributed_stake = decode_u128(&stake_ret).map_err(GrantStatusError::Decode)?;

    let principal_ret = rpc
        .eth_call(attributed_principal_call(&addr))
        .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
    let attributed_principal = decode_u128(&principal_ret).map_err(GrantStatusError::Decode)?;

    let sbt_ret = rpc
        .eth_call(sbt_balance_of_call(&addr))
        .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
    let sbt_balance = decode_u128(&sbt_ret).map_err(GrantStatusError::Decode)?;

    // The member's bond escrow. CREATE2-deterministic, so this answers even for a
    // member who has never been granted — which is exactly why the address alone is
    // not evidence of anything and `bond_deployed` is read separately.
    let bond_ret = rpc
        .eth_call(bond_of_call(&addr))
        .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
    let bond_word = decode_word32(&bond_ret).ok_or_else(|| {
        GrantStatusError::Decode(format!(
            "short bondOf return ({} bytes, need 32)",
            bond_ret.len()
        ))
    })?;
    let bond_address = format!("0x{}", hex::encode(&bond_word[12..32]));

    // Bond getters. An `eth_call` to an address with NO CODE returns empty, so a
    // short return here means "not deployed yet" rather than a decode fault — the
    // honest reading for a member whose grant has not landed. Every downstream
    // field then reports its fail-closed value (locked, unverified, no validator).
    let unlock_ret = rpc
        .eth_call(bond_nullary_call(&bond_address, unlock_block_selector()))
        .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
    let bond_deployed = unlock_ret.len() >= 32;

    let (unlock_block, bond_unlocked, is_kyc_verified) = if bond_deployed {
        let unlock = decode_u128(&unlock_ret).map_err(GrantStatusError::Decode)?;
        let unlocked_ret = rpc
            .eth_call(bond_nullary_call(&bond_address, is_unlocked_selector()))
            .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
        let kyc_ret = rpc
            .eth_call(bond_nullary_call(&bond_address, is_kyc_verified_selector()))
            .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
        (
            Some(unlock as u64),
            // Carried as read: an undecodable value is None (unread), never "locked" (chain#331).
            decode_u128(&unlocked_ret).ok().map(|v| v == 1),
            decode_u128(&kyc_ret).map(|v| v == 1).unwrap_or(false),
        )
    } else {
        (None, None, false)
    };
    // The legacy flag (describeBond, withdrawal eligibility) keeps its fail-closed "locked" reading.
    let is_unlocked = bond_unlocked.unwrap_or(false);

    // ValidatorRegistry: the STAKER's pubkey binding, then its bonded principal.
    //
    // The staker is the member's BOND CLONE, not the member — reading
    // `pubkeyOfStaker(member)` returns zero forever under M-2 and would report a
    // fully-activated validator as having none. Skipped entirely when the bond does
    // not exist: `pubkeyOfStaker` on a codeless address is meaningless rather than
    // an honest zero, and so is `stakeOf(0)`.
    let (has_validator, bonded_stake) = if bond_deployed {
        let pubkey_ret = rpc
            .eth_call(pubkey_of_staker_call(&bond_address))
            .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
        let pubkey_word = decode_word32(&pubkey_ret).ok_or_else(|| {
            GrantStatusError::Decode(format!(
                "short pubkeyOfStaker return ({} bytes, need 32)",
                pubkey_ret.len()
            ))
        })?;
        let has = pubkey_word.iter().any(|b| *b != 0);
        let staked = if has {
            let bonded_ret = rpc
                .eth_call(stake_of_call(&pubkey_word))
                .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
            decode_u128(&bonded_ret).map_err(GrantStatusError::Decode)?
        } else {
            0
        };
        (has, staked)
    } else {
        (false, 0)
    };

    // `MemberBond.activated()` and (C1-V5) `MemberBond.pubkey()`, read last and independently: a
    // failed read is None (unread), never false or a zero key, and the reads above still stand.
    // Both outlive an exit, unlike pubkeyOfStaker.
    let (bond_activated, bond_pubkey) = if bond_deployed {
        let activated = rpc
            .eth_call(bond_nullary_call(&bond_address, activated_selector()))
            .ok()
            .and_then(|r| decode_u128(&r).ok())
            .map(|v| v == 1);
        let pubkey = rpc
            .eth_call(bond_nullary_call(&bond_address, bond_pubkey_selector()))
            .ok()
            .and_then(|r| decode_word32(&r))
            .filter(|w| w.iter().any(|b| *b != 0))
            .map(|w| format!("0x{}", hex::encode(w)));
        (activated, pubkey)
    } else {
        (None, None)
    };

    // The requirement the stake is judged against, read LAST and independently: a failed or zero
    // read is None (unread), so the store fails closed, and the reads above still stand.
    let stake_requirement_wei = rpc
        .eth_call(stake_requirement_call())
        .ok()
        .and_then(|r| decode_u128(&r).ok())
        .filter(|v| *v > 0)
        .map(|v| v.to_string());

    Ok(GrantStatus {
        attributed_stake_wei: attributed_stake.to_string(),
        attributed_principal_wei: attributed_principal.to_string(),
        has_sbt: sbt_balance == 1,
        bond_address,
        bond_deployed,
        bonded_stake_wei: bonded_stake.to_string(),
        has_validator,
        unlock_block,
        is_unlocked,
        is_kyc_verified,
        bond_activated,
        bond_pubkey,
        bond_unlocked,
        stake_requirement_wei,
    })
}

/// Whether the membership grant is on chain: the member holds the SBT and their attributed stake
/// meets `VALIDATOR_STAKE_REQUIREMENT()` as read. The same rule as the app's `isGrantOnChain`
/// (`src/shell/grantReads.ts`): an unread, zero or unparsable value is no grant (fail closed).
pub fn grant_on_chain(g: &GrantStatus) -> bool {
    if !g.has_sbt {
        return false;
    }
    let Ok(staked) = g.attributed_stake_wei.parse::<u128>() else {
        return false;
    };
    let Some(Ok(required)) = g.stake_requirement_wei.as_deref().map(str::parse::<u128>) else {
        return false;
    };
    required > 0 && staked >= required
}

/// #1892 hardening: whether a node mining to `coinbase` may produce blocks, given the grant status
/// of the member that bond belongs to. The coinbase must be that member's deployed bond (the
/// registry's staker, see `node::resolve_coinbase`), and the bond must have stake in the validator
/// registry or carry the member's grant: the condition the app arms on (`src/shell/store.ts`,
/// bonded, or `hasGrant`). Read by the mining gate, so the app and the background service decide
/// alike.
pub fn may_produce(g: &GrantStatus, coinbase: &str) -> bool {
    if !g.bond_deployed || !g.bond_address.eq_ignore_ascii_case(coinbase) {
        return false;
    }
    let bonded = g.bonded_stake_wei.parse::<u128>().is_ok_and(|v| v > 0);
    bonded || grant_on_chain(g)
}

/// #1892 hardening: read whether a node mining to `coinbase` may produce blocks. `MemberBond.member()`
/// on the coinbase names the member (a coinbase with no code, or one naming no member, is not a
/// member's bond: `Ok(false)`); that member's grant status is read and judged by [`may_produce`],
/// which also checks the member's `bondOf` is this coinbase. Any failed read is an `Err`, which the
/// gate treats as a hold (never a verdict either way).
///
/// Data source (Rule 7): `eth_call`s on the public 40204 RPC (the mining gate's `public`
/// transport, `HttpTransport::citrate()`): `MemberBond.member()` at the coinbase, then
/// [`read_grant_status`]'s reads for that member (MembershipStakeVault, CitrateMemberSBT,
/// MemberBond, ValidatorRegistry, all from the 40204 address book). Read-only, no key material.
pub fn read_producer_eligibility<T: crate::rpc::RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    coinbase: &str,
) -> Result<bool, GrantStatusError> {
    let coinbase = validate_address(coinbase)?;
    let member_ret = rpc
        .eth_call(bond_nullary_call(&coinbase, member_selector()))
        .map_err(|e| GrantStatusError::Rpc(e.to_string()))?;
    // Empty: no code at the coinbase (a wallet, not a bond).
    let Some(word) = decode_word32(&member_ret) else {
        return Ok(false);
    };
    if word[..12].iter().any(|b| *b != 0) || word[12..].iter().all(|b| *b == 0) {
        return Ok(false);
    }
    let member = format!("0x{}", hex::encode(&word[12..32]));
    let g = read_grant_status(rpc, &member)?;
    Ok(may_produce(&g, &coinbase))
}

/// `membership_grant_status` command — read the member's REAL on-chain grant status
/// from the live 40204 RPC and return the decoded [`GrantStatus`]. A PURE READ:
/// @rule8 / Rule 3 — no signing, no custody, no key material. `member_address` is
/// the AA smart-wallet the grant targets (the OIDC `wallet_address` claim), NOT the
/// custody EOA. A malformed address fails closed before any node call.
/// ASYNC + `spawn_blocking` — this MUST NOT run on the main thread.
///
/// `read_grant_status` makes up to TWELVE sequential blocking `eth_call`s to the public
/// 40204 RPC (stake, principal, SBT, bond, unlock, unlocked, KYC, pubkeyOfStaker, bonded,
/// MemberBond.activated, MemberBond.pubkey, VALIDATOR_STAKE_REQUIREMENT).
/// At the measured ~240 ms per round trip that is ~2.4 s of work — and `refreshNode`
/// polls it every 2 s while the member is not yet bonded, i.e. throughout onboarding.
///
/// As a synchronous `#[tauri::command]` Tauri ran it ON THE MAIN THREAD, so the next
/// poll began before the previous returned and the event loop never got to process
/// input: the window rendered but did not respond to clicks (observed 2026-08-05 on
/// a syncing node). Moving the blocking work to the runtime's blocking pool keeps the
/// UI thread free; the reads themselves are unchanged, so the honesty guarantees in
/// `read_grant_status` still hold.
#[tauri::command]
pub async fn membership_grant_status(
    member_address: String,
) -> std::result::Result<GrantStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let rpc = crate::rpc::RpcClient::citrate();
        read_grant_status(&rpc, &member_address).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("grant-status: background read failed: {e}"))?
}

#[cfg(test)]
mod tests {
    include!("grant_status_tests.rs");
}
