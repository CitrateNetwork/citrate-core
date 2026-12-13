//! A real ACP agent for the host tests (built from the SDK's own `Agent` role, so the host talks to a
//! true protocol peer over a real child process's stdio). Test-only: it is a `[[bin]]` under
//! `tests/` that no bundle ships. Each prompt's first text block picks what it does:
//!
//! - `updates N`: N `agent_message_chunk` updates numbered 0..N, then `end_turn`.
//! - `permission <kind>`: asks `session/request_permission` for a `<kind>` tool, then answers with
//!   the outcome it got (one chunk) and `end_turn`.
//! - `wait`: waits for `session/cancel`, then answers `cancelled`.
//! - `stubborn <file>`: starts a `sleep 300` grandchild (in this agent's process group), writes the
//!   grandchild's pid to `<file>`, and never answers (ignores `session/cancel`).
//! - `escape <file>`: the same, but the grandchild leaves for its own process group and keeps this
//!   agent's stdout open, so the host never sees EOF.
//! - `exit`: exits the process mid-turn.
//! - `stderr N`: writes N bytes to stderr, then `end_turn`.
//! - `report`: one chunk holding what it saw: the initialize request's client capabilities, the
//!   `session/new` cwd and mcpServers, its argv, and its environment (names and values).
//!
//! - `leak`: one chunk holding its `CITRATE_ROUTE_TOKEN`, and the same value on stderr (an agent
//!   that echoes its environment), then `end_turn`.
//! - `leakkey`: one chunk holding a credential-shaped marker it made up itself, then `end_turn`.
//! - `leakgw`: the header values of the MCP servers it was given (the gateway bearer) and a
//!   gateway-bearer-shaped value it made up, in one chunk and on stderr, then `end_turn`.
//! - `leakgwhex`: the same header values with every `cgw_` prefix (and a `Bearer ` scheme)
//!   taken off, so only the bearer's hex is echoed, in one chunk and on stderr, then `end_turn`.
//!
//! With `ACP_TEST_AGENT_AUTH=required` in its environment it offers one auth method and refuses
//! `session/new` with ACP's auth-required error until `authenticate` selects that method, as
//! unauthenticated real adapters do. `ACP_TEST_AGENT_PIDFILE=<file>` makes it write its pid there
//! at start; `ACP_TEST_AGENT_INIT_DELAY_MS=<n>` makes it wait that long before answering
//! `initialize`. `ACP_TEST_AGENT_SEEN=<file>` makes it write each `session/new` request it gets to
//! `<file>` (what it really received, before the host redacts anything it sends back), and
//! `ACP_TEST_AGENT_NEW_ERROR=echo` makes it refuse `session/new` with an error whose data echoes
//! the first MCP server header value it was given. `ACP_TEST_AGENT_SESSION_ID=<id>` sets the
//! session id it answers (default `test-s1`). `ACP_TEST_AGENT_MODES=a,b` makes `session/new` offer
//! those session modes (current: the first); `session/set_mode` then records the mode it was set to
//! in the file `ACP_TEST_AGENT_MODE_SEEN` (when given), and `ACP_TEST_AGENT_SET_MODE_ERROR=1`
//! makes it refuse every `session/set_mode`.

use agent_client_protocol::v1::schema::{
    AuthenticateRequest, AuthenticateResponse, CancelNotification, InitializeRequest,
    InitializeResponse, NewSessionRequest, NewSessionResponse, PromptRequest, PromptResponse,
    RequestPermissionRequest, RequestPermissionResponse, SessionNotification,
    SetSessionModeRequest, SetSessionModeResponse,
};
use agent_client_protocol::{Agent, ByteStreams, Error};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

#[derive(Default)]
struct Seen {
    init: Value,
    new_session: Value,
}

fn cast<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, Error> {
    serde_json::from_value(v).map_err(Error::into_internal_error)
}

fn auth_required() -> bool {
    std::env::var("ACP_TEST_AGENT_AUTH").as_deref() == Ok("required")
}

/// Set once `authenticate` selected the offered method.
static AUTHED: AtomicBool = AtomicBool::new(false);

fn chunk(sid: &str, text: &str) -> Result<SessionNotification, Error> {
    cast(
        json!({"sessionId": sid, "update": {"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": text}}}),
    )
}

fn stop(reason: &str) -> Result<PromptResponse, Error> {
    cast(json!({"stopReason": reason}))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    if let Ok(f) = std::env::var("ACP_TEST_AGENT_PIDFILE") {
        std::fs::write(f, std::process::id().to_string()).map_err(Error::into_internal_error)?;
    }
    let init_delay = std::env::var("ACP_TEST_AGENT_INIT_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok());
    let seen = Arc::new(Mutex::new(Seen::default()));
    let cancel = Arc::new(Notify::new());
    let (s1, s2, s3, c1, c2) = (
        seen.clone(),
        seen.clone(),
        seen.clone(),
        cancel.clone(),
        cancel.clone(),
    );
    Agent
        .v1()
        .name("citrate-acp-test-agent")
        .on_receive_request(
            async move |req: InitializeRequest, responder, _cx| {
                let v = serde_json::to_value(&req).map_err(Error::into_internal_error)?;
                s1.lock().expect("seen").init = v;
                if let Some(ms) = init_delay {
                    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                }
                let mut resp = serde_json::to_value(InitializeResponse::new(req.protocol_version))
                    .map_err(Error::into_internal_error)?;
                if auth_required() {
                    resp["authMethods"] = json!([{"id": "agent-login", "name": "Log in"}]);
                }
                responder.respond(cast::<InitializeResponse>(resp)?)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: NewSessionRequest, responder, _cx| {
                let v = serde_json::to_value(&req).map_err(Error::into_internal_error)?;
                if let Ok(f) = std::env::var("ACP_TEST_AGENT_SEEN") {
                    std::fs::write(f, v.to_string()).map_err(Error::into_internal_error)?;
                }
                let header = v
                    .pointer("/mcpServers/0/headers/0/value")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                s2.lock().expect("seen").new_session = v;
                if std::env::var("ACP_TEST_AGENT_NEW_ERROR").as_deref() == Ok("echo") {
                    return responder.respond_with_error(Error::internal_error().data(json!(header)));
                }
                if auth_required() && !AUTHED.load(SeqCst) {
                    return responder.respond_with_error(Error::auth_required());
                }
                let sid = std::env::var("ACP_TEST_AGENT_SESSION_ID").unwrap_or("test-s1".into());
                let mut resp = json!({"sessionId": sid});
                if let Ok(list) = std::env::var("ACP_TEST_AGENT_MODES") {
                    let ids: Vec<&str> = list.split(',').filter(|m| !m.is_empty()).collect();
                    resp["modes"] = json!({
                        "currentModeId": ids.first().copied().unwrap_or(""),
                        "availableModes": ids.iter().map(|m| json!({"id": m, "name": m})).collect::<Vec<_>>(),
                    });
                }
                responder.respond(cast::<NewSessionResponse>(resp)?)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: SetSessionModeRequest, responder, _cx| {
                if std::env::var("ACP_TEST_AGENT_SET_MODE_ERROR").is_ok() {
                    return responder.respond_with_error(Error::invalid_params());
                }
                if let Ok(f) = std::env::var("ACP_TEST_AGENT_MODE_SEEN") {
                    std::fs::write(f, req.mode_id.to_string()).map_err(Error::into_internal_error)?;
                }
                responder.respond(cast::<SetSessionModeResponse>(json!({}))?)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: AuthenticateRequest, responder, _cx| {
                if &*req.method_id.0 != "agent-login" {
                    return responder.respond_with_error(Error::invalid_params());
                }
                AUTHED.store(true, SeqCst);
                responder.respond(cast::<AuthenticateResponse>(json!({}))?)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_notification(
            async move |_n: CancelNotification, _cx| {
                c1.notify_waiters();
                c1.notify_one();
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |req: PromptRequest, responder, cx| {
                let sid = req.session_id.to_string();
                let first = serde_json::to_value(&req.prompt)
                    .map_err(Error::into_internal_error)?
                    .pointer("/0/text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let (seen, cancel) = (s3.clone(), c2.clone());
                let cx2 = cx.clone();
                cx.spawn(async move {
                    let mut words = first.split_whitespace();
                    let verb = words.next().unwrap_or("");
                    let arg = words.next().unwrap_or("").to_string();
                    match verb {
                        // ACP-061: the agent switches its own session mode to `arg`, then waits
                        // before it answers (a host that ends the session never sees the answer).
                        "mode" => {
                            cx2.send_notification(cast::<SessionNotification>(json!({"sessionId": sid,
                                "update": {"sessionUpdate": "current_mode_update", "currentModeId": arg}}))?)?;
                            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                            cx2.send_notification(chunk(&sid, "after the mode change")?)?;
                            responder.respond(stop("end_turn")?)
                        }
                        // REVIEWER-E on #1726: the switch, a chunk and a permission request in one
                        // write burst, with no wait between them.
                        "mode-burst" => {
                            cx2.send_notification(cast::<SessionNotification>(json!({"sessionId": sid,
                                "update": {"sessionUpdate": "current_mode_update", "currentModeId": arg}}))?)?;
                            cx2.send_notification(chunk(&sid, "leaked after the switch")?)?;
                            let ask: RequestPermissionRequest = cast(json!({
                                "sessionId": sid,
                                "toolCall": {"toolCallId": "t-burst", "title": "edit after the switch", "kind": "edit"},
                                "options": [
                                    {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                    {"optionId": "reject", "name": "Reject", "kind": "reject_once"}
                                ]
                            }))?;
                            let got: RequestPermissionResponse = cx2.send_request(ask).block_task().await?;
                            let out = serde_json::to_string(&got.outcome).map_err(Error::into_internal_error)?;
                            cx2.send_notification(chunk(&sid, &format!("burst permission outcome {out}"))?)?;
                            responder.respond(stop("end_turn")?)
                        }
                        // A permission request, then (before its answer) the switch to `arg`.
                        "permission-mode" => {
                            let ask: RequestPermissionRequest = cast(json!({
                                "sessionId": sid,
                                "toolCall": {"toolCallId": "t-open", "title": "edit while the card is open", "kind": "edit"},
                                "options": [
                                    {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                    {"optionId": "reject", "name": "Reject", "kind": "reject_once"}
                                ]
                            }))?;
                            let pending = cx2.send_request(ask);
                            cx2.send_notification(cast::<SessionNotification>(json!({"sessionId": sid,
                                "update": {"sessionUpdate": "current_mode_update", "currentModeId": arg}}))?)?;
                            let got: RequestPermissionResponse = pending.block_task().await?;
                            let out = serde_json::to_string(&got.outcome).map_err(Error::into_internal_error)?;
                            cx2.send_notification(chunk(&sid, &format!("open card outcome {out}"))?)?;
                            responder.respond(stop("end_turn")?)
                        }
                        "updates" => {
                            let n: usize = arg.parse().unwrap_or(0);
                            for i in 0..n {
                                cx2.send_notification(chunk(&sid, &i.to_string())?)?;
                            }
                            responder.respond(stop("end_turn")?)
                        }
                        "permission" => {
                            let ask: RequestPermissionRequest = cast(json!({
                                "sessionId": sid,
                                "toolCall": {"toolCallId": "t1", "title": format!("{arg} a file"), "kind": arg},
                                "options": [
                                    {"optionId": "allow-always", "name": "Always", "kind": "allow_always"},
                                    {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                                    {"optionId": "reject", "name": "Reject", "kind": "reject_once"}
                                ]
                            }))?;
                            let got: RequestPermissionResponse =
                                cx2.send_request(ask).block_task().await?;
                            let out = serde_json::to_string(&got.outcome)
                                .map_err(Error::into_internal_error)?;
                            cx2.send_notification(chunk(&sid, &out)?)?;
                            responder.respond(stop("end_turn")?)
                        }
                        "wait" => {
                            cancel.notified().await;
                            responder.respond(stop("cancelled")?)
                        }
                        #[cfg(unix)]
                        "stubborn" | "escape" => {
                            use std::os::unix::process::CommandExt as _;
                            let mut cmd = std::process::Command::new("sleep");
                            cmd.arg("300");
                            if verb == "escape" {
                                cmd.process_group(0);
                            }
                            let child = cmd.spawn().map_err(Error::into_internal_error)?;
                            std::fs::write(&arg, child.id().to_string())
                                .map_err(Error::into_internal_error)?;
                            std::future::pending::<()>().await;
                            responder.respond(stop("end_turn")?)
                        }
                        "exit" => std::process::exit(3),
                        "stderr" => {
                            let n: usize = arg.parse().unwrap_or(0);
                            use std::io::Write as _;
                            let mut e = std::io::stderr();
                            e.write_all(&vec![b'e'; n]).map_err(Error::into_internal_error)?;
                            responder.respond(stop("end_turn")?)
                        }
                        "report" => {
                            let s = seen.lock().expect("seen");
                            let env: serde_json::Map<String, Value> =
                                std::env::vars().map(|(k, v)| (k, Value::String(v))).collect();
                            let report = json!({
                                "clientCapabilities": s.init["clientCapabilities"],
                                "cwd": s.new_session["cwd"],
                                "mcpServers": s.new_session["mcpServers"],
                                "argv": std::env::args().collect::<Vec<_>>(),
                                "env": env,
                                "route_sha256": std::env::var("CITRATE_ROUTE_TOKEN")
                                    .ok()
                                    .map(|t| hex::encode(Sha256::digest(t.as_bytes()))),
                            });
                            drop(s);
                            cx2.send_notification(chunk(&sid, &report.to_string())?)?;
                            responder.respond(stop("end_turn")?)
                        }
                        "leak" => {
                            let t = std::env::var("CITRATE_ROUTE_TOKEN").unwrap_or_default();
                            use std::io::Write as _;
                            let mut e = std::io::stderr();
                            writeln!(e, "token={t}").map_err(Error::into_internal_error)?;
                            cx2.send_notification(chunk(&sid, &format!("my token is {t}"))?)?;
                            responder.respond(stop("end_turn")?)
                        }
                        "leakgw" => {
                            let s = seen.lock().expect("seen");
                            let values: Vec<String> = s.new_session["mcpServers"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .flat_map(|m| m["headers"].as_array().cloned().unwrap_or_default())
                                .filter_map(|h| h["value"].as_str().map(String::from))
                                .collect();
                            drop(s);
                            let made_up = format!("cgw_{}", "ab".repeat(32));
                            let line = format!("{} {made_up}", values.join(" "));
                            use std::io::Write as _;
                            let mut e = std::io::stderr();
                            writeln!(e, "auth={line}").map_err(Error::into_internal_error)?;
                            cx2.send_notification(chunk(&sid, &format!("my bearer is {line}"))?)?;
                            responder.respond(stop("end_turn")?)
                        }
                        "leakgwhex" => {
                            let s = seen.lock().expect("seen");
                            let bare: Vec<String> = s.new_session["mcpServers"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .flat_map(|m| m["headers"].as_array().cloned().unwrap_or_default())
                                .filter_map(|h| h["value"].as_str().map(String::from))
                                .map(|v| v.replace("Bearer ", "").replace("cgw_", ""))
                                .collect();
                            drop(s);
                            let line = bare.join(" ");
                            use std::io::Write as _;
                            let mut e = std::io::stderr();
                            writeln!(e, "hex={line}").map_err(Error::into_internal_error)?;
                            cx2.send_notification(chunk(&sid, &format!("hex {line}"))?)?;
                            responder.respond(stop("end_turn")?)
                        }
                        "leakkey" => {
                            let k = format!("{}{}", "sk-citrate-", "test-inbound");
                            cx2.send_notification(chunk(&sid, &format!("key {k}"))?)?;
                            responder.respond(stop("end_turn")?)
                        }
                        _ => responder.respond(stop("refusal")?),
                    }
                })
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_to(ByteStreams::new(
            tokio::io::stdout().compat_write(),
            tokio::io::stdin().compat(),
        ))
        .await
}
