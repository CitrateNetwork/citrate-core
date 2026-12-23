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
  it("only enables the Orchard flow for the opted-in root, with native disclosure", () => {
    const original = flags.flag;
    vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" || original(id));
    expect(render(ROUNDS_ROUTES.matches)).toContain('data-testid="orchard-training"');
    expect(render(ROUNDS_ROUTES.matches)).toContain("<summary>Training overview</summary>");
    expect(render(ROUNDS_ROUTES.live)).not.toContain('data-testid="orchard-training"');
  });

  it.each([
    ["flag off", ""],
    ["flag on", "1"],
  ])("shows the public round view above Matches (%s)", (_n, flag) => {
    vi.stubEnv("VITE_FL_ROUND_CARDS", flag);
    trainTogetherSlice.set({ rounds: ROUND_STATES.openTerms, payouts: PAYOUT_STATES.dark });
    const h = render(ROUNDS_ROUTES.matches);
    const view = at(h, 'data-testid="train-together"');
    const round = at(h, 'data-testid="tt-round"');
    const matches = h.search(MATCHES);
    expect(h).not.toContain('data-testid="orchard-training"');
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
