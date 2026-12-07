// L1-WP21 part b2 (PRIV-A interface 2026-11-30T07:33Z; L0-WP10y): Hermes terminal commands stay
// OFF by default (owner 2026-10-19), with one exception: on the FIRST launch of a new install whose
// first run granted the default workspace folder (workspace_default_status: granted and
// freshDefault), the switch starts on. A stored choice always wins, and core's TerminalStatus is
// still what the next sync follows.
import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it } from "vitest";
import { applyFirstLaunchTerminal, firstLaunchTerminal } from "./terminalFirstLaunch";
import { STORAGE_KEY, loadState, storedHas } from "./state";

const ws = (granted: boolean, freshDefault: boolean) => ({ path: "/home/m/Citrate Workspace", granted, freshDefault });

describe("the terminal switch on the first launch", () => {
  beforeEach(() => localStorage.clear());

  it("is on only for a first launch whose first run granted the workspace folder", () => {
    expect(firstLaunchTerminal(false, ws(true, true))).toBe(true);
  });

  it("changes nothing when a choice is stored, the grant is not the first run's, or nothing was granted", () => {
    expect(firstLaunchTerminal(true, ws(true, true))).toBeNull();
    expect(firstLaunchTerminal(false, ws(true, false))).toBeNull();
    expect(firstLaunchTerminal(false, ws(false, true))).toBeNull();
    expect(firstLaunchTerminal(false, null)).toBeNull();
  });

  it("knows whether the saved state holds a terminal choice", () => {
    expect(storedHas("hermesTerminal")).toBe(false);
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ hermesSidecarLoop: true }));
    expect(storedHas("hermesTerminal")).toBe(false);
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ hermesTerminal: false }));
    expect(storedHas("hermesTerminal")).toBe(true);
    localStorage.setItem(STORAGE_KEY, "{not json");
    expect(storedHas("hermesTerminal")).toBe(false);
  });

  it("loadState still starts the switch off (the default is applied by the store, not by the state)", () => {
    expect(loadState().hermesTerminal).toBe(false);
  });

  it("applies the value through the store's setter, and stays quiet when the read fails", async () => {
    const set: boolean[] = [];
    await applyFirstLaunchTerminal(async () => ws(true, true), (on) => set.push(on));
    await applyFirstLaunchTerminal(async () => ws(true, false), (on) => set.push(on));
    await applyFirstLaunchTerminal(async () => { throw new Error("no core"); }, (on) => set.push(on));
    expect(set).toEqual([true]);
  });

  it("R1 C1: the webview's stored choice lost, core's choice present, the switch stays as core has it", async () => {
    // localStorage was reset after the member turned the terminal off; core still holds the choice
    // (hermes/terminal-settings.json), so workspace_default_status answers freshDefault false
    // (#1411) and nothing turns the switch on.
    localStorage.clear();
    expect(storedHas("hermesTerminal")).toBe(false);
    const set: boolean[] = [];
    await applyFirstLaunchTerminal(async () => ws(true, false), (on) => set.push(on));
    expect(set).toEqual([]);
    expect(firstLaunchTerminal(storedHas("hermesTerminal"), ws(true, false))).toBeNull();
  });

  it("the store applies it once, before it first sends the switch to core", () => {
    const src = readFileSync("src/shell/store.ts", "utf8");
    const body = src.slice(src.indexOf("private async syncHermesTerminal()"));
    const apply = body.indexOf("applyFirstLaunchTerminal(");
    expect(apply).toBeGreaterThan(0);
    expect(apply).toBeLessThan(body.indexOf("syncTerminalAccess("));
    expect(body.slice(0, apply)).toMatch(/if \(this\.terminalFirstLaunchPending\) \{\s*this\.terminalFirstLaunchPending = false;/);
    expect(src).toMatch(/this\.terminalFirstLaunchPending = !storedHas\("hermesTerminal"\)/);
  });
});
