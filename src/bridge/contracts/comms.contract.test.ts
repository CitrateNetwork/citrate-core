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

// L4-WP08g: a removal that is owed, and whose history it is.
describe("L4-WP08g: conversations.historyRemoval* and conversations.historyClaim", () => {
  it("the tauri bridge invokes the removal and claim commands with the frozen arguments", async () => {
    const calls: Array<[string, unknown]> = [];
    vi.resetModules();
    vi.doMock("../tauri/invoke", () => ({
      invoke: async (cmd: string, args: unknown) => {
        calls.push([cmd, args]);
        if (cmd === "groups_history_removal_settle") return true;
        if (cmd === "groups_history_claim") return "removed_other_member";
        return null;
      },
    }));
    const { tauriConversations } = await import("../tauri/l4");
    await expect(tauriConversations.historyRemovalBegin()).resolves.toBeUndefined();
    await expect(tauriConversations.historyRemovalCancel()).resolves.toBeUndefined();
    expect(await tauriConversations.historyRemovalSettle()).toBe(true);
    expect(await tauriConversations.historyClaim("sub-1")).toBe("removed_other_member");
    expect(calls).toEqual([
      ["groups_history_removal_begin", undefined],
      ["groups_history_removal_cancel", undefined],
      ["groups_history_removal_settle", undefined],
      ["groups_history_claim", { member: "sub-1" }],
    ]);
    vi.doUnmock("../tauri/invoke");
    vi.resetModules();
  });

  it("the preview has no sealed store, so there is nothing to record or claim, and it says so", async () => {
    const { simConversations } = await import("../sim/l4");
    const { isUnavailable } = await import("../types");
    const sim = simConversations({} as never);
    for (const call of [() => sim.historyRemovalBegin(), () => sim.historyRemovalCancel(), () => sim.historyRemovalSettle(), () => sim.historyClaim("sub-1")]) {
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


// L4-WP18: `bridge.conversations` sealed media intake. The tauri impl invokes the three frozen
// commands (L4 section 3.1) with Tauri's camelCase argument names; bytes go as a plain number array
// (Tauri's `Vec<u8>` decoding) and the raw `media_intake_get` answer becomes a Uint8Array. The
// preview has no sealed media store and says so (Rule 1).
describe("L4-WP18 bridge contract: sealed media intake", () => {
  const REF = { blobId: "ab".repeat(16), sha256: "cd".repeat(32), bytes: 3 };

  it("tauri_media_members_invoke_the_frozen_commands", async () => {
    const calls: Array<[string, unknown]> = [];
    vi.resetModules();
    vi.doMock("../tauri/invoke", () => ({
      invoke: async (cmd: string, args: unknown) => {
        calls.push([cmd, args]);
        if (cmd === "media_intake_put") return REF;
        if (cmd === "media_intake_get") return new Uint8Array([7, 8, 9]).buffer;
        return null;
      },
    }));
    const { tauriConversations } = await import("../tauri/l4");
    expect(await tauriConversations.mediaPut("a.png", "image/png", null, new Uint8Array([1, 2, 3]))).toEqual(REF);
    expect(await tauriConversations.mediaPut("b.wav", "", "/home/m/b.wav", null)).toEqual(REF);
    const got = await tauriConversations.mediaGet(REF.blobId);
    expect(got).toBeInstanceOf(Uint8Array);
    expect(Array.from(got)).toEqual([7, 8, 9]);
    await expect(tauriConversations.mediaDelete(REF.blobId)).resolves.toBeUndefined();
    expect(calls).toEqual([
      ["media_intake_put", { name: "a.png", mime: "image/png", path: null, bytes: [1, 2, 3] }],
      ["media_intake_put", { name: "b.wav", mime: "", path: "/home/m/b.wav", bytes: null }],
      ["media_intake_get", { blobId: REF.blobId }],
      ["media_intake_delete", { blobId: REF.blobId }],
    ]);
    vi.doUnmock("../tauri/invoke");
  });

  it("sim_media_has_no_store_and_says_so", async () => {
    const { simConversations, NO_MEDIA_STORE } = await import("../sim/l4");
    const { isUnavailable } = await import("../types");
    const sim = simConversations({} as never);
    for (const call of [
      () => sim.mediaPut("a.png", "image/png", null, new Uint8Array([1])),
      () => sim.mediaGet(REF.blobId),
      () => sim.mediaDelete(REF.blobId),
    ]) {
      const err = await (call() as Promise<unknown>).then(
        () => null,
        (e: unknown) => e,
      );
      expect(isUnavailable(err)).toBe(true);
      expect(String((err as Error).message)).toContain(NO_MEDIA_STORE);
    }
  });
});

// L4-WP18e: the "Add files" picker opens from Rust (`media_pick`, #1355), so media intake reads only
// paths Rust recorded; the webview never builds a path itself. The preview has no file picker.
describe("L4-WP18e bridge contract: the picker opens from Rust", () => {
  it("tauri_media_pick_invokes_the_rust_picker", async () => {
    const calls: Array<[string, unknown]> = [];
    vi.resetModules();
    vi.doMock("../tauri/invoke", () => ({
      invoke: async (cmd: string, args: unknown) => {
        calls.push([cmd, args]);
        return ["/home/m/a.png"];
      },
    }));
    const { tauriConversations } = await import("../tauri/l4");
    expect(await tauriConversations.mediaPick()).toEqual(["/home/m/a.png"]);
    expect(calls).toEqual([["media_pick", undefined]]);
    vi.doUnmock("../tauri/invoke");
    vi.resetModules();
  });

  it("sim_has_no_picker_and_says_so", async () => {
    const { simConversations } = await import("../sim/l4");
    const { isUnavailable } = await import("../types");
    const err = await simConversations({} as never).mediaPick().then(() => null, (e: unknown) => e);
    expect(isUnavailable(err)).toBe(true);
  });
});

// L4-WP08: the group identity link members invoke the frozen comms_link_* commands; the preview has
// no wallet or group identity and says so, and its sign-out erase has nothing to remove.
describe("L4-WP08 bridge contract: group identity link", () => {
  const P = { wallet: "0x11", comms: "0x22", chainId: 40204, nonce: "1.ab", issuedAtMs: 1, signature: "0x33" };
  it("tauri_comms_link_members_invoke_the_frozen_commands", async () => {
    const calls: Array<[string, unknown]> = [];
    vi.resetModules();
    vi.doMock("../tauri/invoke", () => ({
      invoke: async (cmd: string, args: unknown) => {
        calls.push([cmd, args]);
        if (cmd === "comms_link_statement") return "Citrate group identity link";
        if (cmd === "comms_link_ingest") return true;
        return null;
      },
    }));
    const { tauriConversations: t } = await import("../tauri/l4");
    await t.commsLinkRequest();
    expect(await t.commsLinkStatement("7")).toBe("Citrate group identity link");
    await t.commsLinkApprove("7", false);
    await t.commsLinkExport();
    expect(await t.commsLinkIngest("0x22", P)).toBe(true);
    await expect(t.commsLinkForget()).resolves.toBeUndefined();
    await expect(t.commsLinkErase()).resolves.toBeUndefined();
    expect(calls).toEqual([
      ["comms_link_request", undefined],
      ["comms_link_statement", { id: "7" }],
      ["comms_link_approve", { id: "7", rawAck: false }],
      ["comms_link_export", undefined],
      ["comms_link_ingest", { sender: "0x22", payload: P }],
      ["comms_link_forget", undefined],
      ["comms_link_erase", undefined],
    ]);
    vi.doUnmock("../tauri/invoke");
    vi.resetModules();
  });

  it("sim_has_no_link_and_says_so", async () => {
    const { simConversations } = await import("../sim/l4");
    const { isUnavailable } = await import("../types");
    const sim = simConversations({} as never);
    const err = await sim.commsLinkRequest().then(() => null, (e: unknown) => e);
    expect(isUnavailable(err)).toBe(true);
    expect(String((err as Error).message)).toContain("no group identity link");
    await expect(sim.commsLinkErase()).resolves.toBeUndefined();
  });
});

describe("L4-WP08e bridge contract: the erase-failure notice", () => {
  it("tauri_notice_invokes_the_command_and_sim_has_none", async () => {
    const calls: Array<[string, unknown]> = [];
    vi.resetModules();
    vi.doMock("../tauri/invoke", () => ({
      invoke: async (cmd: string, args: unknown) => {
        calls.push([cmd, args]);
        return cmd === "comms_link_erase_notice" ? "could not erase" : null;
      },
    }));
    const { tauriConversations: t } = await import("../tauri/l4");
    expect(await t.commsLinkEraseNotice()).toBe("could not erase");
    expect(calls).toEqual([["comms_link_erase_notice", undefined]]);
    vi.doUnmock("../tauri/invoke");
    vi.resetModules();
    const { simConversations } = await import("../sim/l4");
    await expect(simConversations({} as never).commsLinkEraseNotice()).resolves.toBeNull();
  });
});

describe("L4-WP08d bridge contract: the signed unlink", () => {
  const P = { wallet: "0x11", comms: "0x22", chainId: 40204, nonce: "1.ab", issuedAtMs: 1, signature: "0x33" };
  it("tauri_unlink_members_invoke_the_commands", async () => {
    const calls: Array<[string, unknown]> = [];
    vi.resetModules();
    vi.doMock("../tauri/invoke", () => ({
      invoke: async (cmd: string, args: unknown) => {
        calls.push([cmd, args]);
        return cmd === "comms_unlink_ingest" ? true : null;
      },
    }));
    const { tauriConversations: t } = await import("../tauri/l4");
    await t.commsUnlinkRequest();
    await t.commsUnlinkApprove("9", true);
    await t.commsUnlinkExport();
    expect(await t.commsUnlinkIngest("0x22", P)).toBe(true);
    expect(calls).toEqual([
      ["comms_unlink_request", undefined],
      ["comms_unlink_approve", { id: "9", rawAck: true }],
      ["comms_unlink_export", undefined],
      ["comms_unlink_ingest", { sender: "0x22", payload: P }],
    ]);
    vi.doUnmock("../tauri/invoke");
    vi.resetModules();
  });
});
