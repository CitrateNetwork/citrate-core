// BC-1.3 — the REAL on-chain grant-status read that S5 (grant + stake ceremony)
// settles from. @rule8 · T1 money-path surface (it decides whether the membership
// grant is genuinely on-chain).
//
// Load-bearing properties, all grounded (Rule 1 — no fabricated settlement):
//   * The pinned selectors are the REAL keccak of their signatures (Rule 11 drift
//     tripwires) — a drift would read the wrong function and mis-settle S5.
//   * `read_grant_status` reads attributedStake(member) + attributedShares(member)
//     on the MembershipStakeVault and balanceOf(member) on the CitrateMemberSBT,
//     decoding the real uint256s. A granted member reads >= the requirement + sbt=1;
//     a fresh/never-granted member honestly reads 0 / 0 / false.
//   * A value beyond u128 is REFUSED (never truncated).
//
// The mock RPC transport mirrors staking_tests / earnings_tests (a TEST transport,
// never the default — Rule 1).
use super::*;
use crate::rpc::{RpcClient, RpcError, RpcTransport};
use serde_json::Value as JsonValue;
use std::cell::RefCell;
use std::collections::VecDeque;

// ---------------------------------------------------------------------------
// A scripted mock RPC transport (mirrors staking_tests).
// ---------------------------------------------------------------------------
struct MockRpc {
    requests: RefCell<Vec<JsonValue>>,
    responses: RefCell<VecDeque<JsonValue>>,
}
impl MockRpc {
    fn new(responses: Vec<JsonValue>) -> Self {
        MockRpc {
            requests: RefCell::new(Vec::new()),
            responses: RefCell::new(responses.into_iter().collect()),
        }
    }
    fn requests(&self) -> Vec<JsonValue> {
        self.requests.borrow().clone()
    }
}
impl RpcTransport for MockRpc {
    fn call(&self, body: JsonValue) -> std::result::Result<JsonValue, RpcError> {
        self.requests.borrow_mut().push(body.clone());
        self.responses
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| RpcError::Transport("mock: no scripted response".into()))
    }
}
fn ok(result: JsonValue) -> JsonValue {
    serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": result })
}

/// A 32-byte `uint256` ABI word for `n`, as a `0x`-hex string.
fn uint256_hex(n: u128) -> String {
    let mut word = [0u8; 32];
    word[16..32].copy_from_slice(&n.to_be_bytes());
    format!("0x{}", hex::encode(word))
}

/// An `eth_getBalance` return — a bare `0x`-hex QUANTITY (not a 32-byte word), the
/// shape `RpcClient::get_balance` parses. `read_grant_status` reads the member's
/// native balance LAST, so every scripted response list ends with one of these.
fn hex_quantity(n: u128) -> String {
    format!("0x{n:x}")
}

/// Independent Keccak-256 selector derivation (dev-only `sha3`) — proves the pinned
/// production constants are correct.
fn derive_selector(sig: &str) -> [u8; 4] {
    use sha3::{Digest, Keccak256};
    let h = Keccak256::digest(sig.as_bytes());
    [h[0], h[1], h[2], h[3]]
}

/// The r1007 book as 0.5.x embedded it (src/fl/fixtures/r1007-book.json). The shipped TOK1B book
/// pins no MembershipStakeVault, and `read_grant_status` refuses to read on such a book
/// (L0-WP28a), so the r1007 reads below run on this thread under the r1007 book. Dropping the
/// guard restores the shipped book.
struct R1007Book;
impl R1007Book {
    fn set() -> Self {
        crate::addresses::set_thread_test_book(include_str!("../../src/fl/fixtures/r1007-book.json"))
            .expect("the r1007 book fixture loads");
        R1007Book
    }
}
impl Drop for R1007Book {
    fn drop(&mut self) {
        crate::addresses::clear_thread_test_book();
    }
}

/// L0-WP28a: on a book with no MembershipStakeVault (the shipped TOK1B book) the r1007 grant
/// read sends nothing and says the grant is not on this network. Before, it sent `eth_call` with
/// `"to": ""` and surfaced the node's "Invalid 'to' address".
#[test]
fn on_a_book_without_the_vault_the_r1007_read_sends_nothing_and_says_so() {
    assert_eq!(membership_stake_vault(), "", "the shipped book is TOK1B");
    let rpc = RpcClient::with_transport(MockRpc::new(vec![]));
    let err = read_grant_status(&rpc, MEMBER_ADDR).expect_err("refused");
    assert_eq!(err, GrantStatusError::NotOnNetwork);
    assert_eq!(
        err.to_string(),
        "grant-status: this network has no membership stake vault; its node grant is read from the node grant pool"
    );
    assert!(rpc.transport().requests().is_empty(), "no call may be sent to an empty address");
}

const MEMBER_ADDR: &str = "0x9858effd232b4033e47d90003d41ec34ecaeda94";

/// What the mocked `VALIDATOR_STAKE_REQUIREMENT()` read returns in these fixtures, and so the
/// stake a granted member's fixture holds. Fixture data only: the app reads the requirement from
/// the vault on every grant-status read and never holds it (TOK1B X8, SALT SUPPLY SCALE).
const WEI_PER_SALT: u128 = 1_000_000_000_000_000_000;
/// Today's r1007 requirement in SALT, as a fixture (the TOK1B genesis divides it by 1,000).
const R1007_REQUIREMENT_SALT: u128 = 32_000;
/// The fixture requirement at `1 / scale_divisor` of today's chain, in wei.
const fn requirement_wei(scale_divisor: u128) -> u128 {
    R1007_REQUIREMENT_SALT * WEI_PER_SALT / scale_divisor
}
const REQUIREMENT_WEI: u128 = requirement_wei(1);

/// The member's `MemberBond` escrow (M-2). A DISTINCT address from `MEMBER_ADDR`
/// on purpose: these tests exist to prove the registry's staker is the CLONE, and
/// a read accidentally pointed at the member would pass unnoticed if the two
/// values were the same.
const BOND_ADDR: &str = "0x00000000000000000000000000000000000b0d1e";
/// `bondOf`'s 32-byte return word: the address left-padded to a full word.
const BOND_WORD: &str = "0x00000000000000000000000000000000000000000000000000000000000b0d1e";

// ===========================================================================
// Canonical address + selector pins (Rule 11 tripwires)
// ===========================================================================

/// The vault address MUST be the canonical 40204.json value. A paste error here
/// would read grant state from the wrong contract (@rule8 — a mis-settled S5).
///
/// Updated for the 2026-09-07 re-roll (was `0x04c32967…`, and `0x61e324cf…`
/// before that). MembershipStakeVault is deployed with plain CREATE, so its
/// address is deployer-nonce-derived and MOVES on every re-roll — unlike the
/// CREATE2 contracts in this book, which reproduced byte-identically. This
/// tripwire firing on a re-roll is it working: update it from
/// `contracts/addresses/40204.json`, never from a runbook's projection (the
/// 2026-08-04 orchestrator projected `0x61E324cF…` and was wrong, because the
/// dry-run's deploy ORDER differed from the real one).
///
/// Re-earned 2026-09-09: taken from the address book synced at `2d88191`, and
/// confirmed against the live chain — `eth_getCode` on this address is non-empty
/// (220 bytes) while the previous pin `0x04c32967…` returns `0x`.
///
/// Re-earned 2026-09-30 for the fresh-keys reroll (genesis 0x0f2b567f…): DGX core-pin harvest (federation#253), live eth_getCode non-empty (vault = the ERC1967 PROXY, 109 bytes; its implementation slot reads 0x72035977…).
///
/// Re-earned 2026-10-06 for the r1005 reroll (genesis 0x1dcfc490…, chain 2979a157): DGX core-pin, book via sync-addresses.py --rpc, live eth_getCode non-empty (vault = the ERC1967 PROXY, 109 bytes; implementation slot 0x72035977…); `0x` at the previous pin.
/// Re-earned 2026-10-27 for r1006 (genesis 0xa3651a27…, node chain 9a32147e): the canonical r1006 book (citrate-chain contracts/addresses/r1006/40204.json at a857443e, sha256 724e3843…), every contract in block 0; book via sync-addresses.py without --rpc (no public r1006 RPC until the cutover), so not yet confirmed with a live eth_getCode.
/// TOK1B reroll (genesis-2026-12, 2026-12-11): the TOK1B block 0 has no MembershipStakeVault
/// (an r1007 contract), so the canonical book names none and the accessor reads empty: every grant
/// read fails closed on it.
#[test]
fn membership_stake_vault_is_the_canonical_40204_value() {
    assert_eq!(membership_stake_vault(), "");
}

/// The SBT address MUST be the canonical 40204.json value.
///
/// Updated for the 2026-09-07 re-roll (was `0xad826d04…`, and `0x4ce39f89…`
/// before that) — plain CREATE, so nonce-derived and it moves on every re-roll.
/// See the vault pin above.
///
/// Re-earned 2026-09-09: address book at `2d88191`; live `eth_getCode` is 20,440
/// bytes here, `0x` at the previous pin.
///
/// Re-earned 2026-09-30 for the fresh-keys reroll (genesis 0x0f2b567f…): DGX core-pin harvest (federation#253), live eth_getCode non-empty (10,219 bytes).
///
/// Re-earned 2026-10-06 for the r1005 reroll (genesis 0x1dcfc490…, chain 2979a157): DGX core-pin, book via sync-addresses.py --rpc, live eth_getCode non-empty (10,219 bytes); `0x` at the previous pin.
/// Re-earned 2026-10-27 for r1006 (genesis 0xa3651a27…, node chain 9a32147e): the canonical r1006 book (citrate-chain contracts/addresses/r1006/40204.json at a857443e, sha256 724e3843…), every contract in block 0; book via sync-addresses.py without --rpc (no public r1006 RPC until the cutover), so not yet confirmed with a live eth_getCode.
/// TOK1B reroll (genesis-2026-12): membership is MemberSBTv2 (STARK mode); the TOK1B block 0 has
/// no CitrateMemberSBT, so the accessor reads empty.
#[test]
fn citrate_member_sbt_is_the_canonical_40204_value() {
    assert_eq!(citrate_member_sbt(), "");
}

/// The pinned `attributedStake(address)` selector is the REAL keccak of the
/// signature (Rule 11 drift tripwire).
#[test]
fn attributed_stake_selector_is_keccak_of_signature() {
    assert_eq!(
        attributed_stake_selector(),
        derive_selector("attributedStake(address)")
    );
}

/// The pinned `attributedPrincipal(address)` selector is the REAL keccak of the
/// signature (Rule 11 drift tripwire).
///
/// M-2 replaced `attributedShares` with this. The old selector would hit a
/// function the vault no longer has and return empty — a drift that reads as
/// "0 shares" rather than as an error.
#[test]
fn attributed_principal_selector_is_keccak_of_signature() {
    assert_eq!(
        attributed_principal_selector(),
        derive_selector("attributedPrincipal(address)")
    );
}

/// The pinned M-2 bond selectors are the REAL keccaks of their signatures (Rule 11
/// drift tripwires). A drift here silently mis-reports the LOCK or the KYC gate on
/// a T1 money surface.
#[test]
fn bond_selectors_are_keccak_of_signatures() {
    assert_eq!(bond_of_selector(), derive_selector("bondOf(address)"));
    assert_eq!(unlock_block_selector(), derive_selector("unlockBlock()"));
    assert_eq!(is_unlocked_selector(), derive_selector("isUnlocked()"));
    assert_eq!(is_kyc_verified_selector(), derive_selector("isKycVerified()"));
    assert_eq!(activated_selector(), derive_selector("activated()"));
}

/// The pinned `VALIDATOR_STAKE_REQUIREMENT()` selector is the REAL keccak of the
/// signature (Rule 11 drift tripwire).
#[test]
fn validator_stake_requirement_selector_is_keccak_of_signature() {
    assert_eq!(
        validator_stake_requirement_selector(),
        derive_selector("VALIDATOR_STAKE_REQUIREMENT()")
    );
}

/// The pinned `balanceOf(address)` selector (reused for the SBT read) is the REAL
/// keccak of the signature AND the canonical ERC value 0x70a08231.
#[test]
fn sbt_balance_of_selector_is_keccak_of_signature() {
    assert_eq!(
        sbt_balance_of_selector(),
        derive_selector("balanceOf(address)")
    );
    assert_eq!(
        format!("0x{}", hex::encode(sbt_balance_of_selector())),
        "0x70a08231"
    );
}

// ===========================================================================
// Address validation + calldata targeting
// ===========================================================================

#[test]
fn validate_address_canonicalizes_and_rejects_malformed() {
    assert_eq!(
        validate_address("0x9858EFFD232B4033E47D90003D41EC34ECAEDA94").unwrap(),
        MEMBER_ADDR,
        "canonical lowercased 0x form"
    );
    assert!(validate_address("0x1234").is_err(), "too short");
    assert!(validate_address("notanaddr").is_err(), "no 0x / not hex");
}

#[test]
fn attributed_stake_call_targets_the_vault_with_the_member_in_calldata() {
    let call = attributed_stake_call(MEMBER_ADDR);
    assert_eq!(
        call["to"].as_str().unwrap().to_ascii_lowercase(),
        membership_stake_vault(),
        "the attributedStake read targets the vault"
    );
    let data = call["data"].as_str().unwrap();
    assert!(
        data.to_ascii_lowercase().contains(&MEMBER_ADDR[2..]),
        "member address in the calldata: {data}"
    );
}

#[test]
fn sbt_balance_of_call_targets_the_sbt_contract() {
    let call = sbt_balance_of_call(MEMBER_ADDR);
    assert_eq!(
        call["to"].as_str().unwrap().to_ascii_lowercase(),
        citrate_member_sbt(),
        "the balanceOf read targets the CitrateMemberSBT"
    );
    let data = call["data"].as_str().unwrap();
    assert!(data.starts_with("0x70a08231"), "balanceOf selector: {data}");
}

// ===========================================================================
// read_grant_status over a mock RPC (Rule 1: TEST transport)
// ===========================================================================

#[test]
fn read_grant_status_granted_member_reads_real_stake_and_sbt() {
    let _book = R1007Book::set();
    // M-2 call order: attributedStake, attributedPrincipal, balanceOf(SBT),
    // bondOf, unlockBlock, isUnlocked, isKycVerified, pubkeyOfStaker(BOND).
    let responses = vec![
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedStake == the requirement
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedPrincipal
        ok(JsonValue::String(uint256_hex(1))),               // SBT balanceOf == 1
        ok(JsonValue::String(BOND_WORD.to_string())),        // bondOf -> the escrow
        ok(JsonValue::String(uint256_hex(300_000))),         // unlockBlock (bond IS deployed)
        ok(JsonValue::String(uint256_hex(0))),               // isUnlocked == false
        ok(JsonValue::String(uint256_hex(0))),               // isKycVerified == false
        ok(JsonValue::String(uint256_hex(0))),               // pubkeyOfStaker(bond) == 0
    ];
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");

    assert_eq!(
        status.attributed_stake_wei,
        REQUIREMENT_WEI.to_string(),
        "the real attributedStake, not a sim"
    );
    assert_eq!(
        status.attributed_principal_wei,
        REQUIREMENT_WEI.to_string(),
        "the real attributedPrincipal"
    );
    assert!(status.has_sbt, "SBT balanceOf==1 -> member holds the SBT");
    assert!(status.bond_deployed, "the escrow exists");
    assert_eq!(status.unlock_block, Some(300_000), "the height leg of the lock");
    assert!(!status.is_unlocked, "still inside the 1-year lock");
    assert!(!status.is_kyc_verified, "unverified until the orchestrator attests");

    // The staker read MUST target the BOND, not the member: under M-2 the clone is
    // the staker, so asking about the member reads zero forever and would report a
    // fully-activated validator as having none.
    let reqs = rpc.transport().requests();
    assert_eq!(
        reqs.len(),
        11,
        "stake, principal, sbt, bondOf, 3 bond getters, pubkeyOfStaker, activated, pubkey, requirement"
    );
    assert_eq!(status.stake_requirement_wei, None, "no scripted requirement answer: unread");
    assert_eq!(status.bond_activated, None, "no scripted activated() answer: unread, not false");
    let staker_calldata = reqs[7]["params"][0]["data"].as_str().unwrap().to_ascii_lowercase();
    assert!(
        staker_calldata.ends_with(&BOND_ADDR[2..].to_ascii_lowercase()),
        "pubkeyOfStaker must be asked about the BOND ({BOND_ADDR}); calldata was {staker_calldata}"
    );
    assert_eq!(
        reqs[0]["params"][0]["to"].as_str().unwrap().to_ascii_lowercase(),
        membership_stake_vault()
    );
    assert_eq!(
        reqs[2]["params"][0]["to"].as_str().unwrap().to_ascii_lowercase(),
        citrate_member_sbt()
    );
}

#[test]
fn read_grant_status_fresh_member_honestly_reads_zero_and_no_sbt() {
    let _book = R1007Book::set();
    // A never-granted member: 0 stake, 0 principal, no SBT, and a bond address that
    // RESOLVES (CREATE2 is deterministic) but has no code — so the bond getters
    // return empty and every downstream field reports fail-closed.
    let responses = vec![
        ok(JsonValue::String(uint256_hex(0))),
        ok(JsonValue::String(uint256_hex(0))),
        ok(JsonValue::String(uint256_hex(0))),
        ok(JsonValue::String(BOND_WORD.to_string())), // bondOf still answers
        ok(JsonValue::String("0x".to_string())),      // unlockBlock: NO CODE -> empty
    ];
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("fresh grant status read");

    assert_eq!(status.attributed_stake_wei, "0", "fresh member: 0 stake");
    assert_eq!(status.attributed_principal_wei, "0", "fresh member: 0 principal");
    assert!(!status.has_sbt, "fresh member holds no SBT (balanceOf==0)");
    assert_eq!(
        status.bond_address, BOND_ADDR,
        "the address resolves even for a never-granted member (CREATE2)"
    );
    assert!(
        !status.bond_deployed,
        "but it does NOT exist - the address alone must never imply a grant"
    );
    assert_eq!(status.unlock_block, None, "no lock without a bond");
    assert!(!status.is_unlocked, "fail-closed: locked");
    assert!(!status.is_kyc_verified, "fail-closed: unverified");
    assert!(!status.has_validator, "no bond, no validator read");
    assert_eq!(
        rpc.transport().requests().len(),
        6,
        "an undeployed bond short-circuits: no isUnlocked/isKyc/pubkeyOfStaker reads (the vault's requirement is still read)"
    );
}

#[test]
fn read_grant_status_rejects_a_malformed_address_before_any_rpc() {
    let _book = R1007Book::set();
    let rpc = RpcClient::with_transport(MockRpc::new(vec![]));
    assert!(read_grant_status(&rpc, "0xnope").is_err());
    assert!(
        rpc.transport().requests().is_empty(),
        "fail closed BEFORE any node call on a bad address"
    );
}

#[test]
fn read_grant_status_refuses_to_truncate_a_value_beyond_u128() {
    let _book = R1007Book::set();
    // A stake return whose high 16 bytes are non-zero → refuse to truncate (Rule 1),
    // rather than silently report a wrong (truncated) attributedStake.
    let mut overflow = [0u8; 32];
    overflow[0] = 1;
    let overflow_hex = format!("0x{}", hex::encode(overflow));
    let responses = vec![ok(JsonValue::String(overflow_hex))];
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    assert!(
        read_grant_status(&rpc, MEMBER_ADDR).is_err(),
        "a value beyond u128 is refused, never truncated"
    );
}

// ===========================================================================
// The GrantStatus serde shape the bridge consumes (camelCase decimal strings)
// ===========================================================================

#[test]
fn grant_status_serializes_camelcase_decimal_strings() {
    let status = GrantStatus {
        attributed_stake_wei: REQUIREMENT_WEI.to_string(),
        attributed_principal_wei: REQUIREMENT_WEI.to_string(),
        has_sbt: true,
        bond_address: BOND_ADDR.to_string(),
        bond_deployed: true,
        bonded_stake_wei: "0".to_string(),
        has_validator: false,
        unlock_block: Some(300_000),
        is_unlocked: false,
        is_kyc_verified: false,
        bond_activated: Some(true),
        bond_pubkey: None,
        bond_unlocked: Some(false),
        stake_requirement_wei: Some(REQUIREMENT_WEI.to_string()),
    };
    let json = serde_json::to_value(&status).unwrap();
    assert!(json["bondPubkey"].is_null());
    assert_eq!(
        json["attributedStakeWei"],
        REQUIREMENT_WEI.to_string(),
        "wei as a decimal string, camelCase key"
    );
    assert_eq!(json["attributedPrincipalWei"], REQUIREMENT_WEI.to_string());
    assert_eq!(json["hasSbt"], true);
    assert_eq!(json["bondAddress"], BOND_ADDR);
    assert_eq!(json["bondDeployed"], true);
    assert_eq!(json["unlockBlock"], 300_000, "the lock crosses the bridge as a number");
    assert_eq!(
        json["stakeRequirementWei"],
        REQUIREMENT_WEI.to_string(),
        "the read requirement crosses as a decimal string"
    );
    assert_eq!(json["isUnlocked"], false);
    assert_eq!(json["isKycVerified"], false);
    assert_eq!(json["bondActivated"], true);
}

/// The pinned `pubkeyOfStaker(address)` selector is the REAL keccak of the
/// signature (Rule 11 drift tripwire). This read is what tells a bonded member
/// apart from an ungranted one now that the vault is never credited.
#[test]
fn pubkey_of_staker_selector_is_keccak_of_signature() {
    assert_eq!(
        pubkey_of_staker_selector(),
        derive_selector("pubkeyOfStaker(address)")
    );
}

/// The pinned `stakeOf(bytes32)` selector is the REAL keccak of the signature
/// (Rule 11 drift tripwire).
#[test]
fn stake_of_selector_is_keccak_of_signature() {
    assert_eq!(stake_of_selector(), derive_selector("stakeOf(bytes32)"));
}

/// A member with NO validator reads `hasValidator: false` and a ZERO bonded stake,
/// and `stakeOf` is NEVER called — `stakeOf(0x00…)` is a meaningless read, not an
/// honest zero, so we must not dress it up as one.
#[test]
fn no_bond_skips_both_registry_reads_entirely() {
    let _book = R1007Book::set();
    // No escrow at all (never granted). `pubkeyOfStaker` on a codeless address is
    // meaningless rather than an honest zero, and so is `stakeOf(0x00…)` — neither
    // may be dressed up as a real read.
    let responses = vec![
        ok(JsonValue::String(uint256_hex(0))),        // attributedStake
        ok(JsonValue::String(uint256_hex(0))),        // attributedPrincipal
        ok(JsonValue::String(uint256_hex(0))),        // SBT balanceOf
        ok(JsonValue::String(BOND_WORD.to_string())), // bondOf (resolves, CREATE2)
        ok(JsonValue::String("0x".to_string())),      // unlockBlock: NO CODE
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // VALIDATOR_STAKE_REQUIREMENT(), read last
    ];
    let transport = MockRpc::new(responses);
    let rpc = RpcClient::with_transport(transport);
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");

    assert!(!status.has_validator);
    assert_eq!(status.bonded_stake_wei, "0");
    assert!(!status.bond_deployed);
    // The requirement is read even with no bond (TOK1B X8): the settle gate needs it.
    assert_eq!(
        status.stake_requirement_wei.as_deref(),
        Some(REQUIREMENT_WEI.to_string().as_str())
    );

    let reqs = rpc.transport().requests();
    // Judged by selector, not by a call count, so the next added read does not break the point.
    let selectors: Vec<String> = reqs
        .iter()
        .filter(|r| r["method"] == "eth_call")
        .filter_map(|r| r["params"][0]["data"].as_str().map(|d| d.chars().take(10).collect()))
        .collect();
    let sel = |s: [u8; 4]| format!("0x{}", hex::encode(s));
    for (name, s) in [
        ("pubkeyOfStaker", pubkey_of_staker_selector()),
        ("stakeOf", stake_of_selector()),
        ("isUnlocked", is_unlocked_selector()),
        ("isKycVerified", is_kyc_verified_selector()),
    ] {
        assert!(
            !selectors.contains(&sel(s)),
            "an undeployed bond stops after unlockBlock: no {name} call"
        );
    }
    assert_eq!(
        selectors.last(),
        Some(&sel(validator_stake_requirement_selector())),
        "the requirement is read last"
    );
    assert_eq!(
        reqs.iter().filter(|r| r["method"] == "eth_getBalance").count(),
        0,
        "M-2 reads no native balance: the principal is in the escrow, never the member"
    );
}


/// An ACTIVATED member: the escrow has bonded its principal into the registry and
/// the member is validating. Attribution STAYS set the whole time — under M-2 the
/// vault is credited at grant and stays credited, so unlike the bond-fund era there
/// is no window where a working validator reads as ungranted.
#[test]
fn activated_member_reads_the_registry_stake_via_the_bond() {
    let _book = R1007Book::set();
    let pubkey_word = format!("0x{}", hex::encode([0x11u8; 32]));
    let responses = vec![
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedStake
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedPrincipal
        ok(JsonValue::String(uint256_hex(1))),               // SBT balanceOf == 1
        ok(JsonValue::String(BOND_WORD.to_string())),        // bondOf
        ok(JsonValue::String(uint256_hex(300_000))),         // unlockBlock
        ok(JsonValue::String(uint256_hex(0))),               // isUnlocked == false
        ok(JsonValue::String(uint256_hex(1))),               // isKycVerified == true
        ok(JsonValue::String(pubkey_word)),                  // pubkeyOfStaker(BOND) != 0
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // stakeOf(pubkey)
    ];
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");

    assert!(status.has_validator, "pubkeyOfStaker(bond) != 0 => activated");
    assert_eq!(
        status.bonded_stake_wei,
        REQUIREMENT_WEI.to_string(),
        "the bonded principal comes from the registry"
    );
    assert_eq!(
        status.attributed_stake_wei,
        REQUIREMENT_WEI.to_string(),
        "and attribution REMAINS set under M-2 - bonding does not empty the vault"
    );
    assert!(status.is_kyc_verified, "verified, so withdrawal is gated only by the lock");
    assert!(!status.is_unlocked, "which has not elapsed");
}

/// THE M-2 WINDOW: granted, escrow funded, but the member has not run the
/// activation ceremony yet — which can be days. The registry reads 0 the whole
/// time, so settling on it would report a granted member as ungranted: the mirror
/// image of the 2026-07-28 stall the native-balance bridge was added to fix.
/// Attribution is what carries this window now.
#[test]
fn granted_but_unactivated_member_settles_on_attribution() {
    let _book = R1007Book::set();
    let responses = vec![
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedStake
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedPrincipal
        ok(JsonValue::String(uint256_hex(1))),               // SBT balanceOf == 1 (granted)
        ok(JsonValue::String(BOND_WORD.to_string())),        // bondOf
        ok(JsonValue::String(uint256_hex(300_000))),         // unlockBlock (escrow funded)
        ok(JsonValue::String(uint256_hex(0))),               // isUnlocked
        ok(JsonValue::String(uint256_hex(0))),               // isKycVerified
        ok(JsonValue::String(uint256_hex(0))),               // pubkeyOfStaker == 0 (not activated)
    ];
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");

    assert!(status.has_sbt, "the grant minted the SBT");
    assert!(status.bond_deployed, "and funded the escrow");
    assert!(!status.has_validator, "but the member has not activated yet");
    assert_eq!(status.bonded_stake_wei, "0", "registry empty until activation");
    assert_eq!(
        status.attributed_stake_wei,
        REQUIREMENT_WEI.to_string(),
        "attribution is the settle signal across this window"
    );
}

// ---------------------------------------------------------------------------
// #348 review: a member whose validator fully exited (or was slashed). The registry has zeroed the
// stake and cleared `pubkeyOfStaker` (ValidatorRegistry.sol initiateUnbond / _beginExit / slash), so
// `has_validator` reads false. `MemberBond.activated()` stays true, and the bond can still claim
// that key's matured rewards: `MemberBond.claimRewards` checks only `activated`, and
// `ValidatorRegistry.claimRewards` has no status check.
// ---------------------------------------------------------------------------

/// The scripted reads for a granted member whose bond exists, up to and including the
/// `pubkeyOfStaker` read (which returns `pubkey_word`).
fn bond_member_reads(pubkey_word: &str) -> Vec<JsonValue> {
    vec![
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedStake
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedPrincipal
        ok(JsonValue::String(uint256_hex(1))),               // SBT balanceOf == 1
        ok(JsonValue::String(BOND_WORD.to_string())),        // bondOf
        ok(JsonValue::String(uint256_hex(300_000))),         // unlockBlock
        ok(JsonValue::String(uint256_hex(1))),               // isUnlocked
        ok(JsonValue::String(uint256_hex(1))),               // isKycVerified
        ok(JsonValue::String(pubkey_word.to_string())),      // pubkeyOfStaker(BOND)
    ]
}

#[test]
fn an_exited_member_reads_bond_activated_with_no_registry_binding() {
    let _book = R1007Book::set();
    let mut responses = bond_member_reads(&uint256_hex(0)); // pubkeyOfStaker cleared by the exit
    responses.push(ok(JsonValue::String(uint256_hex(1)))); // MemberBond.activated() == true
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");
    assert!(!status.has_validator, "the registry cleared pubkeyOfStaker");
    assert_eq!(status.bonded_stake_wei, "0");
    assert_eq!(status.bond_activated, Some(true), "the bond stays activated after the exit");
    // activated() is read right after pubkeyOfStaker; MemberBond.pubkey() follows it.
    let reqs = rpc.transport().requests();
    let activated_read = &reqs[8];
    let data = activated_read["params"][0]["data"].as_str().unwrap_or_default().to_string();
    assert_eq!(activated_read["params"][0]["to"], BOND_ADDR);
    assert!(data.starts_with(&format!("0x{}", hex::encode(activated_selector()))));
}

#[test]
fn a_granted_but_unactivated_bond_reads_bond_activated_false() {
    let _book = R1007Book::set();
    let mut responses = bond_member_reads(&uint256_hex(0));
    responses.push(ok(JsonValue::String(uint256_hex(0)))); // activated() == false
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");
    assert_eq!(status.bond_activated, Some(false));
}

fn grant(bond_deployed: bool, has_validator: bool, bond_activated: Option<bool>) -> GrantStatus {
    GrantStatus {
        attributed_stake_wei: REQUIREMENT_WEI.to_string(),
        attributed_principal_wei: REQUIREMENT_WEI.to_string(),
        has_sbt: true,
        bond_address: BOND_ADDR.to_string(),
        bond_deployed,
        bonded_stake_wei: "0".to_string(),
        has_validator,
        unlock_block: Some(300_000),
        is_unlocked: true,
        is_kyc_verified: true,
        bond_activated,
        bond_pubkey: None,
        bond_unlocked: Some(true),
        stake_requirement_wei: Some(REQUIREMENT_WEI.to_string()),
    }
}

#[test]
fn an_exited_validator_claims_through_its_bond() {
    assert!(claims_through_bond(&grant(true, false, Some(true))));
}

#[test]
fn the_claim_goes_through_the_bond_only_for_an_activated_or_bound_bond() {
    assert!(claims_through_bond(&grant(true, true, Some(true))));
    assert!(claims_through_bond(&grant(true, true, None)));
    assert!(!claims_through_bond(&grant(true, false, Some(false))));
    assert!(!claims_through_bond(&grant(true, false, None)), "unread is not activated");
    assert!(!claims_through_bond(&grant(false, false, Some(true))), "no bond, no bond claim");
}

/// Tripwire: `user_claim` picks its claim target from `claims_through_bond`, so the UI and the
/// Rust claim can't disagree again on which contract holds a validator's rewards.
#[test]
fn user_claim_routes_through_claims_through_bond() {
    let src = include_str!("agent.rs");
    let body = src
        .split("pub async fn user_claim(")
        .nth(1)
        .and_then(|rest| rest.split("\n}\n").next())
        .unwrap_or_default();
    // #416: the routing lives in validator_claim, which user_claim calls.
    assert!(body.contains("validator_claim("), "user_claim must route through validator_claim");
    let helper = src
        .split("pub(crate) fn validator_claim<")
        .nth(1)
        .and_then(|rest| rest.split("\n}\n").next())
        .unwrap_or_default();
    assert!(helper.contains("claims_through_bond"), "validator_claim must route with claims_through_bond");
    assert!(!body.contains("g.bond_deployed && g.has_validator"));
    assert!(!helper.contains("g.bond_deployed && g.has_validator"));
}

// C1-V5 (UI truth contract v1.1 §1): the validator key is `MemberBond.pubkey()` where the bond
// defines it (set on activate, kept after exit), and `MemberBond.activated()` is the source of
// "Bond locked · not staked". Both are read after the existing reads; a failed read is None
// (unread), never a default.
#[test]
fn bond_activated_and_pubkey_selectors_are_keccak_of_signatures() {
    assert_eq!(activated_selector(), derive_selector("activated()"));
    assert_eq!(bond_pubkey_selector(), derive_selector("pubkey()"));
    assert_eq!(hex::encode(activated_selector()), "186601ca");
    assert_eq!(hex::encode(bond_pubkey_selector()), "484d59e6");
}

#[test]
fn an_activated_bond_reports_its_pubkey_even_after_exit() {
    let _book = R1007Book::set();
    let key = format!("0x{}", "11".repeat(32));
    let mut r = bond_member_reads(&uint256_hex(0)); // pubkeyOfStaker(bond) == 0: cleared on exit
    r.push(ok(JsonValue::String(uint256_hex(1)))); // activated() == true
    r.push(ok(JsonValue::String(key.clone()))); // pubkey()
    let rpc = RpcClient::with_transport(MockRpc::new(r));
    let s = read_grant_status(&rpc, MEMBER_ADDR).expect("read");
    assert_eq!(s.bond_activated, Some(true));
    assert_eq!(s.bond_pubkey.as_deref(), Some(key.as_str()));
    assert!(!s.has_validator, "pubkeyOfStaker is cleared on exit; the bond keeps its pubkey");
    let reqs = rpc.transport().requests();
    assert_eq!(reqs[8]["params"][0]["to"].as_str().unwrap().to_ascii_lowercase(), BOND_ADDR.to_ascii_lowercase());
    assert_eq!(reqs[8]["params"][0]["data"], "0x186601ca");
    assert_eq!(reqs[9]["params"][0]["data"], "0x484d59e6");
}

#[test]
fn a_bond_not_yet_activated_has_no_pubkey() {
    let _book = R1007Book::set();
    let mut r = bond_member_reads(&uint256_hex(0));
    r.push(ok(JsonValue::String(uint256_hex(0)))); // activated() == false
    r.push(ok(JsonValue::String(uint256_hex(0)))); // pubkey() == 0
    let rpc = RpcClient::with_transport(MockRpc::new(r));
    let s = read_grant_status(&rpc, MEMBER_ADDR).expect("read");
    assert_eq!(s.bond_activated, Some(false));
    assert_eq!(s.bond_pubkey, None);
}

#[test]
fn a_failed_activated_read_is_unread_and_the_other_reads_stand() {
    let _book = R1007Book::set();
    // activated() and pubkey() have no scripted answer: the transport fails.
    let rpc = RpcClient::with_transport(MockRpc::new(bond_member_reads(&uint256_hex(0))));
    let s = read_grant_status(&rpc, MEMBER_ADDR).expect("the rest of the read still lands");
    assert_eq!(s.bond_activated, None, "a failed read is unread, never false");
    assert_eq!(s.bond_pubkey, None);
    assert!(s.bond_deployed && s.has_sbt);
}

#[test]
fn no_bond_has_no_activated_read() {
    let _book = R1007Book::set();
    let r = vec![
        ok(JsonValue::String(uint256_hex(0))),
        ok(JsonValue::String(uint256_hex(0))),
        ok(JsonValue::String(uint256_hex(0))),
        ok(JsonValue::String(BOND_WORD.to_string())),
        ok(JsonValue::String("0x".to_string())),
    ];
    let rpc = RpcClient::with_transport(MockRpc::new(r));
    let s = read_grant_status(&rpc, MEMBER_ADDR).expect("read");
    assert_eq!(s.bond_activated, None);
    assert_eq!(s.bond_pubkey, None);
    assert_eq!(rpc.transport().requests().len(), 6, "five reads plus the vault's requirement");
}

// chain#331: `MemberBond.activate` reverts `ActivationWindowClosed` once `isUnlocked()` is true
// (MemberBond.sol:219, either lock leg). The app needs the flag as READ: a value that does not
// decode is unread, never "locked", so activation is not offered on it.
#[test]
fn the_bond_unlocked_flag_is_carried_as_read() {
    let _book = R1007Book::set();
    for (word, want) in [(1u128, Some(true)), (0u128, Some(false))] {
        let mut responses = vec![
            ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedStake
            ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))), // attributedPrincipal
            ok(JsonValue::String(uint256_hex(1))),               // SBT balanceOf
            ok(JsonValue::String(BOND_WORD.to_string())),        // bondOf
            ok(JsonValue::String(uint256_hex(300_000))),         // unlockBlock
            ok(JsonValue::String(uint256_hex(word))),            // isUnlocked
            ok(JsonValue::String(uint256_hex(1))),               // isKycVerified
            ok(JsonValue::String(uint256_hex(0))),               // pubkeyOfStaker == 0
        ];
        responses.push(ok(JsonValue::String(uint256_hex(0)))); // activated() == false
        let rpc = RpcClient::with_transport(MockRpc::new(responses));
        let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");
        assert_eq!(status.bond_unlocked, want, "isUnlocked word {word}");
    }
}

#[test]
fn an_undecodable_unlocked_value_is_unread_not_locked() {
    let _book = R1007Book::set();
    let responses = vec![
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))),
        ok(JsonValue::String(uint256_hex(REQUIREMENT_WEI))),
        ok(JsonValue::String(uint256_hex(1))),
        ok(JsonValue::String(BOND_WORD.to_string())),
        ok(JsonValue::String(uint256_hex(300_000))),
        ok(JsonValue::String("0x01".to_string())), // isUnlocked: short, does not decode
        ok(JsonValue::String(uint256_hex(1))),
        ok(JsonValue::String(uint256_hex(0))),
    ];
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");
    assert_eq!(status.bond_unlocked, None, "unread, never read as locked");
}

#[test]
fn no_bond_has_no_unlocked_reading() {
    let _book = R1007Book::set();
    let responses = vec![
        ok(JsonValue::String(uint256_hex(0))),
        ok(JsonValue::String(uint256_hex(0))),
        ok(JsonValue::String(uint256_hex(0))),
        ok(JsonValue::String(BOND_WORD.to_string())),
        ok(JsonValue::String("0x".to_string())),
    ];
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");
    assert_eq!(status.bond_unlocked, None);
}

// ---------------------------------------------------------------------------
// fxEARN — the r1005 member whose validator bond is activated, replayed from recorded live reads
// (fixtures/r1005/member-bond-reads-2026-10-27.json). Pins the whole earnings chain the app uses:
// member wallet → bondOf → the MemberBond clone → its pubkey() → rewardsOf(that key), and the
// claim that pays it. Any request the recording does not hold fails, so a changed selector,
// target or argument is caught rather than answered.
// ---------------------------------------------------------------------------
struct R1005Replay(Vec<(String, String, String)>);
impl R1005Replay {
    fn load() -> (String, Self) {
        let v: JsonValue = serde_json::from_str(include_str!(
            "../../fixtures/r1005/member-bond-reads-2026-10-27.json"
        ))
        .expect("fixture parses");
        let calls = v["calls"]
            .as_array()
            .expect("calls")
            .iter()
            .map(|c| {
                (
                    c["to"].as_str().unwrap_or_default().to_string(),
                    c["data"].as_str().unwrap_or_default().to_string(),
                    c["result"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect();
        (v["member"].as_str().unwrap_or_default().to_string(), Self(calls))
    }
}
/// The recording was made on r1005. The embedded book is TOK1B's (no r1007-era contracts), so the
/// replay tests install an r1007-shaped thread test book with the r1005 addresses
/// ([`with_r1005_book`]); the mapping below then maps each address to itself. Selectors, arguments
/// and the bond clone address are compared as recorded.
fn as_recorded_on_r1005(to: &str) -> String {
    let book = [
        (membership_stake_vault(), "0xa93f7f688a8f212e0cad59edbd1f7d3592151751"),
        (citrate_member_sbt(), "0xf8ad11f6d3aefa605e2ebf7c81ed08a2b38b3a3c"),
        (crate::addresses::validator_registry(), "0xde4f679632be7810d915f637cc6a72bf076a3bd9"),
    ];
    book.iter()
        .find(|(now, _)| now.eq_ignore_ascii_case(to))
        .map(|(_, r1005)| r1005.to_string())
        .unwrap_or_else(|| to.to_string())
}
impl RpcTransport for R1005Replay {
    fn call(&self, body: JsonValue) -> Result<JsonValue, RpcError> {
        let to = as_recorded_on_r1005(
            &body["params"][0]["to"].as_str().unwrap_or_default().to_ascii_lowercase(),
        );
        let data = body["params"][0]["data"].as_str().unwrap_or_default().to_ascii_lowercase();
        let hit = self.0.iter().find(|(t, d, _)| *t == to && *d == data);
        match hit {
            Some((_, _, r)) => Ok(serde_json::json!({"jsonrpc":"2.0","id":1,"result": r})),
            None => Err(RpcError::MissingField(format!("not in the r1005 recording: {to} {data}"))),
        }
    }
}

const R1005_BOND: &str = "0x88fdccc0d0f6a3906803f339e20026b5d8d1d73b";

/// Run `f` with an r1007-shaped book on this thread carrying the r1005 contracts the recording
/// reads (the vault, the SBT and the ValidatorRegistry); the other required pins are fixtures.
fn with_r1005_book<T>(f: impl FnOnce() -> T) -> T {
    let book = serde_json::json!({
        "chainId": 40204,
        "genesisHash": "0x1dcfc4909dd9fdcb0f03c823d627e4b2032cc86bef5fc4561030d6c64b9775f1",
        "addresses": {
            "MembershipStakeVault": "0xa93f7f688a8f212e0cad59edbd1f7d3592151751",
            "CitrateMemberSBT": "0xf8ad11f6d3aefa605e2ebf7c81ed08a2b38b3a3c",
            "ValidatorRegistry": "0xde4f679632be7810d915f637cc6a72bf076a3bd9",
            "CitrateWalletFactory": "0x3333333333333333333333333333333333333333",
            "ContributionAccounting": "0x5555555555555555555555555555555555555555",
        }
    })
    .to_string();
    crate::addresses::set_thread_test_book(&book).expect("the r1005 test book loads");
    let out = f();
    crate::addresses::clear_thread_test_book();
    out
}
const R1005_KEY: &str = "0xb4a646a56e3946943f0014459e88595c45737745e0421e201ac1d3f9320ff748";

#[test]
fn r1005_member_resolves_to_its_activated_bond_and_key() {
    with_r1005_book(r1005_member_resolves_to_its_activated_bond_and_key_body)
}

fn r1005_member_resolves_to_its_activated_bond_and_key_body() {
    let (member, t) = R1005Replay::load();
    let rpc = RpcClient::with_transport(t);
    let g = read_grant_status(&rpc, &member).expect("every read is in the recording");
    assert_eq!(g.bond_address, R1005_BOND);
    assert!(g.bond_deployed);
    assert_eq!(g.bond_activated, Some(true));
    assert_eq!(g.bond_pubkey.as_deref(), Some(R1005_KEY));
    assert!(g.has_validator);
    assert_eq!(g.bonded_stake_wei, "32000000000000000000000");
    assert_eq!(g.attributed_stake_wei, "32000000000000000000000");
    assert!(g.has_sbt);
    assert!(!g.is_kyc_verified, "live r1005: MemberBond.isKycVerified() reads false");
    assert_eq!(g.unlock_block, Some(16_041_992));
    assert!(claims_through_bond(&g));
}

#[test]
fn r1005_member_rewards_are_read_for_the_bond_key_and_match_the_claim() {
    with_r1005_book(r1005_member_rewards_are_read_for_the_bond_key_and_match_the_claim_body)
}

fn r1005_member_rewards_are_read_for_the_bond_key_and_match_the_claim_body() {
    let (member, t) = R1005Replay::load();
    let rpc = RpcClient::with_transport(t);
    let g = read_grant_status(&rpc, &member).expect("grant");
    // The figure the app shows: rewardsOf(MemberBond.pubkey()).
    let shown = crate::node::validator_earnings_for(
        &rpc,
        crate::addresses::validator_registry(),
        g.bond_pubkey.as_deref(),
        || Err("the node's own key must not be read for a member with a bond".to_string()),
    )
    .expect("earnings");
    assert_eq!(shown.proposer_pubkey, R1005_KEY);
    assert_eq!((shown.total_wei.as_str(), shown.claimable_wei.as_str()), ("0", "0"));
    // The claim the app builds: MemberBond.claimRewards() on the same bond, for the same figure.
    let claim = crate::agent::validator_claim(&rpc, crate::addresses::validator_registry(), Ok(g))
        .expect("claim")
        .expect("claims through the bond");
    assert_eq!(claim.0, R1005_BOND);
    assert_eq!(claim.1.to_string(), shown.claimable_wei);
}

#[test]
fn r1005_replay_refuses_a_read_it_did_not_record() {
    with_r1005_book(|| {
        let (_, t) = R1005Replay::load();
        let rpc = RpcClient::with_transport(t);
        // The bond's own address is not a member: bondOf(bond) was never recorded, so it can't
        // answer. Under the r1005 book, so the refusal is the replay's, not the book's.
        let err = read_grant_status(&rpc, R1005_BOND).expect_err("unrecorded read");
        assert_ne!(err, GrantStatusError::NotOnNetwork);
    });
}

// ===========================================================================
// TOK1B X8 + SALT SUPPLY SCALE (owner 2026-11-30): the requirement is READ from the vault on every
// grant-status read and returned, never held in the app. The TOK1B genesis divides every SALT
// amount by 1,000; a held 32,000 would leave every member on the new chain unsettled.
// ===========================================================================

/// A fully scripted granted member whose vault reports `requirement` (and who holds exactly it).
fn granted_reads_at(requirement: u128) -> Vec<JsonValue> {
    vec![
        ok(JsonValue::String(uint256_hex(requirement))), // attributedStake == the requirement
        ok(JsonValue::String(uint256_hex(requirement))), // attributedPrincipal
        ok(JsonValue::String(uint256_hex(1))),           // SBT balanceOf == 1
        ok(JsonValue::String(BOND_WORD.to_string())),    // bondOf
        ok(JsonValue::String(uint256_hex(300_000))),     // unlockBlock (deployed)
        ok(JsonValue::String(uint256_hex(0))),           // isUnlocked
        ok(JsonValue::String(uint256_hex(0))),           // isKycVerified
        ok(JsonValue::String(uint256_hex(0))),           // pubkeyOfStaker(bond) == 0
        ok(JsonValue::String(uint256_hex(0))),           // MemberBond.activated()
        ok(JsonValue::String(uint256_hex(0))),           // MemberBond.pubkey()
        ok(JsonValue::String(uint256_hex(requirement))), // VALIDATOR_STAKE_REQUIREMENT()
    ]
}

#[test]
fn the_requirement_is_read_from_the_vault_and_returned() {
    let _book = R1007Book::set();
    let rpc = RpcClient::with_transport(MockRpc::new(granted_reads_at(REQUIREMENT_WEI)));
    let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");
    assert_eq!(status.stake_requirement_wei, Some(REQUIREMENT_WEI.to_string()));
    let reqs = rpc.transport().requests();
    assert_eq!(reqs.len(), 11);
    let last = &reqs[10]["params"][0];
    assert_eq!(
        last["to"].as_str().unwrap().to_ascii_lowercase(),
        membership_stake_vault(),
        "the requirement comes from the vault the stake is attributed in"
    );
    assert_eq!(
        last["data"].as_str().unwrap(),
        format!("0x{}", hex::encode(validator_stake_requirement_selector())),
        "VALIDATOR_STAKE_REQUIREMENT(), no arguments"
    );
}

#[test]
fn a_one_thousandth_scale_vault_reports_its_own_requirement_exactly() {
    let _book = R1007Book::set();
    let small = requirement_wei(1_000);
    assert_eq!(small * 1_000, REQUIREMENT_WEI, "exactly 1/1000, no rounding");
    assert!(small > 0, "the smallest live amount never rounds to zero");
    for req in [REQUIREMENT_WEI, small] {
        let rpc = RpcClient::with_transport(MockRpc::new(granted_reads_at(req)));
        let status = read_grant_status(&rpc, MEMBER_ADDR).expect("grant status read");
        assert_eq!(status.stake_requirement_wei, Some(req.to_string()), "as read, at either scale");
        assert_eq!(status.attributed_stake_wei, req.to_string());
    }
}

#[test]
fn a_failed_or_zero_requirement_read_is_unread_and_the_rest_stands() {
    let _book = R1007Book::set();
    let mut zero = granted_reads_at(REQUIREMENT_WEI);
    *zero.last_mut().unwrap() = ok(JsonValue::String(uint256_hex(0)));
    let mut short = granted_reads_at(REQUIREMENT_WEI);
    *short.last_mut().unwrap() = ok(JsonValue::String("0x".to_string()));
    let mut missing = granted_reads_at(REQUIREMENT_WEI);
    missing.pop();
    for responses in [zero, short, missing] {
        let rpc = RpcClient::with_transport(MockRpc::new(responses));
        let status = read_grant_status(&rpc, MEMBER_ADDR).expect("the other reads still land");
        assert_eq!(status.stake_requirement_wei, None, "unread: the store fails closed");
        assert!(status.has_sbt && status.bond_deployed);
        assert_eq!(status.attributed_stake_wei, REQUIREMENT_WEI.to_string());
    }
}

// ===========================================================================
// #1892 hardening: who may produce blocks. One check, read in the mining gate, so the app's arm
// and the background service's tick decide alike: the coinbase is a member's bond, and that bond
// has stake in the validator registry or carries the member's grant (the app's rule in
// src/shell/store.ts: bonded, or hasGrant).
// ===========================================================================

/// A grant status for the bond at `bond`, with the given registry stake, attributed stake, SBT
/// and requirement as read.
fn producer_status(
    bond: &str,
    bonded: u128,
    attributed: u128,
    sbt: bool,
    requirement: Option<u128>,
) -> GrantStatus {
    GrantStatus {
        attributed_stake_wei: attributed.to_string(),
        attributed_principal_wei: attributed.to_string(),
        bond_address: bond.to_string(),
        bond_deployed: true,
        unlock_block: Some(300_000),
        is_unlocked: false,
        is_kyc_verified: false,
        has_sbt: sbt,
        bonded_stake_wei: bonded.to_string(),
        has_validator: bonded > 0,
        bond_activated: Some(bonded > 0),
        bond_pubkey: None,
        bond_unlocked: Some(false),
        stake_requirement_wei: requirement.map(|r| r.to_string()),
    }
}

#[test]
fn member_selector_is_keccak_of_signature() {
    assert_eq!(member_selector(), derive_selector("member()"));
}

#[test]
fn a_bond_with_registry_stake_may_produce() {
    let g = producer_status(BOND_ADDR, REQUIREMENT_WEI, 0, false, None);
    assert!(may_produce(&g, BOND_ADDR));
    let one_wei = producer_status(BOND_ADDR, 1, 0, false, None);
    assert!(may_produce(&one_wei, BOND_ADDR), "any stake in the registry is bonded");
}

#[test]
fn a_bond_carrying_the_grant_may_produce() {
    let g = producer_status(BOND_ADDR, 0, REQUIREMENT_WEI, true, Some(REQUIREMENT_WEI));
    assert!(grant_on_chain(&g));
    assert!(may_produce(&g, BOND_ADDR));
}

#[test]
fn a_bond_with_neither_stake_nor_grant_may_not_produce() {
    let g = producer_status(BOND_ADDR, 0, 0, false, Some(REQUIREMENT_WEI));
    assert!(!grant_on_chain(&g));
    assert!(!may_produce(&g, BOND_ADDR));
}

#[test]
fn a_coinbase_that_is_not_the_members_bond_may_not_produce() {
    let bonded = producer_status(BOND_ADDR, REQUIREMENT_WEI, REQUIREMENT_WEI, true, Some(REQUIREMENT_WEI));
    assert!(!may_produce(&bonded, "0x0000000000000000000000000000000000000bad"));
    assert!(
        may_produce(&bonded, &BOND_ADDR.to_ascii_uppercase().replace("0X", "0x")),
        "addresses compare without case"
    );
    let undeployed = GrantStatus { bond_deployed: false, ..bonded };
    assert!(!may_produce(&undeployed, BOND_ADDR), "a bond that does not exist yet");
}

#[test]
fn the_grant_needs_the_sbt_and_a_read_requirement_it_meets() {
    let at = |attributed: u128, sbt: bool, req: Option<u128>| {
        grant_on_chain(&producer_status(BOND_ADDR, 0, attributed, sbt, req))
    };
    assert!(at(REQUIREMENT_WEI, true, Some(REQUIREMENT_WEI)), "exactly the requirement");
    assert!(at(REQUIREMENT_WEI + 1, true, Some(REQUIREMENT_WEI)));
    assert!(!at(REQUIREMENT_WEI - 1, true, Some(REQUIREMENT_WEI)), "one wei short");
    assert!(!at(REQUIREMENT_WEI, false, Some(REQUIREMENT_WEI)), "no SBT");
    assert!(!at(REQUIREMENT_WEI, true, None), "requirement unread");
    assert!(!at(REQUIREMENT_WEI, true, Some(0)), "a zero requirement is a failed read");
    let unparsable = GrantStatus {
        attributed_stake_wei: "lots".into(),
        ..producer_status(BOND_ADDR, 0, 0, true, Some(REQUIREMENT_WEI))
    };
    assert!(!grant_on_chain(&unparsable));
    let bad_req = GrantStatus {
        stake_requirement_wei: Some("x".into()),
        ..producer_status(BOND_ADDR, 0, REQUIREMENT_WEI, true, None)
    };
    assert!(!grant_on_chain(&bad_req));
    let bad_bonded = GrantStatus {
        bonded_stake_wei: "x".into(),
        ..producer_status(BOND_ADDR, 0, 0, false, None)
    };
    assert!(!may_produce(&bad_bonded, BOND_ADDR), "an unparsable stake is not a stake");
}

/// `member()` on the coinbase as an ABI word naming `MEMBER_ADDR`.
fn member_word() -> JsonValue {
    ok(JsonValue::String(format!(
        "0x000000000000000000000000{}",
        MEMBER_ADDR.trim_start_matches("0x")
    )))
}

#[test]
fn eligibility_reads_the_bonds_member_then_that_members_grant() {
    let _book = R1007Book::set();
    let mut responses = vec![member_word()];
    responses.extend(granted_reads_at(REQUIREMENT_WEI));
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    assert_eq!(read_producer_eligibility(&rpc, BOND_ADDR), Ok(true));
    let reqs = rpc.transport().requests();
    assert_eq!(reqs[0]["method"], "eth_call");
    assert_eq!(reqs[0]["params"][0]["to"], BOND_ADDR);
    assert_eq!(
        reqs[0]["params"][0]["data"],
        format!("0x{}", hex::encode(member_selector()))
    );
    let second = reqs[1]["params"][0]["data"].as_str().unwrap_or("").to_string();
    assert!(
        second.ends_with(MEMBER_ADDR.trim_start_matches("0x")),
        "the grant is read for the bond's member: {second}"
    );
}

#[test]
fn an_eoa_coinbase_is_not_a_producer() {
    // eth_call to an address with no code returns empty.
    let rpc = RpcClient::with_transport(MockRpc::new(vec![ok(JsonValue::String("0x".into()))]));
    assert_eq!(read_producer_eligibility(&rpc, MEMBER_ADDR), Ok(false));
    assert_eq!(rpc.transport().requests().len(), 1, "nothing else is read");
}

#[test]
fn a_bond_that_names_no_member_is_not_a_producer() {
    let zero = ok(JsonValue::String(uint256_hex(0)));
    let rpc = RpcClient::with_transport(MockRpc::new(vec![zero]));
    assert_eq!(read_producer_eligibility(&rpc, BOND_ADDR), Ok(false));
    let not_an_address = ok(JsonValue::String(format!("0x{}", "ff".repeat(32))));
    let rpc = RpcClient::with_transport(MockRpc::new(vec![not_an_address]));
    assert_eq!(read_producer_eligibility(&rpc, BOND_ADDR), Ok(false));
}

#[test]
fn a_contract_naming_a_member_whose_bond_is_elsewhere_is_not_a_producer() {
    let _book = R1007Book::set();
    let mut responses = vec![member_word()];
    responses.extend(granted_reads_at(REQUIREMENT_WEI)); // bondOf(member) == BOND_ADDR
    let rpc = RpcClient::with_transport(MockRpc::new(responses));
    assert_eq!(
        read_producer_eligibility(&rpc, "0x0000000000000000000000000000000000000bad"),
        Ok(false)
    );
}

#[test]
fn a_failed_eligibility_read_is_an_error_not_a_verdict() {
    let _book = R1007Book::set();
    let rpc = RpcClient::with_transport(MockRpc::new(vec![]));
    assert!(read_producer_eligibility(&rpc, BOND_ADDR).is_err());
    let rpc = RpcClient::with_transport(MockRpc::new(vec![member_word()]));
    assert!(read_producer_eligibility(&rpc, BOND_ADDR).is_err(), "the grant read failed");
}

#[test]
fn a_malformed_coinbase_is_refused_before_any_read() {
    let rpc = RpcClient::with_transport(MockRpc::new(vec![member_word()]));
    assert!(matches!(
        read_producer_eligibility(&rpc, "0x1234"),
        Err(GrantStatusError::BadAddress(_))
    ));
    assert!(rpc.transport().requests().is_empty());
}
