// L0-WP07g: per-lane launch hooks. Store.start() runs every lane's hooks once, right after
// syncHermesTerminal, in lane order (L0 to L9, then registration order), and one lane's failure
// never stops another lane's hook or the launch.
import { afterEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { LAUNCH_LANES, launchHooksOf, onLaunch, resetLaunchHooksForTest, runLaunchHooks } from "./registry";

afterEach(() => resetLaunchHooksForTest());

const fakeStore = {} as never;

describe("L0-WP07g launch hooks", () => {
  it("runs every hook once, in lane order, then registration order", async () => {
    const seen: string[] = [];
    onLaunch("L4", () => void seen.push("L4a"));
    onLaunch("L1", () => void seen.push("L1a"));
    onLaunch("L1", async () => {
      await Promise.resolve();
      seen.push("L1b");
    });
    onLaunch("L0", () => void seen.push("L0a"));
    const failures = await runLaunchHooks(fakeStore);
    expect(seen).toEqual(["L0a", "L1a", "L1b", "L4a"]);
    expect(failures).toEqual([]);
    expect(launchHooksOf("L1")).toHaveLength(2);
    expect(LAUNCH_LANES).toEqual(["L0", "L1", "L2", "L3", "L4", "L5", "L6", "L7", "L8", "L9"]);
  });

  it("isolates a lane's failure: a throw or a rejection is reported with its lane, the rest still run", async () => {
    const seen: string[] = [];
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    onLaunch("L1", () => {
      throw new Error("boom");
    });
    onLaunch("L2", () => Promise.reject(new Error("later")));
    onLaunch("L3", () => void seen.push("L3"));
    const failures = await runLaunchHooks(fakeStore);
    expect(seen).toEqual(["L3"]);
    expect(failures.map((f) => [f.lane, f.message])).toEqual([
      ["L1", "boom"],
      ["L2", "later"],
    ]);
    expect(err).toHaveBeenCalledTimes(2);
    err.mockRestore();
  });

  it("refuses a lane that is not L0 to L9 and a hook that is not a function", () => {
    expect(() => onLaunch("L10" as never, () => {})).toThrow(/lane/);
    expect(() => onLaunch("L1", undefined as never)).toThrow(/function/);
  });

  it("Store.start runs the hooks right after syncHermesTerminal, and loads every lane file", () => {
    const store = readFileSync(join(__dirname, "../store.ts"), "utf8");
    const start = store.slice(store.indexOf("  start(): void {"));
    const sync = start.indexOf("void this.syncHermesTerminal();");
    const run = start.indexOf("void runLaunchHooks(this);");
    expect(sync).toBeGreaterThan(0);
    expect(run).toBeGreaterThan(sync);
    expect(start.slice(sync, run).split("\n").filter((l) => l.trim() && !l.trim().startsWith("//"))).toHaveLength(1);
    const index = readFileSync(join(__dirname, "index.ts"), "utf8");
    for (let n = 0; n <= 9; n++) expect(index).toContain(`import "./l${n}";`);
  });
});
