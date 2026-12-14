// L3 bridge namespace `bridge.notify` (planset v060, lanes/L0_INTEGRATION_SEAMS.md section 3.3):
// OS notification permission, the inbox, quiet hours and the tray. L3 owns this file and its two impls, src/bridge/tauri/l3.ts and
// src/bridge/sim/l3.ts (.agentile/v60-ownership.map); no other lane edits or imports them.
//
// Each member L3 adds names its data source (Rule 7) and lands with
// both impls: the tauri one invokes a registered L3 command, the sim one answers honestly or throws
// `Unavailable` (src/bridge/types.ts), never an invented value (Rule 1). Types only in this file.
import type { NotifyOutcome, NotifyPermission, NotifyPrefs, NotifyRequest } from "../../notify/prefs";
import type { TrayPrefs } from "../../notify/tray";

export interface NotifyDomain {
  /** L3-WP13a. Data source: `notify_prefs_get` over `<app local data>/notify/prefs.json` (defaults
   *  when absent; a damaged file is an error, never a reset). */
  prefsGet(): Promise<NotifyPrefs>;
  /** L3-WP13a. `notify_prefs_set`: checks and saves the choices atomically; returns what was saved
   *  (the ping cap held to 1..12, every category present). */
  prefsSet(prefs: NotifyPrefs): Promise<NotifyPrefs>;
  /** L3-WP13a/b. `notify_post`: checks, cleans and decides one OS notification, shows it when
   *  allowed (title and body only) and says why it did or did not show; the caller keeps the item
   *  in the inbox either way. */
  post(request: NotifyRequest): Promise<NotifyOutcome>;
  /** L3-WP14c. `notify_waiting`: the inbox's waiting set (plain item ids). Core posts one OS
   *  notification when the set grew (how many wait, never what; opens the inbox; no approve or sign
   *  action) and returns its outcome, or null when nothing grew. */
  waiting(ids: string[]): Promise<NotifyOutcome | null>;
  /** L3-WP13b. Data source: `notify_permission_get`, the notification plugin's permission state
   *  (read only; never shows the OS prompt). */
  permissionGet(): Promise<NotifyPermission>;
  /** L3-WP13b. `notify_permission_request`: shows the OS prompt. Only `allowNotifications`
   *  (src/notify/permission.ts) calls it, after the member's Allow in the app. */
  permissionRequest(): Promise<NotifyPermission>;
  /** L3-WP13b. `notify_take_clicked`: the route and item of the last notification shown, when the
   *  window gained focus within 30 s of it (taken once), else null. */
  takeClicked(): Promise<{ route: string; itemId: string } | null>;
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
