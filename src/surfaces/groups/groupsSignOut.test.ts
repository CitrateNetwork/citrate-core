// L4-WP08e (lead decision a, run 4): at sign-out the thread the groups surface holds in memory is
// cleared, so a group identity link message held there is never handed to ingest again after
// sign-out (Rust also refuses link ingest without a signed-in session). The sealed history on
// this device is not touched here; it is read again after the next sign-in.
//
// Data source (Rule 7): the groups slice (memory) and `bridge.conversations.history*` (spied).
import { beforeEach, describe, expect, it, vi } from "vitest";
import { bridge } from "../../bridge";
import type { HistoryMsg } from "../../bridge/lanes/l4";
import type { Group, GroupMessage } from "../../bridge/domains";
import { clearThreadsAtSignOut, groupsSlice, selectGroup } from "../../shell/slices/groups";
import { commsLinkMessage, ingestControlMessages } from "./commsLinkMessages";

const G1 = "c3".repeat(32);
const DANA = "0x2222222222222222222222222222222222222222";
const GROUP: Group = { id: G1, name: "Orchard Lab", owner: DANA, kind: "forum", members: [] };
const LINK = commsLinkMessage({ wallet: "0x" + "11".repeat(20), comms: DANA, chainId: 40204, nonce: "1.ab", issuedAtMs: 1, signature: "0x" + "33".repeat(65) });
const held: GroupMessage = { id: "m1", groupId: G1, sender: DANA, body: LINK, ts: 1 };
const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  vi.restoreAllMocks();
  groupsSlice.set({ groups: [GROUP], selectedId: G1, roster: [{ address: DANA, role: "owner" }], messages: [held], history: { [G1]: [held] }, historyLoaded: { [G1]: true }, names: {}, error: null, sending: false, historyNote: null, legacyImport: "done" });
  vi.spyOn(bridge.groups, "roster").mockResolvedValue([]);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
});

describe("L4-WP08e: sign-out clears the thread held in memory", () => {
  it("a_held_link_message_is_not_ingested_again_after_sign_out", async () => {
    const erase = vi.spyOn(bridge.conversations, "historyErase").mockResolvedValue();
    clearThreadsAtSignOut();
    const g = groupsSlice.get();
    expect(g.selectedId).toBeNull();
    expect(g.messages).toEqual([]);
    expect(g.roster).toEqual([]);
    expect(g.history).toEqual({});
    expect(g.historyLoaded).toEqual({});
    // What the mounted thread would ingest now teaches nothing.
    const ingestLink = vi.fn(async () => true);
    await ingestControlMessages(g.messages, { ingestLink, ingestBinding: vi.fn(async () => undefined) });
    expect(ingestLink).not.toHaveBeenCalled();
    // The sealed history stays on the device.
    expect(erase).not.toHaveBeenCalled();
  });

  it("a_history_load_in_flight_at_sign_out_never_puts_the_thread_back", async () => {
    groupsSlice.set({ selectedId: null, messages: [], history: {}, historyLoaded: {} });
    let answer: (v: { messages: HistoryMsg[]; more: boolean }) => void = () => {};
    vi.spyOn(bridge.conversations, "historyLoad").mockReturnValue(new Promise((r) => (answer = r)));
    const selecting = selectGroup(G1);
    await flush();
    clearThreadsAtSignOut();
    answer({ messages: [{ id: "m1", sender: DANA, body: LINK, ts: 1, sentAt: null, receivedAt: 1 }], more: false });
    await selecting;
    expect(groupsSlice.get().history[G1] ?? []).toEqual([]);
    expect(groupsSlice.get().messages).toEqual([]);
  });
});
