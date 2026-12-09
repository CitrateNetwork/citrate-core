//! L5-WP16b part 2 (planset v060, AR-E7.5): the eval-only llama-server an in-app eval runs
//! against, and the completion command the runner's two transports call.
//!
//! The lead's decision (LOG.md 2026-11-30T08:31Z), applied here:
//! 1. The candidate adapter is served by a SEPARATE llama-server on its own loopback port. It is
//!    never registered with the model proxy, the router or any agent tool: only
//!    [`lora_eval_complete`] reaches it, with the session id [`lora_eval_begin`] returned. It is
//!    stopped when the eval ends ([`lora_eval_end`]), on cancel (the same command) and on quit
//!    (L5's `on_exit` hook calls [`EvalSessions::stop_all`]).
//! 2. It is started by the same `LlamaServerManager` as the chat server (the same argv builder,
//!    per-launch API key in the environment, supervisor and health probe) plus `--lora`, without
//!    the chat server's projector; every request has temperature 0 and a fixed seed.
//! 3. Both servers must fit the serve plan's memory budget, with the adapter ([`placement`]);
//!    otherwise, or when either size is unknown, the chat server stops for the run and starts again
//!    after it, and the app says "chat pauses while the adapter is tested". Never over-committed.
//! 4. Nothing here decides anything: the scorecards go to `lora_eval_save` and the eval gate's
//!    ACCEPT or REJECT alone decides whether the chat server ever loads the adapter.
//!
//! llama.cpp b9438 and b10909 both ignore `--lora-init-without-apply` (checked on host 1, LOG.md
//! 2026-11-30, L5-WP13 step 2), so every request carries the adapter's scale explicitly: 0.0 for
//! the base run, 1.0 for the candidate run, on the one eval server.
//!
//! Data sources (Rule 7): the selected base model (`ServeState`), the serve plan
//! (`serve_plan::plan_for_model`), the member's adapter file, copied into
//! `<app data>/adapters/<sha256>.evalrun/` and re-hashed against the sha the member gave; the eval
//! server's `/v1/chat/completions` replies.

use crate::serve::LlamaServerManager;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// The fixed seed of every eval request.
pub const EVAL_SEED: u64 = 42;
/// How long the eval server may take to load the model.
const START_DEADLINE: Duration = Duration::from_secs(180);
/// How long one completion may take.
const COMPLETION_TIMEOUT: Duration = Duration::from_secs(180);
/// The largest request or reply passed through.
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Which run a request belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalSide {
    Base,
    Candidate,
}

/// The OpenAI-shaped request: the runner's messages and tools, temperature 0, the fixed seed and
/// the adapter's scale for this side.
pub fn completion_body(messages: &Value, tools: &Value, side: EvalSide) -> Result<Value, String> {
    let msgs = messages.as_array().filter(|m| !m.is_empty());
    let Some(msgs) = msgs else {
        return Err("an eval request needs at least one message".into());
    };
    let Some(tools) = tools.as_array() else {
        return Err("the eval tools must be a list".into());
    };
    let scale = match side {
        EvalSide::Base => 0.0,
        EvalSide::Candidate => 1.0,
    };
    let mut body = json!({
        "messages": msgs,
        "temperature": 0.0,
        "seed": EVAL_SEED,
        "stream": false,
        "lora": [{"id": 0, "scale": scale}],
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools.clone());
    }
    Ok(body)
}

/// The assistant message of a reply (`choices[0].message`): content (empty when null) and any
/// tool calls, in the runner's `AssistantMessage` shape.
pub fn assistant_message(reply: &Value) -> Result<Value, String> {
    let m = reply
        .pointer("/choices/0/message")
        .ok_or("the eval model sent no answer")?;
    let mut out = json!({
        "role": "assistant",
        "content": m.get("content").and_then(Value::as_str).unwrap_or(""),
    });
    if let Some(calls) = m.get("tool_calls").filter(|c| c.is_array()) {
        out["tool_calls"] = calls.clone();
    }
    Ok(out)
}

/// Where the eval server runs relative to the chat server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// Beside a running chat server (both fit), or no chat server is running.
    Beside,
    /// The chat server stops for the run and starts again after it.
    PauseChat,
}

impl Placement {
    /// What the app says while the eval runs.
    pub fn note(self) -> Option<&'static str> {
        match self {
            Placement::Beside => None,
            Placement::PauseChat => {
                Some("chat pauses while the adapter is tested, and starts again when it is done")
            }
        }
    }
}

/// Both servers and the adapter must fit `budget`; an unknown size never counts as fitting.
pub fn placement(
    chat_running: bool,
    budget: Option<u64>,
    one_server_bytes: Option<u64>,
    adapter_bytes: u64,
) -> Placement {
    if !chat_running {
        return Placement::Beside;
    }
    let need = one_server_bytes
        .and_then(|one| one.checked_mul(2))
        .and_then(|two| two.checked_add(adapter_bytes));
    match (budget, need) {
        (Some(b), Some(n)) if n <= b => Placement::Beside,
        _ => Placement::PauseChat,
    }
}

fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("cannot read the adapter ({e})"))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("cannot read the adapter ({e})"))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// The largest adapter file an eval copies. A LoRA adapter is megabytes to low gigabytes; a larger
/// file is refused before anything is copied (R1b: a named device or an endless file must never
/// fill the disk while the one eval slot is held).
pub const MAX_ADAPTER_BYTES: u64 = 4 << 30;

/// Every GGUF file starts with these four bytes.
const GGUF_MAGIC: [u8; 4] = *b"GGUF";

/// Open `src` for reading only when it is a regular file of at most `cap` bytes. The type is
/// judged on the path before it is opened (a FIFO or a device is never opened, so nothing
/// blocks), and again on the open handle. On Unix the open is non-blocking as well.
fn open_regular(src: &Path, cap: u64) -> Result<std::fs::File, String> {
    let read_err = |e: std::io::Error| format!("cannot read the adapter ({e})");
    let judge = |m: &std::fs::Metadata| -> Result<(), String> {
        if !m.is_file() {
            return Err("the adapter is not a regular file".into());
        }
        if m.len() > cap {
            return Err(format!("the adapter is larger than {cap} bytes"));
        }
        Ok(())
    };
    judge(&std::fs::metadata(src).map_err(read_err)?)?;
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK);
    }
    let f = opts.open(src).map_err(read_err)?;
    judge(&f.metadata().map_err(read_err)?)?;
    Ok(f)
}

/// [`stage_candidate_capped`] with [`MAX_ADAPTER_BYTES`].
pub fn stage_candidate(src: &Path, sha256: &str, run_dir: &Path) -> Result<PathBuf, String> {
    stage_candidate_capped(src, sha256, run_dir, MAX_ADAPTER_BYTES)
}

/// Copy the member's adapter into `run_dir` and check the COPY's hash against `sha256`, so the
/// eval server serves exactly the bytes the scorecards will be stamped with. Only a regular GGUF
/// file of at most `cap` bytes is copied, through a reader bounded at `cap + 1` bytes so a file
/// that grows during the copy is refused too. A refusal leaves nothing in `run_dir`.
pub fn stage_candidate_capped(
    src: &Path,
    sha256: &str,
    run_dir: &Path,
    cap: u64,
) -> Result<PathBuf, String> {
    use std::io::{Read, Write};
    let want = sha256.trim().to_ascii_lowercase();
    if want.len() != 64 || !want.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("the adapter hash must be a sha256 hex string (64 characters)".into());
    }
    let mut f = open_regular(src, cap)?;
    let mut magic = [0u8; 4];
    if f.read_exact(&mut magic).is_err() || magic != GGUF_MAGIC {
        return Err("the adapter is not a GGUF file".into());
    }
    std::fs::create_dir_all(run_dir).map_err(|e| format!("cannot prepare the eval ({e})"))?;
    let part = run_dir.join("candidate.gguf.part");
    let dest = run_dir.join("candidate.gguf");
    let staged = (|| -> Result<(), String> {
        let copy_err = |e: std::io::Error| format!("cannot copy the adapter ({e})");
        let mut out = std::fs::File::create(&part).map_err(copy_err)?;
        out.write_all(&magic).map_err(copy_err)?;
        let rest = std::io::copy(&mut f.take(cap.saturating_sub(3)), &mut out).map_err(copy_err)?;
        if rest + 4 > cap {
            return Err(format!("the adapter is larger than {cap} bytes"));
        }
        out.sync_all().map_err(copy_err)?;
        drop(out);
        if sha256_file(&part)? != want {
            return Err("the adapter file does not match its hash; pick it again".into());
        }
        std::fs::rename(&part, &dest).map_err(copy_err)
    })();
    match staged {
        Ok(()) => Ok(dest),
        Err(e) => {
            let _ = std::fs::remove_dir_all(run_dir);
            Err(e)
        }
    }
}

/// A free loopback port that is not `chat_port`.
pub fn pick_eval_port(chat_port: u16) -> Result<u16, String> {
    for _ in 0..8 {
        let l = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .map_err(|e| format!("no loopback port for the eval ({e})"))?;
        let p = l.local_addr().map_err(|e| e.to_string())?.port();
        if p != chat_port {
            return Ok(p);
        }
    }
    Err("no loopback port for the eval".into())
}

// ── the one eval session ──────────────────────────────────────────────────────────────────────

struct Open {
    id: u64,
    server: Option<LlamaServerManager>,
    paused_chat: bool,
    run_dir: Option<PathBuf>,
}

/// Managed state: at most one eval server at a time.
#[derive(Default)]
pub struct EvalSessions {
    inner: Mutex<(u64, Option<Open>)>,
}

impl EvalSessions {
    fn lock(&self) -> std::sync::MutexGuard<'_, (u64, Option<Open>)> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hold the slot for a new session; refused while one is open.
    pub fn reserve(&self) -> Result<u64, String> {
        let mut g = self.lock();
        if g.1.is_some() {
            return Err("an adapter test is already running".into());
        }
        g.0 += 1;
        let id = g.0;
        g.1 = Some(Open {
            id,
            server: None,
            paused_chat: false,
            run_dir: None,
        });
        Ok(id)
    }

    /// Whether `id` is the open session (the commands check it through `endpoint` and `end`).
    #[cfg(test)]
    pub fn check(&self, id: u64) -> Result<(), String> {
        match &self.lock().1 {
            Some(o) if o.id == id => Ok(()),
            _ => Err("that adapter test has ended".into()),
        }
    }

    /// Hand the started server to session `id`. False (and the server stopped) when that session
    /// is no longer open.
    pub(crate) fn attach(
        &self,
        id: u64,
        server: LlamaServerManager,
        paused_chat: bool,
        run_dir: PathBuf,
    ) -> bool {
        let mut g = self.lock();
        match g.1.as_mut().filter(|o| o.id == id) {
            Some(o) => {
                o.server = Some(server);
                o.paused_chat = paused_chat;
                o.run_dir = Some(run_dir);
                true
            }
            None => {
                drop(g);
                // The slot ended while the server started (quit, or `lora_eval_end`): the server
                // has no owner left, so it stops here rather than outlive the session.
                server.stop();
                false
            }
        }
    }

    /// Free the slot without stopping anything (a reservation that never started).
    pub fn release(&self, id: u64) {
        let mut g = self.lock();
        if g.1.as_ref().is_some_and(|o| o.id == id) {
            g.1 = None;
        }
    }

    /// End session `id`: stop its server and remove its staged copy. Returns whether chat was
    /// paused for it (the caller starts chat again).
    fn end(&self, id: u64) -> Result<bool, String> {
        let open = {
            let mut g = self.lock();
            match &g.1 {
                Some(o) if o.id == id => g.1.take(),
                _ => return Err("that adapter test has ended".into()),
            }
        };
        Ok(open.map(teardown).unwrap_or(false))
    }

    /// Stop any eval server (app quit). Chat is not restarted.
    pub fn stop_all(&self) {
        let open = self.lock().1.take();
        if let Some(o) = open {
            teardown(o);
        }
    }

    /// The running server's URL and key for session `id`.
    fn endpoint(&self, id: u64) -> Result<(String, zeroize::Zeroizing<String>), String> {
        match &self.lock().1 {
            Some(Open {
                id: open,
                server: Some(s),
                ..
            }) if *open == id => Ok((s.base_url(), s.api_key())),
            _ => Err("that adapter test has ended".into()),
        }
    }
}

fn teardown(o: Open) -> bool {
    if let Some(s) = o.server {
        s.stop();
    }
    if let Some(d) = o.run_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    o.paused_chat
}

// ── commands ──────────────────────────────────────────────────────────────────────────────────

/// What [`lora_eval_begin`] returns.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalSession {
    pub session_id: u64,
    pub placement: Placement,
    pub note: Option<&'static str>,
    /// The served base model's name (its file name without `.gguf`), for the scorecards: the gate
    /// later checks the adapter against the model served when it is loaded.
    pub model: String,
}

/// The scorecard model name of a model file: its file name without `.gguf`.
pub fn model_name(path: &Path) -> String {
    let f = path
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    f.strip_suffix(".gguf").map(str::to_string).unwrap_or(f)
}

fn sessions(app: &tauri::AppHandle) -> Result<tauri::State<'_, EvalSessions>, String> {
    use tauri::Manager;
    app.try_state::<EvalSessions>()
        .ok_or_else(|| "internal: eval state unavailable".to_string())
}

fn serve(app: &tauri::AppHandle) -> Result<tauri::State<'_, crate::serve::ServeState>, String> {
    use tauri::Manager;
    app.try_state::<crate::serve::ServeState>()
        .ok_or_else(|| "internal: serve state unavailable".to_string())
}

/// Start the chat server again after a paused eval, as `model_serve_start` does.
fn resume_chat(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    let st0 = serve(app)?;
    let st1 = app
        .try_state::<crate::model::ModelState>()
        .ok_or("internal: model state unavailable")?;
    crate::fl_rounds::reapply_before_start(app);
    super::model_companion::reapply_before_start(app);
    let plan = crate::serve_plan::plan_or_unsized(crate::serve_plan::plan_for_model(
        app,
        &st0.0.current_model_path(),
    ));
    crate::serve::model_serve_start_sync(st0, st1, plan)
}

fn begin(
    app: &tauri::AppHandle,
    id: u64,
    adapter_path: &str,
    sha: &str,
) -> Result<EvalSession, String> {
    use tauri::Manager;
    let chat = serve(app)?;
    let model = chat.0.current_model_path();
    let ready = model
        .parent()
        .zip(model.file_name())
        .is_some_and(|(d, f)| crate::model::is_file_ready(d, &f.to_string_lossy()));
    if !ready {
        return Err("the base model is not downloaded and verified on this device".into());
    }
    let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let run_dir = data
        .join("adapters")
        .join(format!("{}.evalrun", sha.trim().to_ascii_lowercase()));
    let staged = stage_candidate(Path::new(adapter_path), sha, &run_dir)?;
    let plan = crate::serve_plan::plan_or_unsized(crate::serve_plan::plan_for_model(app, &model));
    let model_bytes = std::fs::metadata(&model).ok().map(|m| m.len());
    let gguf = crate::serve_plan::read_gguf_facts(&model);
    let kv = crate::serve_plan::kv_bytes_per_token(gguf.as_ref());
    let one = model_bytes.map(|m| crate::serve_plan::required_bytes(m, kv, plan.ctx_size));
    let adapter_bytes = std::fs::metadata(&staged)
        .map(|m| m.len())
        .unwrap_or(u64::MAX);
    let place = placement(chat.0.is_running(), plan.budget_bytes, one, adapter_bytes);
    let paused = place == Placement::PauseChat;
    if paused {
        chat.0.stop();
    }
    let fail = |e: String| -> String {
        let _ = std::fs::remove_dir_all(&run_dir);
        if paused {
            let _ = resume_chat(app);
        }
        e
    };
    let bin = crate::serve::resolve_llama_bin(app).map_err(fail)?;
    let port = pick_eval_port(chat.0.port()).map_err(fail)?;
    let server = LlamaServerManager::new(bin, model.clone(), run_dir.join("crash.json"), port);
    server.set_lora(Some(staged));
    server
        .start_with_plan(true, plan)
        .map_err(|e| fail(e.to_string()))?;
    let health = format!("http://127.0.0.1:{port}/health");
    let started = std::time::Instant::now();
    while !crate::serve::http_health_ok(&health) {
        if started.elapsed() > START_DEADLINE {
            server.stop();
            return Err(fail("the eval model did not start in time".into()));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    if !sessions(app)?.attach(id, server, paused, run_dir.clone()) {
        return Err(fail("the adapter test ended while it started".into()));
    }
    Ok(EvalSession {
        session_id: id,
        placement: place,
        note: place.note(),
        model: model_name(&model),
    })
}

/// **Command, lora_eval_begin.** Start the eval-only llama-server for the adapter at
/// `adapter_path` (whose sha256 the member gave). Webview only; no agent or MCP tool maps here.
/// Data source: the selected base model and its serve plan, and the adapter file, copied and
/// re-hashed.
#[tauri::command]
pub async fn lora_eval_begin(
    app: tauri::AppHandle,
    adapter_path: String,
    adapter_sha256: String,
) -> Result<EvalSession, String> {
    crate::blocking::off_main(move || {
        let st = sessions(&app)?;
        let id = st.reserve()?;
        begin(&app, id, &adapter_path, &adapter_sha256).inspect_err(|_| st.release(id))
    })
    .await
}

/// **Command, lora_eval_complete.** One chat completion for the eval run `side` of session
/// `session_id`, on the eval server only, with temperature 0, the fixed seed and the adapter's
/// scale for that side. Returns the assistant message.
/// Data source: the eval server's `/v1/chat/completions` reply.
#[tauri::command]
pub async fn lora_eval_complete(
    app: tauri::AppHandle,
    session_id: u64,
    side: EvalSide,
    messages: Value,
    tools: Value,
) -> Result<Value, String> {
    crate::blocking::off_main(move || {
        let (url, key) = sessions(&app)?.endpoint(session_id)?;
        let body = serde_json::to_vec(&completion_body(&messages, &tools, side)?)
            .map_err(|e| e.to_string())?;
        if body.len() > MAX_BODY_BYTES {
            return Err("the eval request is too large".into());
        }
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(COMPLETION_TIMEOUT))
            .build()
            .new_agent();
        let auth = zeroize::Zeroizing::new(format!("Bearer {}", key.as_str()));
        let mut resp = agent
            .post(&format!("{url}/chat/completions"))
            .header("Authorization", auth.as_str())
            .header("Content-Type", "application/json")
            .send(&body[..])
            .map_err(|e| format!("the eval model did not answer ({e})"))?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY_BYTES as u64)
            .read_to_string()
            .map_err(|e| format!("the eval model's answer could not be read ({e})"))?;
        if status != 200 {
            return Err(format!("the eval model refused the request ({status})"));
        }
        let v: Value =
            serde_json::from_str(&text).map_err(|_| "the eval model's answer is not JSON")?;
        assistant_message(&v)
    })
    .await
}

/// **Command, lora_eval_end.** End (or cancel) eval session `session_id`: stop the eval server,
/// remove the staged copy, and start chat again if it was paused. Returns whether it was.
/// Data source: the session this app started.
#[tauri::command]
pub async fn lora_eval_end(app: tauri::AppHandle, session_id: u64) -> Result<bool, String> {
    crate::blocking::off_main(move || {
        let paused = sessions(&app)?.end(session_id)?;
        if paused {
            resume_chat(&app)?;
        }
        Ok(paused)
    })
    .await
}
