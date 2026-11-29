// L3-WP11 (and the WP10 hook it needs): high-control mode is a device-scoped preference, off by
// default, persisted through the L0 slice registry, and reactive for every surface that reads it
// (the setup pill counts high-control-only cards only while it is on).
import { act, createElement } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const KEY = "citrate-core.v60.l3.highcontrol";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeEach(() => {
  localStorage.clear();
  vi.resetModules();
});

describe("high control", () => {
  it("default_off", async () => {
    const { highControl } = await import("./highControl");
    expect(highControl()).toBe(false);
  });

  it("registered_in_device_scope", async () => {
    const { registeredSlices } = await import("./slices/registry");
    await import("./highControl");
    const reg = registeredSlices().find((r) => r.id === "l3.highControl");
    expect(reg?.lane).toBe("L3");
    expect(reg?.persist).toEqual({ scope: "device", keys: ["on"], storageKey: KEY });
    expect(reg?.sealed).toBeFalsy();
  });

  it("toggle_persists", async () => {
    const first = await import("./highControl");
    first.setHighControl(true);
    expect(first.highControl()).toBe(true);
    expect(JSON.parse(localStorage.getItem(KEY) ?? "{}")).toEqual({ on: true });

    vi.resetModules();
    const relaunched = await import("./highControl");
    expect(relaunched.highControl()).toBe(true);
    relaunched.setHighControl(false);
    vi.resetModules();
    expect((await import("./highControl")).highControl()).toBe(false);
  });

  it("a_tampered_saved_value_stays_off", async () => {
    for (const bad of ['{"on":"yes"}', '{"on":1}', '"true"', "not json", '{"on":null}']) {
      localStorage.setItem(KEY, bad);
      vi.resetModules();
      expect((await import("./highControl")).highControl(), bad).toBe(false);
    }
  });

  it("set_takes_only_a_real_boolean", async () => {
    const { highControl, setHighControl } = await import("./highControl");
    setHighControl("yes" as unknown as boolean);
    expect(highControl()).toBe(false);
    setHighControl(1 as unknown as boolean);
    expect(highControl()).toBe(false);
  });

  it("useHighControl_reactive", async () => {
    const { useHighControl, setHighControl } = await import("./highControl");
    const { mount, cleanupMounted } = await import("../a11y/axeHarness");
    function Probe() {
      return createElement("span", { "data-testid": "hc" }, useHighControl() ? "on" : "off");
    }
    const m = mount(createElement(Probe));
    const text = () => m.host.querySelector('[data-testid="hc"]')?.textContent;
    expect(text()).toBe("off");
    act(() => setHighControl(true));
    expect(text()).toBe("on");
    act(() => setHighControl(false));
    expect(text()).toBe("off");
    cleanupMounted();
  });
});
