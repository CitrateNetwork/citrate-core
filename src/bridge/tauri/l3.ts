// L3 bridge impl, TAURI: `bridge.notify` in the desktop app (src/bridge/lanes/l3.ts). Each member
// L3 adds here invokes one registered L3 command (src-tauri/src/commands/l3.rs) through
// `./invoke`.
import { invoke } from "./invoke";
import type { NotifyDomain } from "../lanes/l3";
import type { NotifyOutcome, NotifyPrefs } from "../../notify/prefs";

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
};
