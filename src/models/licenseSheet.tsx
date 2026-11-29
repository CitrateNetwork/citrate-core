// L5-WP04: the licence sheet of a catalog download. Pure over core's `model_catalog_preflight`
// (src-tauri/src/model_catalog.rs): the licence at the repo's commit, the single-use token when the
// member must accept it, the gated-repo note and the disk check. Nothing here invents a fact.
import type { DownloadPreflight } from "../bridge/lanes/l5";

export interface LicenseSheetView {
  title: string;
  licenseLine: string;
  /** The licence link, only when it is https (an author-controlled link is never trusted). */
  link: string | null;
  commitLine: string;
  gatedNote: string | null;
  diskError: string | null;
  canAccept: boolean;
}

/** Whether the Download press must show the sheet first: a licence to accept or too little disk. */
export function needsSheet(p: DownloadPreflight): boolean {
  return p.acceptToken != null || p.diskError != null;
}

export function licenseSheetView(p: DownloadPreflight): LicenseSheetView {
  const url = p.license.url;
  return {
    title: p.file.slice(p.file.lastIndexOf("/") + 1),
    licenseLine: `Licence: ${p.licenseKey}`,
    link: url && url.startsWith("https://") ? url : null,
    commitLine: `${p.repo} at commit ${p.commit.slice(0, 7)}`,
    gatedNote: p.gatedNote,
    diskError: p.diskError ? p.diskError.replace(/^DiskFull:\s*/, "") : null,
    canAccept: p.acceptToken != null && p.diskError == null,
  };
}

export function LicenseSheet({
  preflight,
  onAccept,
  onCancel,
  busy = false,
}: {
  preflight: DownloadPreflight;
  onAccept: () => void;
  onCancel: () => void;
  busy?: boolean;
}) {
  const v = licenseSheetView(preflight);
  return (
    <div className="surface" role="dialog" aria-label="Model licence" data-testid="license-sheet" style={{ padding: "12px 16px", display: "flex", flexDirection: "column", gap: 6, fontSize: 12 }}>
      <span style={{ fontWeight: 560 }}>{v.title}</span>
      <span className="mono" style={{ fontSize: 10.5, color: "var(--tx-3)" }}>{v.commitLine}</span>
      <span>
        {v.licenseLine}
        {v.link && (
          <>
            {" · "}
            <a href={v.link} target="_blank" rel="noreferrer noopener">
              Read the licence
            </a>
          </>
        )}
      </span>
      {v.gatedNote && <span style={{ color: "var(--tx-2)" }}>{v.gatedNote}</span>}
      {v.diskError && <span style={{ color: "var(--danger)" }}>{v.diskError}</span>}
      {preflight.acceptToken != null && (
        <span style={{ color: "var(--tx-2)" }}>
          Nothing downloads until you accept. Your acceptance is recorded for this repo at this commit only.
        </span>
      )}
      <div style={{ display: "flex", gap: 8, justifyContent: "flex-end" }}>
        <button className="btn btn-ghost btn-sm" onClick={onCancel}>
          Cancel
        </button>
        {v.canAccept && (
          <button className="btn btn-sm" data-testid="license-accept" disabled={busy} onClick={onAccept}>
            Accept and download
          </button>
        )}
      </div>
    </div>
  );
}
