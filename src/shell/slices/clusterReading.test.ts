// WP 068-4. A cached connection cannot become current just by reopening the view.
import { afterEach, describe, expect, it, vi } from "vitest";
import { bridge } from "../../bridge";
import type { ClusterPeer } from "../../bridge/domains";
import { clusterSlice, selectClusterGroup } from "./cluster";

const initial = clusterSlice.get();
afterEach(() => {
  vi.restoreAllMocks();
  clusterSlice.set(initial);
  clusterSlice.set({ peersReadAt: undefined });
});

describe("cluster peer receipt time", () => {
  it("clears the previous group's devices and ignores a late reply even after returning to it", async () => {
    let finish!: (rows: ClusterPeer[]) => void;
    const old = new Promise<ClusterPeer[]>(resolve => { finish = resolve; });
    vi.spyOn(bridge.cluster, "status").mockImplementation(async groupId => ({ groupId, online: 1, total: 1, sharedFiles: [] }));
    vi.spyOn(bridge.cluster, "peers").mockReturnValueOnce(old).mockResolvedValue([{ address: "current", online: true }]);
    clusterSlice.set({ selectedId: "a", peersReadAt: 1, memberDevices: [{ member: "a", role: "member", online: true, devices: [] }] });
    const slow = selectClusterGroup("a");
    expect(clusterSlice.get().peersReadAt).toBeUndefined();
    const next = selectClusterGroup("b");
    expect(clusterSlice.get().memberDevices).toEqual([]);
    expect(clusterSlice.get().peersReadAt).toBeUndefined();
    await next;
    await selectClusterGroup("a");
    const snapshot = clusterSlice.get();
    expect(snapshot.peersReadAt).toBeGreaterThan(1);
    finish([{ address: "stale", online: true }]);
    await slow;
    expect(clusterSlice.get()).toBe(snapshot);
    expect(snapshot.peers[0].address).toBe("current");
  });
});
