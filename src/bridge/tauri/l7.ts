// L7 bridge impl, TAURI: `bridge.net` in the desktop app (src/bridge/lanes/l7.ts). Each member
// L7 adds here invokes one registered L7 command (src-tauri/src/commands/l7.rs) through
// `./invoke`, or listens to one L7 event.
import { listen } from "@tauri-apps/api/event";
import { invoke } from "./invoke";
import type { FirewallHint, MachineView, NetDomain, NetStatus, StatusNotice } from "../lanes/l7";

/** The event core emits when this machine's network reading changes (L7 section 3.5). */
export const NET_STATUS_EVENT = "net://status-changed";

/** Only a list of field names is a notice; anything else is dropped. */
function asNotice(p: unknown): StatusNotice | null {
  if (typeof p !== "object" || p === null) return null;
  const changed = (p as { changed?: unknown }).changed;
  if (!Array.isArray(changed) || !changed.every((c) => typeof c === "string")) return null;
  return { changed: [...changed] };
}

export const tauriNet: NetDomain = {
  status: () => invoke<NetStatus>("net_status"),
  chooseLink: (kind) => invoke<NetStatus>("net_choose_link", { kind }),
  machines: () => invoke<MachineView[]>("net_machines"),
  firewallHints: () => invoke<FirewallHint[]>("net_firewall_hints"),
  onStatusChanged: (cb) =>
    listen<unknown>(NET_STATUS_EVENT, (ev) => {
      const n = asNotice(ev.payload);
      if (n) cb(n);
    }),
};
