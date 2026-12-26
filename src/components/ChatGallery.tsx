// Read only the generated attachments in the same sealed threads as History.
// No second index, user uploads, absolute paths or provider requests.
import { useEffect, useState } from "react";
import { openPopout } from "../popout/appHost";
import { bridge } from "../bridge";
import type { ChatThread } from "../shell/slices/chatHistory";

export function galleryImages(threads: ChatThread[]) {
  const seen = new Set<string>();
  const images = [];
  for (const t of threads) {
    if (!t || !Array.isArray(t.msgs)) continue;
    for (const m of [...t.msgs].reverse()) {
      if (!m || !Array.isArray(m.media)) continue;
      for (const a of m.media) {
        if (!a || typeof a !== "object") continue;
        if (a.source !== "generated" || a.kind !== "image" || a.intakeError ||
            typeof a.blobId !== "string" || !/^[a-f0-9]{32}$/.test(a.blobId) || seen.has(a.blobId) ||
            typeof a.mime !== "string" || !/^image\/(png|webp|jpeg)$/.test(a.mime)) continue;
        seen.add(a.blobId);
        images.push({ id: a.blobId, mime: a.mime, thread: t.id, title: t.title });
      }
    }
  }
  return images;
}

type Image = ReturnType<typeof galleryImages>[number];

function Preview({ item }: { item: Image }) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    let objectUrl: string | undefined;
    void bridge.conversations.mediaGet(item.id).then(bytes => {
      if (!active) return;
      objectUrl = URL.createObjectURL(new Blob([bytes as BlobPart], { type: item.mime }));
      setUrl(objectUrl);
    }).catch(() => { if (active) setUrl(""); });
    return () => {
      active = false;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [item.id, item.mime]);
  const [expanded, setExpanded] = useState(false);
  if (!url) return <span role="status">{url === null ? "Loading…" : "Image unavailable"}</span>;
  return (
    <button type="button" aria-label={expanded ? "Reduce image" : "Enlarge image"}
      aria-expanded={expanded} onClick={() => setExpanded(!expanded)}
      style={{ width: "100%", border: 0, padding: 0, background: "transparent", cursor: expanded ? "zoom-out" : "zoom-in" }}>
      <img src={url} alt={item.title} onError={() => setUrl("")}
        style={{ width: "100%", display: "block", borderRadius: 10, height: expanded ? "auto" : 138, objectFit: expanded ? "contain" : "cover" }} />
    </button>
  );
}

export function ChatGallery({ images, open, setup, busy, filtered }: {
  images: Image[]; open: (id: string) => void; setup: () => void; busy: boolean; filtered: boolean;
}) {
  const [playerError, setPlayerError] = useState(false);
  const [page, setPage] = useState(0);
  const last = Math.max(0, Math.ceil(images.length / 4) - 1);
  const current = Math.min(last, page);
  return (
    <section aria-label="Generated chat images" style={{ display: "grid", gap: 12, padding: 8 }}>
      <div style={{ display: "flex", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <strong style={{ flex: 1 }}>Chat images on this device</strong>
        <button type="button" className="btn btn-sm" onClick={setup}>Image setup</button>
      </div>
      <div style={{ display: "flex", flexWrap: "wrap", alignItems: "center", gap: 8, fontSize: 12, color: "var(--tx-2)" }}>
        <span>For images saved to folders on this device</span>
        <button type="button" className="btn btn-ghost btn-sm" onClick={() => {
          setPlayerError(false);
          void openPopout("media").catch(() => setPlayerError(true));
        }}>Open Media player</button>
        {playerError && <span role="status">Could not open Media player. Try Files → Media.</span>}
      </div>
      {!images.length && <p style={{ margin: 0, color: "var(--tx-2)" }}>
        {filtered ? "No images match these conversations." : "Images made in saved chats appear here. In Files, open Media to choose an image server or provider and a folder for your images."}
      </p>}
      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(min(100%, 168px), 1fr))", gap: 12 }}>
        {images.slice(current * 4, current * 4 + 4).map(item => (
          <article key={item.id} style={{ padding: 8, borderRadius: 14, background: "var(--srf-2)", minWidth: 0 }}>
            <Preview item={item} />
            <button className="btn btn-sm" type="button" disabled={busy} onClick={() => open(item.thread)}
              title={item.title} style={{ width: "100%", display: "block", textOverflow: "ellipsis", overflow: "hidden", whiteSpace: "nowrap" }}>
              Open chat · {item.title}
            </button>
          </article>
        ))}
      </div>
      {last > 0 && <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
        <button className="btn btn-sm" type="button" disabled={!current} onClick={() => setPage(current - 1)}>Previous</button>
        {current + 1} / {last + 1}
        <button className="btn btn-sm" type="button" disabled={current === last} onClick={() => setPage(current + 1)}>Next</button>
      </div>}
    </section>
  );
}
