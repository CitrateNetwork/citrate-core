// L3-WP10 step 2: the high-control toggle, in Settings › App (and the account menu). Off by
// default; turning it on shows advanced tabs and high-control-only setup cards (useHighControl).
import { act } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanupMounted, mount } from "../a11y/axeHarness";
import { freshState } from "./state";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
});
afterEach(() => {
  cleanupMounted();
  document.body.innerHTML = "";
});

describe("HighControlToggle", () => {
  it("default_off_and_labelled", async () => {
    const { HighControlToggle } = await import("./highControlToggle");
    const m = mount(<HighControlToggle />);
    const sw = m.host.querySelector<HTMLInputElement>('input[role="switch"]');
    expect(sw?.checked).toBe(false);
    expect(sw?.labels?.[0]?.textContent).toContain("High-control mode");
    expect(m.host.textContent).toMatch(/advanced/i);
  });

  it("follows_the_mode_when_it_changes_elsewhere", async () => {
    const { HighControlToggle } = await import("./highControlToggle");
    const { setHighControl } = await import("./highControl");
    const m = mount(<HighControlToggle />);
    act(() => setHighControl(true));
    expect(m.host.querySelector<HTMLInputElement>('input[role="switch"]')?.checked).toBe(true);
  });

  it("settings_app_section_has_the_toggle", async () => {
    const { Settings } = await import("../surfaces/Settings");
    const { store } = await import("./store");
    const html = renderToStaticMarkup(<Settings store={store} s={{ ...freshState("p1"), stage: "done", sSec: "app" }} sections={["app"]} />);
    expect(html).toContain('data-testid="high-control-toggle"');
    expect(html).toContain("High-control mode");
  });
});
