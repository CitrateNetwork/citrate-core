//! L0-WP28a: the node grant read on a TOK1B network.
//!
//! On TOK1B the node grant is a bond inside `NodeGrantPool`, keyed by the member's `MemberSBTv2`
//! token id. Granted SALT never leaves the pool and is never the member's spendable balance
//! (citrate-chain `contracts/src/econ/NodeGrantPool.sol`). The r1007 read in
//! `crate::grant_status` (MembershipStakeVault, CitrateMemberSBT, MemberBond) has no contract to
//! read on such a network.
//!
//! Data source (Rule 7), all `eth_call` on the app's chain RPC (`RpcClient::citrate`). The only
//! pinned address is the membership contract the active network profile already names
//! (`starkMembership.mintContract`, `MemberSBTv2`). The pool is found through the chain's own
//! sealed wiring, so no second pin can drift at a reroll:
//!   1. `MemberSBTv2.slasher()` is the `ValidatorRegistryV2` (immutable in the token contract);
//!   2. `ValidatorRegistryV2.grantPool()` is the `NodeGrantPool` (bound once);
//!   3. `NodeGrantPool.eligibility()` must be that same `MemberSBTv2`, or the read is refused;
//!   4. `MemberSBTv2.memberOf(account)` gives `(tokenId, status, until)`;
//!   5. `NodeGrantPool.bondRequirement()` gives the grant size in wei;
//!   6. `NodeGrantPool.bondOf(tokenId)` gives `(status, owner, granted, the owner's own stake,
//!      unbondAt)`, read only when the account holds a token;
//!   7. `NodeGrantPool.stakeOf(tokenId)` gives the staked figure (granted plus self stake of an
//!      ACTIVE bond, zero otherwise; the registry's weight input), read after the bond
//!      (UI-RECONCILE-066). A failed read leaves it unread, never zero.
//!
//! `account` is the member's post-quantum account (`pq_call_account`), which holds the
//! membership token: not the wallet key and not the identity's `wallet_address` claim.
//!
//! This read arms nothing. It is not folded into the r1007 `hasGrant` / `bondedStake` state that
//! the block-production paths consult; see `crate::mining_gate::network_hold`.

use crate::agent_sbt::decode_u128;

/// `keccak256("memberOf(address)")[..4]`. Pinned; the drift test recomputes it.
const MEMBER_OF_SELECTOR: [u8; 4] = [0x3b, 0x4c, 0x98, 0x91];
/// `keccak256("bondOf(uint256)")[..4]`. Pinned; drift-tested.
const BOND_OF_SELECTOR: [u8; 4] = [0xc6, 0x0d, 0xf2, 0x58];
/// `keccak256("bondRequirement()")[..4]`. Pinned; drift-tested.
const BOND_REQUIREMENT_SELECTOR: [u8; 4] = [0xf0, 0x27, 0x3d, 0x0d];
/// `keccak256("slasher()")[..4]` (MemberSBTv2: the validator registry). Pinned; drift-tested.
const SLASHER_SELECTOR: [u8; 4] = [0xb1, 0x34, 0x42, 0x71];
/// `keccak256("grantPool()")[..4]` (ValidatorRegistryV2). Pinned; drift-tested.
const GRANT_POOL_SELECTOR: [u8; 4] = [0x3f, 0x64, 0x0c, 0x72];
/// `keccak256("eligibility()")[..4]` (NodeGrantPool: its membership contract). Pinned; drift-tested.
const ELIGIBILITY_SELECTOR: [u8; 4] = [0x0d, 0xc1, 0x40, 0x00];
/// `keccak256("stakeOf(uint256)")[..4]` (NodeGrantPool, `IValidatorStake`). Pinned; drift-tested.
const STAKE_OF_SELECTOR: [u8; 4] = [0x24, 0xa6, 0x65, 0x39];

/// Shown when the active network profile names no `MemberSBTv2` (an r1007 profile): there is no
/// node grant pool to look for. Nothing is read.
pub(crate) const NOT_ON_NETWORK: &str =
    "This network has no node grant pool in this version, so there is no node grant to read.";

/// Why the read failed. The text is shown to the member as is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NodeGrantError {
    BadAddress(String),
    Rpc(String),
    Decode(String),
}

impl std::fmt::Display for NodeGrantError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NodeGrantError::BadAddress(a) => write!(f, "node grant: not an account address: {a}"),
            NodeGrantError::Rpc(m) => write!(f, "node grant: the network read failed: {m}"),
            NodeGrantError::Decode(m) => write!(
                f,
                "node grant: the contract's answer was not understood: {m}"
            ),
        }
    }
}

/// `NodeGrantPool.Status`, in the contract's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BondStatus {
    None,
    Active,
    Unbonding,
    Exited,
    Suspended,
}

impl BondStatus {
    fn from_word(v: u128) -> Result<Self, NodeGrantError> {
        Ok(match v {
            0 => BondStatus::None,
            1 => BondStatus::Active,
            2 => BondStatus::Unbonding,
            3 => BondStatus::Exited,
            4 => BondStatus::Suspended,
            other => {
                return Err(NodeGrantError::Decode(format!(
                    "bond status {other} is not one this version knows"
                )))
            }
        })
    }
}

/// What the Wallet and Node pages show. Wei as decimal strings (beyond JS number range).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeGrantStatus {
    /// False when the active network names no membership contract: nothing was read.
    pub available: bool,
    /// Why not, in words, when `available` is false.
    pub reason: Option<String>,
    /// The pool that was read (lowercase 0x), when available.
    pub pool: Option<String>,
    /// The account's MemberSBTv2 token id (decimal); `None` when it holds no membership token.
    pub token_id: Option<String>,
    /// `MemberSBTv2.Status` of that token: 0 none, 1 active, 2 suspended, 3 lapsed.
    pub member_status: u8,
    /// The bond's state in the pool. `none` when there is no token or no grant.
    pub bond_status: BondStatus,
    /// SALT granted into the bond, in wei. Held by the pool, never spendable.
    pub granted_wei: String,
    /// The member's own stake in the bond, in wei.
    pub own_stake_wei: String,
    /// Unix seconds when an unbonding bond may be withdrawn; 0 when not unbonding.
    pub unbond_at: u64,
    /// The bond's owner account, when a bond exists.
    pub bond_owner: Option<String>,
    /// `NodeGrantPool.bondRequirement()` in wei: the grant size, read, never held in the app.
    pub bond_requirement_wei: String,
    /// UI-RECONCILE-066: `NodeGrantPool.stakeOf(tokenId)` in wei, the staked figure on TOK1B (the
    /// Wallet and overview "Staked" read it). `None` when there is no token or the read failed:
    /// unknown is not zero.
    #[serde(default)]
    pub stake_wei: Option<String>,
}

impl NodeGrantStatus {
    fn not_on_network() -> Self {
        NodeGrantStatus {
            available: false,
            reason: Some(NOT_ON_NETWORK.to_string()),
            pool: None,
            token_id: None,
            member_status: 0,
            bond_status: BondStatus::None,
            granted_wei: "0".into(),
            own_stake_wei: "0".into(),
            unbond_at: 0,
            bond_owner: None,
            bond_requirement_wei: "0".into(),
            stake_wei: None,
        }
    }
}

fn validate_address(addr: &str) -> Result<String, NodeGrantError> {
    let stripped = addr.strip_prefix("0x").unwrap_or(addr);
    if stripped.len() != 40 || !stripped.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(NodeGrantError::BadAddress(addr.to_string()));
    }
    Ok(stripped.to_ascii_lowercase())
}

fn call(to: &str, selector: [u8; 4], word: Option<[u8; 32]>) -> serde_json::Value {
    let mut data = selector.to_vec();
    if let Some(w) = word {
        data.extend_from_slice(&w);
    }
    serde_json::json!({ "to": to, "data": format!("0x{}", hex::encode(data)) })
}

/// The `i`th 32-byte word of a return that must hold at least `need` words. A shorter return (an
/// address with no code answers empty) is an error, never read as zero.
fn words<'a>(ret: &'a [u8], need: usize, what: &str) -> Result<Vec<&'a [u8]>, NodeGrantError> {
    if ret.len() < need * 32 {
        return Err(NodeGrantError::Decode(format!(
            "{what} answered {} bytes, {} expected (is the contract at this address?)",
            ret.len(),
            need * 32
        )));
    }
    Ok(ret.chunks(32).take(need).collect())
}

fn u128_word(w: &[u8], what: &str) -> Result<u128, NodeGrantError> {
    decode_u128(w).map_err(|e| NodeGrantError::Decode(format!("{what}: {e}")))
}

fn address_word(w: &[u8]) -> Option<String> {
    let a = &w[12..32];
    if a.iter().all(|&b| b == 0) {
        None
    } else {
        Some(format!("0x{}", hex::encode(a)))
    }
}

/// One address-returning getter: a non-zero address, or an error naming what was asked.
fn address_of<T: crate::rpc::RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    to: &str,
    selector: [u8; 4],
    what: &str,
) -> Result<String, NodeGrantError> {
    let ret = rpc
        .eth_call(call(to, selector, None))
        .map_err(|e| NodeGrantError::Rpc(e.to_string()))?;
    address_word(words(&ret, 1, what)?[0])
        .ok_or_else(|| NodeGrantError::Decode(format!("{what} is the zero address")))
}

/// Read the node grant of `account`. `member_sbt` is the active profile's `MemberSBTv2`; with
/// none, nothing is read and the answer says so. The pool is found through the token's validator
/// registry and must name the token back. Any failed, short or mismatched read is an error: an
/// unknown grant is never shown as none.
pub(crate) fn read_node_grant<T: crate::rpc::RpcTransport>(
    rpc: &crate::rpc::RpcClient<T>,
    member_sbt: Option<&str>,
    account: &str,
) -> Result<NodeGrantStatus, NodeGrantError> {
    let account = validate_address(account)?;
    let Some(sbt) = member_sbt else {
        return Ok(NodeGrantStatus::not_on_network());
    };
    let sbt = format!("0x{}", validate_address(sbt)?);
    let eth_call = |c: serde_json::Value| {
        rpc.eth_call(c)
            .map_err(|e| NodeGrantError::Rpc(e.to_string()))
    };

    let registry = address_of(rpc, &sbt, SLASHER_SELECTOR, "MemberSBTv2.slasher")?;
    let pool = address_of(
        rpc,
        &registry,
        GRANT_POOL_SELECTOR,
        "ValidatorRegistryV2.grantPool",
    )?;
    let names = address_of(
        rpc,
        &pool,
        ELIGIBILITY_SELECTOR,
        "NodeGrantPool.eligibility",
    )?;
    if names != sbt {
        return Err(NodeGrantError::Decode(format!(
            "the node grant pool {pool} names membership contract {names}, not {sbt}"
        )));
    }

    let mut account_word = [0u8; 32];
    let raw = hex::decode(&account).map_err(|e| NodeGrantError::BadAddress(e.to_string()))?;
    account_word[12..32].copy_from_slice(&raw);
    let ret = eth_call(call(&sbt, MEMBER_OF_SELECTOR, Some(account_word)))?;
    let m = words(&ret, 3, "MemberSBTv2.memberOf")?;
    let token_id = u128_word(m[0], "token id")?;
    let member_status = u8::try_from(u128_word(m[1], "member status")?)
        .map_err(|_| NodeGrantError::Decode("member status out of range".into()))?;

    let ret = eth_call(call(&pool, BOND_REQUIREMENT_SELECTOR, None))?;
    let requirement = u128_word(
        words(&ret, 1, "NodeGrantPool.bondRequirement")?[0],
        "bond requirement",
    )?;

    let mut status = NodeGrantStatus {
        available: true,
        reason: None,
        pool: Some(pool.clone()),
        token_id: None,
        member_status,
        bond_status: BondStatus::None,
        granted_wei: "0".into(),
        own_stake_wei: "0".into(),
        unbond_at: 0,
        bond_owner: None,
        bond_requirement_wei: requirement.to_string(),
        stake_wei: None,
    };
    // Token id 0 is "no membership token" (ids start at 1): there is no bond to look up.
    if token_id == 0 {
        return Ok(status);
    }
    status.token_id = Some(token_id.to_string());

    let mut id_word = [0u8; 32];
    id_word[16..32].copy_from_slice(&token_id.to_be_bytes());
    let ret = eth_call(call(&pool, BOND_OF_SELECTOR, Some(id_word)))?;
    let b = words(&ret, 5, "NodeGrantPool.bondOf")?;
    status.bond_status = BondStatus::from_word(u128_word(b[0], "bond status")?)?;
    status.bond_owner = address_word(b[1]);
    status.granted_wei = u128_word(b[2], "granted")?.to_string();
    status.own_stake_wei = u128_word(b[3], "own stake")?.to_string();
    status.unbond_at = u64::try_from(u128_word(b[4], "unbond time")?)
        .map_err(|_| NodeGrantError::Decode("unbond time out of range".into()))?;
    // The staked figure: a failed or short read leaves it unread (the bond above stands).
    status.stake_wei = eth_call(call(&pool, STAKE_OF_SELECTOR, Some(id_word)))
        .ok()
        .and_then(|ret| {
            words(&ret, 1, "NodeGrantPool.stakeOf")
                .ok()
                .and_then(|w| u128_word(w[0], "stake").ok())
        })
        .map(|v| v.to_string());
    Ok(status)
}

/// **membership_node_grant_status**: the node grant of the member's account on a network whose
/// grant is a `NodeGrantPool` bond (TOK1B).
/// Data source: the active network profile's `starkMembership.mintContract` (`MemberSBTv2`) and
/// the app's chain RPC (`eth_call` of `slasher`, `grantPool`, `eligibility`, `memberOf`,
/// `bondRequirement`, `bondOf`, `stakeOf`). Read only; arms nothing.
#[tauri::command]
pub async fn membership_node_grant_status(account: String) -> Result<NodeGrantStatus, String> {
    crate::blocking::off_main(move || {
        let profile = crate::network_profile::active().map_err(|e| e.to_string())?;
        let sbt = profile
            .stark_membership
            .as_ref()
            .map(|m| m.mint_contract.as_str());
        let rpc = crate::rpc::RpcClient::citrate();
        read_node_grant(&rpc, sbt, &account).map_err(|e| e.to_string())
    })
    .await
}

#[cfg(test)]
mod tests {
    include!("node_grant_tests.rs");
}
