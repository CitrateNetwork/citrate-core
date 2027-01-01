//! citrate-core — the `llama-server` sidecar (BC-3.2). @rule8-adjacent · spawns
//! an OS process serving OpenAI-compatible inference on loopback.
//!
//! BC-3.2 runs the locally-downloaded + verified Gemma GGUF (BC-3.1) via a
//! bundled `llama-server` (llama.cpp) under the [`crate::supervisor::Supervisor`].
//! `llama-server` serves an OpenAI-compatible `/v1/chat/completions`, so the local
//! model is simply an ai.rs provider whose `baseURL = http://127.0.0.1:<port>/v1`.
//! PBA-L7b-001: the server is AUTHENTICATED with a per-session random API key
//! (passed via the `LLAMA_API_KEY` env, never argv) that `ai_chat_local*` present as
//! their bearer; llama.cpp reflects any `Origin`, so a keyless server was drivable
//! by any web page the member visited.
//!
//! ## Grounded runtime facts
//! - CLI: `llama-server -m <gguf> --host 127.0.0.1 --port <p> --ctx-size <n> [-ngl <layers>]`
//!   (llama.cpp). It exposes `/health` and `/v1/models` for a liveness probe.
//! - HUP-S1.6: `--ctx-size` and `-ngl` come from the [`crate::serve_plan::ServePlan`] computed
//!   from the effective hardware tier at each start (see serve_plan.rs).
//! - Loopback-only bind (`127.0.0.1`) — the sidecar is LOCAL; nothing remote.
//! - `llama-server` is a SPAWNED binary, NOT a cargo dep. No llama.cpp bindings /
//!   heavy crates enter the src-tauri tree (SCOPE.md lean-tree gate).
//!
//! ## Fail-closed (Rule 1)
//! `start_if_ready` refuses to spawn unless the model is verified-`Ready`
//! (BC-3.1) AND the `llama-server` binary is actually bundled. A missing model or
//! a not-yet-bundled binary yields an HONEST error — never a silent no-op that
//! the UI could misread as a working local model.
//!
//! ## Honest gap (documented, not faked)
//! The `llama-server` platform binaries are a WO-2/S7 packaging deliverable (like
//! the node binary — gitignored, CI cross-build out of scope here). This module
//! builds the resolve + spawn + health + route LOGIC and unit-tests it against a
//! stub; the real binary + real inference are a manual/integration proof.

// BC-3.2: the production resolve/spawn surface only runs in a real Tauri build
// with the bundled binary; the stub drives CI. Some surface is reached only by
// the onboarding wiring + tests until then, mirroring node.rs/memory.rs.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::supervisor::{
    BackoffPolicy, HealthCheck, SidecarSpec, Supervisor, SupervisorConfig, SupervisorState,
};

/// The default loopback port the local `llama-server` binds. Kept distinct from
/// the node RPC (8545) and the node-agent supervision port (19600).
pub const DEFAULT_LLAMA_PORT: u16 = 18080;

/// The context window (`--ctx-size`) before a hardware plan is computed, and the plan's floor
/// and fallback (HUP-S1.6: [`crate::serve_plan::MIN_CTX`]).
pub(crate) const DEFAULT_CTX_SIZE: u32 = crate::serve_plan::MIN_CTX;

/// How often the liveness probe checks the server's `/health` while Running.
const HEALTH_INTERVAL: Duration = Duration::from_secs(5);

/// A llama.cpp cold-start (mmap a ~5 GB GGUF + build the graph) can take tens of
/// seconds, so the sustained-healthy window is longer than the supervisor default
/// (mirrors node.rs's NODE_HEALTHY_AFTER rationale).
const LLAMA_HEALTHY_AFTER: Duration = Duration::from_secs(60);

/// The health-probe STARTUP GRACE (`HealthCheck::grace`). Until this elapses after
/// a (re)spawn, a failing `/health` probe does NOT restart the server — it is
/// presumed still loading. Without this, a cold start (mmap the ~4.6 GB GGUF +
/// build the Metal graph, tens of seconds on member hardware and slower on a cold
/// disk) fails the first 5s probe, the supervisor kills the server mid-load, and
/// it crash-loops to terminal `Failed` before it can ever bind — the exact bug
/// seen in the wild (9 consecutive "health check failed" records, empty stderr).
/// Generous (3 min) so even a slow first load on a spinning disk completes; a
/// genuinely dead server is still caught the moment the grace expires.
const LLAMA_START_GRACE: Duration = Duration::from_secs(180);

/// PBA-L7b-001: the env var llama.cpp reads its API key from (`--api-key` equivalent).
/// Passed through the child's environment, never argv (argv is world-readable via `ps`).
pub const LLAMA_API_KEY_ENV: &str = "LLAMA_API_KEY";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// A llama-server sidecar error, surfaced to the bridge as a string.
#[derive(Debug)]
pub enum ServeError {
    /// The local model is not verified-`Ready` (BC-3.1) — refuse to spawn.
    ModelNotReady,
    /// The bundled `llama-server` binary could not be located (WO-2 gap).
    BinaryNotFound(String),
    /// The supervisor refused to start the sidecar (thread/spawn failure).
    Spawn(String),
    /// The sidecar is already running (idempotent-start guard).
    AlreadyRunning,
    /// PBA-L7b-009: something else already holds the loopback port. Refuse to start rather
    /// than send the member's chat context (and the session API key) to whoever holds it.
    PortInUse(u16),
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServeError::ModelNotReady => {
                write!(f, "local model is not ready (download + verify first)")
            }
            ServeError::BinaryNotFound(m) => write!(f, "llama-server binary not bundled: {m}"),
            ServeError::Spawn(m) => write!(f, "llama-server spawn error: {m}"),
            ServeError::AlreadyRunning => write!(f, "llama-server already running"),
            ServeError::PortInUse(p) => write!(
                f,
                "loopback port {p} is already held by another process; refusing to start the local model server"
            ),
        }
    }
}

impl std::error::Error for ServeError {}

type Result<T> = std::result::Result<T, ServeError>;

/// The bridge status shape for the llama-server sidecar. Public facts only —
/// supervisor state + the local baseURL + whether it is health-probed alive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServeStatus {
    /// "stopped" | "starting" | "running" | "restarting" | "failed".
    pub state: String,
    /// The local OpenAI-compatible baseURL (`http://127.0.0.1:<port>/v1`).
    #[serde(rename = "baseURL")]
    pub base_url: String,
    /// A fresh `/health` success for this incarnation, not just a live process.
    pub healthy: bool,
    /// HUP-S1.6: the `--ctx-size` of the current plan.
    #[serde(rename = "ctxTokens", default = "default_ctx_tokens")]
    pub ctx_tokens: u32,
    /// HUP-S1.6: the `-ngl` of the current plan (`None` = the flag is not passed).
    #[serde(rename = "gpuLayers", default)]
    pub gpu_layers: Option<u32>,
    /// HUP-S1.6: why the plan is what it is, in plain language.
    #[serde(rename = "planNotes", default)]
    pub plan_notes: Vec<String>,
}

fn default_ctx_tokens() -> u32 {
    DEFAULT_CTX_SIZE
}

// ---------------------------------------------------------------------------
// The manager: the resolved binary + the model path + the port + (while running)
// a live Supervisor. Mirrors node.rs::NodeManager.
// ---------------------------------------------------------------------------

/// The llama-server sidecar manager. Owns the resolved binary, the model path
/// (BC-3.1's verified GGUF), the loopback port, and (while running) a live
/// [`Supervisor`]. Managed as Tauri state.
pub struct LlamaServerManager {
    /// The bundled `llama-server` binary path (Tauri resource dir or override).
    bin: PathBuf,
    /// The verified model GGUF path (the `-m` arg). Interior-mutable so the active model can be
    /// switched at runtime ([`Self::select_model`]) without rebuilding the managed state.
    model_path: Mutex<PathBuf>,
    /// Where crash records are appended.
    crash_record_path: PathBuf,
    /// The loopback port the server binds.
    port: u16,
    /// The `/health` probe cadence. Production uses [`HEALTH_INTERVAL`]; the spawn-
    /// wiring test overrides it to a long interval so the 5s bind race against a
    /// never-answering stub port cannot flip Running→Backoff mid-poll (F-2). The
    /// health-driven restart itself keeps its own dedicated coverage.
    health_interval: Duration,
    /// Test-only argv override. Production is `None` → the grounded llama-server
    /// argv ([`Self::spawn_args`]). The spawn-wiring test sets this to a genuinely
    /// long-lived stub argv (e.g. `sleep 3600`) so the child actually SITS in
    /// Running rather than crash-looping (F-2): the real llama-server argv fed to a
    /// `sleep` stub is rejected as bad usage and exits instantly, which is what made
    /// the test race the transient Running window. This never affects production.
    #[cfg(test)]
    spawn_args_override: Option<Vec<String>>,
    /// The live supervisor, present only while the sidecar is running.
    sup: Mutex<Option<Supervisor>>,
    /// PBA-L7b-001: the per-session API key (256-bit, hex).
    api_key: Zeroizing<String>,
    /// HUP-S1.6: the serve plan (`--ctx-size`, `-ngl`) the server is (or will be) started with.
    plan: Mutex<crate::serve_plan::ServePlan>,
    /// HUP-S9.4: a LoRA adapter passed as `--lora`. Set only through `fl_rounds` after the eval
    /// gate accepted that exact file; cleared whenever the base model changes.
    lora: Mutex<Option<PathBuf>>,
    /// L5-WP07: the vision projector passed as `--mmproj`: only a projector verified against its
    /// pin, set for its own base model; cleared whenever the base model changes.
    mmproj: Mutex<Option<PathBuf>>,
    /// L5-WP07: the `--mmproj` the live supervisor was started with (none while stopped).
    launched_mmproj: Mutex<Option<PathBuf>>,
    /// L5-WP07: serializes select, stop and a projector restart, so a restart never undoes a
    /// selection made meanwhile.
    switch: Mutex<()>,
    /// L5-WP07: bumped whenever the selected model path changes.
    selection_gen: AtomicU64,
}

impl LlamaServerManager {
    /// This service's supervisor slot, for the services registry's read-only snapshot (K1a-2).
    pub(crate) fn supervisor_slot(&self) -> &Mutex<Option<Supervisor>> {
        &self.sup
    }

    /// Build a manager over an explicit binary, model path, crash path, and port.
    /// Production uses [`build_serve_state`]; tests inject a stub binary + a temp
    /// model + a temp crash path.
    pub fn new(bin: PathBuf, model_path: PathBuf, crash_record_path: PathBuf, port: u16) -> Self {
        LlamaServerManager {
            bin,
            model_path: Mutex::new(model_path),
            crash_record_path,
            port,
            health_interval: HEALTH_INTERVAL,
            #[cfg(test)]
            spawn_args_override: None,
            sup: Mutex::new(None),
            api_key: mint_api_key(),
            plan: Mutex::new(crate::serve_plan::ServePlan::not_sized()),
            lora: Mutex::new(None),
            mmproj: Mutex::new(None),
            launched_mmproj: Mutex::new(None),
            switch: Mutex::new(()),
            selection_gen: AtomicU64::new(0),
        }
    }

    /// PBA-L7b-001: the per-session API key `ai_chat_local*` presents as its bearer.
    pub fn api_key(&self) -> Zeroizing<String> {
        self.api_key.clone()
    }

    /// The running server's loopback port and its per-session key, for the model proxy's local
    /// route (`lanes::l1::local_forward`); `None` unless this manager's server is Running, so the
    /// key is only ever sent to a server Core started and still supervises.
    pub(crate) fn live_key(&self) -> Option<(u16, Zeroizing<String>)> {
        self.is_running().then(|| (self.port, self.api_key.clone()))
    }

    /// Test hook: override the `/health` probe cadence. Used by the spawn-wiring
    /// test to disable the 5s race that made it flaky (F-2). The health-driven
    /// restart path has its own dedicated coverage and is unaffected.
    #[cfg(test)]
    pub fn with_health_interval(mut self, interval: Duration) -> Self {
        self.health_interval = interval;
        self
    }

    /// Test hook: override the spawned argv so a `sleep`-style stub is a genuinely
    /// long-lived child (a valid duration arg) rather than crash-looping on the
    /// rejected llama-server argv. Makes the spawn-wiring test deterministic (F-2).
    #[cfg(test)]
    pub fn with_spawn_args(mut self, args: Vec<String>) -> Self {
        self.spawn_args_override = Some(args);
        self
    }

    /// The local OpenAI-compatible baseURL (`http://127.0.0.1:<port>/v1`). The key is separate
    /// ([`Self::api_key`]); it is never embedded in the URL.
    /// This is the ai.rs LOCAL provider endpoint.
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    /// The loopback port the local `llama-server` binds. `ai_chat_local` reads this
    /// (Rust-owned) so the LOCAL inference URL is derived in Rust, never supplied
    /// by the webview (F-1).
    pub fn port(&self) -> u16 {
        self.port
    }

    /// HUP-S1.6: replace the serve plan. Takes effect at the next (re)spawn.
    pub fn set_plan(&self, plan: crate::serve_plan::ServePlan) {
        *self.plan.lock().unwrap_or_else(|e| e.into_inner()) = plan;
    }

    /// HUP-S1.6: the current serve plan.
    pub fn plan(&self) -> crate::serve_plan::ServePlan {
        self.plan.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// HUP-S9.4: set (or clear) the LoRA adapter. Takes effect at the next (re)spawn.
    pub fn set_lora(&self, path: Option<PathBuf>) {
        *self.lora.lock().unwrap_or_else(|e| e.into_inner()) = path;
    }

    /// HUP-S9.4: set the adapter only if `expected_model_file` (the base model the eval gate
    /// authorized it for) is still the selected model, checked under the model lock so a model
    /// switch cannot slip in between the check and the set.
    pub fn set_lora_for_model(
        &self,
        path: PathBuf,
        expected_model_file: &str,
    ) -> std::result::Result<(), String> {
        let guard = self.model_path.lock().unwrap_or_else(|e| e.into_inner());
        let current = guard
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        if current != expected_model_file {
            return Err(format!(
                "the selected model changed to {current} while the adapter was being loaded; nothing was loaded"
            ));
        }
        self.set_lora(Some(path));
        Ok(())
    }

    /// L5-WP07: set (or clear) the vision projector passed as `--mmproj`.
    pub fn set_mmproj(&self, path: Option<PathBuf>) {
        *self.mmproj.lock().unwrap_or_else(|e| e.into_inner()) = path;
    }

    /// L5-WP07: set the projector only if `expected_model_file` (the base it is pinned to) is
    /// still the selected model, checked under the model lock (as for an adapter). Returns the
    /// selection generation it was set under (for [`Self::restart_if_selection`]).
    pub fn set_mmproj_for_model(
        &self,
        path: PathBuf,
        expected_model_file: &str,
    ) -> std::result::Result<u64, String> {
        let guard = self.model_path.lock().unwrap_or_else(|e| e.into_inner());
        let current = guard
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default();
        if current != expected_model_file {
            return Err(format!(
                "the selected model is {current}, not the projector's base {expected_model_file}; nothing was set"
            ));
        }
        self.set_mmproj(Some(path));
        Ok(self.selection_gen.load(Ordering::SeqCst))
    }

    /// L5-WP07: the projector the RUNNING server was started with; none while stopped, starting
    /// or backing off.
    pub fn served_mmproj(&self) -> Option<PathBuf> {
        if !self.is_running() {
            return None;
        }
        self.launched_mmproj
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// L5-WP07: restart a supervised server so it picks up a new `--mmproj`, only while the
    /// selection is still generation `gen` (nothing switched since the projector was set).
    /// Serialized with select and stop; `ready` is re-checked on the selected path under that
    /// lock. Returns whether it restarted (false: nothing supervised, or the selection moved on,
    /// and the server is left as it is).
    pub fn restart_if_selection(
        &self,
        gen: u64,
        ready: impl FnOnce(&std::path::Path) -> bool,
        plan: crate::serve_plan::ServePlan,
    ) -> Result<bool> {
        let _switch = self.switch.lock().unwrap_or_else(|e| e.into_inner());
        if self.selection_gen.load(Ordering::SeqCst) != gen {
            return Ok(false);
        }
        if self.sup.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
            return Ok(false);
        }
        if !ready(&self.current_model_path()) {
            return Err(ServeError::ModelNotReady);
        }
        self.stop_inner();
        self.start_inner(true, Some(plan)).map(|()| true)
    }

    /// L5-WP07: the vision projector the server is (or will be) started with.
    pub fn mmproj(&self) -> Option<PathBuf> {
        self.mmproj
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// HUP-S9.4: the LoRA adapter the server is (or will be) started with.
    pub fn lora(&self) -> Option<PathBuf> {
        self.lora.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// HUP-S1.6: the `--ctx-size` of the current plan: the real context window of the server.
    pub fn ctx_size(&self) -> u32 {
        self.plan.lock().unwrap_or_else(|e| e.into_inner()).ctx_size
    }

    /// The grounded `llama-server` argv: `-m <model> --host 127.0.0.1 --port <p>
    /// --ctx-size <n> [-ngl <layers>]`. Loopback-only bind.
    fn spawn_args(&self) -> Vec<String> {
        self.spawn_args_with(self.mmproj().as_deref())
    }

    /// The argv with `mmproj` as the projector (read once by the caller, so the one launched is
    /// the one recorded).
    fn spawn_args_with(&self, mmproj: Option<&std::path::Path>) -> Vec<String> {
        let plan = self.plan();
        let model_path = self.model_path.lock().unwrap_or_else(|e| e.into_inner());
        let mut args = vec![
            "-m".to_string(),
            model_path.to_string_lossy().to_string(),
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            self.port.to_string(),
            "--ctx-size".to_string(),
            plan.ctx_size.to_string(),
            // HUP-S0.5: use the model's native chat/tool-call template, and extract thinking into
            // `reasoning_content` so it never lands in the visible reply.
            "--jinja".to_string(),
            "--reasoning-format".to_string(),
            "deepseek".to_string(),
            // PBA-L7b-001: the app never uses the bundled web UI or the /slots monitor; turn
            // them off so a drive-by page has less surface even before the key check.
            "--no-webui".to_string(),
            "--no-slots".to_string(),
        ];
        // L5-WP07: the verified vision projector of the selected base, only when one is set.
        if let Some(mmproj) = mmproj {
            args.push("--mmproj".to_string());
            args.push(mmproj.to_string_lossy().to_string());
        }
        // HUP-S1.6: offload to the GPU only when the plan says so (Apple Silicon, or a probed GPU
        // the model fits in). Otherwise no flag: the existing CPU behaviour.
        if let Some(n) = plan.gpu_layers {
            args.push("-ngl".to_string());
            args.push(n.to_string());
        }
        // HUP-S9.4: an eval-gated LoRA adapter, when one is loaded.
        if let Some(lora) = self.lora() {
            args.push("--lora".to_string());
            args.push(lora.to_string_lossy().to_string());
        }
        args
    }

    /// The argv actually handed to the supervisor. Production is always the
    /// grounded llama-server argv; a test may override it (long-lived stub).
    fn effective_spawn_args(&self, mmproj: Option<&std::path::Path>) -> Vec<String> {
        #[cfg(test)]
        if let Some(args) = &self.spawn_args_override {
            return args.clone();
        }
        self.spawn_args_with(mmproj)
    }

    /// Test hook: expose the argv for the structural CLI proof.
    #[cfg(test)]
    pub fn spawn_args_for_test(&self) -> Vec<String> {
        self.spawn_args()
    }

    /// Build the [`SidecarSpec`] + a `/health` liveness probe. A failing probe is
    /// treated as a crash by the supervisor (restart under the bounded backoff),
    /// so a wedged server recovers. No env / no secret (the local model needs no
    /// key).
    fn build_spec(&self, mmproj: Option<&std::path::Path>) -> SidecarSpec {
        let mut spec = SidecarSpec::new(
            "llama-server",
            self.bin.clone(),
            self.effective_spawn_args(mmproj),
        );
        // PBA-L7b-001: the per-session API key goes to the child through its ENV (llama.cpp's
        // `LLAMA_API_KEY` == `--api-key`), never argv. `/health` stays public in llama.cpp, so
        // the liveness probe needs no key.
        spec.env
            .push((LLAMA_API_KEY_ENV.to_string(), self.api_key.to_string()));
        let health_url = format!("http://127.0.0.1:{}/health", self.port);
        spec.health_check = Some(HealthCheck {
            interval: self.health_interval,
            grace: LLAMA_START_GRACE,
            probe: std::sync::Arc::new(move || http_health_ok(&health_url)),
        });
        spec
    }

    /// Start the sidecar IFF the model is `Ready` (BC-3.1) AND the binary exists.
    /// `model_ready` is the caller-supplied gate (from `ModelManager::is_ready`),
    /// injected so this stays a pure spawn primitive testable without BC-3.1's
    /// filesystem. Fails CLOSED on either gate; idempotent (`AlreadyRunning`).
    pub fn start_if_ready(&self, model_ready: bool) -> Result<()> {
        self.start_inner(model_ready, None)
    }

    /// HUP-S1.6: [`Self::start_if_ready`] with a fresh serve plan. The plan is applied only once
    /// every gate has passed, so a refused start leaves the previous plan in place.
    pub fn start_with_plan(
        &self,
        model_ready: bool,
        plan: crate::serve_plan::ServePlan,
    ) -> Result<()> {
        self.start_inner(model_ready, Some(plan))
    }

    fn start_inner(
        &self,
        model_ready: bool,
        plan: Option<crate::serve_plan::ServePlan>,
    ) -> Result<()> {
        let mut guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return Err(ServeError::AlreadyRunning);
        }
        if !model_ready {
            return Err(ServeError::ModelNotReady);
        }
        if !self.bin.exists() {
            return Err(ServeError::BinaryNotFound(self.bin.display().to_string()));
        }
        // PBA-L7b-009: fail closed if another process already holds the port — the app would
        // otherwise send the member's chat context (and the session key) to it.
        if !loopback_port_is_free(self.port) {
            return Err(ServeError::PortInUse(self.port));
        }
        if let Some(plan) = plan {
            self.set_plan(plan);
        }
        // L5-WP07: the projector is read once; the one in the argv is the one recorded as launched
        // (the supervisor's own restarts reuse this spec).
        let mmproj = self.mmproj();
        let spec = self.build_spec(mmproj.as_deref());
        *self
            .launched_mmproj
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = mmproj;
        let mut config = SupervisorConfig::new(spec, self.crash_record_path.clone());
        // Keep CORE-D3 recovery for transient failures, but not a repeated
        // startup crash on the same model. Selecting it again starts a fresh run.
        config.slow_retry = crate::services::slow_retry_every();
        config.hold_repeated_startup_failure = true;
        // CORE-D5: keep its output on disk too (rotating files under the app log dir).
        crate::sidecar_logs::attach(&mut config, crate::sidecar_logs::LogPolicy::LifecycleOnly);
        config.backoff = BackoffPolicy::new();
        config.healthy_after = LLAMA_HEALTHY_AFTER;
        let sup = Supervisor::start(config).map_err(|e| ServeError::Spawn(e.to_string()))?;
        *guard = Some(sup);
        Ok(())
    }

    /// Stop the sidecar: graceful supervisor release (SIGTERM → grace → SIGKILL,
    /// no orphan). Idempotent.
    pub fn stop(&self) {
        let _switch = self.switch.lock().unwrap_or_else(|e| e.into_inner());
        self.stop_inner();
    }

    fn stop_inner(&self) {
        *self
            .launched_mmproj
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        let sup = {
            let mut guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
            guard.take()
        };
        if let Some(sup) = sup {
            sup.stop();
            drop(sup);
        }
    }

    /// Switch the active model at runtime: repoint `-m` at `new_path` and (re)spawn the sidecar
    /// on it. `model_ready` is the caller-supplied gate for the TARGET model (from
    /// [`crate::model::is_file_ready`]) — the same injected-readiness pattern as
    /// [`Self::start_if_ready`], so this stays a pure lifecycle primitive.
    ///
    /// Fails CLOSED: the readiness gate is checked BEFORE anything is stopped or swapped, so a
    /// not-ready target leaves the currently-serving model untouched (no half-applied switch).
    /// Once gated, it stops the old server, swaps the path, and starts on the new model.
    pub fn select_model(&self, new_path: PathBuf, model_ready: bool) -> Result<()> {
        self.select_inner(new_path, model_ready, None, None)
    }

    /// HUP-S1.6: [`Self::select_model`] with the new model's serve plan (its context depends on
    /// the model's size and header). A not-ready target leaves both the model and the plan as
    /// they were.
    pub fn select_model_planned(
        &self,
        new_path: PathBuf,
        model_ready: bool,
        plan: crate::serve_plan::ServePlan,
    ) -> Result<()> {
        self.select_inner(new_path, model_ready, Some(plan), None)
    }

    /// L5-WP07: [`Self::select_model_planned`] that also sets `mmproj`, the new base's verified
    /// projector (the caller checked it against its pin), after the switch dropped the old one,
    /// so the first start of the new base has it. `None` behaves exactly as a planned select.
    pub fn select_model_with_projector(
        &self,
        new_path: PathBuf,
        model_ready: bool,
        plan: crate::serve_plan::ServePlan,
        mmproj: Option<PathBuf>,
    ) -> Result<()> {
        self.select_inner(new_path, model_ready, Some(plan), mmproj)
    }

    fn select_inner(
        &self,
        new_path: PathBuf,
        model_ready: bool,
        plan: Option<crate::serve_plan::ServePlan>,
        mmproj: Option<PathBuf>,
    ) -> Result<()> {
        if !model_ready {
            return Err(ServeError::ModelNotReady);
        }
        let _switch = self.switch.lock().unwrap_or_else(|e| e.into_inner());
        self.stop_inner();
        {
            let mut guard = self.model_path.lock().unwrap_or_else(|e| e.into_inner());
            // HUP-S9.4: an adapter belongs to the base model it was trained on.
            if *guard != new_path {
                self.selection_gen.fetch_add(1, Ordering::SeqCst);
                self.set_lora(None);
                // L5-WP07: a projector belongs to its base model too.
                self.set_mmproj(None);
            }
            *guard = new_path;
            if mmproj.is_some() {
                self.set_mmproj(mmproj);
            }
        }
        // Already gated on readiness above; start re-checks the binary + idempotency.
        self.start_inner(true, plan)
    }

    /// The onboarding model choice moved from `from` to `to`: when `from` is the selected model,
    /// select `to` instead, without starting anything (the next start serves it once verified).
    /// A model picked in the Models screen is left alone. Returns whether the path moved.
    pub fn retarget_default(&self, from: &std::path::Path, to: PathBuf) -> bool {
        self.forget_model_if(from, to)
    }

    /// The model at `deleted` was removed from disk: when it is the selected model, select
    /// `fallback` instead (without starting anything) and drop any adapter, so nothing points at
    /// the missing file. Returns whether `deleted` was the selected model. When `deleted` is the
    /// fallback itself the path stays (it then reads as not downloaded).
    pub fn forget_model_if(&self, deleted: &std::path::Path, fallback: PathBuf) -> bool {
        let mut guard = self.model_path.lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_path() != deleted {
            return false;
        }
        if *guard != fallback {
            self.selection_gen.fetch_add(1, Ordering::SeqCst);
            self.set_lora(None);
            self.set_mmproj(None);
            *guard = fallback;
        }
        true
    }

    /// The active model GGUF path (the current `-m` target).
    pub fn current_model_path(&self) -> PathBuf {
        self.model_path
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The active model's filename — the label `ai_chat_local` sends to the OpenAI-compatible
    /// endpoint so chat follows the selected model, never a hardcoded default.
    pub fn current_model_file(&self) -> String {
        self.current_model_path()
            .file_name()
            .map(|f| f.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    /// A live process can still be loading the model or have a stale probe.
    pub fn status(&self) -> ServeStatus {
        use crate::supervisor::{Phase, Readiness};
        let (state, healthy) = {
            let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                None => ("stopped", false),
                Some(sup) => match sup.lifecycle() {
                    Some(s) => match s.phase {
                        Phase::Alive => ("running", s.readiness == Readiness::Ready),
                        Phase::Starting => ("starting", false),
                        Phase::Backoff => ("restarting", false),
                        Phase::Failed | Phase::Quarantined => ("failed", false),
                        Phase::Stopping | Phase::Stopped => ("stopped", false),
                    },
                    None => ("starting", false),
                },
            }
        };
        let plan = self.plan();
        ServeStatus {
            state: state.to_string(),
            base_url: self.base_url(),
            healthy,
            ctx_tokens: plan.ctx_size,
            gpu_layers: plan.gpu_layers,
            plan_notes: plan.notes,
        }
    }

    /// Inference and local agent sessions need an attested, fresh model.
    pub fn is_ready(&self) -> bool {
        self.sup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(Supervisor::is_ready)
    }

    /// Process liveness for lifecycle operations, not inference readiness.
    pub fn is_running(&self) -> bool {
        let guard = self.sup.lock().unwrap_or_else(|e| e.into_inner());
        matches!(
            guard.as_ref().map(|s| s.status().state),
            Some(SupervisorState::Running)
        )
    }
}

/// PBA-L7b-001: mint a fresh 256-bit API key (hex) for one llama-server session.
pub(crate) fn mint_api_key() -> Zeroizing<String> {
    use rand::RngCore;
    let mut b = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng.fill_bytes(&mut b[..]);
    Zeroizing::new(hex::encode(&b[..]))
}

/// PBA-L7b-009: whether `127.0.0.1:<port>` is currently free (nobody is listening). Used as a
/// pre-spawn guard for the fixed-port loopback sidecars: if something else already holds the
/// port, the app refuses to start rather than talk to (and send secrets to) that process. The
/// probe listener is dropped immediately, releasing the port for the real child.
pub(crate) fn loopback_port_is_free(port: u16) -> bool {
    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// A best-effort HTTP GET liveness probe: `true` iff the URL answers 2xx quickly.
/// Bounded so a wedged server does not stall the probe (the supervisor's off-
/// thread probe runner also bounds it). Uses the existing `ureq` client.
pub(crate) fn http_health_ok(url: &str) -> bool {
    ureq::get(url)
        .config()
        .timeout_global(Some(Duration::from_secs(3)))
        .build()
        .call()
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

/// Managed Tauri state: the process-wide llama-server manager.
pub struct ServeState(pub LlamaServerManager);

/// Resolve the bundled `llama-server` sidecar binary path (same overlay approach
/// as node.rs/memory.rs): `CITRATE_LLAMA_SERVER_BIN` override first (dev/tests),
/// else the Tauri resource dir (`externalBin` strips the target-triple suffix to
/// `llama-server`). Honest error if neither is present (the WO-2 packaging gap).
pub(crate) fn resolve_llama_bin<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> std::result::Result<PathBuf, String> {
    if let Ok(p) = std::env::var("CITRATE_LLAMA_SERVER_BIN") {
        let path = PathBuf::from(p);
        if path.exists() {
            return Ok(path);
        }
        return Err(format!(
            "CITRATE_LLAMA_SERVER_BIN set but not found: {}",
            path.display()
        ));
    }
    bundled_llama_bin(app)
}

/// The bundled `llama-server` inside this installation's resources, ignoring any developer
/// override. The startup orphan sweep (CORE-D1) matches only this path, so a member's own
/// llama-server (Homebrew, a source build) is never swept.
pub(crate) fn bundled_llama_bin<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> std::result::Result<PathBuf, String> {
    use tauri::Manager;
    // Bundled as a `resources` DIRECTORY (`llama/`) — the binary sits alongside its
    // llama.cpp/ggml dylibs so its `@loader_path` rpath resolves them (a bare
    // `externalBin` can't carry the dylib tree). See tauri.conf.json `resources`.
    let resources = app.path().resource_dir().map_err(|e| e.to_string())?;
    Ok(bundled_llama_path(&resources))
}

/// Where the bundled `llama-server` sits under a resource dir: `llama/llama-server[.exe]`, or on a
/// CPU with the Haswell feature set, `llama/llama-server-haswell[.exe]` when that tier is bundled.
pub(crate) fn bundled_llama_path(resources: &std::path::Path) -> PathBuf {
    select_llama_server(
        &resources.join("llama"),
        std::env::consts::EXE_SUFFIX,
        cpu_runs_haswell_tier(),
    )
}

/// Core #1764 (AR-L0-WP31): the Windows runtime is one static `llama-server` per CPU tier, because
/// run-time CPU-variant loading (GGML_BACKEND_DL) needs shared libraries, and the shared build's
/// per-DLL C runtimes crashed every GGUF load. `llama-server[.exe]` is the portable x86-64 build
/// and runs everywhere; `llama-server-haswell[.exe]` needs SSE4.2, AVX, AVX2, BMI2, FMA and F16C.
/// The tier is used only when the CPU (and the OS, for the AVX state) reports every feature AND
/// the file is bundled; anything else falls back to the portable build. macOS and Linux bundle no
/// tier file, so their path is unchanged.
fn select_llama_server(dir: &std::path::Path, exe_suffix: &str, haswell: bool) -> PathBuf {
    let tier = dir.join(format!("llama-server-haswell{exe_suffix}"));
    if haswell && tier.is_file() {
        return tier;
    }
    dir.join(llama_server_file_name(exe_suffix))
}

/// Every feature the `haswell` llama-server tier is compiled for (scripts/ci/build-llama-windows.ps1).
/// `is_x86_feature_detected!` also checks that the OS saves the AVX register state.
fn cpu_runs_haswell_tier() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("sse4.2")
            && std::arch::is_x86_feature_detected!("avx")
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("f16c")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// The bundled llama-server's file name inside `llama/` for a platform `exe_suffix`
/// (`std::env::consts::EXE_SUFFIX`). On Windows the binary is `llama-server.exe`; on
/// macOS/Linux the suffix is "" and the existing `llama/llama-server` path is unchanged.
/// Without the suffix the packaged Windows app reports "llama-server binary not bundled"
/// even though it ships in `llama/` (main #178).
fn llama_server_file_name(exe_suffix: &str) -> String {
    format!("llama-server{exe_suffix}")
}

/// Build the managed serve state from a live app handle: the bundled
/// `llama-server` binary, the BC-3.1 verified model path, a crash-record path,
/// and the default loopback port.
pub fn build_serve_state<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> std::result::Result<ServeState, String> {
    use tauri::Manager;
    let data_root = app.path().app_data_dir().map_err(|e| e.to_string())?;
    // The onboarding model the member chose (the default Gemma unless they picked the smaller one).
    let models = data_root.join("models");
    let model_path = models.join(crate::model::read_local_choice(&models).pin().file);
    let crash_record_path = data_root.join("models").join("llama-crash-records.jsonl");
    let bin = resolve_llama_bin(app)?;
    Ok(ServeState(LlamaServerManager::new(
        bin,
        model_path,
        crash_record_path,
        DEFAULT_LLAMA_PORT,
    )))
}

// ---------------------------------------------------------------------------
// Tauri commands — the model-serve bridge surface. Return status / () only. The
// `Ready` gate reads the BC-3.1 ModelManager (fail closed when the model is not
// verified-Ready).
// ---------------------------------------------------------------------------

use tauri::State;

/// **Command — model_serve_start.** Spawn `llama-server` on the local model IFF
/// it is verified-`Ready` (BC-3.1) and the binary is bundled. Fails closed +
/// honest error otherwise (never a silent no-op).
#[tauri::command]
pub async fn model_serve_start(app_h: tauri::AppHandle) -> std::result::Result<(), String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st0 = tauri::Manager::try_state::<ServeState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st1 = tauri::Manager::try_state::<crate::model::ModelState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        // L5-WP08m: the selected model outlives a restart, so the start checks it too: an adapter,
        // projector, image or video model is refused here instead of crash-looping llama-server.
        let current = st0.0.current_model_path();
        crate::model_catalog::refuse_non_base(&current)?;
        crate::model_catalog::refuse_non_chat(&current)?;
        // HUP-S9.4: put back the LoRA adapter the member loaded before a restart, if the eval
        // gate still allows it on this base (never fails the start).
        crate::fl_rounds::reapply_before_start(&app_h);
        // L5-WP07: and the verified projector of the selected base, before the plan counts it.
        crate::lanes::l5::model_companion::reapply_before_start(&app_h);
        // HUP-S1.6: size the context + GPU offload for the effective tier and the active model.
        let plan = crate::serve_plan::plan_or_unsized(crate::serve_plan::plan_for_model(
            &app_h,
            &st0.0.current_model_path(),
        ));
        model_serve_start_sync(st0, st1, plan)
    })
    .await
}

/// Blocking body of [`model_serve_start`]; reached only through [`crate::blocking::off_main`].
pub fn model_serve_start_sync(
    serve: State<'_, ServeState>,
    model: State<'_, crate::model::ModelState>,
    plan: crate::serve_plan::ServePlan,
) -> std::result::Result<(), String> {
    let ready = model.is_ready();
    serve
        .0
        .start_with_plan(ready, plan)
        .map_err(|e| e.to_string())
}

/// **Command — model_serve_stop.** Release the supervisor (SIGTERM→grace→SIGKILL,
/// no orphan). Idempotent.
#[tauri::command]
pub async fn model_serve_stop(app_h: tauri::AppHandle) -> std::result::Result<(), String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st0 = tauri::Manager::try_state::<ServeState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        model_serve_stop_sync(st0)
    })
    .await
}

/// Blocking body of [`model_serve_stop`]; reached only through [`crate::blocking::off_main`].
pub fn model_serve_stop_sync(serve: State<'_, ServeState>) -> std::result::Result<(), String> {
    serve.0.stop();
    Ok(())
}

/// **Command — model_inference_state.** The HONEST inference-routing state the
/// frontend renders: LOCAL (`ready`) → ask first (`local-stopped`, SCL-S7.5a) → gateway
/// (`gateway-only`, no local model) →
/// downloading → demo. Computed from the real model status + serve health + the
/// gateway-key presence. `gateway_configured` is passed from the frontend's
/// providerStatus read (the gateway provider is configured iff a cgk_ key is
/// sealed); the model + serve facts are read here from the real managers.
#[tauri::command]
pub async fn model_inference_state(
    app_h: tauri::AppHandle,
    gateway_configured: bool,
) -> std::result::Result<String, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st0 = tauri::Manager::try_state::<ServeState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        let st1 = tauri::Manager::try_state::<crate::model::ModelState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        // K2: the member's chat route (an unreadable setting counts as local only).
        let route = crate::chat_route::effective(&crate::chat_route::route_dir(&app_h)?);
        model_inference_state_sync(st0, st1, gateway_configured, route)
    })
    .await
}

/// Blocking body of [`model_inference_state`]; reached only through [`crate::blocking::off_main`].
pub fn model_inference_state_sync(
    serve: State<'_, ServeState>,
    model: State<'_, crate::model::ModelState>,
    gateway_configured: bool,
    route: crate::chat_route::ChatRoute,
) -> std::result::Result<String, String> {
    use crate::model::ModelStatus;
    let model_status = model.status();
    let downloading = matches!(model_status, ModelStatus::Downloading { .. });
    let inputs = crate::ai::ProviderInputs {
        model_ready: matches!(model_status, ModelStatus::Ready),
        server_healthy: serve.0.is_ready(),
        downloading,
        gateway_key_configured: gateway_configured,
    };
    Ok(crate::chat_route::select_route(inputs, route)
        .as_str()
        .to_string())
}

#[cfg(test)]
mod tests {
    include!("serve_tests.rs");
}
