// CX bridge contract — groups (C-19). Pins the frozen shape (CX-S0.2).
import { describe, it, expect, vi } from "vitest";
import { bridge } from "../index";

describe("CX bridge contract — groups (frozen CX-S0.2)", () => {
  it("exposes the groups domain with its frozen methods", () => {
    expect(bridge.groups).toBeDefined();
    for (const m of ["create", "list", "join", "addMember", "roster", "assignRole", "offboard", "send", "messages"] as const) {
      expect(typeof bridge.groups[m]).toBe("function");
    }
  });
  it("sim is honest-empty (no fabricated rooms/messages, Rule 1)", async () => {
    if (bridge.mode === "sim") {
      expect(await bridge.groups.list()).toEqual([]);
      expect(await bridge.groups.messages("g")).toEqual([]);
    }
  });
});

// L4-WP03: `bridge.conversations` sealed group history. The tauri impl invokes the four frozen
// commands (L4 section 3.1) with Tauri's camelCase argument names; the preview has no sealed store
// and says so (Rule 1), never an invented page.
describe("L4-WP03 bridge contract: sealed group history", () => {
  const G = "a1".repeat(32);
  const msg = { id: "m1", sender: "0x22", body: "hi", ts: 10, sentAt: null, receivedAt: 10 };
  const REPORT = { groups: 1, messages: 1, already: 0, dropped: 0, rejected: 0 };

  it("tauri_history_members_invoke_the_frozen_commands", async () => {
    const calls: Array<[string, unknown]> = [];
    vi.resetModules();
    vi.doMock("../tauri/invoke", () => ({
      invoke: async (cmd: string, args: unknown) => {
        calls.push([cmd, args]);
        if (cmd === "groups_history_load") return { messages: [msg], more: true };
        if (cmd === "groups_history_import_legacy") return REPORT;
        return null;
      },
    }));
    const { tauriConversations } = await import("../tauri/l4");
    expect(await tauriConversations.historyLoad(G, 99, 500)).toEqual({ messages: [msg], more: true });
    await expect(tauriConversations.historyAppend(G, [msg])).resolves.toBeUndefined();
    await expect(tauriConversations.historyErase(null)).resolves.toBeUndefined();
    await tauriConversations.historyErase(G);
    expect(await tauriConversations.historyImportLegacy("{}")).toEqual(REPORT);
    expect(calls).toEqual([
      ["groups_history_load", { group: G, beforeTs: 99, limit: 500 }],
      ["groups_history_append", { group: G, messages: [msg] }],
      ["groups_history_erase", { group: null }],
      ["groups_history_erase", { group: G }],
      ["groups_history_import_legacy", { json: "{}" }],
    ]);
    vi.doUnmock("../tauri/invoke");
    vi.resetModules();
  });

  it("sim_history_is_session_only_and_says_so", async () => {
    const { simConversations } = await import("../sim/l4");
    const { isUnavailable } = await import("../types");
    const sim = simConversations({} as never);
    for (const call of [
      () => sim.historyLoad(G, null, 10),
      () => sim.historyAppend(G, [msg]),
      () => sim.historyErase(null),
      () => sim.historyImportLegacy("{}"),
    ]) {
      const err = await call().then(
        () => null,
        (e: unknown) => e,
      );
      expect(isUnavailable(err)).toBe(true);
      expect(String((err as Error).message)).toContain("kept for this session only");
    }
  });
});

// L4-WP07b: durable names through the comms daemon (citrate-comms L4-WP05 setName / setNick).
describe("L4-WP07b: conversations.setName and conversations.setNick", () => {
  it("the tauri bridge invokes groups_set_name and groups_set_nick with the frozen arguments", async () => {
    const calls: Array<[string, unknown]> = [];
    vi.resetModules();
    vi.doMock("../tauri/invoke", () => ({
      invoke: async (cmd: string, args: unknown) => {
        calls.push([cmd, args]);
        return null;
      },
    }));
    const { tauriConversations } = await import("../tauri/l4");
    await tauriConversations.setName("g1", "Ana");
    await tauriConversations.setNick("g1", "0xabc", "Gardener");
    await tauriConversations.setNick("g1", "0xabc", null);
    expect(calls).toEqual([
      ["groups_set_name", { group: "g1", name: "Ana" }],
      ["groups_set_nick", { group: "g1", member: "0xabc", nick: "Gardener" }],
      ["groups_set_nick", { group: "g1", member: "0xabc", nick: null }],
    ]);
    vi.doUnmock("../tauri/invoke");
    vi.resetModules();
  });

  it("the preview has no comms daemon and says so", async () => {
    if (bridge.mode !== "sim") return;
    await expect(bridge.conversations.setName("g1", "Ana")).rejects.toThrow(/desktop app/);
    await expect(bridge.conversations.setNick("g1", "0xabc", null)).rejects.toThrow(/desktop app/);
  });
});

