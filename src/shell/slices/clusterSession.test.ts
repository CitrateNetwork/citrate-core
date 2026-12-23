// Group selections and pending UI replies are scoped to the authenticated session.
import { afterEach, expect, it, vi } from "vitest";
import { bridge } from "../../bridge";
import type { ClusterMemberDevices, Group } from "../../bridge/domains";
import { store } from "../store";
import { applyAuthStatus } from "../actions/l3/auth";
import { clusterSlice, loadClusterGroups, loadMemberDevices, joinCluster, leaveCluster, shareClusterFile, selectClusterGroup, prepareRevokeDevice, reloadCluster } from "./cluster";

const group: Group = { id: "g", name: "Old lab", members: [], owner: "", kind: "channel" };
const signIn = (sub: string) => applyAuthStatus(store, { signedIn: true, sub, tier: null, role: null, org: null, kycStatus: null });
const initial = clusterSlice.get();
afterEach(() => {
  vi.restoreAllMocks();
  clusterSlice.set({ ...initial, peersReadAt: undefined });
});

it.each(["sign-out", "account switch"])("drops a group snapshot and late results on %s", async transition => {
  signIn("A");
  clusterSlice.set({
    groups: [group], selectedId: group.id, joined: [group.id], peersReadAt: Date.now(),
    status: { groupId: group.id, online: 1, total: 1, sharedFiles: ["file"] },
    peers: [{ address: "peer", online: true }],
    memberDevices: [{ member: "peer", role: "member", online: true, devices: [] }],
  });
  let finish!: (groups: Group[]) => void;
  vi.spyOn(bridge.groups, "list").mockReturnValueOnce(new Promise<Group[]>(resolve => { finish = resolve; }));
  const pending = loadClusterGroups();
  if (transition === "sign-out") {
    vi.spyOn(bridge.auth, "logout").mockResolvedValue(undefined);
    await store.authLogout();
  } else signIn("B");
  finish([group]);
  await pending;
  expect(clusterSlice.get()).toMatchObject({
    groups: [], selectedId: null, joined: [], peersReadAt: undefined, status: null, peers: [], memberDevices: [],
  });
});

it("ignores a device label and Join completion even if the next account opens the same group", async () => {
  signIn("A");
  clusterSlice.set({ selectedId: group.id });
  let devices!: (rows: ClusterMemberDevices[]) => void;
  let join!: () => void;
  vi.spyOn(bridge.cluster, "devices").mockReturnValueOnce(new Promise<ClusterMemberDevices[]>(resolve => { devices = resolve; }));
  vi.spyOn(bridge.cluster, "join").mockReturnValueOnce(new Promise<void>(resolve => { join = resolve; }));
  vi.spyOn(bridge.cluster, "status").mockRejectedValue(new Error("unexpected re-selection"));
  vi.spyOn(bridge.cluster, "peers").mockResolvedValue([]);
  const pending = Promise.all([loadMemberDevices(group.id), joinCluster(group.id)]);
  signIn("B");
  clusterSlice.set({ selectedId: group.id });
  devices([{ member: "old", role: "member", online: true, devices: [] }]);
  join();
  await pending;
  expect(clusterSlice.get().memberDevices).toEqual([]);
  expect(clusterSlice.get().joined).toEqual([]);
  expect(bridge.cluster.status).not.toHaveBeenCalled();
});

function groupReads() {
  vi.spyOn(bridge.cluster, "status").mockImplementation(async groupId => ({ groupId, online: 0, total: 0, sharedFiles: [] }));
  vi.spyOn(bridge.cluster, "peers").mockResolvedValue([]);
}

it.each(["join", "leave", "shareFile"] as const)("a delayed %s cannot navigate away from a newly selected group", async action => {
  groupReads();
  await selectClusterGroup("a");
  let finish!: () => void;
  vi.spyOn(bridge.cluster, action).mockReturnValueOnce(new Promise<void>(resolve => { finish = resolve; }));
  const pending = action === "join" ? joinCluster("a") : action === "leave" ? leaveCluster("a") : shareClusterFile("a", "file");
  await selectClusterGroup("b");
  finish();
  await pending;
  expect(clusterSlice.get().selectedId).toBe("b");
  expect(clusterSlice.get().joining).toBe(false);
  expect(clusterSlice.get().sharing).toBeNull();
});

it("a delayed A device read cannot replace a newer A read after A to B to A", async () => {
  groupReads();
  await selectClusterGroup("a");
  let finish!: (rows: ClusterMemberDevices[]) => void;
  const row = (member: string) => ({ member, role: "member", online: true, devices: [] });
  vi.spyOn(bridge.cluster, "devices")
    .mockReturnValueOnce(new Promise<ClusterMemberDevices[]>(resolve => { finish = resolve; }))
    .mockResolvedValueOnce([row("current")]);
  const old = loadMemberDevices("a");
  await selectClusterGroup("b");
  await selectClusterGroup("a");
  await loadMemberDevices("a");
  finish([row("previous")]);
  await old;
  expect(clusterSlice.get().memberDevices).toEqual([row("current")]);
});

it("refreshes the device labels with the peer snapshot, clearing them on failure", async () => {
  groupReads();
  await selectClusterGroup("a");
  clusterSlice.set({ memberDevices: [{ member: "previous", role: "member", online: true, devices: [] }] });
  vi.spyOn(bridge.cluster, "devices").mockRejectedValue(new Error("unavailable"));
  await reloadCluster();
  expect(clusterSlice.get().memberDevices).toEqual([]);
});

it("clears both displayed and pending removal confirmations on an account switch", async () => {
  signIn("A");
  const prepared = { confirmId: "sample", device: "d", statement: "Remove device", confirmBy: 100 };
  let finish!: (p: typeof prepared) => void;
  vi.spyOn(bridge.cluster, "revokeDevicePrepare").mockResolvedValueOnce(prepared)
    .mockReturnValueOnce(new Promise<typeof prepared>(resolve => { finish = resolve; }));
  await prepareRevokeDevice("d");
  signIn("B");
  expect(clusterSlice.get().revokePrepared).toBeNull();
  const pending = prepareRevokeDevice("d");
  signIn("C");
  finish(prepared);
  await pending;
  expect(clusterSlice.get().revokePrepared).toBeNull();
});
