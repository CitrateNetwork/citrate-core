import { describe, expect, it } from "vitest";
import {
  STARK_PROGRESS_EVENT,
  STARK_STAGES,
  isAddress,
  requestStarkMint,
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
});

describe("requestStarkMint", () => {
  it("sends only the attestor, reports every stage and always unlistens", async () => {
    const { io, calls, state } = fakeIo(async () => ({ proofBytes: 570000 }), ["reading-chain", "proving", "awaiting-approval"]);
    const seen: StarkStage[] = [];
    await requestStarkMint(io, ` ${ATTESTOR} `, (s) => seen.push(s));
    expect(calls).toEqual([{ cmd: "membership_stark_mint", args: { attestor: ATTESTOR } }]);
    expect(seen).toEqual(["reading-chain", "proving", "awaiting-approval"]);
    expect(state).toEqual({ listened: 1, unlistened: 1 });
  });

  it("rethrows core's refusal as-is (no 0x0131 on this network) and still unlistens", async () => {
    const refusal = "This network has no STARK membership verifier (precompile 0x0131)";
    const { io, state } = fakeIo(async () => {
      throw new Error(refusal);
    });
    await expect(requestStarkMint(io, ATTESTOR, () => {})).rejects.toThrow(refusal);
    expect(state.unlistened).toBe(1);
  });

  it("refuses a malformed attestor and the web preview before calling core", async () => {
    const { io, calls } = fakeIo(async () => ({}));
    await expect(requestStarkMint(io, "0x1234", () => {})).rejects.toThrow(/attestor/);
    await expect(requestStarkMint({ ...io, mode: "sim" }, ATTESTOR, () => {})).rejects.toThrow(/desktop/);
    expect(calls).toEqual([]);
    expect(isAddress(ATTESTOR)).toBe(true);
  });
});
