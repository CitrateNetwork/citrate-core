// L8-WP16d: Agent > Learn's training line (HermesLearn.tsx, L5 mounts this) comes from named sources:
// the signed round catalogue (fl_together_rounds) and the FL network state, not fixed text.
// "Group rounds not live yet" stays only while no round is listed.
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import type { TogetherRounds } from "../bridge/lanes/l8";
import { ROUNDS_NOT_LIVE } from "./networkState";
import { TrainingOptInStatus } from "./TrainingOptInStatus";

const round = { roundId: "r1", title: "Public round 1", kind: "open" as const, groupHash: null, baseModelSha256: "a", startAdapterSha256: "b", dataClass: "text", loraRank: 8, minParticipants: 3, opensAt: 1, closesAt: 2, leaseHours: 4, frlClusterId: "0x" + "39".repeat(32), ordinal: 1, configHash: "c", terms: null };

async function mount(read: () => Promise<TogetherRounds>) {
  const go = vi.fn();
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(<TrainingOptInStatus rounds={read} go={go} />));
  const line = () => el.querySelector('[data-testid="training-optin-status"]')!;
  return { el, go, line, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("TrainingOptInStatus (L8-WP16d)", () => {
  it("training_line_from_the_catalogue: a listed round is named and links to Train together", async () => {
    const m = await mount(async () => ({ state: "listed", operator: "Citrate", coordinatorUrl: "https://fl.citrate.ai", issuedAt: 1, rounds: [round, { ...round, roundId: "r2" }] }));
    expect(m.line().textContent).toContain("2 rounds listed in Train together");
    expect(m.line().textContent).not.toContain(ROUNDS_NOT_LIVE);
    expect(m.line().getAttribute("data-source")).toBe("fl_together_rounds");
    const b = m.el.querySelector("button")!;
    expect(b.textContent).toBe("Open Train together");
    await act(async () => b.click());
    expect(m.go).toHaveBeenCalledWith("groups/train");
    m.done();
  });

  it("no round listed: the not-live words with core's reason, nothing claimed as sent", async () => {
    const m = await mount(async () => ({ state: "notPublished", reason: "this network's profile names no coordinator yet" }));
    expect(m.line().textContent).toContain(ROUNDS_NOT_LIVE);
    expect(m.line().textContent).toContain("this network's profile names no coordinator yet");
    expect(m.line().textContent).toContain("Nothing recorded here is sent anywhere.");
    expect(m.el.querySelector("button")).toBeNull();
    m.done();
  });

  it("a listed catalogue with no round is still not live", async () => {
    const m = await mount(async () => ({ state: "listed", operator: "Citrate", coordinatorUrl: "https://fl.citrate.ai", issuedAt: 1, rounds: [] }));
    expect(m.line().textContent).toContain(ROUNDS_NOT_LIVE);
    m.done();
  });

  it("a failed read is unknown, with the reason, never 'not live' and never a count", async () => {
    const m = await mount(() => Promise.reject(new Error("the browser preview cannot read or verify a coordinator's signed round list")));
    expect(m.line().textContent).toContain("Round list unknown: the browser preview cannot read or verify");
    expect(m.line().textContent).not.toContain(ROUNDS_NOT_LIVE);
    expect(m.line().textContent).not.toMatch(/\d+ rounds? listed/);
    m.done();
  });

  it("reading: says so, no claim either way", async () => {
    const m = await mount(() => new Promise<TogetherRounds>(() => {}));
    expect(m.line().textContent).toBe("Reading the round list…");
    m.done();
  });
});
