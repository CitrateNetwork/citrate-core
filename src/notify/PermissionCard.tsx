// =====================================================================
// citrate-core: the OS notification permission card (L3-WP13 part c), mounted at the top of the
// Inbox and in Settings › App (Notifications; a section of its own comes with the prefs UI). It
// reads the permission on mount and never asks the OS: only Allow calls `allowNotifications`
// (./permission.ts, the one caller of the OS prompt). "Not now" holds for this run of the app in
// both places (memory only; the prefs file shape is frozen), so the card comes back at the next
// launch, never during this one. A denied permission is never asked
// again; the card says where to turn it on.
//
// Data source (Rule 7): `bridge.notify.permissionGet` / `permissionRequest` (the notification
// plugin's state, src-tauri/src/lanes/l3/notify.rs). Nothing here shows a notification.
// =====================================================================
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { bridge } from "../bridge";
import { allowNotifications, permissionCard } from "./permission";
import type { NotifyPermission } from "./prefs";

// "Not now" for this run of the app, shared by both mounts.
let notNow = false;
const listeners = new Set<() => void>();
const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};
function setNotNow(v: boolean) {
  notNow = v;
  for (const l of listeners) l();
}
/** Tests only: forget "Not now". */
export function resetNotNowForTests(): void {
  setNotNow(false);
}

type Read = { state: "loading" } | { state: "read"; permission: NotifyPermission } | { state: "error" };

const platform = () => (typeof navigator !== "undefined" ? `${navigator.platform} ${navigator.userAgent}` : "");

/** The permission as core reports it, read once on mount; `set` records a fresh answer. */
function usePermission(): [Read, (p: NotifyPermission) => void] {
  const [read, setRead] = useState<Read>({ state: "loading" });
  useEffect(() => {
    let live = true;
    bridge.notify.permissionGet().then(
      (permission) => live && setRead({ state: "read", permission }),
      () => live && setRead({ state: "error" }),
    );
    return () => {
      live = false;
    };
  }, []);
  return [read, (permission) => setRead({ state: "read", permission })];
}

/** `onGone`: the card was answered here and is about to go (L3-WP17: the mount moves focus to a
 *  stable place instead of dropping it to the page). */
function Card({ permission, onAnswer, onGone }: { permission: NotifyPermission; onAnswer: (p: NotifyPermission) => void; onGone?: () => void }) {
  const putOff = useSyncExternalStore(subscribe, () => notNow);
  const [asking, setAsking] = useState(false);
  const card = permissionCard(permission, putOff, platform());
  if (card.kind === "none") return null;
  if (card.kind === "howToEnable") {
    return (
      <p role="note" data-testid="notify-permission-card" style={{ margin: 0, fontSize: 12.5, color: "var(--tx-2)" }}>
        {card.text}
      </p>
    );
  }
  return (
    <div role="group" aria-label={card.title} aria-busy={asking || undefined} data-testid="notify-permission-card" style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", padding: "8px 10px", border: "1px solid var(--line-1)", borderRadius: 8 }}>
      <span style={{ fontSize: 13, fontWeight: 600, flex: 1, minWidth: 0 }}>{card.title}</span>
      <button
        type="button"
        className="btn btn-secondary btn-sm"
        disabled={asking}
        onClick={() => {
          setAsking(true);
          allowNotifications(bridge.notify).then(
            (p) => {
              onAnswer(p);
              onGone?.();
            },
            () => setAsking(false),
          );
        }}
      >
        {card.allow}
      </button>
      <button
        type="button"
        className="btn btn-ghost btn-sm"
        onClick={() => {
          setNotNow(true);
          onGone?.();
        }}
      >
        {card.notNow}
      </button>
    </div>
  );
}

/** The Inbox mount: the card only, nothing while the permission is unread or needs nothing. */
export function InboxPermissionCard() {
  const [read, set] = usePermission();
  return read.state === "read" ? <Card permission={read.permission} onAnswer={set} /> : null;
}

const STATUS: Record<NotifyPermission, string> = {
  granted: "OS notifications are on for Citrate Core.",
  denied: "OS notifications are off for Citrate Core.",
  notAsked: "OS notifications have not been allowed yet. Citrate Core asks only when you press Allow.",
  unsupported: "This build cannot show OS notifications.",
};

/** Settings › App, Notifications: the OS permission in words, and the same card. */
export function NotificationsSection() {
  const [read, set] = usePermission();
  // L3-WP17: the status line is a polite live region, and where focus goes when the card leaves.
  const status = useRef<HTMLParagraphElement>(null);
  return (
    <section aria-label="Notifications" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
      <h3 style={{ margin: 0, fontSize: 14 }}>OS notifications</h3>
      <p ref={status} role="status" aria-live="polite" tabIndex={-1} style={{ margin: 0, fontSize: 12.5, color: "var(--tx-2)" }}>
        {read.state === "loading" ? "Reading the OS notification permission..." : read.state === "error" ? "The OS notification permission could not be read." : STATUS[read.permission]}
      </p>
      {read.state === "read" && <Card permission={read.permission} onAnswer={set} onGone={() => status.current?.focus()} />}
    </section>
  );
}
