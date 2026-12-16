// L7-WP08 part g (AR-E9.1, F-21; WP08 step 3): Node > Machines (the Cluster surface) shows "Your
// machines" from core `net_machines`, and "Add a machine" opens the link choice first; the choice's
// "Make a pairing link" opens the existing Add a machine sheet. Written red-first. Rendered against
// the real slices with the bridge and the fleet commands stubbed: every value on screen comes from
// a stubbed source.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { Cluster } from "../surfaces/Cluster";
import { bridge } from "../bridge";
import { freshState } from "../shell/state";
import { groupsSlice } from "../shell/slices/groups";
import { sampleReport } from "../shell/slices/tierTestReport";
import type { Store } from "../shell/store";
import type { Group, MeshStatus } from "../bridge/domains";
import type { FleetApi, FleetDevice } from "../bridge/tauri/fleet";
import type { LinkKind, MachineView, NetStatus } from "../bridge/lanes/l7";
import { setHighControl } from "../shell/highControl";

// The NET_CONNECT_CHOICE build flag (release/flags.json), switchable per test for the rollback.
const flags = vi.hoisted(() => ({ connectChoice: true }));
vi.mock("../shell/flags", async (importOriginal) => {
  const real = await importOriginal<typeof import("../shell/flags")>();
  return { ...real, flag: (id: Parameters<typeof real.flag>[0]) => (id === "NET_CONNECT_CHOICE" ? flags.connectChoice : real.flag(id)) };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const GIB = 1024 ** 3;
const GROUP: Group = { id: "g-ol", name: "Orchard Lab", owner: "0x1", kind: "forum", members: [] };
const MESH_ON: MeshStatus = { on: true, source: "default", signedOff: true, note: "On after sign-off." };

let host: HTMLDivElement;
let root: Root;

function fleet(): FleetApi {
  return {
    probe: async () => ({ device: { deviceId: "d", label: "Studio", tier: "T2", role: "heavy" }, tier: sampleReport({ facts: { os: "linux", arch: "x86_64", totalRamBytes: 128 * GIB, unifiedMemory: false, gpuVramBytes: 24 * GIB, diskFreeBytes: null } }) }),
    setLabel: vi.fn(),
    roster: async () => [] as FleetDevice[],
    setDiscovery: async (enabled) => ({ enabled }),
    browse: async () => [],
    createLink: vi.fn(async () => ({ link: "citrate://pair?c=abc", qr: { size: 2, rows: ["10", "01"] }, expiresAt: Date.now() / 1000 + 600, hints: [] })),
    inspectLink: vi.fn(),
    joinLink: vi.fn(),
    tailscale: vi.fn(),
  } as FleetApi;
}

/** This machine's network: Tailscale running with a tailnet address, so the choice goes to pairing. */
const READY: NetStatus = {
  link: "tailnet-own",
  tailscale: { state: "running", version: null, selfHost: "studio", selfIps: ["100.101.0.2"], peers: [] },
  tailscaleVia: "localapi",
  warp: { present: false, ips: [] },
  privateAddrs: ["100.101.0.2"],
  pairingPort: 4210,
  mesh: { on: true, source: "default", signedOff: true, note: "On." },
  meshLinkSecurity: "classical-e2e",
  note: "",
};

const MACHINES: MachineView[] = [
  { id: "d", label: "Studio", role: "heavy", tier: "T2", thisMachine: true, deviceAddress: null, linked: "linked-under-you", tailnetHost: null, tailnetOnline: null, lastSeen: null, linkSecurity: "none" },
  { id: "m2", label: "Linux box", role: "light", tier: null, thisMachine: false, deviceAddress: "0x22", linked: "linked-under-you", tailnetHost: "linux-box", tailnetOnline: true, lastSeen: null, linkSecurity: "classical-e2e" },
];

function stubBridge() {
  vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP]);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  vi.spyOn(bridge.cluster, "status").mockResolvedValue({ groupId: GROUP.id, online: 0, total: 0, sharedFiles: [] });
  vi.spyOn(bridge.cluster, "peers").mockResolvedValue([]);
  vi.spyOn(bridge.cluster, "devices").mockResolvedValue([]);
  vi.spyOn(bridge.cluster, "myDevices").mockResolvedValue({ thisDevice: null, links: [], revoked: [] });
  vi.spyOn(bridge.cluster, "meshStatus").mockResolvedValue(MESH_ON);
  vi.spyOn(bridge.cluster, "deviceLinksShareOffer").mockResolvedValue(null);
  vi.spyOn(bridge.net, "status").mockResolvedValue(READY);
  vi.spyOn(bridge.net, "onStatusChanged").mockResolvedValue(() => {});
  const chooseLink = vi.spyOn(bridge.net, "chooseLink").mockImplementation(async (k: LinkKind) => ({ ...READY, link: k }));
  const machines = vi.spyOn(bridge.net, "machines").mockResolvedValue(MACHINES);
  return { chooseLink, machines };
}

const flush = async () => {
  for (let i = 0; i < 6; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
};
const text = () => document.body.textContent ?? "";
const button = (label: string) => [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label && !b.disabled);
const dialogTitle = () => document.querySelector('[role="dialog"] h2')?.textContent ?? null;

async function mount(api = fleet(), pendingPairLink: string | null = null) {
  const store = { toast: () => {}, linkThisDevice: vi.fn(), clearPendingPairLink: vi.fn() } as unknown as Store;
  await act(async () => root.render(<Cluster store={store} s={{ ...freshState("p1"), pendingPairLink }} fleet={api} desktop />));
  await flush();
  return api;
}

beforeEach(() => {
  vi.restoreAllMocks();
  flags.connectChoice = true;
  setHighControl(false);
  groupsSlice.set({ groups: [GROUP], selectedId: GROUP.id });
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

describe("L7-WP08g: Node > Machines", () => {
  it("shows Your machines from core, with each paired machine's link protection in words", async () => {
    const { machines } = stubBridge();
    await mount();
    expect(machines).toHaveBeenCalled();
    const view = document.querySelector("[data-machines-view]");
    expect(view).not.toBeNull();
    expect(view!.textContent).toContain("Studio (this machine)");
    expect(view!.textContent).toContain("Linux box");
    expect(view!.textContent).toContain("linux-box, online on your tailnet");
    expect(view!.textContent).toContain("Encrypted, not post-quantum");
  });

  it("Add a machine opens the link choice first, and no pairing link is made yet", async () => {
    stubBridge();
    const api = await mount();
    await act(async () => button("Add a machine")!.click());
    await flush();
    expect(dialogTitle()).toBe("Link a machine");
    expect(text()).toContain("How should your machines reach each other?");
    expect(api.createLink).not.toHaveBeenCalled();
  });

  it("the choice's Make a pairing link opens the Add a machine sheet, after the choice is saved", async () => {
    const { chooseLink } = stubBridge();
    const api = await mount();
    await act(async () => button("Add a machine")!.click());
    await flush();
    await act(async () => button("Continue")!.click());
    await flush();
    expect(chooseLink).toHaveBeenCalledWith("tailnet-own");
    await act(async () => button("Make a pairing link")!.click());
    await flush();
    expect(dialogTitle()).toBe("Add a machine to Orchard Lab");
    expect(api.createLink).toHaveBeenCalled();
    // Only one dialog at a time.
    expect(document.querySelectorAll('[role="dialog"]').length).toBe(1);
  });

  it("Close on the link choice closes it without pairing", async () => {
    stubBridge();
    const api = await mount();
    await act(async () => button("Add a machine")!.click());
    await flush();
    await act(async () => button("Close")!.click());
    await flush();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    expect(api.createLink).not.toHaveBeenCalled();
  });
});

// L7-WP08g part 2 (WP08 step 3 and its rollback): the old Connect my machines wizard (FleetWizard)
// folds behind high-control mode (F-10), and NET_CONNECT_CHOICE=false brings the old layout back.
// The wizard's own heading, which it shows in every step.
const wizard = () => [...document.querySelectorAll("strong")].find((e) => e.textContent === "Connect my machines") ?? null;

describe("L7-WP08g part 2: the old wizard behind high-control, and the rollback flag", () => {
  it("with the link choice on and high-control off, the old wizard is not shown", async () => {
    stubBridge();
    await mount();
    expect(document.querySelector("[data-machines-view]")).not.toBeNull();
    expect(wizard()).toBeNull();
    // The member's paired devices are still listed; only the old wizard folds away.
    expect(text()).toContain("Your devices and pairing");
  });

  it("high-control mode shows the old wizard next to the link choice", async () => {
    stubBridge();
    setHighControl(true);
    await mount();
    expect(wizard()).not.toBeNull();
    await act(async () => button("Add a machine")!.click());
    await flush();
    expect(dialogTitle()).toBe("Link a machine");
  });

  it("a pairing link opened from outside still reaches the wizard with high-control off", async () => {
    stubBridge();
    const api = fleet();
    await mount(api, "citrate://pair?c=abc");
    expect(wizard()).not.toBeNull();
    // The wizard takes the link and the store clears it; the join it started stays on screen.
    const store = { toast: () => {}, linkThisDevice: vi.fn(), clearPendingPairLink: vi.fn() } as unknown as Store;
    await act(async () => root.render(<Cluster store={store} s={{ ...freshState("p1"), pendingPairLink: null }} fleet={api} desktop />));
    await flush();
    expect(wizard()).not.toBeNull();
  });

  // L7-WP04d: the firewall check is on the page, and nothing is read from the OS until asked.
  it("shows the firewall check, which reads nothing until the member asks", async () => {
    stubBridge();
    const hints = vi.spyOn(bridge.net, "firewallHints").mockResolvedValue([
      { os: "macos", program: "citrate", port: 30303, proto: "tcp", why: "Chain sync with other nodes.", state: "allowed", steps: [] },
    ]);
    await mount();
    const check = document.querySelector("[data-firewall-check]");
    expect(check).not.toBeNull();
    expect(check!.textContent).toContain("Not checked yet.");
    expect(hints).not.toHaveBeenCalled();
    await act(async () => button("Check the firewall")!.click());
    await flush();
    expect(hints).toHaveBeenCalledTimes(1);
    expect(check!.textContent).toContain("The firewall lets all 1 in.");
  });

  it("the browser preview shows no firewall check", async () => {
    stubBridge();
    const store = { toast: () => {}, linkThisDevice: vi.fn(), clearPendingPairLink: vi.fn() } as unknown as Store;
    await act(async () => root.render(<Cluster store={store} s={{ ...freshState("p1"), pendingPairLink: null }} fleet={fleet()} desktop={false} />));
    await flush();
    expect(document.querySelector("[data-firewall-check]")).toBeNull();
  });

  it("NET_CONNECT_CHOICE off: the old wizard shows and Add a machine opens the pairing sheet directly", async () => {
    const { machines } = stubBridge();
    flags.connectChoice = false;
    const api = await mount();
    expect(wizard()).not.toBeNull();
    expect(document.querySelector("[data-machines-view]")).toBeNull();
    expect(machines).not.toHaveBeenCalled();
    await act(async () => button("Add a machine")!.click());
    await flush();
    expect(dialogTitle()).toBe("Add a machine to Orchard Lab");
    expect(api.createLink).toHaveBeenCalled();
  });
});
