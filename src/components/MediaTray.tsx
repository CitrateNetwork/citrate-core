// =====================================================================
// citrate-core — the composer's media tray and its intake (0.6.0 L4-WP18c, AR-E7.1, F-16).
//
// Files reach a message three ways: the "Add files" picker (the OS dialog, by path), a drop on the
// desktop window (the webview's drag-drop event, by path) and a paste into the message box (bytes).
// Each becomes a chip through `intakeFiles` (WP18b): none is refused for its type, and a file that
// could not be kept is still a chip with the reason. Nothing is sent from here: the composer takes
// the chips with `take()` when it sends.
//
// Data source (Rule 7): the OS file picker (opened from Rust, `media_pick`), the webview drag-drop
// event (`@tauri-apps/api/webview`, real file paths) and the clipboard's files; every chip's blob
// id, sha256 and size come from the sealed store (`bridge.conversations.mediaPut`,
// `media_intake_put`). Removing a chip before the send deletes its blob (`media_intake_delete`).
// =====================================================================
import { useCallback, useEffect, useRef, useState, type ClipboardEvent as ReactClipboardEvent } from "react";
import { bridge } from "../bridge";
import { isUnavailable } from "../bridge/types";
import { intakeFiles, type IntakeFile, type MediaAttachment, type MediaPut } from "./mediaIntake";
import { MediaChip } from "./MediaChip";
import type { CapsView } from "./mediaFit";

/** What the drop zone says (and the screen reader hears) while files are dragged over the window. */
export const DROP_PROMPT = "Drop files to add them to this message";

/** The webview's drag-drop event, reduced to what the tray reads. */
export type DropEvent = { type: "enter" | "over" | "leave" } | { type: "drop"; paths: string[] };

export interface MediaIntakeDeps {
  put: MediaPut;
  del: (blobId: string) => Promise<void>;
  /** Opens the OS picker; the chosen paths, or none when cancelled. */
  pick: () => Promise<string[]>;
  /** Listens for drags on the desktop window; resolves to the unlisten call. */
  subscribeDrop: (fn: (e: DropEvent) => void) => Promise<() => void>;
}

/** The sim says why it keeps no media; a chip shows that reason, not the bridge's wording. */
function reasonOf(e: unknown): unknown {
  if (isUnavailable(e)) {
    const m = (e as Error).message;
    const sep = ": "; // Unavailable's "... unavailable in this build <sep> <detail>"
    const i = m.indexOf(sep);
    return new Error(i >= 0 ? m.slice(i + sep.length) : m);
  }
  return e;
}

const desktopDeps: MediaIntakeDeps = {
  put: (name, mime, path, bytes) => bridge.conversations.mediaPut(name, mime, path, bytes),
  del: (blobId) => bridge.conversations.mediaDelete(blobId),
  async pick() {
    if (bridge.mode !== "tauri") return [];
    // L4-WP18e: Rust opens the picker and records the chosen paths; media_intake_put reads only a
    // path recorded that way (or from a window drop), so the webview never builds one itself.
    return bridge.conversations.mediaPick();
  },
  async subscribeDrop(fn) {
    // The browser preview has no desktop drag-drop (and a DOM drop carries no path).
    if (bridge.mode !== "tauri") return () => {};
    const { getCurrentWebview } = await import("@tauri-apps/api/webview");
    return getCurrentWebview().onDragDropEvent((event) => {
      const p = event.payload;
      if (p.type === "drop") fn({ type: "drop", paths: p.paths });
      else fn({ type: p.type });
    });
  },
};

/** The last part of a path, either separator. */
function baseName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : path;
}

/** A picked or dropped path: Rust reads it, the webview never does. */
function pathFile(path: string): IntakeFile {
  return {
    name: baseName(path),
    type: "",
    size: 0,
    path,
    read: () => Promise.reject(new Error("a picked file is read by the sealed store, not here")),
  };
}

/** A pasted file: its bytes are read here and sealed by the store. */
function clipFile(f: File): IntakeFile {
  return { name: f.name || "pasted file", type: f.type, size: f.size, read: () => readBytes(f) };
}

/** A Blob's bytes (`arrayBuffer`, or FileReader where a webview lacks it). */
function readBytes(f: Blob): Promise<Uint8Array> {
  if (typeof f.arrayBuffer === "function") return f.arrayBuffer().then((b) => new Uint8Array(b));
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(new Uint8Array(r.result as ArrayBuffer));
    r.onerror = () => reject(r.error ?? new Error("the pasted file could not be read"));
    r.readAsArrayBuffer(f);
  });
}

export function useMediaIntake(deps: MediaIntakeDeps = desktopDeps) {
  const [items, setItems] = useState<MediaAttachment[]>([]);
  const [busy, setBusy] = useState(0);
  const [dragging, setDragging] = useState(false);
  // L4-WP18i: media the store removed to stay under the 5 GB cap while files were added.
  const [evicted, setEvicted] = useState(0);
  const itemsRef = useRef<MediaAttachment[]>([]);
  itemsRef.current = items;
  const depsRef = useRef(deps);
  depsRef.current = deps;

  const addFiles = useCallback(async (files: IntakeFile[], source: MediaAttachment["source"]) => {
    if (files.length === 0) return;
    setBusy((b) => b + files.length);
    try {
      const put: MediaPut = (name, mime, path, bytes) =>
        depsRef.current.put(name, mime, path, bytes).then(
          (r) => {
            if (r.evicted && r.evicted.length > 0) setEvicted((n) => n + (r.evicted?.length ?? 0));
            return r;
          },
          (e: unknown) => Promise.reject(reasonOf(e)),
        );
      const chips = await intakeFiles(files, source, put);
      setItems((cur) => cur.concat(chips));
    } finally {
      setBusy((b) => b - files.length);
    }
  }, []);

  const addPaths = useCallback((paths: string[], source: MediaAttachment["source"]) => addFiles(paths.map(pathFile), source), [addFiles]);

  const pickFiles = useCallback(async () => {
    let paths: string[] = [];
    try {
      paths = await depsRef.current.pick();
    } catch {
      // The dialog could not open; nothing was chosen.
      return;
    }
    await addPaths(paths, "picker");
  }, [addPaths]);

  const onPaste = useCallback(
    (e: ReactClipboardEvent<HTMLElement>) => {
      const files = Array.from(e.clipboardData?.files ?? []);
      if (files.length === 0) return; // plain text pastes as text
      e.preventDefault();
      void addFiles(files.map(clipFile), "paste");
    },
    [addFiles],
  );

  const remove = useCallback((a: MediaAttachment) => {
    setItems((cur) => cur.filter((x) => x.id !== a.id));
    // A chip that never reached the store has no blob to delete.
    if (a.blobId !== null) void depsRef.current.del(a.blobId).catch(() => {});
  }, []);

  /** Hands the chips to the message being sent and empties the tray (the blobs stay). */
  const take = useCallback((): MediaAttachment[] => {
    const out = itemsRef.current;
    itemsRef.current = [];
    setItems([]);
    return out;
  }, []);

  // Chips still in the tray when it goes (the thread closed before a send) were never sent: their
  // sealed copies go with them. Chips handed over by `take()` belong to the message and stay.
  useEffect(
    () => () => {
      for (const a of itemsRef.current) if (a.blobId !== null) void depsRef.current.del(a.blobId).catch(() => {});
      itemsRef.current = [];
    },
    [],
  );

  useEffect(() => {
    let un: (() => void) | null = null;
    let live = true;
    depsRef.current
      .subscribeDrop((e) => {
        if (e.type === "drop") {
          setDragging(false);
          void addPaths(e.paths, "drop");
        } else {
          setDragging(e.type !== "leave");
        }
      })
      .then(
        (u) => {
          if (live) un = u;
          else u();
        },
        () => {
          // No desktop drag-drop here; the picker and paste still work.
        },
      );
    return () => {
      live = false;
      if (un) un();
    };
  }, [addPaths]);

  return { items, busy, dragging, evicted, addFiles, addPaths, pickFiles, onPaste, remove, take };
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** What the polite live region says about the tray. */
export function trayAnnouncement(items: number, busy: number, dragging: boolean): string {
  if (dragging) return DROP_PROMPT;
  if (busy > 0) return `Adding ${plural(busy, "file")}`;
  if (items > 0) return `${plural(items, "file")} attached`;
  return "";
}

export interface MediaTrayProps {
  items: MediaAttachment[];
  busy: number;
  dragging: boolean;
  model: string;
  caps: CapsView | null;
  load?: (blobId: string) => Promise<Uint8Array>;
  onRemove: (a: MediaAttachment) => void;
  /** L4-WP18i: media removed to stay under the 5 GB cap while these files were added. */
  evicted?: number;
}

/** L4-WP18i: the media store's usage and Delete all media. */
export interface MediaStorageDeps {
  usage(): Promise<{ bytes: number; items: number; cap: number }>;
  eraseAll(): Promise<void>;
  /** Asks the member before Delete all media. */
  confirm(text: string): boolean;
}

const desktopStorage: MediaStorageDeps = {
  usage: () => bridge.conversations.mediaUsage(),
  eraseAll: () => bridge.conversations.mediaEraseAll(),
  confirm: (text) => typeof window !== "undefined" && typeof window.confirm === "function" && window.confirm(text),
};

const gbText = (n: number) => `${(n / 1e9).toFixed(1)} GB`;

/** L4-WP18i (lead decision: the media tray, not Settings): how much sealed media this device keeps
 *  against the 5 GB cap, Delete all media, and what was removed to make room. Data sources:
 *  `media_intake_usage` (the store's file sizes) and `media_intake_erase_all` (the member's click).
 *  With no media store (the browser preview) it shows nothing. */
export function MediaStorageLine({ storage = desktopStorage, refreshKey, evicted }: { storage?: MediaStorageDeps; refreshKey: number; evicted: number }) {
  const [u, setU] = useState<{ bytes: number; items: number; cap: number } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  useEffect(() => {
    let live = true;
    storage.usage().then(
      (v) => live && setU(v),
      () => live && setU(null),
    );
    return () => {
      live = false;
    };
  }, [refreshKey, tick]);
  if (!u) return null;
  const eraseAll = async () => {
    if (!storage.confirm("Delete every image, video and file kept for your chats on this device? Conversations stay, but their media will be gone.")) return;
    try {
      await storage.eraseAll();
      setErr(null);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    }
    setTick((t) => t + 1);
  };
  return (
    <div data-testid="media-storage-line" style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap", color: "var(--tx-3)", fontSize: 12 }}>
      <span data-testid="media-storage">
        Media on this device: {gbText(u.bytes)} of {gbText(u.cap)} ({u.items} {u.items === 1 ? "item" : "items"}), sealed
      </span>
      <button type="button" className="btn btn-ghost" data-testid="media-delete-all" onClick={() => void eraseAll()}>
        Delete all media
      </button>
      {evicted > 0 && (
        <span data-testid="media-evicted" role="status">
          {evicted} older media {evicted === 1 ? "item was" : "items were"} removed to stay under {gbText(u.cap).replace(".0 GB", " GB")}. Pin media to keep it.
        </span>
      )}
      {err && <span role="alert">Not deleted: {err}</span>}
    </div>
  );
}

/** The chips above the message box, the drop zone while dragging, and the live announcement. */
export function MediaTray({ items, busy, dragging, model, caps, load, onRemove, evicted = 0 }: MediaTrayProps) {
  const announce = trayAnnouncement(items.length, busy, dragging);
  return (
    <>
      <div role="status" aria-live="polite" className="sr-only" data-testid="media-announce">
        {announce}
      </div>
      {dragging && (
        <div data-testid="media-drop-zone" className="media-drop-zone" style={{ border: "1px dashed var(--line-2)", borderRadius: 8, padding: "10px 12px", textAlign: "center", color: "var(--tx-2)", fontSize: 12.5 }}>
          {DROP_PROMPT}
        </div>
      )}
      {items.length > 0 && (
        <div data-testid="media-tray" style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
          {items.map((a) => (
            <MediaChip key={a.id} a={a} model={model} caps={caps} load={load} onRemove={onRemove} />
          ))}
        </div>
      )}
      {items.length > 0 && <MediaStorageLine refreshKey={items.length} evicted={evicted} />}
    </>
  );
}

/** The composer's "Add files" action (the @ button keeps attaching context). */
export function AddFilesButton({ onClick, disabled }: { onClick: () => void; disabled?: boolean }) {
  return (
    <button type="button" className="btn btn-icon btn-ghost" data-testid="media-add-files" aria-label="Add files" data-tip="Add files (or drop or paste them)" disabled={disabled} onClick={onClick}>
      <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M10.5 4.5 5.8 9.2a1.4 1.4 0 0 0 2 2l5-5a2.8 2.8 0 0 0-4-4l-5 5a4.2 4.2 0 0 0 6 6l4.2-4.2" />
      </svg>
    </button>
  );
}
