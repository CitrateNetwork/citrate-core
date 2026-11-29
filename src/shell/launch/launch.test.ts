// L0-WP07g: per-lane launch hooks. Store.start() runs every lane's hooks once, right after
// syncHermesTerminal, in lane order (L0 to L9, then registration order), and one lane's failure
// never stops another lane's hook or the launch.
import { afterEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { LAUNCH_LANES, LAUNCH_HOOK_BUDGET_MS, launchHooksOf, onLaunch, resetLaunchHooksForTest, runLaunchHooks } from "./registry";

afterEach(() => resetLaunchHooksForTest());

const fakeStore = {} as never;

describe("L0-WP07g launch hooks", () => {
  it("runs every hook once: lanes start in lane order, a lane's hooks in registration order", async () => {
    const seen: string[] = [];
    onLaunch("L4", () => void seen.push("L4a"));
    onLaunch("L1", () => void seen.push("L1a"));
    onLaunch("L1", async () => {
      await Promise.resolve();
      seen.push("L1b");
    });
    onLaunch("L0", () => void seen.push("L0a"));
    const failures = await runLaunchHooks(fakeStore);
    // Lanes do not wait for each other (#1137 review B1), so L1's async second hook may finish after
    // L4's; the first hook of each lane starts in lane order and L1b follows L1a.
    expect(seen.filter((x) => x.endsWith("a"))).toEqual(["L0a", "L1a", "L4a"]);
    expect(seen.indexOf("L1b")).toBeGreaterThan(seen.indexOf("L1a"));
    expect([...seen].sort()).toEqual(["L0a", "L1a", "L1b", "L4a"]);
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

  it("a hook that never settles does not hold back another lane's hooks (#1137 review B1)", async () => {
    const seen: string[] = [];
    onLaunch("L1", () => new Promise<void>(() => {}));
    onLaunch("L3", () => void seen.push("L3"));
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    const run = runLaunchHooks(fakeStore, { budgetMs: 20 });
    await new Promise((r) => setTimeout(r, 0));
    expect(seen).toEqual(["L3"]);
    expect(await run).toEqual([{ lane: "L1", message: "did not finish within 20 ms" }]);
    err.mockRestore();
  });

  it("starts the lanes in lane order and keeps registration order inside a lane", async () => {
    const seen: string[] = [];
    let release!: () => void;
    onLaunch("L1", () => {
      seen.push("L1a start");
      return new Promise<void>((r) => (release = r));
    });
    onLaunch("L1", () => void seen.push("L1b"));
    onLaunch("L2", () => void seen.push("L2a"));
    const run = runLaunchHooks(fakeStore);
    await new Promise((r) => setTimeout(r, 0));
    expect(seen).toEqual(["L1a start", "L2a"]);
    release();
    expect(await run).toEqual([]);
    expect(seen).toEqual(["L1a start", "L2a", "L1b"]);
  });

  it("reports a hook still pending after the budget as a failure of its lane, and the lane's next hook runs", async () => {
    vi.useFakeTimers();
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const seen: string[] = [];
      onLaunch("L1", () => new Promise<void>(() => {}));
      onLaunch("L1", () => void seen.push("L1b"));
      onLaunch("L5", () => void seen.push("L5"));
      const run = runLaunchHooks(fakeStore);
      await vi.advanceTimersByTimeAsync(LAUNCH_HOOK_BUDGET_MS - 1);
      expect(seen).toEqual(["L5"]);
      await vi.advanceTimersByTimeAsync(1);
      const failures = await run;
      expect(seen).toEqual(["L5", "L1b"]);
      expect(failures).toEqual([{ lane: "L1", message: `did not finish within ${LAUNCH_HOOK_BUDGET_MS} ms` }]);
      expect(err).toHaveBeenCalledTimes(1);
    } finally {
      err.mockRestore();
      vi.useRealTimers();
    }
  });

  it("each lane file registers only under its own lane (#1137 review N2)", () => {
    for (let n = 0; n <= 9; n++) {
      const src = readFileSync(join(__dirname, `l${n}.ts`), "utf8");
      const code = src
        .split("\n")
        .filter((l) => !l.trim().startsWith("//"))
        .join("\n");
      for (const m of code.matchAll(/onLaunch\s*\(\s*([^,)]*)/g)) expect(m[1].trim(), `l${n}.ts`).toBe(`"L${n}"`);
      expect(code, `l${n}.ts`).not.toMatch(/runLaunchHooks|resetLaunchHooksForTest/);
    }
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
