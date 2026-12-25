import { describe, expect, it } from "vitest";
import { dashboardReadings } from "./dashboardReadings";
import { SYNC_SPLIT } from "./node/nodeWords";
import { LOCAL_FRESH_MS as FRESH_MS } from "../shell/syncProgress";
const sample = { node: "syncing", nodeStatusAt: 1000, peers: 0, peersRead: true, height: 120,
  syncProgress: { kind: "syncing", local: 120, head: 130, behind: 10, phase: "estimating", rate: null, etaSec: null } } as const;
it("does not turn a known disagreement healthy solely as the RPC reading expires", () => {
  const s = { ...sample, node: "synced" as const, nodeStatusAt: 60_000, peers: 4, peerTips: [120,120,120,120],
    syncProgress: { kind: "synced" as const, local: 120, head: 98, headAgeMs: 59_000 } };
  for (const now of [60_000, 61_000, 61_001]) {
    expect(dashboardReadings(s, now)).toMatchObject({ sync: "Checking network readings", healthy: false });
  }
  expect(dashboardReadings({ ...s, syncProgress: { ...s.syncProgress, head: 120, headAgeMs: 0 } }, 61_001))
    .toMatchObject({ sync: "Synced", healthy: true });
});
describe("Network dashboard", () => {
  it("distinguishes startup, a measured zero and a failed peer read", () => {
    expect(dashboardReadings({ ...sample, nodeStatusAt: null }, 2000)).toMatchObject({ local: null, peers: null });
    expect(dashboardReadings({ ...sample, height: 0 }, 2000).peers).toBeNull();
    expect(dashboardReadings(sample, 2000)).toMatchObject({ local: 120, peers: 0, sync: expect.stringContaining("10 blocks behind") });
    expect(dashboardReadings({ ...sample, peersRead: false }, 2000).peers).toBeNull();
  });
  it("expires cached vitals and restores them only on a fresh poll", () => {
    expect(dashboardReadings(sample, 1001 + FRESH_MS)).toEqual({ local: null, peers: null, sync: "Status unavailable", stale: true, healthy: false });
    expect(dashboardReadings({ ...sample, nodeStatusAt: FRESH_MS, peers: 4 }, FRESH_MS+1002).peers).toBe(4);
    expect(dashboardReadings({ ...sample, node: "off" }, 1010)).toMatchObject({ local: null, peers: null, sync: "Node off" });
  });
  it("honors node recovery and conflicting peer views even at the public head", () => {
    const current = { ...sample, node: "validating", peers: 3, syncProgress: { kind: "synced", local: 120, head: 121 } } as const;
    expect(dashboardReadings(current, 1001).healthy).toBe(true);
    expect(dashboardReadings({ ...current, peerTips: [150, 148] }, 1001)).toMatchObject({ sync: SYNC_SPLIT, healthy: false });
    expect(dashboardReadings({ ...current, nodeSyncState: {
      state: "wedged", reason: null, forkDepth: 7, appliedHeight: 120, highestSeen: 121,
    } }, 1001)).toMatchObject({ sync: expect.stringContaining("Wedged"), healthy: false });
  });
  it("does not use progress for another height", () => {
    expect(dashboardReadings({ ...sample, height: 800 }, 1001).sync).toBe("Waiting for network head");
    expect(dashboardReadings({ ...sample, syncProgress: { kind: "synced", local: 120, head: 121 } }, 1001).sync).toBe("Synced");
  });
});

it("does not relabel an older RPC result with the newest local timestamp", async () => {
  const { SyncTracker } = await import("../shell/syncProgress");
  let now = 1000;
  const tracker = new SyncTracker(() => now);
  tracker.fold(98, async () => 98);
  await Promise.resolve();
  now += 22_000;
  const syncProgress = tracker.fold(120, async () => 120);
  const state = { ...sample, peers: 4, peerTips: [120,120,120,120], nodeStatusAt: now };
  expect(dashboardReadings({ ...state, syncProgress }, now)).toMatchObject({ sync: "Checking network readings", healthy: false });
  await Promise.resolve();
  expect(dashboardReadings({ ...state, syncProgress: tracker.fold(120, async () => 120) }, now + 1).healthy).toBe(true);
});
