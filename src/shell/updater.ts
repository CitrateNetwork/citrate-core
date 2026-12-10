// =====================================================================
// citrate-core — in-app auto-update (W2.4)
//
// Drives the `tauri-plugin-updater` check → download → install → relaunch
// flow from a signed GitHub Releases feed (latest.json; pubkey pinned in
// tauri.conf.json). Honest by construction (Rule 1):
//   - Only ever runs in a packaged Tauri build. In sim/web the whole flow is a
//     no-op ("idle") — no fabricated "update available", no fake progress.
//   - Progress bytes are the REAL bytes the plugin reports, not a synthetic bar.
//   - The app is never yanked out from under the user: the download stages the
//     update, and the RESTART is always an explicit click (even for a
//     critical patch, which only auto-*downloads*).
//   - 0.5.4: a REQUIRED update. The feed may carry a signed update policy (latest.json
//     `citrate.updatePolicy`, see src-tauri/src/update_policy.rs). Rust verifies it against the
//     pinned updater key and keeps the highest verified minimum; below it, the app is gated
//     (UpdateBanner's blocking screen), the update downloads by itself, and only Restart is left.
//     An unsigned or wrongly signed minimum gates nothing (a tampered feed cannot lock members
//     out). A later signed policy may lower or rescind the minimum (#678 review); an older or
//     same-time one is refused. Clients older than 0.5.4 do not read the policy at all.
//   - CORE-D6 (0.5.3): the update is installed only after the sidecars are
//     drained. On the restart click: `update_prepare` (Rust update_drain.rs)
//     holds every new sidecar start, stops every sidecar through its owner and
//     waits for their children to exit; only when it reports every one stopped
//     does `install()` run (bounded by INSTALL_TIMEOUT_MS), then the relaunch.
//     If the drain is incomplete or the install fails, the hold is released
//     (`update_prepare_cancel`) and the member is told why. If the install
//     times out or the relaunch fails, the bundle may already be replaced: the
//     hold stays and the banner asks the member to quit and reopen the app.
//
// The plugin modules are dynamically imported inside the Tauri-gated path so the
// web bundle never eagerly loads Tauri internals.
// =====================================================================
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { BRIDGE_MODE } from "../bridge/mode";

/** How often to re-check for an update while the app is open (6 h). */
export const UPDATE_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;

export type UpdateStatus =
  | "idle" // not checked yet / not applicable (sim)
  | "checking"
  | "uptodate"
  | "available"
  | "downloading"
  | "ready" // downloaded + staged; awaiting an explicit restart
  | "installing" // CORE-D6: services drained, the update being installed, then the relaunch
  | "installed" // #614 review: installed (or maybe installed) but not relaunched; quit and reopen
  | "error";

export interface UpdateState {
  status: UpdateStatus;
  /** The available/target version (e.g. "0.2.0"), when known. */
  version: string | null;
  /** Release notes / body from latest.json, when present. */
  notes: string | null;
  /** A critical patch auto-downloads (still an explicit restart). */
  critical: boolean;
  downloadedBytes: number;
  totalBytes: number | null;
  error: string | null;
  /** Dismissed by the user for this session (banner hidden until next find). */
  dismissed: boolean;
  /** 0.5.4: this version is below a VERIFIED minimum: the app is gated until it updates. */
  required: boolean;
  /** The verified minimum version, when a policy is kept. */
  minimumVersion: string | null;
  /** The policy's reason, shown on the gate. */
  requiredReason: string | null;
  /** The last check found no entry in the release feed for this platform (the target the
   *  updater asked for, e.g. "linux-aarch64"): nothing is published for it, which is not "up to
   *  date". Null after any other outcome. */
  unpublishedFor: string | null;
}

export const INITIAL_UPDATE_STATE: UpdateState = {
  status: "idle",
  version: null,
  notes: null,
  critical: false,
  downloadedBytes: 0,
  totalBytes: null,
  error: null,
  dismissed: false,
  required: false,
  minimumVersion: null,
  requiredReason: null,
  unpublishedFor: null,
};

/** Mirrors Rust `update_policy::PolicyVerdict`. */
export interface PolicyVerdict {
  currentVersion: string;
  minimumVersion: string | null;
  updateRequired: boolean;
  reason: string | null;
  /** Why an offered or kept policy was not used (it gates nothing), or null. */
  refused: string | null;
}

/** The signed policy a feed carries (`latest.json` `citrate.updatePolicy`), or null. Only strings
 *  are taken; anything else is no policy. Nothing here is trusted: Rust verifies it. */
export function feedPolicy(raw: unknown): { policy: string; signature: string } | null {
  if (!raw || typeof raw !== "object") return null;
  const c = (raw as Record<string, unknown>).citrate;
  if (!c || typeof c !== "object") return null;
  const p = (c as Record<string, unknown>).updatePolicy;
  if (!p || typeof p !== "object") return null;
  const { policy, signature } = p as Record<string, unknown>;
  return typeof policy === "string" && typeof signature === "string" && policy && signature ? { policy, signature } : null;
}

/** The state after a verdict. Rust's verdict is the authority: it is always the verdict of the
 *  policy Rust keeps (a refused or replayed policy leaves the kept one in force), so a gate is
 *  lifted here only when Rust verified a strictly later policy that lowers or rescinds it. */
export function withVerdict(s: UpdateState, v: PolicyVerdict): UpdateState {
  if (!v.updateRequired) return { ...s, required: false, minimumVersion: v.minimumVersion, requiredReason: null };
  return { ...s, required: true, minimumVersion: v.minimumVersion, requiredReason: v.reason, dismissed: false };
}

/** While gated with no update in hand, how often to look again (5 min). */
export const REQUIRED_RECHECK_MS = 5 * 60 * 1000;

/** A release is "critical" when its notes carry an explicit marker. Kept simple
 *  and case-insensitive so the CI/release author opts in per-release. */
export function isCriticalNotes(notes: string | null | undefined): boolean {
  if (!notes) return false;
  return /\[critical\]|^\s*critical:/i.test(notes);
}

/** Human byte size for honest progress display. */
export function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let v = n;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u += 1;
  }
  // One decimal below 10 (except bytes), integer otherwise; trailing ".0" dropped.
  const rounded = u === 0 || v >= 10 ? Math.round(v) : Math.round(v * 10) / 10;
  return `${rounded} ${units[u]}`;
}

/** Download progress as a 0..1 fraction, or null when the total is unknown. */
export function progressFraction(s: Pick<UpdateState, "downloadedBytes" | "totalBytes">): number | null {
  if (!s.totalBytes || s.totalBytes <= 0) return null;
  return Math.min(1, s.downloadedBytes / s.totalBytes);
}

// The live plugin handle for the pending update (set between check and install).
// Kept module-local (not React state) since it is not serializable.
type PluginUpdate = {
  /** The plugin resource id; the Rust update commands take the same handle from it. */
  rid: number;
  version: string;
  body?: string | null;
  /** The whole latest.json as the plugin read it (the plugin ignores fields it does not know). */
  rawJson?: Record<string, unknown>;
  // L9-WP18 part 2b: the handle's own download()/install() are not used; see downloadVerified.
};

/** One download progress event (the plugin's shape; Rust `update_commands::DownloadEvent`). */
export type DownloadEvent = { event: "Started" | "Progress" | "Finished"; data?: { contentLength?: number; chunkLength?: number } };

/** What a gated download reports (Rust `update_commands::StagedView`). */
export interface StagedView {
  version: string;
  /** "notPinned" before the release-key ceremony (minisign alone decides), "verified" after. */
  pq: "notPinned" | "verified";
}

/**
 * L9-WP18 part 2b: Rust owns the update bytes. The download runs in Rust (`update_download_verified`,
 * the same plugin download, so minisign is still checked), then the post-quantum gate checks those
 * exact bytes; `update_install_staged` installs only them. Before release keys are pinned the gate
 * reads nothing and behaviour is the plugin's own. Neither call has a webview deadline: the plugin's
 * download had none, and the install is bounded by `applyStagedUpdate`.
 */
export async function downloadVerified(update: Pick<PluginUpdate, "rid" | "version">, onEvent: (e: DownloadEvent) => void): Promise<StagedView> {
  const { Channel } = await import("@tauri-apps/api/core");
  const { invoke } = await import("../bridge/tauri/invoke");
  const channel = new Channel<DownloadEvent>();
  channel.onmessage = onEvent;
  return invoke<StagedView>("update_download_verified", { rid: update.rid, version: update.version, onEvent: channel }, Number.POSITIVE_INFINITY);
}

/** Install the update `downloadVerified` staged for this handle (after the drain). */
export async function installStaged(update: Pick<PluginUpdate, "rid">): Promise<void> {
  const { invoke } = await import("../bridge/tauri/invoke");
  return invoke<void>("update_install_staged", { rid: update.rid }, Number.POSITIVE_INFINITY);
}

/** CORE-D6: what `update_prepare` reports. Mirrors Rust `update_drain::DrainReport`. */
export interface DrainReport {
  allStopped: boolean;
  /** #614 review: sidecars whose child had not exited when the drain stopped waiting. */
  stillExiting?: string[];
  services: { id: string; label: string; before: string; after: string; stopped: boolean }[];
  tookMs: number;
}

/** #619: the code Rust's refusal of a plain cancel starts with once the install began
 *  (update_drain INSTALL_HELD_CODE). Matched by code, never by its wording. */
const INSTALL_HELD_CODE = "install_held";

/** Whether an error from `update_prepare_cancel` is the install-held refusal. */
export function isInstallHeld(message: string): boolean {
  return new RegExp(`(^|:\\s*)${INSTALL_HELD_CODE}:`).test(message);
}

/** #614 review: how long the plugin's install may take before the member is told what to do. */
export const INSTALL_TIMEOUT_MS = 5 * 60 * 1000;

/** The result of applying a downloaded update. `keepStopped`: the bundle may already be replaced,
 *  so the services stay held and the member is asked to quit and reopen the app. */
export type ApplyResult = { ok: true } | { ok: false; error: string; keepStopped?: boolean };

/** CORE-D6: the steps of applying a downloaded update, injected so the order is testable. */
export interface ApplySteps {
  /** Hold new sidecar starts and stop every sidecar (`update_prepare`). */
  drain: () => Promise<DrainReport>;
  /** Release the hold (`update_prepare_cancel`); the sidecars stay stopped. `installFailed`: the
   *  install itself failed (the only release Rust accepts once the install began). */
  cancel: (installFailed?: boolean) => Promise<void>;
  /** #617 review: mark the install begun (`update_install_begin`); refused unless drained. From
   *  then on a reloaded page cannot release the hold. */
  beginInstall: () => Promise<void>;
  /** The plugin's install of the downloaded bytes (on Windows it starts the installer and exits). */
  install: () => Promise<void>;
  relaunch: () => Promise<void>;
}

const msgOf = (e: unknown) => (e instanceof Error ? e.message : String(e));

/**
 * CORE-D6: drain, then install, then relaunch. The update is installed only when the drain
 * reports every sidecar stopped. Returns an error for the member on any refusal or failure,
 * after releasing the hold.
 */
export async function applyStagedUpdate(steps: ApplySteps, opts: { installTimeoutMs?: number } = {}): Promise<ApplyResult> {
  let report: DrainReport;
  try {
    report = await steps.drain();
  } catch (e) {
    await steps.cancel().catch(() => undefined);
    return { ok: false, error: `The update was not installed: the services could not be stopped (${msgOf(e)}).` };
  }
  if (!report.allStopped) {
    const left = report.services.filter((s) => !s.stopped).map((s) => `${s.label} (${s.after})`);
    const exiting = (report.stillExiting ?? []).map((n) => `${n} is still exiting`);
    await steps.cancel().catch(() => undefined);
    return {
      ok: false,
      error: `The update was not installed: ${[...left.map((l) => `${l} did not stop`), ...exiting].join(", ") || "a service did not stop"}. Services stay stopped until you start them or restart the app.`,
    };
  }
  try {
    await steps.beginInstall();
  } catch (e) {
    await steps.cancel().catch(() => undefined);
    return { ok: false, error: `The update was not installed: ${msgOf(e)}. Services stay stopped until you start them or restart the app.` };
  }
  const limit = opts.installTimeoutMs ?? INSTALL_TIMEOUT_MS;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timedOut = new Promise<"timeout">((res) => {
    timer = setTimeout(() => res("timeout"), limit);
  });
  try {
    const done = await Promise.race([steps.install().then(() => "done" as const), timedOut]);
    if (done === "timeout") {
      // The bundle may be part-way replaced: never release the hold or restart sidecars from it.
      return {
        ok: false,
        keepStopped: true,
        error: `The update did not finish installing within ${Math.round(limit / 60000) || 1} min. Quit and reopen Citrate Core; if the old version opens, update again.`,
      };
    }
  } catch (e) {
    await steps.cancel(true).catch(() => undefined);
    return { ok: false, error: `The update could not be installed: ${msgOf(e)}. Services stay stopped until you start them or restart the app.` };
  } finally {
    if (timer) clearTimeout(timer);
  }
  try {
    await steps.relaunch();
  } catch (e) {
    return { ok: false, keepStopped: true, error: `The update is installed. Please quit and reopen Citrate Core to finish it (the app could not restart itself: ${msgOf(e)}).` };
  }
  return { ok: true };
}

/**
 * React hook: auto-check on mount (Tauri only) + every {@link UPDATE_CHECK_INTERVAL_MS},
 * expose install/dismiss/recheck. In sim/web the hook stays "idle" forever.
 */
/**
 * True when the updater failed only because the release feed has no entry for
 * this OS/arch (for example, a platform not included in the current release ceremony).
 * That means "no updates published for this build", not an error.
 * Network, signature and download errors do not match.
 */
export function isNoPlatformInFeed(msg: string): boolean {
  return /found in the response .?platforms.? object|platform[^.]*not (?:found|available)/i.test(msg);
}

/** The one updater's state and its check, published by {@link useAppUpdate} (mounted once, in
 *  App) so Settings › Updates can show it and run "Check now" without a second updater. */
export interface SharedAppUpdate {
  state: UpdateState;
  check: () => Promise<void>;
}
let shared: SharedAppUpdate | null = null;
const sharedListeners = new Set<() => void>();

/** Publish (or clear, with null) the app's updater for {@link useSharedAppUpdate}. */
export function publishAppUpdate(next: SharedAppUpdate | null): void {
  shared = next;
  for (const l of sharedListeners) l();
}

/** The app's updater, or null when none is mounted (web preview, tests). */
export function useSharedAppUpdate(): SharedAppUpdate | null {
  return useSyncExternalStore(
    (l) => {
      sharedListeners.add(l);
      return () => sharedListeners.delete(l);
    },
    () => shared,
    () => shared,
  );
}

/** What Settings › Updates says about the last check. */
export function updateCheckText(st: UpdateState): string {
  switch (st.status) {
    case "idle":
      return "not checked yet";
    case "checking":
      return "checking the signed release feed";
    case "uptodate":
      return st.unpublishedFor ? `no update is published for this platform (${st.unpublishedFor})` : "up to date";
    case "available":
      return `version ${st.version ?? "unknown"} is available: download it from the update banner`;
    case "downloading":
      return `downloading version ${st.version ?? "unknown"}`;
    case "ready":
      return `version ${st.version ?? "unknown"} is downloaded: restart from the update banner (Check now is off until then)`;
    case "installing":
      return "installing the update";
    case "installed":
      return st.error ?? "the update is installed: quit and reopen Citrate Core";
    case "error":
      return "the check failed: " + (st.error ?? "unknown error");
  }
}

/** The platform target named in the updater's "no entry for this platform" error (the first
 *  fallback it tried, e.g. "linux-aarch64-appimage"), or "this platform" when it names none. */
export function feedPlatformOf(msg: string): string {
  const list = /\[\s*"([^"]+)"/.exec(msg);
  if (list) return list[1];
  const one = /platform\s+`([^`]+)`/.exec(msg);
  return one ? one[1] : "this platform";
}

export function useAppUpdate() {
  const [state, setState] = useState<UpdateState>(INITIAL_UPDATE_STATE);
  const pending = useRef<PluginUpdate | null>(null);
  // #709 review: the handle whose download finished, which is the only one Restart installs, and
  // whether a download or install holds the updater. While held, a check (Check now or the 6 h
  // timer) does nothing: a fresh check returns a new, undownloaded handle, and replacing the
  // downloaded one made Restart drain the services and then fail to install.
  const staged = useRef<PluginUpdate | null>(null);
  const held = useRef(false);
  // Whether the app is gated now (read inside check without re-creating it).
  const gatedRef = useRef(false);
  const patch = useCallback((p: Partial<UpdateState>) => setState((s) => ({ ...s, ...p })), []);

  const check = useCallback(async () => {
    if (BRIDGE_MODE !== "tauri") return; // honest no-op off-desktop
    if (held.current) return; // a download is in flight or downloaded: keep it
    // Don't clobber an in-flight download/ready with a re-check.
    setState((s) => (s.status === "downloading" || s.status === "ready" || s.status === "installing" ? s : { ...s, status: "checking", error: null }));
    try {
      const { check: pluginCheck } = await import("@tauri-apps/plugin-updater");
      const update = (await pluginCheck()) as PluginUpdate | null;
      if (!update) {
        setState((s) => (s.status === "downloading" || s.status === "ready" || s.status === "installing" ? s : { ...s, status: "uptodate", unpublishedFor: null }));
        // #678 review: gated with no update offered (its release was pulled): the plugin hands back
        // no feed, so Rust reads the feed itself, in case a later signed policy lowers or rescinds
        // the minimum.
        if (gatedRef.current) {
          try {
            const { invoke } = await import("../bridge/tauri/invoke");
            const v = await invoke<PolicyVerdict>("update_policy_refresh", {});
            if (v.refused) console.warn(`update policy: ${v.refused}`);
            setState((s) => withVerdict(s, v));
          } catch (e) {
            console.warn(`update policy not refreshed: ${msgOf(e)}`);
          }
        }
        return;
      }
      // A download began while this check was in flight: keep the handle being downloaded.
      if (held.current) return;
      pending.current = update;
      // 0.5.4: a signed minimum in the feed. Rust verifies it; a refusal gates nothing.
      const policy = feedPolicy(update.rawJson);
      if (policy) {
        try {
          const { invoke } = await import("../bridge/tauri/invoke");
          const v = await invoke<PolicyVerdict>("update_policy_apply", { policy: policy.policy, signature: policy.signature, feedVersion: update.version });
          if (v.refused) console.warn(`update policy: ${v.refused}`);
          setState((s) => withVerdict(s, v));
        } catch (e) {
          console.warn(`update policy not checked: ${msgOf(e)}`);
        }
      }
      const critical = isCriticalNotes(update.body);
      setState((s) => ({
        ...s,
        status: "available",
        version: update.version,
        notes: update.body ?? null,
        critical,
        dismissed: false,
        unpublishedFor: null,
      }));
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      // A manifest that doesn't list this OS/arch means updates simply aren't
      // published for this build. Windows participates only after the owner-gated release-Mac
      // ceremony authenticates and signs its NSIS handoff; before that publication it may still
      // have no entry. That is
      // expected, not a failure the user should see — treat it as up-to-date so
      // the "Update failed" banner never appears. Real errors (network,
      // signature, download) still surface. Mac/Linux are listed, so unaffected.
      if (isNoPlatformInFeed(msg)) {
        const target = feedPlatformOf(msg);
        setState((s) => (s.status === "downloading" || s.status === "ready" ? s : { ...s, status: "uptodate", error: null, unpublishedFor: target }));
        return;
      }
      patch({ status: "error", error: msg, unpublishedFor: null });
    }
  }, [patch]);

  const install = useCallback(async () => {
    const update = pending.current;
    if (!update || BRIDGE_MODE !== "tauri" || held.current) return;
    held.current = true;
    staged.current = null;
    patch({ status: "downloading", downloadedBytes: 0, totalBytes: null, error: null });
    try {
      let downloaded = 0;
      // CORE-D6: download only; the install runs after the drain, on the restart click.
      // L9-WP18 part 2b: downloaded and gated in Rust; the staged bytes are the ones installed.
      await downloadVerified(update, (e) => {
        if (e.event === "Started") {
          patch({ totalBytes: e.data?.contentLength ?? null });
        } else if (e.event === "Progress") {
          downloaded += e.data?.chunkLength ?? 0;
          setState((s) => ({ ...s, downloadedBytes: downloaded }));
        } else if (e.event === "Finished") {
          setState((s) => ({ ...s, status: "ready" }));
        }
      });
      staged.current = update;
      patch({ status: "ready" });
    } catch (e) {
      held.current = false;
      patch({ status: "error", error: e instanceof Error ? e.message : String(e) });
    }
  }, [patch]);

  const restart = useCallback(async () => {
    if (BRIDGE_MODE !== "tauri") return;
    // Only the handle that finished downloading is installed, and nothing is stopped without one.
    const update = staged.current;
    if (!update) {
      held.current = false;
      patch({ status: "error", error: "No downloaded update is waiting, so nothing was stopped or installed. Check for updates again." });
      return;
    }
    patch({ status: "installing", error: null });
    const { invoke } = await import("../bridge/tauri/invoke");
    const { relaunch } = await import("@tauri-apps/plugin-process");
    const r = await applyStagedUpdate({
      // Each sidecar may take its full stop grace; the drain gets three minutes.
      drain: () => invoke<DrainReport>("update_prepare", {}, 180_000),
      cancel: (installFailed?: boolean) => invoke<void>("update_prepare_cancel", { installFailed: installFailed ?? null }),
      beginInstall: () => invoke<void>("update_install_begin", {}),
      install: () => installStaged(update),
      relaunch,
    });
    if (!r.ok) {
      if (!r.keepStopped) {
        // The services were released; the next check starts over with a fresh download.
        held.current = false;
        staged.current = null;
      }
      patch({ status: r.keepStopped ? "installed" : "error", error: r.error });
    }
  }, [patch]);

  useEffect(() => {
    gatedRef.current = state.required;
  }, [state.required]);

  // 0.5.4: a required update cannot be dismissed.
  const dismiss = useCallback(() => setState((s) => (s.required ? s : { ...s, dismissed: true })), []);

  // 0.5.4: the kept, verified minimum applies from launch, network or not.
  useEffect(() => {
    if (BRIDGE_MODE !== "tauri") return;
    void import("../bridge/tauri/invoke")
      .then(({ invoke }) => invoke<PolicyVerdict>("update_policy_status", {}))
      .then((v) => setState((s) => withVerdict(s, v)))
      .catch(() => undefined);
  }, []);

  // 0.5.4: gated with no update in hand (feed unreachable): look again every few minutes.
  useEffect(() => {
    if (BRIDGE_MODE !== "tauri" || !state.required) return;
    if (state.status !== "uptodate" && state.status !== "error" && state.status !== "idle") return;
    const id = window.setTimeout(() => void check(), REQUIRED_RECHECK_MS);
    return () => window.clearTimeout(id);
  }, [state.required, state.status, check]);

  // A fresh page has no install in flight: release a hold an earlier page left (it reloaded
  // between the drain and the install or cancel). Nothing is restarted.
  useEffect(() => {
    if (BRIDGE_MODE !== "tauri") return;
    // #614 review (P3): an earlier page's drain must not hold the services for the session.
    // #617 review: once an install began Rust refuses this (INSTALL_HELD_CODE): the hold stays until
    // the app quits, and this page shows the installed state instead of offering a restart.
    void import("../bridge/tauri/invoke")
      .then(({ invoke }) => invoke<void>("update_prepare_cancel", {}))
      .catch((e: unknown) => {
        const m = msgOf(e);
        if (isInstallHeld(m)) patch({ status: "installed", error: "The update is installed. Please quit and reopen Citrate Core to finish it." });
      });
  }, [patch]);

  // Auto-check on mount + interval (Tauri only).
  useEffect(() => {
    if (BRIDGE_MODE !== "tauri") return;
    void check();
    const id = window.setInterval(() => void check(), UPDATE_CHECK_INTERVAL_MS);
    return () => window.clearInterval(id);
  }, [check]);

  // A critical or required update auto-starts the DOWNLOAD (never the restart).
  useEffect(() => {
    if (state.status === "available" && (state.critical || state.required)) void install();
  }, [state.status, state.critical, state.required, install]);

  // Settings › Updates reads this updater instead of starting a second one.
  useEffect(() => {
    publishAppUpdate({ state, check });
  }, [state, check]);
  useEffect(() => () => publishAppUpdate(null), []);

  return { state, check, install, restart, dismiss };
}
