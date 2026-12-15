// The group thread view (L4-WP02; order reversed in 0.6.2): newest at the bottom, replies oldest
// first in their fold, 50 top-level items per page, the page anchored at its oldest shown item.
// Pure, built on threadModel (groupEnvelope.ts) without changing it.
import { describe, expect, it } from "vitest";
import { encodeReply, messageRef, threadModel } from "./groupEnvelope";
import { itemKey, olderFloor, oldestFirst, pageFrom, pageNewestFirst, pageOldestFirst, threadView, THREAD_PAGE } from "./groupThreadView";
import { DEVICE_LINKS_MSG_PREFIX, SOCIAL_BINDING_MSG_PREFIX, type GroupMessage } from "../../bridge/domains";

const G = "g-view";
const DANA = "0x2222222222222222222222222222222222222222";
const ME = "0x1111111111111111111111111111111111111111";
const msg = (id: string, sender: string, body: string, ts: number): GroupMessage => ({ id, groupId: G, sender, body, ts });
const texts = (v: { items: { text: string }[] }) => v.items.map((i) => i.text);

describe("threadView: newest at the bottom", () => {
  it("newest_last_top_level", () => {
    const v = threadView([msg("1", DANA, "first", 1), msg("2", DANA, "second", 2), msg("3", DANA, "third", 3)]);
    expect(texts(v)).toEqual(["first", "second", "third"]);
    // Ordered by ts, not by arrival: a late-arriving older message sits above the newer one.
    expect(texts(threadView([msg("1", DANA, "newer", 9), msg("2", DANA, "older", 4)]))).toEqual(["older", "newer"]);
    // Equal times keep arrival order.
    expect(texts(threadView([msg("1", DANA, "a", 5), msg("2", DANA, "b", 5), msg("3", DANA, "c", 3)]))).toEqual(["c", "a", "b"]);
    // threadModel itself is unchanged: oldest first by arrival (Hermes reads it in that order).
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
    expect(texts(v)).toEqual([parent, "later message"]);
    expect(v.items[0].replies.map((r) => r.text)).toEqual(["reply one", "reply two"]);
  });

  it("page_of_50_with_more_flag", () => {
    expect(THREAD_PAGE).toBe(50);
    const all = Array.from({ length: 120 }, (_, i) => msg(String(i + 1), DANA, "m" + (i + 1), i + 1));
    const first = threadView(all);
    expect(first.items).toHaveLength(50);
    // The newest page: its last item is the newest message, its first the 50th newest.
    expect(first.items[49].text).toBe("m120");
    expect(first.items[0].text).toBe("m71");
    expect(first.more).toBe(true);
    expect(first.start).toBe(70);
    const second = threadView(all, { limit: 100 });
    expect(second.items).toHaveLength(100);
    expect(second.items[0].text).toBe("m21");
    expect(second.more).toBe(true);
    const third = threadView(all, { limit: 150 });
    expect(third.items).toHaveLength(120);
    expect(third.items[0].text).toBe("m1");
    expect(third.items[119].text).toBe("m120");
    expect(third.more).toBe(false);
    // `before` pages backwards from a time (the sealed store's cursor, L4-WP03).
    const older = threadView(all, { before: 71 });
    expect(older.items[49].text).toBe("m70");
    expect(older.items).toHaveLength(50);
    expect(older.more).toBe(true);
    // A nonsense limit is a page of at least one, never zero or negative.
    expect(threadView(all, { limit: 0 }).items).toHaveLength(1);
    expect(threadView(all, { limit: 0 }).items[0].text).toBe("m120");
    expect(threadView(all, { limit: Number.NaN }).items).toHaveLength(50);
    // The page helper is the same function over a model built once.
    expect(pageOldestFirst(threadModel(all), { limit: 100 })).toEqual(second);
  });

  it("newest_first_page_is_kept_for_callers_that_want_it", () => {
    const all = Array.from({ length: 120 }, (_, i) => msg(String(i + 1), DANA, "m" + (i + 1), i + 1));
    const first = pageNewestFirst(threadModel(all));
    expect(first.items).toHaveLength(50);
    expect(first.items[0].text).toBe("m120");
    expect(first.items[49].text).toBe("m71");
    expect(first.more).toBe(true);
    // The same items as the on-screen page, in the opposite order.
    expect(first.items.map((i) => i.text).reverse()).toEqual(texts(threadView(all)));
    // Equal times keep arrival order.
    expect(pageNewestFirst(threadModel([msg("1", DANA, "a", 5), msg("2", DANA, "b", 5), msg("3", DANA, "c", 7)])).items.map((i) => i.text)).toEqual(["c", "a", "b"]);
    const older = pageNewestFirst(threadModel(all), { before: 71 });
    expect(older.items[0].text).toBe("m70");
    expect(pageNewestFirst(threadModel(all), { limit: 150 }).more).toBe(false);
  });

  it("page_is_anchored_at_its_floor_and_never_slides", () => {
    const upTo = (n: number) => oldestFirst(threadModel(Array.from({ length: n }, (_, i) => msg(String(i + 1), DANA, "m" + (i + 1), i + 1))));
    const all = upTo(120);
    // No floor yet: the newest page.
    const opened = pageFrom(all, null);
    expect(texts(opened)).toEqual(texts(pageOldestFirst(all)));
    const floor = itemKey(opened.items[0]);
    // Three messages arrive: the page grows at the bottom and still starts at m71.
    const grown = pageFrom(upTo(123), floor);
    expect(grown.items).toHaveLength(53);
    expect(grown.items[0].text).toBe("m71");
    expect(grown.items[52].text).toBe("m123");
    expect(grown.more).toBe(true);
    // "Load older messages" moves the floor one page up; at the start nothing is older.
    const older = olderFloor(all, opened);
    expect(older).toBe(itemKey(all[20]));
    const two = pageFrom(all, older);
    expect(two.items).toHaveLength(100);
    expect(two.items[0].text).toBe("m21");
    const three = pageFrom(all, olderFloor(all, two));
    expect(three.items).toHaveLength(120);
    expect(three.more).toBe(false);
    expect(olderFloor(all, three)).toBeNull();
    // A floor with no readable time, or one newer than every item, is the newest page.
    expect(texts(pageFrom(all, "0xgone"))).toEqual(texts(opened));
    expect(texts(pageFrom(all, "0xgone@"))).toEqual(texts(opened));
    expect(texts(pageFrom(all, "0xgone@not-a-time"))).toEqual(texts(opened));
    expect(texts(pageFrom(all, "0xgone@9999"))).toEqual(texts(opened));
    // A floor inside the newest page never shrinks it below a page: older history that loads later
    // fills the page.
    const few = upTo(3);
    const early = itemKey(few[0]);
    const late = pageFrom(all, itemKey(all[110]));
    expect(late.items).toHaveLength(50);
    expect(pageFrom(few, early).items).toHaveLength(3);
    expect(pageFrom(few, early).more).toBe(false);
    // The same words posted twice share a ref; the time tells their keys apart.
    const twice = oldestFirst(threadModel([msg("1", DANA, "ok", 1), msg("2", DANA, "ok", 2)]));
    expect(twice[0].ref).toBe(twice[1].ref);
    expect(itemKey(twice[0])).not.toBe(itemKey(twice[1]));
  });

  it("a_floor_that_left_the_window_does_not_collapse_the_page_to_the_newest_fifty", () => {
    const WINDOW = 500;
    const window = (from: number) => oldestFirst(threadModel(Array.from({ length: WINDOW }, (_, i) => msg(String(from + i), DANA, "m" + (from + i), from + i))));
    // The member pressed "Load older messages" up to the start of the 500 message window.
    const before = window(1);
    const floor = itemKey(before[0]);
    const shown = pageFrom(before, floor);
    expect(shown.items).toHaveLength(WINDOW);
    expect(shown.more).toBe(false);
    // One message arrives; the window drops its oldest item, which was the floor.
    const after = window(2);
    expect(after.some((t) => itemKey(t) === floor)).toBe(false);
    const kept = pageFrom(after, floor);
    expect(kept.items).toHaveLength(WINDOW);
    expect(kept.start).toBe(0);
    expect(kept.items[0].text).toBe("m2");
    expect(kept.items[WINDOW - 1].text).toBe("m501");
    // And again on every later arrival: the page stays the whole window, it never slides to 50.
    expect(pageFrom(window(40), floor).items).toHaveLength(WINDOW);
    // A floor in the middle that left: the page starts at the oldest item still there after it.
    const mid = itemKey(before[19]); // m20
    const gap = before.filter((_, i) => i < 10 || i >= 30); // m11..m30 are gone
    const fromGap = pageFrom(gap, mid);
    expect(fromGap.items[0].text).toBe("m31");
    expect(fromGap.start).toBe(10);
    // An item with the same time as the lost floor is where it starts.
    const same = oldestFirst(threadModel([msg("1", DANA, "a", 5), msg("2", DANA, "b", 7), msg("3", DANA, "c", 7), msg("4", DANA, "d", 9)]));
    expect(pageFrom(same, "0xlost@7", 1).items[0].text).toBe("b");
    // Never fewer than a page, as with a floor that is there.
    expect(pageFrom(window(2), "0xlost@480").items).toHaveLength(THREAD_PAGE);
  });

  it("orphan_reply_still_shows_top_level", () => {
    const v = threadView([msg("1", DANA, "hello", 1), msg("2", ME, encodeReply("0xdeadbeef", "answering a message I never saw"), 2)]);
    expect(texts(v)).toEqual(["hello", "answering a message I never saw"]);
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
