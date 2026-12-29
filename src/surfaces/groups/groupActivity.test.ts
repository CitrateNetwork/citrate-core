// L4-WP20 (AR-E10.4 producer side, F-13): group activity events for the inbox and OS notifications.
// A new message that mentions me or replies to me emits one GroupActivity with a deep link; it
// never carries an action. My own messages and restored history never emit.
//
// Data source (Rule 7): newly merged messages in shell/slices/groups `mergeIntoHistory` (drained
// from the comms-member-daemon), spied here at `bridge.groups.messages`.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { bridge } from "../../bridge";
import { groupsSlice, reloadMessages, sendMessageTo } from "../../shell/slices/groups";
import { encodeReply, messageRef } from "./groupEnvelope";
import { onGroupActivity, resetGroupActivity, setGroupActivityIdentity, type GroupActivity } from "./groupActivity";
import type { Group, GroupMessage } from "../../bridge/domains";
import type { HistoryMsg } from "../../bridge/lanes/l4";

const G = "a1".repeat(32);
const ME = "0x1111111111111111111111111111111111111111";
const DANA = "0x2222222222222222222222222222222222222222";
const GROUP: Group = { id: G, name: "Orchard Lab", owner: DANA, kind: "forum", members: [] };
const msg = (id: string, sender: string, body: string, ts: number): GroupMessage => ({ id, groupId: G, sender, body, ts });

let events: GroupActivity[];
let off: () => void;
beforeEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  resetGroupActivity();
  groupsSlice.set({ groups: [GROUP], selectedId: G, roster: [], messages: [], history: {}, names: {}, error: null, sending: false, historyNote: null, historyLoaded: { [G]: true }, legacyImport: "done" });
  vi.spyOn(bridge.groups, "selfAddress").mockResolvedValue(ME);
  vi.spyOn(bridge.groups, "send").mockResolvedValue();
  vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
  setGroupActivityIdentity({ me: ME, names: ["Larry"], handles: ["larry"] });
  events = [];
  off = onGroupActivity((a) => events.push(a));
});
afterEach(() => off());

const drain = async (...m: GroupMessage[]) => {
  vi.spyOn(bridge.groups, "messages").mockResolvedValue(m);
  await reloadMessages(G);
};

describe("L4-WP20: group activity events", () => {
  it("mention_emits_once_per_ref", async () => {
    await drain(msg("1", DANA, "@larry can you check the round?", 10));
    // The same message drained again (a redelivery) is not news.
    await drain(msg("1b", DANA, "@larry can you check the round?", 10));
    expect(events).toHaveLength(1);
    const e = events[0];
    expect(e).toMatchObject({ groupId: G, kind: "mention", from: DANA, at: 10, ref: messageRef(G, DANA, "@larry can you check the round?") });
    expect(e.preview).toBe("@larry can you check the round?");
    // My name, my handle and my short address mention me; a word inside another word does not.
    await drain(msg("2", DANA, "thanks @Larry!", 11), msg("3", DANA, "ping @0x1111…1111", 12), msg("4", DANA, "@larrybot is not you", 13));
    expect(events.map((x) => x.preview)).toEqual(["@larry can you check the round?", "thanks @Larry!", "ping @0x1111…1111"]);
  });

  it("reply_to_me_emits", async () => {
    await sendMessageTo(G, "Could we run a round this week?");
    const mine = groupsSlice.get().history[G].find((m) => m.sender === ME)!;
    await drain(msg("r1", DANA, encodeReply(messageRef(G, ME, mine.body), "Yes, Thursday works."), 20));
    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ kind: "reply-to-me", from: DANA, preview: "Yes, Thursday works." });
    // A reply to someone else is not about me.
    await drain(msg("r2", ME, "other", 21), msg("r3", DANA, encodeReply(messageRef(G, DANA, "x"), "to Dana"), 22));
    expect(events).toHaveLength(1);
  });

  it("own_messages_never_emit", async () => {
    await sendMessageTo(G, "@larry note to self");
    await drain(msg("o1", ME, "@larry echoed back", 30));
    expect(events).toEqual([]);
  });

  it("history_restore_never_emits", async () => {
    const restored: HistoryMsg[] = [{ id: "h1", sender: DANA, body: "@larry from last week", ts: 1, sentAt: null, receivedAt: 1 }];
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: restored, more: false });
    vi.spyOn(bridge.groups, "roster").mockResolvedValue([]);
    vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
    groupsSlice.set({ historyLoaded: {} });
    const { selectGroup } = await import("../../shell/slices/groups");
    await selectGroup(G);
    expect(groupsSlice.get().history[G].map((m) => m.body)).toEqual(["@larry from last week"]);
    expect(events).toEqual([]);
    // Control messages never emit either.
    await drain(msg("c1", DANA, "\u0001cname1:" + JSON.stringify({ name: "@larry" }), 40));
    expect(events).toEqual([]);
  });

  it("a_throwing_subscriber_never_costs_the_sealed_history", async () => {
    const append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
    const boom = onGroupActivity(() => {
      throw new Error("inbox crashed");
    });
    await drain(msg("t1", DANA, "@larry still sealed?", 50));
    boom();
    expect(append).toHaveBeenCalledWith(G, [expect.objectContaining({ id: "t1", body: "@larry still sealed?" })]);
    // The other subscriber still got the event, and the message is in the history.
    expect(events.map((e) => e.preview)).toEqual(["@larry still sealed?"]);
    expect(groupsSlice.get().history[G].map((m) => m.id)).toContain("t1");
  });

  it("event_has_no_action_field", async () => {
    await drain(msg("1", DANA, "@larry approve this?", 10));
    expect(Object.keys(events[0]).sort()).toEqual(["at", "from", "groupId", "kind", "preview", "ref"]);
    // The preview is plain one-line text, clipped.
    await drain(msg("2", DANA, "@larry " + "x".repeat(400) + "\n\u0007second line", 11));
    expect(events[1].preview.length).toBeLessThanOrEqual(140);
    expect(events[1].preview).not.toMatch(/[\u0000-\u001f]/);
  });
});

it("UI-01: only unique deliveries for the requested group reach history and activity", async () => {
  const append = vi.mocked(bridge.conversations.historyAppend);
  const good = msg("shared-id", DANA, "@larry local marker", 1);
  const foreign = { ...good, groupId: "other", body: "@larry foreign marker" };
  await drain(foreign, ...Array(6).fill(good), { ...good, id: "another-delivery" });
  await drain(good, foreign);
  expect(groupsSlice.get().messages.map(m => m.id)).toEqual(["shared-id", "another-delivery"]);
  expect(append).toHaveBeenCalledTimes(1);
  expect(append.mock.calls[0][0]).toBe(G);
  expect(append.mock.calls[0][1].map(m => m.body)).toEqual([good.body, good.body]);
  expect(events.map(a => [a.groupId, a.preview])).toEqual([[G, good.body]]);
});
