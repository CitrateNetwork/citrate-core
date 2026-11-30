// L8-WP16c: the ALF tab's "Contribute compute" card comes from the signed round catalogue
// (bridge.trainTogether.rounds, fl_together_rounds), replacing the fixed "activating soon" seam.
// The old ban stays: no fabricated round and no functional-looking start control when the
// catalogue lists none.
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import type { RoundCatalogEntry, TogetherRounds } from "../bridge/lanes/l8";
import { AlfRoundsCard } from "./AlfRoundsCard";

const entry = (over: Partial<RoundCatalogEntry>): RoundCatalogEntry => ({
  roundId: "r1",
  title: "Public round 1",
  kind: "open",
  groupHash: null,
  baseModelSha256: "a",
  startAdapterSha256: "b",
  dataClass: "text",
  loraRank: 8,
  minParticipants: 3,
  opensAt: Date.UTC(2026, 11, 4) / 1000,
  closesAt: Date.UTC(2026, 11, 11) / 1000,
  leaseHours: 4,
  frlClusterId: "0x" + "39".repeat(32),
  ordinal: 1,
  configHash: "c",
  terms: null,
  ...over,
});
const listed = (rounds: RoundCatalogEntry[]): TogetherRounds => ({ state: "listed", operator: "Citrate", coordinatorUrl: "https://fl.citrate.ai", issuedAt: 1, rounds });

async function mount(read: () => Promise<TogetherRounds>) {
  const go = vi.fn();
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(<AlfRoundsCard rounds={read} go={go} />));
  const buttons = () => [...el.querySelectorAll("button")].map((b) => b.textContent?.trim());
  return { el, go, buttons, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("AlfRoundsCard (L8-WP16c)", () => {
  it("alf_contribute_opens_train_together_from_catalogue", async () => {
    const m = await mount(async () => listed([entry({ roundId: "o1", title: "Open round", kind: "open" }), entry({ roundId: "c1", title: "ALF cooperative round", kind: "cooperative" })]));
    const card = m.el.querySelector('[data-testid="alf-compute"]')!;
    expect(card.textContent).toContain("ALF cooperative round");
    expect(card.textContent).not.toContain("Open round");
    const b = [...m.el.querySelectorAll("button")].find((x) => x.textContent?.trim() === "Contribute compute")!;
    await act(async () => b.click());
    expect(m.go).toHaveBeenCalledWith("groups/train");
    expect(card.textContent).toContain("signed round list");
    m.done();
  });

  it("alf_no_activating_soon_when_round_listed", async () => {
    const m = await mount(async () => listed([entry({ kind: "cooperative" })]));
    expect(m.el.textContent).not.toMatch(/activating soon/i);
    m.done();
  });

  it("alf_never_fakes_a_round_when_catalogue_empty: core's reason, the seam kept, no start control", async () => {
    const cases: TogetherRounds[] = [
      { state: "notPublished", reason: "this network's profile names no coordinator yet" },
      { state: "unreachable", operator: "Citrate", reason: "the coordinator did not answer" },
      { state: "notTrusted", operator: "Citrate", reason: "the round list's signature is not the operator's" },
      { state: "networkNotReady", reason: "the round ledger is not on this network" },
    ];
    for (const r of cases) {
      const m = await mount(async () => r);
      const card = m.el.querySelector('[data-testid="alf-compute"]')!;
      expect(card.textContent).toContain((r as { reason: string }).reason);
      expect(m.buttons()).not.toContain("Contribute compute");
      expect(card.textContent).not.toMatch(/Start round|Run a round|Run round/i);
      expect(card.textContent).toMatch(/activating soon/i);
      expect(card.textContent).toContain("won't fake a round");
      m.done();
    }
  });

  it("while reading: the seam and the no-fake-round line, nothing to press", async () => {
    const m = await mount(() => new Promise<TogetherRounds>(() => {}));
    const card = m.el.querySelector('[data-testid="alf-compute"]')!;
    expect(card.textContent).toMatch(/activating soon/i);
    expect(card.textContent).toContain("won't fake a round");
    expect(m.buttons()).toEqual([]);
    m.done();
  });

  it("listed but no cooperative round: says so, offers Train together, no fake round", async () => {
    const m = await mount(async () => listed([entry({ kind: "open", title: "Open round" })]));
    const card = m.el.querySelector('[data-testid="alf-compute"]')!;
    expect(card.textContent).toContain("No cooperative round is listed right now");
    expect(card.textContent).not.toContain("Open round");
    expect(m.buttons()).not.toContain("Contribute compute");
    expect(m.buttons()).toContain("Open Train together");
    m.done();
  });

  it("a failed read says why, never zero rounds", async () => {
    const m = await mount(() => Promise.reject(new Error("the browser preview cannot read or verify a coordinator's signed round list")));
    expect(m.el.textContent).toContain("the browser preview cannot read or verify");
    expect(m.buttons()).not.toContain("Contribute compute");
    m.done();
  });

  it("no banned copy: no stake, earn, rewards, USD or amounts", async () => {
    for (const r of [listed([entry({ kind: "cooperative" })]), { state: "notPublished", reason: "x" } as TogetherRounds]) {
      const m = await mount(async () => r);
      expect(m.el.textContent).not.toMatch(/stake|\bearn|reward|USD|\$|\d\s*SALT/i);
      m.done();
    }
  });
});
