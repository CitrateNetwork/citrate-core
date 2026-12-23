// FL round cards (0.5.2, first cut): with the flag OFF the app renders exactly what it rendered
// before the feature existed. The snapshots in __snapshots__/ were written from the code BEFORE the
// round cards were added (the commit that adds this file changes no surface), so a later diff in
// these strings means flag OFF changed behaviour.
//
// #653 (0.5.4): the Rounds snapshot was re-taken once on purpose. The book now pins both ledgers, so
// Train's "Group rounds not live yet" card names the deployed state (UI truth contract §1). Only
// that paragraph and its source line changed; the flag did not.
//
// FL design (0.5.4, core #683): the Rounds snapshot was re-taken on purpose again. Groups › Rounds
// is now the FL hub (src/fl/Matches.tsx) with its sub-tabs; the flag still only swaps in the round
// cards, and the chat snapshot is unchanged.
//
// L3-WP09 (0.6.0, lifted in L0-WP08a): the Rounds snapshot was re-taken on purpose a third time.
// The tab is Groups › Train together (groups/train), Cluster moved to Node › Machines, and the
// round sub-tab strip shows only in high-control mode. Only the tab strip and the surface's
// data-surface route changed; the surface markup and the chat snapshot are unchanged.
//
// L8-WP11a (0.6.0): the Rounds snapshot was re-taken on purpose again. The root route now shows the
// Train together view (src/fl/together, its round list not read yet in this render) above the
// Matches content; the Matches markup below it, the tab strips and the chat snapshot are unchanged.
//
// TOK1B reroll (0.6.0, network cut core#1654): both snapshots were re-taken on purpose. The shipped
// profile and book are now the TOK1B ones: the band's network label is genesis-2026-12's, the book
// pins WorkMarket (the hub's first render is the read in flight, data-phase "reading", and the
// chat rail says "Reading the round ledgers.") and does not pin PatronageLedger or LoRAFactory
// ("Not available yet on this network"). The flag did not change anything.
//
// 0.6.2 chat order (owner ask 2026-12-13): only the chat snapshot was re-taken on purpose. The group
// thread now reads newest at the bottom with the composer under it (the composer and the status
// line moved after the thread, the thread is a named focusable region). The Rounds snapshot and
// the flag's behaviour are unchanged.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { WagmiProvider } from "wagmi";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { wagmiConfig } from "../wagmi";
import * as flags from "../shell/flags";
import { PlaceView } from "../shell/PlaceView";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import { Groups } from "../surfaces/Groups";
import { groupsSlice } from "../shell/slices/groups";
import type { Store } from "../shell/store";

const rounds = () =>
  renderToStaticMarkup(
    <WagmiProvider config={wagmiConfig}>
      <QueryClientProvider client={new QueryClient()}>
        <PlaceView store={store} s={{ ...freshState("p1"), stage: "done", route: "groups/rounds" }} />
      </QueryClientProvider>
    </WagmiProvider>,
  );

const stubStore = { toast: () => {}, identity: () => ({ wallet: "" }) } as unknown as Store;
const GROUP = { id: "0x" + "ab".repeat(16), name: "Garden club", owner: "0x" + "11".repeat(20), kind: "channel" as const, members: [] };
const chat = () => {
  groupsSlice.set({ groups: [GROUP], selectedId: GROUP.id, roster: [], messages: [] });
  return renderToStaticMarkup(<Groups store={stubStore} s={freshState("p1")} />);
};

describe("FL round cards flag OFF: behaviour is unchanged", () => {
  beforeEach(() => {
    // Preserve the pre-Orchard baseline byte for byte. Only the layout flag changes.
    const original = flags.flag;
    vi.spyOn(flags, "flag").mockImplementation(id => id === "ORCHARD_UI" ? false : original(id));
    vi.stubEnv("VITE_FL_ROUND_CARDS", "");
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllEnvs();
    groupsSlice.set({ groups: [], selectedId: null });
  });

  it("Groups › Rounds renders the same markup as before the feature", () => {
    expect(rounds()).toMatchSnapshot();
  });

  it("a group's chat renders the same markup as before the feature", () => {
    expect(chat()).toMatchSnapshot();
  });
});
