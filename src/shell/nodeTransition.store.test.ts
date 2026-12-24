// Slow graceful shutdown, delayed service replies and member intent. No native process is touched.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { node, custody } = vi.hoisted(() => ({
  node: { stop: vi.fn(), start: vi.fn(), startIpfs: vi.fn(), armMining: vi.fn(), lastCrash: vi.fn() },
  custody: { lock: vi.fn(), status: vi.fn() },
}));
vi.mock("../bridge", () => ({ bindSimHost: () => {}, bridge: { mode: "tauri", node, custody } }));
vi.mock("../bridge/mode", () => ({ BRIDGE_MODE: "tauri", assertSimAllowed: () => {} }));
import { Store } from "./store";

function setup() {
  const store = new Store();
  store.setState({ node: "stalled", nodeIntent: "run" });
  store["nodeStallConfirmedAt"] = performance.now();
  vi.spyOn(store, "refreshNode").mockResolvedValue(undefined);
  vi.spyOn(store, "save").mockImplementation(() => {});
  return {
    store,
    tick: () => store["checkNodeLiveness"](),
    arm: () => store["armProducer"](),
  };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.resetAllMocks();
  node.stop.mockResolvedValue(undefined);
  node.start.mockResolvedValue(undefined);
  node.startIpfs.mockResolvedValue(undefined);
  node.lastCrash.mockResolvedValue(null);
});
afterEach(() => {
  vi.clearAllTimers();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("Node transition ownership", () => {
  it("never restarts from a stale or missing stalled sample", async () => {
    const { store, tick } = setup();
    vi.advanceTimersByTime(16_000);
    await tick();
    store["nodeStallConfirmedAt"] = null;
    await tick();
    expect(node.stop).not.toHaveBeenCalled();
    expect(node.start).not.toHaveBeenCalled();
    expect(store["nodeStallCycles"]).toBe(0);
  });

  it.each(["started", "refused", "lost"])("orders duplicate Stop taps after a deferred Start (%s)", async outcome => {
    const { store, tick } = setup();
    store.setState({ node: "off" });
    let settle!: () => void;
    node.start.mockReturnValueOnce(new Promise<void>((resolve, reject) => {
      settle = () => outcome === "started" ? resolve() : reject(outcome === "lost" ? "read: TimedOut" : "service refused");
    }));
    const start = store.startNode();
    const first = store.stopNode();
    const second = store.stopNode();
    expect(store.state.nodeIntent).toBe("stopped");
    expect(store.save).toHaveBeenCalled();
    expect(node.stop).not.toHaveBeenCalled();
    expect(await store.startNode()).toContain("in progress");
    await tick();
    expect(node.stop).not.toHaveBeenCalled();
    settle();
    const [launch, stopped, duplicate] = await Promise.all([start, first, second]);
    expect(node.start).toHaveBeenCalledTimes(1);
    expect(node.stop).toHaveBeenCalledTimes(1);
    expect(store.state.nodeIntent).toBe("stopped");
    expect(duplicate).toBe(stopped);
    if (outcome === "lost") {
      expect(launch).toBe("read: TimedOut");
      expect(stopped).toContain("unconfirmed");
      expect(store.state.toast).toContain("unconfirmed");
      expect(await store.startNode()).toContain("not confirmed");
    } else {
      expect(launch).toBe(outcome === "started" ? null : "service refused");
      expect(stopped).toBeNull();
      expect(store.state.node).toBe("off");
    }
  });

  it("keeps one stop across overlapping watchdog ticks, then restarts exactly once", async () => {
    const { store, tick, arm } = setup();
    node.stop.mockImplementationOnce(() => new Promise((resolve) => setTimeout(resolve, 31_000)));
    const first = tick();
    await vi.advanceTimersByTimeAsync(30_000);
    await tick();
    store.setState({ node: "off" }); // supervisor already taken, child still stopping
    await tick();
    expect(await store.startNode()).toContain("in progress");
    expect(await arm()).toBe(false);
    expect(node.armMining).not.toHaveBeenCalled();
    expect(node.stop).toHaveBeenCalledTimes(1);
    expect(node.start).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1_000);
    await first;
    expect(node.start).toHaveBeenCalledTimes(1);
    expect(store.state.nodeIntent).toBe("run");
  });

  it("a member Stop takes precedence over the watchdog's pending restart", async () => {
    const { store, tick } = setup();
    node.stop.mockImplementationOnce(() => new Promise((resolve) => setTimeout(resolve, 31_000)));
    const first = tick();
    const manual = store.stopNode();
    expect(store.state.nodeIntent).toBe("stopped");
    expect(store.state.node).toBe("stalled");
    await vi.advanceTimersByTimeAsync(31_000);
    await first;
    expect(await manual).toBeNull();
    expect(node.stop).toHaveBeenCalledTimes(1);
    expect(node.start).not.toHaveBeenCalled();
    expect(store.state.nodeIntent).toBe("stopped");
    expect(store.state.node).toBe("off");
  });

  it.each(["read: operation would block", "read: TimedOut", "the service closed the connection",
    new Error('command "node_stop" timed out after 60000ms')])("holds a lost stop reply even after an off poll: %s", async (error) => {
    const { store, tick } = setup();
    node.stop.mockRejectedValueOnce(error);
    await tick();
    expect(store.state.node).toBe("stalled");
    expect(store.state.toast).toContain("unconfirmed");
    await tick();
    store.setState({ node: "off" });
    await tick();
    expect(await store.startNode()).toContain("not confirmed");
    expect(await store.stopNode()).toBe(error instanceof Error ? error.message : error);
    expect(node.stop).toHaveBeenCalledTimes(1);
    expect(node.start).not.toHaveBeenCalled();
    expect(node.startIpfs).not.toHaveBeenCalled();
  });

  it("does not start on a definite stop refusal, and permits an explicit confirmed stop", async () => {
    const { store, tick } = setup();
    node.stop.mockRejectedValueOnce("service refused");
    await tick();
    await tick();
    expect(node.stop).toHaveBeenCalledTimes(1);
    expect(node.start).not.toHaveBeenCalled();
    expect(await store.stopNode()).toBeNull();
    expect(node.stop).toHaveBeenCalledTimes(2);
    expect(store.state.nodeIntent).toBe("stopped");
  });

  it("does not undo a member Stop while waiting for a crash record", async () => {
    const { store, tick } = setup();
    store.setState({ node: "off" });
    node.lastCrash.mockImplementationOnce(() => new Promise((resolve) => setTimeout(resolve, 100)));
    const first = tick();
    await store.stopNode();
    await vi.advanceTimersByTimeAsync(100);
    await first;
    expect(node.start).not.toHaveBeenCalled();
  });

  it("coalesces the arm paths and suppresses watchdog recovery after an unknown reply, but allows Stop", async () => {
    const { store, arm, tick } = setup();
    node.armMining.mockImplementationOnce(() => new Promise((_, reject) => setTimeout(() => reject("read: timed out"), 45_000)));
    const first = arm();
    expect(await arm()).toBe(false);
    await tick();
    await vi.advanceTimersByTimeAsync(45_000);
    expect(await first).toBe(false);
    expect(await arm()).toBe(false);
    await tick();
    expect(node.armMining).toHaveBeenCalledTimes(1);
    expect(node.stop).not.toHaveBeenCalled();
    expect(await store.stopNode()).toBeNull();
    expect(node.stop).toHaveBeenCalledTimes(1);
  });

  it("still retries a gate that genuinely answered false", async () => {
    const { arm } = setup();
    node.armMining.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    expect(await arm()).toBe(false);
    expect(await arm()).toBe(true);
  });

  it("refreshes the actual lock status on a follow timeout without claiming success or rearming", async () => {
    const { store, arm, tick } = setup();
    store.setState({ custodyLock: "unlocked" });
    custody.lock.mockImplementationOnce(() => new Promise((_, reject) => setTimeout(() => reject("read: TimedOut"), 45_000)));
    custody.status.mockResolvedValue({ unlocked: false, autolockMins: 5 });
    const lock = store.custodyLock();
    await store.custodyLock();
    expect(store.state.toast).toBeNull();
    await vi.advanceTimersByTimeAsync(45_000);
    await lock;
    expect(custody.lock).toHaveBeenCalledTimes(1);
    expect(store.state.custodyLock).toBe("locked");
    expect(store.state.toast).toContain("Could not confirm");
    expect(await arm()).toBe(false);
    await tick();
    expect(node.stop).not.toHaveBeenCalled();
    expect(node.armMining).not.toHaveBeenCalled();
  });

  it("holds automatic and manual retries after a lost start reply", async () => {
    const { store, tick } = setup();
    store.setState({ node: "off" });
    node.start.mockRejectedValueOnce("read: TimedOut");
    expect(await store.startNode()).toBe("read: TimedOut");
    expect(store.state.toast).toContain("unconfirmed");
    await tick();
    expect(await store.startNode()).toContain("not confirmed");
    expect(node.start).toHaveBeenCalledTimes(1);
  });
});
