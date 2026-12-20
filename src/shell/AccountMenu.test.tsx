// L3-WP10 / L3-WP11 step 2: the account menu in the shell header. It names who is signed in
// (store.identity()), carries the high-control toggle (src/shell/highControl.ts, the only UI that
// turns the mode on besides Settings › App) and Log out (L3-WP02 LogoutButton). A disclosure: the
// button says whether it is open, Escape closes it and puts focus back on the button.
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { freshState, type AppState } from "./state";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const identity = { name: "Dana Okafor", initials: "DO", email: "dana@example.org", sub: "s", wallet: "0x1", tier: "pilot", role: "member", org: null, real: true };
const store = { identity: () => identity, authLogout: vi.fn(async () => {}), setState: vi.fn(), save: vi.fn(), go: vi.fn() };
const s: AppState = { ...freshState("p1"), signedIn: true, authEmail: identity.email, stage: "done" };

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
  store.authLogout.mockClear();
});
afterEach(() => {
  cleanupMounted();
  document.body.innerHTML = "";
});

async function open() {
  const { AccountMenu } = await import("./AccountMenu");
  const hc = await import("./highControl");
  const m = mount(<AccountMenu store={store} s={s} />);
  const trigger = m.host.querySelector<HTMLButtonElement>("button[aria-expanded]");
  expect(trigger).not.toBeNull();
  act(() => trigger?.click());
  return { m, trigger: trigger as HTMLButtonElement, hc };
}

describe("AccountMenu", () => {
  it("closed_until_opened_and_names_the_member", async () => {
    const { AccountMenu } = await import("./AccountMenu");
    const m = mount(<AccountMenu store={store} s={s} />);
    const trigger = m.host.querySelector<HTMLButtonElement>("button[aria-expanded]");
    expect(trigger?.getAttribute("aria-expanded")).toBe("false");
    expect(trigger?.getAttribute("aria-label")).toBe("Account: Dana Okafor");
    expect(m.host.querySelector('[role="switch"]')).toBeNull();
    act(() => trigger?.click());
    expect(trigger?.getAttribute("aria-expanded")).toBe("true");
    expect(m.host.textContent).toContain("Dana Okafor");
    expect(m.host.textContent).toContain("dana@example.org");
  });

  it("account_menu_has_logout", async () => {
    const { m } = await open();
    const logout = m.host.querySelector<HTMLButtonElement>('[data-logout="app"]');
    expect(logout?.textContent).toBe("Log out");
    await act(async () => logout?.click());
    // L3-WP08c: Log out asks first (it says what signing out removes); the member confirms.
    expect(store.authLogout).not.toHaveBeenCalled();
    const confirm = Array.from(m.host.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')).find((b) => (b.textContent ?? "").trim() === "Log out and remove");
    await act(async () => confirm?.click());
    expect(store.authLogout).toHaveBeenCalledTimes(1);
  });

  it("high_control_toggle_turns_the_mode_on_and_off", async () => {
    const { m, hc } = await open();
    const sw = m.host.querySelector<HTMLInputElement>('[role="switch"]');
    expect(sw?.checked).toBe(false);
    expect(hc.highControl()).toBe(false);
    act(() => sw?.click());
    expect(hc.highControl()).toBe(true);
    expect(sw?.checked).toBe(true);
    expect(JSON.parse(localStorage.getItem("citrate-core.v60.l3.highcontrol") ?? "{}")).toEqual({ on: true });
    act(() => sw?.click());
    expect(hc.highControl()).toBe(false);
  });

  it("escape_closes_and_returns_focus", async () => {
    const { m, trigger } = await open();
    const sw = m.host.querySelector<HTMLInputElement>('[role="switch"]');
    sw?.focus();
    act(() => {
      sw?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(trigger);
  });

  it("panel_sits_below_every_scrim", async () => {
    const { m } = await open();
    const panel = m.host.querySelector<HTMLElement>('[role="group"][aria-label="Account"]');
    expect(Number(panel?.style.zIndex)).toBeLessThan(50);
  });

  it("no_axe_violations_open", async () => {
    const { m } = await open();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  // 0.6.4 (UX-DECLUTTER-064): the shell header hands the sync chip and the setup pill to the menu.
  it("status_children_show_under_the_name_only_while_open", async () => {
    const { AccountMenu } = await import("./AccountMenu");
    const m = mount(
      <AccountMenu store={store} s={s}>
        <button type="button" data-testid="child-chip">
          synced · 12
        </button>
      </AccountMenu>,
    );
    expect(m.host.querySelector('[data-testid="child-chip"]')).toBeNull();
    act(() => m.host.querySelector<HTMLButtonElement>("button[aria-expanded]")?.click());
    const status = m.host.querySelector('[data-testid="account-menu-status"]');
    expect(status?.querySelector('[data-testid="child-chip"]')?.textContent).toBe("synced · 12");
    // Under the name and email, above the high-control toggle.
    const name = [...m.host.querySelectorAll("span")].find((e) => e.textContent === "Dana Okafor")!;
    expect(name.compareDocumentPosition(status!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(status!.compareDocumentPosition(m.host.querySelector('[role="switch"]')!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("without_children_no_status_row", async () => {
    const { m } = await open();
    expect(m.host.querySelector('[data-testid="account-menu-status"]')).toBeNull();
  });
});
