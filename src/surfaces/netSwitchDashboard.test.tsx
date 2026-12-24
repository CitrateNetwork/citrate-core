// RC52 (UI truth contract): after a genesis switch the Dashboard's Staked tile waits for the first
// read on the new chain. It says "not read yet", never a stake or validator state from the
// previous network (unknown is not zero).
import { describe, it, expect, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

// UI-RECONCILE-066: on the shipped (TOK1B) book the tile reads NodeGrantPool.stakeOf (see
// src/wallet/nodeGrantRow.poll.test.tsx); this file pins the r1007 ValidatorRegistry tile.
vi.mock("../wallet/nodeGrant", async (orig) => ({
  ...(await orig<typeof import("../wallet/nodeGrant")>()),
  nodeGrantNetwork: () => false,
}));
vi.mock("../bridge/mode", () => ({
  BRIDGE_MODE: "tauri" as const,
  assertSimAllowed: () => {},
}));
vi.mock("wagmi", () => ({
  useBlockNumber: () => ({ data: undefined, isPending: true, error: null }),
  useReadContract: () => ({ data: undefined }),
}));
vi.mock("../components/AgentChat", () => ({ AgentChat: () => null }));
vi.mock("../widgets/WidgetsPanel", () => ({ WidgetsPanel: () => null }));
vi.mock("../daemons/DaemonsPanel", () => ({ DaemonsPanel: () => null }));

import { NetworkDashboard } from "./Dashboard";
import { freshState } from "../shell/state";
import { validatorDash } from "../shell/chainTruth";
import type { Store } from "../shell/store";
import type { NetRead } from "../shell/netScope";

const stub = { walletIsLinked: () => true, refreshEarnings: () => {}, toast: () => {}, identity: () => ({ wallet: "" }) } as unknown as Store;

describe("Dashboard Staked tile after a genesis switch", () => {
  it("says 'not read yet' until the grant is read on the new chain", () => {
    const netUnread: NetRead[] = ["grant", "balances", "activity"];
    const s = { ...freshState("p1"), netUnread };
    const html = renderToStaticMarkup(<NetworkDashboard store={stub} s={s} />);
    expect(html).toContain("not read yet on this network");
    expect(html).not.toContain(validatorDash(0, s.validatorActivation, s.hasGrant, s.bondActivated));
  });

  it("shows the validator state once the grant read found no stake", () => {
    // The grant read returned this session (#555: bondedStakeRead), with no stake in it.
    const s = { ...freshState("p1"), netUnread: [], bondedStakeRead: true };
    const html = renderToStaticMarkup(<NetworkDashboard store={stub} s={s} />);
    expect(html).toContain(validatorDash(0, s.validatorActivation, s.hasGrant, s.bondActivated));
    expect(html).not.toContain("not read yet on this network");
  });
});
