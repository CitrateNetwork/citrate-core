//! L2-WP15 part 2b (planset v060, lanes/L2_HIC_SANDBOX_DEPLOY.md WP15, AR-E3.1, F-6): **the local
//! devnet as agent tools.** `devnet_status`, `devnet_start`, `devnet_stop`, `devnet_reset`,
//! `devnet_deploy` (`DevnetDeploy`) and `devnet_call` (`DevnetTx`), over the process part 2a
//! starts (`devnet_process::Devnet`) and part 1's guarded sends (`devnet::devnet_deploy`,
//! `devnet::devnet_call`).
//!
//! HIC: every call passes the engine first ([`hic_request`]). The request always names chain
//! 31337, so `effective_class` keeps it a devnet class (never a chain effect): free at HIC-3
//! inside the sandbox, within the envelope at HIC-2, a card at HIC-1, denied at HIC-0;
//! `devnet_status` is a read. Its cost carries no wei: devnet value is anvil's play money, and no
//! key, custody slot or signature is reached (part 1's source scan; this file's too).
//!
//! Status: implemented and unit-tested, not wired. As with L2-WP14's `node_mcp_tools_deploy`,
//! L1 includes [`TOOLS`] in the gateway catalog and calls [`hic_request`] and `engine::decide`
//! before [`call_devnet_tool`].
//!
//! Rule 7, data sources: the anvil process this app started and its JSON-RPC (`eth_chainId`,
//! `eth_accounts`, `eth_sendTransaction`, `eth_getTransactionReceipt`), anvil on the toolchain
//! search path.
#![cfg_attr(not(test), allow(dead_code))]

use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

use super::devnet::{
    devnet_call, devnet_deploy, AnvilState, DevnetReceipt, DevnetRpc, DEVNET_CHAIN_ID,
};
use super::devnet_process::{Devnet, DevnetStatus};
use crate::lanes::l2::hic::action::{ActionClass, ActionCost, ActionRequest, ActionScope};
use crate::lanes::l2::node_mcp_tools_deploy::Caller;
use crate::node_mcp_tools::{ToolDef, ToolKind};

pub(crate) const DEVNET_STATUS: &str = "devnet_status";
pub(crate) const DEVNET_START: &str = "devnet_start";
pub(crate) const DEVNET_STOP: &str = "devnet_stop";
pub(crate) const DEVNET_RESET: &str = "devnet_reset";
pub(crate) const DEVNET_DEPLOY: &str = "devnet_deploy";
pub(crate) const DEVNET_CALL: &str = "devnet_call";

/// Hex characters accepted for init code or call data (part 1 checks the bytes again).
const MAX_HEX_ARG: usize = 2 + 2 * 512 * 1024;
/// The largest value a call may carry, as decimal digits (u128).
const MAX_VALUE_DIGITS: usize = 39;

fn schema(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}
fn empty_schema() -> Value {
    schema(json!({}), &[])
}
fn deploy_schema() -> Value {
    schema(
        json!({ "initCode": { "type": "string", "maxLength": MAX_HEX_ARG, "description": "0x creation bytecode" } }),
        &["initCode"],
    )
}
fn call_schema() -> Value {
    schema(
        json!({
            "to": { "type": "string", "maxLength": 42 },
            "data": { "type": "string", "maxLength": MAX_HEX_ARG },
            "valueWei": { "type": "string", "maxLength": MAX_VALUE_DIGITS, "description": "decimal, devnet value only" },
        }),
        &["to", "data"],
    )
}

pub(crate) const TOOLS: &[ToolDef] = &[
    ToolDef { name: DEVNET_STATUS, title: "Local devnet status", kind: ToolKind::Read, input_schema: empty_schema,
        description: "Whether anvil is on this machine and whether the local devnet (chain 31337, this computer only) is running, with its RPC address." },
    ToolDef { name: DEVNET_START, title: "Start the local devnet", kind: ToolKind::Action, input_schema: empty_schema,
        description: "Start the local devnet: anvil on this computer, chain 31337, free to use, never Citrate's network. Nothing is signed with any key of the member's." },
    ToolDef { name: DEVNET_STOP, title: "Stop the local devnet", kind: ToolKind::Action, input_schema: empty_schema,
        description: "Stop the local devnet. Its state is kept for the next start." },
    ToolDef { name: DEVNET_RESET, title: "Reset the local devnet", kind: ToolKind::Action, input_schema: empty_schema,
        description: "Stop the local devnet and delete its saved state, so the next start is a fresh chain." },
    ToolDef { name: DEVNET_DEPLOY, title: "Deploy to the local devnet", kind: ToolKind::Action, input_schema: deploy_schema,
        description: "Deploy creation bytecode to the running local devnet from anvil's own dev account. Returns the contract address and receipt. Contracts that need Citrate precompiles do not run here." },
    ToolDef { name: DEVNET_CALL, title: "Call a contract on the local devnet", kind: ToolKind::Action, input_schema: call_schema,
        description: "Send a transaction to a contract on the running local devnet from anvil's own dev account. Returns the receipt." },
];

/// The HIC request for one call (`None` for a tool not in this catalog). The chain is always the
/// devnet's, so no devnet tool becomes a chain effect.
pub(crate) fn hic_request(tool: &str, caller: &Caller<'_>) -> Option<ActionRequest> {
    let class = match tool {
        DEVNET_STATUS => ActionClass::ChainRead,
        DEVNET_DEPLOY => ActionClass::DevnetDeploy,
        DEVNET_START | DEVNET_STOP | DEVNET_RESET | DEVNET_CALL => ActionClass::DevnetTx,
        _ => return None,
    };
    Some(ActionRequest {
        session_id: caller.session_id.to_string(),
        agent_id: caller.agent_id.to_string(),
        harness: caller.harness.clone(),
        class,
        scope: ActionScope {
            chain_id: Some(DEVNET_CHAIN_ID),
            tool: Some(tool.to_string()),
            ..Default::default()
        },
        cost: ActionCost {
            ops: 1,
            ..Default::default()
        },
        tainted: caller.tainted,
        in_sandbox: caller.in_sandbox,
        command_checked: false,
        summary: format!("{tool} on the local devnet (chain {DEVNET_CHAIN_ID})"),
    })
}

fn object<'a>(
    tool: &str,
    args: &'a Value,
    allowed: &[&str],
) -> Result<&'a serde_json::Map<String, Value>, String> {
    let o = args
        .as_object()
        .ok_or_else(|| format!("{tool} takes an object"))?;
    if let Some(k) = o.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(format!("{tool} has no argument {k}"));
    }
    Ok(o)
}

fn text<'a>(
    tool: &str,
    o: &'a serde_json::Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<Option<&'a str>, String> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.len() > max => Err(format!("{tool} {key} is too long")),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("{tool} {key} must be text")),
    }
}

fn status_json(s: &DevnetStatus) -> Value {
    json!({ "anvilFound": s.anvil_found, "anvil": s.anvil, "running": s.running, "url": s.url, "chainId": s.chain_id })
}

fn receipt_json(r: &DevnetReceipt) -> Value {
    json!({
        "chainId": DEVNET_CHAIN_ID,
        "txHash": r.tx_hash,
        "success": r.success,
        "blockNumber": r.block_number,
        "contractAddress": r.contract_address,
    })
}

/// Where the devnet lives and what it talks to (from the app; fixtures in tests).
pub(crate) struct DevnetEnv<'a> {
    pub devnet: &'a Devnet,
    pub anvil: AnvilState,
    pub dir: &'a Path,
    pub rpc: &'a dyn DevnetRpc,
    pub ready_wait: Duration,
}

/// Run one devnet tool after the HIC engine allowed it. `None` for a tool not in this catalog.
pub(crate) fn call_devnet_tool(
    env: &DevnetEnv<'_>,
    tool: &str,
    args: &Value,
) -> Option<Result<Value, String>> {
    let run = || -> Result<Value, String> {
        match tool {
            DEVNET_STATUS => {
                object(tool, args, &[])?;
                Ok(status_json(&env.devnet.status(&env.anvil)))
            }
            DEVNET_START => {
                object(tool, args, &[])?;
                Ok(status_json(&env.devnet.start(
                    &env.anvil,
                    env.dir,
                    env.rpc,
                    env.ready_wait,
                )?))
            }
            DEVNET_STOP => {
                object(tool, args, &[])?;
                env.devnet.stop();
                Ok(status_json(&env.devnet.status(&env.anvil)))
            }
            DEVNET_RESET => {
                object(tool, args, &[])?;
                env.devnet.reset(env.dir)?;
                Ok(status_json(&env.devnet.status(&env.anvil)))
            }
            DEVNET_DEPLOY => {
                let o = object(tool, args, &["initCode"])?;
                let code = text(tool, o, "initCode", MAX_HEX_ARG)?
                    .ok_or("devnet_deploy needs initCode")?;
                let url = env.devnet.url().ok_or(NOT_RUNNING)?;
                Ok(receipt_json(&devnet_deploy(env.rpc, &url, code)?))
            }
            DEVNET_CALL => {
                let o = object(tool, args, &["to", "data", "valueWei"])?;
                let to = text(tool, o, "to", 42)?.ok_or("devnet_call needs to")?;
                let data = text(tool, o, "data", MAX_HEX_ARG)?.ok_or("devnet_call needs data")?;
                let value = match text(tool, o, "valueWei", MAX_VALUE_DIGITS)? {
                    None => 0,
                    Some(v) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => v
                        .parse::<u128>()
                        .map_err(|_| "devnet_call valueWei is too large".to_string())?,
                    Some(_) => return Err("devnet_call valueWei must be a decimal number".into()),
                };
                let url = env.devnet.url().ok_or(NOT_RUNNING)?;
                Ok(receipt_json(&devnet_call(env.rpc, &url, to, data, value)?))
            }
            _ => Err(String::new()),
        }
    };
    TOOLS.iter().any(|t| t.name == tool).then(run)
}

const NOT_RUNNING: &str = "the local devnet is not running; start it with devnet_start";
