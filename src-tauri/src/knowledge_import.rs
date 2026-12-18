//! HUP-S3.1 — first-run import of the bundled Hermes knowledge corpus.
//!
//! The release ships a verified knowledge corpus (built in citrate-memories by
//! `mem-corpus`: per-tenant SyncBundles + `manifest.json` + `skills.lock` +
//! `NOTICE.md`) as the app resource `knowledge-corpus/`. On first run this module
//! imports it into the member's local memory store by running the bundled
//! memory binary as `mem-mcp import-corpus <store> <corpus-dir>` and reading
//! its JSON-lines progress contract (`mem_corpus::progress`, mirrored by
//! [`ImportLine`]).
//!
//! - **Store lock.** The import opens the RocksDB store directly, so the memory
//!   daemon is stopped for the import and restarted afterwards if it was running.
//! - **Idempotent.** The corpus's `bundle_digest` is written to
//!   `memory/knowledge-corpus.imported` only after a `done` line whose digest
//!   matches the bundled manifest. A matching marker skips the import without
//!   stopping the daemon. The store also records each tenant's bundle hash, so
//!   even a lost marker re-imports nothing.
//! - **Semantic only.** The import embeds with the store's embedder. Without the
//!   bundled BGE model a fresh store would be locked to lexical vectors, so the
//!   import is skipped (`not-semantic`), the same gate as the W3.2 docs preload.
//! - **Honest failure.** Any `error` line, a non-zero exit, a missing `done`
//!   line, or a digest mismatch is reported as `failed` with the reason, and no
//!   marker is written, so the next launch retries.
//! - **Owned by core (v0.5.0 C3).** The importer is a one-shot child, not a
//!   supervised sidecar, so [`ImportRegistry`] owns its handle while it runs. App
//!   quit ([`shutdown`], called first by `shutdown_all_sidecars`) closes the
//!   registry, stops every running importer (SIGTERM, then SIGKILL after the
//!   supervisor's stop grace) and reaps it, so none outlives the app holding the
//!   store's RocksDB `LOCK`. Once closed, no importer starts and the memory daemon
//!   is not restarted after an interrupted import. While an importer holds a store
//!   the memory daemon refuses to start on it (it could not take the lock).
//! - **Resume (tenant granularity).** `mem-mcp import-corpus` (memories 0e9d488)
//!   records each tenant's bundle hash in the store only after the whole tenant
//!   landed and skips recorded tenants on the next run; re-merging nodes it already
//!   wrote is a CRDT no-op. So an interrupted import continues on the next launch
//!   with the first tenant that did not finish; that tenant starts over. Core keeps
//!   `memory/knowledge-corpus.progress.json` ([`ImportProgress`]) with the tenants
//!   finished so far and whether the last run was interrupted, and removes it when
//!   the completion marker is written.
//!
//! Nothing here signs, holds a key, or touches the chain (Rule 3): it is a local
//! memory-store write of release content.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The Tauri event carrying each [`ImportLine`] while an import runs.
pub const PROGRESS_EVENT: &str = "memory://knowledge-import-progress";

/// Marker file (next to the store) holding the last imported `bundle_digest`.
pub const MARKER_FILE: &str = "knowledge-corpus.imported";

/// Progress file (next to the store) for an import that has not completed yet.
pub const PROGRESS_FILE: &str = "knowledge-corpus.progress.json";

/// The failure reason when app quit stopped a running import.
pub const INTERRUPTED_ERROR: &str = "the knowledge import was stopped because the app quit; it continues on the next launch (tenants already imported are skipped)";

/// The app resource directory holding the bundled corpus.
pub const RESOURCE_DIR: &str = "knowledge-corpus";

/// Dev/test override for the corpus directory.
pub const CORPUS_DIR_ENV: &str = "CITRATE_KNOWLEDGE_CORPUS_DIR";

/// Most stderr bytes kept for an error message.
const STDERR_TAIL: usize = 2048;

/// One import at a time per store (a second request reports `in-progress`).
static IN_PROGRESS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Holds a store's slot in [`IN_PROGRESS`] for the duration of one import.
pub(crate) struct ImportGuard(PathBuf);

impl ImportGuard {
    pub(crate) fn acquire(store_path: &Path) -> Option<Self> {
        let mut set = IN_PROGRESS.lock().unwrap_or_else(|e| e.into_inner());
        set.insert(store_path.to_path_buf())
            .then(|| ImportGuard(store_path.to_path_buf()))
    }
}

impl Drop for ImportGuard {
    fn drop(&mut self) {
        IN_PROGRESS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

/// Owns every running importer process (v0.5.0 C3 finding 1).
///
/// `gate` holds the closed flag: [`ImportRegistry::adopt`] checks it and inserts
/// under it, and [`ImportRegistry::shutdown`] sets it before collecting the
/// children, so a child is either adopted before the shutdown (and stopped by it)
/// or refused after it. Lock order is always `gate` then `children`.
#[derive(Debug, Default)]
pub struct ImportRegistry {
    gate: Mutex<bool>,
    children: Mutex<BTreeMap<PathBuf, Arc<Mutex<Child>>>>,
}

static GLOBAL_REGISTRY: LazyLock<Arc<ImportRegistry>> = LazyLock::new(Default::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl ImportRegistry {
    /// The app-wide registry (tests build their own).
    pub fn global() -> Arc<ImportRegistry> {
        GLOBAL_REGISTRY.clone()
    }

    /// Whether app quit has closed the registry.
    pub fn is_closed(&self) -> bool {
        *lock(&self.gate)
    }

    /// Take ownership of a just-spawned importer for `store`. Refused (the child
    /// is handed back for the caller to stop) once the registry is closed.
    fn adopt(&self, store: &Path, child: Child) -> Result<Arc<Mutex<Child>>, Child> {
        let closed = lock(&self.gate);
        if *closed {
            return Err(child);
        }
        let child = Arc::new(Mutex::new(child));
        lock(&self.children).insert(store.to_path_buf(), child.clone());
        Ok(child)
    }

    /// Forget a reaped importer.
    fn release(&self, store: &Path) {
        lock(&self.children).remove(store);
    }

    /// Whether an importer process currently holds `store` (its RocksDB lock).
    pub fn holds_store(&self, store: &Path) -> bool {
        lock(&self.children).contains_key(store)
    }

    /// Run `f` unless the registry is closed, holding the gate so a concurrent
    /// [`Self::shutdown`] waits for `f` (and the caller's later stops see its effect).
    pub(crate) fn unless_closed<T>(&self, f: impl FnOnce() -> T) -> Option<T> {
        let closed = lock(&self.gate);
        (!*closed).then(f)
    }

    /// Reopen a closed registry (#614 review: a cancelled update install). Importers stopped by
    /// the close are not restarted here; a new import or the memory daemon may start again.
    pub fn reopen(&self) {
        *lock(&self.gate) = false;
    }

    /// App quit: close the registry, then stop and reap every running importer
    /// (SIGTERM, SIGKILL after `grace`). Idempotent. Returns how many were stopped.
    pub fn shutdown(&self, grace: Duration) -> usize {
        *lock(&self.gate) = true;
        let running: Vec<Arc<Mutex<Child>>> = lock(&self.children).values().cloned().collect();
        let mut stopped = 0;
        for child in running {
            let mut c = lock(&child);
            if !matches!(c.try_wait(), Ok(Some(_))) {
                crate::supervisor::terminate_unsupervised(&mut c, grace);
                stopped += 1;
            }
        }
        stopped
    }
}

/// App quit (called first by `shutdown_all_sidecars`): stop every running
/// importer within the supervisor's stop grace. See [`ImportRegistry::shutdown`].
pub fn shutdown() {
    let stopped = ImportRegistry::global().shutdown(crate::supervisor::DEFAULT_STOP_GRACE);
    if stopped > 0 {
        eprintln!("[memory] knowledge import stopped for app quit ({stopped} importer process(es)); it continues on the next launch");
    }
}

/// Reap `child` without holding its lock across a blocking wait, so a concurrent
/// [`ImportRegistry::shutdown`] can always take it to signal the process.
fn reap(child: &Mutex<Child>) -> std::io::Result<ExitStatus> {
    loop {
        if let Some(status) = lock(child).try_wait()? {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What core records about an import that has not completed (see the module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportProgress {
    pub bundle_digest: String,
    /// "running" | "interrupted" | "failed".
    pub state: String,
    /// Tenants the importer finished (or reported as already imported), so a re-run skips them.
    pub tenants_done: BTreeSet<String>,
    /// The tenant in flight and how far it got (it starts over on a re-run).
    pub tenant: Option<String>,
    pub done: u64,
    pub total: u64,
    pub error: Option<String>,
}

/// The progress path for a store.
pub fn progress_path(store_path: &Path) -> PathBuf {
    marker_path(store_path).with_file_name(PROGRESS_FILE)
}

/// The recorded progress for `digest`, if a previous run of this corpus left one.
pub fn read_progress(store_path: &Path, digest: &str) -> Option<ImportProgress> {
    let text = std::fs::read_to_string(progress_path(store_path)).ok()?;
    let p: ImportProgress = serde_json::from_str(&text).ok()?;
    (p.bundle_digest == digest).then_some(p)
}

fn write_progress(store_path: &Path, p: &ImportProgress) {
    let path = progress_path(store_path);
    let tmp = path.with_extension("json.tmp");
    // Best effort: the record is for resume reporting; the store's own tenant
    // hashes are what make a re-run skip finished work.
    if let Ok(text) = serde_json::to_vec_pretty(p) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

impl ImportProgress {
    /// Fold one importer line into the record.
    fn apply(&mut self, line: &ImportLine) {
        match line {
            ImportLine::TenantStart { tenant, nodes, .. } => {
                self.tenant = Some(tenant.clone());
                self.done = 0;
                self.total = *nodes;
            }
            ImportLine::Progress {
                tenant,
                done,
                total,
            } => {
                self.tenant = Some(tenant.clone());
                self.done = *done;
                self.total = *total;
            }
            ImportLine::TenantDone { tenant } | ImportLine::TenantSkipped { tenant, .. } => {
                self.tenants_done.insert(tenant.clone());
                self.tenant = None;
                self.done = 0;
                self.total = 0;
            }
            _ => {}
        }
    }
}

/// One line of the `mem-mcp import-corpus` JSON-lines contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ImportLine {
    Verified {
        bundle_digest: String,
        tenants: u64,
        nodes: u64,
        edges: u64,
    },
    TenantStart {
        tenant: String,
        nodes: u64,
        edges: u64,
    },
    Progress {
        tenant: String,
        done: u64,
        total: u64,
    },
    TenantSkipped {
        tenant: String,
        reason: String,
    },
    TenantDone {
        tenant: String,
    },
    Done {
        bundle_digest: String,
        embed_model: String,
        nodes_added: u64,
        nodes_merged: u64,
        edges_added: u64,
        tenants_imported: Vec<String>,
        tenants_skipped: Vec<String>,
        /// Nodes the importer embedded on this machine (0 from an older importer).
        #[serde(default)]
        nodes_embedded: u64,
        /// Nodes that took the corpus's precomputed vectors (0 from an older importer).
        #[serde(default)]
        vectors_reused: u64,
    },
    Error {
        stage: String,
        message: String,
    },
}

/// Parse one stdout line. Anything that is not a known contract line is `None`
/// (ignored), so a newer importer that adds events cannot break an older app.
pub fn parse_line(line: &str) -> Option<ImportLine> {
    serde_json::from_str(line.trim()).ok()
}

/// What an import did, surfaced to the UI. Never fabricated: counts come only
/// from the importer's own `done` line.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeImportReport {
    /// "imported" | "skipped" | "failed".
    pub state: String,
    /// Why nothing ran: "no-bundle" | "not-semantic" | "already-imported" | "in-progress".
    pub skipped: Option<String>,
    /// The failure reason, when `state == "failed"`.
    pub error: Option<String>,
    pub bundle_digest: Option<String>,
    pub embed_model: Option<String>,
    pub nodes_added: u64,
    pub edges_added: u64,
    pub tenants_imported: Vec<String>,
    pub tenants_skipped: Vec<String>,
    /// Nodes embedded on this machine during the import.
    pub nodes_embedded: u64,
    /// Nodes that took the release's precomputed vectors instead (no CPU embedding).
    pub vectors_reused: u64,
}

impl KnowledgeImportReport {
    fn skipped(reason: &str, digest: Option<String>) -> Self {
        KnowledgeImportReport {
            state: "skipped".into(),
            skipped: Some(reason.into()),
            bundle_digest: digest,
            ..Default::default()
        }
    }
    fn failed(error: String, digest: Option<String>) -> Self {
        KnowledgeImportReport {
            state: "failed".into(),
            error: Some(error),
            bundle_digest: digest,
            ..Default::default()
        }
    }
}

/// Everything one import needs; built from the live [`crate::memory::MemoryManager`]
/// in production and directly in tests.
#[derive(Debug, Clone)]
pub struct ImportPlan {
    /// The memory binary that implements `import-corpus` (the bundled `mem-mcp`).
    pub importer: PathBuf,
    pub store_path: PathBuf,
    /// The bundled corpus directory, `None` when the app ships without one.
    pub corpus_dir: Option<PathBuf>,
    /// Whether the BGE embedder is bundled (see the module docs).
    pub semantic: bool,
    /// Environment for the importer (the same embedder env the daemon gets).
    pub env: Vec<(String, String)>,
    /// How long to wait for the importer's first line (it verifies the manifest
    /// and prints `verified` or `error` long before any embedding starts).
    pub first_line_timeout: std::time::Duration,
    /// Owns the importer process while it runs ([`ImportRegistry::global`] in production).
    pub registry: Arc<ImportRegistry>,
}

/// Production bound for [`ImportPlan::first_line_timeout`]: verification of a
/// release corpus (tens of MB of sha256) takes seconds, not minutes.
pub const FIRST_LINE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// The marker path for a store.
pub fn marker_path(store_path: &Path) -> PathBuf {
    store_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(MARKER_FILE)
}

/// The corpus's `bundle_digest` from its `manifest.json` (64 lowercase hex).
pub fn read_bundle_digest(corpus_dir: &Path) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Head {
        bundle_digest: String,
    }
    let path = corpus_dir.join("manifest.json");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "knowledge corpus manifest unreadable ({}): {e}",
            path.display()
        )
    })?;
    let head: Head = serde_json::from_str(&text)
        .map_err(|e| format!("knowledge corpus manifest malformed: {e}"))?;
    let ok = head.bundle_digest.len() == 64
        && head
            .bundle_digest
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
    if !ok {
        return Err("knowledge corpus manifest has no valid bundle_digest".into());
    }
    Ok(head.bundle_digest)
}

fn recorded_digest(store_path: &Path) -> Option<String> {
    // A marker without a store is stale (a wiped store): never trust it.
    if !store_path.exists() {
        return None;
    }
    std::fs::read_to_string(marker_path(store_path))
        .ok()
        .map(|s| s.trim().to_string())
}

fn write_marker(store_path: &Path, digest: &str) -> Result<(), String> {
    let path = marker_path(store_path);
    let tmp = path.with_extension("imported.tmp");
    std::fs::write(&tmp, format!("{digest}\n")).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

/// Decide, then (if needed) run the importer. Does not touch the daemon; see
/// [`import_with_manager`] for the stop/restart around it (production takes the
/// import slot there, before the daemon is touched, so this entry is test-only).
#[cfg(test)]
pub fn run_plan(plan: &ImportPlan, on_line: impl FnMut(&ImportLine)) -> KnowledgeImportReport {
    let Some(_gate) = ImportGuard::acquire(&plan.store_path) else {
        return KnowledgeImportReport::skipped("in-progress", None);
    };
    run_plan_locked(plan, on_line)
}

/// [`run_plan`] for a caller that already holds the store's [`ImportGuard`].
fn run_plan_locked(plan: &ImportPlan, on_line: impl FnMut(&ImportLine)) -> KnowledgeImportReport {
    match decide(plan) {
        Decision::Skip(r) => r,
        Decision::Run { corpus_dir, digest } => run_importer(plan, &corpus_dir, &digest, on_line),
    }
}

enum Decision {
    Skip(KnowledgeImportReport),
    Run { corpus_dir: PathBuf, digest: String },
}

fn decide(plan: &ImportPlan) -> Decision {
    let Some(corpus_dir) = plan.corpus_dir.clone() else {
        return Decision::Skip(KnowledgeImportReport::skipped("no-bundle", None));
    };
    let digest = match read_bundle_digest(&corpus_dir) {
        Ok(d) => d,
        Err(e) => return Decision::Skip(KnowledgeImportReport::failed(e, None)),
    };
    if recorded_digest(&plan.store_path).as_deref() == Some(digest.as_str()) {
        return Decision::Skip(KnowledgeImportReport::skipped(
            "already-imported",
            Some(digest),
        ));
    }
    if !plan.semantic {
        return Decision::Skip(KnowledgeImportReport::skipped("not-semantic", Some(digest)));
    }
    Decision::Run { corpus_dir, digest }
}

fn needs_run(plan: &ImportPlan) -> bool {
    matches!(decide(plan), Decision::Run { .. })
}

/// Run the importer and keep [`ImportProgress`] beside the store: removed when
/// the import completes, else left saying how far it got and whether app quit
/// interrupted it.
fn run_importer(
    plan: &ImportPlan,
    corpus_dir: &Path,
    digest: &str,
    mut on_line: impl FnMut(&ImportLine),
) -> KnowledgeImportReport {
    // K4 (B1): the shared guard rolls back an interrupted restore before the memory dir is
    // created; when that fails the import refuses, so no corpus-only store takes its place.
    if let Some(parent) = plan.store_path.parent() {
        if let Err(e) = crate::storage_backup::ensure_memory_dir(parent) {
            return KnowledgeImportReport::failed(e, Some(digest.to_string()));
        }
    }
    let mut progress =
        match read_progress(&plan.store_path, digest) {
            Some(prev) => {
                if !prev.tenants_done.is_empty() {
                    eprintln!(
                    "[memory] knowledge import continues a previous {} run; finished tenants: {}",
                    prev.state,
                    prev.tenants_done.iter().cloned().collect::<Vec<_>>().join(", ")
                );
                }
                ImportProgress {
                    state: "running".into(),
                    tenant: None,
                    done: 0,
                    total: 0,
                    error: None,
                    ..prev
                }
            }
            None => ImportProgress {
                bundle_digest: digest.to_string(),
                state: "running".into(),
                ..Default::default()
            },
        };
    write_progress(&plan.store_path, &progress);
    let report = run_importer_child(plan, corpus_dir, digest, |line| {
        progress.apply(line);
        write_progress(&plan.store_path, &progress);
        on_line(line);
    });
    if report.state == "imported" {
        let _ = std::fs::remove_file(progress_path(&plan.store_path));
    } else {
        let interrupted = report.error.as_deref() == Some(INTERRUPTED_ERROR);
        progress.state = if interrupted { "interrupted" } else { "failed" }.into();
        progress.error = report.error.clone();
        write_progress(&plan.store_path, &progress);
    }
    report
}

fn run_importer_child(
    plan: &ImportPlan,
    corpus_dir: &Path,
    digest: &str,
    mut on_line: impl FnMut(&ImportLine),
) -> KnowledgeImportReport {
    let fail = |e: String| KnowledgeImportReport::failed(e, Some(digest.to_string()));
    if plan.registry.is_closed() {
        return fail(INTERRUPTED_ERROR.into());
    }
    let mut cmd = Command::new(&plan.importer);
    cmd.arg("import-corpus")
        .arg(&plan.store_path)
        .arg(corpus_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in &plan.env {
        cmd.env(k, v);
    }
    no_console_window(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return fail(format!(
                "cannot start the memory importer ({}): {e}",
                plan.importer.display()
            ))
        }
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    // Core owns the process from here: app quit stops it (C3 finding 1).
    let child = match plan.registry.adopt(&plan.store_path, child) {
        Ok(c) => c,
        Err(mut c) => {
            crate::supervisor::terminate_unsupervised(&mut c, Duration::ZERO);
            return fail(INTERRUPTED_ERROR.into());
        }
    };
    let report = read_importer(plan, digest, &child, stdout, stderr, &mut on_line);
    plan.registry.release(&plan.store_path);
    report
}

fn read_importer(
    plan: &ImportPlan,
    digest: &str,
    child: &Mutex<Child>,
    stdout: Option<std::process::ChildStdout>,
    stderr: Option<std::process::ChildStderr>,
    on_line: &mut impl FnMut(&ImportLine),
) -> KnowledgeImportReport {
    let fail = |e: String| KnowledgeImportReport::failed(e, Some(digest.to_string()));
    // Drain stderr on its own thread so a chatty importer can never block on a
    // full pipe; keep only the tail for the error message.
    let stderr_tail = stderr.map(|mut err| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.read_to_end(&mut buf);
            let start = buf.len().saturating_sub(STDERR_TAIL);
            String::from_utf8_lossy(&buf[start..]).trim().to_string()
        })
    });
    // Read stdout on its own thread so the first line can be waited on with a bound:
    // a bundled mem-mcp that predates `import-corpus` would take the arguments as a
    // store path and serve forever instead of answering.
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    if let Some(out) = stdout {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    let mut done: Option<ImportLine> = None;
    let mut error: Option<String> = None;
    let mut first = true;
    loop {
        let next = if first {
            first = false;
            match rx.recv_timeout(plan.first_line_timeout) {
                Ok(l) => Some(l),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    crate::supervisor::terminate_unsupervised(&mut lock(child), Duration::ZERO);
                    return fail(format!(
                        "memory importer did not respond within {} s (is the bundled mem-mcp older than the corpus?)",
                        plan.first_line_timeout.as_secs()
                    ));
                }
            }
        } else {
            rx.recv().ok()
        };
        let Some(line) = next else { break };
        let Some(parsed) = parse_line(&line) else {
            continue;
        };
        on_line(&parsed);
        match &parsed {
            ImportLine::Done { .. } => done = Some(parsed.clone()),
            ImportLine::Error { stage, message } => error = Some(format!("{stage}: {message}")),
            _ => {}
        }
    }
    let status = reap(child);
    let stderr = stderr_tail.and_then(|h| h.join().ok()).unwrap_or_default();
    let exit_ok = matches!(&status, Ok(s) if s.success());
    if let Some(e) = error {
        return fail(e);
    }
    // Stopped by app quit before it finished: an interruption, resumed next launch.
    if plan.registry.is_closed() && !(exit_ok && done.is_some()) {
        return fail(INTERRUPTED_ERROR.into());
    }
    if !exit_ok {
        let code = match &status {
            Ok(s) => s.to_string(),
            Err(e) => e.to_string(),
        };
        let detail = if stderr.is_empty() {
            String::new()
        } else {
            format!(": {stderr}")
        };
        return fail(format!(
            "memory importer exited unsuccessfully ({code}){detail}"
        ));
    }
    let Some(ImportLine::Done {
        bundle_digest,
        embed_model,
        nodes_added,
        edges_added,
        tenants_imported,
        tenants_skipped,
        nodes_embedded,
        vectors_reused,
        ..
    }) = done
    else {
        return fail("memory importer exited without reporting completion".into());
    };
    if bundle_digest != digest {
        return fail(format!(
            "memory importer reported corpus digest {bundle_digest}, expected the bundled {digest}"
        ));
    }
    if let Err(e) = write_marker(&plan.store_path, digest) {
        return fail(format!(
            "imported, but the completion marker could not be written: {e}"
        ));
    }
    KnowledgeImportReport {
        state: "imported".into(),
        skipped: None,
        error: None,
        bundle_digest: Some(bundle_digest),
        embed_model: Some(embed_model),
        nodes_added,
        edges_added,
        tenants_imported,
        tenants_skipped,
        nodes_embedded,
        vectors_reused,
    }
}

/// Production path: stop the daemon if it is running (the import needs the
/// store lock), import, and restart it if it was running. A restart failure is
/// appended to the report, never hidden.
pub fn import_with_manager(
    mgr: &crate::memory::MemoryManager,
    corpus_dir: Option<PathBuf>,
    on_line: impl FnMut(&ImportLine),
) -> KnowledgeImportReport {
    let plan = ImportPlan {
        importer: mgr.daemon_bin().to_path_buf(),
        store_path: mgr.store_path().to_path_buf(),
        corpus_dir,
        semantic: mgr.status().semantic,
        env: mgr.embedder_env(),
        first_line_timeout: FIRST_LINE_TIMEOUT,
        registry: ImportRegistry::global(),
    };
    import_plan_with_manager(mgr, &plan, on_line)
}

/// [`import_with_manager`] over an explicit plan (tests pass their own registry).
fn import_plan_with_manager(
    mgr: &crate::memory::MemoryManager,
    plan: &ImportPlan,
    on_line: impl FnMut(&ImportLine),
) -> KnowledgeImportReport {
    // Take the store's import slot BEFORE touching the daemon: a caller that loses
    // the race must neither stop nor restart a daemon around someone else's import.
    let Some(_gate) = ImportGuard::acquire(&plan.store_path) else {
        return KnowledgeImportReport::skipped("in-progress", None);
    };
    // Only stop the daemon when there is real work to do.
    if !needs_run(plan) {
        return run_plan_locked(plan, on_line);
    }
    // App quit already began: touch nothing.
    if plan.registry.is_closed() {
        return KnowledgeImportReport::failed(INTERRUPTED_ERROR.into(), None);
    }
    // `stop` also waits for a stop already under way, so the importer never opens the store
    // while a daemon still holds it; its answer decides the restart.
    let was_running = mgr.stop();
    let mut report = run_plan_locked(plan, on_line);
    if was_running {
        // Never restart the daemon once app quit began (it would outlive the quit).
        if let Some(Err(e)) = plan.registry.unless_closed(|| mgr.start()) {
            let note = format!("memory daemon restart after import failed: {e}");
            report.error = Some(match report.error.take() {
                Some(prev) => format!("{prev}; {note}"),
                None => note,
            });
        }
    }
    report
}

/// `dir` when it holds a staged corpus (a `manifest.json` file), else `None`.
/// Every build ships `knowledge-corpus/README.md` so the bundle resource glob
/// always matches; only a release that staged a corpus adds the manifest, so a
/// README-only directory is an honest `no-bundle`, not a failed import.
pub fn staged_corpus_dir(dir: &Path) -> Option<PathBuf> {
    let manifest = dir.join("manifest.json");
    std::fs::metadata(&manifest)
        .map(|m| m.is_file())
        .unwrap_or(false)
        .then(|| dir.to_path_buf())
}

/// The bundled corpus directory: [`CORPUS_DIR_ENV`] first (dev), else the app
/// resource dir. `None` when no corpus is staged: the app honestly ships
/// without one until the release stages it (`scripts/stage-knowledge-corpus.sh`).
fn resolve_corpus_dir<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<PathBuf> {
    use tauri::Manager;
    if let Ok(p) = std::env::var(CORPUS_DIR_ENV) {
        if let Some(d) = staged_corpus_dir(Path::new(&p)) {
            return Some(d);
        }
    }
    let d = app.path().resource_dir().ok()?.join(RESOURCE_DIR);
    staged_corpus_dir(&d)
}

/// HUP-S3.1 — import the bundled knowledge corpus (first run; idempotent).
/// Emits [`PROGRESS_EVENT`] with each [`ImportLine`] while it runs.
#[tauri::command]
pub async fn memory_import_knowledge<R: tauri::Runtime>(
    app_h: tauri::AppHandle<R>,
) -> Result<KnowledgeImportReport, String> {
    // HUP-S0.1: the blocking body runs on the blocking pool, never the main thread.
    crate::blocking::off_main(move || {
        let st = tauri::Manager::try_state::<crate::memory::MemoryState>(&app_h)
            .ok_or_else(|| "internal: managed state unavailable".to_string())?;
        memory_import_knowledge_sync(app_h.clone(), st)
    })
    .await
}

/// Blocking body of [`memory_import_knowledge`]; reached only through [`crate::blocking::off_main`].
pub fn memory_import_knowledge_sync<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: tauri::State<'_, crate::memory::MemoryState>,
) -> Result<KnowledgeImportReport, String> {
    use tauri::Emitter;
    let dir = resolve_corpus_dir(&app);
    Ok(import_with_manager(&state.0, dir, |line| {
        let _ = app.emit(PROGRESS_EVENT, line);
    }))
}

/// Core #1917: the app is a Windows-subsystem process, so a console-subsystem child (mem-mcp) gets
/// a new, visible console window unless it is created with CREATE_NO_WINDOW. On first run that
/// window sat over the welcome screen for the whole knowledge import, and closing it killed the
/// import. Its output is piped to the app either way. No effect on macOS or Linux.
fn no_console_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

#[cfg(test)]
mod tests {
    include!("knowledge_import_tests.rs");
}
