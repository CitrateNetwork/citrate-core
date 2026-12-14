// L7-WP08 part e (lanes/L7_NETWORKING.md L7-WP08 RED tests): "Your machines" lists this machine
// first, says how each machine stands with the member, shows the tailnet host only when core
// matched it, and puts the link protection in words (the badge), not colour only. Written
// red-first: the view and `bridge.net.machines` did not exist.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MachinesView, STANDING_TEXT, tailnetLine } from "./MachinesView";
import { LINK_SECURITY_TEXT } from "./LinkSecurityBadge";
import type { MachineView } from "../bridge/lanes/l7";
import { Unavailable } from "../bridge/types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;

function m(over: Partial<MachineView> = {}): MachineView {
  return {
    id: "a".repeat(32),
    label: "Studio",
    role: "heavy",
    tier: "T2",
    thisMachine: false,
    deviceAddress: null,
    linked: "paired-not-linked",
    tailnetHost: null,
    tailnetOnline: null,
    lastSeen: null,
    linkSecurity: "none",
    ...over,
  };
}

const flush = async () => {
  for (let i = 0; i < 6; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
};

async function render(machines: () => Promise<MachineView[]>) {
  const net = { machines: vi.fn(machines) };
  await act(async () => root.render(<MachinesView net={net} />));
  await flush();
  return net;
}

beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

describe("Your machines", () => {
  it("lists the rows in core's order, this machine marked, and says how each one stands", async () => {
    await render(async () => [
      m({ id: "1".repeat(32), label: "This Mac", thisMachine: true, linked: "linked-under-you" }),
      m({ id: "2".repeat(32), label: "Linux box", linked: "linked-under-you", linkSecurity: "classical-e2e" }),
      m({ id: "3".repeat(32), label: "Old laptop", linked: "revoked" }),
    ]);
    const rows = [...host.querySelectorAll("[data-machine]")];
    expect(rows.map((r) => r.querySelector("strong")?.textContent)).toEqual([
      "This Mac (this machine)",
      "Linux box",
      "Old laptop",
    ]);
    expect(rows[1].textContent).toContain(STANDING_TEXT["linked-under-you"]);
    expect(rows[2].textContent).toContain(STANDING_TEXT.revoked);
    expect(rows[2].textContent).not.toContain("Linked under you");
  });

  it("machines_view_shows_link_security_badge_text_not_color_only", async () => {
    await render(async () => [
      m({ id: "2".repeat(32), linkSecurity: "classical-e2e" }),
      m({ id: "3".repeat(32), linkSecurity: "none" }),
    ]);
    const badges = [...host.querySelectorAll("[data-link-security]")];
    expect(badges.map((b) => b.getAttribute("data-link-security"))).toEqual(["classical-e2e", "none"]);
    expect(badges[0].textContent).toBe(LINK_SECURITY_TEXT["classical-e2e"]);
    expect(badges[1].textContent).toBe(LINK_SECURITY_TEXT.none);
    // Nothing on screen says post-quantum unless core reported the hybrid session.
    expect(host.textContent?.toLowerCase()).not.toContain("post-quantum,");
    expect(host.textContent).not.toContain(LINK_SECURITY_TEXT["pq-hybrid-e2e"]);
  });

  it("this machine has no link badge (there is no link to itself)", async () => {
    await render(async () => [m({ thisMachine: true, linkSecurity: "classical-e2e" })]);
    expect(host.querySelectorAll("[data-link-security]").length).toBe(0);
  });

  it("shows the tailnet host only when core matched it, with online state when known", async () => {
    expect(tailnetLine(m())).toBeNull();
    expect(tailnetLine(m({ tailnetHost: "linux-box" }))).toBe("linux-box");
    expect(tailnetLine(m({ tailnetHost: "linux-box", tailnetOnline: true }))).toBe("linux-box, online on your tailnet");
    expect(tailnetLine(m({ tailnetHost: "linux-box", tailnetOnline: false }))).toBe("linux-box, offline on your tailnet");
    await render(async () => [m({ id: "2".repeat(32), tailnetHost: "linux-box", tailnetOnline: true }), m({ id: "3".repeat(32) })]);
    expect([...host.querySelectorAll("[data-tailnet]")].map((e) => e.textContent)).toEqual([
      "linux-box, online on your tailnet",
    ]);
  });

  it("says plainly when there is nothing to read, and shows no invented rows", async () => {
    await render(async () => {
      throw new Unavailable("net", "machines", "the browser preview has no paired machines");
    });
    expect(host.querySelectorAll("[data-machine]").length).toBe(0);
    expect(host.textContent).toContain("Your machines are shown in the desktop app.");
  });

  it("Check again only re-reads core", async () => {
    const net = await render(async () => [m()]);
    expect(net.machines).toHaveBeenCalledTimes(1);
    const again = [...host.querySelectorAll("button")].find((b) => b.textContent === "Check again");
    await act(async () => again?.click());
    await flush();
    expect(net.machines).toHaveBeenCalledTimes(2);
  });
});
