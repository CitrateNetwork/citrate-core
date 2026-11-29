// L7-WP03 seam (#968): a network that comes up while a pairing link is shown. When core says this
// machine's private addresses changed (`net://status-changed` naming `privateAddrs`), the sheet makes
// a new link (`fleet_pair_create`), which binds and offers the new network. Written red-first: the
// sheet did not listen.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AddMachineSheet, ROSTER_POLL_MS } from "./AddMachineSheet";
import type { FleetApi, FleetDevice, PairOffer } from "../bridge/tauri/fleet";
import type { NetDomain, StatusNotice } from "../bridge/lanes/l7";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
const NOW = 1000;
const offer = (n: number, expiresAt = NOW + 600): PairOffer => ({
  link: `citrate://pair?c=link${n}`,
  qr: { size: 2, rows: ["10", "01"] },
  expiresAt,
  hints: n === 1 ? ["192.168.1.20:4210"] : ["192.168.1.20:4210", "100.101.102.103:4210"],
  port: 4210,
  portFallback: false,
});
const dev = (id: string, label: string, over: Partial<FleetDevice> = {}): FleetDevice => ({ id, label, tier: "T1", role: "worker", addr: null, pairedAt: NOW + 1, via: "issued", code: "482913", ...over });

function api(over: Partial<FleetApi> = {}): FleetApi {
  let n = 0;
  return {
    probe: vi.fn(),
    setLabel: vi.fn(),
    roster: async () => [],
    setDiscovery: vi.fn(),
    browse: vi.fn(),
    createLink: vi.fn(async () => offer(++n)),
    inspectLink: vi.fn(),
    joinLink: vi.fn(),
    forget: vi.fn(async () => []),
    tailscale: vi.fn(),
    ...over,
  } as FleetApi;
}

/** A `bridge.net` whose event the test fires by hand. */
function net() {
  let cb: ((n: StatusNotice) => void) | null = null;
  const off = vi.fn();
  const domain: Pick<NetDomain, "onStatusChanged"> = {
    onStatusChanged: vi.fn(async (f: (n: StatusNotice) => void) => {
      cb = f;
      return off;
    }),
  };
  const fire = async (changed: string[]) => {
    await act(async () => cb?.({ changed }));
    await flush();
  };
  return { domain, fire, off };
}

const flush = async () => {
  for (let i = 0; i < 4; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
};
const byTest = (id: string) => document.querySelector(`[data-testid="${id}"]`);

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
    const a = api();
    const n = net();
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    expect(byTest("add-machine-link")?.textContent).toBe("citrate://pair?c=link1");
    await n.fire(["link", "tailscale", "privateAddrs"]);
    expect(a.createLink).toHaveBeenCalledTimes(2);
    expect(byTest("add-machine-link")?.textContent).toBe("citrate://pair?c=link2");
    expect(byTest("add-machine-relinked")?.textContent).toBe("Your network changed, so this is a new link. The earlier one still works until it expires.");
  });

  it("a change that is not an address keeps the shown link", async () => {
    const a = api();
    const n = net();
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    await n.fire(["tailscale"]);
    await n.fire(["mesh", "meshLinkSecurity"]);
    expect(a.createLink).toHaveBeenCalledTimes(1);
    expect(byTest("add-machine-relinked")).toBeNull();
  });

  it("an expired link is not replaced behind the member's back", async () => {
    let now = NOW;
    const a = api();
    const n = net();
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => now} />));
    await flush();
    now = NOW + 601;
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => now} />));
    await n.fire(["privateAddrs"]);
    expect(a.createLink).toHaveBeenCalledTimes(1);
    expect(byTest("add-machine-expired")).not.toBeNull();
  });

  it("once the other machine joined, no new link is made", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    let rosterNow: FleetDevice[] = [];
    const a = api({ roster: async () => rosterNow });
    const n = net();
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    rosterNow = [dev("new", "MacBook Air")];
    await act(async () => vi.advanceTimersByTime(ROSTER_POLL_MS));
    await flush();
    expect(byTest("add-machine-joined")).not.toBeNull();
    await n.fire(["privateAddrs"]);
    expect(a.createLink).toHaveBeenCalledTimes(1);
  });

  it("a machine that used the earlier link still shows as joined after the new link", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    let rosterNow: FleetDevice[] = [];
    const a = api({ roster: async () => rosterNow });
    const n = net();
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    await n.fire(["privateAddrs"]);
    expect(byTest("add-machine-link")?.textContent).toBe("citrate://pair?c=link2");
    rosterNow = [dev("new", "MacBook Air")];
    await act(async () => vi.advanceTimersByTime(ROSTER_POLL_MS));
    await flush();
    expect(byTest("add-machine-joined")?.textContent).toContain("MacBook Air joined");
  });

  it("a new link core could not make keeps the shown one", async () => {
    let n2 = 0;
    const a = api({
      createLink: vi.fn(async () => {
        n2 += 1;
        if (n2 > 1) throw new Error("pairing service not running");
        return offer(1);
      }),
    });
    const n = net();
    await act(async () => root.render(<AddMachineSheet mode="add" api={a} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    await n.fire(["privateAddrs"]);
    expect(byTest("add-machine-link")?.textContent).toBe("citrate://pair?c=link1");
    expect(byTest("add-machine-relinked")).toBeNull();
  });

  it("stops listening when the sheet closes", async () => {
    const n = net();
    await act(async () => root.render(<AddMachineSheet mode="add" api={api()} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    expect(n.domain.onStatusChanged).toHaveBeenCalledTimes(1);
    await act(async () => root.unmount());
    expect(n.off).toHaveBeenCalledTimes(1);
    root = createRoot(host);
  });

  it("the join side does not listen", async () => {
    const n = net();
    await act(async () => root.render(<AddMachineSheet mode="join" api={api()} net={n.domain} groupLabel={null} onClose={() => {}} nowSecs={() => NOW} />));
    await flush();
    expect(n.domain.onStatusChanged).not.toHaveBeenCalled();
  });
});
