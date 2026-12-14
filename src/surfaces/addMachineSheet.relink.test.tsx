// L7-WP03 seam (#968): a network that comes up while a pairing link is shown. When core says this
// machine's private addresses changed (`net://status-changed` naming `privateAddrs`) and core's
// reading (`net_status`) shows addresses the shown link does not carry, the sheet makes a new link
// (`fleet_pair_create`), which binds and offers them. Written red-first: the sheet did not listen.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AddMachineSheet, RELINKED, ROSTER_POLL_MS } from "./AddMachineSheet";
import { MAX_RELINKS } from "../net/relink";
import type { FleetApi, FleetDevice, PairOffer } from "../bridge/tauri/fleet";
import type { NetDomain, NetStatus, StatusNotice } from "../bridge/lanes/l7";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
const NOW = 1000;
const LAN = "192.168.1.20";
const TAILNET = "100.101.102.103";
// Link n expires 100 s after link n-1, so a remade link outlives the first one.
const offer = (n: number, hints: string[]): PairOffer => ({
  link: `citrate://pair?c=link${n}`,
  qr: { size: 2, rows: ["10", "01"] },
  expiresAt: NOW + 600 + n * 100,
  hints: hints.map((h) => `${h}:4210`),
  port: 4210,
  portFallback: false,
});
const dev = (id: string, label: string, over: Partial<FleetDevice> = {}): FleetDevice => ({ id, label, tier: "T1", role: "worker", addr: null, pairedAt: NOW + 1, via: "issued", code: "482913", ...over });

/** Core: `createLink` offers whatever `addrs` holds when it is called. */
function core(addrs: { now: string[] }, over: Partial<FleetApi> = {}): FleetApi {
  let n = 0;
  return {
    probe: vi.fn(),
    setLabel: vi.fn(),
    roster: async () => [],
    setDiscovery: vi.fn(),
    browse: vi.fn(),
    createLink: vi.fn(async () => offer(++n, addrs.now)),
    inspectLink: vi.fn(),
    joinLink: vi.fn(),
    forget: vi.fn(async () => []),
    tailscale: vi.fn(),
    ...over,
  } as FleetApi;
}

/** A `bridge.net` whose reading is `addrs.now` and whose event the test fires by hand. */
function net(addrs: { now: string[] }) {
  let cb: ((n: StatusNotice) => void) | null = null;
  const off = vi.fn();
  const domain: Pick<NetDomain, "onStatusChanged" | "status"> = {
    onStatusChanged: vi.fn(async (f: (n: StatusNotice) => void) => {
      cb = f;
      return off;
    }),
    status: vi.fn(async () => ({ privateAddrs: [...addrs.now] }) as unknown as NetStatus),
  };
  const fire = async (changed: string[] = ["privateAddrs"]) => {
    await act(async () => cb?.({ changed }));
    await flush();
  };
  return { domain, fire, off, send: (changed: string[]) => cb?.({ changed }) };
}

const flush = async () => {
  for (let i = 0; i < 6; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
};
const byTest = (id: string) => document.querySelector(`[data-testid="${id}"]`);
const shownLink = () => byTest("add-machine-link")?.textContent;
const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === label) as HTMLButtonElement;

beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  vi.useRealTimers();
  await act(async () => root.unmount());
  host.remove();
});

describe("Add a machine: the network changes while a link is shown", () => {
  it("a new private address makes a new link that offers it", async () => {
    const addrs = { now: [LAN] };
    const a = core(addrs);
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    expect(shownLink()).toBe("citrate://pair?c=link1");
    addrs.now = [LAN, TAILNET];
    await n.fire(["link", "tailscale", "privateAddrs"]);
    expect(a.createLink).toHaveBeenCalledTimes(2);
    expect(shownLink()).toBe("citrate://pair?c=link2");
    expect(byTest("add-machine-relinked")?.textContent).toBe(RELINKED);
    expect(RELINKED).toBe("Your network changed, so this is a new link. If you already sent the earlier link, send this one instead.");
  });

  it("a notice is not enough: when core's reading matches the shown link, no link is made", async () => {
    // Any window may send the event, so only core's reading (main window only) can remake a link.
    const addrs = { now: [LAN] };
    const a = core(addrs);
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    await n.fire();
    await n.fire();
    expect(n.domain.status).toHaveBeenCalledTimes(2);
    expect(a.createLink).toHaveBeenCalledTimes(1);
    expect(byTest("add-machine-relinked")).toBeNull();
  });

  it("a change that is not an address is not even checked", async () => {
    const addrs = { now: [LAN] };
    const a = core(addrs);
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    addrs.now = [LAN, TAILNET];
    await n.fire(["tailscale"]);
    await n.fire(["mesh", "meshLinkSecurity"]);
    expect(n.domain.status).not.toHaveBeenCalled();
    expect(a.createLink).toHaveBeenCalledTimes(1);
  });

  it("notices that arrive together make one link", async () => {
    const addrs = { now: [LAN] };
    const a = core(addrs);
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    addrs.now = [LAN, TAILNET];
    await act(async () => {
      for (let i = 0; i < 5; i++) n.send(["privateAddrs"]);
    });
    await flush();
    // One remake; the notices that arrived meanwhile are checked once after it and find nothing new.
    expect(a.createLink).toHaveBeenCalledTimes(2);
    expect(shownLink()).toBe("citrate://pair?c=link2");
  });

  it(`at most ${MAX_RELINKS} links are remade in one round`, async () => {
    const addrs = { now: [LAN] };
    const a = core(addrs);
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    for (let i = 1; i <= MAX_RELINKS + 2; i++) {
      addrs.now = [LAN, `100.101.102.${i}`];
      await n.fire();
    }
    expect(a.createLink).toHaveBeenCalledTimes(1 + MAX_RELINKS);
  });

  it("no link is remade after the first link's expiry, even while a remade one is still valid", async () => {
    let now = NOW;
    const addrs = { now: [LAN] };
    const a = core(addrs);
    const n = net(addrs);
    const render = async () => act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => now} />));
    await render();
    await flush();
    addrs.now = [LAN, TAILNET];
    await n.fire();
    expect(shownLink()).toBe("citrate://pair?c=link2");
    // Link 1 expired at NOW + 700; link 2 is valid until NOW + 800.
    now = NOW + 750;
    await render();
    addrs.now = [LAN, TAILNET, "10.0.0.9"];
    await n.fire();
    expect(a.createLink).toHaveBeenCalledTimes(2);
    expect(shownLink()).toBe("citrate://pair?c=link2");
  });

  it("an expired link is not replaced behind the member's back", async () => {
    let now = NOW;
    const addrs = { now: [LAN] };
    const a = core(addrs);
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => now} />));
    await flush();
    now = NOW + 701;
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => now} />));
    addrs.now = [LAN, TAILNET];
    await n.fire();
    expect(a.createLink).toHaveBeenCalledTimes(1);
    expect(byTest("add-machine-expired")).not.toBeNull();
  });

  it("a remake that finishes after Make a new link never replaces the new round's link", async () => {
    let now = NOW;
    const addrs = { now: [LAN] };
    const a = core(addrs);
    let release: (s: NetStatus) => void = () => {};
    const n = net(addrs);
    n.domain.status = vi.fn(() => new Promise<NetStatus>((r) => (release = r)));
    const render = async () => act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => now} />));
    await render();
    await flush();
    await n.fire();
    // The reading is slow; meanwhile link 1 expires and the member makes a new link.
    now = NOW + 701;
    await render();
    await act(async () => button("Make a new link").click());
    await flush();
    expect(shownLink()).toBe("citrate://pair?c=link2");
    await act(async () => release({ privateAddrs: [LAN, TAILNET] } as unknown as NetStatus));
    await flush();
    expect(a.createLink).toHaveBeenCalledTimes(2);
    expect(shownLink()).toBe("citrate://pair?c=link2");
    expect(byTest("add-machine-relinked")).toBeNull();
  });

  it("once the other machine joined, no new link is made", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    let rosterNow: FleetDevice[] = [];
    const addrs = { now: [LAN] };
    const a = core(addrs, { roster: async () => rosterNow });
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    rosterNow = [dev("new", "MacBook Air")];
    await act(async () => vi.advanceTimersByTime(ROSTER_POLL_MS));
    await flush();
    expect(byTest("add-machine-joined")).not.toBeNull();
    addrs.now = [LAN, TAILNET];
    await n.fire();
    expect(a.createLink).toHaveBeenCalledTimes(1);
  });

  it("a machine that used the earlier link before the new one was made still shows as joined", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    let now = NOW;
    let rosterNow: FleetDevice[] = [];
    const addrs = { now: [LAN] };
    const a = core(addrs, { roster: async () => rosterNow });
    const n = net(addrs);
    const render = async () => act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => now} />));
    await render();
    await flush();
    // Link 2 is made at NOW + 100; the machine paired with link 1 at NOW + 50.
    now = NOW + 100;
    await render();
    addrs.now = [LAN, TAILNET];
    await n.fire();
    expect(shownLink()).toBe("citrate://pair?c=link2");
    rosterNow = [dev("new", "MacBook Air", { pairedAt: NOW + 50 })];
    await act(async () => vi.advanceTimersByTime(ROSTER_POLL_MS));
    await flush();
    expect(byTest("add-machine-joined")?.textContent).toContain("MacBook Air joined");
  });

  it("a new link core could not make keeps the shown one", async () => {
    const addrs = { now: [LAN] };
    let calls = 0;
    const a = core(addrs, {
      createLink: vi.fn(async () => {
        calls += 1;
        if (calls > 1) throw new Error("pairing service not running");
        return offer(1, addrs.now);
      }),
    });
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    addrs.now = [LAN, TAILNET];
    await n.fire();
    expect(shownLink()).toBe("citrate://pair?c=link1");
    expect(byTest("add-machine-relinked")).toBeNull();
  });

  // L7-WP03d (review follow-ups on #1058): notices around a pending link, links core cannot
  // improve, and remakes that finish after the round moved on.

  it("a notice that arrives while the first link is being made is checked once it is shown", async () => {
    const addrs = { now: [LAN] };
    let n1 = 0;
    let releaseFirst: () => void = () => {};
    const a = core(addrs, {
      createLink: vi.fn(() => {
        n1 += 1;
        const o = offer(n1, addrs.now); // core picks the addresses when it is called
        return n1 === 1 ? new Promise<PairOffer>((r) => (releaseFirst = () => r(o))) : Promise.resolve(o);
      }),
    });
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    // The tailnet comes up after core picked link 1's addresses, before its answer arrived.
    addrs.now = [LAN, TAILNET];
    await n.fire();
    expect(a.createLink).toHaveBeenCalledTimes(1);
    await act(async () => releaseFirst());
    await flush();
    expect(a.createLink).toHaveBeenCalledTimes(2);
    expect(shownLink()).toBe("citrate://pair?c=link2");
    expect(byTest("add-machine-relinked")?.textContent).toBe(RELINKED);
  });

  it("a new link that offers the same addresses as the shown one is not announced, and the same reading is not tried again", async () => {
    // Core offers only what it could bind (here never the tailnet address), so its reading and
    // the shown link keep differing; one try per reading, and no "new link" for nothing.
    const addrs = { now: [LAN] };
    const bound = { now: [LAN] };
    const a = core(bound);
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    addrs.now = [LAN, TAILNET];
    await n.fire();
    await n.fire();
    await n.fire();
    expect(a.createLink).toHaveBeenCalledTimes(2);
    expect(shownLink()).toBe("citrate://pair?c=link1");
    expect(byTest("add-machine-relinked")).toBeNull();
  });

  it("the same reading with an IPv6 address is not tried again either", async () => {
    // Review #1183: privateAddrs holds plain addresses (IPv6 too), never `ip:port` hints.
    const V6 = "fd7a:115c:a1e0::5";
    const addrs = { now: [LAN] };
    const bound = { now: [LAN] };
    const a = core(bound);
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    addrs.now = [V6, LAN];
    await n.fire();
    await n.fire();
    expect(a.createLink).toHaveBeenCalledTimes(2);
  });

  it("a reading whose new link could not be made is tried again", async () => {
    const addrs = { now: [LAN] };
    let calls = 0;
    const a = core(addrs, {
      createLink: vi.fn(async () => {
        calls += 1;
        if (calls === 2) throw new Error("pairing service busy");
        return offer(calls, addrs.now);
      }),
    });
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    addrs.now = [LAN, TAILNET];
    await n.fire();
    expect(shownLink()).toBe("citrate://pair?c=link1");
    await n.fire();
    expect(a.createLink).toHaveBeenCalledTimes(3);
    expect(shownLink()).toBe("citrate://pair?c=link3");
  });

  it("a remake that finishes after the first link's expiry is not shown", async () => {
    let now = NOW;
    const addrs = { now: [LAN] };
    let n1 = 0;
    let releaseSecond: () => void = () => {};
    const a = core(addrs, {
      createLink: vi.fn(() => {
        n1 += 1;
        const o = offer(n1, addrs.now);
        return n1 === 2 ? new Promise<PairOffer>((r) => (releaseSecond = () => r(o))) : Promise.resolve(o);
      }),
    });
    const n = net(addrs);
    const render = async () => act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => now} />));
    await render();
    await flush();
    addrs.now = [LAN, TAILNET];
    await n.fire();
    expect(a.createLink).toHaveBeenCalledTimes(2);
    // Link 1 expires (NOW + 700) before core answers.
    now = NOW + 701;
    await render();
    await act(async () => releaseSecond());
    await flush();
    expect(byTest("add-machine-expired")).not.toBeNull();
    expect(byTest("add-machine-relinked")).toBeNull();
  });

  it("a remake that finishes after the other machine joined is not shown", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    let rosterNow: FleetDevice[] = [];
    const addrs = { now: [LAN] };
    let n1 = 0;
    let releaseSecond: () => void = () => {};
    const a = core(addrs, {
      roster: async () => rosterNow,
      createLink: vi.fn(() => {
        n1 += 1;
        const o = offer(n1, addrs.now);
        return n1 === 2 ? new Promise<PairOffer>((r) => (releaseSecond = () => r(o))) : Promise.resolve(o);
      }),
    });
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    addrs.now = [LAN, TAILNET];
    await n.fire();
    rosterNow = [dev("new", "MacBook Air")];
    await act(async () => vi.advanceTimersByTime(ROSTER_POLL_MS));
    await flush();
    expect(byTest("add-machine-joined")).not.toBeNull();
    await act(async () => releaseSecond());
    await flush();
    expect(byTest("add-machine-joined")).not.toBeNull();
    expect(byTest("add-machine-relinked")).toBeNull();
  });

  it("stops listening when the sheet closes", async () => {
    const addrs = { now: [LAN] };
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="add" api={core(addrs)} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    expect(n.domain.onStatusChanged).toHaveBeenCalledTimes(1);
    await act(async () => root.unmount());
    expect(n.off).toHaveBeenCalledTimes(1);
    root = createRoot(host);
  });

  it("the join side does not listen", async () => {
    const addrs = { now: [LAN] };
    const n = net(addrs);
    await act(async () => root.render(<AddMachineSheet mode="join" api={core(addrs)} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    expect(n.domain.onStatusChanged).not.toHaveBeenCalled();
  });
});
