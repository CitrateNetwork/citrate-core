import { describe, expect, it } from "vitest";
import {
  STARK_PROGRESS_EVENT,
  STARK_STAGES,
  createStarkIdentity,
  isAddress,
  loadStarkIdentity,
  starkProgress,
  type StarkIo,
  type StarkStage,
} from "./starkMembership";

const ATTESTOR = "0x" + "ab".repeat(20);

function fakeIo(answer: () => Promise<unknown>, emit: StarkStage[] = []) {
  const calls: { cmd: string; args?: Record<string, unknown> }[] = [];
  const state = { listened: 0, unlistened: 0 };
  let handler: ((s: StarkStage) => void) | null = null;
  const io: StarkIo = {
    mode: "tauri",
    invoke: async <T,>(cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args });
      for (const s of emit) handler?.(s);
      return (await answer()) as T;
    },
    listen: async (event, cb) => {
      expect(event).toBe(STARK_PROGRESS_EVENT);
      state.listened++;
      handler = cb;
      return () => {
        state.unlistened++;
        handler = null;
      };
    },
  };
  return { io, calls, state };
}

describe("starkProgress", () => {
  it("walks the stages in order to 100% at approval", () => {
    expect(starkProgress(null)).toEqual({ pct: 0, label: "Not started", done: false });
    const pcts = STARK_STAGES.map((s) => starkProgress(s).pct);
    expect(pcts).toEqual([...pcts].sort((a, b) => a - b));
    expect(starkProgress("awaiting-approval")).toMatchObject({ pct: 100, done: true });
    expect(starkProgress("proving").done).toBe(false);
  });

  // PROVE-066: core checks identity's membership path with the network; it no longer rebuilds
  // the attestor's member tree, so the labels say what happens now.
  it("says the path is checked with the network, not that a tree is rebuilt", () => {
    expect(starkProgress("reading-chain").label).toBe("Checking your membership path with the network");
    expect(starkProgress("tree-checked").label).toBe("Membership confirmed on the network");
    for (const s of STARK_STAGES) expect(starkProgress(s).label).not.toMatch(/member tree/i);
  });
});

// LEAD DECISION 2026-12-10 (PQ-mandatory; owner R3.1): the webview never asks core for a mint
// from the wallet EOA. The only member mint is the member PQAccount's sponsored UserOp
// (src/identity/pqMint.ts, citrate-core#1645).
describe("PQ-only mint", () => {
  it("exports no wallet-EOA mint and calls only the identity commands", async () => {
    const mod = await import("./starkMembership");
    expect("requestStarkMint" in mod).toBe(false);
    const { io, calls } = fakeIo(async () => ({ commitment: null }));
    await loadStarkIdentity(io);
    await createStarkIdentity(io);
    expect(calls.map((c) => c.cmd)).toEqual(["membership_stark_identity", "membership_stark_identity_create"]);
    expect(calls.every((c) => c.args === undefined)).toBe(true);
    expect(isAddress(ATTESTOR)).toBe(true);
  });

  it("keeps the identity in the desktop app (the web preview is refused before core)", async () => {
    const { io, calls } = fakeIo(async () => ({}));
    await expect(loadStarkIdentity({ ...io, mode: "sim" })).rejects.toThrow(/desktop/);
    expect(calls).toEqual([]);
  });
});
