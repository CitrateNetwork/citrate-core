// L7 bridge impl, SIM (web/dev): `bridge.net` in the browser preview (src/bridge/lanes/l7.ts).
// The preview has no backend for L7, so a member added here throws `Unavailable`
// (src/bridge/types.ts) unless the prototype Store holds an honest answer (Rule 1).
import type { NetDomain } from "../lanes/l7";
import { Unavailable } from "../types";
import type { SimHost } from "./index";

export function simNet(_host: SimHost): NetDomain {
  return {
    status: () => Promise.reject(new Unavailable("net", "status", "the browser preview reads no network")),
    chooseLink: () => Promise.reject(new Unavailable("net", "chooseLink", "the browser preview saves no network choice")),
    machines: () => Promise.reject(new Unavailable("net", "machines", "the browser preview has no paired machines")),
    firewallHints: () => Promise.reject(new Unavailable("net", "firewallHints", "the browser preview reads no firewall")),
    // No core in the preview, so the reading never changes: nothing is ever called back.
    onStatusChanged: async () => () => {},
  };
}
