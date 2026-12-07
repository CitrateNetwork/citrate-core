// L1-WP08 (planset v060, lanes/L1_AGENT_RUNTIME.md WP08, D1): Hermes starts by itself at launch,
// once the terminal-setting sync has settled, unless the member stopped it. The member's Start and
// Stop (Agent, Node › Services, the chat's Start) set the intent; it survives a relaunch.
import { describe, it, expect, vi, afterEach, beforeEach } from "vitest";
import { bridge } from "../../bridge";
import { agentSlice, startRuntime, stopRuntime } from "./agent";
import { hermesRunningSlice } from "./hermesRunning";
import {
  AUTOSTART_BACKOFF_MS,
  HERMES_INTENT_STORAGE_KEY,
  autostartHermes,
  hermesIntent,
  setHermesIntent,
  whenHermesStartsSettle,
  type AutostartDeps,
} from "./agentRuntimeIntent";

afterEach(() => vi.restoreAllMocks());
beforeEach(() => {
  setHermesIntent("run");
  hermesRunningSlice.set({ starting: 0 });
  agentSlice.set({ busy: false, error: null, attached: agentSlice.get().attached.map((r) => ({ ...r, state: "off", error: null })) });
});

function deps(over: Partial<AutostartDeps> = {}): AutostartDeps & { log: string[] } {
  const log: string[] = [];
  return {
    log,
    settled: async () => {
      log.push("settled");
    },
    start: vi.fn(async () => {
      log.push("start");
      return null;
    }),
    running: () => false,
    starting: () => false,
    wait: vi.fn(async (ms: number) => {
      log.push(`wait ${ms}`);
    }),
    notify: vi.fn((msg: string) => {
      log.push(`notify ${msg}`);
    }),
    ...over,
  };
}

describe("L1-WP08 Hermes auto-start", () => {
  it("starts_hermes_after_terminal_sync: the start waits for the terminal sync to settle", async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const d = deps({ settled: () => gate });
    const run = autostartHermes(d);
    await Promise.resolve();
    expect(d.start).not.toHaveBeenCalled();
    release();
    expect(await run).toBe("started");
    expect(d.start).toHaveBeenCalledTimes(1);
  });

  it("whenHermesStartsSettle resolves only once no Hermes start or restart is in flight", async () => {
    hermesRunningSlice.set({ starting: 1 });
    let done = false;
    const p = whenHermesStartsSettle().then(() => (done = true));
    await Promise.resolve();
    expect(done).toBe(false);
    hermesRunningSlice.set({ starting: 0 });
    await p;
    expect(done).toBe(true);
  });

  it("does_not_start_when_intent_stopped", async () => {
    setHermesIntent("stopped");
    const d = deps();
    expect(await autostartHermes(d)).toBe("stopped_by_member");
    expect(d.start).not.toHaveBeenCalled();
  });

  it("an already running Hermes is not started again", async () => {
    const d = deps({ running: () => true });
    expect(await autostartHermes(d)).toBe("already_running");
    expect(d.start).not.toHaveBeenCalled();
  });

  it("failure_backoff_then_fallback_notice_once: three tries with backoff, then one notice", async () => {
    const d = deps({ start: vi.fn(async () => "llama-server is not running") });
    expect(await autostartHermes(d)).toBe("failed");
    expect(d.start).toHaveBeenCalledTimes(3);
    expect((d.wait as ReturnType<typeof vi.fn>).mock.calls.map((c) => c[0])).toEqual(AUTOSTART_BACKOFF_MS.slice(0, 2));
    expect(d.notify).toHaveBeenCalledTimes(1);
    expect((d.notify as ReturnType<typeof vi.fn>).mock.calls[0][0]).toContain("llama-server is not running");
  });

  it("a Stop pressed during the backoff ends the retries without a notice", async () => {
    const d = deps({
      start: vi.fn(async () => "not yet"),
      wait: vi.fn(async () => {
        setHermesIntent("stopped");
      }),
    });
    expect(await autostartHermes(d)).toBe("stopped_by_member");
    expect(d.start).toHaveBeenCalledTimes(1);
    expect(d.notify).not.toHaveBeenCalled();
  });

  it("no_double_start_with_ui_tap: a start already in flight from a tap is not a failure", async () => {
    let running = false;
    const d = deps({
      start: vi.fn(async () => {
        running = true; // the tap's start brought it up
        return "the app already has Hermes starting or running";
      }),
      running: () => running,
    });
    expect(await autostartHermes(d)).toBe("started");
    expect(d.start).toHaveBeenCalledTimes(1);
    expect(d.notify).not.toHaveBeenCalled();
  });

  it("a start still in flight from a tap after the last try is left to it, with no notice (reviewer-H on #1339)", async () => {
    const d = deps({
      start: vi.fn(async () => "the app already has Hermes starting or running"),
      starting: () => true,
    });
    expect(await autostartHermes(d)).toBe("left_to_member_start");
    expect(d.notify).not.toHaveBeenCalled();
  });

  it("stop_button_sets_intent_stopped and start_button_sets_intent_run", async () => {
    vi.spyOn(bridge.agentHarness, "stop").mockResolvedValue(undefined);
    vi.spyOn(bridge.agentHarness, "start").mockResolvedValue(undefined);
    vi.spyOn(bridge.agentHarness, "status").mockResolvedValue({ running: true, skills: 0, pendingApprovals: 0 });
    vi.spyOn(bridge.agentHarness, "skills").mockResolvedValue([]);
    vi.spyOn(bridge.agentHarness, "pendingApprovals").mockResolvedValue([]);
    vi.spyOn(bridge.agentHarness, "registrySkills").mockResolvedValue([]);
    await stopRuntime("hermes");
    expect(hermesIntent()).toBe("stopped");
    await startRuntime("hermes");
    expect(hermesIntent()).toBe("run");
  });

  it("the intent is kept on this device under its own v60 key", () => {
    expect(HERMES_INTENT_STORAGE_KEY).toBe("citrate-core.v60.l1.hermes-intent");
    setHermesIntent("stopped");
    expect(JSON.parse(localStorage.getItem(HERMES_INTENT_STORAGE_KEY) ?? "{}")).toEqual({ intent: "stopped" });
  });
});
