// WP 068-4. Fixtures stay at the read boundary. The panel has no write action.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { bridge } from "../bridge";
import type { RoundDetail } from "../bridge/lanes/l8";
import { TrainingFlow, nodeReading } from "./TrainingFlow";
import { entry, listed, ROUND_STATES } from "./fixtures/trainTogether";
import { trainTogetherSlice, type TrainTogetherState } from "./together/trainTogetherSlice";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const now = 1_790_000_100_000;
const running = { node: "synced" as const, nodeStatusAt: now, peers: 3, height: 440, nodeSyncState: null, nodeBlocked: null };
const inputs = { datasets: 2, recordedFiles: 7, loadError: null, appliesOnRestart: true, settings: { enabled: true, changedAtMs: null } };
const detail: RoundDetail = {
  entry: entry(), listed: true, mine: [],
  coordinator: { leased: 6, submitted: 4, verified: 3, rejected: 1, bundlePublished: false, readAt: now / 1000 },
  frl: { unknown: "no ledger answer" },
};
let root: Root;
let host: HTMLDivElement;
const go = vi.fn();
const text = () => host.textContent ?? "";
async function show(rounds: TrainTogetherState["rounds"]) {
  await act(async () => {
    trainTogetherSlice.set({ rounds });
    root.render(<TrainingFlow node={running} go={go} />);
  });
}
beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(now);
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  vi.spyOn(bridge.flRounds, "trajectoryStatus").mockResolvedValue(inputs);
  vi.spyOn(bridge.trainTogether, "roundDetail").mockResolvedValue(detail);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  trainTogetherSlice.set({ rounds: { status: "notRead" } });
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("Orchard training inventory", () => {
  it("keeps signed counts, onboard inputs and node peers distinct even with a missing ledger", async () => {
    const plan = vi.spyOn(bridge.flRounds, "plan");
    const apply = vi.spyOn(bridge.trainTogether, "apply");
    await show(ROUND_STATES.openTerms);
    expect(text()).toContain("2 training sets");
    for (const bit of ["Coordinator report", "6 leased", "4 submitted", "3 verified", "1 rejected"]) expect(text()).toContain(bit);
    expect(host.querySelectorAll(".of-bar i")).toHaveLength(4);
    expect(text()).toContain("Ledger unknown");
    expect(text()).toContain("3 direct peers");
    expect(text()).toContain("Requested data · text");
    expect(text()).not.toContain("Training started");
    expect(plan).not.toHaveBeenCalled();
    expect(apply).not.toHaveBeenCalled();
    const summary = host.querySelector("summary")!;
    await act(async () => summary.click());
    expect(host.querySelector("details")?.open).toBe(false);
    await act(async () => { vi.advanceTimersByTime(65_000); });
    expect(host.querySelector("details")?.open).toBe(false);
    expect(text()).toContain("Stale reading");
    expect(text()).not.toContain("3 direct peers");
    expect(bridge.trainTogether.roundDetail).toHaveBeenCalledTimes(1);
    await act(async () => summary.click());
    await act(async () => host.querySelector("button")!.click());
    expect(go).toHaveBeenCalledWith("node/machines");
  });

  it("preserves zero counts only on successful reads and suppresses a failed settings fallback", async () => {
    vi.mocked(bridge.flRounds.trajectoryStatus).mockResolvedValueOnce({ ...inputs, datasets: 0 });
    await show({ status: "ready", value: listed([]) });
    expect(text()).toContain("0 training sets");
    expect(text()).toContain("No rounds listed");
    vi.mocked(bridge.flRounds.trajectoryStatus).mockResolvedValueOnce({ ...inputs, loadError: "private path", datasets: 0 });
    await show(ROUND_STATES.unreachable);
    expect(text()).toContain("Unreachable");
    expect(text()).toContain("Local data could not be read");
    expect(text()).not.toMatch(/private path|0 training sets/);
    expect(bridge.trainTogether.roundDetail).not.toHaveBeenCalled();
  });

  it.each(["notPublished", "notTrusted", "networkNotReady", "loading", "failed"])("does not ask for detail on %s", async key => {
    await show(ROUND_STATES[key]);
    expect(bridge.trainTogether.roundDetail).not.toHaveBeenCalled();
    expect(text()).not.toMatch(/No rounds listed|0 listed rounds/);
  });

  it("rejects an expired catalog, and never substitutes an old coordinator count for a fresh ledger", async () => {
    vi.mocked(bridge.trainTogether.roundDetail).mockResolvedValue({
      ...detail,
      coordinator: { leased: 9, submitted: 7, verified: 3, rejected: 0, readAt: now / 1000 - 3601, bundlePublished: false },
      frl: { status: "accepted", block: 42 },
    });
    await show(ROUND_STATES.openTerms);
    expect(text()).toContain("Stale coordinator report");
    expect(text()).toContain("accepted at block 42");
    expect(text()).not.toContain("9 leased");
    await act(async () => { vi.advanceTimersByTime(3_605_000); });
    expect(text()).toContain("Stale list");
    expect(host.querySelector("select")).toBeNull();
  });

  it("ignores a late detail for the previous round", async () => {
    let resolve!: (detail: RoundDetail) => void;
    const old = new Promise<RoundDetail>(done => { resolve = done; });
    const second = entry({ roundId: "next", title: "Next round", dataClass: "images" });
    vi.mocked(bridge.trainTogether.roundDetail).mockReturnValueOnce(old).mockResolvedValueOnce({
      ...detail, entry: second, coordinator: { unknown: "private diagnostic" }, frl: { status: "rejected", block: 87 },
    });
    await show({ status: "ready", value: listed([entry(), second]) });
    const select = host.querySelector("select")!;
    await act(async () => { select.value = "next"; select.dispatchEvent(new Event("change", { bubbles: true })); });
    await act(async () => { resolve(detail); await old; });
    expect(text()).toContain("Requested data · images");
    expect(text()).toContain("Coordinator counts unknown");
    expect(text()).toContain("rejected at block 87");
    expect(text()).not.toMatch(/private diagnostic|6 leased/);
  });

  it("does not label missing, paused, stale or unresponsive local RPC as a connected node", () => {
    expect(nodeReading({ ...running, nodeStatusAt: null }, now).value).toBe("Unknown");
    expect(nodeReading({ ...running, node: "off" }, now).value).toBe("Node offline");
    expect(nodeReading({ ...running, node: "paused" }, now).value).toBe("Node paused");
    expect(nodeReading({ ...running, height: 0 }, now).value).toBe("Starting");
    expect(nodeReading(running, now + 60_001).value).toBe("Stale reading");
    expect(nodeReading({ ...running, peers: 0, peersRead: true }, now).value).toBe("0 direct peers");
    expect(nodeReading({ ...running, peers: 0, peersRead: false }, now).value).toBe("Unknown");
    expect(nodeReading({ ...running, peers: 0 }, now).value).toBe("Unknown");
    expect(nodeReading({ ...running, node: "stalled" }, now).note).toContain("Sync stalled");
  });
});
