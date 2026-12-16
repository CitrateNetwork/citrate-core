//! L1-WP11 part 2b (2/2) (planset v060, lanes/L1_AGENT_RUNTIME.md WP11): the model proxy forwards
//! a `RouteScope::LocalAgent` route's model call to its local model server.
//!
//! - `POST /v1/chat/completions` (the OpenAI wire both llama-server and Ollama speak) is relayed.
//!   `POST /v1/responses` (Codex) is answered from that same chat wire: the request is translated
//!   by `model_proxy_responses`, the local server is asked for a chat completion, and the answer
//!   goes back in the Responses shape. Any other path is a 404.
//! - The route decides the model: the body may only repeat it, and the forwarded body names it.
//! - The target is resolved again for every call: a member endpoint through
//!   `LocalEndpoints::target` (confirmed, loopback, never one of Core's own ports) and its model
//!   list; Core's own llama-server at the port its manager reports, and only while that manager
//!   says it is running. An endpoint removed, edited or unconfirmed since the mint, or a stopped
//!   server, stops the route at its next call.
//! - The forwarded request carries no cookie and none of the caller's headers, and never the
//!   agent's route token: only `Host`, `Content-Type`, `Content-Length`, `Connection: close` and,
//!   for Core's own llama-server alone, `Authorization` with the per-session key Core started
//!   that server with (PBA-L7b-001: the server refuses a call without it). That key is Core's own
//!   state (`serve::LlamaServerManager`): no file, no keychain, never given to the agent, never in
//!   an answer. A member's endpoint is called with no `Authorization`.
//! - A relayed answer keeps its status, `Content-Type` and body framing (`Content-Length`, or
//!   chunked and then never a length too), bounded in bytes and time; nothing else of the upstream
//!   head passes. Revoking the route (sign-out, removal, the agent stopped) cuts a running answer
//!   off at its next read.
//!
//! Data source (Rule 7): the member's `<app data>/providers/local_endpoints.json`, the app's serve
//! state (`ModelProxy::core_llama`), and the local server's own answer.

use crate::model_provider::{ChatMessage, ChatRequest, ChatResponse, ProviderError, Role};
use crate::model_proxy::{LocalSource, ModelProxy, ProxyError};
use crate::model_proxy_http::{responses, write_json, CHAT_PATH, RESPONSES_PATH};
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// How long to wait for the local server to accept.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// A local model may take a while per token, but never forever.
const READ_TIMEOUT: Duration = Duration::from_secs(120);
/// The whole call, first byte to last.
const CALL_DEADLINE: Duration = Duration::from_secs(600);
const MAX_HEAD_BYTES: usize = 16 * 1024;
/// What one answer may relay.
const MAX_RELAY_BYTES: u64 = 64 * 1024 * 1024;

/// Where one call goes: the address, the URL path prefix (no trailing slash) and, for Core's own
/// llama-server only, its key.
struct Upstream {
    addr: SocketAddr,
    prefix: String,
    key: Option<Zeroizing<String>>,
}

/// Why a call has no target.
enum NoTarget {
    /// The member's endpoint is gone, changed, unconfirmed or no longer lists the model.
    Egress(String),
    /// Core's own llama-server is not running.
    Stopped,
}

fn target(proxy: &ModelProxy, model: &str, source: &LocalSource) -> Result<Upstream, NoTarget> {
    match source {
        LocalSource::CoreLlama => {
            let live = proxy.core_llama().ok_or(NoTarget::Stopped)?;
            Ok(Upstream {
                addr: SocketAddr::new(Ipv4Addr::LOCALHOST.into(), live.port),
                prefix: "/v1".into(),
                key: Some(live.key),
            })
        }
        LocalSource::Endpoint(id) => {
            let store = super::local_endpoints::LocalEndpoints::new(proxy.dir());
            let t = store.target(id).map_err(NoTarget::Egress)?;
            let listed = store
                .list()
                .map_err(NoTarget::Egress)?
                .into_iter()
                .any(|e| &e.id == id && e.models.iter().any(|m| m == model));
            if !listed {
                return Err(NoTarget::Egress(format!(
                    "{id}: the endpoint no longer lists the model {model:?}"
                )));
            }
            Ok(Upstream {
                addr: t.addr,
                prefix: t.path,
                key: None,
            })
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

fn refuse_no_target(out: &mut dyn Write, why: NoTarget) {
    match why {
        NoTarget::Egress(m) => refuse(out, 403, "egress", &m),
        NoTarget::Stopped => refuse(
            out,
            503,
            "local_model_stopped",
            "the local model isn't running: start it from Models, then try again",
        ),
    }
}

/// Serve one call on a local route. `path` is the request path, `body` its bytes; `live` answers
/// whether the route is still live (checked around each relayed read).
pub(crate) fn serve(
    proxy: &ModelProxy,
    path: &str,
    model: &str,
    source: &LocalSource,
    body: &[u8],
    live: &dyn Fn() -> bool,
    out: &mut dyn Write,
) {
    if path != CHAT_PATH && path != RESPONSES_PATH {
        return refuse(
            out,
            404,
            "not_found",
            "a local model route serves /v1/chat/completions and /v1/responses only",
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
    if path == RESPONSES_PATH {
        // Everything that can refuse the request comes before the local server is looked up.
        let mut req = match responses::from_responses_body(&v) {
            Ok(r) => r,
            Err(m) => return refuse(out, 400, "bad_request", &m),
        };
        req.model = model.to_string();
        req.messages = fold_turns(std::mem::take(&mut req.messages));
        let up = match target(proxy, model, source) {
            Ok(t) => t,
            Err(why) => return refuse_no_target(out, why),
        };
        return responses::serve_with(
            model,
            &v,
            req,
            out,
            &mut |req: ChatRequest, gone: Arc<AtomicBool>, on_text: &mut dyn FnMut(&str)| {
                let live = || live() && !gone.load(Ordering::SeqCst);
                chat_call(&up, &req, &live, on_text).map_err(ProxyError::Provider)
            },
        );
    }
    let up = match target(proxy, model, source) {
        Ok(t) => t,
        Err(why) => return refuse_no_target(out, why),
    };
    if let Err(m) = relay(&up, &v.to_string(), live, out) {
        refuse(out, 502, "upstream", &m);
    }
}

/// Adjacent system turns become one, and adjacent user turns become one (joined by a blank line).
/// An agent on the Responses wire sends its instructions, its developer notes and its context as
/// separate items; a local model's chat template may take one system turn and turns that
/// alternate after it. Nothing is dropped or reordered.
fn fold_turns(messages: Vec<ChatMessage>) -> Vec<ChatMessage> {
    let mut out: Vec<ChatMessage> = Vec::with_capacity(messages.len());
    for m in messages {
        match out.last_mut() {
            Some(last) if last.role == m.role && matches!(m.role, Role::System | Role::User) => {
                if !m.content.is_empty() {
                    if !last.content.is_empty() {
                        last.content.push_str("\n\n");
                    }
                    last.content.push_str(&m.content);
                }
            }
            _ => out.push(m),
        }
    }
    out
}

/// The upstream answer's head: its status and the only headers that are ever read or relayed.
struct Head {
    status: u16,
    /// `content-type`, `content-length`, `transfer-encoding` (lower-cased names); never a length
    /// next to chunked framing.
    keep: Vec<(String, String)>,
}

impl Head {
    fn get(&self, name: &str) -> Option<&str> {
        self.keep
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Sends `POST {prefix}/chat/completions` with `body` and reads the answer's head. Answers the
/// socket, the head and the body bytes that arrived with it.
fn open(
    up: &Upstream,
    body: &str,
    deadline: Instant,
) -> Result<(TcpStream, Head, Vec<u8>), String> {
    let addr = up.addr;
    let mut sock = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
        .map_err(|e| format!("the local model server at {addr} is not answering: {e}"))?;
    let _ = sock.set_read_timeout(Some(READ_TIMEOUT));
    let _ = sock.set_write_timeout(Some(READ_TIMEOUT));
    // Wiped when dropped: with Core's own server this text holds its key.
    let mut head = Zeroizing::new(format!(
        "POST {}/chat/completions HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        up.prefix,
        body.len()
    ));
    if let Some(key) = &up.key {
        head.push_str("Authorization: Bearer ");
        head.push_str(key);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    sock.write_all(head.as_bytes())
        .and_then(|_| sock.write_all(body.as_bytes()))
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
        match sock.read(&mut chunk) {
            Ok(0) => return Err("the local model server closed without an answer".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(format!("the local model server: {e}")),
        }
    };
    let text = std::str::from_utf8(&buf[..end])
        .map_err(|_| "the local model server's answer head is not text".to_string())?;
    let mut lines = text.split("\r\n");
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
    // Chunked framing wins over a length (RFC 9112 6.3): never both.
    if keep.iter().any(|(k, _)| k == "transfer-encoding") {
        keep.retain(|(k, _)| k != "content-length");
    }
    let rest = buf[end..].to_vec();
    Ok((sock, Head { status, keep }, rest))
}

/// Sends the request and relays the answer. An error before anything was written to `out` is
/// returned (the caller answers 502); after that the stream is cut.
fn relay(
    up: &Upstream,
    body: &str,
    live: &dyn Fn() -> bool,
    out: &mut dyn Write,
) -> Result<(), String> {
    let deadline = Instant::now() + CALL_DEADLINE;
    let (mut sock, head, rest) = open(up, body, deadline)?;
    let mut ours = format!("HTTP/1.1 {} Local\r\n", head.status);
    for (k, v) in &head.keep {
        ours.push_str(&format!("{k}: {v}\r\n"));
    }
    ours.push_str("Cache-Control: no-store\r\nConnection: close\r\n\r\n");
    // From here on the answer is the client's: a failure cuts the stream.
    if out.write_all(ours.as_bytes()).is_err() {
        return Ok(());
    }
    let mut sent = rest.len() as u64;
    if out.write_all(&rest).is_err() {
        return Ok(());
    }
    let mut chunk = [0u8; 8192];
    while sent < MAX_RELAY_BYTES && Instant::now() < deadline && live() {
        match sock.read(&mut chunk) {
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

/// The upstream body as it arrives: what came with the head, then the socket, bounded in bytes
/// and time and cut off when the route is revoked or the agent went away.
struct Raw<'a> {
    pre: Vec<u8>,
    pos: usize,
    sock: TcpStream,
    live: &'a dyn Fn() -> bool,
    deadline: Instant,
    left: u64,
}

impl Read for Raw<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos < self.pre.len() {
            let n = buf.len().min(self.pre.len() - self.pos);
            buf[..n].copy_from_slice(&self.pre[self.pos..self.pos + n]);
            self.pos += n;
            return Ok(n);
        }
        if self.left == 0 || Instant::now() >= self.deadline {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        if !(self.live)() {
            return Err(std::io::ErrorKind::ConnectionAborted.into());
        }
        let n = self.sock.read(buf)?;
        // Revoked while this read waited: what it brought is not used.
        if n > 0 && !(self.live)() {
            return Err(std::io::ErrorKind::ConnectionAborted.into());
        }
        self.left = self.left.saturating_sub(n as u64);
        Ok(n)
    }
}

/// A chunked body (RFC 9112 7.1) as plain bytes. An end before the last chunk is an error, so a
/// cut-off answer is never taken for a whole one. Trailers are not read.
struct Dechunk<R: Read> {
    inner: std::io::BufReader<R>,
    left: u64,
    done: bool,
}

impl<R: Read> Read for Dechunk<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let mut line = String::new();
            if (&mut self.inner).take(64).read_line(&mut line)? == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
            let size = line.trim().split(';').next().unwrap_or("").trim();
            let size = u64::from_str_radix(size, 16)
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
            if size == 0 {
                self.done = true;
                return Ok(0);
            }
            self.left = size;
        }
        let want = buf
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        if self.left == 0 {
            let mut crlf = [0u8; 2];
            self.inner.read_exact(&mut crlf)?;
        }
        Ok(n)
    }
}

/// One chat completion from the local server, for the Responses translation: sends `req` on the
/// chat wire and reads the answer (streamed text goes to `on_text` as it arrives). A status other
/// than 2xx is an error that names it; the server's own error text is not passed on.
fn chat_call(
    up: &Upstream,
    req: &ChatRequest,
    live: &dyn Fn() -> bool,
    on_text: &mut dyn FnMut(&str),
) -> Result<ChatResponse, ProviderError> {
    let mut wire = crate::provider_openai_compat::to_wire(req);
    if req.max_tokens == 0 {
        // The agent named no output ceiling: the local server keeps its own.
        if let Some(o) = wire.as_object_mut() {
            o.remove("max_tokens");
        }
    }
    let deadline = Instant::now() + CALL_DEADLINE;
    let (sock, head, rest) = open(up, &wire.to_string(), deadline)
        .map_err(|_| ProviderError::Transport("the local model server is not answering"))?;
    if !(200..300).contains(&head.status) {
        return Err(ProviderError::Status(head.status));
    }
    let raw = Raw {
        pre: rest,
        pos: 0,
        sock,
        live,
        deadline,
        left: MAX_RELAY_BYTES,
    };
    let chunked = head
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let length = head
        .get("content-length")
        .and_then(|v| v.parse::<u64>().ok());
    let mut body: Box<dyn Read + '_> = match (chunked, length) {
        (true, _) => Box::new(Dechunk {
            inner: std::io::BufReader::new(raw),
            left: 0,
            done: false,
        }),
        (false, Some(n)) => Box::new(raw.take(n)),
        (false, None) => Box::new(raw),
    };
    let streamed = head
        .get("content-type")
        .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/event-stream"));
    if streamed {
        return crate::provider_openai_compat::read_stream(body, on_text);
    }
    let mut bytes = Vec::new();
    body.read_to_end(&mut bytes)
        .map_err(|_| ProviderError::Transport("the local model server's answer was cut off"))?;
    let v: Value = serde_json::from_slice(&bytes)
        .map_err(|_| ProviderError::BadResponse("the local model server's answer is not JSON"))?;
    crate::provider_openai_compat::parse_response(&v)
}

// Tests: `local_endpoints_tests.rs` (through `model_proxy_http::serve_one`, end to end).
