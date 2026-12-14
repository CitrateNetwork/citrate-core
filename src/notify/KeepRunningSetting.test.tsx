// L3-WP16 part b: the "Keep running in the menu bar" switch reads and saves the Rust-owned
// setting through bridge.notify, shows nothing it does not know, and says when it cannot.
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount } from "../a11y/axeHarness";
import { KEEP_RUNNING_HINT, KEEP_RUNNING_LABEL, KeepRunningSetting } from "./KeepRunningSetting";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

afterEach(() => {
  cleanupMounted();
  document.body.innerHTML = "";
});

const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });
const box = (host: HTMLElement) => host.querySelector<HTMLInputElement>("#keep-running-toggle")!;

describe("KeepRunningSetting", () => {
  it("shows the saved value once read, and is disabled until then", async () => {
    let resolve!: (v: { keepRunning: boolean }) => void;
    const notify = { trayPrefsGet: vi.fn(() => new Promise<{ keepRunning: boolean }>((r) => (resolve = r))), trayPrefsSet: vi.fn() };
    const m = mount(<KeepRunningSetting notify={notify} />);
    expect(box(m.host).disabled).toBe(true);
    await act(async () => resolve({ keepRunning: true }));
    expect(box(m.host).disabled).toBe(false);
    expect(box(m.host).checked).toBe(true);
    expect(m.host.textContent).toContain(KEEP_RUNNING_LABEL);
  });

  it("saves the member's choice and shows what was saved", async () => {
    const notify = {
      trayPrefsGet: vi.fn(async () => ({ keepRunning: true })),
      trayPrefsSet: vi.fn(async (p: { keepRunning: boolean }) => p),
    };
    const m = mount(<KeepRunningSetting notify={notify} />);
    await flush();
    await act(async () => box(m.host).click());
    await flush();
    expect(notify.trayPrefsSet).toHaveBeenCalledWith({ keepRunning: false });
    expect(box(m.host).checked).toBe(false);
  });

  it("a failed save keeps the last confirmed value and explains the failure", async () => {
    const notify = {
      trayPrefsGet: vi.fn(async () => ({ keepRunning: true })),
      trayPrefsSet: vi.fn(async () => { throw new Error("could not save the menu bar setting: disk full"); }),
    };
    const m = mount(<KeepRunningSetting notify={notify} />);
    await flush();
    await act(async () => box(m.host).click());
    await flush();
    expect(notify.trayPrefsSet).toHaveBeenCalledWith({ keepRunning: false });
    expect(box(m.host).checked).toBe(true);
    expect(m.host.querySelector('[role="status"]')?.textContent).toContain("could not save");
  });

  it("a failed read says why and offers no guess", async () => {
    const notify = { trayPrefsGet: vi.fn(async () => { throw new Error("the menu bar setting could not be read: bad"); }), trayPrefsSet: vi.fn() };
    const m = mount(<KeepRunningSetting notify={notify} />);
    await flush();
    expect(box(m.host).disabled).toBe(true);
    expect(m.host.querySelector('[role="status"]')?.textContent).toContain("could not be read");
  });

  it("says what keeps running and how to stop it, with no em-dash", () => {
    expect(KEEP_RUNNING_HINT).toContain("keep running");
    expect(KEEP_RUNNING_HINT).toContain("Quit");
    expect(KEEP_RUNNING_HINT + KEEP_RUNNING_LABEL).not.toMatch(/—/);
  });

  it("has no axe findings", async () => {
    const notify = { trayPrefsGet: vi.fn(async () => ({ keepRunning: true })), trayPrefsSet: vi.fn() };
    const m = mount(<KeepRunningSetting notify={notify} />);
    await flush();
    expect(await axeFindings(m.host)).toEqual([]);
  });
});
