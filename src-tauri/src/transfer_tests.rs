// @rule8 — the native-transfer intent builder. The load-bearing property is that
// the `raw` JSON a Send produces DECODES (via the same txdecode B1.4 uses) to the
// exact native transfer the human intended — right recipient, exact value (no
// truncation), no calldata, the estimated gas. If this drifts, the ceremony would sign
// a different tx than the user approved.
use super::*;

#[test]
fn validate_address_canonicalizes_and_rejects_malformed() {
    assert_eq!(
        validate_address("0x9858EFFD232B4033E47D90003D41EC34ECAEDA94").unwrap(),
        "0x9858effd232b4033e47d90003d41ec34ecaeda94",
        "canonical lowercased 0x form"
    );
    assert!(validate_address("0x1234").is_err(), "too short");
    assert!(validate_address("notanaddr").is_err(), "no 0x / not hex");
    assert!(
        validate_address("0xZZ58effd232b4033e47d90003d41ec34ecaeda94").is_err(),
        "non-hex digits"
    );
}

#[test]
fn transfer_json_decodes_to_the_expected_native_transfer() {
    let value: u128 = 1_500_000_000_000_000_000; // 1.5 SALT
    let json = encode_transfer_json(
        "0x9858effd232b4033e47d90003d41ec34ecaeda94",
        "0x1111111111111111111111111111111111111111",
        value,
        26_250,
    );
    let (parsed, display) =
        crate::txdecode::decode_transaction(&json).expect("native-transfer json must decode");
    assert_eq!(parsed.value, value, "value round-trips exactly (no truncation)");
    assert_eq!(parsed.to, Some([0x11u8; 20]), "to = recipient");
    assert!(parsed.data.is_empty(), "native transfer carries no calldata");
    assert_eq!(parsed.gas_limit, Some(26_250), "the gas it was built with (money_gas)");
    assert_eq!(
        parsed.from.as_deref(),
        Some("0x9858effd232b4033e47d90003d41ec34ecaeda94"),
        "from = the sending vault wallet"
    );
    // The human-facing decode surfaces the real recipient (not fabricated).
    assert!(
        display.destination.to_ascii_lowercase().contains("1111"),
        "recipient surfaced in the decoded action: {}",
        display.destination
    );
}

#[test]
fn transfer_json_handles_a_large_value_beyond_u64() {
    // 32,000 SALT ~ 3.2e22 wei — beyond u64; must survive the 0x-hex round-trip.
    let value: u128 = 32_000u128 * 1_000_000_000_000_000_000u128;
    let json = encode_transfer_json(
        "0x9858effd232b4033e47d90003d41ec34ecaeda94",
        "0x2222222222222222222222222222222222222222",
        value,
        26_250,
    );
    let (parsed, _display) =
        crate::txdecode::decode_transaction(&json).expect("large-value json must decode");
    assert_eq!(parsed.value, value, "u128 value beyond u64 round-trips exactly");
}


// A plain value transfer (no calldata) to an address that holds code is refused before any gas
// estimate or ceremony: the member is pointed at the contract's own deposit function instead.
mod contract_recipient {
    use super::*;
    use crate::rpc::{RpcClient, RpcError, RpcTransport};
    use serde_json::{json, Value};
    use std::cell::RefCell;

    const FROM: &str = "0x9858effd232b4033e47d90003d41ec34ecaeda94";
    /// The live 40204 book (citrate-chain contracts/addresses/40204.json, r1007): WrappedSALT and
    /// EntryPoint, both contracts.
    const WRAPPED_SALT: &str = "0xaa918302b94a4b0e75e01e019cc6b819b4f7c906";
    const ENTRY_POINT: &str = "0x97d5391a647429233e202f99231743c53a648f3c";
    const PLAIN: &str = "0x1111111111111111111111111111111111111111";

    /// Answers eth_getCode (code at the two contracts, none elsewhere) and eth_estimateGas, and
    /// records every method in order.
    struct BookNode {
        code_fails: bool,
        methods: RefCell<Vec<String>>,
    }

    impl RpcTransport for BookNode {
        fn call(&self, body: Value) -> Result<Value, RpcError> {
            let m = body["method"].as_str().unwrap_or("").to_string();
            self.methods.borrow_mut().push(m.clone());
            let result = match m.as_str() {
                "eth_getCode" if self.code_fails => {
                    return Ok(json!({"jsonrpc": "2.0", "id": body["id"], "error": {"code": -32000, "message": "unavailable"}}))
                }
                "eth_getCode" => {
                    let a = body["params"][0].as_str().unwrap_or("").to_ascii_lowercase();
                    if a == WRAPPED_SALT || a == ENTRY_POINT {
                        json!("0x6080604052348015600f57600080fd5b50")
                    } else {
                        json!("0x")
                    }
                }
                "eth_estimateGas" => json!("0x5208"),
                other => return Err(RpcError::Node(format!("unexpected {other}"))),
            };
            Ok(json!({"jsonrpc": "2.0", "id": body["id"], "result": result}))
        }
    }

    fn node(code_fails: bool) -> RpcClient<BookNode> {
        RpcClient::with_transport(BookNode { code_fails, methods: RefCell::default() })
    }

    #[test]
    fn value_to_the_wrapped_salt_and_entry_point_book_entries_is_refused() {
        for to in [WRAPPED_SALT, ENTRY_POINT] {
            let rpc = node(false);
            let err = transfer_intent(&rpc, FROM, to, 1_000_000_000_000_000_000)
                .expect_err("a plain transfer to a contract is refused");
            assert_eq!(err, CONTRACT_RECIPIENT);
            assert_eq!(*rpc.transport().methods.borrow(), ["eth_getCode"], "refused before any estimate");
        }
        assert_eq!(CONTRACT_RECIPIENT, "This address is a contract. Use its deposit function instead.");
    }

    #[test]
    fn value_to_an_account_without_code_is_built_as_before() {
        let rpc = node(false);
        let intent = transfer_intent(&rpc, FROM, PLAIN, 5).expect("plain account");
        assert_eq!(*rpc.transport().methods.borrow(), ["eth_getCode", "eth_estimateGas"]);
        let (tx, _) = crate::txdecode::decode_transaction(&intent.raw).expect("decodes");
        assert_eq!(tx.value, 5);
        assert!(tx.data.is_empty());
    }

    #[test]
    fn a_recipient_whose_code_cannot_be_read_is_refused() {
        let rpc = node(true);
        let err = transfer_intent(&rpc, FROM, PLAIN, 5).expect_err("fail closed");
        assert!(err.contains("could not check the recipient"), "{err}");
        assert_eq!(*rpc.transport().methods.borrow(), ["eth_getCode"]);
    }
}
