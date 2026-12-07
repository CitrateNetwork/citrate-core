//! L2-WP15 part 2b: the devnet agent tools (lanes/L2 WP15: tools free at HIC-2/3, card at HIC-1,
//! denied at HIC-0; deploys open no ceremony; the devnet is never 40204). The "anvil" in the Unix
//! test is a fixture shell script and the JSON-RPC answers come from a scripted fixture.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

use super::devnet::{AnvilState, DevnetRpc, DevnetUrl};
use super::devnet_process::Devnet;
use super::devnet_tools::*;
use crate::lanes::l1::mcp_gateway::valid_tool_name;
use crate::lanes::l2::hic::action::{ActionClass, Harness};
use crate::lanes::l2::hic::engine::{evaluate, ApprovalRoute, SessionPolicy, Verdict};
use crate::lanes::l2::hic::level::{HicLevel, LevelRead};
use crate::lanes::l2::node_mcp_tools_deploy::Caller;

const SRC: &str = include_str!("devnet_tools.rs");
const DEV: &str = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";
const TX: &str = "0x2222222222222222222222222222222222222222222222222222222222222222";
const ADDR: &str = "0x5fbdb2315678afecb367f032d93f642f64180aa3";

fn caller(in_sandbox: bool) -> Caller<'static> {
    Caller {
        session_id: "s1",
        agent_id: "hermes",
        harness: Harness::Hermes,
        tainted: false,
        in_sandbox,
    }
}

fn policy(level: HicLevel) -> SessionPolicy {
    SessionPolicy {
        level: LevelRead::Set(level),
        envelope: None,
        worktree: Some(PathBuf::from("/work/s1")),
        caps: Default::default(),
    }
}

/// Answers like anvil and records every method.
struct AnvilAnswers {
    calls: Mutex<Vec<(String, Value)>>,
}

impl AnvilAnswers {
    fn new() -> Self {
        Self {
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
    fn sent(&self) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(m, _)| m == "eth_sendTransaction")
            .map(|(_, p)| p.clone())
            .collect()
    }
}

impl DevnetRpc for AnvilAnswers {
    fn request(&self, url: &DevnetUrl, method: &str, params: Value) -> Result<Value, String> {
        assert!(url.as_str().starts_with("http://127.0.0.1:"));
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((method.to_string(), params));
        Ok(match method {
            "eth_chainId" => json!("0x7a69"),
            "eth_accounts" => json!([DEV]),
            "eth_sendTransaction" => json!(TX),
            "eth_getTransactionReceipt" => json!({
                "transactionHash": TX, "status": "0x1", "blockNumber": "0x3", "contractAddress": ADDR,
            }),
            other => return Err(format!("unexpected {other}")),
        })
    }
}

fn scratch(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let d = std::env::temp_dir().join(format!(
        "l2-devnet-tools-{name}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&d).expect("scratch");
    d
}

#[test]
fn the_six_spec_tools_with_strict_schemas() {
    let names: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
    assert_eq!(
        names,
        [
            "devnet_status",
            "devnet_start",
            "devnet_stop",
            "devnet_reset",
            "devnet_deploy",
            "devnet_call"
        ]
    );
    for t in TOOLS {
        assert!(valid_tool_name(t.name), "{}", t.name);
        let s = (t.input_schema)();
        assert_eq!(s["additionalProperties"], json!(false), "{}", t.name);
        assert!(
            !t.description.contains('\u{2014}'),
            "no em-dash: {}",
            t.name
        );
    }
}

#[test]
fn every_request_names_the_devnet_chain_and_a_devnet_class() {
    for t in TOOLS {
        let r = hic_request(t.name, &caller(true)).expect("in catalog");
        assert_eq!(r.scope.chain_id, Some(31_337), "{}", t.name);
        assert_eq!(r.cost.wei, 0, "devnet value is not the member's money");
        let want = match t.name {
            "devnet_status" => ActionClass::ChainRead,
            "devnet_deploy" => ActionClass::DevnetDeploy,
            _ => ActionClass::DevnetTx,
        };
        assert_eq!(r.class, want, "{}", t.name);
        assert_eq!(
            r.effective_class(),
            want,
            "never a chain effect: {}",
            t.name
        );
    }
    assert!(hic_request("deploy_publish", &caller(true)).is_none());
}

#[test]
fn hic_levels_free_at_3_card_at_1_denied_at_0_and_never_a_ceremony() {
    for t in TOOLS {
        let req = hic_request(t.name, &caller(true)).expect("req");
        let read = t.name == "devnet_status";
        let v0 = evaluate(&policy(HicLevel::Observe), &req, 0);
        assert_eq!(
            matches!(v0, Verdict::Allow { .. }),
            read,
            "HIC-0 {}: {v0:?}",
            t.name
        );
        let v1 = evaluate(&policy(HicLevel::ApproveEach), &req, 0);
        if read {
            assert!(matches!(v1, Verdict::Allow { .. }));
        } else {
            assert!(
                matches!(
                    v1,
                    Verdict::Ask {
                        route: ApprovalRoute::ControlDecision,
                        ..
                    }
                ),
                "HIC-1 {}: {v1:?}",
                t.name
            );
        }
        let v3 = evaluate(&policy(HicLevel::Sandboxed), &req, 0);
        assert!(
            matches!(v3, Verdict::Allow { .. }),
            "HIC-3 {}: {v3:?}",
            t.name
        );
        for level in [
            HicLevel::Observe,
            HicLevel::ApproveEach,
            HicLevel::Envelope,
            HicLevel::Sandboxed,
        ] {
            let v = evaluate(&policy(level), &req, 0);
            assert!(
                !matches!(
                    v,
                    Verdict::Ask {
                        route: ApprovalRoute::SignatureCeremony,
                        ..
                    }
                ),
                "{} at {level:?}",
                t.name
            );
        }
    }
    // Outside the sandbox, HIC-3 runs as HIC-1: a card.
    let req = hic_request("devnet_deploy", &caller(false)).expect("req");
    assert!(matches!(
        evaluate(&policy(HicLevel::Sandboxed), &req, 0),
        Verdict::Ask { .. }
    ));
}

#[test]
fn deploy_and_call_refuse_while_the_devnet_is_not_running() {
    let devnet = Devnet::default();
    let dir = scratch("stopped");
    let rpc = AnvilAnswers::new();
    let env = DevnetEnv {
        devnet: &devnet,
        anvil: AnvilState::NotFound,
        dir: &dir,
        rpc: &rpc,
        ready_wait: Duration::from_secs(1),
    };
    for (tool, args) in [
        ("devnet_deploy", json!({ "initCode": "0x6000" })),
        ("devnet_call", json!({ "to": ADDR, "data": "0x" })),
    ] {
        let err = call_devnet_tool(&env, tool, &args)
            .expect("in catalog")
            .expect_err("not running");
        assert!(err.contains("not running"), "{err}");
    }
    assert!(rpc.methods().is_empty(), "nothing was sent");
    let st = call_devnet_tool(&env, "devnet_status", &json!({}))
        .expect("in catalog")
        .expect("status");
    assert_eq!(st["running"], json!(false));
    assert_eq!(st["anvilFound"], json!(false));
    assert!(call_devnet_tool(&env, "deploy_publish", &json!({})).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn arguments_outside_the_schema_are_refused() {
    let devnet = Devnet::default();
    let dir = scratch("args");
    let rpc = AnvilAnswers::new();
    let env = DevnetEnv {
        devnet: &devnet,
        anvil: AnvilState::NotFound,
        dir: &dir,
        rpc: &rpc,
        ready_wait: Duration::from_secs(1),
    };
    for (tool, args) in [
        ("devnet_status", json!({ "x": 1 })),
        ("devnet_start", json!({ "rpc": "http://127.0.0.1:8545" })),
        (
            "devnet_deploy",
            json!({ "initCode": "0x6000", "chainId": 40204 }),
        ),
        ("devnet_deploy", json!({ "initCode": 5 })),
        (
            "devnet_call",
            json!({ "to": ADDR, "data": "0x", "valueWei": "-1" }),
        ),
        (
            "devnet_call",
            json!({ "to": ADDR, "data": "0x", "valueWei": "1e18" }),
        ),
        (
            "devnet_call",
            json!({ "to": ADDR, "data": "0x", "from": DEV }),
        ),
    ] {
        assert!(
            call_devnet_tool(&env, tool, &args)
                .expect("in catalog")
                .is_err(),
            "{tool} {args}"
        );
    }
    assert!(rpc.methods().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn start_deploy_call_stop_on_the_devnet_opens_no_ceremony() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("flow");
    let bin = dir.join("anvil");
    std::fs::write(&bin, "#!/bin/sh\nexec sleep 30\n").expect("fixture");
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let devnet = Devnet::default();
    let rpc = AnvilAnswers::new();
    let env = DevnetEnv {
        devnet: &devnet,
        anvil: AnvilState::Found(bin),
        dir: &dir,
        rpc: &rpc,
        ready_wait: Duration::from_secs(10),
    };
    let st = call_devnet_tool(&env, "devnet_start", &json!({}))
        .expect("tool")
        .expect("started");
    assert_eq!(st["running"], json!(true));
    assert_eq!(st["chainId"], json!(31_337));
    let dep = call_devnet_tool(
        &env,
        "devnet_deploy",
        &json!({ "initCode": "0x6080604052" }),
    )
    .expect("tool")
    .expect("deployed");
    assert_eq!(dep["contractAddress"], json!(ADDR));
    assert_eq!(dep["chainId"], json!(31_337));
    assert_eq!(dep["success"], json!(true));
    let call = call_devnet_tool(
        &env,
        "devnet_call",
        &json!({ "to": ADDR, "data": "0x40c10f19", "valueWei": "5" }),
    )
    .expect("tool")
    .expect("called");
    assert_eq!(call["txHash"], json!(TX));
    let sent = rpc.sent();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0][0]["from"],
        json!(DEV),
        "anvil's own dev account sends"
    );
    assert_eq!(sent[1][0]["value"], json!("0x5"));
    // The chain id is read again before each send (part 1's rule).
    let m = rpc.methods();
    let sends: Vec<usize> = m
        .iter()
        .enumerate()
        .filter(|(_, x)| *x == "eth_sendTransaction")
        .map(|(i, _)| i)
        .collect();
    for i in sends {
        assert!(
            m[..i].iter().rev().take(3).any(|x| x == "eth_chainId"),
            "{m:?}"
        );
    }
    let st = call_devnet_tool(&env, "devnet_stop", &json!({}))
        .expect("tool")
        .expect("stopped");
    assert_eq!(st["running"], json!(false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn devnet_tools_never_reach_custody_or_signing() {
    for (n, line) in SRC.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let l = line.to_lowercase();
        for word in [
            "custody",
            "ceremony",
            "wallet",
            "private_key",
            "signer",
            "sign_",
            "40204",
        ] {
            assert!(
                !l.contains(word),
                "devnet_tools.rs:{}: {word}: {line}",
                n + 1
            );
        }
    }
}
