// L3-WP17 (accessibility pass) on the L3-WP13 surfaces: the OS notification permission card in
// the Inbox and Settings › App, Notifications. No axe violations in each state; the permission
// status is a polite live region; focus is never dropped to the page when the card goes away
// (Allow or Not now in Settings); the card says it is busy while the OS prompt is open.
// Data source (Rule 7): bridge.notify.permissionGet / permissionRequest (spied).
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { bridge } from "../bridge";
import type { NotifyPermission } from "./prefs";
import { InboxPermissionCard, NotificationsSection, resetNotNowForTests } from "./PermissionCard";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeEach(() => resetNotNowForTests());
afterEach(() => {
  cleanupMounted();
  document.body.innerHTML = "";
  vi.restoreAllMocks();
});

const flush = () =>
  act(async () => {
    for (let i = 0; i < 5; i++) await Promise.resolve();
  });
const permission = (p: NotifyPermission) => vi.spyOn(bridge.notify, "permissionGet").mockResolvedValue(p);
const button = (host: Element, label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label) as HTMLButtonElement | undefined;

describe("L3-WP17: the notification permission card", () => {
  it("inbox_card_has_no_axe_violations_in_each_state", async () => {
    for (const p of ["notAsked", "denied"] as const) {
      permission(p);
      const h = mount(<InboxPermissionCard />);
      await flush();
      expect(h.host.querySelector('[data-testid="notify-permission-card"]'), p).not.toBeNull();
      expect(await axeFindings(h.host), p).toEqual([]);
      cleanupMounted();
      vi.restoreAllMocks();
    }
  });

  it("settings_section_has_no_axe_violations_and_a_named_group", async () => {
    permission("notAsked");
    const h = mount(<NotificationsSection />);
    await flush();
    const group = h.host.querySelector('[role="group"]');
    expect(group?.getAttribute("aria-label")).toBeTruthy();
    expect(await axeFindings(h.host)).toEqual([]);
  });

  it("the_permission_status_is_a_polite_live_region", async () => {
    permission("granted");
    const h = mount(<NotificationsSection />);
    await flush();
    const status = h.host.querySelector('[role="status"]');
    expect(status?.textContent).toContain("OS notifications are on");
    expect(status?.getAttribute("aria-live") ?? "polite").toBe("polite");
  });

  it("not_now_keeps_focus_in_the_section", async () => {
    permission("notAsked");
    const h = mount(<NotificationsSection />);
    await flush();
    const notNow = button(h.host, "Not now");
    act(() => notNow?.focus());
    await act(async () => notNow?.click());
    expect(h.host.querySelector('[data-testid="notify-permission-card"]')).toBeNull();
    expect(document.activeElement).not.toBe(document.body);
    expect(h.host.contains(document.activeElement)).toBe(true);
  });

  it("allow_keeps_focus_and_says_busy_while_the_os_prompt_is_open", async () => {
    permission("notAsked");
    let answer: (p: NotifyPermission) => void = () => {};
    vi.spyOn(bridge.notify, "permissionRequest").mockImplementation(() => new Promise((r) => (answer = r)));
    const h = mount(<NotificationsSection />);
    await flush();
    const allow = button(h.host, "Allow");
    act(() => allow?.focus());
    await act(async () => allow?.click());
    expect(h.host.querySelector('[role="group"]')?.getAttribute("aria-busy")).toBe("true");
    await act(async () => answer("granted"));
    await flush();
    expect(h.host.querySelector('[data-testid="notify-permission-card"]')).toBeNull();
    expect(h.host.contains(document.activeElement)).toBe(true);
    expect(h.host.querySelector('[role="status"]')?.textContent).toContain("OS notifications are on");
  });
});
