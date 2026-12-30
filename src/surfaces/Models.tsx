// =====================================================================
// citrate-core — Models (CX-S1.6, lane s1)
//
// The model switcher: your locally-present models plus downloadable ones from Hugging Face and
// GitHub. Real data via bridge.modelsCatalog (S1.4 resolver + S1.5 download/select) folded through
// the models slice. Honest states throughout (Rule 1): empty when there is nothing, the real error
// text when a call fails, and never a fabricated catalog. Grandma-proof: plain words, one action
// per row, one thing downloading at a time.
// =====================================================================
import { useEffect, useState } from "react";
import { SurfaceProps } from "./shared";
import {
  modelsSlice,
  refreshLocalModels,
  searchModels,
  downloadModel,
  selectModel,
  deleteControl,
  deleteLocalModel,
  inspectRepo,
  preflightDownload,
  acceptLicense,
  type DeleteControl,
  type ModelSourceId,
} from "../shell/slices/models";
import { ModalDialog } from "../shell/ModalDialog";
import { tierSlice, isRecommendedModel } from "../shell/slices/tier";
import type { ModelDescriptor, TierId } from "../bridge/domains";
import { LocalModelControls } from "../onboarding/LocalModelControls";
import { LOCAL_MODELS, gb } from "../shell/localModels";
import { LocalVision } from "../models/localVision";
import { catalogHitDetail, humanBytes, inspectionView, latestRequest, localFileName, type InspectionView } from "../models/inspect";
import { LicenseSheet, licenseSheetView, needsSheet } from "../models/licenseSheet";
import type { DownloadPreflight } from "../bridge/lanes/l5";
import { ModelBadges, capsStore } from "../models/capabilityBadges";
import { useLocalRuntime } from "../models/localRuntime";

/** SETUP-BADGE-066: the pinned approval sheet's id (the waiting row's button points at it). */
export const APPROVAL_ID = "models-approval";
export const AWAITING_LABEL = "Awaiting your approval";
/** The sheet has nothing to approve (too little disk): the row points at the reason instead. */
export const CANNOT_START_LABEL = "See why above";

function prefersReducedMotion(): boolean {
  try {
    return typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

const SOURCE_LABEL: Record<ModelSourceId, string> = {
  hf: "Hugging Face",
  github: "GitHub",
};

// #64 — discoverability: clickable starter searches so the boxes aren't a blank prompt.
// These are SEARCH TERMS (they run the real HF search), not asserted repos — so nothing is
// fabricated (Rule 1). GitHub needs an exact `owner/repo`, so it has no curated chips (we
// won't suggest a slug that might not exist).
const SEARCH_SUGGESTIONS: Record<ModelSourceId, string[]> = {
  hf: ["gemma gguf", "Qwen2.5 gguf", "Llama-3.1 gguf", "Phi-3 gguf", "Mistral gguf", "TheBloke"],
  github: [],
};

/** Settings › Models: the recommended local model (the onboarding download), always available here
 *  with its real state: not downloaded, downloading with progress, paused, verifying, or ready. */
export function LocalModelCard({ store, s }: SurfaceProps) {
  const chosen = LOCAL_MODELS[s.modelChoice];
  const total = s.modelTotalBytes > 0 ? s.modelTotalBytes : chosen.sizeBytes;
  const pct = total > 0 ? Math.min(100, Math.floor((s.modelDownloadedBytes / total) * 100)) : 0;
  const stateText =
    s.modelState === "ready"
      ? "File verified"
      : s.modelState === "downloading"
        ? `Downloading ${pct}%`
        : s.modelState === "paused"
          ? `Paused at ${pct}%`
          : s.modelState === "verifying"
            ? "Verifying"
            : s.modelState === "error"
              ? "Download stopped"
              : "Not downloaded";
  return (
    <section className="surface" data-testid="models-local-model" style={{ padding: "16px 18px", display: "flex", flexDirection: "column", gap: 12 }}>
      <div style={{ display: "flex", alignItems: "baseline", gap: 12 }}>
        <span style={{ fontSize: 13, fontWeight: 520 }}>Local model</span>
        <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
          {chosen.label} · {chosen.quant} · {gb(chosen.sizeBytes)} GB
        </span>
        <a className="mono" style={{ fontSize: 10.5 }} href={chosen.license.url} target="_blank" rel="noreferrer noopener" data-testid="models-local-model-license">
          {chosen.license.spdx}
        </a>
        <span className="eyebrow" style={{ marginLeft: "auto" }} data-testid="models-local-model-state">
          {stateText}
        </span>
      </div>
      {s.modelState === "ready" ? (
        <>
          <span style={{ fontSize: 12.5, color: "var(--tx-2)" }}>Verified against its pinned SHA-256. The download is complete.</span>
          {/* L5-WP07: the model's pinned vision projector (core reports it; nothing until it does). */}
          <LocalVision modelKey={s.modelChoice} />
        </>
      ) : (
        <LocalModelControls store={store} s={s} offerSkip={false} />
      )}
    </section>
  );
}

export function Models({ store, s }: SurfaceProps) {
  const st = modelsSlice.use();
  // Before the first manual switch, Core serves the verified onboarding choice.
  const activeId = st.activeId ?? (s.modelState === "ready"
    ? st.local.find((m) => m.file === LOCAL_MODELS[s.modelChoice].file)?.id ?? null
    : null);
  const runtime = useLocalRuntime(st.selectingId ? null : activeId);
  // HUP-S1.6 — the tier in effect (probed at onboarding); labels matching models, never downloads.
  const tier = tierSlice.use().report;
  const [source, setSource] = useState<ModelSourceId>("hf");
  const [query, setQuery] = useState("");
  // The model the member asked to delete, waiting for their confirmation.
  const [confirming, setConfirming] = useState<ModelDescriptor | null>(null);

  const confirmDelete = async (m: ModelDescriptor) => {
    const out = await deleteLocalModel(m.file);
    setConfirming(null);
    if (!out) return; // the reason is on the error banner
    // The chat router's pick pointed at it: let it fall back to what is available.
    if (store.state.activeModelId === m.id || store.state.activeModelId === `local:${out.file}`) {
      store.setState({ activeModelId: null });
      store.save();
    }
    store.toast(`Deleted ${out.file}. Freed ${humanBytes(out.freedBytes)}.`);
  };

  // Load the locally-present models once on mount (honest-empty on a sim/unwired bridge).
  useEffect(() => {
    void refreshLocalModels();
  }, []);

  const installedFiles = new Set(st.local.map((m) => m.file));

  // L5-WP06b: what each installed model can do is read again when the installed set or the model
  // in use changes (a download, a delete, a switch).
  const installedKey = st.local.map((m) => m.id).join("\n");
  useEffect(() => {
    void capsStore.refresh();
  }, [installedKey, activeId]);

  // L5-WP03: one repo's inspection (files, roles, licence, warnings) under the results.
  const [inspection, setInspection] = useState<{ repo: string; view?: InspectionView; error?: string } | null>(null);
  // Only the latest request's answer is shown; Close drops a pending one.
  const [gate] = useState(latestRequest);
  const showDetails = async (repo: string, revision?: string) => {
    const t = gate.begin();
    setInspection({ repo });
    try {
      const view = inspectionView(await inspectRepo(repo, revision));
      if (gate.isCurrent(t)) setInspection({ repo, view });
    } catch (e) {
      if (gate.isCurrent(t)) setInspection({ repo, error: e instanceof Error ? e.message : String(e) });
    }
  };

  // L5-WP04: Download (and Resume) first asks core what the download needs; a licence to accept or
  // too little disk opens the sheet, and nothing downloads until the member accepts.
  // SETUP-BADGE-066: the sheet is pinned at the top of the page and focused, and the row reads
  // "Checking" while core answers, then "Awaiting your approval" (pressing it returns to the sheet).
  const [sheet, setSheet] = useState<DownloadPreflight | null>(null);
  const [accepting, setAccepting] = useState(false);
  const [checkingId, setCheckingId] = useState<string | null>(null);
  const showApproval = () => {
    const el = document.getElementById(APPROVAL_ID);
    if (!el) return;
    if (typeof el.scrollIntoView === "function") el.scrollIntoView({ block: "start", behavior: prefersReducedMotion() ? "auto" : "smooth" });
    el.focus();
  };
  // A newly opened sheet is brought into view at once, so Download never looks like it did nothing.
  const sheetKey = sheet ? sheet.id + ":" + (sheet.sheetId ?? "") : "";
  useEffect(() => {
    if (sheetKey) showApproval();
  }, [sheetKey]);
  const startDownload = async (id: string) => {
    if (sheet?.id === id) return showApproval();
    setCheckingId(id);
    const p = await preflightDownload(id);
    setCheckingId(null);
    if (!p) return; // the reason is on the error banner
    if (needsSheet(p)) setSheet(p);
    else void downloadModel(p.id);
  };
  /** The row button's label and state for a download that may be checking or waiting. */
  const pending = (id: string): { label: string; waiting: boolean } | null =>
    sheet?.id === id
      ? { label: licenseSheetView(sheet).canAccept ? AWAITING_LABEL : CANNOT_START_LABEL, waiting: true }
      : checkingId === id
        ? { label: "Checking…", waiting: false }
        : null;
  // One approval at a time: other downloads wait while a sheet is open or a preflight runs.
  const approvalBusy = sheet != null || checkingId != null;
  const acceptSheet = async (p: DownloadPreflight) => {
    if (p.sheetId == null) return;
    setAccepting(true);
    const ok = await acceptLicense(p.repo, p.commit, p.licenseKey, p.sheetId);
    setAccepting(false);
    setSheet(null);
    if (ok) void downloadModel(p.id);
  };

  const runSearch = () => {
    if (query.trim() === "") return store.toast("Type what you are looking for first");
    void searchModels(source, query);
  };

  return (
    <div style={{ padding: "20px 26px 24px", display: "flex", flexDirection: "column", gap: 18, maxWidth: 820 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 18 }}>
        <span style={{ fontFamily: "var(--font-display)", fontWeight: 420, fontSize: 24 }}>Models</span>
        <span className="mono" style={{ marginLeft: "auto", fontSize: 10, letterSpacing: ".06em", color: "var(--tx-3)" }}>
          the local model powers chat and your agent
        </span>
      </div>

      {/* SETUP-BADGE-066: a download waiting for the member's approval is answered here, at the
          top, pinned while the page scrolls; the row's button reads "Awaiting your approval". */}
      {sheet && (
        <div data-testid="models-approval-top" style={{ position: "sticky", top: 0, zIndex: 30, background: "var(--srf-0)", paddingBottom: 2 }}>
          <LicenseSheet id={APPROVAL_ID} preflight={sheet} busy={accepting} onAccept={() => void acceptSheet(sheet)} onCancel={() => setSheet(null)} />
        </div>
      )}

      {st.error && (
        <div
          className="surface"
          role="alert"
          style={{ padding: "12px 16px", fontSize: 12.5, color: "var(--danger)", lineHeight: 1.5 }}
        >
          {st.error}
        </div>
      )}

      {/* ---- active model ---- */}
      {(() => {
        const active = st.local.find((m) => m.id === activeId) ?? null;
        return (
          <div className="surface" style={{ padding: "16px 18px", display: "flex", alignItems: "center", gap: 14 }}>
            <span style={{ width: 10, height: 10, borderRadius: 999, background: active && runtime.ready ? "var(--ok)" : "var(--tx-3)", flexShrink: 0 }}></span>
            <span style={{ flex: 1, minWidth: 0 }}>
              <span className="mono" style={{ display: "block", fontSize: 13, fontWeight: 500 }}>{active ? active.file : "No active model selected"}</span>
              <span className="mono" style={{ display: "block", fontSize: 10.5, color: "var(--tx-3)", marginTop: 2 }}>
                {active ? `${active.repo || active.source} · ${humanBytes(active.sizeBytes)}` : "pick a model below to power chat and your agent"}
              </span>
              {active && runtime.detail && <span role="status" style={{ display: "block", overflowWrap: "anywhere" }}>{runtime.detail}</span>}
            </span>
            <span className="eyebrow">{st.selectingId ? "Switching" : active ? runtime.label : "idle"}</span>
          </div>
        );
      })()}

      <LocalModelCard store={store} s={s} />

      {/* ---- your models ---- */}
      <section style={{ display: "flex", flexDirection: "column", gap: 8 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          <span style={{ fontSize: 13, fontWeight: 520 }}>On this machine</span>
          {st.localError !== null && (
            <span
              className="mono"
              data-testid="models-local-read-failed"
              title={"model_catalog_local: " + st.localError}
              style={{ fontSize: 9, letterSpacing: ".1em", textTransform: "uppercase", padding: "2px 8px", borderRadius: 999, border: "1px solid var(--warn)", color: "var(--warn)", background: "var(--warn-bg)" }}
            >
              read failed
            </span>
          )}
        </div>
        <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
          {st.local.length === 0 ? (
            st.localError !== null ? (
              <div role="alert" data-testid="models-local-error" style={{ padding: "18px", fontSize: 12.5, color: "var(--tx-2)", lineHeight: 1.6 }}>
                Read failed: {st.localError}. The models on this machine could not be listed (model_catalog_local), so none are shown. You can still search and download below.
              </div>
            ) : (
              <div style={{ padding: "18px", fontSize: 12.5, color: "var(--tx-3)", lineHeight: 1.6 }}>
                No models installed yet. Search below and download one to run it on this machine.
              </div>
            )
          ) : (
            st.local.map((m) => (
              <ModelRow
                key={m.id}
                model={m}
                capsId={m.id}
                active={activeId === m.id && runtime.ready}
                recommendedTier={isRecommendedModel(m.file, tier) ? (tier?.effective ?? null) : null}
                busy={st.selectingId === m.id}
                actionLabel={st.selectingId === m.id ? "Switching…" : activeId !== m.id ? "Use" : runtime.retry ? "Retry" : runtime.label}
                actionDisabled={(activeId === m.id && !runtime.retry) || st.selectingId != null}
                onAction={() => void selectModel(m.id)}
                deleteCtl={deleteControl(st, m.file)}
                deleting={st.deletingFile === m.file}
                onDelete={() => setConfirming(m)}
              />
            ))
          )}
        </div>
      </section>

      {/* ---- interrupted downloads (HUP-S0.3: survive an app restart) ---- */}
      {st.partials.length > 0 && (
        <section style={{ display: "flex", flexDirection: "column", gap: 8 }}>
          <span style={{ fontSize: 13, fontWeight: 520 }}>Interrupted downloads</span>
          <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
            {st.partials.map((p) => {
              const running = st.downloadingId === p.id;
              const pct = running && st.downloadPct != null ? st.downloadPct : p.pct;
              const wait = pending(p.id);
              return (
                <div key={p.id} style={{ display: "flex", alignItems: "center", gap: 12, padding: "12px 16px" }}>
                  <span style={{ flex: 1, minWidth: 0 }}>
                    <span className="mono" style={{ display: "block", fontSize: 12.5 }}>{p.file}</span>
                    <span className="mono" style={{ display: "block", fontSize: 10.5, color: "var(--tx-3)", marginTop: 2 }}>
                      {humanBytes(p.downloadedBytes)} of {humanBytes(p.totalBytes)} · {pct}%
                    </span>
                  </span>
                  <button
                    className="btn btn-sm"
                    disabled={wait?.waiting ? false : st.downloadingId != null || approvalBusy}
                    aria-controls={wait?.waiting ? APPROVAL_ID : undefined}
                    onClick={() => void startDownload(p.id)}
                  >
                    {wait ? wait.label : running ? `Resuming… ${pct}%` : "Resume"}
                  </button>
                </div>
              );
            })}
          </div>
        </section>
      )}

      {/* ---- add a model ---- */}
      <section style={{ display: "flex", flexDirection: "column", gap: 8 }}>
        <div style={{ fontSize: 13, fontWeight: 520 }}>Add a model</div>
        <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
          {(["hf", "github"] as const).map((sid) => (
            <button
              key={sid}
              className={source === sid ? "btn btn-sm" : "btn btn-ghost btn-sm"}
              onClick={() => setSource(sid)}
            >
              {SOURCE_LABEL[sid]}
            </button>
          ))}
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") runSearch();
            }}
            placeholder={source === "github" ? "owner/repo (e.g. TheBloke/Llama-2-7B-GGUF)" : "search models (e.g. gemma gguf)"}
            aria-label="model search"
            list={source === "hf" ? "model-search-suggestions" : undefined}
            style={{ flex: 1, minWidth: 220, padding: "7px 10px", fontSize: 12.5 }}
          />
          {source === "hf" && (
            <datalist id="model-search-suggestions">
              {SEARCH_SUGGESTIONS.hf.map((s) => (
                <option key={s} value={s} />
              ))}
            </datalist>
          )}
          <button className="btn btn-sm" onClick={runSearch} disabled={st.searching}>
            {st.searching ? "Searching…" : "Search"}
          </button>
        </div>

        {/* #64 — starter search chips (HF): one click sets the query + runs the real search. */}
        {SEARCH_SUGGESTIONS[source].length > 0 && st.results.length === 0 && !st.searching && (
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
            <span className="mono" style={{ fontSize: 10, letterSpacing: ".06em", color: "var(--tx-3)" }}>try</span>
            {SEARCH_SUGGESTIONS[source].map((sug) => (
              <button key={sug} className="btn btn-ghost btn-sm" onClick={() => { setQuery(sug); void searchModels(source, sug); }}>
                {sug}
              </button>
            ))}
          </div>
        )}

        <div className="surface" style={{ display: "flex", flexDirection: "column" }}>
          {st.results.length === 0 ? (
            <div style={{ padding: "18px", fontSize: 12.5, color: "var(--tx-3)", lineHeight: 1.6 }}>
              {st.searching
                ? "Searching…"
                : "Results appear here. Only models we can verify (a published checksum) are shown."}
            </div>
          ) : (
            st.results.map((m) => {
              const installed = installedFiles.has(localFileName(m.file));
              const downloading = st.downloadingId === m.id;
              const wait = installed ? null : pending(m.id);
              return (
                <ModelRow
                  key={m.id}
                  model={m}
                  active={false}
                  busy={downloading || (wait != null && !wait.waiting)}
                  actionLabel={
                    installed
                      ? "Installed"
                      : wait
                        ? wait.label
                        : downloading
                          ? st.downloadPct != null
                            ? `Downloading… ${st.downloadPct}%`
                            : "Downloading…"
                          : "Download"
                  }
                  actionDisabled={wait?.waiting ? false : installed || downloading || st.downloadingId != null || approvalBusy}
                  actionControls={wait?.waiting ? APPROVAL_ID : undefined}
                  onAction={() => void startDownload(m.id)}
                  detail={catalogHitDetail(m)}
                  onDetails={m.source === "hf" ? () => void showDetails(m.repo, m.revision) : undefined}
                />
              );
            })
          )}
        </div>
        {inspection && (
          <div className="surface" aria-live="polite" style={{ padding: "12px 16px", display: "flex", flexDirection: "column", gap: 6, fontSize: 12 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span style={{ fontWeight: 560 }}>{inspection.view?.title ?? inspection.repo}</span>
              {inspection.view && <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>{inspection.view.commitLine}</span>}
              <button className="btn btn-ghost btn-sm" style={{ marginLeft: "auto" }} onClick={() => { gate.cancel(); setInspection(null); }}>Close</button>
            </div>
            {!inspection.view && !inspection.error && <span style={{ color: "var(--tx-3)" }}>Reading the repo…</span>}
            {inspection.error && <span style={{ color: "var(--danger)" }}>{inspection.error}</span>}
            {inspection.view && (
              <>
                <span>{inspection.view.licenseLine}</span>
                {inspection.view.warnings.map((w) => (
                  <span key={w} style={{ color: "var(--warn, var(--tx-2))" }}>{w}</span>
                ))}
                {inspection.view.rows.map((r) => (
                  <span key={r.path} className="mono" style={{ fontSize: 10.5, color: "var(--tx-2)", wordBreak: "break-all" }}>
                    {r.path} · {r.role} · {r.size}{r.quant ? ` · ${r.quant}` : ""}
                  </span>
                ))}
              </>
            )}
          </div>
        )}
        <div style={{ fontSize: 10.5, color: "var(--tx-3)", lineHeight: 1.5 }}>
          Downloads verify against the source's published checksum before they can be used — a file
          that does not match is discarded, never run.
        </div>
      </section>

      {confirming && (
        <ModalDialog
          register="instrument"
          zIndex={58}
          labelledBy="model-delete-title"
          describedBy="model-delete-body"
          onEscape={st.deletingFile ? undefined : () => setConfirming(null)}
          focusKey={"model-delete:" + confirming.file}
          panelStyle={{ width: 440, maxWidth: "100%", background: "var(--srf-0, #fff)", borderRadius: 12, padding: "20px 22px", display: "flex", flexDirection: "column", gap: 12 }}
        >
          <span id="model-delete-title" style={{ fontSize: 15, fontWeight: 560 }}>Delete this model?</span>
          <div id="model-delete-body" style={{ fontSize: 12.5, lineHeight: 1.55, color: "var(--tx-2)" }}>
            <span className="mono" style={{ display: "block", fontSize: 12.5, color: "var(--tx-1)", wordBreak: "break-all" }}>{confirming.file}</span>
            <span className="mono" style={{ display: "block", fontSize: 11, color: "var(--tx-3)", marginTop: 2 }}>{humanBytes(confirming.sizeBytes)} on this machine</span>
            <span style={{ display: "block", marginTop: 8 }}>
              It is removed from this machine and the space is freed. You can download it again later.
            </span>
          </div>
          <div style={{ display: "flex", gap: 8, justifyContent: "flex-end" }}>
            <button className="btn btn-ghost btn-sm" data-autofocus disabled={!!st.deletingFile} onClick={() => setConfirming(null)}>
              Cancel
            </button>
            <button
              className="btn btn-sm"
              style={{ background: "var(--danger)", borderColor: "var(--danger)", color: "var(--on-danger)" }}
              disabled={!!st.deletingFile}
              aria-busy={st.deletingFile === confirming.file}
              onClick={() => void confirmDelete(confirming)}
            >
              {st.deletingFile === confirming.file ? "Deleting…" : `Delete ${humanBytes(confirming.sizeBytes)}`}
            </button>
          </div>
        </ModalDialog>
      )}
    </div>
  );
}

function ModelRow({
  model,
  active,
  recommendedTier = null,
  busy,
  actionLabel,
  actionDisabled,
  onAction,
  deleteCtl,
  deleting = false,
  onDelete,
  detail = null,
  onDetails,
  capsId,
  actionControls,
}: {
  model: ModelDescriptor;
  /** L5-WP06b: installed models only: core's capability id, for the badges. */
  capsId?: string;
  active: boolean;
  /** HUP-S1.6 — set when this model matches the machine's tier in effect. */
  recommendedTier?: TierId | null;
  busy: boolean;
  actionLabel: string;
  actionDisabled: boolean;
  onAction: () => void;
  /** Downloaded models only: the Delete control (core decides; hidden for search results). */
  deleteCtl?: DeleteControl;
  deleting?: boolean;
  onDelete?: () => void;
  /** L5-WP03: search results only: the commit the hit is pinned to and its companions. */
  detail?: string | null;
  /** L5-WP03: search results only: open the repo's inspection. */
  onDetails?: () => void;
  /** SETUP-BADGE-066: the id of the approval sheet this button returns to, while it waits. */
  actionControls?: string;
}) {
  return (
    <div
      style={{
        display: "flex",
        alignItems: "center",
        gap: 12,
        padding: "12px 16px",
        borderTop: "1px solid var(--ln, rgba(0,0,0,0.06))",
      }}
    >
      <div style={{ display: "flex", flexDirection: "column", gap: 2, minWidth: 0, flex: 1 }}>
        <span style={{ fontSize: 12.5, fontWeight: 500, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
          {model.file}
        </span>
        <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>
          {model.repo || model.source} · {humanBytes(model.sizeBytes)}
          {active ? " · active" : ""}
          {recommendedTier ? ` · recommended for this machine (${recommendedTier})` : ""}
        </span>
        {detail && (
          <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)", wordBreak: "break-all" }}>
            {detail}
          </span>
        )}
        {capsId && <ModelBadges id={capsId} needs />}
      </div>
      {onDetails && (
        <button className="btn btn-ghost btn-sm" onClick={onDetails}>
          Details
        </button>
      )}
      <button
        className={active ? "btn btn-ghost btn-sm" : "btn btn-sm"}
        onClick={onAction}
        disabled={actionDisabled}
        aria-busy={busy}
        aria-controls={actionControls}
        style={actionDisabled ? { opacity: 0.55 } : undefined}
      >
        {actionLabel}
      </button>
      {deleteCtl?.show && onDelete && (
        // The reason sits on a wrapper: a disabled button gets no hover, so its own title never shows.
        <span title={deleteCtl.reason ?? `Delete ${model.file} from this machine`} style={{ display: "inline-flex" }}>
        <button
          className="btn btn-ghost btn-sm"
          onClick={onDelete}
          disabled={deleteCtl.disabled}
          aria-label={`Delete ${model.file}`}
          aria-busy={deleting}
          style={deleteCtl.disabled ? { opacity: 0.55 } : { color: "var(--danger)" }}
        >
          {deleting ? "Deleting…" : "Delete"}
        </button>
        </span>
      )}
    </div>
  );
}
