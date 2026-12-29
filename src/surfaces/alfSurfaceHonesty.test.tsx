// ALF-ND Phase A — the ALF workbench surface + its nav gating.
//   - Compute contribution is an HONEST SEAM (Rule 1): "activating soon", never a fabricated
//     round/unit and never a functional-looking "start round" control.
//   - Ownership points to the web portal (web = trophy case, node = workbench).
//   - The surface + the sidebar entry are GATED on s.alfMember (the alf_member claim); a non-member
//     gets an honest prompt, not a stub.
import { describe, it, expect } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

import { ALF } from "./ALF";
import { Sidebar } from "../shell/Sidebar";
import { PLACES, visibleTabs } from "../shell/places";
import { freshState, type AppState } from "../shell/state";
import type { Store } from "../shell/store";

const noopStore = {} as unknown as Store;
const sidebarStore = { identity: () => ({ sub: "", name: "Tester", initials: "TE", role: "member" }) } as unknown as Store;

function member(over: Partial<AppState> = {}): AppState {
  const s = freshState("p1");
  s.alfMember = true;
  s.node = "validating";
  s.height = 71600;
  s.peers = 7;
  return { ...s, ...over };
}

describe("ALF surface — honest compute seam (Rule 1)", () => {
  it("shows the workbench with an honest 'activating soon' seam and never fakes a round", () => {
    const html = renderToStaticMarkup(<ALF store={noopStore} s={member()} />);
    expect(html).toContain("Your workbench");
    expect(html).toContain("activating soon");
    expect(html).toContain("fake a round"); // "...won't fake a round."
    // No functional-looking contribution control that does nothing.
    expect(html).not.toMatch(/Start round|Run a round|Run round/i);
  });

  it("points ownership at the web portal (node = workbench, web = trophy case)", () => {
    const html = renderToStaticMarkup(<ALF store={noopStore} s={member()} />);
    expect(html).toContain("alf.citrate.ai/dashboard");
  });

  it("shows the real node status, honestly (sync line / synced height), never a fabricated block or a %", () => {
    // 0.5.2 RC52: blocks behind the public head (syncProgress.ts), never "syncing N%" (contract §1).
    const syncing = renderToStaticMarkup(<ALF store={noopStore} s={member({ node: "syncing", syncPct: 42, syncProgress: { kind: "unknown", missing: "head" } })} />);
    expect(syncing).toContain("Sync unknown · network head unavailable");
    expect(syncing).not.toContain("42%");
  });

  it("shows zero peers only for a current, successful read", () => {
    const now = Date.now();
    const show = (over: Partial<AppState>) =>
      renderToStaticMarkup(<ALF store={noopStore} s={member({ nodeStatusAt: now, peers: 0, ...over })} />);
    expect(show({ peersRead: true })).toContain(">0 peers<");
    expect(show({ peersRead: false })).toContain("Peer count unavailable");
    expect(show({ peers: 3 })).toContain(">3 peers<");
    expect(show({ peersRead: true, nodeStatusAt: now - 61_000 })).toContain("Peer count unavailable");
    expect(show({ node: "off" })).toContain("start your node to contribute");
  });

  it("a signed-in non-member gets an honest prompt, not the workbench", () => {
    const html = renderToStaticMarkup(<ALF store={noopStore} s={freshState("p1")} />);
    expect(html).toContain("for ALF members");
    expect(html).not.toContain("Your workbench");
  });
});

// Five-place navigation (0.5.2): ALF is a Groups tab for members, no longer a sidebar item.
describe("ALF is a Groups tab gated on the alf_member claim", () => {
  const groups = PLACES.find((p) => p.id === "groups");
  it("shows the ALF tab for an ALF member, and never as a sidebar place", () => {
    expect(groups && visibleTabs(groups, member().alfMember).map((t) => t.label)).toContain("ALF");
    const html = renderToStaticMarkup(<Sidebar store={sidebarStore} s={member()} />);
    expect(html).not.toContain(">ALF<");
  });

  it("hides the ALF tab for a non-member", () => {
    expect(groups && visibleTabs(groups, freshState("p1").alfMember).map((t) => t.label)).not.toContain("ALF");
    const html = renderToStaticMarkup(<Sidebar store={sidebarStore} s={freshState("p1")} />);
    expect(html).not.toContain(">ALF<");
  });
});
