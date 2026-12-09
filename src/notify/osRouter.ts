// =====================================================================
// citrate-core: the inbox's OS notification router (L3-WP14c, lanes/L3 WP14 steps 3 and 4).
//
// - The waiting set (sticky "waiting" items: agent approvals today, the ceremony queue next) goes
//   to core (`notify_waiting`), which posts ONE notification each time the set grows. It names
//   how many things wait, never what, opens the inbox and carries no approve or sign action.
// - A node alert (a sidecar that failed or came back) that arrives while the app runs is posted
//   once in category node, opening Node Services.
// Core decides whether anything shows: the member's choices and quiet hours, the OS permission
// (never asked from here) and whether the window is in front (then the inbox already shows it).
// Agent pings are routed in Rust by notify_member and are never posted here; nor are mentions or
// setup items. Items present when the router starts are not replayed.
// Data source (Rule 7): the inbox slice (each source names its own), through bridge.notify.
// =====================================================================
import { bridge } from "../bridge";
import type { NotifyDomain } from "../bridge/lanes/l3";
import { inboxSlice } from "./inboxSlice";
import type { InboxItem } from "./types";

/** The plain source keys core accepts (notify.rs `item_id_ok`). */
const PLAIN_ID = /^[A-Za-z0-9_.:-]{1,128}$/;

type OsNotify = Pick<NotifyDomain, "post" | "waiting">;

/** A router over successive inbox snapshots. The first snapshot only records what is there. */
export function createOsRouter(notify: OsNotify): (items: InboxItem[]) => void {
  let lastWaiting: string | null = null;
  let seenNode: Set<string> | null = null;
  return (items) => {
    const waiting = items
      .filter((i) => i.kind === "waiting" && PLAIN_ID.test(i.id))
      .map((i) => i.id)
      .sort();
    const key = waiting.join("\n");
    if (key !== lastWaiting) {
      lastWaiting = key;
      notify.waiting(waiting).catch(() => {
        /* no backend: the inbox and the tray count still show it */
      });
    }
    const nodes = items.filter((i) => i.kind === "node");
    if (seenNode === null) {
      seenNode = new Set(nodes.map((i) => i.id));
      return;
    }
    for (const i of nodes) {
      if (seenNode.has(i.id)) continue;
      seenNode.add(i.id);
      if (i.read || !PLAIN_ID.test(i.id)) continue;
      notify.post({ category: "node", title: i.title, body: i.detail, route: i.route, itemId: i.id }).catch(() => {
        /* no backend: the inbox keeps the item */
      });
    }
  };
}

let stopRouter: (() => void) | null = null;

/** Start the router once over the inbox slice (the bell calls this when it mounts). */
export function startOsRouter(): () => void {
  if (stopRouter) return () => {};
  const route = createOsRouter(bridge.notify);
  route(inboxSlice.get().items);
  let last = inboxSlice.get().items;
  const off = inboxSlice.subscribe(() => {
    const items = inboxSlice.get().items;
    if (items === last) return;
    last = items;
    route(items);
  });
  stopRouter = () => {
    off();
    stopRouter = null;
  };
  return stopRouter;
}
