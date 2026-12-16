// L7-WP04d (AR-E9.5): the firewall check on Node > Machines. Core's `net_firewall_hints` (L7-WP04,
// read-only) has been registered with no caller; this is the caller. Written red-first: neither
// `bridge.net.firewallHints` nor the view existed.
//
// What the tests hold the view to: nothing is read until the member asks; a row says "Allowed" only
// when core's reading says so; a row core could not read says exactly that and is never counted as
// allowed or blocked; the steps come from core and show only where they are needed; the view never
// offers to change the firewall. Core's answers are faked in the lane shape (the same keys
// src-tauri/src/net/firewall_tests.rs `hints_serialize_in_the_lane_shape` pins).
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

import { tauriNet } from "../bridge/tauri/l7";
import { simNet } from "../bridge/sim/l7";
import type { SimHost } from "../bridge/sim/index";
import { isUnavailable, Unavailable } from "../bridge/types";
import type { FirewallHint } from "../bridge/lanes/l7";
import { FirewallCheck } from "./FirewallCheck";
import { parseHints, portText, summaryLine, STATE_TEXT } from "./firewallHints";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = (over: Partial<FirewallHint> = {}): FirewallHint => ({
  os: "macos",
  program: "citrate",
  port: 30303,
  proto: "tcp",
  why: "Chain sync with other nodes.",
  state: "allowed",
  steps: ["When macOS asks whether citrate may accept incoming network connections, choose Allow."],
  ...over,
});
const NODE = h();
const IPFS_UDP = h({ program: "ipfs", port: 4001, proto: "udp", why: "Sharing files with other machines.", state: "blocked", steps: ["Set ipfs to Allow incoming connections."] });
const MESH = h({ program: "cluster-daemon", port: [4211, 5234], why: "The cross-machine mesh between your machines, when it is on.", state: "unknown", steps: ["Allow cluster-daemon."] });

let host: HTMLDivElement;
let root: Root;

beforeEach(() => {
  invokeMock.mockReset();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const flush = async () => {
  for (let i = 0; i < 6; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
};

async function render(read: () => Promise<unknown>) {
  const net = { firewallHints: vi.fn(read) as unknown as () => Promise<FirewallHint[]> };
  await act(async () => root.render(<FirewallCheck net={net} />));
  await flush();
  return net as unknown as { firewallHints: ReturnType<typeof vi.fn> };
}

const button = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label);
async function click(label: string) {
  const b = button(label);
  if (!b) throw new Error(`no button "${label}"`);
  await act(async () => b.click());
  await flush();
}
const rowOf = (program: string, proto: string) => host.querySelector(`[data-firewall-row="${program}/${proto}"]`);

describe("bridge.net.firewallHints (L7-WP04d)", () => {
  it("invokes net_firewall_hints with no arguments and returns its rows", async () => {
    invokeMock.mockResolvedValueOnce([NODE]);
    await expect(tauriNet.firewallHints()).resolves.toEqual([NODE]);
    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock.mock.calls[0][0]).toBe("net_firewall_hints");
    expect(invokeMock.mock.calls[0][1]).toBeUndefined();
  });

  it("the preview reads no firewall and says so", async () => {
    const e = await simNet({} as SimHost).firewallHints().catch((x: unknown) => x);
    expect(isUnavailable(e)).toBe(true);
  });
});

describe("firewall hint words (L7-WP04d)", () => {
  it("a port is one number or a range, with its protocol", () => {
    expect(portText(NODE)).toBe("port 30303 (TCP)");
    expect(portText(IPFS_UDP)).toBe("port 4001 (UDP)");
    expect(portText(MESH)).toBe("ports 4211 to 5234 (TCP)");
  });

  it("each state has one fixed phrase, and unknown is not worded as either answer", () => {
    expect(STATE_TEXT.allowed).toBe("Allowed");
    expect(STATE_TEXT.blocked).toBe("Blocked");
    expect(STATE_TEXT.unknown).toBe("Not read");
  });

  it("the summary says all are allowed only when every row is", () => {
    expect(summaryLine([NODE, h({ program: "ipfs", port: 4001 })])).toBe("The firewall lets all 2 in.");
    expect(summaryLine([NODE, IPFS_UDP])).toBe("The firewall blocks 1 of 2. The steps under each one say what to allow.");
    expect(summaryLine([NODE, MESH])).toBe("Citrate Core could not read the firewall for 1 of 2. They may be allowed or blocked.");
    expect(summaryLine([NODE, IPFS_UDP, MESH])).toBe("The firewall blocks 1 of 3, and Citrate Core could not read it for 1. The steps under each one say what to allow.");
    expect(summaryLine([])).toBe("Citrate Core has no firewall guidance for this system.");
  });

  it("an answer that is not the lane shape is refused whole, never shown in part", () => {
    expect(parseHints([NODE, MESH])).toEqual([NODE, MESH]);
    expect(parseHints([])).toEqual([]);
    expect(parseHints(null)).toBeNull();
    expect(parseHints({})).toBeNull();
    expect(parseHints([{ ...NODE, state: "open" }])).toBeNull();
    expect(parseHints([{ ...NODE, port: "30303" }])).toBeNull();
    expect(parseHints([{ ...NODE, port: [4211] }])).toBeNull();
    expect(parseHints([{ ...NODE, proto: "sctp" }])).toBeNull();
    expect(parseHints([{ ...NODE, steps: [1] }])).toBeNull();
    expect(parseHints([NODE, { program: "x" }])).toBeNull();
  });
});

describe("the firewall check (L7-WP04d)", () => {
  it("reads nothing until the member asks", async () => {
    const net = await render(async () => [NODE]);
    expect(net.firewallHints).not.toHaveBeenCalled();
    expect(host.textContent).toContain("Not checked yet.");
    expect(host.textContent).toContain("Citrate Core never changes your firewall.");
    expect(button("Check the firewall")).toBeTruthy();
  });

  it("shows one row per program, port and protocol, in core's words", async () => {
    const net = await render(async () => [NODE, IPFS_UDP, MESH]);
    await click("Check the firewall");
    expect(net.firewallHints).toHaveBeenCalledTimes(1);
    const node = rowOf("citrate", "tcp");
    expect(node?.textContent).toContain("citrate");
    expect(node?.textContent).toContain("port 30303 (TCP)");
    expect(node?.textContent).toContain("Chain sync with other nodes.");
    expect(node?.querySelector("[data-firewall-state]")?.textContent).toBe("Allowed");
    expect(rowOf("ipfs", "udp")?.querySelector("[data-firewall-state]")?.textContent).toBe("Blocked");
    expect(rowOf("cluster-daemon", "tcp")?.querySelector("[data-firewall-state]")?.textContent).toBe("Not read");
    expect(rowOf("cluster-daemon", "tcp")?.textContent).toContain("ports 4211 to 5234 (TCP)");
    expect(host.querySelector("[data-firewall-summary]")?.textContent).toBe("The firewall blocks 1 of 3, and Citrate Core could not read it for 1. The steps under each one say what to allow.");
  });

  it("steps show only where something is blocked or not read", async () => {
    await render(async () => [NODE, IPFS_UDP, MESH]);
    await click("Check the firewall");
    expect(rowOf("citrate", "tcp")?.querySelector("ol")).toBeNull();
    expect(rowOf("ipfs", "udp")?.querySelector("ol")?.textContent).toContain("Set ipfs to Allow incoming connections.");
    expect(rowOf("cluster-daemon", "tcp")?.querySelector("ol")?.textContent).toContain("Allow cluster-daemon.");
  });

  it("a row core could not read never reads as allowed", async () => {
    await render(async () => [MESH, h({ state: "unknown" })]);
    await click("Check the firewall");
    expect(host.querySelector("[data-firewall-summary]")?.textContent).toBe("Citrate Core could not read the firewall for 2 of 2. They may be allowed or blocked.");
    for (const s of host.querySelectorAll("[data-firewall-state]")) expect(s.textContent).toBe("Not read");
    expect(host.textContent).not.toContain("lets all");
  });

  it("checks again on request, and shows the new reading", async () => {
    let n = 0;
    const net = await render(async () => (n++ === 0 ? [IPFS_UDP] : [h({ program: "ipfs", port: 4001, proto: "udp" })]));
    await click("Check the firewall");
    expect(host.querySelector("[data-firewall-state]")?.textContent).toBe("Blocked");
    await click("Check again");
    expect(net.firewallHints).toHaveBeenCalledTimes(2);
    expect(host.querySelector("[data-firewall-state]")?.textContent).toBe("Allowed");
  });

  it("a system core has no guidance for says so", async () => {
    await render(async () => []);
    await click("Check the firewall");
    expect(host.textContent).toContain("Citrate Core has no firewall guidance for this system.");
    expect(host.querySelector("[data-firewall-row]")).toBeNull();
  });

  it("a failed or malformed read is said plainly, with no rows", async () => {
    await render(async () => {
      throw new Error("boom");
    });
    await click("Check the firewall");
    expect(host.textContent).toContain("Could not read the firewall. Check again in a moment.");
    expect(host.querySelector("[data-firewall-row]")).toBeNull();
    act(() => root.unmount());
    root = createRoot(host);
    await render(async () => [{ ...NODE, state: "open" }]);
    await click("Check the firewall");
    expect(host.textContent).toContain("Could not read the firewall. Check again in a moment.");
    expect(host.querySelector("[data-firewall-row]")).toBeNull();
  });

  it("the preview says the check runs in the desktop app", async () => {
    await render(async () => {
      throw new Unavailable("net", "firewallHints", "the browser preview reads no firewall");
    });
    await click("Check the firewall");
    expect(host.textContent).toContain("The firewall is checked in the desktop app.");
  });

  it("states are in words inside a labelled region, and nothing offers to change the firewall", async () => {
    await render(async () => [NODE, IPFS_UDP]);
    await click("Check the firewall");
    expect(host.querySelector('section[aria-label="Firewall"]')).toBeTruthy();
    expect(host.querySelector('[role="status"]')).toBeTruthy();
    const labels = [...host.querySelectorAll("button")].map((b) => b.textContent);
    expect(labels).toEqual(["Check again"]);
  });
});
