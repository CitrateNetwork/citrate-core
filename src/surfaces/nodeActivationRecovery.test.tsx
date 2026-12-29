// #406 — Node offers the same Retry / Forget as S7 for a recorded activation that reverted or has
// gone unseen past 10 minutes, instead of a fresh Activate button that only says "already sent".
import { describe, it, expect, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";

// UI-RECONCILE-066: on the shipped (TOK1B) book the Node side card offers enrollment, not the r1007
// activation (src/surfaces/node/tok1bNodeStatus.test.tsx); this file pins the r1007 flow, as
// stakingNoPool.test.tsx does.
vi.mock("../wallet/nodeGrant", async (orig) => ({
  ...(await orig<typeof import("../wallet/nodeGrant")>()),
  nodeGrantNetwork: () => false,
}));
vi.mock("../bridge/mode", () => ({ BRIDGE_MODE: "tauri" as const, assertSimAllowed: () => {} }));

import { renderStatus } from "./node/nodePage.fixture";
import { freshState, type AppState } from "../shell/state";
import type { Store } from "../shell/store";
import type { ActivationStatusView } from "../bridge/domains";

function mkStore(canForget: boolean): Store {
  return { walletIsLinked: () => true, canForgetActivationTx: () => canForget, refreshActivation: async () => true } as unknown as Store;
}
function synced(tx: ActivationStatusView["tx"], hash: string | null): AppState {
  const s = freshState("p1");
  s.node = "synced";
  s.hasGrant = true;
  s.s7TxHash = hash;
  s.s7TxAt = Date.now() - 11 * 60_000;
  s.activation = { bondActivated: false, bondUnlocked: false, bondDeployed: true, membershipActive: true, tx, recordedTx: null } as unknown as ActivationStatusView;
  return s;
}

describe("Node · recorded activation recovery (#406)", () => {
  it("a reverted recorded activation offers Try again, not a fresh Activate", () => {
    const html = renderStatus(mkStore(false), synced({ hash: "0xdead", included: true, blockNumber: 501, success: false }, "0xdead"));
    expect(html).toContain('data-testid="node-activation-failed"');
    expect(html).toContain("Try again");
    expect(html).not.toContain("Activate validator · bond");
  });

  it("an activation unseen past 10 minutes offers Forget", () => {
    const html = renderStatus(mkStore(true), synced({ hash: "0xfeed", included: false, blockNumber: null, success: null }, "0xfeed"));
    expect(html).toContain('data-testid="node-activation-pending"');
    expect(html).toContain('data-testid="node-activation-forget"');
    expect(html).not.toContain("Activate validator · bond");
  });

  it("a recent pending activation shows Pending with no Forget and no Activate", () => {
    const html = renderStatus(mkStore(false), synced({ hash: "0xfeed", included: false, blockNumber: null, success: null }, "0xfeed"));
    expect(html).toContain('data-testid="node-activation-pending"');
    expect(html).not.toContain('data-testid="node-activation-forget"');
    expect(html).not.toContain("Activate validator · bond");
  });

  it("with nothing recorded, Node still offers Activate", () => {
    const html = renderStatus(mkStore(false), synced(null, null));
    expect(html).toContain("Activate validator");
    expect(html).not.toContain('data-testid="node-activation-pending"');
  });
});
