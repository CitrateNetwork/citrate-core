// L7-WP08 part b (lanes/L7_NETWORKING.md section 4, L7-WP08 RED tests): "Connect my machines"
// starts with the link choice. Own Tailscale is the default, the Citrate-managed network is shown
// disabled with the honest reason, the install step links only to tailscale.com, each step has one
// next action, and nothing claims post-quantum unless core reports the hybrid session. Written
// red-first: the sheet did not exist.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { ConnectChoice, MANAGED_NOT_AVAILABLE, MANAGED_TAILNET_ACCEPTED, TAILSCALE_DOWNLOAD, securityLine } from "./ConnectChoice";
import type { LinkKind, LinkSecurity, NetDomain, NetStatus } from "../bridge/lanes/l7";
import type { TsState } from "../bridge/tauri/fleet";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
let host: HTMLDivElement;
let root: Root;

function status(over: { link?: LinkKind; ts?: TsState; warp?: string[]; addrs?: string[]; security?: LinkSecurity } = {}): NetStatus {
  return {
    link: over.link ?? "none",
    tailscale: { state: over.ts ?? "notInstalled", version: null, selfHost: null, selfIps: [], peers: [] },
    tailscaleVia: "none",
    warp: { present: (over.warp ?? []).length > 0, ips: over.warp ?? [] },
    privateAddrs: over.addrs ?? [],
    pairingPort: 4210,
    mesh: { on: false, source: "off", signedOff: false, note: "Off." },
    meshLinkSecurity: over.security ?? "none",
    note: "",
  };
}

/** A `bridge.net` whose reading the test sets; `chooseLink` records the choice into the reading. */
function net(first: NetStatus) {
  const box = { now: first };
  const d: Pick<NetDomain, "status" | "chooseLink"> = {
    status: vi.fn(async () => box.now),
    chooseLink: vi.fn(async (k: LinkKind) => {
      box.now = { ...box.now, link: k };
      return box.now;
    }),
  };
  return { d, box };
}

const flush = async () => {
  for (let i = 0; i < 6; i++) await act(async () => new Promise((r) => setTimeout(r, 0)));
};
const radios = () => [...document.querySelectorAll<HTMLInputElement>('input[type="radio"]')];
const radio = (label: string) => radios().find((r) => r.closest("label")?.textContent?.includes(label)) as HTMLInputElement;
const buttons = () => [...document.querySelectorAll<HTMLButtonElement>("button")].filter((b) => !b.disabled);
const button = (label: string) => buttons().find((b) => b.textContent === label) as HTMLButtonElement;
const text = () => host.textContent ?? "";

beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

async function render(n: ReturnType<typeof net>, onPair = vi.fn()) {
  // A fresh sheet each time (the loops below open it once per reading).
  await act(async () => root.unmount());
  root = createRoot(host);
  await act(async () => root.render(<ConnectChoice net={n.d} onPair={onPair} />));
  await flush();
  return onPair;
}

/** Render, keep the preselected link, and continue to its step. */
async function renderStep(n: ReturnType<typeof net>, onPair = vi.fn()) {
  await render(n, onPair);
  await act(async () => button("Continue").click());
  await flush();
  return onPair;
}

describe("Connect my machines: the link choice", () => {
  it("own_tailnet_is_the_default_choice", async () => {
    await render(net(status()));
    const labels = radios().map((r) => r.closest("label")?.textContent ?? "");
    expect(labels).toEqual([
      expect.stringContaining("Use your own Tailscale (recommended)"),
      expect.stringContaining("Cloudflare WARP"),
      expect.stringContaining("Same local network"),
      expect.stringContaining("Citrate-managed network (not available yet)"),
    ]);
    expect(radio("Use your own Tailscale").checked).toBe(true);
  });

  it("the saved or detected link is preselected, and Change goes back to the choice", async () => {
    await renderStep(net(status({ link: "warp", warp: ["100.96.0.5"] })));
    expect(text()).toContain("Link: Cloudflare WARP");
    await act(async () => button("Change").click());
    await flush();
    expect(radio("Cloudflare WARP").checked).toBe(true);
  });

  it("managed_choice_is_disabled_until_accepted", async () => {
    expect(MANAGED_TAILNET_ACCEPTED).toBe(false);
    await render(net(status()));
    expect(radio("Citrate-managed network").disabled).toBe(true);
    expect(text()).toContain(MANAGED_NOT_AVAILABLE);
    expect(MANAGED_NOT_AVAILABLE).toBe("Not available. It needs an owner review of what Citrate would hold.");
  });

  it("the managed flag matches core's (one owner record flips both)", () => {
    const rust = readFileSync(join(ROOT, "src-tauri/src/net/link_choice.rs"), "utf8");
    const m = /pub\(crate\) const MANAGED_TAILNET_ACCEPTED: bool = (true|false);/.exec(rust);
    expect(m?.[1]).toBe(String(MANAGED_TAILNET_ACCEPTED));
  });

  it("choosing saves the choice through core and runs nothing else", async () => {
    const n = net(status());
    await render(n);
    await act(async () => radio("Same local network").click());
    await act(async () => button("Continue").click());
    await flush();
    expect(n.d.chooseLink).toHaveBeenCalledTimes(1);
    expect(n.d.chooseLink).toHaveBeenCalledWith("lan");
  });

  it("install_step_links_only_to_tailscale_com_download", async () => {
    const n = net(status({ link: "tailnet-own", ts: "notInstalled" }));
    await renderStep(n);
    expect(TAILSCALE_DOWNLOAD).toBe("https://tailscale.com/download");
    const hrefs = [...document.querySelectorAll("a")].map((a) => a.getAttribute("href"));
    expect(hrefs).toEqual([TAILSCALE_DOWNLOAD]);
    const a = document.querySelector("a") as HTMLAnchorElement;
    expect(a.getAttribute("rel")).toContain("noopener");
    // "Check again" re-reads core; once Tailscale is running and signed in, pairing is next.
    n.box.now = status({ link: "tailnet-own", ts: "running", addrs: ["100.101.0.2"] });
    await act(async () => button("Check again").click());
    await flush();
    expect(button("Make a pairing link")).toBeTruthy();
  });

  it("each_step_shows_one_next_action", async () => {
    const steps: NetStatus[] = [
      status({ link: "tailnet-own", ts: "notInstalled" }),
      status({ link: "tailnet-own", ts: "needsLogin" }),
      status({ link: "tailnet-own", ts: "running", addrs: ["100.101.0.2"] }),
      status({ link: "warp" }),
      status({ link: "warp", warp: ["100.96.0.5"], addrs: ["100.96.0.5"] }),
      status({ link: "lan" }),
      status({ link: "lan", addrs: ["192.168.1.20"] }),
    ];
    for (const s of steps) {
      await renderStep(net(s));
      // One primary action, plus "Change" to go back to the choice.
      const primary = buttons().filter((b) => b.textContent !== "Change");
      expect(primary.map((b) => b.textContent), JSON.stringify(s.link)).toHaveLength(1);
      expect(document.querySelectorAll("[data-next-action]")).toHaveLength(1);
    }
  });

  it("the pair step hands over to Add a machine", async () => {
    const onPair = await renderStep(net(status({ link: "lan", addrs: ["192.168.1.20"] })));
    await act(async () => button("Make a pairing link").click());
    expect(onPair).toHaveBeenCalledTimes(1);
  });

  it("nothing claims post-quantum while PQ claims are held, and classical says so", async () => {
    // release/flags.json PQC_CLAIMS_ALLOWED is false: not even the hybrid session is called
    // post-quantum yet (it under-claims as plain end-to-end encryption).
    const claim = /quantum-safe|post-quantum hybrid|is post-quantum/i;
    for (const security of ["none", "classical-e2e", "terminated-at-provider", "pq-hybrid-e2e"] as LinkSecurity[]) {
      await renderStep(net(status({ link: "tailnet-own", ts: "running", addrs: ["100.101.0.2"], security })));
      expect(text()).not.toMatch(claim);
    }
    await renderStep(net(status({ link: "tailnet-own", ts: "running", addrs: ["100.101.0.2"], security: "classical-e2e" })));
    // The owner's exact denial (L0 #1363 allow-lists only this phrase), and no other PQ wording.
    expect(text()).toContain("Encrypted, not post-quantum.");
    expect(securityLine("classical-e2e")).toBe("Encrypted, not post-quantum.");
    expect(text().replace("Encrypted, not post-quantum", "")).not.toMatch(/post[- ]?quantum/i);
    await renderStep(net(status({ link: "tailnet-own", ts: "running", addrs: ["100.101.0.2"], security: "pq-hybrid-e2e" })));
    expect(text()).toContain("Encrypted end to end.");
    expect(text()).not.toMatch(/post-quantum/i);
  });

  it("a reading core cannot give is said plainly", async () => {
    const n = net(status());
    n.d.status = vi.fn(async () => {
      throw new Error("the browser preview reads no network");
    });
    await render(n);
    expect(document.querySelector('[role="alert"]')?.textContent).toContain("the browser preview reads no network");
  });
});
