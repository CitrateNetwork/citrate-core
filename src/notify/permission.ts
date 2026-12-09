// L3-WP13 part b: when the app may ask for the OS notification permission (lanes/L3 WP13).
// The OS prompt is never shown at launch: the inbox offers "Let your agent notify you" with Allow
// and Not now, and only Allow reaches `notify_permission_request`. A denied permission is not
// asked again; the card says where to turn it on in the OS settings.
//
// Data source (Rule 7): `bridge.notify.permissionGet` / `permissionRequest` (the notification
// plugin's state, src-tauri/src/lanes/l3/notify.rs).
import type { NotifyDomain } from "../bridge/lanes/l3";
import type { NotifyPermission } from "./prefs";

/** What the inbox shows about OS notifications. */
export type PermissionCard =
  | { kind: "none" }
  | { kind: "ask"; title: string; allow: string; notNow: string }
  | { kind: "howToEnable"; text: string };

export const ASK_TITLE = "Let your agent notify you";

/** The card for a permission state: ask only when never asked and not put off by the member. */
export function permissionCard(permission: NotifyPermission, notNow: boolean, platform: string): PermissionCard {
  if (permission === "notAsked" && !notNow) return { kind: "ask", title: ASK_TITLE, allow: "Allow", notNow: "Not now" };
  if (permission === "denied") {
    const where = /mac/i.test(platform)
      ? "System Settings, Notifications, Citrate Core"
      : /win/i.test(platform)
        ? "Settings, System, Notifications, Citrate Core"
        : "your desktop's notification settings";
    return { kind: "howToEnable", text: `Notifications are off for Citrate Core. Turn them on in ${where}.` };
  }
  return { kind: "none" };
}

/** The member pressed Allow: the one place the OS prompt is shown. */
export function allowNotifications(notify: Pick<NotifyDomain, "permissionRequest">): Promise<NotifyPermission> {
  return notify.permissionRequest();
}
