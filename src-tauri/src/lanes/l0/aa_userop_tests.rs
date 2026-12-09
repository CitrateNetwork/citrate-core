//! Tests for the ERC-4337 v0.7 UserOperation wire form (`aa_userop`).
//!
//! The packed-form goldens in `fixtures/aa/userop-v07-pack.json` were produced by the citrate-bundler
//! sponsor's own `parseRpcUserOp` + `packUserOp` (sponsor/src/userop.ts, main 4b002f2d) on the build
//! host, from the RPC objects this module writes: Core and the sponsor must agree byte for byte on
//! what the sponsor signs and what the EntryPoint hashes.

use super::*;
use serde_json::{json, Value};

fn addr(b: u8) -> [u8; 20] {
    [b; 20]
}

fn word(n: u64) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&n.to_be_bytes());
    w
}

/// A deploying op with a paymaster: every field set.
fn full_op() -> UserOp {
    UserOp {
        sender: addr(0x11),
        nonce: word(7),
        factory: Some(addr(0x22)),
        factory_data: vec![0xde, 0xad, 0xbe, 0xef],
        call_data: vec![0xb6, 0x1d, 0x27, 0xf6, 0x00, 0x01],
        call_gas_limit: 0x1_0000,
        verification_gas_limit: 0x2_0000,
        pre_verification_gas: 0x3_0000,
        max_fee_per_gas: 1_000_000_000,
        max_priority_fee_per_gas: 1_000_000,
        paymaster: Some(PaymasterFields {
            address: addr(0x33),
            verification_gas_limit: 0x4_0000,
            post_op_gas_limit: 0x5000,
            data: vec![0x01, 0x02, 0x03],
        }),
        signature: vec![0xaa; 3],
    }
}

/// A deployed account, no paymaster, empty signature.
fn bare_op() -> UserOp {
    UserOp {
        sender: addr(0x44),
        nonce: [0u8; 32],
        factory: None,
        factory_data: vec![],
        call_data: vec![0x01],
        call_gas_limit: 1,
        verification_gas_limit: 2,
        pre_verification_gas: 3,
        max_fee_per_gas: 5,
        max_priority_fee_per_gas: 4,
        paymaster: None,
        signature: vec![],
    }
}

#[test]
fn quantities_are_minimal_hex_as_erc_7769_requires() {
    assert_eq!(quantity(0), "0x0");
    assert_eq!(quantity(1), "0x1");
    assert_eq!(quantity(0x1_0000), "0x10000");
    assert_eq!(quantity(u128::MAX), format!("0x{}", "f".repeat(32)));
    assert_eq!(quantity_word(&[0u8; 32]), "0x0");
    assert_eq!(quantity_word(&word(7)), "0x7");
    let mut big = [0u8; 32];
    big[0] = 0x01;
    assert_eq!(quantity_word(&big), format!("0x1{}", "0".repeat(62)));
}

#[test]
fn the_rpc_form_is_the_unpacked_v07_object() {
    let v = full_op().to_rpc();
    assert_eq!(
        v,
        json!({
            "sender": format!("0x{}", "11".repeat(20)),
            "nonce": "0x7",
            "factory": format!("0x{}", "22".repeat(20)),
            "factoryData": "0xdeadbeef",
            "callData": "0xb61d27f60001",
            "callGasLimit": "0x10000",
            "verificationGasLimit": "0x20000",
            "preVerificationGas": "0x30000",
            "maxFeePerGas": "0x3b9aca00",
            "maxPriorityFeePerGas": "0xf4240",
            "paymaster": format!("0x{}", "33".repeat(20)),
            "paymasterVerificationGasLimit": "0x40000",
            "paymasterPostOpGasLimit": "0x5000",
            "paymasterData": "0x010203",
            "signature": "0xaaaaaa",
        })
    );
}

#[test]
fn a_deployed_account_without_a_paymaster_names_neither() {
    let v = bare_op().to_rpc();
    let o = v.as_object().expect("object");
    // The packed names are never sent (the sponsor refuses an op that carries them).
    for k in [
        "factory",
        "factoryData",
        "paymaster",
        "paymasterData",
        "paymasterVerificationGasLimit",
        "paymasterPostOpGasLimit",
        "initCode",
        "paymasterAndData",
    ] {
        assert!(!o.contains_key(k), "{k} must be absent");
    }
    assert_eq!(o["signature"], json!("0x"));
    assert_eq!(o["nonce"], json!("0x0"));
}

#[test]
fn packing_joins_factory_and_data_and_the_u128_pairs() {
    let p = full_op().packed();
    let mut init = addr(0x22).to_vec();
    init.extend_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
    assert_eq!(p.init_code, init);
    // accountGasLimits = verificationGasLimit (high 128) || callGasLimit (low 128).
    let mut agl = [0u8; 32];
    agl[..16].copy_from_slice(&0x2_0000u128.to_be_bytes());
    agl[16..].copy_from_slice(&0x1_0000u128.to_be_bytes());
    assert_eq!(p.account_gas_limits, agl);
    // gasFees = maxPriorityFeePerGas (high) || maxFeePerGas (low).
    let mut fees = [0u8; 32];
    fees[..16].copy_from_slice(&1_000_000u128.to_be_bytes());
    fees[16..].copy_from_slice(&1_000_000_000u128.to_be_bytes());
    assert_eq!(p.gas_fees, fees);
    // paymasterAndData = paymaster || pmVerificationGas (16) || pmPostOpGas (16) || data.
    let mut pmd = addr(0x33).to_vec();
    pmd.extend_from_slice(&0x4_0000u128.to_be_bytes());
    pmd.extend_from_slice(&0x5000u128.to_be_bytes());
    pmd.extend_from_slice(&[1, 2, 3]);
    assert_eq!(p.paymaster_and_data, pmd);
    assert_eq!(p.pre_verification_gas, word(0x3_0000));
    assert_eq!(p.nonce, word(7));
    assert_eq!(p.signature, vec![0xaa; 3]);

    let b = bare_op().packed();
    assert!(b.init_code.is_empty());
    assert!(b.paymaster_and_data.is_empty());
}

fn hex_field(v: &Value, k: &str) -> Vec<u8> {
    let s = v[k].as_str().unwrap_or_else(|| panic!("{k} missing"));
    hex::decode(s.trim_start_matches("0x")).expect("hex")
}

/// Cross-implementation golden: the sponsor's packUserOp on the same RPC objects.
#[test]
fn packing_matches_the_sponsor_byte_for_byte() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/aa/userop-v07-pack.json"
    ))
    .expect("fixture json");
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 2, "both ops are covered");
    for (case, op) in cases.iter().zip([full_op(), bare_op()]) {
        // The fixture's input is exactly what Core writes.
        assert_eq!(case["rpc"], op.to_rpc(), "{}", case["name"]);
        let want = &case["packed"];
        let got = op.packed();
        assert_eq!(got.sender.to_vec(), hex_field(want, "sender"));
        assert_eq!(got.nonce.to_vec(), hex_field(want, "nonce"));
        assert_eq!(got.init_code, hex_field(want, "initCode"));
        assert_eq!(got.call_data, hex_field(want, "callData"));
        assert_eq!(
            got.account_gas_limits.to_vec(),
            hex_field(want, "accountGasLimits")
        );
        assert_eq!(
            got.pre_verification_gas.to_vec(),
            hex_field(want, "preVerificationGas")
        );
        assert_eq!(got.gas_fees.to_vec(), hex_field(want, "gasFees"));
        assert_eq!(got.paymaster_and_data, hex_field(want, "paymasterAndData"));
    }
}

#[test]
fn check_refuses_the_shapes_the_entry_point_or_the_sponsor_would() {
    assert_eq!(full_op().check(), Ok(()));
    assert_eq!(bare_op().check(), Ok(()));

    let mut op = bare_op();
    op.factory_data = vec![1];
    assert_eq!(op.check(), Err(UserOpError::FactoryDataWithoutFactory));

    let mut op = full_op();
    op.factory_data = vec![];
    assert_eq!(op.check(), Err(UserOpError::FactoryWithoutData));

    let mut op = bare_op();
    op.max_priority_fee_per_gas = op.max_fee_per_gas + 1;
    assert_eq!(op.check(), Err(UserOpError::PriorityAboveMaxFee));

    let mut op = bare_op();
    op.call_data = vec![0u8; MAX_CALL_DATA_BYTES + 1];
    assert_eq!(op.check(), Err(UserOpError::TooLarge("callData")));

    let mut op = full_op();
    op.factory_data = vec![1u8; MAX_FIELD_BYTES + 1];
    assert_eq!(op.check(), Err(UserOpError::TooLarge("factoryData")));
}

#[test]
fn rpc_reads_are_strict() {
    assert_eq!(parse_quantity(&json!("0x0"), "q"), Ok(0));
    assert_eq!(parse_quantity(&json!("0x3b9aca00"), "q"), Ok(1_000_000_000));
    assert_eq!(
        parse_quantity(&json!(format!("0x{}", "f".repeat(32))), "q"),
        Ok(u128::MAX)
    );
    // Over u128, no 0x, empty, non-hex, a JSON number, null: refused.
    for bad in [
        json!(format!("0x1{}", "0".repeat(32))),
        json!("10"),
        json!("0x"),
        json!("0xzz"),
        json!(16),
        Value::Null,
    ] {
        assert!(parse_quantity(&bad, "q").is_err(), "{bad}");
    }
    assert_eq!(
        parse_address(&json!(format!("0x{}", "Ab".repeat(20))), "a"),
        Ok([0xab; 20])
    );
    assert!(parse_address(&json!("0x1234"), "a").is_err());
    assert!(parse_address(&json!(format!("{}", "ab".repeat(20))), "a").is_err());
    assert_eq!(parse_bytes(&json!("0x"), "b", 4), Ok(vec![]));
    assert_eq!(parse_bytes(&json!("0x0aFF"), "b", 4), Ok(vec![0x0a, 0xff]));
    assert!(parse_bytes(&json!("0x0"), "b", 4).is_err(), "odd length");
    assert!(
        parse_bytes(&json!("0x0102030405"), "b", 4).is_err(),
        "over the cap"
    );
    assert_eq!(
        parse_word(&json!(format!("0x{}", "01".repeat(32))), "w"),
        Ok([1u8; 32])
    );
    assert!(parse_word(&json!("0x01"), "w").is_err());
}
