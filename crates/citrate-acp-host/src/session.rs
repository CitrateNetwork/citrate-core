//! The session manager (L1-WP03 step 3): one agent process per session, driven over ACP from a
//! dedicated runtime (threads named `acp-host`). The caller's side is synchronous (Tauri commands
//! run it off the main thread): `start`, `prompt`, `cancel`, `events`, `close`.

use crate::events::{AgentEvent, EventLog};
use crate::permission::{outcome, Answer, PermissionAsk, PermissionPolicy, Verdict};
use crate::process::{self, ScannedWriter, SecretScan, StderrRing, TappedReader, WireTap};
use crate::registry::{verify_pin, AgentSpec};
use agent_client_protocol::v1::schema::{
    AuthenticateRequest, CancelNotification, InitializeRequest, NewSessionRequest, PromptRequest,
    RequestPermissionRequest, RequestPermissionResponse, SessionNotification,
    SetSessionModeRequest,
};
use agent_client_protocol::{is_incoming_transport_closed, ByteStreams, Client, Error};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

pub struct HostConfig {
    pub client_name: String,
    pub client_version: String,
    /// Core's credential detector; every outbound frame, prompt, argument and env value is checked.
    pub scan: SecretScan,
    pub policy: Arc<dyn PermissionPolicy>,
    pub tap: Option<WireTap>,
    /// How long `initialize` plus `session/new` may take.
    pub init_timeout: Duration,
    /// How long a cancelled turn may take to end before the agent's process group is killed.
    pub cancel_grace: Duration,
    /// The one variable that may carry this session's route token (Core: `CITRATE_ROUTE_TOKEN`).
    /// Its value is exempt from `scan` in the environment only: it may sit in no other variable,
    /// and no frame, prompt or argument the host writes may contain it.
    pub route_env: Option<String>,
    /// Test hook only (Core passes `None`): a mode violation's kill is sent once this is notified,
    /// so a test can make the agent finish everything it sends after the violation and check that
    /// none of it gets through. With `None` the kill is sent at once.
    pub kill_hold: Option<Arc<tokio::sync::Notify>>,
}

pub struct SessionStart {
    pub spec: AgentSpec,
    /// The agent's whole environment (the inherited one is cleared).
    pub env: Vec<(String, String)>,
    /// The session worktree; sent as `session/new` `cwd`.
    pub cwd: PathBuf,
    /// The MCP servers for `session/new` (Core passes only its gateway entry, L1-WP16a).
    pub mcp_servers: Vec<Value>,
    /// One of the agent's own auth method ids (from an earlier `initialize`'s `authMethods`): when
    /// `session/new` answers auth-required, the host sends `authenticate` with it on the same
    /// connection and asks for the session again. Core never sends a key (WP14).
    pub authenticate: Option<String>,
    /// Set by Core's sign-out or removal while this start is still in `initialize`/`session/new`:
    /// the start stops the agent's process group and fails instead of publishing a session.
    pub abort: Option<Arc<AtomicBool>>,
    /// ACP-061: the session mode Core sets with `session/set_mode` right after `session/new`
    /// (Codex: its HIC level's mode, so codex-acp's own default mode never applies). The start is
    /// refused when the agent does not list the mode in `session/new` `modes.availableModes`, or
    /// does not accept `session/set_mode`. `None`: the agent's own mode.
    pub mode: Option<String>,
}

/// What the host shows in place of the session's route token in anything the agent sends back.
pub const ROUTE_TOKEN_REDACTED: &str = "[route token]";
/// What the host shows in place of agent text that Core's scanner flags as a credential.
pub const CREDENTIAL_REDACTED: &str = "[redacted: credential shape]";

/// Every Core MCP gateway bearer starts with this (Core's `mcp_gateway::BEARER_PREFIX`; a Core
/// test keeps the two equal). The bearer rides in the `session/new` `mcpServers` headers.
pub const GATEWAY_BEARER_PREFIX: &str = "cgw_";
/// What the host shows in place of a gateway bearer.
pub const GATEWAY_BEARER_REDACTED: &str = "[gateway bearer]";

/// `s` with every gateway bearer (the prefix and the hex run after it, of any length, so a bearer
/// cut short by a length limit is still caught) replaced by [`GATEWAY_BEARER_REDACTED`].
fn redact_gateway_bearers(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(GATEWAY_BEARER_PREFIX) {
        let after = &rest[i + GATEWAY_BEARER_PREFIX.len()..];
        let run = after.bytes().take_while(u8::is_ascii_hexdigit).count();
        out.push_str(&rest[..i]);
        out.push_str(if run > 0 {
            GATEWAY_BEARER_REDACTED
        } else {
            GATEWAY_BEARER_PREFIX
        });
        rest = &after[run..];
    }
    out.push_str(rest);
    out
}

/// The gateway bearers in the `session/new` MCP servers (every `cgw_` and its hex run, of at
/// least 16 hex, in any string of the entries): this session's own, redacted by exact match.
fn gateway_bearers(servers: &[Value]) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => {
                for (i, _) in s.match_indices(GATEWAY_BEARER_PREFIX) {
                    let after = &s[i + GATEWAY_BEARER_PREFIX.len()..];
                    let run = after.bytes().take_while(u8::is_ascii_hexdigit).count();
                    if run >= 16 {
                        out.push(s[i..i + GATEWAY_BEARER_PREFIX.len() + run].to_string());
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Value::Object(m) => m.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    servers.iter().for_each(|v| walk(v, &mut out));
    out
}

/// Redacts what the host shows or keeps (frames shown to the tap in both directions, events,
/// errors and failure reasons, `initialize`, stderr) before anything outside the host sees it:
/// the session's route token by exact match, the session's own gateway bearer by exact match
/// (whole, or its hex alone without the prefix), any other gateway bearer by shape (L1-WP16a: the
/// `session/new` frame carries the session's own, and an agent may echo it), and any text Core's
/// scanner flags as a whole. It works per string: a token the agent splits across two updates, or escapes
/// inside a JSON string of a raw tap line, is not recognised (the agent holds its own token; this
/// keeps it out of what Core shows and stores, best effort).
#[derive(Clone)]
struct Redact {
    token: Option<String>,
    /// This session's gateway bearers (from its `session/new` MCP servers).
    bearers: Vec<String>,
    scan: SecretScan,
}

impl Redact {
    fn text(&self, s: &str) -> String {
        let s = match &self.token {
            Some(t) => s.replace(t.as_str(), ROUTE_TOKEN_REDACTED),
            None => s.to_string(),
        };
        let mut s = s;
        for b in &self.bearers {
            s = s.replace(b.as_str(), GATEWAY_BEARER_REDACTED);
            if let Some(hex) = b.strip_prefix(GATEWAY_BEARER_PREFIX) {
                s = s.replace(hex, GATEWAY_BEARER_REDACTED);
            }
        }
        let s = redact_gateway_bearers(&s);
        if (self.scan)(&s) {
            CREDENTIAL_REDACTED.to_string()
        } else {
            s
        }
    }
    fn lines(&self, s: &str) -> String {
        s.split('\n')
            .map(|l| self.text(l))
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn value(&self, v: Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.text(&s)),
            Value::Array(a) => Value::Array(a.into_iter().map(|x| self.value(x)).collect()),
            Value::Object(m) => Value::Object(
                m.into_iter()
                    .map(|(k, v)| (self.text(&k), self.value(v)))
                    .collect(),
            ),
            other => other,
        }
    }
}

#[derive(Debug)]
pub struct StartFailure {
    pub reason: String,
    /// The agent's `initialize` response when it answered one (its auth methods say how to sign in).
    pub initialize: Option<Value>,
    /// True when `session/new` was refused with ACP's auth-required error (-32000).
    pub auth_required: bool,
    /// The agent's newest stderr bytes, for the caller to show or drop; the host never logs it.
    pub stderr_tail: String,
}

enum Cmd {
    Prompt(Value, oneshot::Sender<Result<String, String>>),
    Authenticate(String, oneshot::Sender<Result<(), String>>),
    Cancel,
}

/// One turn at a time: `active` from `prompt` until the first of the agent's answer, its exit or
/// the cancel kill ends it ([`end_turn`] makes that first ending the only one reported). `gen`
/// numbers the turns, and `start` serializes a turn's start with a cancel's kill decision, so a
/// cancel's deadline only ever ends the turn it was issued for.
#[derive(Default)]
struct TurnState {
    active: AtomicBool,
    cancelling: AtomicBool,
    gen: AtomicU64,
    start: Mutex<()>,
}

fn end_turn(events: &EventLog, t: &TurnState, r: &Result<String, String>, killed: bool) {
    if t.active.swap(false, SeqCst) {
        match r {
            Ok(reason) if killed => {
                events.push("stopped", json!({"stopReason": reason, "killed": true}))
            }
            Ok(reason) => events.push("stopped", json!({"stopReason": reason})),
            Err(m) => events.push("error", json!({"method": "session/prompt", "message": m})),
        };
    }
}

/// What a turn that ends after a mode violation answers.
pub const MODE_VIOLATION_ENDED: &str =
    "the agent switched itself out of the session mode Core set; the session was ended";

/// ACP's "authentication required" error code.
pub const AUTH_REQUIRED: i32 = -32000;

struct SetupError {
    reason: String,
    code: i32,
    initialize: Option<Value>,
}

fn describe(e: &Error) -> String {
    let data = match &e.data {
        Some(Value::String(s)) => format!(" ({})", s.chars().take(300).collect::<String>()),
        _ => String::new(),
    };
    format!("{}{data}", e.message)
}

const EXITED_MID_TURN: &str = "the agent exited mid-turn; the turn was not answered";

pub struct AcpHost {
    rt: tokio::runtime::Runtime,
    cfg: Arc<HostConfig>,
}

/// Hooks to run once when the agent's process exits: `Some` until then, `None` after.
type ExitHooks = Arc<Mutex<Option<Vec<Box<dyn FnOnce() + Send>>>>>;

pub struct Session {
    id: String,
    acp_session: String,
    initialize: Value,
    pid: u32,
    events: Arc<EventLog>,
    cmd: mpsc::UnboundedSender<Cmd>,
    turn: Arc<TurnState>,
    exited: Arc<AtomicBool>,
    exit_hooks: ExitHooks,
    closed: AtomicBool,
    rt: tokio::runtime::Handle,
    /// Signal requests (true: SIGKILL, false: SIGTERM) to the one task that owns the process
    /// group; it sends them only while the group leader is unreaped.
    signal: mpsc::UnboundedSender<bool>,
    stderr: Arc<Mutex<StderrRing>>,
    scan: SecretScan,
    redact: Redact,
    cancel_grace: Duration,
}

fn cast<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, Error> {
    serde_json::from_value(v).map_err(Error::into_internal_error)
}

fn to_json<T: serde::Serialize>(v: &T) -> Result<Value, Error> {
    serde_json::to_value(v).map_err(Error::into_internal_error)
}

impl AcpHost {
    pub fn new(cfg: HostConfig) -> std::io::Result<AcpHost> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("acp-host")
            .enable_all()
            .build()?;
        Ok(AcpHost {
            rt,
            cfg: Arc::new(cfg),
        })
    }

    /// Verify the pin, spawn the agent, then `initialize` and `session/new`. Must not be called
    /// from inside an async runtime (it blocks until the session is ready or refused).
    pub fn start(&self, s: SessionStart) -> Result<Session, Box<StartFailure>> {
        let fail = |reason: String| {
            Box::new(StartFailure {
                reason,
                initialize: None,
                auth_required: false,
                stderr_tail: String::new(),
            })
        };
        if let Some(name) = &self.cfg.route_env {
            if s.env
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                .count()
                > 1
            {
                return Err(fail(format!("refused: {name} is set more than once")));
            }
        }
        if s.authenticate
            .as_deref()
            .is_some_and(|m| (self.cfg.scan)(m))
        {
            return Err(fail(
                "refused: authenticate never carries a credential".into(),
            ));
        }
        if !s.spec.command.is_absolute() {
            return Err(fail(format!(
                "{}: the agent command must be an absolute path, not {}",
                s.spec.id,
                s.spec.command.display()
            )));
        }
        verify_pin(&s.spec).map_err(fail)?;
        process::check_loader_env(&s.spec, &s.env).map_err(fail)?;
        let (route, rest): (Vec<_>, Vec<_>) = s
            .env
            .iter()
            .cloned()
            .partition(|(k, _)| Some(k) == self.cfg.route_env.as_ref());
        let token = route
            .first()
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty());
        let redact = Redact {
            token: token.clone(),
            bearers: gateway_bearers(&s.mcp_servers),
            scan: self.cfg.scan.clone(),
        };
        let base = self.cfg.scan.clone();
        let scan: SecretScan = match token.clone() {
            Some(t) => Arc::new(move |x: &str| base(x) || x.contains(t.as_str())),
            None => base,
        };
        process::check_launch(&rest, &s.spec.args, &scan).map_err(fail)?;
        if route.iter().any(|(_, v)| (self.cfg.scan)(v)) {
            return Err(fail(format!(
                "refused: {} carries a credential shape that is not a route token",
                self.cfg.route_env.as_deref().unwrap_or("")
            )));
        }
        let _rt = self.rt.enter();
        let mut child = process::spawn(&s.spec.command, &s.spec.args, &s.env, &s.cwd)
            .map_err(|e| fail(format!("{}: spawn failed: {e}", s.spec.id)))?;
        let pid = child.id().unwrap_or(0);
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(fail(format!("{}: no stdio pipes", s.spec.id)));
        };
        let ring = Arc::new(Mutex::new(StderrRing::default()));
        self.rt.spawn(process::pump_stderr(stderr, ring.clone()));
        let events = Arc::new(EventLog::default());
        let exited = Arc::new(AtomicBool::new(false));
        let exit_hooks: ExitHooks = Arc::new(Mutex::new(Some(Vec::new())));
        let (sig_tx, mut sig_rx) = mpsc::unbounded_channel::<bool>();
        let (ev, ex, hooks) = (events.clone(), exited.clone(), exit_hooks.clone());
        self.rt.spawn(async move {
            // The one owner of the agent's process group. Every signal goes out from here, and only
            // while the leader is unreaped, so its id (the group id) cannot have been reused. Right
            // after the reap one SIGKILL sweeps what is left of the group (a grandchild such as
            // npx's node): the group id stays reserved while any member lives, so that sweep only
            // reaches this agent's leftovers. When the group is already empty the id is free, and a
            // process that took it and made itself a group leader in the microseconds since the
            // reap would be hit: accepted, the alternative is leaving orphans. After this sweep no
            // signal is ever sent for this pid.
            let status = loop {
                tokio::select! {
                    st = child.wait() => break st,
                    Some(kill) = sig_rx.recv() => {
                        process::signal_group(pid, kill);
                        if kill {
                            let _ = child.start_kill();
                        }
                    }
                }
            };
            ex.store(true, SeqCst);
            ev.push("exited", exit_body(status));
            process::signal_group(pid, true);
            // After the exit is recorded; each hook once, outside the lock.
            let fire = hooks.lock().unwrap_or_else(|p| p.into_inner()).take();
            for f in fire.into_iter().flatten() {
                f();
            }
        });
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (ready_tx, ready_rx) = oneshot::channel();
        // Both directions: the frames Core writes carry the gateway bearer (`session/new`).
        let tap: Option<WireTap> = self.cfg.tap.clone().map(|t| {
            let r = redact.clone();
            Arc::new(move |d, line: &str| t(d, &r.text(line))) as WireTap
        });
        let transport = ByteStreams::new(
            ScannedWriter::new(stdin.compat_write(), scan.clone(), tap.clone()),
            TappedReader::new(stdout.compat(), tap),
        );
        let turn = Arc::new(TurnState::default());
        let mcp = Value::Array(s.mcp_servers);
        let abort = s.abort;
        let drive = drive(
            self.cfg.clone(),
            transport,
            Setup {
                cwd: s.cwd,
                mcp,
                authenticate: s.authenticate,
                runtime_id: s.spec.id.clone(),
                mode: s.mode,
                kill: sig_tx.clone(),
            },
            redact.clone(),
            events.clone(),
            turn.clone(),
            cmd_rx,
            ready_tx,
        );
        self.rt.spawn(drive);
        let mut session = Session {
            id: s.spec.id,
            acp_session: String::new(),
            initialize: Value::Null,
            pid,
            events,
            cmd: cmd_tx,
            turn,
            exited,
            exit_hooks,
            closed: AtomicBool::new(false),
            rt: self.rt.handle().clone(),
            signal: sig_tx,
            stderr: ring,
            scan,
            redact: redact.clone(),
            cancel_grace: self.cfg.cancel_grace,
        };
        let init_timeout = self.cfg.init_timeout;
        let ready = self.rt.block_on(async move {
            let aborted = async {
                loop {
                    if abort.as_ref().is_some_and(|a| a.load(SeqCst)) {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            tokio::select! {
                r = tokio::time::timeout(init_timeout, ready_rx) => Some(r),
                _ = aborted => None,
            }
        });
        let Some(ready) = ready else {
            session.shutdown();
            return Err(Box::new(StartFailure {
                reason: format!(
                    "{}: stopped while starting (the agent was signed out or removed)",
                    session.id
                ),
                initialize: None,
                auth_required: false,
                stderr_tail: session.stderr_tail(),
            }));
        };
        let (reason, initialize, auth_required) = match ready {
            Ok(Ok(Ok((init, sid)))) => {
                session.initialize = redact.value(init);
                session.acp_session = redact.text(&sid);
                return Ok(session);
            }
            Ok(Ok(Err(e))) => (
                redact.text(&e.reason),
                e.initialize.map(|v| redact.value(v)),
                e.code == AUTH_REQUIRED,
            ),
            Ok(Err(_)) => (
                format!(
                    "{}: the agent closed the connection before session/new",
                    session.id
                ),
                None,
                false,
            ),
            Err(_) => (
                format!(
                    "{}: no session within {:?}",
                    session.id, self.cfg.init_timeout
                ),
                None,
                false,
            ),
        };
        session.shutdown();
        Err(Box::new(StartFailure {
            reason,
            initialize,
            auth_required,
            stderr_tail: session.stderr_tail(),
        }))
    }
}

/// The `permission` event for a card that is open and not yet answered.
fn base_pending(ask: &PermissionAsk, card_id: &str) -> Value {
    json!({"toolCallId": ask.tool_call_id, "toolKind": ask.tool_kind, "title": ask.title,
           "verdict": "pending", "hicCardId": card_id})
}

fn exit_body(status: std::io::Result<std::process::ExitStatus>) -> Value {
    match status {
        #[cfg(unix)]
        Ok(st) => {
            json!({"code": st.code(), "signal": std::os::unix::process::ExitStatusExt::signal(&st)})
        }
        #[cfg(not(unix))]
        Ok(st) => json!({"code": st.code()}),
        Err(e) => json!({"error": e.to_string()}),
    }
}

/// ACP-061: the `mode_violation` event body when `update` (a `session/update` in its JSON form)
/// moves the session to a mode other than `locked`, the one Core set; `None` otherwise (no mode
/// set by Core, another kind of update, or the same mode).
pub fn mode_violation(locked: Option<&str>, update: &Value) -> Option<Value> {
    let want = locked?;
    if update["sessionUpdate"].as_str() != Some("current_mode_update") {
        return None;
    }
    let got = update["currentModeId"].as_str().unwrap_or("");
    (got != want).then(|| {
        json!({
            "expected": want,
            "got": got,
            "message": format!("the agent switched itself to the mode {got:?}, not the mode {want:?} Core set; the session was ended"),
        })
    })
}

/// Whether `session/new`'s `modes` (its JSON) lists `mode` among `availableModes`.
pub fn mode_offered(modes: &Value, mode: &str) -> bool {
    modes["availableModes"]
        .as_array()
        .is_some_and(|ms| ms.iter().any(|m| m["id"].as_str() == Some(mode)))
}

/// What `session/new` needs, and the auth method to use if it answers auth-required.
struct Setup {
    cwd: PathBuf,
    mcp: Value,
    authenticate: Option<String>,
    /// The agent's spec id, put on every permission ask (never taken from the agent).
    runtime_id: String,
    /// The mode to set right after `session/new` ([`SessionStart::mode`]).
    mode: Option<String>,
    /// ACP-061: the agent's process group's owner task (true: SIGKILL), for a mode violation.
    kill: mpsc::UnboundedSender<bool>,
}

#[allow(clippy::too_many_arguments)]
async fn drive<O, I>(
    cfg: Arc<HostConfig>,
    transport: ByteStreams<O, I>,
    setup: Setup,
    redact: Redact,
    events: Arc<EventLog>,
    turn: Arc<TurnState>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    ready: oneshot::Sender<Result<(Value, String), SetupError>>,
) where
    O: futures::io::AsyncWrite + Send + 'static,
    I: futures::io::AsyncRead + Send + 'static,
{
    let (ev_update, ev_perm, ev_end, policy) = (
        events.clone(),
        events.clone(),
        events.clone(),
        cfg.policy.clone(),
    );
    let (r_update, r_perm, r_cmds, r_end) =
        (redact.clone(), redact.clone(), redact.clone(), redact);
    let Setup {
        cwd,
        mcp,
        authenticate,
        runtime_id,
        mode,
        kill,
    } = setup;
    // ACP-061: the mode Core set (once `session/set_mode` succeeded). From then on the agent may
    // not move itself to another mode: the host records a `mode_violation` and ends the session.
    let locked: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let locked_check = locked.clone();
    // Set (before the kill is sent) on a mode violation. From then on nothing the agent sends
    // reaches the log or the HIC policy: notifications are dropped, permission requests (new or
    // still waiting on a card) are answered cancelled. The SDK runs handlers one at a time in
    // arrival order, so a burst sent right after the switch is already behind the flag.
    let violated = Arc::new(AtomicBool::new(false));
    let violation = Arc::new(tokio::sync::Notify::new());
    let (violated_n, violated_r) = (violated.clone(), violated.clone());
    let (violation_n, violation_r) = (violation.clone(), violation.clone());
    let violated_p = violated.clone();
    let hold = cfg.kill_hold.clone();
    let result = Client
        .v1()
        .name(cfg.client_name.clone())
        .on_receive_notification(
            async move |n: SessionNotification, _cx| {
                if violated_n.load(SeqCst) {
                    return Ok(());
                }
                let update = to_json(&n.update)?;
                let want = locked_check.lock().unwrap_or_else(|p| p.into_inner()).clone();
                if let Some(v) = mode_violation(want.as_deref(), &update) {
                    violated_n.store(true, SeqCst);
                    violation_n.notify_waiters();
                    ev_update.push_update(r_update.value(update));
                    ev_update.push("mode_violation", r_update.value(v));
                    match hold.clone() {
                        Some(h) => {
                            let k = kill.clone();
                            tokio::spawn(async move {
                                h.notified().await;
                                let _ = k.send(true);
                            });
                        }
                        None => {
                            let _ = kill.send(true);
                        }
                    }
                    return Ok(());
                }
                ev_update.push_update(r_update.value(update));
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |req: RequestPermissionRequest, responder, cx| {
                if violated_r.load(SeqCst) {
                    // Never shown, never decided: the session is being ended.
                    return responder.respond(cast::<RequestPermissionResponse>(json!({"outcome": {"outcome": "cancelled"}}))?);
                }
                let mut ask = PermissionAsk::from_request(&to_json(&req)?);
                ask.runtime_id = runtime_id.clone();
                let base = json!({"toolCallId": ask.tool_call_id, "toolKind": ask.tool_kind, "title": ask.title});
                let answered = move |verdict: &Verdict, card: Option<&str>, options: &[(String, String)]| {
                    let out = outcome(verdict, options);
                    let (word, reason) = verdict.parts();
                    let mut body = base.clone();
                    body["verdict"] = json!(word);
                    body["reason"] = json!(reason);
                    body["outcome"] = out.clone();
                    if let Some(c) = card {
                        body["hicCardId"] = json!(c);
                    }
                    (out, body)
                };
                // 0.6.3 (AI-6, owner D6): a parked card has no deadline (`None`).
                let (card_id, decided, expires_in) = match policy.answer(&ask) {
                    Answer::Now(verdict) => {
                        let (out, body) = answered(&verdict, None, &ask.options);
                        ev_perm.push("permission", r_perm.value(body));
                        return responder.respond(cast::<RequestPermissionResponse>(json!({"outcome": out}))?);
                    }
                    Answer::Later {
                        card_id,
                        decided,
                        expires_in,
                    } => (card_id, decided, Some(expires_in)),
                    Answer::Parked { card_id, decided } => (card_id, decided, None),
                };
                // The card is open: say so now, and wait for the member off this loop so
                // the session's updates keep flowing (the SDK runs handlers one at a time).
                let mut pending = base_pending(&ask, &card_id);
                pending = r_perm.value(pending);
                ev_perm.push("permission", pending);
                let (ev, r) = (ev_perm.clone(), r_perm.clone());
                let (gone, gone_now) = (violation_r.clone(), violated_r.clone());
                cx.spawn(async move {
                    // Created before the flag is read, so a violation that lands between
                    // the read and the wait still wakes it (tokio's Notify guarantee).
                    let ended = gone.notified();
                    if gone_now.load(SeqCst) {
                        return responder.respond(cast::<RequestPermissionResponse>(json!({"outcome": {"outcome": "cancelled"}}))?);
                    }
                    // `None` from the wait: the card's deadline passed. A parked card has
                    // none, so only the member's answer or the card's close ends it.
                    let wait = async move {
                        match expires_in {
                            Some(d) => tokio::time::timeout(d, decided).await.ok(),
                            None => Some(decided.await),
                        }
                    };
                    let verdict = tokio::select! {
                        w = wait => match w {
                            Some(Ok(v)) => v,
                            Some(Err(_)) => Verdict::Cancelled(
                                "the approval card closed without an answer".into(),
                            ),
                            None => Verdict::Cancelled("the approval card expired".into()),
                        },
                        _ = ended => Verdict::Cancelled("the session was ended (mode violation)".into()),
                    };
                    if gone_now.load(SeqCst) {
                        // A card still open when the agent broke its mode: answered
                        // cancelled, never an allow, and not recorded after the violation.
                        return responder.respond(cast::<RequestPermissionResponse>(json!({"outcome": {"outcome": "cancelled"}}))?);
                    }
                    let (out, body) = answered(&verdict, Some(&card_id), &ask.options);
                    ev.push("permission", r.value(body));
                    responder.respond(cast::<RequestPermissionResponse>(json!({"outcome": out}))?)
                })
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(transport, async move |cx| {
            let init_req = cast::<InitializeRequest>(json!({
                "protocolVersion": crate::pin::protocol_version(),
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
                "clientInfo": {"name": cfg.client_name, "version": cfg.client_version}
            }))?;
            let init = match cx.send_request(init_req).block_task().await.and_then(|i| to_json(&i)) {
                Ok(i) => i,
                Err(e) => {
                    let reason = format!("initialize failed: {}", describe(&e));
                    let _ = ready.send(Err(SetupError { reason, code: e.code.into(), initialize: None }));
                    return Err(e);
                }
            };
            let new_req = || cast::<NewSessionRequest>(json!({"cwd": cwd, "mcpServers": mcp}));
            let mut created = cx.send_request(new_req()?).block_task().await;
            if let (Err(e), Some(method)) = (&created, &authenticate) {
                if i32::from(e.code) == AUTH_REQUIRED {
                    let offered = init["authMethods"]
                        .as_array()
                        .is_some_and(|ms| ms.iter().any(|m| m["id"].as_str() == Some(method)));
                    if !offered {
                        let reason = format!("authenticate: the agent does not offer the method {method:?}");
                        let _ = ready.send(Err(SetupError { reason, code: AUTH_REQUIRED, initialize: Some(init) }));
                        return Ok(());
                    }
                    let auth = cx
                        .send_request(cast::<AuthenticateRequest>(json!({"methodId": method}))?)
                        .block_task()
                        .await;
                    if let Err(e) = auth {
                        let reason = format!("authenticate failed: {}", describe(&e));
                        let _ = ready.send(Err(SetupError { reason, code: e.code.into(), initialize: Some(init) }));
                        return Err(e);
                    }
                    created = cx.send_request(new_req()?).block_task().await;
                }
            }
            let (sid, modes) = match created {
                Ok(n) => (n.session_id.to_string(), to_json(&n.modes)?),
                Err(e) => {
                    let reason = format!("session/new failed: {}", describe(&e));
                    let _ = ready.send(Err(SetupError { reason, code: e.code.into(), initialize: Some(init) }));
                    return Err(e);
                }
            };
            // ACP-061: Core's mode for this session, before anything else is sent. Refused unless
            // the agent offers it and accepts it (fail closed: never the agent's own default).
            if let Some(m) = &mode {
                if !mode_offered(&modes, m) {
                    let reason = format!("session/set_mode: the agent does not offer the mode {m:?}; not started");
                    let _ = ready.send(Err(SetupError { reason, code: 0, initialize: Some(init) }));
                    return Ok(());
                }
                let set = cx
                    .send_request(cast::<SetSessionModeRequest>(json!({"sessionId": sid, "modeId": m}))?)
                    .block_task()
                    .await;
                if let Err(e) = set {
                    let reason = format!("session/set_mode {m:?} failed: {}; not started", describe(&e));
                    let _ = ready.send(Err(SetupError { reason, code: e.code.into(), initialize: Some(init) }));
                    return Err(e);
                }
                *locked.lock().unwrap_or_else(|p| p.into_inner()) = Some(m.clone());
                events.push("mode_set", json!({"modeId": m}));
            }
            let _ = ready.send(Ok((init, sid.clone())));
            while let Some(cmd) = cmds.recv().await {
                match cmd {
                    Cmd::Prompt(blocks, reply) => {
                        let sent = cx.send_request(cast::<PromptRequest>(json!({"sessionId": sid, "prompt": blocks}))?);
                        let (events, turn, r_cmd) = (events.clone(), turn.clone(), r_cmds.clone());
                        let violated_t = violated_p.clone();
                        cx.spawn(async move {
                            let (answer, killed) = match sent.block_task().await {
                                Ok(resp) => (Ok(to_json(&resp.stop_reason)?.as_str().unwrap_or("").to_string()), false),
                                Err(_) if turn.cancelling.load(SeqCst) => (Ok("cancelled".to_string()), true),
                                Err(e) if is_incoming_transport_closed(&e) => (Err(EXITED_MID_TURN.to_string()), false),
                                Err(e) => (Err(format!("session/prompt failed: {}", r_cmd.text(&e.message))), false),
                            };
                            // A turn that ends after a mode violation is never an answer, whatever
                            // the agent replied before the kill landed.
                            let (answer, killed) = if violated_t.load(SeqCst) {
                                (Err(MODE_VIOLATION_ENDED.to_string()), killed)
                            } else {
                                (answer, killed)
                            };
                            end_turn(&events, &turn, &answer, killed);
                            let _ = reply.send(answer);
                            Ok(())
                        })?;
                    }
                    Cmd::Authenticate(method, reply) => {
                        let sent = cx.send_request(cast::<AuthenticateRequest>(json!({"methodId": method}))?);
                        let r_auth = r_cmds.clone();
                        cx.spawn(async move {
                            let r = sent.block_task().await.map(|_| ()).map_err(|e| r_auth.text(&e.message));
                            let _ = reply.send(r);
                            Ok(())
                        })?;
                    }
                    Cmd::Cancel => {
                        // `cancel()` already marked the turn under the start lock; marking it again
                        // here could land after a newer turn reset the flag.
                        cx.send_notification(cast::<CancelNotification>(json!({"sessionId": sid}))?)?;
                    }
                }
            }
            Ok(())
        })
        .await;
    if let Err(e) = result {
        ev_end.push(
            "error",
            json!({"method": "connection", "message": r_end.text(&e.message)}),
        );
    }
}

/// Whether `kind` is one Core may add to a session's log: `core_` and then 1 to 32 of `[a-z_]`.
pub fn core_event_kind_ok(kind: &str) -> bool {
    kind.strip_prefix("core_").is_some_and(|rest| {
        (1..=32).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    })
}

impl Session {
    pub fn runtime_id(&self) -> &str {
        &self.id
    }
    pub fn acp_session_id(&self) -> &str {
        &self.acp_session
    }
    /// The agent's `initialize` response (capabilities, auth methods, agent info).
    pub fn initialize_response(&self) -> &Value {
        &self.initialize
    }
    pub fn pid(&self) -> u32 {
        self.pid
    }
    pub fn events(&self, after: u64, wait: Duration) -> (Vec<AgentEvent>, u64) {
        self.events.after(after, wait)
    }
    /// 0.6.4: whether the agent read content Core cannot vouch for in this session so far (a web
    /// fetch, an MCP or connector tool's output; [`crate::events::update_reads_untrusted`]).
    pub fn read_untrusted(&self) -> bool {
        self.events.read_untrusted()
    }
    /// ACP-061 (A61-3b): an event Core adds to this session's log, read by the webview with the
    /// agent's own (`agent_session_events`). Only `core_*` kinds ([`core_event_kind_ok`]), so Core
    /// can never forge an agent update or a host record (`permission`, `stopped`, `exited`, ...).
    /// Refused once the agent has exited.
    pub fn push_core_event(&self, kind: &str, body: Value) -> Result<u64, String> {
        if !core_event_kind_ok(kind) {
            return Err(format!("{kind:?} is not a core event kind"));
        }
        if self.exited.load(SeqCst) {
            return Err("the agent has exited".into());
        }
        Ok(self.events.push(kind, body))
    }
    /// The agent's newest stderr bytes, with the route token and credential-shaped lines redacted.
    pub fn stderr_tail(&self) -> String {
        let raw = self.stderr.lock().map(|r| r.text()).unwrap_or_default();
        self.redact.lines(&raw)
    }

    /// Run one turn; blocks until its stop reason. One turn at a time. If the agent exits without
    /// answering (a grandchild may still hold its stdout open), the turn ends a second later.
    pub fn prompt(&self, blocks: Vec<Value>) -> Result<String, String> {
        let blocks = Value::Array(blocks);
        if (self.scan)(&blocks.to_string()) {
            return Err("refused: the prompt carries a credential shape; it was not sent".into());
        }
        if self.closed.load(SeqCst) {
            return Err("the session is closed".into());
        }
        {
            let _start = self.turn.start.lock().unwrap_or_else(|p| p.into_inner());
            if self
                .turn
                .active
                .compare_exchange(false, true, SeqCst, SeqCst)
                .is_err()
            {
                return Err("a turn is already running".into());
            }
            self.turn.cancelling.store(false, SeqCst);
            self.turn.gen.fetch_add(1, SeqCst);
        }
        let (tx, mut rx) = oneshot::channel();
        if self.cmd.send(Cmd::Prompt(blocks, tx)).is_err() {
            self.turn.active.store(false, SeqCst);
            return Err("the agent connection is closed".into());
        }
        let (exited, turn, events) = (self.exited.clone(), self.turn.clone(), self.events.clone());
        self.rt.block_on(async move {
            let mut exited_at: Option<Instant> = None;
            loop {
                tokio::select! {
                    r = &mut rx => {
                        // The reply can be dropped without an answer (the connection ended with the
                        // prompt queued): end the turn here too, so the session takes the next one.
                        let r = r.unwrap_or_else(|_| Err(EXITED_MID_TURN.into()));
                        end_turn(&events, &turn, &r, false);
                        return r;
                    }
                    _ = tokio::time::sleep(Duration::from_millis(100)) => {
                        if !exited.load(SeqCst) {
                            continue;
                        }
                        if exited_at.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(1) {
                            continue;
                        }
                        let killed = turn.cancelling.load(SeqCst);
                        let r = if killed { Ok("cancelled".to_string()) } else { Err(EXITED_MID_TURN.to_string()) };
                        end_turn(&events, &turn, &r, killed);
                        return r;
                    }
                }
            }
        })
    }

    /// `authenticate` with one of the agent's own method ids. Core never sends a key (WP14).
    pub fn authenticate(&self, method_id: &str) -> Result<(), String> {
        if (self.scan)(method_id) {
            return Err("refused: authenticate never carries a credential".into());
        }
        let (tx, rx) = oneshot::channel();
        self.cmd
            .send(Cmd::Authenticate(method_id.to_string(), tx))
            .map_err(|_| "the agent connection is closed".to_string())?;
        rx.blocking_recv()
            .unwrap_or_else(|_| Err("the agent connection closed".into()))
    }

    /// `session/cancel`; if the turn has not ended within the grace, the agent's process group is
    /// killed and the turn ends `cancelled`.
    /// The cancel and its deadline belong to the turn running when it was called: the kill is
    /// decided under the turn-start lock for that turn only. The SIGKILL itself is delivered by the
    /// process-group owner task just after, so a turn started in that instant can still be cut short.
    pub fn cancel(&self) -> Result<(), String> {
        // Read the turn and mark it cancelling under the start lock, so a turn that starts right
        // now is either the one cancelled (it started first) or untouched (its start resets the
        // flag after this).
        let mine = {
            let _start = self.turn.start.lock().unwrap_or_else(|p| p.into_inner());
            self.turn.cancelling.store(true, SeqCst);
            self.turn.gen.load(SeqCst)
        };
        self.cmd
            .send(Cmd::Cancel)
            .map_err(|_| "the agent connection is closed".to_string())?;
        let end = Instant::now() + self.cancel_grace;
        let mut seen = self.events.after(u64::MAX, Duration::ZERO).1;
        let running = |t: &TurnState| t.active.load(SeqCst) && t.gen.load(SeqCst) == mine;
        while running(&self.turn) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let _start = self.turn.start.lock().unwrap_or_else(|p| p.into_inner());
                if running(&self.turn) {
                    self.kill_now();
                }
                break;
            }
            seen = self
                .events
                .after(seen, left.min(Duration::from_millis(50)))
                .1;
        }
        Ok(())
    }

    /// Runs `f` once when the agent's process exits, for any reason (its own exit, a close, a
    /// kill), after the exit is in the event log; at once, on this thread, if it has exited
    /// already. Core revokes the session's gateway bearer here (L1-WP16a).
    pub fn on_exit(&self, f: Box<dyn FnOnce() + Send>) {
        let mut g = self.exit_hooks.lock().unwrap_or_else(|p| p.into_inner());
        match g.as_mut() {
            Some(v) => v.push(f),
            None => {
                drop(g);
                f();
            }
        }
    }

    /// Stop the agent: SIGTERM to its group, up to 2 s to exit, then SIGKILL.
    pub fn close(self) {
        self.shutdown();
    }

    /// [`Session::close`] through a shared handle: the agent's group is stopped and later turns are
    /// refused.
    pub fn shutdown(&self) {
        self.closed.store(true, SeqCst);
        let _ = self.signal.send(false);
        let end = Instant::now() + Duration::from_secs(2);
        while !self.exited.load(SeqCst) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.kill_now();
    }

    /// SIGKILL to the agent's group, through the task that owns it: once the leader is reaped the
    /// request goes nowhere, so a late call (Drop of a handle kept after exit) never signals a
    /// reused id.
    fn kill_now(&self) {
        let _ = self.signal.send(true);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.kill_now();
    }
}
