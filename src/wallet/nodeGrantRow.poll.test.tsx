// UI-RECONCILE-066: the node grant row reads the chain again on a clock and after every wallet
// refresh, so a bond issued while the page is open shows without leaving the page, and the TOK1B
// "Staked" figure is NodeGrantPool.stakeOf(tokenId), never the r1007 ValidatorRegistry.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import type { NodeGrantIo, NodeGrantRead, NodeGrantStatus } from "./nodeGrant";
import { tok1bStakedSalt } from "./nodeGrant";
import { NODE_GRANT_POLL_MS, NodeGrantRow, useNodeGrant } from "./NodeGrantRow";
import { notifyWalletRefreshed } from "./walletRefreshed";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ACCOUNT = "0x" + "a1".repeat(20);
const SALT = 10n ** 18n;
const NONE: NodeGrantStatus = {
  available: true,
  reason: null,
  pool: "0xb5033704675414a784e0b82a4d8dba7e18b635cb",
  tokenId: "1",
  memberStatus: 1,
  bondStatus: "none",
  grantedWei: "0",
  ownStakeWei: "0",
  unbondAt: 0,
  bondOwner: null,
  bondRequirementWei: (200n * SALT).toString(),
  stakeWei: "0",
};
const ACTIVE: NodeGrantStatus = { ...NONE, bondStatus: "active", grantedWei: (200n * SALT).toString(), bondOwner: ACCOUNT, stakeWei: (200n * SALT).toString() };

let answers: NodeGrantStatus[] = [];
let calls = 0;
const io: NodeGrantIo = {
  mode: "tauri",
  invoke: async <T,>() => {
    calls += 1;
    const a = answers.length > 1 ? answers.shift() : answers[0];
    return a as T;
  },
};

function Probe() {
  const read = useNodeGrant(ACCOUNT, io);
  return <NodeGrantRow read={read} />;
}

let root: Root | null = null;
let host: HTMLDivElement | null = null;
const flush = async () => {
  for (let i = 0; i < 6; i++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
};
async function mount() {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(<Probe />);
  });
  await flush();
}
const value = () => host?.querySelector('[data-testid="node-grant-row"]')?.textContent ?? "";

afterEach(async () => {
  await act(async () => {
    root?.unmount();
  });
  host?.remove();
  root = null;
  host = null;
  calls = 0;
  vi.useRealTimers();
});

describe("the node grant row stays current", () => {
  it("reads again on its clock (30 to 60 s) and shows a bond issued meanwhile", async () => {
    vi.useFakeTimers();
    answers = [NONE, ACTIVE];
    await mount();
    expect(calls).toBe(1);
    expect(value()).toContain("No node grant");
    expect(NODE_GRANT_POLL_MS).toBeGreaterThanOrEqual(30_000);
    expect(NODE_GRANT_POLL_MS).toBeLessThanOrEqual(60_000);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(NODE_GRANT_POLL_MS + 10);
    });
    await flush();
    expect(calls).toBe(2);
    expect(value()).toContain("200 SALT bonded");
  });

  it("reads again right after a wallet refresh, without flashing back to 'reading'", async () => {
    answers = [NONE, ACTIVE];
    await mount();
    expect(calls).toBe(1);
    await act(async () => {
      notifyWalletRefreshed();
    });
    expect(value()).not.toContain("reading");
    await flush();
    expect(calls).toBe(2);
    expect(value()).toContain("200 SALT bonded");
  });

  it("stops reading once unmounted", async () => {
    vi.useFakeTimers();
    answers = [NONE];
    await mount();
    await act(async () => {
      root?.unmount();
    });
    root = null;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5 * NODE_GRANT_POLL_MS);
      notifyWalletRefreshed();
    });
    expect(calls).toBe(1);
  });
});

describe("the TOK1B staked figure", () => {
  const read = (s: Partial<NodeGrantStatus>): NodeGrantRead => ({ kind: "read", status: { ...ACTIVE, ...s } });
  it("is NodeGrantPool.stakeOf in whole SALT", () => {
    expect(tok1bStakedSalt(read({}))).toBe(200);
    expect(tok1bStakedSalt(read({ stakeWei: "0", bondStatus: "none" }))).toBe(0);
  });
  it("is unknown (null), never zero, when stakeOf was not read or the grant read failed", () => {
    expect(tok1bStakedSalt(read({ stakeWei: null }))).toBeNull();
    expect(tok1bStakedSalt(read({ stakeWei: undefined }))).toBeNull();
    expect(tok1bStakedSalt({ kind: "failed", message: "rpc down" })).toBeNull();
    expect(tok1bStakedSalt({ kind: "reading" })).toBeNull();
    expect(tok1bStakedSalt(read({ available: false }))).toBeNull();
  });
});
