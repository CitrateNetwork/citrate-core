// L3-WP17 (part a): Log out passes axe-core in each placement (onboarding spine, app, compact
// sidebar icon), the compact icon keeps the accessible name "Log out", and a failed logout is
// announced as an alert.
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../../a11y/axeHarness";
import { LogoutButton } from "./LogoutButton";

afterEach(() => cleanupMounted());

const s = { signedIn: true, authEmail: "dana@example.org", stage: "done", s1: "done" } as const;
const ok = { authLogout: async () => {}, setState: () => {}, save: () => {} };
const failing = { authLogout: async () => Promise.reject(new Error("offline")), setState: () => {}, save: () => {} };

describe("LogoutButton accessibility (L3-WP17)", () => {
  it("each_placement_has_no_axe_violations", async () => {
    for (const props of [{ placement: "onboarding" as const }, { placement: "app" as const }, { placement: "app" as const, compact: true }, { placement: "app" as const, compact: true, onDark: true }]) {
      const m = mount(<LogoutButton store={ok as never} s={s as never} {...props} />);
      expect(await axeFindings(m.host), JSON.stringify(props)).toEqual([]);
      m.unmount();
    }
  });

  it("compact_icon_keeps_the_name_log_out", () => {
    const m = mount(<LogoutButton store={ok as never} s={s as never} placement="app" compact />);
    const b = m.host.querySelector("button");
    expect(b?.getAttribute("aria-label")).toBe("Log out");
    expect(b?.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
  });

  it("a_failed_logout_is_an_alert", async () => {
    const m = mount(<LogoutButton store={failing as never} s={s as never} placement="app" />);
    await act(async () => m.host.querySelector("button")?.click());
    expect(m.host.querySelector('[role="alert"]')?.textContent).toBe("Could not log out. Try again.");
    expect(await axeFindings(m.host)).toEqual([]);
  });
});
