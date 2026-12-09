import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { resetGroupActivity, setGroupActivityIdentity, emitGroupActivity } from "../../surfaces/groups/groupActivity";
import { messageRef, encodeReply } from "../../surfaces/groups/groupEnvelope";
import type { GroupMessage } from "../../bridge/domains";
import { mentionsSource } from "./mentions";
import { inboxItems, markRead, pushItems, inboxSlice } from "../inboxSlice";

const groupId = "a1".repeat(32);
const me = "0x1111111111111111111111111111111111111111";
const other = "0x2222222222222222222222222222222222222222";
const msg = (id: string, sender: string, body: string, ts: number): GroupMessage => ({ id, groupId, sender, body, ts });
let stop: () => void;
beforeEach(() => {
  localStorage.clear();
  inboxSlice.set({ items: [], readIds: [] });
  resetGroupActivity();
  inboxSlice.set({ identityScope: "sub:member-a" });
  setGroupActivityIdentity({ me, names: ["Larry"] });
  stop = mentionsSource.start((items) => pushItems("mentions", items));
});
afterEach(() => stop());

describe("daemon-backed group activity Inbox source", () => {
  it("records one canonical-route mention and preserves read state on redelivery", () => {
    const body = "@Larry <check> the round";
    emitGroupActivity(groupId, [msg("1", other, body, 123)], [], me);
    const [item] = inboxItems();
    expect(item).toMatchObject({ id: `mentions:${groupId}:${messageRef(groupId, other, body)}`, kind: "mention", route: "groups/chat", at: 123, sticky: false });
    expect(item.detail).not.toMatch(/[<>]/);
    markRead(item.id);
    emitGroupActivity(groupId, [msg("2", other, body, 123)], [], me);
    expect(inboxItems()).toHaveLength(1);
    expect(inboxItems()[0].read).toBe(true);
  });

  it("drops a late daemon event after account sign-out", () => {
    inboxSlice.set({ items: [], readIds: [], identityScope: null });
    emitGroupActivity(groupId, [msg("late", other, "@Larry secret", 21)], [], me);
    expect(inboxItems()).toEqual([]);
  });

  it("records a structured reply to me without a toast side effect", () => {
    const own = msg("0", me, "Question", 10);
    emitGroupActivity(groupId, [msg("1", other, encodeReply(messageRef(groupId, me, own.body), "Yes"), 20)], [own], me);
    expect(inboxItems()).toMatchObject([{ kind: "mention", title: "Reply to your group message", detail: "Yes", route: "groups/chat" }]);
  });
});
