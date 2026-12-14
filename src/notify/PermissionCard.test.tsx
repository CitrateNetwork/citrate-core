// L3-WP13 part c: the OS notification permission card, mounted in the Inbox and in Settings ›
// App (Notifications). The OS prompt is never shown on mount; only Allow reaches it. "Not now" holds for
// this run of the app in both places. A denied permission says where to turn it on.
// Data source (Rule 7): bridge.notify.permissionGet / permissionRequest (spied).
// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { bridge } from "../bridge";
import type { NotifyPermission } from "./prefs";
import { Inbox } from "./Inbox";
import { NotificationsSection, resetNotNowForTests } from "./PermissionCard";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  resetNotNowForTests();
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.restoreAllMocks();
});

const flush = () => act(async () => { for (let i = 0; i < 5; i++) await Promise.resolve(); });
const permission = (p: NotifyPermission) => vi.spyOn(bridge.notify, "permissionGet").mockResolvedValue(p);
const button = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label) as HTMLButtonElement | undefined;
const renderInbox = async () => { await act(async () => root.render(<Inbox go={() => {}} />)); await flush(); };

describe("L3-WP13c: the permission card in the Inbox", () => {
  it("never_prompts_on_launch: the ask card shows, the OS prompt does not", async () => {
    permission("notAsked");
    const req = vi.spyOn(bridge.notify, "permissionRequest");
    await renderInbox();
    expect(host.textContent).toContain("Let your agent notify you");
    expect(button("Allow")).toBeTruthy();
    expect(button("Not now")).toBeTruthy();
    expect(req).not.toHaveBeenCalled();
  });

  it("prompt_only_after_in_app_allow, then the card goes", async () => {
    permission("notAsked");
    const req = vi.spyOn(bridge.notify, "permissionRequest").mockResolvedValue("granted");
    await renderInbox();
    await act(async () => button("Allow")!.click());
    await flush();
    expect(req).toHaveBeenCalledTimes(1);
    expect(host.textContent).not.toContain("Let your agent notify you");
  });

  it("not_now_holds_for_this_run_in_both_places", async () => {
    permission("notAsked");
    const req = vi.spyOn(bridge.notify, "permissionRequest");
    await renderInbox();
    await act(async () => button("Not now")!.click());
    expect(host.textContent).not.toContain("Let your agent notify you");
    await act(async () => root.render(<NotificationsSection />));
    await flush();
    expect(host.textContent).not.toContain("Let your agent notify you");
    expect(req).not.toHaveBeenCalled();
  });

  it("denied_shows_how_to_enable_in_os_settings", async () => {
    permission("denied");
    await renderInbox();
    expect(host.textContent).toMatch(/Notifications are off for Citrate Core\. Turn them on in/);
    expect(button("Allow")).toBeUndefined();
  });

  it("granted_or_unsupported_shows_no_card_in_the_inbox", async () => {
    for (const p of ["granted", "unsupported"] as const) {
      vi.restoreAllMocks();
      permission(p);
      await renderInbox();
      expect(host.textContent, p).not.toContain("Let your agent notify you");
      expect(host.textContent, p).not.toContain("Turn them on");
    }
  });

  it("an_unreadable_permission_is_said_as_such_never_as_on", async () => {
    vi.spyOn(bridge.notify, "permissionGet").mockRejectedValue(new Error("plugin gone"));
    await act(async () => root.render(<NotificationsSection />));
    await flush();
    expect(host.textContent).toMatch(/could not be read/);
    expect(host.textContent).not.toMatch(/are on/);
  });
});

describe("L3-WP13c: Settings › App, Notifications", () => {
  it("states the OS permission and mounts the same card", async () => {
    permission("granted");
    await act(async () => root.render(<NotificationsSection />));
    await flush();
    expect(host.textContent).toContain("OS notifications");
    expect(host.textContent).toMatch(/are on for Citrate Core/);
    vi.restoreAllMocks();
    permission("notAsked");
    await act(async () => root.render(<NotificationsSection key="2" />));
    await flush();
    expect(host.textContent).toContain("Let your agent notify you");
  });

  it("unsupported_build_says_so", async () => {
    permission("unsupported");
    await act(async () => root.render(<NotificationsSection />));
    await flush();
    expect(host.textContent).toMatch(/cannot show OS notifications/);
  });
});

describe("L3-WP13c: Settings mounts the section in App", () => {
  it("settings_app_section_renders_the_notifications_card", async () => {
    permission("granted");
    const { Settings } = await import("../surfaces/Settings");
    const { store } = await import("../shell/store");
    const { freshState } = await import("../shell/state");
    await act(async () => root.render(<Settings store={store} s={{ ...freshState("p1"), stage: "done", sSec: "app" }} sections={["app"]} />));
    await flush();
    expect(host.textContent).toContain("OS notifications");
    expect(host.textContent).toMatch(/are on for Citrate Core/);
  });
});
