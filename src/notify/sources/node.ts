// L3-WP15 inbox source "node". Data source (Rule 7): sidecar alerts from the Rust services alert
// watch, through bridge.services.onAlert (the same events the store shows as a toast). Each alert
// is an item at the alert's own time, opening Node Services. A build without alerts adds nothing.
import { bridge } from "../../bridge";
import type { SidecarAlert } from "../../bridge/domains/services";
import { sidecarAlertText } from "../../shell/sidecarAlert";
import type { InboxItem, InboxSource } from "../types";

const cut = (t: string, n: number) => (t.length <= n ? t : t.slice(0, n - 1).trimEnd() + "…");
const plain = (t: string) => t.replace(/[<>]/g, " ");

export function alertItem(a: SidecarAlert): InboxItem {
  return {
    id: `node:${a.id}:${a.atUnixMs}`,
    kind: "node",
    title: cut(plain(a.kind === "recovered" ? `${a.label} is running again` : `${a.label} failed`), 64),
    detail: cut(plain(sidecarAlertText(a)), 180),
    at: a.atUnixMs,
    route: "node/services",
    sourceId: "node",
    sticky: false,
    read: false,
  };
}

export const nodeAlertsSource: InboxSource = {
  id: "node",
  start(push) {
    let stop: (() => void) | null = null;
    let stopped = false;
    bridge.services
      .onAlert((a) => push([alertItem(a)]))
      .then((un) => (stopped ? un() : (stop = un)))
      .catch(() => {
        /* no alert stream in this build: nothing to add */
      });
    return () => {
      stopped = true;
      stop?.();
    };
  },
};
