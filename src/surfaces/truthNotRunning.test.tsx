// C1-V (UI truth contract v1, citrate-chain docs/ui-truth/UI_TRUTH_CONTRACT.md) — the
// No checkpoint readings in these vitals. Keep the distinction between checkpoint voting
// and enforcement, avoid seeded or stale values and show "—" plus a reason for missing data.
//
//   V1  unsupported finality claims (Dashboard, Node, setup cards, demo agent)
//   V2  heartbeat "last ack 4s ago" stuck at its seed value, sold as slashing protection
//   V3  pin projections (bonded x 0.0075 "per month") and "challenges passed" (pins x 9 + 4)
//   V10 seeded height 131,204 and persisted node state shown before the first poll
//   V11 Groups › Train together: "Group rounds not live yet" in both ledger states (absent, or deployed
//       and unable to run); the unrouted Train surface was deleted in 0.6.0 L3-WP12
import { describe, it, expect, vi, afterEach } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { createRoot } from "react-dom/client";
import { act } from "react";
import { readFileSync } from "node:fs";

vi.mock("../bridge/mode", () => ({
  BRIDGE_MODE: "tauri" as const,
  assertSimAllowed: () => {},
}));

// Dashboard reads the public RPC through wagmi hooks; the static render only needs their
// return shapes. The live height is "pending" so the vitals fall back to the local node.
vi.mock("wagmi", () => ({
  useBlockNumber: () => ({ data: undefined, isPending: true, error: null }),
  useReadContract: () => ({ data: undefined }),
}));
// The right rail (widgets, daemons, chat) is not under test here.
vi.mock("../components/AgentChat", () => ({ AgentChat: () => null }));
vi.mock("../widgets/WidgetsPanel", () => ({ WidgetsPanel: () => null }));
vi.mock("../daemons/DaemonsPanel", () => ({ DaemonsPanel: () => null }));

import { NetworkDashboard } from "./Dashboard";
import { renderRewards, renderStatus } from "./node/nodePage.fixture";
import { groupRoundsLive, missingRoundLedgers, ROUND_SETTLEMENT_WIRED } from "../fl/roundLedgers";
import { GroupRoundsCard } from "../fl/GroupRoundsCard";
import { GRAPH, NODE_LOG_TEMPLATES } from "../data/seed";
import { listSetupCards } from "../setup/registry";
import { cardCopy } from "../setup/copy";
import "../setup/cards";
import { createDemoProvider, type AgentContext, type ToolCall } from "../agent/harness";
import { freshState, loadState, PERSIST_KEYS, STORAGE_KEY, type AppState } from "../shell/state";
import { store, type Store } from "../shell/store";
import { bridge } from "../bridge";
import book from "../../src-tauri/addresses/40204.json";
// The r1007 book as 0.5.x shipped it (both round ledgers at block 0, #653); the TOK1B book (0.6.0)
// has no PatronageLedger.
import r1007Book from "../fl/fixtures/r1007-book.json";

const stub = { walletIsLinked: () => true, refreshEarnings: () => {}, toast: () => {}, identity: () => ({ wallet: "" }) } as unknown as Store;

function running(over: Partial<AppState> = {}): AppState {
  return { ...freshState("p1"), node: "synced", peers: 3, syncPct: 100, height: 499_058, ...over };
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("V1 — finality and block production are separate", () => {
  it("the Dashboard distinguishes a missing reading from a finalized height of zero", () => {
    const html = renderToStaticMarkup(<NetworkDashboard store={stub} s={running()} />);
    expect(html).not.toContain("BFT checkpoint every");
    expect(html).not.toContain("checkpoint age");
    expect(html).toContain("checkpoint voting with enforcement off");
    expect(html).toContain("A finalized height of 0 refers to the genesis block");
    expect(html).toMatch(/>Finality<\/span>\s*<span[^>]*>—<\/span>\s*<span[^>]*>no live reading<\/span>/);
    expect(html).not.toContain("not running yet");
  });

  it("Node status keeps a production hold separate from checkpoint finality", () => {
    const hold = "Block production is off: this node has 1 peer(s), it needs at least 2.";
    const html = renderStatus(stub, running({ peers: 1, miningHold: hold }));
    expect(html).toContain(hold);
    expect(html).toContain("Confirmations measure block depth");
    expect(html).toContain("Sync and block production do not wait for finality");
    expect(html).not.toMatch(/finality is not running/i);
  });

  it("the demo chain facts do not invent a network status", () => {
    expect(GRAPH.nodes.find((n) => n.id === "c1")?.detail).toContain("Sync and block production do not wait for finality");
  });

  it("the first-run setup cards do not describe finality or earnings as live", () => {
    // L3-WP07: the setup cards replace the retired first-run coach.
    const text = listSetupCards().flatMap(cardCopy).join(" ").toLowerCase();
    expect(text.length).toBeGreaterThan(0);
    expect(text).not.toContain("finality");
    expect(text).not.toContain("earns");
    expect(text).not.toContain("earnings");
  });

  it("the sim log tail has no finality vote, heartbeat ack or pin challenge lines", () => {
    const lines = NODE_LOG_TEMPLATES.join("\n");
    expect(lines).not.toMatch(/finality|checkpoint vote/);
    expect(lines).not.toMatch(/heartbeat/);
    expect(lines).not.toMatch(/pin: challenge/);
  });

  it("the model context carries no finality age", () => {
    expect(Object.keys(store.snapshot())).not.toContain("finalityAge");
  });

  it("the built-in agent explains genesis without claiming a live checkpoint reading", async () => {
    vi.useFakeTimers();
    const ctx: AgentContext = { height: 499_058, peers: 3, nodeState: "synced", staked: 0, liquid: 0, claimable: 0, earningsToday: 0, walletAddr: "0xabc", tier: "pilot" };
    let text = "";
    const done = createDemoProvider(() => ctx).send({
      messages: [{ role: "user", content: "what's the network status?" }],
      callbacks: { onStatus: () => {}, onToken: (t: string) => (text += t), onToolCall: async (_c: ToolCall) => "ok" },
    });
    await vi.runAllTimersAsync();
    await done;
    expect(text).not.toMatch(/BFT|checkpoint settled|checkpoints land/i);
    expect(text).not.toMatch(/finality is not running/i);
    expect(text).toContain("A finalized height of 0 refers to the genesis block");
    expect(text).toContain("Sync and block production do not wait for finality");
    expect(text).toContain("499,058");
  });
});

describe("V2 — heartbeat has no source, so it shows unavailable", () => {
  it("never renders a seeded ack age or a slashing-protection claim", () => {
    // K3: Node › Rewards and Status draw no Heartbeat row at all: there is no source for one.
    for (const html of [renderRewards(stub, running()), renderStatus(stub, running())]) {
      expect(html).not.toMatch(/last ack \d+s ago/);
      expect(html).not.toContain("slashing protection");
      expect(html).not.toContain("NematocystSlashing");
      expect(html).not.toContain("Heartbeat");
    }
  });

  it("is not part of app state (nothing to go stale)", () => {
    expect("hb" in freshState("p1")).toBe(false);
  });
});

describe("V3 — pin bonds are dormant", () => {
  const pins = [
    { cid: "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi", bond: 120, cadH: 6, nextIn: 400, last: "ok" },
  ] as unknown as AppState["pins"];

  it("shows 'Pin bonds not live yet' and no projection or challenge tallies", () => {
    // K3: pin rewards are on Node › Rewards (local pins are Storage › Pins).
    const html = renderRewards(stub, running({ pins }));
    expect(html).toContain("Pin bonds not live yet");
    expect(html).not.toContain("Projected");
    expect(html).not.toContain("at current demand");
    expect(html).not.toMatch(/passed · 0 failed/);
    // 1 pin x 9 + 4 = 13 was the made-up "challenges passed" figure.
    expect(html).not.toContain(">13<");
    expect(html).not.toContain("Plan &amp; sign");
  });
});

describe("V10 — no seeded height or persisted node state before the first poll", () => {
  it("a fresh state has no height reading (0 = not read), not a seeded 131,2xx", () => {
    const s = freshState("p1");
    expect(s.height).toBe(0);
  });

  it("the Dashboard shows '—' for the local node height until the node reports one", () => {
    const html = renderToStaticMarkup(<NetworkDashboard store={stub} s={running({ height: 0 })} />);
    expect(html).not.toMatch(/>131,2\d\d</);
    expect(html).toContain("not read yet");
  });

  it("node state, sync percent and peers are not persisted", () => {
    expect(PERSIST_KEYS).not.toContain("node");
    expect(PERSIST_KEYS).not.toContain("syncPct");
    expect(PERSIST_KEYS).not.toContain("peers");
  });

  it("a state saved by an older build does not bring back the last session's node state", () => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify({ persona: "p1", node: "validating", syncPct: 100, peers: 9 }));
    try {
      const s = loadState();
      expect(s.node).toBe("off");
      expect(s.syncPct).toBe(0);
      expect(s.peers).toBe(0);
    } finally {
      localStorage.removeItem(STORAGE_KEY);
    }
  });
});

describe("V11 — group rounds are not live on 40204", () => {
  it("the r1007 book pins both ledgers (#653) and the shipped TOK1B book lacks PatronageLedger; rounds read as not live on both", () => {
    // r1007 block 0: both ledgers deployed and in the book. No account holds SETTLER_ROLE, so no
    // round can be recorded: still not live (truth contract §1, both ledger states).
    expect(missingRoundLedgers(r1007Book.addresses)).toEqual([]);
    expect(ROUND_SETTLEMENT_WIRED).toBe(false);
    expect(groupRoundsLive(r1007Book.addresses)).toBe(false);
    // TOK1B (0.6.0): PatronageLedger is not in the block-0 book.
    expect(missingRoundLedgers(book.addresses)).toEqual(["PatronageLedger"]);
    expect(groupRoundsLive(book.addresses)).toBe(false);
    expect(missingRoundLedgers({ PatronageLedger: "0x" + "0".repeat(40) })).toEqual(["PatronageLedger", "FederatedRoundLedger"]);
    expect(groupRoundsLive({ PatronageLedger: "0x00000000000000000000000000000000000000AB", FederatedRoundLedger: "0x00000000000000000000000000000000000000CD" })).toBe(false);
  });

  it("the group rounds card on the r1007 book (no WorkMarket) shows 'Group rounds not live yet', names WorkMarket, and never reads training status", async () => {
    // L3-WP12: Groups › Train together (RoundsRoute) and the top of a group's chat show this card.
    // The card needs FederatedRoundLedger and WorkMarket (lead 2026-12-11, the pair the FL network
    // state calls rounds-live); the r1007 book has no WorkMarket, so nothing is read from the chain.
    const status = vi.spyOn(bridge.training, "status");
    const codeSize = vi.fn(async () => 1000);
    const el = document.createElement("div");
    const root = createRoot(el);
    await act(async () => {
      root.render(<GroupRoundsCard variant="tab" book={r1007Book} codeSize={codeSize} />);
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(el.textContent).toContain("Group rounds not live yet");
    expect(el.textContent).toContain("does not list WorkMarket");
    expect(el.textContent).not.toContain("read live from 40204 (PatronageLedger)");
    expect(codeSize).not.toHaveBeenCalled();
    expect(status).not.toHaveBeenCalled();
    act(() => root.unmount());
  });

  it("with the shipped TOK1B book (both round contracts) the card reads their code, says joining is in the next update, and never reads training status", async () => {
    const status = vi.spyOn(bridge.training, "status");
    const codeSize = vi.fn(async () => 1000);
    const el = document.createElement("div");
    const root = createRoot(el);
    await act(async () => {
      root.render(<GroupRoundsCard variant="tab" book={book} codeSize={codeSize} />);
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(el.textContent).toContain("FederatedRoundLedger and WorkMarket are deployed on 40204");
    expect(el.textContent).toContain("Joining a round from the app is available in the next update");
    expect(el.textContent).not.toContain("Group rounds not live yet");
    expect(codeSize).toHaveBeenCalledTimes(2);
    expect(status).not.toHaveBeenCalled();
    act(() => root.unmount());
  });
});

// Review follow-up on #347 (chain team): an unread height (0) must render "—" everywhere a height
// is drawn, not "0": the Sidebar, the ALF surface and the built-in "Block height" widget.
import { Sidebar } from "../shell/Sidebar";
import { ALF } from "./ALF";
import { WIDGET_TEMPLATES } from "../widgets/gallery";
import { resolveQuery, type WidgetSources } from "../widgets/catalog";

/** Run a gallery widget's script against one query result and return what it shows. */
async function runWidget(key: string, data: unknown): Promise<string> {
  const t = WIDGET_TEMPLATES.find((w) => w.key === key)!;
  // Parse the template as DOM (no regex over HTML): take the script's text, render the rest.
  const tpl = document.createElement("template");
  tpl.innerHTML = t.html;
  const scripts = Array.from(tpl.content.querySelectorAll("script"));
  expect(scripts).toHaveLength(1);
  const script = scripts[0].textContent || "";
  scripts[0].remove();
  const host = document.createElement("div");
  host.appendChild(tpl.content.cloneNode(true));
  const doc = { getElementById: (id: string) => host.querySelector("#" + id), createElement: (n: string) => document.createElement(n) };
  vi.useFakeTimers();
  new Function("citrate", "document", script)({ query: () => Promise.resolve(data) }, doc);
  await vi.advanceTimersByTimeAsync(0);
  vi.clearAllTimers();
  return host.textContent || "";
}

describe("V10 follow-up — an unread height is '—' on every surface", () => {
  const sidebarStore = { identity: () => ({ sub: "", name: "Tester", initials: "TE", role: "member" }) } as unknown as Store;

  it("Sidebar and ALF show '—' for height 0 while the node is up", () => {
    for (const node of ["error", "stalled", "synced"] as const) {
      const s = { ...freshState("p1"), alfMember: true, node, height: 0 };
      const side = renderToStaticMarkup(<Sidebar store={sidebarStore} s={s} />);
      expect(side).not.toMatch(/ · 0</);
      expect(side).toContain(" · —");
      const alf = renderToStaticMarkup(<ALF store={stub} s={s} />);
      expect(alf).not.toMatch(/ · 0</);
      expect(alf).toContain(" · —");
    }
  });

  it("node.status returns height null when it has not been read", () => {
    const sources = { context: () => ({ height: 0, peers: 0, nodeState: "off", staked: 0, liquid: 0, claimable: 0 }) } as unknown as WidgetSources;
    expect((resolveQuery("node.status", sources) as { height: number | null }).height).toBeNull();
  });

  it("the Block height widget shows '—' for a null height, and the height when read", async () => {
    expect(await runWidget("block-height", { height: null, peers: 0, state: "off" })).toContain("—");
    expect(await runWidget("block-height", { height: null, peers: 0, state: "off" })).not.toMatch(/^0/);
    expect(await runWidget("block-height", { height: 499058, peers: 3, state: "synced" })).toContain("499,058");
  });
});

describe("V2/V3 follow-up — no heartbeat or pin-projection copy left anywhere", () => {
  it("the Commissary handbook entry makes no slashing-protection claim", async () => {
    const { CATALOG } = await import("../data/seed");
    expect(JSON.stringify(CATALOG)).not.toMatch(/slashing protection/i);
  });

  it("the sim personas make no heartbeat claim", () => {
    for (const p of ["p1", "p2", "p3", "p4"]) expect(JSON.stringify(freshState(p))).not.toMatch(/heartbeat/i);
  });

  it("the prototype drawer has no pin-bond projection", () => {
    const src = readFileSync("src/shell/Chrome.tsx", "utf8");
    expect(src).not.toContain("at current demand");
    expect(src).not.toContain("challenges begin next window");
  });
});
