// L3 bridge namespace `bridge.notify` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// OS notification permission, the inbox, quiet hours and the tray. L3 owns this file and its two impls, src/bridge/tauri/l3.ts and
// src/bridge/sim/l3.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// Each member L3 adds names its data source (Rule 7) and lands with
// both impls: the tauri one invokes a registered L3 command, the sim one answers honestly or throws
// `Unavailable` (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
import type { NotifyOutcome, NotifyPrefs, NotifyRequest } from "../../notify/prefs";
import type { TrayPrefs } from "../../notify/tray";

export interface NotifyDomain {
  /** L3-WP13a. Data source: `notify_prefs_get` over `<app local data>/notify/prefs.json` (defaults
   *  when absent; a damaged file is an error, never a reset). */
  prefsGet(): Promise<NotifyPrefs>;
  /** L3-WP13a. `notify_prefs_set`: checks and saves the choices atomically; returns what was saved
   *  (the ping cap held to 1..12, every category present). */
  prefsSet(prefs: NotifyPrefs): Promise<NotifyPrefs>;
  /** L3-WP13a. `notify_post`: checks, cleans and decides one OS notification and says why it did
   *  or did not show. This build has no OS notification plugin, so the answer is "unsupported"
   *  (or why it was refused); the caller keeps the item in the inbox either way. */
  post(request: NotifyRequest): Promise<NotifyOutcome>;
  /** L3-WP16. Data source: `tray_prefs_get` over `<app local data>/notify/tray.json` (default
   *  `{ keepRunning: true }` when absent; a damaged file is an error, never "on"). */
  trayPrefsGet(): Promise<TrayPrefs>;
  /** L3-WP16. `tray_prefs_set`: saves the menu-bar choice atomically; returns what was saved. */
  trayPrefsSet(prefs: TrayPrefs): Promise<TrayPrefs>;
  /** L3-WP16. `tray_set_waiting`: the inbox's waiting count for the tray menu (a number only). */
  traySetWaiting(count: number): Promise<void>;
  /** L3-WP16. The tray's Inbox item was chosen (event `tray://open-inbox`). Resolves to an
   *  unsubscribe. */
  onTrayOpenInbox(cb: () => void): Promise<() => void>;
  /** L3-WP14b. Event `notify://agent-ping`: every ping an agent's notify_member call routed
   *  (lanes/l3/agent_tools.rs), shown or held; resolves to an unsubscribe. */
  onAgentPing(cb: (ping: { request: NotifyRequest; outcome: NotifyOutcome }) => void): Promise<() => void>;
  /** L3-WP14b. `notify_set_utc_offset`: this device's UTC offset in minutes east of UTC, so quiet
   *  hours are judged in local time (Rust holds it to +-14 h). */
  setUtcOffset(minutes: number): Promise<void>;
}
