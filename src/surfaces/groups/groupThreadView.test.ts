// L4-WP02 (AR-E5.1): the group thread view, newest at the top, replies oldest first in their fold,
// 50 top-level items per page. Pure, built on threadModel (groupEnvelope.ts) without changing it.
import { describe, expect, it } from "vitest";
import { encodeReply, messageRef, threadModel } from "./groupEnvelope";
import { pageNewestFirst, threadView, THREAD_PAGE } from "./groupThreadView";
import { DEVICE_LINKS_MSG_PREFIX, SOCIAL_BINDING_MSG_PREFIX, type GroupMessage } from "../../bridge/domains";

const G = "g-view";
const DANA = "0x2222222222222222222222222222222222222222";
const ME = "0x1111111111111111111111111111111111111111";
const msg = (id: string, sender: string, body: string, ts: number): GroupMessage => ({ id, groupId: G, sender, body, ts });
const texts = (v: { items: { text: string }[] }) => v.items.map((i) => i.text);

describe("threadView: newest first", () => {
  it("newest_first_top_level", () => {
    const v = threadView([msg("1", DANA, "first", 1), msg("2", DANA, "second", 2), msg("3", DANA, "third", 3)]);
    expect(texts(v)).toEqual(["third", "second", "first"]);
    // Ordered by ts, not by arrival: a late-arriving older message sits below the newer one.
    expect(texts(threadView([msg("1", DANA, "newer", 9), msg("2", DANA, "older", 4)]))).toEqual(["newer", "older"]);
    // Equal times keep arrival order.
    expect(texts(threadView([msg("1", DANA, "a", 5), msg("2", DANA, "b", 5), msg("3", DANA, "c", 7)]))).toEqual(["c", "a", "b"]);
    // threadModel itself is unchanged: oldest first (Hermes reads it in that order).
    expect(threadModel([msg("1", DANA, "first", 1), msg("2", DANA, "second", 2)]).map((t) => t.text)).toEqual(["first", "second"]);
  });

  it("replies_stay_oldest_first", () => {
    const parent = "Could we run a round this week?";
    const to = messageRef(G, DANA, parent);
    const v = threadView([
      msg("1", DANA, parent, 1),
      msg("2", ME, encodeReply(to, "reply one"), 2),
      msg("3", DANA, encodeReply(to, "reply two"), 3),
      msg("4", DANA, "later message", 4),
    ]);
    expect(texts(v)).toEqual(["later message", parent]);
    expect(v.items[1].replies.map((r) => r.text)).toEqual(["reply one", "reply two"]);
  });

  it("page_of_50_with_more_flag", () => {
    expect(THREAD_PAGE).toBe(50);
    const all = Array.from({ length: 120 }, (_, i) => msg(String(i + 1), DANA, "m" + (i + 1), i + 1));
    const first = threadView(all);
    expect(first.items).toHaveLength(50);
    expect(first.items[0].text).toBe("m120");
    expect(first.items[49].text).toBe("m71");
    expect(first.more).toBe(true);
    const second = threadView(all, { limit: 100 });
    expect(second.items).toHaveLength(100);
    expect(second.more).toBe(true);
    const third = threadView(all, { limit: 150 });
    expect(third.items).toHaveLength(120);
    expect(third.items[119].text).toBe("m1");
    expect(third.more).toBe(false);
    // `before` pages backwards from a time (the sealed store's cursor, L4-WP03).
    const older = threadView(all, { before: 71 });
    expect(older.items[0].text).toBe("m70");
    expect(older.items).toHaveLength(50);
    expect(older.more).toBe(true);
    // A nonsense limit is a page of at least one, never zero or negative.
    expect(threadView(all, { limit: 0 }).items).toHaveLength(1);
    expect(threadView(all, { limit: Number.NaN }).items).toHaveLength(50);
    // The page helper is the same function over a model built once.
    expect(pageNewestFirst(threadModel(all), { limit: 100 })).toEqual(second);
  });

  it("orphan_reply_still_shows_top_level", () => {
    const v = threadView([msg("1", DANA, "hello", 1), msg("2", ME, encodeReply("0xdeadbeef", "answering a message I never saw"), 2)]);
    expect(texts(v)).toEqual(["answering a message I never saw", "hello"]);
  });

  it("control_bodies_never_appear", () => {
    const messages = [
      msg("1", DANA, "hello", 1),
      msg("2", DANA, SOCIAL_BINDING_MSG_PREFIX + JSON.stringify({ handle: "dana" }), 2),
      msg("3", DANA, DEVICE_LINKS_MSG_PREFIX + "{}", 3),
      msg("4", DANA, "\u0001from a newer app", 4),
    ];
    // The same rule as the model: only "hello" is a thread item.
    expect(texts(threadView(messages))).toEqual(threadModel(messages).map((t) => t.text));
    expect(texts(threadView(messages))).toEqual(["hello"]);
  });
});
