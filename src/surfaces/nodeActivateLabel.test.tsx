// Join-8 follow-up: the Node surface's Activate button names the bond principal AS READ
// (MemberBond.principal via the activation read), never a hard-coded 32,000 (contract §2).
import { describe, it, expect, vi } from "vitest";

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

const store = { walletIsLinked: () => true, canForgetActivationTx: () => false } as unknown as Store;

function syncedState(principalWei: string | null): AppState {
  const s = freshState("p1");
  s.node = "synced";
  s.hasGrant = true;
  // #348's offer gate: activation is offered only for a bond that reads not activated.
  s.bondActivated = false;
  // chain#331 (#554): and only while the bond's lock reads running (an unread lock offers nothing).
  s.bondUnlocked = false;
  s.activation = principalWei == null ? null : ({ principalWei, bondActivated: false } as unknown as ActivationStatusView);
  return s;
}

describe("Node · Activate validator label", () => {
  it("shows the principal as read", () => {
    const html = renderStatus(store, syncedState((10000n * 10n ** 18n).toString()));
    expect(html).toContain("Activate validator · bond 10,000 SALT");
    expect(html).not.toContain("32,000");
  });

  it("names no amount before the principal is read (unknown is not 32,000)", () => {
    const html = renderStatus(store, syncedState(null));
    expect(html).toContain("Activate validator");
    expect(html).not.toContain("32,000");
  });
});
