// L8-WP12c: Groups › Train together › Live round for a round this computer joined, from
// fl_round_detail's RoundDetail. The ring moves only on the chain record; the counts are labelled
// coordinator-reported; a source that cannot be read says why and never shows a zero. Core's
// answers are faked in their shape; each source's checks are fl_round_detail's Rust tests.
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import type { RoundDetail } from "../bridge/lanes/l8";
import type { FlOverview } from "../bridge/domains/flRounds";
import { JoinedRoundsEmpty, ringFromChain, TogetherLive, TogetherLiveRoundView } from "./TogetherLiveRound";

const entry = { roundId: "0x" + "3e".repeat(32), title: "Lab notes", kind: "open" as const, groupHash: null, baseModelSha256: "0x" + "aa".repeat(32), startAdapterSha256: "0x" + "bb".repeat(32), dataClass: "text", loraRank: 8, minParticipants: 3, opensAt: 1, closesAt: 2, leaseHours: 4, frlClusterId: "0x" + "39".repeat(32), ordinal: 7, configHash: "0x" + "dd".repeat(32), terms: null };
const reported = { leased: 1, submitted: 7, verified: 6, rejected: 1, bundlePublished: true, readAt: 1_796_001_000 };
const detail = (over: Partial<RoundDetail> = {}): RoundDetail => ({ entry, coordinator: reported, frl: { status: "committed", block: 1_204_311, deadlineBlock: 1_207_911 }, mine: [], listed: true, ...over } as RoundDetail);

async function render(node: React.ReactNode) {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(node));
  return { el, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("Train together live round (L8-WP12c)", () => {
  it("ring_state_from_frl_only: the ring follows the chain record, never the coordinator's counts", () => {
    expect(ringFromChain({ status: "absent", block: 9 })).toEqual({ stage: "open", word: "Not on chain yet" });
    expect(ringFromChain({ status: "committed", block: 9, deadlineBlock: 3609 })).toEqual({ stage: "verifying", word: "Merge committed at block 9, challenge window open until block 3,609" });
    expect(ringFromChain({ status: "accepted", block: 3700, recordDigest: "0x" + "ee".repeat(32) })).toEqual({ stage: "closed", word: "Accepted on chain at block 3,700" });
    expect(ringFromChain({ status: "rejected", block: 3700 })).toEqual({ stage: "verifying", outcome: "rejected", word: "Rejected on chain at block 3,700" });
    expect(ringFromChain({ unknown: "The chain could not be read: busy" })).toBeNull();
  });

  it("lease_dots_from_coordinator_labelled: the counts say they are the coordinator's report", async () => {
    const m = await render(<TogetherLiveRoundView d={detail()} />);
    const c = m.el.querySelector('[data-testid="together-live-coordinator"]')!;
    expect(c.textContent).toContain("6 verified · 7 submitted · 1 leased · 1 rejected");
    expect(c.textContent).toContain("coordinator-reported");
    expect(m.el.querySelector('[data-testid="together-live"]')!.getAttribute("data-stage")).toBe("verifying");
    m.done();
  });

  it("unknown_source_shows_reason_not_zero: each source missing says why, the other stays", async () => {
    const m = await render(<TogetherLiveRoundView d={detail({ coordinator: { unknown: "Coordinator not answering: timeout" } })} />);
    const c = m.el.querySelector('[data-testid="together-live-coordinator"]')!;
    expect(c.textContent).toContain("Coordinator not answering: timeout");
    expect(c.textContent).not.toMatch(/\b0 verified\b/);
    expect(m.el.querySelector('[data-testid="together-live-chain"]')!.textContent).toContain("Merge committed at block 1,204,311");
    m.done();
    const n = await render(<TogetherLiveRoundView d={detail({ frl: { unknown: "This network's round ledger is not pinned yet." } })} />);
    expect(n.el.querySelector('[data-testid="together-live-chain"]')!.textContent).toContain("This network's round ledger is not pinned yet.");
    expect(n.el.querySelector('[role="img"]')).toBeNull();
    expect(n.el.querySelector('[data-testid="together-live-coordinator"]')!.textContent).toContain("6 verified");
    n.done();
  });

  it("accepted shows the block and the record digest; my timeline is empty until the worker runs", async () => {
    const m = await render(<TogetherLiveRoundView d={detail({ frl: { status: "accepted", block: 3700, recordDigest: "0x" + "ee".repeat(32) } })} />);
    expect(m.el.querySelector('[data-testid="together-live-chain"]')!.textContent).toContain("Accepted on chain at block 3,700");
    expect(m.el.querySelector(`[title="${"0x" + "ee".repeat(32)}"]`)).not.toBeNull();
    expect(m.el.querySelector('[data-testid="together-live-mine"]')!.textContent).toContain("No events from this computer's training worker for this round yet.");
    expect(m.el.textContent).not.toMatch(/salt|reward|payout|paid/i);
    m.done();
  });

  it("my_timeline_from_worker_events: the worker's events for the round, oldest first", async () => {
    const mine = [
      { seq: 1, at: 1_796_000_000_000, roundId: entry.roundId, kind: "leased" as const, detail: "lease 4" },
      { seq: 2, at: 1_796_000_060_000, roundId: entry.roundId, kind: "submitted" as const, detail: "update sent" },
    ];
    const m = await render(<TogetherLiveRoundView d={detail({ mine })} />);
    const items = [...m.el.querySelectorAll('[data-testid="together-live-mine"] li')].map((li) => li.textContent);
    expect(items).toEqual(["Leased: lease 4", "Submitted: update sent"]);
    m.done();
  });

  it("the route shows the joined round's live view, and the fallback when nothing is joined", async () => {
    const overview = vi.fn(async () => ({ consentedRounds: [entry.roundId], consentError: null }) as unknown as FlOverview);
    const roundDetail = vi.fn(async () => detail());
    const m = await render(<TogetherLive io={{ overview }} roundDetail={roundDetail} fallback={<p data-testid="fallback">none</p>} />);
    await act(async () => {});
    expect(roundDetail).toHaveBeenCalledTimes(1);
    expect(roundDetail).toHaveBeenCalledWith(entry.roundId);
    expect(m.el.querySelector('[data-testid="together-live"]')).not.toBeNull();
    expect(m.el.querySelector('[data-testid="fallback"]')).toBeNull();
    m.done();
    const none = await render(<TogetherLive io={{ overview: async () => ({ consentedRounds: [], consentError: null }) as unknown as FlOverview }} roundDetail={roundDetail} fallback={<p data-testid="fallback">none</p>} />);
    await act(async () => {});
    expect(none.el.querySelector('[data-testid="fallback"]')).not.toBeNull();
    none.done();
  });

  it("a joined round that left the list still shows, read from core's seen entry (#1409/#1414 review)", async () => {
    const roundDetail = vi.fn(async () => detail({ listed: false, frl: { status: "accepted", block: 3700, recordDigest: "0x" + "ee".repeat(32) } }));
    const m = await render(
      <TogetherLive
        io={{ overview: async () => ({ consentedRounds: [entry.roundId], consentError: null }) as unknown as FlOverview }}
        roundDetail={roundDetail}
        fallback={<p data-testid="fallback">none</p>}
      />,
    );
    await act(async () => {});
    expect(roundDetail).toHaveBeenCalledWith(entry.roundId);
    expect(m.el.querySelector('[data-testid="together-live-chain"]')!.textContent).toContain("Accepted on chain at block 3,700");
    expect(m.el.querySelector('[data-testid="together-live-closed"]')!.textContent).toContain("This round has closed");
    m.done();
  });

  it("a failed joined-round list read shows an error, not the empty-round fallback", async () => {
    const m = await render(<TogetherLive io={{ overview: async () => ({ consentedRounds: [], consentError: "fl_consent.json is not valid JSON" }) as unknown as FlOverview }} roundDetail={vi.fn(async () => Promise.reject(new Error("not seen")))} fallback={<p data-testid="fallback">none</p>} />);
    await act(async () => {});
    expect(m.el.querySelector('[data-testid="together-live-error"]')?.textContent).toContain("fl_consent.json is not valid JSON");
    expect(m.el.querySelector('[data-testid="fallback"]')).toBeNull();
    expect(m.el.querySelector('[data-testid="together-live"]')).toBeNull();
    m.done();
  });

  it("keeps readable rounds and warns when another joined round detail fails", async () => {
    const missing = "0x" + "4f".repeat(32);
    const m = await render(<TogetherLive io={{ overview: async () => ({ consentedRounds: [entry.roundId, missing], consentError: null }) as unknown as FlOverview }} roundDetail={async (id) => id === entry.roundId ? detail() : Promise.reject(new Error("offline"))} fallback={<p data-testid="fallback">none</p>} />);
    await act(async () => {});
    expect(m.el.querySelector('[data-testid="together-live"]')).not.toBeNull();
    expect(m.el.querySelector('[data-testid="together-live-partial"]')?.textContent).toContain("1 joined round could not be read");
    expect(m.el.querySelector('[data-testid="fallback"]')).toBeNull();
    m.done();
  });

  it("shows read error when every joined detail fails", async () => {
    const m = await render(<TogetherLive io={{ overview: async () => ({ consentedRounds: [entry.roundId], consentError: null }) as unknown as FlOverview }} roundDetail={async () => Promise.reject(new Error("offline"))} fallback={<p data-testid="fallback">none</p>} />);
    await act(async () => {});
    expect(m.el.querySelector('[data-testid="together-live-error"]')).not.toBeNull();
    expect(m.el.querySelector('[data-testid="fallback"]')).toBeNull();
    m.done();
  });

  it("shows a read error when overview rejects, not a no-round claim", async () => {
    const m = await render(<TogetherLive io={{ overview: async () => Promise.reject(new Error("offline")) }} roundDetail={vi.fn()} fallback={<p data-testid="fallback">none</p>} />);
    await act(async () => {});
    expect(m.el.querySelector('[data-testid="together-live-error"]')).not.toBeNull();
    expect(m.el.querySelector('[data-testid="fallback"]')).toBeNull();
    m.done();
  });

  it("does not show account A's pending overview or detail after an account switch or sign-out", async () => {
    let resolveOverviewA!: (value: FlOverview) => void;
    let resolveDetailA!: (value: RoundDetail) => void;
    const overviewA = new Promise<FlOverview>((resolve) => { resolveOverviewA = resolve; });
    const detailA = new Promise<RoundDetail>((resolve) => { resolveDetailA = resolve; });
    const roundDetailA = vi.fn(() => detailA);
    const el = document.createElement("div");
    document.body.appendChild(el);
    const root = createRoot(el);
    const fallback = <JoinedRoundsEmpty />;
    await act(async () => root.render(<TogetherLive key="signed-in:A" io={{ overview: () => overviewA }} roundDetail={roundDetailA} fallback={fallback} />));
    await act(async () => root.render(<TogetherLive key="signed-in:B" io={{ overview: async () => ({ consentedRounds: [], consentError: null }) as unknown as FlOverview }} roundDetail={vi.fn()} fallback={fallback} />));
    await act(async () => { resolveOverviewA({ consentedRounds: [entry.roundId], consentError: null } as unknown as FlOverview); await overviewA; });
    expect(roundDetailA).not.toHaveBeenCalled();
    expect(el.querySelector('[data-testid="together-live"]')).toBeNull();
    expect(el.querySelector('[data-testid="rounds-live-not-live"]')).not.toBeNull();
    await act(async () => root.render(<TogetherLive key="signed-in:A-detail" io={{ overview: async () => ({ consentedRounds: [entry.roundId], consentError: null }) as unknown as FlOverview }} roundDetail={roundDetailA} fallback={fallback} />));
    expect(roundDetailA).toHaveBeenCalledTimes(1);
    await act(async () => root.render(<TogetherLive key="signed-out" io={{ overview: async () => ({ consentedRounds: [], consentError: null }) as unknown as FlOverview }} roundDetail={vi.fn()} fallback={fallback} />));
    await act(async () => { resolveDetailA(detail()); await detailA; });
    expect(el.querySelector('[data-testid="together-live"]')).toBeNull();
    expect(el.querySelector('[data-testid="together-live-error"]')).toBeNull();
    act(() => root.unmount());
    el.remove();
  });

  it("empty joined-round copy does not claim there are no live network rounds", async () => {
    const m = await render(<JoinedRoundsEmpty />);
    expect(m.el.textContent).toContain("No joined rounds on this computer yet.");
    expect(m.el.textContent).toContain("does not determine whether another group round is live");
    m.done();
  });
});
