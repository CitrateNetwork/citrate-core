// Group selections and pending UI replies are scoped to the authenticated session.
import { afterEach, expect, it, vi } from "vitest";
import { bridge } from "../../bridge";
import type { ClusterMemberDevices, Group, DeviceLinks } from "../../bridge/domains";
import { store } from "../store";
import { storeInternals } from "../storeInternals";
import { applyAuthStatus, endSession } from "../actions/l3/auth";
import { addAndShareFile, revokeMyDevice, clusterSlice, loadMyDevices, importDeviceCode, shareMyDeviceLinks, loadClusterGroups, loadMemberDevices, joinCluster, leaveCluster, shareClusterFile, selectClusterGroup, prepareRevokeDevice, reloadCluster } from "./cluster";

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

const devices = (id: string) => ({ thisDevice: id, links: [], revoked: [] });

it("an older device read cannot overwrite a successful import", async () => {
  let finish!: (rows: DeviceLinks) => void;
  vi.spyOn(bridge.cluster, "myDevices").mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  vi.spyOn(bridge.cluster, "importDeviceLink").mockResolvedValue(devices("newer"));
  vi.spyOn(bridge.groups, "list").mockResolvedValue([]);
  const first = loadMyDevices();
  await importDeviceCode("import");
  finish(devices("older"));
  await first;
  expect(clusterSlice.get().myDevices).toEqual(devices("newer"));
});

it.each(["success", "failure"])("late device %s cannot change the next account's list or start sharing", async result => {
  signIn("device-A");
  let finish!: () => void;
  const delayed = new Promise<DeviceLinks>((resolve, reject) => {
    finish = () => result === "success" ? resolve(devices("old")) : reject(new Error("old error"));
  });
  vi.spyOn(bridge.cluster, "myDevices").mockReturnValueOnce(delayed);
  vi.spyOn(bridge.cluster, "importDeviceLink").mockReturnValueOnce(delayed);
  vi.spyOn(bridge.groups, "list").mockResolvedValue([]);
  vi.spyOn(bridge.cluster, "devices").mockResolvedValue([]);
  const pending = Promise.all([loadMyDevices(), importDeviceCode("old")]);
  signIn("device-B");
  clusterSlice.set({ selectedId: group.id, myDevices: devices("current"), error: "current" });
  finish();
  expect((await pending)[1]).toBe(false);
  expect(clusterSlice.get()).toMatchObject({ myDevices: devices("current"), error: "current" });
  expect(bridge.groups.list).not.toHaveBeenCalled();
  expect(bridge.cluster.devices).not.toHaveBeenCalled();
});

it.each(["list", "offer", "send", "mark"])("stops further device sharing after a switch during %s", async step => {
  signIn("share-A");
  let release!: () => void;
  const delay = new Promise<void>(resolve => { release = resolve; });
  const seen: string[] = [];
  const pause = async (at: string) => {
    seen.push(at);
    if (step === at) await delay;
  };
  vi.spyOn(bridge.groups, "list").mockImplementation(async () => {
    await pause("list");
    return [group, { ...group, id: "second" }];
  });
  vi.spyOn(bridge.cluster, "deviceLinksShareOffer").mockImplementation(async () => {
    await pause("offer");
    return { digest: "d".repeat(64), body: "attestation" };
  });
  vi.spyOn(bridge.groups, "send").mockImplementation(() => pause("send"));
  vi.spyOn(bridge.cluster, "deviceLinksMarkShared").mockImplementation(() => pause("mark"));
  const pending = shareMyDeviceLinks();
  await vi.waitFor(() => expect(seen).toContain(step));
  signIn("share-B");
  release();
  await pending;
  expect(seen).toEqual(["list", "offer", "send", "mark"].slice(0, ["list", "offer", "send", "mark"].indexOf(step) + 1));
});

it.each(["expiry", "sign-out"])("a delayed add and revocation cannot start sharing after %s begins", async transition => {
  signIn("returning");
  clusterSlice.set({ selectedId: group.id });
  const prepared = { confirmId: "accepted", device: "d", statement: "Remove device", confirmBy: 100 };
  vi.spyOn(bridge.cluster, "revokeDevicePrepare").mockResolvedValue(prepared);
  await prepareRevokeDevice("d");
  let release!: () => void;
  const waiting = new Promise<void>(resolve => { release = resolve; });
  vi.spyOn(bridge.storage, "add").mockReturnValueOnce(waiting.then(() => ({ cid: "file", sizeBytes: 1 })));
  vi.spyOn(bridge.cluster, "revokeDevice").mockReturnValueOnce(waiting.then(() => devices("old")));
  vi.spyOn(bridge.cluster, "shareFile").mockResolvedValue(undefined);
  vi.spyOn(bridge.groups, "list").mockResolvedValue([]);
  vi.spyOn(bridge.auth, "logout").mockReturnValueOnce(waiting);
  const pending = Promise.all([addAndShareFile(group.id, "/sample"), revokeMyDevice()]);
  expect(bridge.storage.add).toHaveBeenCalledOnce();
  expect(bridge.cluster.revokeDevice).toHaveBeenCalledWith(prepared.confirmId);
  storeInternals(store).claimSession.recovery.prompted = false;
  const ending = transition === "expiry" ? endSession(store, "notUnlocked") : store.authLogout();
  expect(clusterSlice.get().selectedId).toBeNull();
  if (transition === "expiry") signIn("returning");
  release();
  await Promise.all([pending, ending]);
  expect(bridge.cluster.shareFile).not.toHaveBeenCalled();
  expect(bridge.groups.list).not.toHaveBeenCalled();
  expect(clusterSlice.get()).toMatchObject({ myDevices: null, revoking: null, sharing: null });
});

it("a pending removal confirmation expires even when the same member returns", async () => {
  signIn("same");
  vi.spyOn(bridge.cluster, "revokeDevicePrepare").mockResolvedValue({
    confirmId: "expired", device: "d", statement: "Remove device", confirmBy: 100,
  });
  vi.spyOn(bridge.cluster, "revokeDevice").mockResolvedValue(devices("removed"));
  await prepareRevokeDevice("d");
  expect(clusterSlice.get().revokePrepared?.confirmId).toBe("expired");
  storeInternals(store).claimSession.recovery.prompted = false;
  endSession(store, "notUnlocked");
  signIn("same");
  await revokeMyDevice();
  expect(bridge.cluster.revokeDevice).not.toHaveBeenCalled();
  expect(clusterSlice.get().revokePrepared).toBeNull();
});
