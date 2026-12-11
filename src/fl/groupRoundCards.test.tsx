// FL round cards (0.5.2, first cut), flag ON. The cards read the round ledgers ONLY through the
// address book (src-tauri/addresses/40204.json). No address: "Group rounds not live yet" and no
// chain read at all. An address with code: deployed, no rounds (#676). A failed read: unknown, never
// a fabricated round. The design's round states exist only as labelled fixtures, here in tests.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { createRoot } from "react-dom/client";
import { act } from "react";
import { WagmiProvider } from "wagmi";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { wagmiConfig } from "../wagmi";
import { PlaceView } from "../shell/PlaceView";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import { Groups } from "../surfaces/Groups";
import { groupsSlice } from "../shell/slices/groups";
import type { Store } from "../shell/store";
import realBook from "../../src-tauri/addresses/40204.json";
// The r1007 book as 0.5.x shipped it (both round ledgers pinned at block 0, #653). The shipped TOK1B
// book (0.6.0) pins FederatedRoundLedger but not PatronageLedger.
import r1007Book from "./fixtures/r1007-book.json";

const TOK1B_FRL = "0x3c3c3f978cf13888d57caa63fe14b24b1470f55e";
import { flRoundCardsEnabled } from "./roundCardsFlag";
import { readGroupRounds, roundLedgerPins, type GroupRoundsReading } from "./groupRoundsLedger";
import { GroupRoundsCard, GroupRoundsView } from "./GroupRoundsCard";
import { FIXTURE_ROUND_STATES, FixtureRoundCard } from "./fixtures/groupRoundStates.fixture";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const FRL = "0x" + "a1".repeat(20);
const PL = "0x" + "b2".repeat(20);
// The real book with neither round ledger, plus `extra` (today's r1006 book pins PatronageLedger).
const withoutLedgers = (): Record<string, string> => {
  const a: Record<string, string> = { ...(realBook.addresses as Record<string, string>) };
  delete a.PatronageLedger;
  delete a.FederatedRoundLedger;
  return a;
};
const bookWith = (extra: Record<string, string>) => ({ addresses: { ...withoutLedgers(), ...extra } });

const BANNED = /earn|income|projected|estimate|reward|yield|apy|\bfinal(ized)?\b/i;

describe("the flag", () => {
  afterEach(() => vi.unstubAllEnvs());
  it("is OFF by default", () => {
    vi.stubEnv("VITE_FL_ROUND_CARDS", "");
    expect(flRoundCardsEnabled()).toBe(false);
  });
  it("is ON only for exactly 1", () => {
    for (const v of ["true", "0", "yes", " 1"]) {
      vi.stubEnv("VITE_FL_ROUND_CARDS", v);
      expect(flRoundCardsEnabled(), v).toBe(false);
    }
    vi.stubEnv("VITE_FL_ROUND_CARDS", "1");
    expect(flRoundCardsEnabled()).toBe(true);
  });
});

describe("address book pins", () => {
  it("the r1007 book pins both ledgers at their block-0 addresses (#653)", () => {
    // r1007 block 0 carries both (citrate-chain main's root book); the app's sync now emits both.
    expect(roundLedgerPins(r1007Book)).toEqual([
      { name: "FederatedRoundLedger", address: "0x25fc02fbfad9589d0dde84f858d0962bfa0253c5" },
      { name: "PatronageLedger", address: "0x41f68b9e710585b064459a0ec706148fbf503659" },
    ]);
  });
  it("the shipped TOK1B book pins FederatedRoundLedger and not PatronageLedger (absent from the TOK1B block 0)", () => {
    expect(roundLedgerPins(realBook)).toEqual([
      { name: "FederatedRoundLedger", address: TOK1B_FRL },
      { name: "PatronageLedger", address: null },
    ]);
  });
  it("a malformed or zero address is not a pin", () => {
    const pins = roundLedgerPins(bookWith({ FederatedRoundLedger: "0x1234", PatronageLedger: "0x" + "0".repeat(40) }));
    expect(pins.map((p) => p.address)).toEqual([null, null]);
  });
  it("reads both pins, lowercased", () => {
    const pins = roundLedgerPins(bookWith({ FederatedRoundLedger: FRL.toUpperCase().replace("0X", "0x"), PatronageLedger: PL }));
    expect(pins.map((p) => p.address)).toEqual([FRL, PL]);
  });
});

describe("readGroupRounds", () => {
  it("no address in the book: not live, and nothing is read from the chain", async () => {
    const codeSize = vi.fn();
    const r = await readGroupRounds(bookWith({}), codeSize);
    expect(r).toEqual({ kind: "not-live", missing: ["FederatedRoundLedger", "PatronageLedger"] });
    expect(codeSize).not.toHaveBeenCalled();
  });
  it("the shipped TOK1B book (no PatronageLedger): not live, and nothing is read from the chain", async () => {
    const codeSize = vi.fn(async () => 1);
    const r = await readGroupRounds(realBook, codeSize);
    expect(r).toEqual({ kind: "not-live", missing: ["PatronageLedger"] });
    expect(codeSize).not.toHaveBeenCalled();
  });
  it("the r1007 book (both pinned): code is read at the book addresses", async () => {
    const codeSize = vi.fn(async () => 1);
    const r = await readGroupRounds(r1007Book, codeSize);
    expect(r.kind).toBe("deployed-no-rounds");
    expect(codeSize.mock.calls.map((c) => c[0])).toEqual(["0x25fc02fbfad9589d0dde84f858d0962bfa0253c5", "0x41f68b9e710585b064459a0ec706148fbf503659"]);
  });
  it("one ledger pinned is still not live, and still no read", async () => {
    const codeSize = vi.fn();
    const r = await readGroupRounds(bookWith({ FederatedRoundLedger: FRL }), codeSize);
    expect(r).toEqual({ kind: "not-live", missing: ["PatronageLedger"] });
    expect(codeSize).not.toHaveBeenCalled();
  });
  it("both pinned with code: deployed, no rounds, with the code sizes read", async () => {
    const codeSize = vi.fn(async (a: string) => (a === FRL ? 9000 : 4000));
    const r = await readGroupRounds(bookWith({ FederatedRoundLedger: FRL, PatronageLedger: PL }), codeSize);
    expect(r).toEqual({
      kind: "deployed-no-rounds",
      ledgers: [
        { name: "FederatedRoundLedger", address: FRL, codeSize: 9000 },
        { name: "PatronageLedger", address: PL, codeSize: 4000 },
      ],
    });
    expect(codeSize.mock.calls.map((c) => c[0])).toEqual([FRL, PL]);
  });
  it("pinned but no code at the address: not live (no-code)", async () => {
    const r = await readGroupRounds(bookWith({ FederatedRoundLedger: FRL, PatronageLedger: PL }), async (a) => (a === PL ? 0 : 9000));
    expect(r).toEqual({ kind: "no-code", empty: ["PatronageLedger"] });
  });
  it("a failed read is unknown, never zero and never deployed", async () => {
    const r = await readGroupRounds(bookWith({ FederatedRoundLedger: FRL, PatronageLedger: PL }), async () => {
      throw new Error("rpc down");
    });
    expect(r).toEqual({ kind: "unavailable", reason: "rpc down" });
  });
});

describe("GroupRoundsView copy", () => {
  const states: GroupRoundsReading[] = [
    { kind: "loading" },
    { kind: "not-live", missing: ["FederatedRoundLedger", "PatronageLedger"] },
    { kind: "no-code", empty: ["PatronageLedger"] },
    { kind: "unavailable", reason: "rpc down" },
    { kind: "deployed-no-rounds", ledgers: [{ name: "FederatedRoundLedger", address: FRL, codeSize: 9000 }, { name: "PatronageLedger", address: PL, codeSize: 4000 }] },
  ];
  const view = (r: GroupRoundsReading, variant: "chat" | "tab" = "tab") => renderToStaticMarkup(<GroupRoundsView reading={r} variant={variant} />);

  it("not live and no-code use the required wording", () => {
    expect(view(states[1])).toContain("Group rounds not live yet");
    expect(view(states[1], "chat")).toContain("Group rounds not live yet");
    expect(view(states[2])).toContain("Group rounds not live yet");
    expect(view(states[2])).toContain("no contract code");
  });
  it("#676: deployed ledgers say Group rounds not live yet with deployed, no rounds, never dormant", () => {
    for (const variant of ["tab", "chat"] as const) {
      const h = view(states[4], variant);
      expect(h).toContain("Group rounds not live yet");
      expect(h).toContain("deployed, no rounds");
      expect(h).not.toMatch(/dormant|Deployed · dormant|audited|round open|running|live round/i);
    }
  });
  it("unavailable shows unknown with the reason, not a zero", () => {
    const h = view(states[3]);
    expect(h).toContain("—");
    expect(h).toContain("rpc down");
    expect(h).not.toMatch(/>0</);
  });
  it("names its data source in every state (Rule 7)", () => {
    for (const r of states) expect(view(r)).toContain("40204.json");
  });
  it("has no rewards projection or earning language, and no fixture label, in any production state", () => {
    for (const r of states) for (const v of ["chat", "tab"] as const) {
      const h = view(r, v);
      expect(h, `${r.kind}/${v}`).not.toMatch(BANNED);
      expect(h.toLowerCase(), `${r.kind}/${v}`).not.toContain("fixture");
    }
  });
});

describe("the design's round states are fixtures, and only in tests", () => {
  it("every fixture card is labelled fixture and has no earning language", () => {
    expect(FIXTURE_ROUND_STATES.length).toBeGreaterThanOrEqual(3);
    for (const f of FIXTURE_ROUND_STATES) {
      const h = renderToStaticMarkup(<FixtureRoundCard state={f} />);
      expect(h.toLowerCase()).toContain("fixture");
      expect(h, f.status).not.toMatch(BANNED);
    }
  });
  it("no production module imports the fixtures", () => {
    const hits: string[] = [];
    const walk = (dir: string) => {
      for (const n of readdirSync(dir)) {
        const p = join(dir, n);
        if (statSync(p).isDirectory()) walk(p);
        else if (/\.(ts|tsx)$/.test(n) && !/\.test\.(ts|tsx)$/.test(n) && !p.includes(`${join("fl", "fixtures")}`)) {
          if (readFileSync(p, "utf8").includes("groupRoundStates.fixture")) hits.push(p);
        }
      }
    };
    walk(join(__dirname, ".."));
    expect(hits).toEqual([]);
  });
});

describe("flag ON in the app", () => {
  beforeEach(() => vi.stubEnv("VITE_FL_ROUND_CARDS", "1"));
  afterEach(() => {
    vi.unstubAllEnvs();
    vi.restoreAllMocks();
    groupsSlice.set({ groups: [], selectedId: null });
  });

  const rounds = () =>
    renderToStaticMarkup(
      <WagmiProvider config={wagmiConfig}>
        <QueryClientProvider client={new QueryClient()}>
          <PlaceView store={store} s={{ ...freshState("p1"), stage: "done", route: "groups/rounds" }} />
        </QueryClientProvider>
      </WagmiProvider>,
    );

  it("Groups › Rounds shows the card, not the PatronageLedger read (V11)", () => {
    const h = rounds();
    expect(h).toContain('data-testid="group-rounds-card"');
    // The shipped TOK1B book has no PatronageLedger, so the card is "not live" from the book alone
    // and names the missing ledger (the r1007 book pinned both, so its first render was the code read).
    expect(h).toContain('data-reading="not-live"');
    expect(h).toContain("does not list PatronageLedger");
    // L3-WP09 named the tab "Train together", so the tab strip is left out: the surface itself
    // still shows no old Train copy.
    const surface = h.slice(h.indexOf("data-surface="));
    expect(surface).toContain('data-testid="group-rounds-card"');
    expect(surface).not.toContain("Train together");
    expect(h).not.toContain("reads live");
  });

  it("a group's chat reads the round ledgers in its details rail and offers no join (0.5.4 FL design)", () => {
    const stubStore = { toast: () => {}, identity: () => ({ wallet: "" }) } as unknown as Store;
    const GROUP = { id: "0x" + "ab".repeat(16), name: "Garden club", owner: "0x" + "11".repeat(20), kind: "channel" as const, members: [] };
    groupsSlice.set({ groups: [GROUP], selectedId: GROUP.id, roster: [], messages: [] });
    const h = renderToStaticMarkup(<Groups store={stubStore} s={freshState("p1")} />);
    // Board 02 replaces the card above the thread with the rail's Rounds section (first render: reading).
    // The shipped TOK1B book pins WorkMarket, so the rail's first render is the read in flight; with
    // the r1007 book (no WorkMarket) it said "Group rounds not live yet" from the book alone.
    expect(h).toContain('data-testid="rail-rounds"');
    expect(h).toContain("Reading the round ledgers.");
    expect(h).not.toContain('data-testid="group-rounds-card"');
    expect(h).not.toMatch(/>Join( round)?</);
  });

  it("mounted with a book missing a ledger, the card never calls the chain", async () => {
    const codeSize = vi.fn(async () => 1);
    const el = document.createElement("div");
    const root = createRoot(el);
    await act(async () => root.render(<GroupRoundsCard variant="tab" codeSize={codeSize} book={bookWith({ PatronageLedger: PL })} />));
    expect(el.textContent).toContain("Group rounds not live yet");
    expect(codeSize).not.toHaveBeenCalled();
    act(() => root.unmount());
  });

  it("mounted with the r1007 book (both pinned), the card reads code at the r1007 addresses", async () => {
    const codeSize = vi.fn(async () => 1);
    const el = document.createElement("div");
    const root = createRoot(el);
    await act(async () => root.render(<GroupRoundsCard variant="tab" codeSize={codeSize} book={r1007Book} />));
    expect(codeSize.mock.calls.map((c) => c[0])).toEqual(["0x25fc02fbfad9589d0dde84f858d0962bfa0253c5", "0x41f68b9e710585b064459a0ec706148fbf503659"]);
    act(() => root.unmount());
  });

  it("mounted with the shipped TOK1B book (no PatronageLedger), the card never calls the chain and says not live", async () => {
    const codeSize = vi.fn(async () => 1);
    const el = document.createElement("div");
    const root = createRoot(el);
    await act(async () => root.render(<GroupRoundsCard variant="tab" codeSize={codeSize} />));
    expect(codeSize).not.toHaveBeenCalled();
    expect(el.textContent).toContain("Group rounds not live yet");
    expect(el.textContent).toContain("does not list PatronageLedger");
    act(() => root.unmount());
  });

  it("mounted with both pins, the card reads code size and shows deployed, no rounds", async () => {
    const codeSize = vi.fn(async () => 1234);
    const el = document.createElement("div");
    const root = createRoot(el);
    await act(async () => root.render(<GroupRoundsCard variant="tab" codeSize={codeSize} book={bookWith({ FederatedRoundLedger: FRL, PatronageLedger: PL })} />));
    expect(codeSize).toHaveBeenCalledTimes(2);
    expect(el.textContent).toContain("Group rounds not live yet");
    expect(el.textContent).toContain("deployed, no rounds");
    expect(el.textContent).not.toMatch(/dormant/i);
    act(() => root.unmount());
  });
});
