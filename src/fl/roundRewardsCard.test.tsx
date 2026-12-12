// L8-WP16a: Node › Rewards › Round rewards from named sources. Replaces the false fixed text
// "The round ledgers are not deployed" (FRL and PatronageLedger are in block 0 on r1007).
import { describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
// The StateMatrix scenarios start from the r1007 book as 0.5.x shipped it (no WorkMarket, the
// "today" / not-deployed state). The shipped TOK1B book pins WorkMarket (0.6.0), so these states are
// fixtures, never the shipped book.
import realBook from "./fixtures/r1007-book.json";
import { bookOnlyState, readFlNetworkState, ROUNDS_NOT_LIVE, type FlNetworkState } from "./networkState";
import { RoundRewardsCard } from "./RoundRewardsCard";

const reads = { codeSize: async () => 1000, viewCall: async () => "0x" + "0".repeat(64) };

async function mount(state: FlNetworkState, go?: (r: string) => void) {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(<RoundRewardsCard state={state} go={go} />));
  return { el, done: () => (act(() => root.unmount()), el.remove()) };
}

describe("RoundRewardsCard (L8-WP16a)", () => {
  it("round_card_matches_frl_deployed_state: ledgers deployed on r1007, group rounds not live yet", async () => {
    const m = await mount(await readFlNetworkState(realBook, reads));
    const card = m.el.querySelector('[data-testid="round-rewards"]')!;
    expect(card.textContent).toContain(ROUNDS_NOT_LIVE);
    expect(card.querySelector('[data-ledger="FederatedRoundLedger"]')!.textContent).toContain("FederatedRoundLedger: deployed");
    expect(card.querySelector('[data-ledger="PatronageLedger"]')!.textContent).toContain("PatronageLedger: deployed");
    expect(card.textContent).not.toContain("not deployed");
    expect(card.textContent).not.toContain("after mainnet");
    m.done();
  });
  it("a failed ledger read is unknown, never zero or not deployed", async () => {
    const m = await mount(await readFlNetworkState(realBook, { ...reads, codeSize: async () => Promise.reject(new Error("rpc down")) }));
    const frl = m.el.querySelector('[data-ledger="FederatedRoundLedger"]')!;
    expect(frl.textContent).toContain("rpc down");
    expect(frl.textContent).not.toContain("deployed");
    m.done();
  });
  it("before the reads answer it says Reading", async () => {
    const m = await mount(bookOnlyState(realBook));
    expect(m.el.querySelector('[data-ledger="PatronageLedger"]')!.textContent).toContain("PatronageLedger: Reading");
    m.done();
  });
  it("payouts say the required dark words, with no amount and no money control", async () => {
    const m = await mount(await readFlNetworkState(realBook, reads));
    expect(m.el.querySelector('[data-testid="round-rewards-payouts"]')!.textContent).toBe("Payouts open after the security review.");
    expect(m.el.textContent).not.toMatch(/\d\s*SALT/);
    expect([...m.el.querySelectorAll("button")].map((b) => b.textContent)).not.toContain("Claim");
    m.done();
  });
  it("links to Train together", async () => {
    const go = vi.fn();
    const m = await mount(await readFlNetworkState(realBook, reads), go);
    const b = [...m.el.querySelectorAll("button")].find((x) => x.textContent === "Open Train together")!;
    await act(async () => b.click());
    expect(go).toHaveBeenCalledWith("groups/train");
    m.done();
  });
});
