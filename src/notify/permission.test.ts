// L3-WP13 part b (lanes/L3 WP13 RED tests): the OS prompt only after the member's Allow.
import { describe, it, expect, vi } from "vitest";
import { readFileSync } from "node:fs";
import { allowNotifications, permissionCard, ASK_TITLE } from "./permission";

describe("L3-WP13b: notification permission", () => {
  it("never_prompts_on_launch", () => {
    // Nothing in the webview reaches the OS prompt except allowNotifications.
    const users = ["src/App.tsx", "src/notify/Inbox.tsx", "src/notify/InboxBell.tsx", "src/notify/prefs.ts"]
      .filter((p) => /permissionRequest\s*\(/.test(readFileSync(p, "utf8")));
    expect(users).toEqual([]);
    expect(readFileSync("src/notify/permission.ts", "utf8").match(/permissionRequest\(/g)).toHaveLength(1);
  });

  it("prompt_only_after_in_app_allow", async () => {
    expect(permissionCard("notAsked", false, "macOS")).toEqual({ kind: "ask", title: ASK_TITLE, allow: "Allow", notNow: "Not now" });
    expect(permissionCard("notAsked", true, "macOS")).toEqual({ kind: "none" });
    expect(permissionCard("granted", false, "macOS")).toEqual({ kind: "none" });
    expect(permissionCard("unsupported", false, "Linux")).toEqual({ kind: "none" });
    const permissionRequest = vi.fn(async () => "granted" as const);
    expect(permissionRequest).not.toHaveBeenCalled();
    await expect(allowNotifications({ permissionRequest })).resolves.toBe("granted");
    expect(permissionRequest).toHaveBeenCalledTimes(1);
  });

  it("denied_shows_how_to_enable_in_os_settings", () => {
    const mac = permissionCard("denied", false, "macOS");
    expect(mac.kind).toBe("howToEnable");
    expect(mac.kind === "howToEnable" && mac.text).toContain("System Settings, Notifications");
    const win = permissionCard("denied", true, "Windows");
    expect(win.kind === "howToEnable" && win.text).toContain("Settings, System, Notifications");
  });
});
