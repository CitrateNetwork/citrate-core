// =====================================================================
// citrate-core: the inbox bell (L3-WP15; mounted in the shell header by L3-WP11). Counts unread
// items and the ones waiting on the member (./inboxSlice.ts, from registered sources only), and
// opens the inbox in a panel (z-index 40, below every scrim, so it never covers a signing review).
// It announces new waiting items. Mounting it starts the registered sources once.
// =====================================================================
import { useEffect, useId, useRef, useState } from "react";
import { inboxCounts, startInbox, useInboxItems } from "./inboxSlice";
import { startOsRouter } from "./osRouter";
import { Inbox } from "./Inbox";
import { bridge } from "../bridge";
import "./sources";

export function InboxBell({ go }: { go: (route: string) => void }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const trigger = useRef<HTMLButtonElement | null>(null);
  const wrap = useRef<HTMLDivElement | null>(null);
  const items = useInboxItems();
  const { unread, waiting } = inboxCounts(items);
  // A polite announcement of new waiting items, here because the bell is always mounted.
  const [announce, setAnnounce] = useState("");
  const seen = useRef<Set<string> | null>(null);
  useEffect(() => {
    const ids = items.filter((i) => i.kind === "waiting").map((i) => i.id);
    if (seen.current === null) {
      seen.current = new Set(ids);
      return;
    }
    const fresh = ids.filter((id) => !seen.current?.has(id));
    seen.current = new Set(ids);
    if (fresh.length > 0) setAnnounce(`${fresh.length} new item${fresh.length === 1 ? "" : "s"} waiting on you.`);
  }, [items]);
  useEffect(() => {
    startInbox();
    // L3-WP14c: waiting items and node alerts reach the OS through core.
    return startOsRouter();
  }, []);
  // L3-WP16: the tray menu shows the waiting count (a number only) and its Inbox item opens this.
  useEffect(() => {
    bridge.notify.traySetWaiting(waiting).catch(() => {});
  }, [waiting]);
  useEffect(() => {
    let off: (() => void) | null = null;
    let alive = true;
    void bridge.notify.onTrayOpenInbox(() => setOpen(true))
      .then((u) => (alive ? (off = u) : u()))
      .catch(() => { /* The in-app bell remains usable if the tray listener is unavailable. */ });
    return () => {
      alive = false;
      off?.();
    };
  }, []);
  useEffect(() => {
    if (!open) return;
    const outside = (e: MouseEvent) => {
      if (wrap.current && !wrap.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", outside);
    return () => document.removeEventListener("mousedown", outside);
  }, [open]);
  return (
    <div
      ref={wrap}
      style={{ position: "relative" }}
      onKeyDown={(e) => {
        if (e.key === "Escape" && open) {
          e.stopPropagation();
          setOpen(false);
          trigger.current?.focus();
        }
      }}
    >
      <div aria-live="polite" className="sr-only">
        {announce}
      </div>
      <button
        ref={trigger}
        type="button"
        className="btn btn-ghost btn-sm"
        aria-expanded={open}
        aria-controls={id}
        aria-label={`Inbox, ${unread} unread, ${waiting} waiting on you`}
        onClick={() => setOpen((o) => !o)}
        style={{ borderRadius: 999, display: "inline-flex", alignItems: "center", gap: 6 }}
      >
        <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden focusable="false">
          <path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9M10.3 21a1.94 1.94 0 0 0 3.4 0"></path>
        </svg>
        {unread > 0 && (
          <span aria-hidden className="mono tabular" style={{ fontSize: 9.5, minWidth: 16, height: 16, padding: "0 4px", borderRadius: 999, background: "var(--citrate-yellow)", color: "var(--on-highlight)", display: "inline-flex", alignItems: "center", justifyContent: "center", fontWeight: 600 }}>
            {unread}
          </span>
        )}
      </button>
      {open && (
        <div id={id} style={{ position: "absolute", right: 0, top: "calc(100% + 6px)", zIndex: 40, width: 360, maxHeight: "70vh", overflow: "auto", padding: 14, background: "var(--bg-1)", border: "1px solid var(--line-1)", borderRadius: 10, boxShadow: "0 8px 24px rgba(0,0,0,.18)" }}>
          <Inbox
            go={(r) => {
              setOpen(false);
              go(r);
            }}
          />
        </div>
      )}
    </div>
  );
}
