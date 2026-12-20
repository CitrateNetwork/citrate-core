// 0.6.4 (owner: fewer prompts; ADR-2026-12-18-fewer-prompts): Hermes's memory_assert and
// journal_append are local and can be undone, so at HIC-2 or above they run without a card. At
// HIC-1, HIC-0, quarantined, when the level cannot be read, or when the session read untrusted
// content (hic:"required"), the card still asks.
// Data source (Rule 7): core's hic_level_get (the level a session without its own runs at), through
// bridge.hic.levelGet(null); the memory daemon through bridge.memory.assert.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { store } from "./store";
import { bridge } from "../bridge";
import type { HicLevelView } from "../agent/hic";
import type { ToolCall } from "../agent/harness";

const call = (name: string, args: Record<string, unknown> = {}): ToolCall => ({ id: "c1", name, arguments: JSON.stringify(args) });
const noop = () => {};
const HIC = { hic: "required" as const, hicReason: "this session read untrusted content (from skills_list)" };
const at = (level: HicLevelView["level"]): HicLevelView => ({ sessionId: null, level, source: "setup", sandbox: { backend: "none", network: "denied" } as unknown as HicLevelView["sandbox"], envelopeId: null, changedAtMs: 1, loadError: null });
const today = () => new Date().toISOString().slice(0, 10);

beforeEach(() => {
  store.setState({ chatMsgs: [], queue: [], cerPhase: "review", walletReview: null, jPages: [] });
});
afterEach(() => {
  vi.restoreAllMocks();
  store.setState({ queue: [], walletReview: null });
});

describe("local, undoable writes at HIC-2 and above", () => {
  for (const level of ["2", "3"] as const) {
    it(`memory_assert runs without a card at HIC-${level}`, async () => {
      vi.spyOn(bridge.hic, "levelGet").mockResolvedValue(at(level));
      const sig = vi.spyOn(store, "requestSig").mockResolvedValue("declined");
      const write = vi.spyOn(bridge.memory, "assert").mockResolvedValue({ tenant: "personal", nodeId: "0a1b" });
      const out = await store.handleTool(call("memory_assert", { fact: "likes tea" }), "m1", noop);
      expect(sig).not.toHaveBeenCalled();
      expect(write).toHaveBeenCalledWith("likes tea");
      expect(out).toMatch(/Saved to the member's personal memory as node 0a1b/);
      expect(out).toMatch(/without asking/);
    });

    it(`journal_append runs without a card at HIC-${level}`, async () => {
      vi.spyOn(bridge.hic, "levelGet").mockResolvedValue(at(level));
      const sig = vi.spyOn(store, "requestSig").mockResolvedValue("declined");
      await store.handleTool(call("journal_append", { entry: "met Dana" }), "m1", noop);
      expect(sig).not.toHaveBeenCalled();
      const page = store.state.jPages.find((p) => p.id === "d-" + today());
      expect(page?.blocks).toContain("@agent met Dana");
    });
  }

  for (const level of ["0", "1", "X"] as const) {
    it(`the card still asks at HIC-${level}`, async () => {
      vi.spyOn(bridge.hic, "levelGet").mockResolvedValue(at(level));
      const sig = vi.spyOn(store, "requestSig").mockResolvedValue("declined");
      const write = vi.spyOn(bridge.memory, "assert");
      await store.handleTool(call("memory_assert", { fact: "likes tea" }), "m1", noop);
      await store.handleTool(call("journal_append", { entry: "met Dana" }), "m1", noop);
      expect(sig).toHaveBeenCalledTimes(2);
      expect(write).not.toHaveBeenCalled();
    });
  }

  it("an unreadable level asks (fail closed)", async () => {
    vi.spyOn(bridge.hic, "levelGet").mockRejectedValue(new Error("no level store"));
    const sig = vi.spyOn(store, "requestSig").mockResolvedValue("declined");
    await store.handleTool(call("memory_assert", { fact: "likes tea" }), "m1", noop);
    expect(sig).toHaveBeenCalledTimes(1);
  });

  it("after untrusted content the card still asks, even at HIC-2", async () => {
    vi.spyOn(bridge.hic, "levelGet").mockResolvedValue(at("2"));
    const sig = vi.spyOn(store, "requestSig").mockResolvedValue("declined");
    const write = vi.spyOn(bridge.memory, "assert");
    await store.handleTool(call("memory_assert", { fact: "likes tea" }), "m1", noop, HIC);
    await store.handleTool(call("journal_append", { entry: "met Dana" }), "m1", noop, HIC);
    expect(sig).toHaveBeenCalledTimes(2);
    expect(write).not.toHaveBeenCalled();
  });
});
