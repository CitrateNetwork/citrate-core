//! 0.6.4 (SEARCH-064): web search works for every member with no setup (owner decision
//! 2026-12-18). This drives `citrate_components::searxng_local`: when web search is on and the
//! member has not named a SearXNG of their own, Core installs SearXNG on this computer in the
//! background, from upstream parts pinned in this binary, and keeps retrying while offline.
//!
//! Data sources (Rule 7): the pins are `components/toolchain-bundle.json` and
//! `components/locks/searxng-*.json`, compiled in; the downloads come from github.com
//! (python-build-standalone releases), api.github.com (the SearXNG source tarball at the pinned
//! commit) and files.pythonhosted.org (the wheels). What setup is doing is
//! `<components>/searxng-local/status.json`, written only here and read by Hermes (the sidecar's
//! `CITRATE_HERMES_SEARXNG_SETUP`) and by `hermes_web_settings_get` for the Settings card.
//!
//! When it starts: at each Hermes start (the env source asks for SearXNG and this starts setup
//! if it is not installed yet), when the member turns web search on, and on Retry
//! (`components_update` with the name `searxng`). One worker at a time. A failed attempt is
//! retried after 1, 5 and 15 minutes, then hourly, while the app runs; verified downloads are kept
//! between attempts.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use citrate_components::fetch::HttpsFetcher;
use citrate_components::platform::Platform;
use citrate_components::searxng_local::{
    self as local, Plan, ProcessSteps, SetupStage, SetupState, SetupStatus, LOCAL_DIR, STATUS_FILE,
};

/// What Hermes says while setup runs (also the status file's `detail`).
pub const SETTING_UP: &str = "Setting up web search on this computer, about a minute.";

static WORKER: AtomicBool = AtomicBool::new(false);
static RETRY_NOW: AtomicBool = AtomicBool::new(false);

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `<components root>/searxng-local`.
pub(crate) fn local_dir(components_root: &Path) -> PathBuf {
    components_root.join(LOCAL_DIR)
}

/// Lead decision 3 (2026-12-19): what a Windows member reads while the on-device SearXNG has not
/// passed the `searxng-on-device` workflow on Windows (its first run failed in pip).
pub(crate) const NOT_ON_THIS_COMPUTER: &str = "Web search is not available on Windows yet: its private search program has not passed its checks there. You can still point to a SearXNG program of your own below.";

/// Whether Core sets SearXNG up on this kind of computer: only the platforms whose live install
/// passed the `searxng-on-device` workflow (macOS arm64, Linux x86_64 and aarch64, 2026-12-19).
/// The Windows pins stay in the bundle for when it passes there.
pub(crate) fn on_device_available(platform: Option<Platform>) -> bool {
    matches!(
        platform,
        Some(Platform::MacosArm64 | Platform::LinuxX64 | Platform::LinuxArm64)
    )
}

/// This platform's plan from the compiled-in pins.
pub(crate) fn plan_for(platform: Option<Platform>) -> Result<Plan, String> {
    let p = platform
        .ok_or_else(|| "web search cannot be set up on this kind of computer yet".to_string())?;
    if p == Platform::WindowsX64 {
        return Err(NOT_ON_THIS_COMPUTER.to_string());
    }
    Plan::for_platform(crate::components::BUNDLE_JSON, p)
}

/// Where Hermes finds SearXNG.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Program {
    /// Installed and checked: this launcher.
    Ready(PathBuf),
    /// Not installed yet: the launcher will be at `expected`; `status` says what setup is doing.
    Pending { expected: PathBuf, status: PathBuf },
    /// This platform has no pinned parts (the reason, in plain words).
    Unavailable(String),
}

/// The SearXNG this computer has or will have. A committed install keeps serving even when a
/// newer pin is being installed beside it.
pub(crate) fn program(components_root: &Path, platform: Option<Platform>) -> Program {
    let dir = local_dir(components_root);
    if let Some(p) = platform.and_then(|p| local::installed_program(&dir, p)) {
        return Program::Ready(p);
    }
    match plan_for(platform) {
        Ok(plan) => Program::Pending {
            expected: dir.join(plan.dir_name()).join(plan.entrypoint_rel()),
            status: dir.join(STATUS_FILE),
        },
        Err(e) => Program::Unavailable(e),
    }
}

/// How long to wait after failed attempt `n` (1-based) before the next one.
pub(crate) fn retry_delay(attempt: u32) -> Duration {
    Duration::from_secs(match attempt {
        0 | 1 => 60,
        2 => 5 * 60,
        3 => 15 * 60,
        _ => 60 * 60,
    })
}

/// The plain sentence for a failed attempt.
pub(crate) fn failure_detail(err: &str, retry_in: Duration) -> String {
    let mins = (retry_in.as_secs() / 60).max(1);
    let when = if mins == 1 {
        "in a minute".to_string()
    } else {
        format!("in {mins} minutes")
    };
    // A failed download is almost always no connection; the exact transport error stays out of
    // the sentence (it is in the status file's attempt history only as this wording).
    let why = if err.starts_with("downloading ") {
        "a download did not finish (no internet connection, or the server did not answer)"
            .to_string()
    } else {
        err.trim_end_matches('.').to_string()
    };
    format!("Web search could not be set up yet: {why}. Core tries again {when}, or press Retry in Settings, Web search.")
}

/// Start setup in the background unless it is installed for this app's pins, already running,
/// or this platform has no pins (then the status file says so). Returns at once.
pub(crate) fn ensure_started(components_root: &Path) {
    let dir = local_dir(components_root);
    let plan = match plan_for(Platform::current()) {
        Ok(p) => p,
        Err(e) => {
            let _ = local::write_status(
                &dir,
                &SetupStatus::new(SetupState::Unsupported, e, 0, now_secs()),
            );
            return;
        }
    };
    if local::is_current(&dir, &plan) {
        return;
    }
    if WORKER.swap(true, Ordering::SeqCst) {
        return;
    }
    spawn_worker(dir, plan);
}

#[cfg(not(test))]
fn spawn_worker(dir: PathBuf, plan: Plan) {
    let spawned = std::thread::Builder::new()
        .name("searxng-setup".into())
        .spawn(move || {
            worker(&dir, &plan);
            WORKER.store(false, Ordering::SeqCst);
        });
    if spawned.is_err() {
        WORKER.store(false, Ordering::SeqCst);
    }
}

/// Unit tests never download: a start is counted instead (the real install runs in
/// `components/tests/searxng_local.rs`, live on each platform).
#[cfg(test)]
pub(crate) static TEST_STARTS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
fn spawn_worker(_dir: PathBuf, _plan: Plan) {
    TEST_STARTS.fetch_add(1, Ordering::SeqCst);
    WORKER.store(false, Ordering::SeqCst);
}

/// Retry now (the Settings card's Retry): wakes a waiting worker or starts one.
pub(crate) fn retry_now(components_root: &Path) -> String {
    let dir = local_dir(components_root);
    if let Ok(plan) = plan_for(Platform::current()) {
        if local::is_current(&dir, &plan) {
            return "Web search is already set up on this computer.".into();
        }
    }
    if WORKER.load(Ordering::SeqCst) {
        RETRY_NOW.store(true, Ordering::SeqCst);
        return "Trying to set up web search again now.".into();
    }
    ensure_started(components_root);
    "Setting up web search on this computer now.".into()
}

#[cfg_attr(test, allow(dead_code))]
fn worker(dir: &Path, plan: &Plan) {
    let fetcher = HttpsFetcher::default();
    let steps = ProcessSteps::default();
    let system_root = std::env::var("SystemRoot").ok();
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        RETRY_NOW.store(false, Ordering::SeqCst);
        let mut st = SetupStatus::new(SetupState::Installing, SETTING_UP, attempt, now_secs());
        st.total_bytes = plan.download_bytes();
        let _ = local::write_status(dir, &st);
        let mut last_write = std::time::Instant::now();
        let r = local::install(
            dir,
            plan,
            &fetcher,
            &steps,
            system_root.as_deref(),
            now_secs(),
            &mut |p| {
                let stage_changed = st.stage != Some(p.stage);
                st.stage = Some(p.stage);
                st.done_bytes = p.done_bytes;
                st.total_bytes = p.total_bytes;
                if stage_changed || last_write.elapsed() >= Duration::from_millis(500) {
                    st.updated_at = now_secs();
                    let _ = local::write_status(dir, &st);
                    last_write = std::time::Instant::now();
                }
            },
        );
        match r {
            Ok(_) => {
                let mut done = SetupStatus::new(
                    SetupState::Ready,
                    "Web search is set up on this computer.",
                    attempt,
                    now_secs(),
                );
                done.stage = Some(SetupStage::Checking);
                done.total_bytes = plan.download_bytes();
                done.done_bytes = done.total_bytes;
                let _ = local::write_status(dir, &done);
                return;
            }
            Err(e) => {
                let wait = retry_delay(attempt);
                let mut failed = SetupStatus::new(
                    SetupState::Failed,
                    failure_detail(&e, wait),
                    attempt,
                    now_secs(),
                );
                failed.next_retry_at = Some(now_secs() + wait.as_secs());
                let _ = local::write_status(dir, &failed);
                let until = std::time::Instant::now() + wait;
                while std::time::Instant::now() < until && !RETRY_NOW.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        }
    }
}

/// The last status, for the Settings card.
pub(crate) fn status(components_root: &Path) -> Option<SetupStatus> {
    local::read_status(&local_dir(components_root))
}

#[cfg(test)]
mod tests {
    include!("searxng_setup_tests.rs");
}
