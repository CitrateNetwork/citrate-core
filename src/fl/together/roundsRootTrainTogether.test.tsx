// L8-WP11a (rework after L0's seam answer): Groups > Train together is groups/train, rendered by
// RoundsRoute as groups/rounds. The root route shows the Train together view, public round at the
// top, above the existing Matches content; a sub-tab route renders exactly as before, without it.
import { afterEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { WagmiProvider } from "wagmi";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { wagmiConfig } from "../../wagmi";
import { store } from "../../shell/store";
import * as flags from "../../shell/flags";
import { freshState } from "../../shell/state";
import { ROUNDS_ROUTES, RoundsRoute } from "../RoundsRoute";
import { PAYOUT_STATES, ROUND_STATES } from "../fixtures/trainTogether";
import { trainTogetherSlice } from "./trainTogetherSlice";

const render = (route: string) =>
  renderToStaticMarkup(
    <WagmiProvider config={wagmiConfig}>
      <QueryClientProvider client={new QueryClient()}>
        <RoundsRoute route={route} store={store} s={{ ...freshState("p1"), stage: "done", route }} />
      </QueryClientProvider>
    </WagmiProvider>,
  );

const at = (h: string, marker: string) => h.indexOf(marker);
const MATCHES = /data-testid="(?:matches-today|matches-live|group-rounds-card)"/;

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
  trainTogetherSlice.set({ rounds: { status: "notRead" }, payouts: { status: "notRead" } });
});

describe("Groups > Train together root route", () => {
  it("shows Orchard by default only at the root, with native disclosure", () => {
    expect(render(ROUNDS_ROUTES.matches)).toContain('data-testid="orchard-training"');
    expect(render(ROUNDS_ROUTES.matches)).toContain("<summary>Training overview</summary>");
    expect(render(ROUNDS_ROUTES.live)).not.toContain('data-testid="orchard-training"');
  });

  it.each([
    [true, ""], [true, "1"], [false, ""], [false, "1"],
  ] as const)("shows the public round above Matches (Orchard %s, round cards %s)", (orchard, cards) => {
    const original = flags.flag;
    if (!orchard) vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" ? false : original(id));
    vi.stubEnv("VITE_FL_ROUND_CARDS", cards);
    trainTogetherSlice.set({ rounds: ROUND_STATES.openTerms, payouts: PAYOUT_STATES.dark });
    const h = render(ROUNDS_ROUTES.matches);
    const view = at(h, 'data-testid="train-together"');
    const round = at(h, 'data-testid="tt-round"');
    const matches = h.search(MATCHES);
    expect(h.includes('data-testid="orchard-training"')).toBe(orchard);
    expect(view).toBeGreaterThanOrEqual(0);
    expect(matches).toBeGreaterThan(view);
    expect(round).toBeGreaterThan(view);
    expect(round).toBeLessThan(matches);
  });

  it.each(Object.entries(ROUNDS_ROUTES).filter(([k]) => k !== "matches"))("sub-tab %s does not show it", (_k, route) => {
    trainTogetherSlice.set({ rounds: ROUND_STATES.openTerms, payouts: PAYOUT_STATES.dark });
    expect(render(route)).not.toContain('data-testid="train-together"');
  });
});
