// L3 bridge impl, TAURI: `bridge.notify` in the desktop app (src/bridge/lanes/l3.ts). Each member
// L3 adds here invokes one registered L3 command (src-tauri/src/commands/l3.rs) through
// `./invoke`.
import { listen } from "@tauri-apps/api/event";
import { invoke } from "./invoke";
import type { NotifyDomain } from "../lanes/l3";
import type { NotifyOutcome, NotifyPermission, NotifyPrefs, NotifyRequest } from "../../notify/prefs";
import { OPEN_INBOX_EVENT, trayCount, type TrayPrefs } from "../../notify/tray";

export const tauriNotify: NotifyDomain = {
  prefsGet() {
    return invoke<NotifyPrefs>("notify_prefs_get");
  },
  prefsSet(prefs) {
    return invoke<NotifyPrefs>("notify_prefs_set", { prefs });
  },
  post(request) {
    return invoke<NotifyOutcome>("notify_post", { request });
  },
  waiting(ids) {
    return invoke<NotifyOutcome | null>("notify_waiting", { ids });
  },
  permissionGet() {
    return invoke<NotifyPermission>("notify_permission_get");
  },
  permissionRequest() {
    return invoke<NotifyPermission>("notify_permission_request");
  },
  takeClicked() {
    return invoke<{ route: string; itemId: string } | null>("notify_take_clicked");
  },
  trayPrefsGet() {
    return invoke<TrayPrefs>("tray_prefs_get");
  },
  trayPrefsSet(prefs) {
    return invoke<TrayPrefs>("tray_prefs_set", { prefs });
  },
  traySetWaiting(count) {
    return invoke<void>("tray_set_waiting", { count: trayCount(count) });
  },
  onTrayOpenInbox(cb) {
    return listen<unknown>(OPEN_INBOX_EVENT, () => cb());
  },
  async onAgentPing(cb) {
    return listen<{ request: NotifyRequest; outcome: NotifyOutcome }>("notify://agent-ping", (ev) => cb(ev.payload));
  },
  async setUtcOffset(minutes) {
    await invoke<null>("notify_set_utc_offset", { offsetMinutes: minutes });
  },
};
