//! L2-WP15 part 1: the local devnet's guard rails (`lanes/L2_HIC_SANDBOX_DEPLOY.md` WP15 RED
//! list: `devnet_refuses_chain_40204`, `devnet_rpc_must_be_loopback`,
//! `devnet_chain_id_checked_before_every_send`, `devnet_deploy_opens_no_ceremony`,
//! `devnet_never_reads_custody`, `anvil_not_found_is_an_honest_state`; `devnet_stops_with_app`
//! comes with the process manager, part 2).

use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};

use super::devnet::*;

const DEV: &str = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";
const TX: &str = "0x1111111111111111111111111111111111111111111111111111111111111111";
const ADDR: &str = "0x5fbdb2315678afecb367f032d93f642f64180aa3";

/// Answers JSON-RPC from a script and records every method, in order.
struct Fake {
    chain_ids: Mutex<Vec<&'static str>>,
    calls: Mutex<Vec<(String, Value)>>,
}

impl Fake {
    /// Every `eth_chainId` answers the next of `ids` (the last one repeats).
    fn new(ids: &[&'static str]) -> Self {
        let mut v = ids.to_vec();
        v.reverse();
        Fake {
            chain_ids: Mutex::new(v),
            calls: Mutex::new(Vec::new()),
        }
    }
    fn methods(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(m, _)| m.clone())
            .collect()
    }
}

impl DevnetRpc for Fake {
    fn request(&self, _: &DevnetUrl, method: &str, params: Value) -> Result<Value, String> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((method.to_string(), params));
        Ok(match method {
            "eth_chainId" => {
                let mut ids = self.chain_ids.lock().unwrap_or_else(|e| e.into_inner());
                let id = if ids.len() > 1 {
                    ids.pop()
                } else {
                    ids.last().copied()
                };
                json!(id.unwrap_or("0x7a69"))
            }
            "eth_accounts" => json!([DEV]),
            "eth_sendTransaction" => json!(TX),
            "eth_getTransactionReceipt" => json!({
                "transactionHash": TX, "status": "0x1", "blockNumber": "0x2",
                "contractAddress": ADDR,
            }),
            other => return Err(format!("unexpected {other}")),
        })
    }
}

fn url() -> DevnetUrl {
    parse_devnet_url("http://127.0.0.1:8545").expect("url")
}

#[test]
fn devnet_rpc_must_be_loopback() {
    for ok in [
        "http://127.0.0.1:8545",
        "http://localhost:18545/",
        "http://[::1]:8545",
    ] {
        assert!(parse_devnet_url(ok).is_ok(), "{ok}");
    }
    for bad in [
        "https://127.0.0.1:8545",
        "http://10.0.0.2:8545",
        "http://127.0.0.1.evil.com:8545",
        "http://127.0.0.1:8545@evil.com",
        "http://user:pw@127.0.0.1:8545",
        "http://127.0.0.1",
        "http://127.0.0.1:0",
        "http://127.0.0.1:8545/rpc?x=1",
        "https://rpc.citrate.ai",
        "",
    ] {
        assert!(parse_devnet_url(bad).is_err(), "{bad}");
    }
}

#[test]
fn devnet_refuses_chain_40204() {
    // 40204 = 0x9d0c. Refused before any transaction is sent.
    let rpc = Fake::new(&["0x9d0c"]);
    let err = devnet_deploy(&rpc, &url(), "0x6080").expect_err("40204");
    assert!(err.contains("40204"), "{err}");
    assert!(!rpc.methods().iter().any(|m| m == "eth_sendTransaction"));
    // Any chain other than the devnet's own is refused too.
    let rpc = Fake::new(&["0x1"]);
    assert!(devnet_deploy(&rpc, &url(), "0x6080").is_err());
    assert!(!rpc.methods().iter().any(|m| m == "eth_sendTransaction"));
}

#[test]
fn devnet_chain_id_checked_before_every_send() {
    let rpc = Fake::new(&["0x7a69"]);
    let r = devnet_deploy(&rpc, &url(), "0x6080").expect("deploy");
    assert_eq!(r.contract_address.as_deref(), Some(ADDR));
    assert!(r.success);
    let to = r.contract_address.clone().expect("address");
    devnet_call(&rpc, &url(), &to, "0xa0712d68", 0).expect("call");
    let m = rpc.methods();
    // Every eth_sendTransaction is immediately preceded by an eth_chainId answer of 31337.
    for (i, name) in m.iter().enumerate() {
        if name == "eth_sendTransaction" {
            assert_eq!(m[i - 1], "eth_chainId", "{m:?}");
        }
    }
    assert_eq!(m.iter().filter(|x| *x == "eth_sendTransaction").count(), 2);
    // The chain changed under us between two sends: the second is refused.
    let rpc = Fake::new(&["0x7a69", "0x9d0c"]);
    devnet_deploy(&rpc, &url(), "0x6080").expect("first");
    assert!(devnet_call(&rpc, &url(), ADDR, "0x", 0).is_err());
    assert_eq!(
        rpc.methods()
            .iter()
            .filter(|x| *x == "eth_sendTransaction")
            .count(),
        1
    );
}

#[test]
fn devnet_deploy_opens_no_ceremony() {
    // The devnet sends from anvil's own unlocked dev account: only these four methods are ever
    // called, and none of them signs (no eth_sign*, no raw transaction).
    let rpc = Fake::new(&["0x7a69"]);
    devnet_deploy(&rpc, &url(), "0x6080").expect("deploy");
    for m in rpc.methods() {
        assert!(
            [
                "eth_chainId",
                "eth_accounts",
                "eth_sendTransaction",
                "eth_getTransactionReceipt"
            ]
            .contains(&m.as_str()),
            "{m}"
        );
    }
    let calls = rpc.calls.lock().unwrap_or_else(|e| e.into_inner());
    let sent = calls
        .iter()
        .find(|(m, _)| m == "eth_sendTransaction")
        .expect("sent");
    assert_eq!(sent.1[0]["from"], DEV);
    assert_eq!(sent.1[0]["data"], "0x6080");
    // Bad input is refused before anything is sent.
    drop(calls);
    let rpc = Fake::new(&["0x7a69"]);
    for bad in ["", "0x", "6080", "0x608", "0xzz"] {
        assert!(devnet_deploy(&rpc, &url(), bad).is_err(), "{bad:?}");
    }
    assert!(devnet_call(&rpc, &url(), "0x1234", "0x", 0).is_err());
    assert!(rpc.methods().is_empty(), "{:?}", rpc.methods());
}

#[test]
fn devnet_never_reads_custody() {
    // Source scan: the devnet module names no custody, wallet, ceremony or signing path in code.
    let src = include_str!("devnet.rs");
    for (n, line) in src.lines().enumerate() {
        let code = line.trim_start();
        if code.starts_with("//") {
            continue;
        }
        let l = code.to_ascii_lowercase();
        for word in [
            "custody",
            "ceremony",
            "wallet",
            "keyring",
            "eth_sign",
            "personal_sign",
            "sendrawtransaction",
            "signer",
        ] {
            assert!(!l.contains(word), "devnet.rs:{}: {word}: {line}", n + 1);
        }
    }
}

#[test]
fn anvil_not_found_is_an_honest_state() {
    let dir = std::env::temp_dir().join(format!("citrate-devnet-anvil-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = vec![dir.clone(), PathBuf::from("/nonexistent-citrate")];
    let none = find_anvil(&path);
    assert_eq!(none, AnvilState::NotFound);
    assert!(none.label().contains("not found"), "{}", none.label());
    let anvil = dir.join(if cfg!(windows) { "anvil.exe" } else { "anvil" });
    std::fs::write(&anvil, b"x").expect("write");
    let found = find_anvil(&path);
    assert_eq!(found, AnvilState::Found(anvil));
    assert!(found.label().contains("found"), "{}", found.label());
    let _ = std::fs::remove_dir_all(&dir);
}
