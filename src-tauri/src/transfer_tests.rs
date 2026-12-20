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
    /// A member's smart wallet: CitrateWalletFactory's ERC1967 proxy whose implementation slot
    /// holds the factory's `implementation()` (receive() is empty, so a plain transfer credits it).
    const SMART_WALLET: &str = "0x2222222222222222222222222222222222222222";
    /// The same proxy code pointing at another implementation.
    const OTHER_PROXY: &str = "0x3333333333333333333333333333333333333333";
    /// The live factory's `implementation()` on r1007 (eth_call, read-only, 2026-11-30), equal to
    /// the SDK book's CitrateWallet.
    const WALLET_IMPL: &str = "0x2d742b98d867fc7363f530dd6d756622e4eb768d";
    const OTHER_IMPL: &str = "0x4444444444444444444444444444444444444444";

    fn word(addr: &str) -> String {
        format!("0x{}{}", "00".repeat(12), &addr[2..])
    }

    /// Answers eth_getCode (code at the two contracts, none elsewhere) and eth_estimateGas, and
    /// records every method in order.
    struct BookNode {
        code_fails: bool,
        slot_fails: bool,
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
                    } else if a == SMART_WALLET || a == OTHER_PROXY {
                        json!(CITRATE_WALLET_PROXY_RUNTIME)
                    } else {
                        json!("0x")
                    }
                }
                "eth_getStorageAt" if self.slot_fails => {
                    return Ok(json!({"jsonrpc": "2.0", "id": body["id"], "error": {"code": -32000, "message": "unavailable"}}))
                }
                "eth_getStorageAt" => {
                    assert_eq!(body["params"][1], json!(ERC1967_IMPLEMENTATION_SLOT));
                    let a = body["params"][0].as_str().unwrap_or("").to_ascii_lowercase();
                    json!(word(if a == SMART_WALLET { WALLET_IMPL } else { OTHER_IMPL }))
                }
                "eth_call" => {
                    // Only ever the factory the book names: never an empty or other `to`.
                    let to = body["params"][0]["to"].as_str().map(str::to_ascii_lowercase);
                    let factory = crate::addresses::citrate_wallet_factory();
                    if factory.is_empty() || to.as_deref() != Some(factory) {
                        return Err(RpcError::Node(format!("eth_call to {to:?}, not the book's factory")));
                    }
                    json!(word(WALLET_IMPL))
                }
                "eth_estimateGas" => json!("0x5208"),
                other => return Err(RpcError::Node(format!("unexpected {other}"))),
            };
            Ok(json!({"jsonrpc": "2.0", "id": body["id"], "result": result}))
        }
    }

    /// The r1007 book (src/fl/fixtures/r1007-book.json), which names a CitrateWalletFactory, on
    /// this thread until the guard drops. The shipped TOK1B book names none.
    struct FactoryBook;
    impl FactoryBook {
        fn set() -> Self {
            crate::addresses::set_thread_test_book(include_str!("../../src/fl/fixtures/r1007-book.json"))
                .expect("the r1007 book fixture loads");
            assert_eq!(crate::addresses::citrate_wallet_factory(), R1007_FACTORY, "the book names the factory");
            FactoryBook
        }
    }
    impl Drop for FactoryBook {
        fn drop(&mut self) {
            crate::addresses::clear_thread_test_book();
        }
    }
    /// CitrateWalletFactory in the r1007 book fixture.
    const R1007_FACTORY: &str = "0x6ee3b59099c9c812cdf1c9e7e6ff166b2558434c";

    fn node(code_fails: bool) -> RpcClient<BookNode> {
        RpcClient::with_transport(BookNode { code_fails, slot_fails: false, methods: RefCell::default() })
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
        assert_eq!(
            CONTRACT_RECIPIENT,
            "This address is a contract, so a plain transfer to it may never be credited to anyone. \
             Use the contract's own deposit function instead."
        );
        assert!(!CONTRACT_RECIPIENT.contains('\u{2014}'));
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

    // R5 B1 (2026-11-30): a member's smart wallet is a contract that accepts a plain transfer.

    #[test]
    fn value_to_a_citrate_wallet_is_built() {
        let _book = FactoryBook::set();
        let rpc = node(false);
        let intent = transfer_intent(&rpc, FROM, SMART_WALLET, 5).expect("smart wallet");
        assert_eq!(
            *rpc.transport().methods.borrow(),
            ["eth_getCode", "eth_getStorageAt", "eth_call", "eth_estimateGas"]
        );
        let (tx, _) = crate::txdecode::decode_transaction(&intent.raw).expect("decodes");
        assert_eq!(tx.value, 5);
    }

    #[test]
    fn the_same_proxy_code_for_another_implementation_is_refused() {
        let _book = FactoryBook::set();
        let rpc = node(false);
        let err = transfer_intent(&rpc, FROM, OTHER_PROXY, 5).expect_err("other implementation");
        assert_eq!(err, CONTRACT_RECIPIENT);
        assert!(!rpc.transport().methods.borrow().contains(&"eth_estimateGas".to_string()));
    }

    #[test]
    fn an_unreadable_implementation_slot_is_refused() {
        let _book = FactoryBook::set();
        let rpc = RpcClient::with_transport(BookNode {
            code_fails: false,
            slot_fails: true,
            methods: RefCell::default(),
        });
        let err = transfer_intent(&rpc, FROM, SMART_WALLET, 5).expect_err("fail closed");
        assert!(err.contains("could not check the recipient"), "{err}");
    }

    // The shipped book (TOK1B genesis) names no CitrateWalletFactory, so no address is a member
    // wallet on this network: the wallet proxy code is refused as a contract at once, with no
    // storage or factory read.
    #[test]
    fn with_no_factory_in_the_book_the_wallet_proxy_is_refused_without_a_wallet_read() {
        assert_eq!(crate::addresses::citrate_wallet_factory(), "", "the shipped book names no factory");
        for to in [SMART_WALLET, OTHER_PROXY] {
            let rpc = node(false);
            let err = transfer_intent(&rpc, FROM, to, 5).expect_err("no member wallet on this network");
            assert_eq!(err, CONTRACT_RECIPIENT);
            assert_eq!(*rpc.transport().methods.borrow(), ["eth_getCode"], "no wallet read, no estimate");
        }
        // A recipient without code is still built under the same book.
        let rpc = node(false);
        transfer_intent(&rpc, FROM, PLAIN, 5).expect("plain account");
        assert_eq!(*rpc.transport().methods.borrow(), ["eth_getCode", "eth_estimateGas"]);
    }

    // The accepted path asks the factory the book names, and only it.
    #[test]
    fn the_wallet_check_reads_the_factory_the_book_names() {
        let book = FactoryBook::set();
        let rpc = node(false);
        transfer_intent(&rpc, FROM, SMART_WALLET, 5).expect("smart wallet");
        assert_eq!(
            *rpc.transport().methods.borrow(),
            ["eth_getCode", "eth_getStorageAt", "eth_call", "eth_estimateGas"]
        );
        drop(book);
        // Back on the shipped book the same recipient is refused.
        let rpc = node(false);
        assert_eq!(transfer_intent(&rpc, FROM, SMART_WALLET, 5).expect_err("no factory"), CONTRACT_RECIPIENT);
    }

    #[test]
    fn the_wallet_proxy_definition_is_the_factory_one() {
        // One definition with citrate-sdk-python (identity.wallet): Solady LibClone's ERC1967
        // proxy runtime, its codehash (LibClone.ERC1967_CODE_HASH) and the ERC1967 slot.
        assert_eq!(
            CITRATE_WALLET_PROXY_RUNTIME,
            "0x363d3d373d3d363d7f360894a13ba1a3210667c828492db98dca3e2076\
             cc3735a920a3ca505d382bbc545af43d6000803e6038573d6000fd5b3d6000f3"
        );
        use sha3::{Digest, Keccak256};
        let code = hex::decode(&CITRATE_WALLET_PROXY_RUNTIME[2..]).expect("hex");
        assert_eq!(
            format!("0x{}", hex::encode(Keccak256::digest(&code))),
            "0xaaa52c8cc8a0e3fd27ce756cc6b4e70c51423e9b597b11f32d3e49f8b1fc890d"
        );
        assert_eq!(
            ERC1967_IMPLEMENTATION_SLOT,
            "0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc"
        );
    }
}
