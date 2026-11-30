// =====================================================================
// citrate-core — one media chip (0.6.0 L4-WP18c / WP19, AR-E7.1, F-16).
//
// A chip names the file's kind, its name and its size, and says what happens to it with the model
// (`mediaFit`: "will be sent to", "kept, <model> cannot hear audio", "capabilities not reported",
// never "not supported" for an unknown). An image shows a small thumbnail made from its sealed blob
// (a blob: URL, revoked when the chip goes). A preview that cannot be made is contained here: the
// chip keeps its text and says the preview is not available.
//
// Data source (Rule 7): the attachment from the sealed intake (`media_intake_put`, WP18); the
// thumbnail bytes from `media_intake_get` (injected as `load`); the label from L5's capabilities for
// the model (`mediaFit`, `caps` null until L5 reports them).
// =====================================================================
import { useEffect, useState } from "react";
import { keptByReference, type MediaAttachment, type MediaKind } from "./mediaIntake";
import { mediaFit, type CapsView, type SentAs } from "./mediaFit";

/** Images larger than this get no thumbnail (the chip still shows its kind, name and size). */
export const THUMB_MAX_BYTES = 16 * 1024 * 1024;

export const KIND_LABEL: Record<MediaKind, string> = {
  image: "Image",
  audio: "Audio",
  video: "Video",
  pdf: "PDF",
  text: "Text",
  code: "Code",
  archive: "Archive",
  other: "File",
};

const PREVIEW_FAILED = "preview not available";

/** A size in plain units: binary steps (1 KB = 1024 B, as file managers show it), one decimal above bytes. */
export function formatSize(n: number): string {
  if (!Number.isFinite(n) || n < 1024) return `${Math.max(0, Math.floor(n || 0))} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(1)} ${units[i]}`;
}

export interface MediaChipProps {
  a: MediaAttachment;
  /** The model the turn uses (or will use), as the chat header names it. */
  model: string;
  /** L5's capabilities for that model; null when not reported. */
  caps: CapsView | null;
  /** What L5 reports it sent for this attachment; absent before the send. */
  sentAs?: SentAs;
  /** Reads a sealed blob's bytes (`bridge.conversations.mediaGet`); no thumbnail without it. */
  load?: (blobId: string) => Promise<Uint8Array>;
  /** Shown as a remove button in the composer; absent in the transcript. */
  onRemove?: (a: MediaAttachment) => void;
}

function canPreview(a: MediaAttachment): boolean {
  return a.kind === "image" && a.blobId !== null && !a.intakeError && !keptByReference(a) && a.bytes <= THUMB_MAX_BYTES;
}

export function MediaChip({ a, model, caps, sentAs, load, onRemove }: MediaChipProps) {
  const fit = mediaFit(a, model, caps, sentAs);
  const [thumb, setThumb] = useState<string | null>(null);
  const [previewFailed, setPreviewFailed] = useState(false);
  const blobId = a.blobId;
  const wantsPreview = !!load && canPreview(a);

  useEffect(() => {
    if (!wantsPreview || !load || blobId === null) return;
    let url: string | null = null;
    let live = true;
    setPreviewFailed(false);
    load(blobId).then(
      (bytes) => {
        if (!live) return;
        const type = a.mime.startsWith("image/") ? a.mime : "";
        url = URL.createObjectURL(new Blob([bytes as BlobPart], { type }));
        setThumb(url);
      },
      () => {
        if (live) setPreviewFailed(true);
      },
    );
    return () => {
      live = false;
      if (url) URL.revokeObjectURL(url);
      setThumb(null);
    };
    // The blob id names the bytes; the mime only types the Blob, so it is not a dependency.
  }, [wantsPreview, blobId, load]);

  const byRef = keptByReference(a);
  const title = [a.name, previewFailed ? PREVIEW_FAILED : null].filter(Boolean).join(" · ");
  return (
    <span
      className="fl-chip media-chip"
      data-testid="media-chip"
      data-kind={a.kind}
      data-outcome={fit.outcome}
      title={title}
      style={{ display: "inline-flex", alignItems: "center", gap: 6, maxWidth: "100%" }}
    >
      {thumb && !previewFailed && (
        <img src={thumb} alt="" width={24} height={24} style={{ objectFit: "cover", borderRadius: 4, flexShrink: 0 }} onError={() => setPreviewFailed(true)} />
      )}
      <span style={{ color: "var(--tx-3)" }}>{KIND_LABEL[a.kind]}</span>
      <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", minWidth: 0 }}>{a.name}</span>
      <span style={{ color: "var(--tx-3)" }}>{formatSize(a.bytes)}</span>
      {byRef && <span style={{ color: "var(--tx-3)" }}>kept by reference, not copied</span>}
      <span data-testid="media-fit" className="media-fit" style={{ color: fit.outcome === "kept" ? "var(--tx-3)" : "var(--tx-2)" }}>
        {fit.label}
      </span>
      {onRemove && (
        <button type="button" className="btn btn-icon btn-ghost" aria-label={"Remove " + a.name} onClick={() => onRemove(a)} style={{ padding: "0 4px" }}>
          ×
        </button>
      )}
    </span>
  );
}
