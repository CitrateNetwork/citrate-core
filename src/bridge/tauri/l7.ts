// L7 bridge impl, TAURI: `bridge.net` in the desktop app (src/bridge/lanes/l7.ts). Each member
// L7 adds here invokes one registered L7 command (src-tauri/src/commands/l7.rs) through
// `./invoke`, or listens to one L7 event.
import type { NetDomain, NetStatus } from "../lanes/l7";

/** The event core emits when this machine's network reading changes (L7 section 3.5). */
export const NET_STATUS_EVENT = "net://status-changed";

export const tauriNet: NetDomain = {
  status: () => Promise.reject(new Error("not wired")) as Promise<NetStatus>,
  onStatusChanged: async () => () => {},
};
