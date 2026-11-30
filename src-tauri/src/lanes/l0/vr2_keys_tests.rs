// TOK1B C1-3 (core half): the consensus key set a member token has bound in ValidatorRegistryV2
// (citrate-chain chain#548), read and decoded strictly, behind the TOK1B book only.
//
// The return vectors below are `cast abi-encode` output (Foundry, build host 2, 2026-11-30), not
// written by hand, so the decoder is checked against an independent encoder.

use super::*;
use std::cell::RefCell;

fn unhex(s: &str) -> Vec<u8> {
    hex::decode(s.trim_start_matches("0x")).expect("test vector hex")
}

/// `cast abi-encode "f((bytes32,bytes32,uint256,uint256,bytes,bytes,uint64,bool))"
/// "(0x11..,0x22..,0x33..,0x44..,0x<48 x b1>,0x<96 x c2>,7,true)"`: a live key set.
const KEYSET_LIVE: &str = concat!(
    "0000000000000000000000000000000000000000000000000000000000000020",
    "1111111111111111111111111111111111111111111111111111111111111111",
    "2222222222222222222222222222222222222222222222222222222222222222",
    "3333333333333333333333333333333333333333333333333333333333333333",
    "4444444444444444444444444444444444444444444444444444444444444444",
    "0000000000000000000000000000000000000000000000000000000000000100",
    "0000000000000000000000000000000000000000000000000000000000000160",
    "0000000000000000000000000000000000000000000000000000000000000007",
    "0000000000000000000000000000000000000000000000000000000000000001",
    "0000000000000000000000000000000000000000000000000000000000000030",
    "b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1",
    "b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b100000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000060",
    "c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2",
    "c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2",
    "c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2c2",
);

/// A token that never bound keys: the zero struct with two empty `bytes`.
const KEYSET_NEVER: &str = concat!(
    "0000000000000000000000000000000000000000000000000000000000000020",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000100",
    "0000000000000000000000000000000000000000000000000000000000000120",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
);

/// `cast abi-encode "f((uint8,uint256,bytes32))" "(1,42,0x00..)"`: KEY_TOKEN, token 42.
const HOLDER_TOKEN_42: &str = concat!(
    "0000000000000000000000000000000000000000000000000000000000000001",
    "000000000000000000000000000000000000000000000000000000000000002a",
    "0000000000000000000000000000000000000000000000000000000000000000",
);

#[test]
fn selectors_are_the_chain_548_signatures() {
    // `cast sig` on build host 2, and recomputed here with keccak256.
    assert_eq!(KEY_SET_OF, [0x22, 0x7f, 0x4e, 0x1b]);
    assert_eq!(KEY_HOLDER_OF, [0xd2, 0xdc, 0x20, 0x9c]);
    assert_eq!(KEY_SET_OF, selector("keySetOf(uint256)"));
    assert_eq!(KEY_HOLDER_OF, selector("keyHolderOf(bytes32)"));
}

#[test]
fn a_live_key_set_decodes_field_by_field() {
    let ks = decode_key_set(&unhex(KEYSET_LIVE)).expect("decodes");
    assert_eq!(ks.node_id, format!("0x{}", "11".repeat(32)));
    assert_eq!(ks.ed_key, format!("0x{}", "22".repeat(32)));
    assert_eq!(ks.vrf_x, format!("0x{}", "33".repeat(32)));
    assert_eq!(ks.vrf_y, format!("0x{}", "44".repeat(32)));
    assert_eq!(ks.bls_key, format!("0x{}", "b1".repeat(48)));
    assert_eq!(ks.bls_pop, format!("0x{}", "c2".repeat(96)));
    assert_eq!(ks.bind_seq, 7);
    assert!(ks.live);
}

#[test]
fn a_token_that_never_bound_decodes_as_not_live() {
    let ks = decode_key_set(&unhex(KEYSET_NEVER)).expect("decodes");
    assert!(!ks.live);
    assert_eq!(ks.bls_key, "0x");
}

#[test]
fn a_malformed_return_is_refused_never_read_as_unbound() {
    let good = unhex(KEYSET_LIVE);
    // Empty (a codeless target), short, trailing bytes.
    assert!(decode_key_set(&[]).is_err());
    assert!(decode_key_set(&good[..good.len() - 1]).is_err());
    let mut long = good.clone();
    long.extend_from_slice(&[0u8; 32]);
    assert!(decode_key_set(&long).is_err());
    // A head offset that is not 0x20.
    let mut bad = good.clone();
    bad[31] = 0x40;
    assert!(decode_key_set(&bad).is_err());
    // A live set whose BLS key is not 48 bytes (length word 0x30 -> 0x2f).
    let mut bad = good.clone();
    bad[32 * 9 + 31] = 0x2f;
    assert!(decode_key_set(&bad).is_err());
    // A live set whose PoP is not 96 bytes (length word 0x60 -> 0x5f).
    let mut bad = good.clone();
    bad[32 * 12 + 31] = 0x5f;
    assert!(decode_key_set(&bad).is_err());
    // `live` not 0 or 1.
    let mut bad = good.clone();
    bad[32 * 8 + 31] = 2;
    assert!(decode_key_set(&bad).is_err());
    // bindSeq above u64.
    let mut bad = good.clone();
    bad[32 * 7 + 23] = 1;
    assert!(decode_key_set(&bad).is_err());
    // Non-zero padding after the BLS key.
    let mut bad = good.clone();
    bad[32 * 11 + 31] = 1;
    assert!(decode_key_set(&bad).is_err());
    // A BLS offset that points outside the return.
    let mut bad = good.clone();
    bad[32 * 5 + 30] = 0x7f;
    assert!(decode_key_set(&bad).is_err());
    // Offsets and lengths at u64::MAX are refused without overflowing.
    let mut bad = good.clone();
    bad[32 * 6 + 24..32 * 7].copy_from_slice(&[0xff; 8]);
    assert!(decode_key_set(&bad).is_err());
    let mut bad = good;
    bad[32 * 12 + 24..32 * 13].copy_from_slice(&[0xff; 8]);
    assert!(decode_key_set(&bad).is_err());
}

#[test]
fn the_key_holder_decodes_and_an_unknown_kind_is_refused() {
    assert_eq!(
        decode_key_holder(&unhex(HOLDER_TOKEN_42)),
        Ok(KeyHolder::Token {
            token_id: "42".into()
        })
    );
    let none = vec![0u8; 96];
    assert_eq!(decode_key_holder(&none), Ok(KeyHolder::None));
    let mut inst = vec![0u8; 96];
    inst[31] = 2;
    inst[64..].copy_from_slice(&[0xab; 32]);
    assert_eq!(
        decode_key_holder(&inst),
        Ok(KeyHolder::Institution {
            owner_group: format!("0x{}", "ab".repeat(32))
        })
    );
    let mut bad = vec![0u8; 96];
    bad[31] = 3;
    assert!(decode_key_holder(&bad).is_err());
    assert!(decode_key_holder(&[0u8; 64]).is_err());
}

/// One canned answer: a selector and its return bytes, or `Err` for a revert.
type Answer = ([u8; 4], Result<Vec<u8>, ()>);

/// Answers `eth_call` by selector; records every call.
struct ByCall {
    answers: Vec<Answer>,
    seen: RefCell<Vec<serde_json::Value>>,
}

impl crate::rpc::RpcTransport for ByCall {
    fn call(&self, body: serde_json::Value) -> Result<serde_json::Value, crate::rpc::RpcError> {
        self.seen.borrow_mut().push(body.clone());
        let data = body["params"][0]["data"].as_str().unwrap_or("");
        let bytes = hex::decode(data.trim_start_matches("0x")).unwrap_or_default();
        match self
            .answers
            .iter()
            .find(|(sel, _)| bytes.len() >= 4 && bytes[..4] == sel[..])
        {
            Some((_, Ok(r))) => Ok(
                serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": format!("0x{}", hex::encode(r)) }),
            ),
            Some((_, Err(()))) => Ok(
                serde_json::json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": -32000, "message": "execution reverted" } }),
            ),
            None => Ok(serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": "0x" })),
        }
    }
}

const REGISTRY: &str = "0x00000000000000000000000000000000000000c3";

fn token(n: u8) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[31] = n;
    w
}

#[test]
fn without_a_v2_registry_in_the_book_the_read_says_not_on_this_network_and_calls_nothing() {
    // r1007 (and every network before TOK1B): the book has no ValidatorRegistryV2.
    let t = ByCall {
        answers: vec![],
        seen: RefCell::new(vec![]),
    };
    let r = read_key_binding(&t, None, token(42), Some([0x22; 32]));
    assert!(matches!(r, KeyBinding::NotOnThisNetwork { .. }), "{r:?}");
    assert!(
        t.seen.borrow().is_empty(),
        "no RPC on a network without the v2 registry"
    );
}

#[test]
fn a_bound_set_reports_whether_this_node_holds_the_signing_key() {
    let t = ByCall {
        answers: vec![
            (KEY_SET_OF, Ok(unhex(KEYSET_LIVE))),
            (KEY_HOLDER_OF, Ok(unhex(HOLDER_TOKEN_42))),
        ],
        seen: RefCell::new(vec![]),
    };
    match read_key_binding(&t, Some(REGISTRY), token(42), Some([0x22; 32])) {
        KeyBinding::Bound {
            key_set,
            node_key_signs_for_token,
            node_key_holder,
        } => {
            assert!(key_set.live);
            assert_eq!(node_key_signs_for_token, Some(true));
            assert_eq!(
                node_key_holder,
                Some(KeyHolder::Token {
                    token_id: "42".into()
                })
            );
        }
        other => panic!("{other:?}"),
    }
    let seen = t.seen.borrow();
    assert_eq!(seen[0]["params"][0]["to"], REGISTRY);
    assert_eq!(
        seen[0]["params"][0]["data"],
        format!("0x227f4e1b{}", hex::encode(token(42)))
    );
    assert_eq!(
        seen[1]["params"][0]["data"],
        format!("0xd2dc209c{}", "22".repeat(32))
    );

    // Another node's key: bound, but not here.
    let t = ByCall {
        answers: vec![
            (KEY_SET_OF, Ok(unhex(KEYSET_LIVE))),
            (KEY_HOLDER_OF, Ok(vec![0u8; 96])),
        ],
        seen: RefCell::new(vec![]),
    };
    match read_key_binding(&t, Some(REGISTRY), token(42), Some([0x99; 32])) {
        KeyBinding::Bound {
            node_key_signs_for_token,
            node_key_holder,
            ..
        } => {
            assert_eq!(node_key_signs_for_token, Some(false));
            assert_eq!(node_key_holder, Some(KeyHolder::None));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn not_bound_unknown_and_no_node_key_are_told_apart() {
    let t = ByCall {
        answers: vec![(KEY_SET_OF, Ok(unhex(KEYSET_NEVER)))],
        seen: RefCell::new(vec![]),
    };
    assert_eq!(
        read_key_binding(&t, Some(REGISTRY), token(7), Some([0x22; 32])),
        KeyBinding::NotBound
    );

    // A revert, a codeless registry and a malformed return are unknown, never "not bound".
    for answer in [Err(()), Ok(vec![]), Ok(vec![0u8; 64])] {
        let t = ByCall {
            answers: vec![(KEY_SET_OF, answer)],
            seen: RefCell::new(vec![]),
        };
        let r = read_key_binding(&t, Some(REGISTRY), token(7), None);
        assert!(matches!(r, KeyBinding::Unknown { .. }), "{r:?}");
    }

    // No node key yet: the set is reported, and whether this node signs is unknown (None).
    let t = ByCall {
        answers: vec![(KEY_SET_OF, Ok(unhex(KEYSET_LIVE)))],
        seen: RefCell::new(vec![]),
    };
    match read_key_binding(&t, Some(REGISTRY), token(42), None) {
        KeyBinding::Bound {
            node_key_signs_for_token,
            node_key_holder,
            ..
        } => {
            assert_eq!(node_key_signs_for_token, None);
            assert_eq!(node_key_holder, None);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        t.seen.borrow().len(),
        1,
        "no keyHolderOf call without a node key"
    );
}

#[test]
fn a_malformed_registry_address_is_unknown_and_calls_nothing() {
    let t = ByCall {
        answers: vec![],
        seen: RefCell::new(vec![]),
    };
    let r = read_key_binding(&t, Some("0x1234"), token(1), None);
    assert!(matches!(r, KeyBinding::Unknown { .. }), "{r:?}");
    assert!(t.seen.borrow().is_empty());
}

/// The registry comes from the embedded book's optional ValidatorRegistryV2 pin, which only the
/// TOK1B book carries. This build's book is r1007's, so the pin is absent.
#[test]
fn this_build_book_has_no_v2_registry_so_r1007_is_unchanged() {
    assert_eq!(crate::addresses::validator_registry_v2(), None);
    assert!(
        !crate::addresses::validator_registry().is_empty(),
        "the v1 registry pin is untouched"
    );
}

/// A TOK1B book that pins the v2 registry: the accessor returns it lowercased, and the read uses it.
#[test]
fn a_book_with_the_v2_pin_gives_the_read_its_registry() {
    let mut b: serde_json::Value =
        serde_json::from_str(include_str!("../../../addresses/40204.json")).expect("embedded book");
    b["addresses"]["ValidatorRegistryV2"] =
        serde_json::json!("0x00000000000000000000000000000000000000C3");
    crate::addresses::set_thread_test_book(&b.to_string()).expect("test book");
    assert_eq!(book_registry(), Some(REGISTRY));
    let t = ByCall {
        answers: vec![(KEY_SET_OF, Ok(unhex(KEYSET_NEVER)))],
        seen: RefCell::new(vec![]),
    };
    assert_eq!(
        read_key_binding(&t, book_registry(), token(1), None),
        KeyBinding::NotBound
    );
    crate::addresses::clear_thread_test_book();
    assert_eq!(book_registry(), None);
}
