// L3 bridge impl, SIM (web/dev): `bridge.notify` in the browser preview (src/bridge/lanes/l3.ts).
// The preview has no backend for L3, so a member added here throws `Unavailable`
// (src/bridge/types.ts) unless the prototype Store holds an honest answer (Rule 1).
import type { NotifyDomain } from "../lanes/l3";
import { Unavailable } from "../types";
import type { SimHost } from "./index";

export function simNotify(_host: SimHost): NotifyDomain {
  // The preview has no notification settings file and no OS notifications.
  return {
    prefsGet: () => Promise.reject(new Unavailable("notify", "prefsGet", "notification settings live in the desktop app")),
    prefsSet: () => Promise.reject(new Unavailable("notify", "prefsSet", "notification settings live in the desktop app")),
    post: () => Promise.reject(new Unavailable("notify", "post", "the browser preview has no OS notifications")),
    waiting: () => Promise.reject(new Unavailable("notify", "waiting", "the browser preview has no OS notifications")),
    // The preview cannot show OS notifications, so it reports that honestly instead of a state.
    permissionGet: () => Promise.resolve("unsupported" as const),
    permissionRequest: () => Promise.resolve("unsupported" as const),
    takeClicked: () => Promise.resolve(null),
    // The preview has no menu-bar icon and keeps nothing running when the tab closes.
    trayPrefsGet: () => Promise.reject(new Unavailable("notify", "trayPrefsGet", "the menu-bar icon lives in the desktop app")),
    trayPrefsSet: () => Promise.reject(new Unavailable("notify", "trayPrefsSet", "the menu-bar icon lives in the desktop app")),
    traySetWaiting: () => Promise.reject(new Unavailable("notify", "traySetWaiting", "the menu-bar icon lives in the desktop app")),
    onTrayOpenInbox: async () => () => {},
    onAgentPing: () => Promise.reject(new Unavailable("notify", "onAgentPing", "the browser preview has no agent notifications")),
    setUtcOffset: () => Promise.resolve(),
  };
}
