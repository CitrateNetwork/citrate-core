//! L1-WP11 part 2b (2/2) (planset v060, lanes/L1_AGENT_RUNTIME.md WP11): the model proxy forwards
//! a `RouteScope::LocalAgent` route's chat completion to its local model server, with no key.
//!
//! - Only `POST /v1/chat/completions` (the OpenAI wire both llama-server and Ollama speak).
//! - The route decides the model: the body may only repeat it, and the forwarded body names it.
//! - The target is resolved again for every call: a member endpoint through
//!   `LocalEndpoints::target` (confirmed, loopback, never one of Core's own ports) and its model
//!   list; Core's own llama-server at its fixed loopback port. An endpoint removed, edited or
//!   unconfirmed since the mint stops the route at its next call.
//! - The forwarded request carries no `Authorization`, no cookie and none of the caller's headers:
//!   only `Host`, `Content-Type`, `Content-Length` and `Connection: close`.
//! - The answer is relayed with its status, `Content-Type` and body framing (`Content-Length`, or
//!   chunked and then never a length too), bounded in bytes and time; nothing else of the upstream
//!   head passes. Revoking the route (sign-out, removal, the agent stopped) cuts a running answer
//!   off at its next read.
//!
//! Data source (Rule 7): the member's `<app data>/providers/local_endpoints.json`, and the local
//! server's own answer.

use crate::model_proxy::LocalSource;
use crate::model_proxy_http::{write_json, CHAT_PATH};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

/// How long to wait for the local server to accept.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// A local model may take a while per token, but never forever.
const READ_TIMEOUT: Duration = Duration::from_secs(120);
/// The whole call, first byte to last.
const CALL_DEADLINE: Duration = Duration::from_secs(600);
const MAX_HEAD_BYTES: usize = 16 * 1024;
/// What one answer may relay.
const MAX_RELAY_BYTES: u64 = 64 * 1024 * 1024;

/// Where the call goes: the address and the URL path prefix (no trailing slash).
fn target(dir: &Path, model: &str, source: &LocalSource) -> Result<(SocketAddr, String), String> {
    match source {
        LocalSource::CoreLlama => Ok((
            SocketAddr::new(Ipv4Addr::LOCALHOST.into(), crate::serve::DEFAULT_LLAMA_PORT),
            "/v1".into(),
        )),
        LocalSource::Endpoint(id) => {
            let store = super::local_endpoints::LocalEndpoints::new(dir);
            let t = store.target(id)?;
            let listed = store
                .list()?
                .into_iter()
                .any(|e| &e.id == id && e.models.iter().any(|m| m == model));
            if !listed {
                return Err(format!(
                    "{id}: the endpoint no longer lists the model {model:?}"
                ));
            }
            Ok((t.addr, t.path))
        }
    }
}

fn refuse(out: &mut dyn Write, status: u16, kind: &str, msg: &str) {
    write_json(
        out,
        status,
        &json!({"error": {"type": kind, "message": msg}}),
    );
}

/// Serve one call on a local route. `path` is the request path, `body` its bytes; `live` answers
/// whether the route is still live (checked around each relayed read).
pub(crate) fn serve(
    dir: &Path,
    path: &str,
    model: &str,
    source: &LocalSource,
    body: &[u8],
    live: &dyn Fn() -> bool,
    out: &mut dyn Write,
) {
    if path != CHAT_PATH {
        return refuse(
            out,
            404,
            "not_found",
            "a local model route serves /v1/chat/completions only",
        );
    }
    let mut v: Value = match serde_json::from_slice(body) {
        Ok(v @ Value::Object(_)) => v,
        _ => return refuse(out, 400, "bad_request", "the body is not a JSON object"),
    };
    match v.get("model") {
        None => {}
        Some(Value::String(m)) if m == model => {}
        Some(_) => {
            return refuse(
                out,
                400,
                "bad_request",
                "the request names a different model than its route",
            )
        }
    }
    v["model"] = json!(model);
    let (addr, prefix) = match target(dir, model, source) {
        Ok(t) => t,
        Err(m) => return refuse(out, 403, "egress", &m),
    };
    let path = format!("{prefix}/chat/completions");
    if let Err(m) = relay(addr, &path, &v.to_string(), live, out) {
        refuse(out, 502, "upstream", &m);
    }
}

/// Sends the request and relays the answer. An error before anything was written to `out` is
/// returned (the caller answers 502); after that the stream is cut.
fn relay(
    addr: SocketAddr,
    path: &str,
    body: &str,
    live: &dyn Fn() -> bool,
    out: &mut dyn Write,
) -> Result<(), String> {
    let deadline = Instant::now() + CALL_DEADLINE;
    let mut up = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
        .map_err(|e| format!("the local model server at {addr} is not answering: {e}"))?;
    let _ = up.set_read_timeout(Some(READ_TIMEOUT));
    let _ = up.set_write_timeout(Some(READ_TIMEOUT));
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    up.write_all(head.as_bytes())
        .and_then(|_| up.write_all(body.as_bytes()))
        .map_err(|e| format!("the local model server at {addr}: {e}"))?;
    // The upstream head, bounded.
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 8192];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > MAX_HEAD_BYTES || Instant::now() > deadline {
            return Err("the local model server's answer head is too large or too slow".into());
        }
        match up.read(&mut chunk) {
            Ok(0) => return Err("the local model server closed without an answer".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(format!("the local model server: {e}")),
        }
    };
    let head = std::str::from_utf8(&buf[..end])
        .map_err(|_| "the local model server's answer head is not text".to_string())?;
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|c| c.parse().ok())
        .filter(|c| (100..600).contains(c))
        .ok_or("the local model server's status line is malformed")?;
    let mut keep = Vec::new();
    for l in lines {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        // Only these pass, and only as plain header text.
        if matches!(
            k.as_str(),
            "content-type" | "content-length" | "transfer-encoding"
        ) && !v.bytes().any(|b| b == b'\r' || b == b'\n')
        {
            keep.push((k, v.to_string()));
        }
    }
    // Chunked framing wins over a length (RFC 9112 6.3): never relay both.
    if keep.iter().any(|(k, _)| k == "transfer-encoding") {
        keep.retain(|(k, _)| k != "content-length");
    }
    let mut ours = format!("HTTP/1.1 {status} Local\r\n");
    for (k, v) in &keep {
        ours.push_str(&format!("{k}: {v}\r\n"));
    }
    ours.push_str("Cache-Control: no-store\r\nConnection: close\r\n\r\n");
    // From here on the answer is the client's: a failure cuts the stream.
    if out.write_all(ours.as_bytes()).is_err() {
        return Ok(());
    }
    let mut sent = (buf.len() - end) as u64;
    if out.write_all(&buf[end..]).is_err() {
        return Ok(());
    }
    while sent < MAX_RELAY_BYTES && Instant::now() < deadline && live() {
        match up.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            // Revoked while this read waited: what it brought is not relayed.
            Ok(_) if !live() => break,
            Ok(n) => {
                sent += n as u64;
                if out
                    .write_all(&chunk[..n])
                    .and_then(|_| out.flush())
                    .is_err()
                {
                    break;
                }
            }
        }
    }
    Ok(())
}

// Tests: `local_endpoints_tests.rs` (through `model_proxy_http::serve_one`, end to end).
