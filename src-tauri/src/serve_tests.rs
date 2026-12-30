// BC-3.2 — llama-server sidecar + provider routing tests. RED-FIRST.
//
// CI-safe: NO real llama-server. The supervisor stub pattern (a long-lived shell
// binary resolved shell-free at spawn time, as in supervisor_tests.rs /
// node_tests.rs) proves the spawn/health/stop wiring WITHOUT the heavy binary.
// The provider-selection logic is a PURE fn over honest inputs, unit-tested for
// each state. A real llama-server inference is a documented manual proof.

use super::*;
use std::path::PathBuf;

/// A long-lived stub child binary that exists on the host (issue #47). Unix:
/// `/bin/sleep` (a coreutil on macOS + Linux). Windows: `ping.exe` (always present
/// in System32; kept alive by [`long_lived_args`]). The Windows path is verified by
/// the team; only the Unix path is built/run here.
fn sleep_bin() -> PathBuf {
    #[cfg(unix)]
    {
        for c in ["/bin/sleep", "/usr/bin/sleep"] {
            let p = PathBuf::from(c);
            if p.exists() {
                return p;
            }
        }
        panic!("no sleep binary");
    }
    #[cfg(windows)]
    {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        PathBuf::from(root).join("System32").join("ping.exe")
    }
}

/// The argv that keeps [`sleep_bin`] alive for a lifecycle test. Unix: `sleep 3600`.
/// Windows: `ping 127.0.0.1 -n 999` (~999s of pings). Paired with [`sleep_bin`] so
/// the binary and its keep-alive args always match on each platform.
fn long_lived_args() -> Vec<String> {
    #[cfg(unix)]
    {
        vec!["3600".to_string()]
    }
    #[cfg(windows)]
    {
        vec!["127.0.0.1".to_string(), "-n".to_string(), "999".to_string()]
    }
}

/// A fresh unique temp dir.
fn tmp_dir(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    p.push(format!(
        "citrate-core-serve-{tag}-{nanos}-{:?}",
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&p).expect("mk tmpdir");
    p
}

/// Build a manager over a stub (sleep) binary + a temp model path that EXISTS
/// (so the "model ready" gate passes) + a crash-record path.
fn stub_manager(tag: &str) -> (LlamaServerManager, PathBuf) {
    let dir = tmp_dir(tag);
    let model_path = dir.join("model.gguf");
    std::fs::write(&model_path, b"GGUF-fake").unwrap();
    let crash = dir.join("crash.jsonl");
    let mgr = LlamaServerManager::new(sleep_bin(), model_path, crash, 18081);
    (mgr, dir)
}

// ---------------------------------------------------------------------------
// (1) fail closed: start refuses when the model is NOT ready (no Ready model).
// ---------------------------------------------------------------------------

#[test]
fn start_refuses_when_model_not_ready() {
    let dir = tmp_dir("nomodel");
    // A model path that does NOT exist → not ready.
    let model_path = dir.join("absent.gguf");
    let crash = dir.join("crash.jsonl");
    let mgr = LlamaServerManager::new(sleep_bin(), model_path, crash, 18082);
    let r = mgr.start_if_ready(false);
    assert!(matches!(r, Err(ServeError::ModelNotReady)), "got {r:?}");
    assert_eq!(mgr.status().state, "stopped");
}

/// Manual Windows proof with the installed runtime and a separately verified
/// model. Run alone: the log directory is process-global. No app profile,
/// credentials, model writes, or fixed ports are needed.
#[cfg(windows)]
#[test]
#[ignore = "requires local Core resources and a verified Gemma model"]
fn windows_model_load_failure_then_live_recovery() {
    use crate::services::{health_entry, ServiceId, SlotRead, REGISTRY};
    use std::time::Instant;

    let resources = PathBuf::from(std::env::var_os("CORE_QA_RESOURCES").expect("resources"));
    let model = PathBuf::from(std::env::var_os("CORE_QA_VERIFIED_MODEL").expect("model"));
    assert!(model.is_file());
    let dir = tmp_dir("live-recovery");
    crate::sidecar_logs::init(&dir);
    let bad = dir.join("invalid.gguf");
    std::fs::write(&bad, b"not a real model").unwrap();
    let journal = dir.join("crash.jsonl");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mgr = LlamaServerManager::new(bundled_llama_path(&resources), bad, journal.clone(), port);
    let desc = REGISTRY.iter().find(|s| s.id == ServiceId::LlamaChat).unwrap();
    let sample = || health_entry(desc, SlotRead::Slot(mgr.supervisor_slot()), 0, "");
    let wait = |target: &str| {
        let deadline = Instant::now() + Duration::from_secs(240);
        let mut last = String::new();
        loop {
            let status = mgr.status();
            if status.state != last || status.healthy {
                eprintln!("state={} healthy={}", status.state, status.healthy);
                last = status.state.clone();
            }
            if target == "ready" && status.healthy {
                assert!(mgr.is_ready());
                break;
            }
            assert!(!status.healthy);
            if status.state == "failed" {
                assert_eq!(target, "failed");
                break;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {target}");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    assert!(!mgr.is_ready());
    mgr.start_if_ready(true).unwrap();
    wait("failed");
    let row = sample();
    assert!(row.slow_retry.is_none());
    let crash = row.service.last_crash.unwrap();
    assert_eq!(crash.model_load_failed, Some(true));
    assert!(crash.exit.starts_with("exit code:"));
    assert!(row.log_file.is_some());
    let attempts = std::fs::read_to_string(&journal).unwrap().lines().count();
    assert_eq!(attempts, BackoffPolicy::new().max_retries as usize + 1);
    eprintln!("failed: {attempts} attempts, {}, no slow retry", crash.exit);
    mgr.select_model(model, true).unwrap();
    wait("ready");
    assert!(http_health_ok(&format!("http://127.0.0.1:{port}/health")));
    mgr.stop();
    assert!(!mgr.is_ready());
    assert!(loopback_port_is_free(port));
    std::fs::remove_dir_all(dir).unwrap();
}

// ---------------------------------------------------------------------------
// (2) fail closed: start refuses when the llama-server binary isn't bundled.
// ---------------------------------------------------------------------------

#[test]
fn start_refuses_when_binary_missing() {
    let dir = tmp_dir("nobin");
    let model_path = dir.join("model.gguf");
    std::fs::write(&model_path, b"GGUF").unwrap();
    let crash = dir.join("crash.jsonl");
    let mgr = LlamaServerManager::new(
        PathBuf::from("/nonexistent/llama-server-xyz"),
        model_path,
        crash,
        18083,
    );
    // The model IS ready, but the binary is not bundled → honest BinaryNotFound.
    let r = mgr.start_if_ready(true);
    assert!(matches!(r, Err(ServeError::BinaryNotFound(_))), "got {r:?}");
}

// ---------------------------------------------------------------------------
// (3) spawn wiring: start (model ready + binary present) reaches Running under
// the supervisor; stop releases cleanly (no orphan). Uses the sleep stub.
// ---------------------------------------------------------------------------

#[test]
fn start_reaches_running_then_stop_is_clean() {
    // F-2 (deterministic): two overrides make this test race-free.
    //  1. A long-lived stub argv (`sleep 3600`): the production llama-server argv
    //     (`-m ... --host ...`) fed to `/bin/sleep` is REJECTED as bad usage and
    //     the child exits instantly → crash-loop, so "Running" was only ever a
    //     transient window the poll caught by luck. A valid duration arg makes the
    //     child genuinely SIT in Running.
    //  2. A long /health interval: with a real long-lived child, the default 5s
    //     probe would fire against the never-answering stub port and flip
    //     Running→Unhealthy→Backoff mid-poll. A long interval removes that race.
    // The health-driven restart itself keeps its own dedicated coverage elsewhere.
    let (mgr, _dir) = stub_manager("wiring");
    let mgr = mgr
        .with_spawn_args(long_lived_args())
        .with_health_interval(std::time::Duration::from_secs(3600));
    mgr.start_if_ready(true).expect("stub llama-server starts");
    // Poll status until Running.
    let mut running = false;
    for _ in 0..100 {
        if mgr.status().state == "running" {
            running = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(running, "llama-server stub must reach Running under the supervisor");
    assert!(!mgr.is_ready(), "a live child has not answered /health yet");
    assert!(!mgr.status().healthy);
    mgr.stop();
    assert_eq!(mgr.status().state, "stopped");
}

// ---------------------------------------------------------------------------
// (4) double start is rejected (idempotent guard), not a second spawn.
// ---------------------------------------------------------------------------

#[test]
fn double_start_is_rejected() {
    let (mgr, _dir) = stub_manager("double");
    mgr.start_if_ready(true).expect("first start");
    std::thread::sleep(std::time::Duration::from_millis(150));
    let r = mgr.start_if_ready(true);
    assert!(matches!(r, Err(ServeError::AlreadyRunning)), "got {r:?}");
    mgr.stop();
}

// ---------------------------------------------------------------------------
// (5) the local baseURL is built from the configured port (no key). The ai.rs
// harness routes to THIS when the model is Ready + the server is healthy.
// ---------------------------------------------------------------------------

#[test]
fn local_base_url_is_loopback_v1_on_the_port() {
    let (mgr, _dir) = stub_manager("baseurl");
    assert_eq!(mgr.base_url(), "http://127.0.0.1:18081/v1");
    // A loopback-only bind (never 0.0.0.0) — the sidecar is local, no remote.
    assert!(mgr.base_url().starts_with("http://127.0.0.1:"));
    assert!(mgr.base_url().ends_with("/v1"));
}

// ---------------------------------------------------------------------------
// (6) the spawn spec is the grounded llama-server CLI: `-m <model> --host
// 127.0.0.1 --port <p> --ctx-size <n>` — a structural proof the args are right.
// ---------------------------------------------------------------------------

#[test]
fn spawn_args_are_the_grounded_llama_server_cli() {
    let (mgr, _dir) = stub_manager("args");
    let args = mgr.spawn_args_for_test();
    // -m <model path>
    let m = args.iter().position(|a| a == "-m").expect("-m flag");
    assert!(args[m + 1].ends_with("model.gguf"));
    // --host 127.0.0.1 (loopback only)
    let h = args.iter().position(|a| a == "--host").expect("--host flag");
    assert_eq!(args[h + 1], "127.0.0.1");
    // --port <the configured port>
    let p = args.iter().position(|a| a == "--port").expect("--port flag");
    assert_eq!(args[p + 1], "18081");
    // --ctx-size <n>
    assert!(args.iter().any(|a| a == "--ctx-size"));
}

// ---------------------------------------------------------------------------
// (7) the health check carries a NON-ZERO startup grace (LLAMA_START_GRACE) so a
// cold llama.cpp load (mmap a multi-GB GGUF + build the Metal graph, longer than
// one 5s probe interval) is not killed mid-load and crash-looped to Failed — the
// bug seen in the wild (9 consecutive "health check failed" records). Pins the
// wiring so a regression to grace: ZERO is caught.
// ---------------------------------------------------------------------------

#[test]
fn health_check_carries_the_cold_start_grace() {
    let (mgr, _dir) = stub_manager("grace");
    let spec = mgr.build_spec(None);
    let hc = spec
        .health_check
        .expect("the llama-server sidecar must have a health check");
    assert_eq!(hc.grace, LLAMA_START_GRACE, "wired grace must be LLAMA_START_GRACE");
    assert!(
        hc.grace >= std::time::Duration::from_secs(60),
        "the cold-start grace ({:?}) must comfortably exceed a slow GGUF load",
        hc.grace
    );
}

// ---------------------------------------------------------------------------
// PROVIDER SELECTION — the honest inference-state harness (ai.rs). One pure fn
// over (local ready+healthy, gateway key configured) → the honest state the
// frontend renders. Every branch is unit-tested. LOCAL wins over gateway wins
// over demo; downloading + no-model are honest partial states.
// ---------------------------------------------------------------------------

use crate::ai::{select_inference_state, InferenceState, ProviderInputs};

#[test]
fn selection_prefers_local_when_ready_and_healthy() {
    let st = select_inference_state(ProviderInputs {
        model_ready: true,
        server_healthy: true,
        downloading: false,
        gateway_key_configured: true,
    });
    assert_eq!(st, InferenceState::Ready); // local
}

#[test]
fn selection_asks_first_when_local_unhealthy_but_key_present() {
    // SCL-S7.5a (D-16 extended): model ready but the server is NOT running, with a gateway key.
    // This used to be `LocalFallback` (a silent route to the gateway). It is now `LocalStopped`:
    // not a route at all; chat asks the member first.
    let st = select_inference_state(ProviderInputs {
        model_ready: true,
        server_healthy: false,
        downloading: false,
        gateway_key_configured: true,
    });
    assert_eq!(st, InferenceState::LocalStopped);
}

/// SCL-S7.5a (D-16 extended, US-6.2 AC5): over every input, a verified local model whose
/// server is not running never yields a state the frontend routes to the gateway by itself
/// (`gateway-only`, `downloading`, or the old `local-fallback`). With a gateway key it is
/// `LocalStopped` (ask first); without one the result is unchanged from before (no gateway).
#[test]
fn selection_never_routes_a_stopped_local_model_to_the_gateway() {
    for downloading in [false, true] {
        for gateway in [false, true] {
            let st = select_inference_state(ProviderInputs {
                model_ready: true,
                server_healthy: false,
                downloading,
                gateway_key_configured: gateway,
            });
            assert_ne!(st, InferenceState::GatewayOnly, "dl={downloading} gw={gateway}");
            assert_ne!(st.as_str(), "local-fallback", "dl={downloading} gw={gateway}");
            if gateway {
                assert_eq!(st, InferenceState::LocalStopped, "dl={downloading}");
            } else {
                assert_ne!(st, InferenceState::LocalStopped, "no key: unchanged, dl={downloading}");
            }
        }
    }
}

/// SCL-S7.5a: no gateway key means behaviour is unchanged for a stopped local model (the
/// selector never offers the gateway; the frontend never asks).
#[test]
fn selection_without_a_gateway_key_is_unchanged_for_a_stopped_local_model() {
    let st = select_inference_state(ProviderInputs {
        model_ready: true,
        server_healthy: false,
        downloading: false,
        gateway_key_configured: false,
    });
    assert_eq!(st, InferenceState::Demo);
}

/// SCL-S7.5a: a running server (including one still cold-loading: `is_running` counts it) stays
/// local whatever else is configured.
#[test]
fn selection_keeps_a_running_local_server_local() {
    for downloading in [false, true] {
        for gateway in [false, true] {
            let st = select_inference_state(ProviderInputs {
                model_ready: true,
                server_healthy: true,
                downloading,
                gateway_key_configured: gateway,
            });
            assert_eq!(st, InferenceState::Ready, "dl={downloading} gw={gateway}");
        }
    }
}

#[test]
fn selection_is_gateway_only_when_no_model_but_key_present() {
    let st = select_inference_state(ProviderInputs {
        model_ready: false,
        server_healthy: false,
        downloading: false,
        gateway_key_configured: true,
    });
    assert_eq!(st, InferenceState::GatewayOnly);
}

#[test]
fn selection_reports_downloading_over_gateway_when_in_flight() {
    // While downloading (and no ready local server), the honest state is
    // Downloading — the UI shows progress and routes to the gateway meanwhile.
    let st = select_inference_state(ProviderInputs {
        model_ready: false,
        server_healthy: false,
        downloading: true,
        gateway_key_configured: true,
    });
    assert_eq!(st, InferenceState::Downloading);
}

#[test]
fn selection_is_demo_when_nothing_configured() {
    // No local model, not downloading, no gateway key → the built-in demo.
    let st = select_inference_state(ProviderInputs {
        model_ready: false,
        server_healthy: false,
        downloading: false,
        gateway_key_configured: false,
    });
    assert_eq!(st, InferenceState::Demo);
}

#[test]
fn selection_no_model_when_no_key_and_not_downloading_but_model_absent() {
    // A distinct honest "no-model" is folded into Demo when no gateway either;
    // but when the model is absent AND not downloading AND no key, the state is
    // Demo (the only usable path). The NoModel state is reserved for "model
    // absent, no gateway, and the user hasn't started a download" surfaced to the
    // onboarding step — asserted here via the serialization contract.
    assert_eq!(InferenceState::NoModel.as_str(), "no-model");
    assert_eq!(InferenceState::Ready.as_str(), "ready");
    assert_eq!(InferenceState::LocalStopped.as_str(), "local-stopped");
    assert_eq!(InferenceState::Downloading.as_str(), "downloading");
    assert_eq!(InferenceState::GatewayOnly.as_str(), "gateway-only");
    assert_eq!(InferenceState::Demo.as_str(), "demo");
}

// ---------------------------------------------------------------------------
// (CX-S1.5) runtime model switch. select_model gates on the target's readiness,
// repoints `-m`, and respawns on the new model.
// ---------------------------------------------------------------------------

#[test]
fn select_model_rejects_a_not_ready_target_without_swapping() {
    let (mgr, dir) = stub_manager("select-gate");
    let before = mgr.current_model_path();
    let r = mgr.select_model(dir.join("other.gguf"), false);
    assert!(matches!(r, Err(ServeError::ModelNotReady)), "got {r:?}");
    // Fails closed: the active model is untouched (no half-applied switch).
    assert_eq!(mgr.current_model_path(), before);
    assert_eq!(mgr.status().state, "stopped");
}

#[test]
fn select_model_repoints_the_m_flag_and_respawns() {
    let (mgr, dir) = stub_manager("select-swap");
    let mgr = mgr
        .with_spawn_args(long_lived_args())
        .with_health_interval(std::time::Duration::from_secs(3600));
    // A second, present model to switch onto.
    let new_model = dir.join("model2.gguf");
    std::fs::write(&new_model, b"GGUF-2").unwrap();

    mgr.select_model(new_model.clone(), true)
        .expect("select starts the sidecar on the new model");

    // The active model + the grounded `-m` argv both reflect the switch.
    assert_eq!(mgr.current_model_file(), "model2.gguf");
    let args = mgr.spawn_args_for_test();
    let m = args.iter().position(|a| a == "-m").expect("-m present");
    assert_eq!(args[m + 1], new_model.to_string_lossy());

    // And the sidecar actually reaches Running on the new model.
    let mut running = false;
    for _ in 0..100 {
        if mgr.status().state == "running" {
            running = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(running, "sidecar must reach Running after select_model");
    mgr.stop();
    assert_eq!(mgr.status().state, "stopped");
}

// ---------------------------------------------------------------------------
// PBA-L7b-001 — the local llama-server is AUTHENTICATED. llama.cpp reflects any
// `Origin` with credentials, so an unauthenticated server on a fixed loopback port
// is drivable by any web page the member visits (free GPU, slot exhaustion, and
// `/props` leaking the model path / OS username). Every session mints a fresh
// random API key, hands it to the child via the `LLAMA_API_KEY` env var (NOT argv:
// argv is world-readable through `ps`), and disables the endpoints the app never
// uses (web UI, `/slots`).
// ---------------------------------------------------------------------------

#[test]
fn pba_l7b_001_spawn_spec_carries_a_per_session_api_key_in_env_not_argv() {
    let (mgr, _dir) = stub_manager("apikey");
    let spec = mgr.build_spec(None);
    let key = spec
        .env
        .iter()
        .find(|(k, _)| k == LLAMA_API_KEY_ENV)
        .map(|(_, v)| v.clone())
        .expect("llama-server must be spawned with LLAMA_API_KEY (PBA-L7b-001)");
    assert_eq!(key.len(), 64, "a 256-bit hex key");
    assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(key, mgr.api_key().as_str(), "the client sends exactly the key the server got");
    // Never on argv (world-readable via `ps`).
    assert!(
        !spec.args.iter().any(|a| a.contains(key.as_str())),
        "the API key must not appear on the argv"
    );
    // Per-session: two managers never share a key.
    let (other, _d2) = stub_manager("apikey2");
    assert_ne!(other.api_key().as_str(), key.as_str());
}

// ACP-LOCALFIX (0.6.2): the model proxy presents the server's key on an agent's local route, and
// only to a server this manager is running: a stopped server hands out no port and no key.
#[test]
fn the_key_for_the_local_route_exists_only_while_the_server_runs() {
    let (mgr, _dir) = stub_manager("livekey");
    let mgr = mgr
        .with_spawn_args(long_lived_args())
        .with_health_interval(std::time::Duration::from_secs(3600));
    assert!(mgr.live_key().is_none(), "never started");
    mgr.start_if_ready(true).expect("stub llama-server starts");
    let mut live = None;
    for _ in 0..100 {
        live = mgr.live_key();
        if live.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let (port, key) = live.expect("a running server has a port and a key");
    assert_eq!(port, mgr.port());
    assert_eq!(key.as_str(), mgr.api_key().as_str());
    mgr.stop();
    assert!(mgr.live_key().is_none(), "stopped");
}

#[test]
fn pba_l7b_001_spawn_args_disable_the_web_ui_and_slots_endpoint() {
    let (mgr, _dir) = stub_manager("nowebui");
    let args = mgr.spawn_args_for_test();
    assert!(args.iter().any(|a| a == "--no-webui"), "web UI must be off: {args:?}");
    assert!(args.iter().any(|a| a == "--no-slots"), "/slots must be off: {args:?}");
}

// PBA-L7b-009 — a squatter already holding the fixed loopback port would receive
// the member's full chat context (and now the session API key). Refuse to start
// rather than hand traffic to whoever holds the port.
#[test]
fn pba_l7b_009_start_refuses_when_the_port_is_already_held() {
    let squat = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind a squatter");
    let port = squat.local_addr().unwrap().port();
    let dir = tmp_dir("squat");
    let model_path = dir.join("model.gguf");
    std::fs::write(&model_path, b"GGUF").unwrap();
    let mgr = LlamaServerManager::new(sleep_bin(), model_path, dir.join("crash.jsonl"), port);
    let r = mgr.start_if_ready(true);
    assert!(matches!(r, Err(ServeError::PortInUse(p)) if p == port), "got {r:?}");
    assert_eq!(mgr.status().state, "stopped");
    drop(squat);
}

// HUP-S0.5 — the model's own chat/tool template is used (--jinja) and thinking is extracted out of
// the visible reply (--reasoning-format deepseek), so template/thought tokens never reach chat.
#[test]
fn spawn_args_use_the_native_template_and_extract_reasoning() {
    let (mgr, _dir) = stub_manager("jinja");
    let args = mgr.spawn_args_for_test();
    assert!(args.iter().any(|a| a == "--jinja"), "native chat/tool template: {args:?}");
    let r = args.iter().position(|a| a == "--reasoning-format").expect("--reasoning-format");
    assert_eq!(args[r + 1], "deepseek");
}

// ---------------------------------------------------------------------------
// HUP-S1.6 (rest) — the effective tier's serve plan drives `--ctx-size` and `-ngl`.
// ---------------------------------------------------------------------------

fn sized(ctx: u32, ngl: Option<u32>) -> crate::serve_plan::ServePlan {
    crate::serve_plan::ServePlan {
        ctx_size: ctx,
        gpu_layers: ngl,
        tier: Some(crate::tier::Tier::T1),
        fits: true,
        budget_bytes: Some(1),
        notes: vec!["test plan".into()],
    }
}

fn arg_after(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).map(|i| args[i + 1].clone())
}

#[test]
fn before_any_plan_the_server_keeps_the_8192_context_and_no_offload_flag() {
    let (mgr, _dir) = stub_manager("plan-default");
    let args = mgr.spawn_args_for_test();
    assert_eq!(arg_after(&args, "--ctx-size").as_deref(), Some("8192"));
    assert!(!args.iter().any(|a| a == "-ngl"), "{args:?}");
    assert_eq!(mgr.ctx_size(), DEFAULT_CTX_SIZE);
}

#[test]
fn the_plan_sets_ctx_size_and_gpu_layers_on_the_argv_and_status() {
    let (mgr, _dir) = stub_manager("plan-args");
    mgr.set_plan(sized(32_768, Some(99)));
    let args = mgr.spawn_args_for_test();
    assert_eq!(arg_after(&args, "--ctx-size").as_deref(), Some("32768"));
    assert_eq!(arg_after(&args, "-ngl").as_deref(), Some("99"));
    assert_eq!(mgr.ctx_size(), 32_768);
    let st = mgr.status();
    assert_eq!(st.ctx_tokens, 32_768);
    assert_eq!(st.gpu_layers, Some(99));
    assert_eq!(st.plan_notes, vec!["test plan".to_string()]);
    let json = serde_json::to_value(&st).unwrap();
    assert_eq!(json["ctxTokens"], 32_768);
    assert_eq!(json["gpuLayers"], 99);
    // A CPU plan carries no -ngl flag at all.
    mgr.set_plan(sized(16_384, None));
    assert!(!mgr.spawn_args_for_test().iter().any(|a| a == "-ngl"));
}

#[test]
fn a_refused_start_leaves_the_previous_plan_in_place() {
    let (mgr, dir) = stub_manager("plan-refused");
    mgr.set_plan(sized(16_384, Some(99)));
    let r = mgr.start_with_plan(false, sized(65_536, Some(99)));
    assert!(matches!(r, Err(ServeError::ModelNotReady)), "got {r:?}");
    assert_eq!(mgr.ctx_size(), 16_384, "a refused start must not change the plan");
    let r = mgr.select_model_planned(dir.join("other.gguf"), false, sized(65_536, None));
    assert!(matches!(r, Err(ServeError::ModelNotReady)), "got {r:?}");
    assert_eq!(mgr.ctx_size(), 16_384);
}

#[test]
fn select_model_planned_applies_the_new_models_plan() {
    let (mgr, dir) = stub_manager("plan-select");
    let mgr = mgr
        .with_spawn_args(long_lived_args())
        .with_health_interval(std::time::Duration::from_secs(3600));
    let new_model = dir.join("model3.gguf");
    std::fs::write(&new_model, b"GGUF-3").unwrap();
    mgr.select_model_planned(new_model, true, sized(32_768, Some(99)))
        .expect("select starts on the new model");
    assert_eq!(mgr.ctx_size(), 32_768);
    assert_eq!(arg_after(&mgr.spawn_args_for_test(), "--ctx-size").as_deref(), Some("32768"));
    mgr.stop();
}

/// HUP-S9.4 hardening: an adapter is set only for the base model it was authorized on, checked
/// atomically against the model in place (a model switch in between leaves no adapter set).
#[test]
fn an_adapter_is_set_only_while_its_base_model_is_selected() {
    let dir = std::env::temp_dir().join(format!("citrate-serve-lora-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mgr = LlamaServerManager::new(sleep_bin(), dir.join("base-a.gguf"), dir.join("crash.jsonl"), 18099);
    let adapter = dir.join("adapter.gguf");
    assert!(mgr.set_lora_for_model(adapter.clone(), "base-b.gguf").is_err());
    assert_eq!(mgr.lora(), None);
    mgr.set_lora_for_model(adapter.clone(), "base-a.gguf").expect("same base");
    assert_eq!(mgr.lora(), Some(adapter));
}

// main #178: the bundled llama-server is `llama-server.exe` on Windows and the bare
// `llama-server` on macOS/Linux, so resolution must carry the platform EXE_SUFFIX.
#[test]
fn llama_server_file_name_carries_the_platform_exe_suffix() {
    assert_eq!(llama_server_file_name(".exe"), "llama-server.exe");
    assert_eq!(llama_server_file_name(""), "llama-server");
    let here = llama_server_file_name(std::env::consts::EXE_SUFFIX);
    if cfg!(windows) {
        assert_eq!(here, "llama-server.exe");
    } else {
        assert_eq!(here, "llama-server");
    }
}

// L5-WP01 L5-ARGV characterization (registry ci/characterization.d/l5.json).
include!("lanes/l5/characterization/serve_argv_tests.rs");

// ---- L5-WP07: the vision projector (`--mmproj`) ------------------------------------------------

#[test]
fn mmproj_is_passed_only_when_verified_and_matching_base() {
    let dir = std::env::temp_dir().join(format!("citrate-serve-mmproj-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mgr = LlamaServerManager::new(sleep_bin(), dir.join("base-a.gguf"), dir.join("crash.jsonl"), 18097);
    // No projector: the argv is exactly today's (no --mmproj anywhere).
    assert!(!mgr.spawn_args_for_test().iter().any(|a| a == "--mmproj"));
    let proj = dir.join("mmproj-a.gguf");
    // A projector for another base is refused and nothing is set.
    assert!(mgr.set_mmproj_for_model(proj.clone(), "base-b.gguf").is_err());
    assert_eq!(mgr.mmproj(), None);
    mgr.set_mmproj_for_model(proj.clone(), "base-a.gguf").expect("same base");
    assert_eq!(mgr.mmproj(), Some(proj.clone()));
    let args = mgr.spawn_args_for_test();
    let i = args.iter().position(|a| a == "--mmproj").expect("--mmproj");
    assert_eq!(args[i + 1], proj.to_string_lossy());
    assert!(args.iter().position(|a| a == "--no-slots").expect("no-slots") < i, "after --no-slots");
    mgr.set_mmproj(None);
    assert!(!mgr.spawn_args_for_test().iter().any(|a| a == "--mmproj"));
}

#[test]
fn base_switch_drops_a_mismatched_mmproj() {
    let dir = std::env::temp_dir().join(format!("citrate-serve-mmproj-switch-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mgr = LlamaServerManager::new(sleep_bin(), dir.join("base-a.gguf"), dir.join("crash.jsonl"), 18098);
    mgr.set_mmproj_for_model(dir.join("mmproj-a.gguf"), "base-a.gguf").expect("set");
    // The selected model is deleted and the fallback selected: the projector goes with it.
    assert!(mgr.forget_model_if(&dir.join("base-a.gguf"), dir.join("base-b.gguf")));
    assert_eq!(mgr.mmproj(), None);
    // A switch through select drops it too (select fails here on readiness, before any switch,
    // so the drop is checked on the selection path that does switch).
    mgr.set_mmproj_for_model(dir.join("mmproj-b.gguf"), "base-b.gguf").expect("set");
    assert!(mgr.select_model(dir.join("base-c.gguf"), false).is_err(), "not ready: nothing switches");
    assert_eq!(mgr.mmproj(), Some(dir.join("mmproj-b.gguf")), "a refused select keeps it");
    let src = include_str!("serve.rs");
    let sel = &src[src.find("fn select_inner(").expect("fn")..];
    let sel = &sel[..sel.find("\n    }\n").expect("ends")];
    assert!(sel.contains("self.set_mmproj(None)"), "a base switch drops the projector");
}

fn wait_running(mgr: &LlamaServerManager) -> bool {
    for _ in 0..100 {
        if mgr.is_running() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// L5-WP07 review (#1151): "in use" is what the RUNNING server was started with, never only the
/// configured projector.
#[test]
fn served_mmproj_is_the_running_servers_projector_only() {
    let (mgr, dir) = stub_manager("mmproj-served");
    let mgr = mgr
        .with_spawn_args(long_lived_args())
        .with_health_interval(std::time::Duration::from_secs(3600));
    let proj = dir.join("projectors").join("mmproj-a.gguf");
    mgr.set_mmproj_for_model(proj.clone(), "model.gguf").expect("same base");
    // Configured but stopped: not served.
    assert_eq!(mgr.served_mmproj(), None);
    mgr.start_if_ready(true).expect("starts");
    assert!(wait_running(&mgr), "stub reaches Running");
    assert_eq!(mgr.served_mmproj(), Some(proj.clone()));
    // Configured after the start: the running process still has none of it until a restart.
    mgr.set_mmproj(None);
    assert_eq!(mgr.served_mmproj(), Some(proj), "the launched argv, not the setting");
    mgr.stop();
    assert_eq!(mgr.served_mmproj(), None, "stopped: nothing served");
}

/// L5-WP07 review (#1151): the projector restart never undoes a model switch made after the
/// projector was set, and does nothing when no server is supervised.
#[test]
fn projector_restart_leaves_a_newer_selection_alone() {
    let (mgr, dir) = stub_manager("mmproj-restart");
    let mgr = mgr
        .with_spawn_args(long_lived_args())
        .with_health_interval(std::time::Duration::from_secs(3600));
    let proj = dir.join("projectors").join("mmproj-a.gguf");
    // Nothing supervised: no restart, no readiness check, nothing started.
    let gen = mgr.set_mmproj_for_model(proj.clone(), "model.gguf").expect("set");
    let restarted = mgr
        .restart_if_selection(gen, |_| panic!("not asked"), sized(8_192, None))
        .expect("ok");
    assert!(!restarted && !mgr.is_running());
    // Supervised, same selection: restarts with the projector.
    mgr.start_if_ready(true).expect("starts");
    assert!(wait_running(&mgr));
    let restarted = mgr
        .restart_if_selection(gen, |p| p == dir.join("model.gguf"), sized(8_192, None))
        .expect("restart");
    assert!(restarted);
    assert!(wait_running(&mgr));
    assert_eq!(mgr.served_mmproj(), Some(proj.clone()));
    // A not-ready selected model is refused before anything stops.
    assert!(matches!(
        mgr.restart_if_selection(gen, |_| false, sized(8_192, None)),
        Err(ServeError::ModelNotReady)
    ));
    assert!(mgr.is_running(), "a refused restart leaves the server running");
    // The selection moves on (here: the model is deleted and the fallback selected): a restart
    // for the old generation is a no-op and the server is left as it is.
    let gen2 = mgr.set_mmproj_for_model(proj, "model.gguf").expect("set again");
    assert_eq!(gen2, gen, "no switch in between: same generation");
    assert!(mgr.forget_model_if(&dir.join("model.gguf"), dir.join("other.gguf")));
    let restarted = mgr
        .restart_if_selection(gen, |_| panic!("not asked"), sized(8_192, None))
        .expect("ok");
    assert!(!restarted);
    assert!(mgr.is_running(), "the server is not stopped by a stale restart");
    mgr.stop();
}

#[test]
fn select_stop_and_projector_restart_share_one_switch_lock() {
    let src = include_str!("serve.rs");
    let body = |name: &str| {
        let f = &src[src.find(name).expect("fn")..];
        f[..f.find("\n    }\n").expect("ends")].to_string()
    };
    for f in ["fn select_inner(", "pub fn stop(&self)", "pub fn restart_if_selection("] {
        assert!(body(f).contains("self.switch.lock()"), "{f} takes the switch lock");
    }
    assert!(body("fn select_inner(").contains("self.stop_inner()"), "no re-entrant lock");
}

/// L5-WP07 part b: a select may name the new base's projector; it is set after the switch drops
/// the old one, so the first start of the new base already has it. A refused select sets nothing.
#[test]
fn a_select_can_carry_the_new_bases_projector() {
    let (mgr, dir) = stub_manager("mmproj-select");
    let mgr = mgr
        .with_spawn_args(long_lived_args())
        .with_health_interval(std::time::Duration::from_secs(3600));
    mgr.set_mmproj_for_model(dir.join("projectors").join("mmproj-a.gguf"), "model.gguf").expect("set");
    let new_model = dir.join("model2.gguf");
    std::fs::write(&new_model, b"GGUF-2").unwrap();
    let proj_b = dir.join("projectors").join("mmproj-b.gguf");
    assert!(mgr
        .select_model_with_projector(new_model.clone(), false, sized(8_192, None), Some(proj_b.clone()))
        .is_err());
    assert_eq!(mgr.mmproj(), Some(dir.join("projectors").join("mmproj-a.gguf")), "refused: unchanged");
    mgr.select_model_with_projector(new_model.clone(), true, sized(8_192, None), Some(proj_b.clone()))
        .expect("select");
    assert!(wait_running(&mgr));
    assert_eq!(mgr.mmproj(), Some(proj_b.clone()));
    assert_eq!(mgr.served_mmproj(), Some(proj_b));
    // Without one, a switch to another base drops it (today's behaviour).
    let third = dir.join("model3.gguf");
    std::fs::write(&third, b"GGUF-3").unwrap();
    mgr.select_model_with_projector(third, true, sized(8_192, None), None).expect("select");
    assert_eq!(mgr.mmproj(), None);
    mgr.stop();
}

// core #1764 (AR-L0-WP31): the Windows bundle carries a portable llama-server and a Haswell tier;
// the tier is chosen only when the CPU supports it AND the file is bundled.
#[test]
fn select_llama_server_uses_the_haswell_tier_only_when_supported_and_bundled() {
    let dir = std::env::temp_dir().join(format!("citrate-llama-tier-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let portable = dir.join("llama-server.exe");
    let haswell = dir.join("llama-server-haswell.exe");
    std::fs::write(&portable, b"p").expect("portable");
    // No tier file (macOS, Linux, an older Windows bundle): always the portable build.
    assert_eq!(select_llama_server(&dir, ".exe", true), portable);
    assert_eq!(select_llama_server(&dir, ".exe", false), portable);
    std::fs::write(&haswell, b"h").expect("tier");
    assert_eq!(select_llama_server(&dir, ".exe", true), haswell);
    assert_eq!(select_llama_server(&dir, ".exe", false), portable, "unsupported CPU: portable");
    // Unix names carry no suffix, and a stray Windows tier file is never picked there.
    assert_eq!(select_llama_server(&dir, "", true), dir.join("llama-server"));
    let _ = std::fs::remove_dir_all(&dir);
}

