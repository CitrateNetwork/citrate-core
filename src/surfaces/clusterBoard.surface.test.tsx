// 0.5.4 FL design, board 04 (Groups › Cluster): one test per StateMatrix "Cluster" state, rendered
// against the real slices with the bridge and the fleet commands stubbed. Every value on screen comes
// from a stubbed source; nothing is drawn that the source did not say.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import * as flags from "../shell/flags";
import { Cluster, NOT_REPORTED_REASON } from "./Cluster";
import { ShareFileSheet } from "./groups/GroupSheets";
import { bridge } from "../bridge";
import { freshState } from "../shell/state";
import { clusterSlice } from "../shell/slices/cluster";
import { groupsSlice } from "../shell/slices/groups";
import { sampleReport } from "../shell/slices/tierTestReport";
import type { Store } from "../shell/store";
import type { ClusterPeer, Group, GroupMember, MeshStatus } from "../bridge/domains";
import { invalidateGroupActivitySession } from "./groups/groupActivity";
import type { FleetApi, FleetDevice } from "../bridge/tauri/fleet";
import { NO_ROUNDS_REASON, GIB } from "./clusterBoard";
import shippedBook from "../../src-tauri/addresses/40204.json";
import r1007Book from "../fl/fixtures/r1007-book.json";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// Native groups_list only returns an ID and a name. Labels come from groups_roster.
const GROUP: Group = { id: "g-ol", name: "Orchard Lab", owner: "", kind: "channel", members: [] };
const MESH_ON: MeshStatus = { on: true, source: "default", signedOff: true, note: "On after sign-off." };
const MESH_OFF: MeshStatus = { on: false, source: "off", signedOff: true, note: "Off on this machine." };
const UNSIGNED: MeshStatus = { on: false, source: "off", signedOff: false, note: "Waiting for sign-off." };

let host: HTMLDivElement;
let root: Root;

function fleet(over: Partial<FleetApi> = {}): FleetApi {
  return {
    probe: async () => ({ device: { deviceId: "d", label: "Studio", tier: "T2", role: "heavy" }, tier: sampleReport({ facts: { os: "linux", arch: "x86_64", totalRamBytes: 128 * GIB, unifiedMemory: false, gpuVramBytes: 24 * GIB, diskFreeBytes: null } }) }),
    setLabel: vi.fn(),
    roster: async () => [] as FleetDevice[],
    setDiscovery: async (enabled) => ({ enabled }),
    browse: async () => [],
    createLink: async () => ({ link: "citrate://pair?c=abc", qr: { size: 2, rows: ["10", "01"] }, expiresAt: Date.now() / 1000 + 600, hints: [] }),
    inspectLink: vi.fn(),
    joinLink: vi.fn(),
    tailscale: vi.fn(),
    ...over,
  } as FleetApi;
}

function stubBridge(peers: ClusterPeer[], mesh: MeshStatus) {
  vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP]);
  vi.spyOn(bridge.groups, "roster").mockResolvedValue([]);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  vi.spyOn(bridge.cluster, "status").mockResolvedValue({ groupId: GROUP.id, online: peers.filter((p) => p.online).length, total: peers.length, sharedFiles: [] });
  vi.spyOn(bridge.cluster, "peers").mockResolvedValue(peers);
  vi.spyOn(bridge.cluster, "devices").mockResolvedValue([]);
  vi.spyOn(bridge.cluster, "myDevices").mockResolvedValue({ thisDevice: null, links: [], revoked: [] });
  vi.spyOn(bridge.cluster, "meshStatus").mockResolvedValue(mesh);
  vi.spyOn(bridge.cluster, "deviceLinksShareOffer").mockResolvedValue(null);
}

async function mount(api: FleetApi, desktop = true, viewer: string | null = null) {
  const store = { toast: () => {}, linkThisDevice: vi.fn(), clearPendingPairLink: vi.fn() } as unknown as Store;
  const s = { ...freshState("p1"), signedIn: !!viewer, authSub: viewer };
  await act(async () => root.render(<Cluster store={store} s={s} fleet={api} desktop={desktop} />));
  // Let the loads settle.
  for (let i = 0; i < 4; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
}

const text = () => host.textContent ?? "";
const byTest = (id: string) => host.querySelector(`[data-testid="${id}"]`);
const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === label) as HTMLButtonElement | undefined;

beforeEach(() => {
  vi.restoreAllMocks();
  groupsSlice.set({ groups: [GROUP], selectedId: GROUP.id });
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  groupsSlice.set({ groups: [], selectedId: null });
  clusterSlice.set({ groups: [], selectedId: null, peers: [], peersReadAt: undefined, status: null, mesh: null, memberDevices: [], joined: [], myFiles: [], error: null });
});

describe("Groups › Cluster board (StateMatrix: Cluster)", () => {
  beforeEach(() => {
    const original = flags.flag;
    vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" ? false : original(id));
  });

  it("follows the group open in Groups and titles it", async () => {
    stubBridge([], MESH_ON);
    await mount(fleet());
    expect(host.querySelector("h1")?.textContent).toBe("Orchard Lab cluster");
  });

  it("Empty: one machine, no peers yet", async () => {
    stubBridge([], MESH_ON);
    await mount(fleet());
    expect(byTest("cluster-empty")?.textContent).toContain("One machine, no peers yet");
    expect(host.querySelector("svg[role=img]")?.getAttribute("aria-label")).toBe("Cluster map: 1 device, this machine, no peers yet.");
  });

  it("a failed cluster read is unknown with its reason, never an empty cluster", async () => {
    stubBridge([], MESH_ON);
    vi.spyOn(bridge.cluster, "status").mockRejectedValue(new Error("cluster daemon not running"));
    await mount(fleet());
    expect(byTest("cluster-empty")).toBeNull();
    expect(host.querySelector('svg[role="img"]')).toBeNull();
    const reason = "the cluster read failed: cluster daemon not running";
    expect(byTest("cluster-unread")?.getAttribute("aria-label")).toBe(`Cluster map: unknown, ${reason}.`);
    expect(byTest("cluster-unread")?.textContent).toContain("—");
    expect(byTest("devices-unread")?.textContent).toContain(reason);
    expect(byTest("cap-not-reported")?.textContent).toContain("other machines unknown");
    expect(byTest("cap-unread")?.textContent).toContain(reason);
    expect(text()).not.toContain("No other machines in this group yet");
  });

  it("a cluster read still loading is unknown, never an empty cluster", async () => {
    stubBridge([], MESH_ON);
    vi.spyOn(bridge.cluster, "status").mockReturnValue(new Promise(() => {}));
    await mount(fleet());
    expect(byTest("cluster-empty")).toBeNull();
    expect(byTest("cluster-unread")?.textContent).toContain("reading the cluster");
  });

  it("Running: mesh on draws solid and dashed links and the switch is usable", async () => {
    stubBridge([{ address: "0xaa", online: true, link: "direct" }, { address: "0xbb", online: true, link: "relayed" }], MESH_ON);
    await mount(fleet());
    expect(host.querySelector('[data-edge="0xaa"]')?.getAttribute("data-style")).toBe("solid");
    expect(host.querySelector('[data-edge="0xbb"]')?.getAttribute("data-style")).toBe("dashed");
    const sw = byTest("cluster-mesh-switch") as HTMLInputElement;
    expect(sw.checked).toBe(true);
    expect(sw.disabled).toBe(false);
    expect(byTest("cluster-mesh-off")).toBeNull();
  });

  it("Failure: mesh off says so and draws no live edges", async () => {
    stubBridge([{ address: "0xaa", online: true, link: "direct" }], MESH_OFF);
    await mount(fleet());
    expect(byTest("cluster-mesh-off")?.textContent).toContain("Mesh off on this device. Other machines can't reach it");
    expect(host.querySelector("[data-edge]")).toBeNull();
  });

  it("the mesh switch is never a fake toggle: before sign-off it is disabled with its reason", async () => {
    stubBridge([], UNSIGNED);
    await mount(fleet());
    const sw = byTest("cluster-mesh-switch") as HTMLInputElement;
    expect(sw.disabled).toBe(true);
    expect(text()).toContain("once its security review is signed off");
  });

  it("Failure: probe failed names the reason and offers the probe again", async () => {
    stubBridge([], MESH_ON);
    let calls = 0;
    await mount(fleet({ probe: async () => { calls++; throw new Error("driver did not answer in 10 s"); } }));
    const e = byTest("cluster-eligibility")!;
    expect(e.textContent).toContain("Not known");
    expect(e.textContent).toContain("The hardware probe failed: driver did not answer in 10 s");
    expect(byTest("cap-accel")?.textContent).toContain("—");
    await act(async () => button("Run the probe again")!.click());
    expect(calls).toBe(2);
  });

  it("Unavailable: members' machines are dotted and their hardware is — with the reason", async () => {
    stubBridge([{ address: "0xaa", online: true, link: "direct" }], MESH_ON);
    await mount(fleet());
    expect(host.querySelector('[data-node="0xaa"]')?.getAttribute("data-reported")).toBe("no");
    expect(byTest("cap-not-reported")?.textContent).toContain("1 not reported");
    const peerBtn = [...host.querySelectorAll('[role=group] button')].find((b) => b.textContent?.startsWith("0xaa")) as HTMLButtonElement;
    await act(async () => peerBtn.click());
    expect(peerBtn.getAttribute("aria-pressed")).toBe("true");
    expect(byTest("cluster-selected")?.textContent).toContain(NOT_REPORTED_REASON);
  });

  it("Today (the r1007 book, no WorkMarket): eligibility is Not known because Group rounds are not live, with this machine's receipt", async () => {
    stubBridge([], MESH_ON);
    // The today state is the r1007 book (0.5.x); the shipped TOK1B book pins WorkMarket (0.6.0).
    const reads = { codeSize: async () => 100, viewCall: async () => "0x" + "0".repeat(64) };
    const store = { toast: () => {}, linkThisDevice: vi.fn(), clearPendingPairLink: vi.fn() } as unknown as Store;
    await act(async () => root.render(<Cluster store={store} s={freshState("p1")} fleet={fleet()} desktop flNetwork={{ book: r1007Book, reads }} />));
    for (let i = 0; i < 4; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
    const e = byTest("cluster-eligibility")!;
    expect(e.getAttribute("data-kind")).toBe("unknown");
    expect(e.textContent).toContain(NO_ROUNDS_REASON);
    expect(byTest("cap-reported")?.textContent).toContain("1");
    expect(byTest("cap-accel")?.textContent).toContain("24 GiB");
    expect(byTest("cluster-selected")?.textContent).toContain("GPU, 24 GiB memory, 128 GiB RAM");
  });

  it("0.6.0 fixture: a round's requirements give Eligible or a why-not per miss", async () => {
    stubBridge([], MESH_ON);
    const store = { toast: () => {}, linkThisDevice: vi.fn(), clearPendingPairLink: vi.fn() } as unknown as Store;
    await act(async () => root.render(<Cluster store={store} s={freshState("p1")} fleet={fleet()} desktop requirements={{ round: "round 16", minAcceleratorBytes: 48 * GIB }} />));
    for (let i = 0; i < 4; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
    expect(byTest("cluster-eligibility")?.textContent).toContain("needs 48 GiB GPU memory for round 16 (this machine has 24 GiB)");
  });

  it("0.6.0 fixture: with WorkMarket on the network and no requirements read, it does not say rounds are not live", async () => {
    stubBridge([], MESH_ON);
    const book = { addresses: { WorkMarket: "0x" + "1".repeat(40), FederatedRoundLedger: "0x" + "2".repeat(40) } };
    const reads = { codeSize: async () => 100, viewCall: async () => "0x" + "0".repeat(64) };
    const store = { toast: () => {}, linkThisDevice: vi.fn(), clearPendingPairLink: vi.fn() } as unknown as Store;
    await act(async () => root.render(<Cluster store={store} s={freshState("p1")} fleet={fleet()} desktop flNetwork={{ book, reads }} />));
    for (let i = 0; i < 4; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
    const e = byTest("cluster-eligibility")!;
    expect(e.textContent).toContain("No open round's requirements have been read");
    expect(e.textContent).not.toContain(NO_ROUNDS_REASON);
  });

  it("the shipped TOK1B book (WorkMarket and FRL pinned, code at both): it does not say rounds are not live", async () => {
    stubBridge([], MESH_ON);
    const reads = { codeSize: async () => 100, viewCall: async () => "0x" + "0".repeat(64) };
    const store = { toast: () => {}, linkThisDevice: vi.fn(), clearPendingPairLink: vi.fn() } as unknown as Store;
    await act(async () => root.render(<Cluster store={store} s={freshState("p1")} fleet={fleet()} desktop flNetwork={{ book: shippedBook, reads }} />));
    for (let i = 0; i < 4; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
    const e = byTest("cluster-eligibility")!;
    expect(e.textContent).toContain("No open round's requirements have been read");
    expect(e.textContent).not.toContain(NO_ROUNDS_REASON);
  });

  it("outside the desktop app, Add a machine is off and says why", async () => {
    stubBridge([], MESH_ON);
    await mount(fleet(), false);
    expect(button("Add a machine")?.disabled).toBe(true);
    expect(text()).toContain("Adding a machine needs the desktop app.");
  });

  it("copy follows the rules: no exclamation marks, no em dashes in sentences, no earn", async () => {
    stubBridge([{ address: "0xaa", online: false }], MESH_OFF);
    await mount(fleet());
    expect(text()).not.toMatch(/!|\bearn|users\b|USD/i);
    expect(text()).not.toMatch(/\w —|— \w(?!\(not)/);
  });
});

describe("Orchard private mesh projection", () => {
  beforeEach(() => {
    const original = flags.flag;
    vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" || original(id));
  });

  it("only shows an empty roster after a successful read", async () => {
    stubBridge([], MESH_ON);
    await mount(fleet());
    const panel = byTest("orchard-connections")!;
    expect(panel.textContent).toContain("No other peers on this group’s roster.");
    expect(panel.querySelector("svg[role=img]")?.getAttribute("aria-label")).toBe("Cluster map: 1 device, this machine, no peers yet.");
  });

  it.each(["loading", "failure"])("keeps an unavailable roster distinct from zero during %s", async phase => {
    stubBridge([], MESH_ON);
    const status = vi.spyOn(bridge.cluster, "status");
    if (phase === "loading") status.mockReturnValue(new Promise(() => {}));
    else status.mockRejectedValue(new Error("cluster daemon not running"));
    await mount(fleet());
    const panel = byTest("orchard-connections")!;
    expect(panel.querySelector("[role=status]")?.textContent).toContain(phase === "loading" ? "Reading the cluster" : "cluster daemon not running");
    expect(panel.querySelector("svg[role=img]")).toBeNull();
    expect(panel.textContent).not.toContain("No other peers");
    expect(panel.textContent).not.toContain("peers connected");
    expect(byTest("cap-not-reported")?.textContent).toContain("other machines unknown");
  });

  it("distinguishes devices from members, filters by connection and opens the device inspector", async () => {
    stubBridge([
      { address: "0x11", member: "0xa1", online: true, link: "direct" },
      { address: "0x22", member: "A1", online: true, link: "relayed" },
      { address: "0x33", online: false },
    ], MESH_ON);
    vi.mocked(bridge.groups.roster).mockResolvedValue([
      { address: "0xa1", role: "member", name: "Ava", nick: "Mila", nickBy: "0xF2" },
      { address: "f2", role: "owner" },
      { address: "33", role: "member", name: "Kai", nick: "Invalid", nickBy: "0xa1" },
    ]);
    await mount(fleet(), true, "viewer-a");
    expect(bridge.groups.roster).toHaveBeenCalledWith(GROUP.id);
    const panel = byTest("orchard-connections")!;
    expect(panel.textContent).toContain("2 of 3 peers connected · 1 member address online");
    expect(panel.textContent?.match(/Mila/g)).toHaveLength(2);
    expect(panel.textContent).toContain("Nickname set by f2");
    expect(panel.textContent).toContain("Kai");
    expect(panel.textContent).not.toContain("Invalid");
    expect(panel.textContent).toContain("online · through a relay");
    expect(panel.textContent).toContain("authorized · offline");
    const connected = panel.querySelector<HTMLInputElement>("input")!;
    await act(async () => connected.click());
    expect(panel.textContent).not.toContain("authorized · offline");
    const devices = panel.querySelectorAll<HTMLButtonElement>('[aria-label="Group devices"] button');
    expect(devices).toHaveLength(2);
    await act(async () => devices[1].click());
    expect(devices[1].getAttribute("aria-pressed")).toBe("true");
    expect(byTest("cluster-selected")?.textContent).toContain("online · through a relay");
    await act(async () => panel.querySelector("summary")!.click());
    expect(panel.hasAttribute("open")).toBe(false);
  });

  it.each(["signed out", "browser", "unlisted", "unknown"])("skips the name lookup when %s", async condition => {
    stubBridge([{ address: "0x11", member: "0xa1", online: true }], MESH_ON);
    if (condition === "unlisted") vi.mocked(bridge.groups.list).mockResolvedValue([]);
    if (condition === "unknown") vi.mocked(bridge.cluster.peers).mockRejectedValue(new Error("offline"));
    await mount(fleet(), condition !== "browser", condition === "signed out" ? null : "viewer-a");
    expect(bridge.groups.roster).not.toHaveBeenCalled();
  });

  it("falls back to the member address when a new roster read fails", async () => {
    stubBridge([{ address: "0x11", member: "0xa1", online: true }], MESH_ON);
    vi.mocked(bridge.groups.roster)
      .mockResolvedValueOnce([{ address: "a1", role: "member", name: "Mila" }])
      .mockRejectedValueOnce(new Error("roster unavailable"));
    await mount(fleet(), true, "viewer-a");
    const label = () => host.querySelector('[aria-label="Group devices"] button strong')?.textContent;
    expect(label()).toBe("Mila");
    await act(async () => button("Refresh connections")!.click());
    expect(bridge.groups.roster).toHaveBeenCalledTimes(2);
    expect(label()).toBe("0xa1");
    expect(byTest("orchard-connections")?.textContent).toContain("1 of 1 peers connected");
  });

  it.each(["refresh", "group", "account", "sign-out", "invalidation", "expiry", "unmount"])(
    "ignores a late roster after %s", async change => {
      stubBridge([{ address: "0x11", member: "0xa1", online: true }], MESH_ON);
      const other = { ...GROUP, id: "other", name: "Other Lab" };
      vi.mocked(bridge.groups.list).mockResolvedValue([GROUP, other]);
      vi.mocked(bridge.cluster.status).mockImplementation(async groupId => ({ groupId, total: 1, online: 1, sharedFiles: [] }));
      let finish!: (rows: GroupMember[]) => void;
      vi.mocked(bridge.groups.roster)
        .mockReturnValueOnce(new Promise<GroupMember[]>(resolve => { finish = resolve; }))
        .mockResolvedValue([{ address: "a1", role: "member", name: "New name" }]);
      await mount(fleet(), true, "viewer-a");
      expect(bridge.groups.roster).toHaveBeenCalledTimes(1);
      if (change === "account" || change === "sign-out") await mount(fleet(), true, change === "account" ? "viewer-b" : null);
      if (change === "refresh") await act(async () => button("Refresh connections")!.click());
      if (change === "group") {
        const picker = host.querySelector<HTMLSelectElement>('select[aria-label="Group"]')!;
        await act(async () => {
          picker.value = other.id;
          picker.dispatchEvent(new Event("change", { bubbles: true }));
        });
        expect(bridge.groups.roster).toHaveBeenLastCalledWith(other.id);
      }
      if (change === "invalidation") invalidateGroupActivitySession();
      if (change === "expiry") await act(async () => clusterSlice.set({ peersReadAt: Date.now() - 61_000 }));
      if (change === "unmount") await act(async () => root.render(null));
      await act(async () => finish([{ address: "a1", role: "member", name: "Previous name" }]));
      expect(text()).not.toContain("Previous name");
      if (["refresh", "group", "account"].includes(change)) expect(text()).toContain("New name");
      else expect(bridge.groups.roster).toHaveBeenCalledTimes(1);
    },
  );

  it("removes online claims, old edges and the timestamp when the next refresh fails", async () => {
    stubBridge([{ address: "0x11", online: true, link: "direct" }], MESH_ON);
    await mount(fleet());
    expect(clusterSlice.get().peersReadAt).toBeGreaterThan(0);
    expect(byTest("orchard-connections")?.querySelector("[data-edge]")).not.toBeNull();
    vi.mocked(bridge.cluster.peers).mockRejectedValueOnce(new Error("daemon lost"));
    await act(async () => button("Refresh connections")!.click());
    const panel = byTest("orchard-connections")!;
    expect(panel.textContent).toContain("Unknown");
    expect(panel.textContent).not.toContain("peers connected");
    expect(panel.querySelector("[data-edge]")).toBeNull();
    expect(clusterSlice.get().peersReadAt).toBeUndefined();
  });

  it("discards a stale snapshot from both the graph and the selected device", async () => {
    stubBridge([{ address: "0x11", online: true, link: "direct" }], MESH_ON);
    await mount(fleet());
    const panel = byTest("orchard-connections")!;
    await act(async () => panel.querySelector<HTMLButtonElement>('[aria-label="Group devices"] button')!.click());
    expect(byTest("cluster-selected")?.textContent).toContain("online · direct");
    await act(async () => clusterSlice.set({ peersReadAt: Date.now() - 61_000 }));
    expect(panel.textContent).toContain("stale snapshot");
    expect(panel.querySelector("svg")).toBeNull();
    expect(byTest("cluster-selected")?.textContent).not.toContain("online · direct");
  });

  it("never equates an offline mesh or a missing fleet roster with a connected worker", async () => {
    stubBridge([{ address: "0x11", online: true, link: "direct" }], MESH_OFF);
    await mount(fleet({ roster: async () => { throw new Error("unavailable"); } }));
    const panel = byTest("orchard-connections")!;
    expect(panel.textContent).toContain("Mesh off");
    expect(panel.textContent).toContain("Pairing count unknown");
    expect(panel.textContent).not.toContain("online · direct");
    expect(panel.querySelector("[data-edge]")).toBeNull();
  });

  it("shows an unknown reading if the aggregate and peer reads disagree", async () => {
    stubBridge([{ address: "0x11", online: true }], MESH_ON);
    vi.mocked(bridge.cluster.status).mockResolvedValue({ groupId: GROUP.id, total: 1, online: 0, sharedFiles: [] });
    await mount(fleet());
    expect(byTest("orchard-connections")?.textContent).toContain("counts disagree");
    expect(byTest("orchard-connections")?.querySelector("[data-edge]")).toBeNull();
  });
});

describe("cluster group cache", () => {
  it.each([false, true])("hides previous group data and actions until the current list confirms membership (Orchard %s)", async orchard => {
    const original = flags.flag;
    vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" ? orchard : original(id));
    stubBridge([{ address: "0xaabb", online: true }], MESH_ON);
    await mount(fleet(), true, "viewer-a");
    expect(text()).toContain("Orchard Lab");
    expect(button("Join cluster")).toBeDefined();
    let finish!: (groups: Group[]) => void;
    vi.mocked(bridge.groups.list).mockReturnValueOnce(new Promise<Group[]>(resolve => { finish = resolve; }));
    await mount(fleet(), true, "viewer-b");
    expect(text()).not.toContain("Orchard Lab");
    expect(text()).not.toContain("0xaabb");
    expect(button("Join cluster")).toBeUndefined();
    await act(async () => finish([]));
    expect(clusterSlice.get().selectedId).toBeNull();
    expect(text()).not.toContain("0xaabb");
    expect(button("Join cluster")).toBeUndefined();
    expect(button("Refresh connections")?.disabled ?? true).toBe(true);
  });

  it("never follows a chat group the latest cluster list omits", async () => {
    stubBridge([{ address: "0xaabb", online: true }], MESH_ON);
    vi.mocked(bridge.groups.list).mockResolvedValue([]);
    await mount(fleet(), true, "viewer-a");
    expect(bridge.cluster.status).not.toHaveBeenCalled();
    expect(bridge.cluster.devices).not.toHaveBeenCalled();
    expect(button("Join cluster")).toBeUndefined();
    expect(text()).not.toContain("0xaabb");
  });
});

describe("cluster group list lifecycle", () => {
  it("does not clear a newer sharing-sheet selection when a detached list resolves", async () => {
    stubBridge([], MESH_ON);
    let finish!: (rows: Group[]) => void;
    vi.mocked(bridge.groups.list).mockReturnValueOnce(new Promise<Group[]>(resolve => { finish = resolve; }));
    await mount(fleet(), true, "viewer-a");
    await act(async () => root.render(null));
    clusterSlice.set({ selectedId: "sharing-target", joined: ["sharing-target"] });
    await act(async () => finish([]));
    expect(clusterSlice.get().selectedId).toBe("sharing-target");
    expect(clusterSlice.get().joined).toEqual(["sharing-target"]);
    clusterSlice.set({ joined: [] });
  });

  it.each([true, false])("can retry a failed group list without navigating away (Orchard %s)", async orchard => {
    const original = flags.flag;
    vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" ? orchard : original(id));
    stubBridge([], MESH_ON);
    vi.mocked(bridge.groups.list).mockRejectedValueOnce(new Error("list unavailable"));
    await mount(fleet(), true, "viewer-a");
    expect(text()).toContain("Group list unavailable.");
    expect(button("Join cluster")).toBeUndefined();
    await act(async () => button("Retry groups")!.click());
    expect(text()).toContain("Orchard Lab cluster");
    expect(button("Join cluster")).toBeDefined();
  });
});

it("keeps direct GroupSheets selection, Join and explicit file sharing usable without the cluster picker", async () => {
  stubBridge([], MESH_ON);
  const store = { toast: vi.fn() } as unknown as Store;
  const pin = { cid: "pinned-item", sizeBytes: 42, bondSalt: "", pinState: "pinned" as const, addedAt: 1 };
  vi.spyOn(bridge.storage, "list").mockResolvedValue([pin]);
  vi.spyOn(bridge.cluster, "join").mockResolvedValue(undefined);
  const share = vi.spyOn(bridge.cluster, "shareFile").mockResolvedValue(undefined);
  vi.mocked(bridge.cluster.status).mockImplementation(async groupId => ({
    groupId, total: 0, online: 0, sharedFiles: share.mock.calls.length ? [pin.cid] : [],
  }));
  await act(async () => root.render(<ShareFileSheet store={store} groupId={GROUP.id} onClose={vi.fn()} />));
  expect(clusterSlice.get().selectedId).toBe(GROUP.id);
  expect(bridge.groups.list).not.toHaveBeenCalled();
  expect(share).not.toHaveBeenCalled();
  await act(async () => button("Join the cluster")!.click());
  expect(bridge.cluster.join).toHaveBeenCalledWith(GROUP.id);
  expect(share).not.toHaveBeenCalled();
  await act(async () => button("Share")!.click());
  expect(share).toHaveBeenCalledWith(GROUP.id, pin.cid);
  expect(clusterSlice.get().status?.sharedFiles).toEqual([pin.cid]);
  expect(button("Share")).toBeUndefined();
});

it.each(["unmount", "switch", "invalidate"])("a delayed device export cannot touch the clipboard after %s", async transition => {
  stubBridge([], MESH_ON);
  vi.mocked(bridge.cluster.myDevices).mockResolvedValue({
    thisDevice: "d", revoked: [],
    links: [{ device: "d", member: "m", wallet: "w", index: 0, label: "Studio", issuedAt: 1, thisDevice: true }],
  });
  let finish!: (value: string) => void;
  vi.spyOn(bridge.cluster, "exportDeviceLink").mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  const writeText = vi.fn().mockResolvedValue(undefined);
  const clipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  try {
    await mount(fleet(), true, "viewer-a");
    await act(async () => button("Copy link code")!.click());
    expect(bridge.cluster.exportDeviceLink).toHaveBeenCalledOnce();
    if (transition === "unmount") await act(async () => root.render(null));
    if (transition === "switch") await mount(fleet(), true, "viewer-b");
    if (transition === "invalidate") invalidateGroupActivitySession();
    await act(async () => finish("previous device"));
    expect(writeText).not.toHaveBeenCalled();
    expect(text()).not.toContain("Code copied");
  } finally {
    if (clipboard) Object.defineProperty(navigator, "clipboard", clipboard);
    else Reflect.deleteProperty(navigator, "clipboard");
  }
});

it("a completed import does not erase a more recently pasted device code", async () => {
  stubBridge([], MESH_ON);
  let finish!: () => void;
  vi.spyOn(bridge.cluster, "importDeviceLink").mockReturnValueOnce(
    new Promise(resolve => { finish = () => resolve({ thisDevice: null, links: [], revoked: [] }); }),
  );
  await mount(fleet());
  const input = host.querySelector<HTMLInputElement>('input[aria-label="Link code from another of your devices"]')!;
  const type = (value: string) => act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await type("first");
  await act(async () => button("Add device")!.click());
  await type("next");
  await act(async () => finish());
  expect(input.value).toBe("next");
});
