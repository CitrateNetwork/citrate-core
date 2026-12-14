// L5-WP07 part c: "Add image understanding" on the Local model card. The selected local model's
// pinned vision projector (Gemma 4 E4B / E2B only) downloads through core's pinned, resumable,
// sha-verified model path, and a running llama-server restarts with it.
//
// Data source (Rule 7): bridge.media.companionStatus / companionDownload, i.e. core's
// model_companion_status / model_companion_download (src-tauri/src/lanes/l5/model_companion.rs):
// the pinned projector constants, the projector folder's verify record and the running server's
// --mmproj. The row shows only what core reported; with no answer it shows nothing.
//
// Images do not reach the local model from chat yet (L1-REQ-1, multimodal content parts through
// the model proxy), so the row says chat stays text only.
import { useEffect, useState, type ReactElement } from "react";
import { bridge } from "../bridge";
import type { CompanionStatus } from "../bridge/lanes/l5";

/** What the row says until images reach chat (L1-REQ-1). */
export const TEXT_ONLY_NOTE = "Chat sends text only in this build, so images are not sent to the local model yet.";

/** A projector size as the button shows it (decimal MB, as the model sizes are shown in GB). */
export function visionSizeLabel(bytes: number): string {
  return `${Math.round(bytes / 1_000_000)} MB`;
}

export interface LocalVisionRowProps {
  /** Core's answer; null while not read (or when it could not be read). */
  status: CompanionStatus | null;
  busy: boolean;
  error: string | null;
  onAdd: () => void;
}

/** The row itself (pure: renders `status` as core reported it). */
export function LocalVisionRow({ status, busy, error, onAdd }: LocalVisionRowProps) {
  if (!status || status.file == null || status.sizeBytes == null) return null;
  const line = (text: string) => <span style={{ fontSize: 12.5, color: "var(--tx-2)" }}>{text}</span>;
  let body: ReactElement;
  if (status.verified && status.inUse) {
    body = line("Image understanding is on for this model.");
  } else if (status.verified) {
    body = line("Image understanding is downloaded and verified. It loads the next time the local model starts.");
  } else {
    body = (
      <button type="button" className="btn" disabled={busy} onClick={onAdd} data-testid="models-local-vision-add">
        {busy ? "Downloading image understanding…" : `Add image understanding (${visionSizeLabel(status.sizeBytes)})`}
      </button>
    );
  }
  return (
    <div data-testid="models-local-vision" style={{ display: "flex", flexDirection: "column", gap: 6 }}>
      {body}
      {error && (
        <span role="alert" style={{ fontSize: 12, color: "var(--danger, var(--tx-2))" }}>
          {error}
        </span>
      )}
      <span style={{ fontSize: 11.5, color: "var(--tx-3)" }}>{TEXT_ONLY_NOTE}</span>
    </div>
  );
}

function reason(e: unknown): string {
  if (e instanceof Error && e.message.trim()) return e.message;
  if (typeof e === "string" && e.trim()) return e;
  return "Image understanding could not be added";
}

/** The row wired to core: reads the status once the local model is ready (and again when the
 *  selected model changes), and downloads on Add. */
export function LocalVision({ modelKey }: { modelKey: string }) {
  const [status, setStatus] = useState<CompanionStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    bridge.media
      .companionStatus()
      .then((s) => live && setStatus(s))
      // No answer (web preview, or core could not read it): show nothing rather than a guess.
      .catch(() => live && setStatus(null));
    return () => {
      live = false;
    };
  }, [modelKey]);
  const onAdd = () => {
    setBusy(true);
    setError(null);
    bridge.media
      .companionDownload()
      .then((s) => setStatus(s))
      .catch((e) => setError(reason(e)))
      .finally(() => setBusy(false));
  };
  return <LocalVisionRow status={status} busy={busy} error={error} onAdd={onAdd} />;
}
