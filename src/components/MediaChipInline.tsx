// =====================================================================
// citrate-core: images and video shown inline in the chat (0.6.2 L4-WP18i, owner 2026-12-15:
// "I need images and video to be rendered in the chat and stored locally").
//
// A message's media (a member's upload, or an image Hermes made, L5-WP08n) is shown under its chips:
// an image at once (up to INLINE_IMAGE_MAX), a video, or a larger image, when the member presses Play
// or Show, so a long video is not opened for every render. Pin keeps it from being removed to make
// room under the 5 GB media cap; Delete removes its sealed copy from this device.
//
// Data sources (Rule 7): the bytes come only from the sealed media store (`media_intake_get`); the
// pin state from its sealed record (`media_intake_pinned`), changed by `media_intake_pin`; Delete is
// `media_intake_delete`. Every src is a blob: URL made here from those bytes and revoked when the
// item goes. Nothing is ever loaded from a URL a model, a tool or a message supplied.
// =====================================================================
import { useEffect, useRef, useState } from "react";
import { bridge } from "../bridge";
import { formatSize } from "./MediaChip";
import { keptByReference, type MediaAttachment } from "./mediaIntake";

/** Images up to this size are shown at once; larger ones on a click. */
export const INLINE_IMAGE_MAX = 32 * 1024 * 1024;

export interface InlineMediaDeps {
  load(blobId: string): Promise<Uint8Array>;
  pinned(blobId: string): Promise<boolean>;
  pin(blobId: string, on: boolean): Promise<void>;
  del(blobId: string): Promise<void>;
}

const desktopDeps: InlineMediaDeps = {
  load: (id) => bridge.conversations.mediaGet(id),
  pinned: (id) => bridge.conversations.mediaPinned(id),
  pin: (id, on) => bridge.conversations.mediaPin(id, on),
  del: (id) => bridge.conversations.mediaDelete(id),
};

const reason = (e: unknown) => (e instanceof Error ? e.message : String(e)).replace(/\.$/, "");

/** The Blob type: the attachment's mime only when it is an image or video type matching its kind. */
function blobType(a: MediaAttachment): string {
  const want = a.kind === "video" ? "video/" : "image/";
  return a.mime.startsWith(want) ? a.mime : "";
}

type View =
  | { s: "idle" }
  | { s: "loading" }
  | { s: "shown"; url: string }
  | { s: "note"; text: string };

export function MediaInline({ a, deps = desktopDeps }: { a: MediaAttachment; deps?: InlineMediaDeps }) {
  const blobId = a.blobId;
  const usable = blobId !== null && !keptByReference(a) && !a.intakeError;
  const auto = a.kind === "image" && a.bytes <= INLINE_IMAGE_MAX;
  const [view, setView] = useState<View>({ s: "idle" });
  const [pinned, setPinned] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);
  const urlRef = useRef<string | null>(null);
  const live = useRef(true);

  const revoke = () => {
    if (urlRef.current) URL.revokeObjectURL(urlRef.current);
    urlRef.current = null;
  };

  const open = async () => {
    if (!usable || blobId === null) return;
    setView({ s: "loading" });
    try {
      const bytes = await deps.load(blobId);
      if (!live.current) return;
      revoke();
      const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: blobType(a) }));
      urlRef.current = url;
      setView({ s: "shown", url });
    } catch (e) {
      if (!live.current) return;
      const why = reason(e);
      setView({ s: "note", text: /not on this device/.test(why) ? "This media is no longer on this device." : `This media could not be opened (${why}).` });
    }
  };

  useEffect(() => {
    live.current = true;
    setView({ s: "idle" });
    setPinned(null);
    setError(null);
    if (usable && auto) void open();
    if (usable && blobId !== null) {
      deps.pinned(blobId).then(
        (p) => live.current && setPinned(p),
        () => live.current && setPinned(null),
      );
    }
    return () => {
      live.current = false;
      revoke();
    };
    // The blob id names the bytes; deps are stable per render tree.
  }, [blobId]);

  const togglePin = async () => {
    if (blobId === null) return;
    const next = !pinned;
    try {
      await deps.pin(blobId, next);
      setPinned(next);
      setError(null);
    } catch (e) {
      setError(`Pin did not change: ${reason(e)}.`);
    }
  };

  const remove = async () => {
    if (blobId === null) return;
    try {
      await deps.del(blobId);
      revoke();
      setView({ s: "note", text: "Deleted from this device." });
      setPinned(null);
      setError(null);
    } catch (e) {
      setError(`Not deleted: ${reason(e)}.`);
    }
  };

  const deleted = view.s === "note" && view.text === "Deleted from this device.";
  if (!usable) {
    return (
      <div data-testid="media-inline" data-kind={a.kind} style={{ marginTop: 6 }}>
        <span data-testid="media-inline-note" style={{ color: "var(--tx-3)", fontSize: 12.5 }}>
          This media is not kept on this device, so it cannot be shown here.
        </span>
      </div>
    );
  }
  return (
    <div data-testid="media-inline" data-kind={a.kind} style={{ marginTop: 6, maxWidth: "100%" }}>
      {view.s === "shown" && a.kind === "image" && (
        <img data-testid="media-inline-image" src={view.url} alt={a.name} style={{ display: "block", maxWidth: "100%", maxHeight: 420, borderRadius: 6, background: "var(--srf-1)" }} />
      )}
      {view.s === "shown" && a.kind === "video" && (
        <video data-testid="media-inline-video" src={view.url} controls preload="metadata" style={{ display: "block", maxWidth: "100%", maxHeight: 420, borderRadius: 6, background: "var(--srf-1)" }} />
      )}
      {view.s === "idle" && !auto && (
        <button type="button" className="btn btn-ghost" data-testid="media-inline-play" onClick={() => void open()}>
          {a.kind === "video" ? "Play video" : "Show image"} ({formatSize(a.bytes)})
        </button>
      )}
      {view.s === "loading" && <span style={{ color: "var(--tx-3)", fontSize: 12.5 }}>Opening {a.name}…</span>}
      {view.s === "note" && (
        <span data-testid="media-inline-note" style={{ color: "var(--tx-3)", fontSize: 12.5 }}>
          {view.text}
        </span>
      )}
      {usable && !deleted && (
        <span style={{ display: "inline-flex", gap: 6, marginTop: 4 }}>
          <button type="button" className="btn btn-ghost" data-testid="media-inline-pin" aria-label={(pinned ? "Unpin " : "Pin ") + a.name} title="Pinned media is never removed to stay under the 5 GB media limit" onClick={() => void togglePin()}>
            {pinned ? "Unpin" : "Pin"}
          </button>
          <button type="button" className="btn btn-ghost" data-testid="media-inline-delete" aria-label={"Delete " + a.name + " from this device"} onClick={() => void remove()}>
            Delete
          </button>
        </span>
      )}
      {error && (
        <span data-testid="media-inline-error" role="alert" style={{ display: "block", color: "var(--tx-2)", fontSize: 12.5 }}>
          {error}
        </span>
      )}
    </div>
  );
}

/** The images and videos of one message, inline (other kinds stay chips only). */
export function MediaInlineList({ media, deps }: { media: MediaAttachment[]; deps?: InlineMediaDeps }) {
  const shown = media.filter((a) => a.kind === "image" || a.kind === "video");
  if (shown.length === 0) return null;
  return (
    <div data-testid="msg-media-inline">
      {shown.map((a) => (
        <MediaInline key={a.id} a={a} deps={deps} />
      ))}
    </div>
  );
}
