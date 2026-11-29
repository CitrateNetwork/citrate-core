// 0.6.0 L4-WP04 (AR-E5.4 core side): send times and roster names through the Tauri groups bridge.
//
// Data source (Rule 7): the comms-member-daemon `Poll` / `Roster` answers, which citrate-core maps
// into the `groups_messages` MsgRow and `groups_roster` RosterRow rows (src-tauri/src/comms.rs);
// here `invoke` is a spy that returns those rows. An older daemon sends no send time and no names,
// so those fields are absent or null and nothing is invented.
import { describe, it, expect, afterEach, vi } from "vitest";

const invokeMock = vi.hoisted(() => vi.fn());
vi.mock("../../bridge/tauri/invoke", async (orig) => ({
  ...(await orig<typeof import("../../bridge/tauri/invoke")>()),
  invoke: (...a: unknown[]) => invokeMock(...a),
}));

import { tauriGroups, messageId } from "../../bridge/tauri/comms";
import { sendTimeTrust, SENT_AT_MAX_AHEAD_MS, SENT_AT_MAX_BEHIND_MS } from "../../bridge/domains";
import { timeLabel } from "./groupTimes";
import { encodeReply, messageRef, threadModel } from "./groupEnvelope";
import { bridge } from "../../bridge";
import { groupsSlice, reloadMessages } from "../../shell/slices/groups";
import type { GroupMessage } from "../../bridge/domains";

afterEach(() => {
  vi.useRealTimers();
  invokeMock.mockReset();
});

const RX = 1_700_000_000_000;
const MIN = 60_000;

describe("L4-WP04 message rows", () => {
  it("maps_sent_at_and_received_at", async () => {
    invokeMock.mockResolvedValue([
      { sender: "0xaa", body: "one", sentAtMs: RX - MIN, receivedAtMs: RX },
      { sender: "0xbb", body: "two", sentAtMs: null, receivedAtMs: RX + 5 },
    ]);
    const rows = await tauriGroups.messages("g");
    expect(invokeMock).toHaveBeenCalledWith("groups_messages", { group: "g" });
    expect(rows.map((r) => [r.sender, r.body, r.groupId, r.sentAt, r.receivedAt])).toEqual([
      ["0xaa", "one", "g", RX - MIN, RX],
      ["0xbb", "two", "g", null, RX + 5],
    ]);
  });

  it("an older daemon: receivedAt is this device's time and sentAt is null", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(RX);
    invokeMock.mockResolvedValue([{ sender: "0xaa", body: "hi" }]);
    const [m] = await tauriGroups.messages("g");
    expect(m.sentAt).toBeNull();
    expect(m.receivedAt).toBe(RX);
    expect(m.ts).toBe(RX);
  });

  it("ts_prefers_trusted_sent_at", async () => {
    invokeMock.mockResolvedValue([
      { sender: "0xaa", body: "behind", sentAtMs: RX - 3 * MIN, receivedAtMs: RX },
      { sender: "0xaa", body: "ahead", sentAtMs: RX + 4 * MIN, receivedAtMs: RX },
      { sender: "0xaa", body: "edge", sentAtMs: RX + SENT_AT_MAX_AHEAD_MS, receivedAtMs: RX },
    ]);
    const rows = await tauriGroups.messages("g");
    expect(rows.map((r) => r.ts)).toEqual([RX - 3 * MIN, RX + 4 * MIN, RX + SENT_AT_MAX_AHEAD_MS]);
  });

  it("sent_at_more_than_5min_ahead_is_untrusted", async () => {
    expect(SENT_AT_MAX_AHEAD_MS).toBe(5 * MIN);
    expect(SENT_AT_MAX_BEHIND_MS).toBe(30 * 24 * 60 * MIN);
    invokeMock.mockResolvedValue([
      { sender: "0xaa", body: "far ahead", sentAtMs: RX + SENT_AT_MAX_AHEAD_MS + 1, receivedAtMs: RX },
      { sender: "0xaa", body: "far behind", sentAtMs: RX - SENT_AT_MAX_BEHIND_MS - 1, receivedAtMs: RX },
    ]);
    const rows = await tauriGroups.messages("g");
    // An untrusted send time never orders the thread: ts falls back to the receive time, and the
    // sender's claimed time is kept (so the chat can say the sender's clock is off).
    expect(rows.map((r) => r.ts)).toEqual([RX, RX]);
    expect(rows.map((r) => r.sentAt)).toEqual([RX + SENT_AT_MAX_AHEAD_MS + 1, RX - SENT_AT_MAX_BEHIND_MS - 1]);
    expect(sendTimeTrust(RX + SENT_AT_MAX_AHEAD_MS + 1, RX)).toBe("ahead");
    expect(sendTimeTrust(RX - SENT_AT_MAX_BEHIND_MS - 1, RX)).toBe("behind");
    expect(sendTimeTrust(RX - SENT_AT_MAX_BEHIND_MS, RX)).toBe("trusted");
    expect(sendTimeTrust(RX + SENT_AT_MAX_AHEAD_MS, RX)).toBe("trusted");
    expect(sendTimeTrust(null, RX)).toBe("none");
    expect(sendTimeTrust(undefined, RX)).toBe("none");
    // Fail closed on values that are not times (sharp-edges pass): never "trusted".
    expect(sendTimeTrust(Number.NaN, RX)).toBe("none");
    expect(sendTimeTrust(RX, Number.NaN)).toBe("none");
    expect(sendTimeTrust(Number.POSITIVE_INFINITY, RX)).toBe("none");
  });

  it("the trust window holds for any pair of times (property)", () => {
    // A deterministic sweep over the window edges and far values: trusted exactly inside
    // [receivedAt - 30 days, receivedAt + 5 min], ahead above, behind below.
    const offsets = [-SENT_AT_MAX_BEHIND_MS - 1, -SENT_AT_MAX_BEHIND_MS, -1, 0, 1, SENT_AT_MAX_AHEAD_MS, SENT_AT_MAX_AHEAD_MS + 1];
    let seed = 7;
    for (let i = 0; i < 200; i++) {
      seed = (seed * 1103515245 + 12345) % 2 ** 31;
      offsets.push((seed % (2 * SENT_AT_MAX_BEHIND_MS)) - SENT_AT_MAX_BEHIND_MS * 1.5);
    }
    for (const off of offsets) {
      const want = off > SENT_AT_MAX_AHEAD_MS ? "ahead" : off < -SENT_AT_MAX_BEHIND_MS ? "behind" : "trusted";
      expect(sendTimeTrust(RX + off, RX)).toBe(want);
    }
  });

  it("the message id scheme is unchanged: drain time, drain number, index", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(RX);
    invokeMock.mockResolvedValue([{ sender: "0xaa", body: "hi", sentAtMs: RX - 10, receivedAtMs: RX - 5 }]);
    const [m] = await tauriGroups.messages("g");
    expect(m.id).toMatch(new RegExp(`^g:rx${RX}\\.\\d+:0$`));
    expect(messageId("g", RX, 1, 0)).toBe(`g:rx${RX}.1:0`);
  });
});

describe("L4-WP04 roster rows", () => {
  it("roster_maps_name_nick_nickBy", async () => {
    invokeMock.mockResolvedValue([
      { address: "0xaa", role: "owner", name: "Dana", nick: null, nickBy: null },
      { address: "0xbb", role: "member", name: null, nick: "Carl the builder", nickBy: "0xaa" },
      { address: "0xcc", role: "guest" },
    ]);
    const members = await tauriGroups.roster("g");
    expect(invokeMock).toHaveBeenCalledWith("groups_roster", { group: "g" });
    expect(members).toEqual([
      { address: "0xaa", role: "owner", name: "Dana", nick: null, nickBy: null },
      { address: "0xbb", role: "member", name: null, nick: "Carl the builder", nickBy: "0xaa" },
      { address: "0xcc", role: "guest", name: null, nick: null, nickBy: null },
    ]);
  });

  it("create reads the owner from the roster rows", async () => {
    invokeMock.mockImplementation(async (cmd: string) =>
      cmd === "groups_create" ? "g1" : [{ address: "0xaa", role: "owner", name: null, nick: null, nickBy: null }],
    );
    const g = await tauriGroups.create("channel", "Orchard");
    expect(g.owner).toBe("0xaa");
    expect(g.members.map((m) => m.address)).toEqual(["0xaa"]);
  });
});

describe("L4-WP04 time labels", () => {
  // Local-time constructors keep these independent of the runner's time zone.
  const at = (h: number, m: number, day = 28) => new Date(2026, 10, day, h, m).getTime();
  const NOW = at(15, 0);

  it("a trusted send time reads HH:MM, sent by their device", () => {
    expect(timeLabel({ ts: at(14, 31), sentAt: at(14, 31), receivedAt: at(14, 32) }, false, NOW)).toEqual({
      text: "14:31",
      title: "sent by their device",
    });
  });

  it("no send time reads received HH:MM, received by this device", () => {
    expect(timeLabel({ ts: at(14, 32), sentAt: null, receivedAt: at(14, 32) }, false, NOW)).toEqual({
      text: "received 14:32",
      title: "received by this device",
    });
  });

  it("a send time too far ahead reads the receive time and says the sender clock is ahead", () => {
    const rx = at(14, 32);
    expect(timeLabel({ ts: rx, sentAt: rx + SENT_AT_MAX_AHEAD_MS + 1, receivedAt: rx }, false, NOW)).toEqual({
      text: "received 14:32 · sender clock ahead",
      title: "received by this device; the sender's clock is ahead of this device",
    });
  });

  it("a send time too far behind says the sender clock is behind", () => {
    const rx = at(14, 32);
    expect(timeLabel({ ts: rx, sentAt: rx - SENT_AT_MAX_BEHIND_MS - 1, receivedAt: rx }, false, NOW).text).toBe(
      "received 14:32 · sender clock behind",
    );
  });

  it("this device's own message reads its send time", () => {
    expect(timeLabel({ ts: at(9, 5) }, true, NOW)).toEqual({ text: "09:05", title: "sent by this device" });
  });

  it("retained history from before send times reads as received", () => {
    expect(timeLabel({ ts: at(9, 5) }, false, NOW)).toEqual({ text: "received 09:05", title: "received by this device" });
  });

  it("a time on another day carries the date", () => {
    const t = at(14, 31, 20);
    expect(timeLabel({ ts: t, sentAt: t, receivedAt: t + MIN }, false, NOW).text).toBe("Nov 20, 14:31");
    const lastYear = new Date(2025, 10, 20, 14, 31).getTime();
    expect(timeLabel({ ts: lastYear, sentAt: lastYear, receivedAt: lastYear + MIN }, false, NOW).text).toBe("Nov 20, 2025, 14:31");
  });

  it("an unusable time shows nothing rather than a wrong one", () => {
    expect(timeLabel({ ts: 0 }, false, NOW)).toBeNull();
    expect(timeLabel({ ts: Number.NaN }, false, NOW)).toBeNull();
  });
});

// Review findings on e986a321: a sender's claimed send time orders the thread, so it must not decide
// which drained messages the history cap keeps, nor whether a reply finds its parent.
describe("L4-WP04 send times never decide retention or threading", () => {
  const G = "g";
  const DANA = "0x2222222222222222222222222222222222222222";
  const ALICE = "0x3333333333333333333333333333333333333333";
  const row = (id: string, sender: string, body: string, ts: number, receivedAt: number, sentAt: number | null = ts): GroupMessage => ({ id, groupId: G, sender, body, ts, sentAt, receivedAt });

  afterEach(() => {
    vi.restoreAllMocks();
    groupsSlice.set({ groups: [], selectedId: null, roster: [], messages: [], history: {}, names: {}, error: null });
  });

  it("delayed_first_delivery_into_full_history_is_kept", async () => {
    // 500 retained messages from the last day, then a message sent two days ago (inside the 30-day
    // trust window) arrives for the first time. The drain already took it off the relay.
    const prior = Array.from({ length: 500 }, (_, i) => row(`p${i}`, DANA, `m${i}`, RX - 86_400_000 + i * MIN, RX - 86_400_000 + i * MIN));
    groupsSlice.set({ groups: [], selectedId: G, roster: [], messages: prior, history: { [G]: prior }, names: {}, error: null });
    const late = row("late", ALICE, "sent two days ago", RX - 2 * 86_400_000, RX);
    vi.spyOn(bridge.groups, "messages").mockResolvedValue([late]);
    await reloadMessages(G);
    const kept = groupsSlice.get().history[G];
    expect(kept).toHaveLength(500);
    // The newly received message survives; the earliest received one is dropped.
    expect(kept.some((m) => m.id === "late")).toBe(true);
    expect(kept.some((m) => m.id === "p0")).toBe(false);
    // Survivors are still shown by ts, so the late one sorts first.
    expect(kept[0].id).toBe("late");
    expect(kept.map((m) => m.ts)).toEqual([...kept.map((m) => m.ts)].sort((a, b) => a - b));
  });

  it("reply_threads_under_parent_that_sorts_after_it", () => {
    // Alice's clock is two minutes ahead; Bob replies right away. Both pass the trust window, and
    // the reply sorts first.
    const parentBody = "Shall we meet at three?";
    const parent = row("a", ALICE, parentBody, RX + 2 * MIN, RX);
    const reply = row("b", DANA, encodeReply(messageRef(G, ALICE, parentBody), "Yes, three works"), RX + 30_000, RX + 30_000);
    const items = threadModel([reply, parent]);
    expect(items).toHaveLength(1);
    expect(items[0].kind === "message" && items[0].text).toBe(parentBody);
    expect(items[0].replies.map((r) => r.text)).toEqual(["Yes, three works"]);
  });

  it("reply_to_a_missing_parent_still_shows_and_takes_its_own_replies_in_any_order", () => {
    const orphanBody = encodeReply("m00000000", "about the old plan");
    const orphan = row("o", DANA, orphanBody, RX + 2 * MIN, RX);
    const child = row("c", ALICE, encodeReply(messageRef(G, DANA, orphanBody), "agreed"), RX, RX);
    const items = threadModel([child, orphan]);
    expect(items).toHaveLength(1);
    expect(items[0].kind === "message" && items[0].text).toBe("about the old plan");
    expect(items[0].replies.map((r) => r.text)).toEqual(["agreed"]);
  });

  it("reply_cycles_never_hide_a_message", () => {
    // Forced refs (refOf) make replies point at each other, as a crafted collision of the old 32-bit
    // refs could. Every message in a cycle still shows, and a reply to a cycle member threads under it.
    const shown = (items: ReturnType<typeof threadModel>) =>
      items.flatMap((i) => [i.kind === "message" ? i.text : "", ...i.replies.map((r) => r.text)]).filter(Boolean).sort();
    for (const n of [2, 3, 4]) {
      // Reply i points at ref r(i+1 mod n); refOf maps each reply body to its chosen ref.
      const refs = Array.from({ length: n }, (_, i) => `m${(0xc0 + n * 16 + i).toString(16).padStart(8, "0")}`);
      const bodies = refs.map((_, i) => encodeReply(refs[(i + 1) % n], `cycle ${n} part ${i}`));
      const child = encodeReply(refs[0], `answer to part 0 of ${n}`);
      const refOf = (m: Pick<GroupMessage, "groupId" | "sender" | "body">) => {
        const i = bodies.indexOf(m.body);
        return i >= 0 ? refs[i] : messageRef(m.groupId, m.sender, m.body);
      };
      const msgs = [...bodies, child].map((b, i) => row(`c${n}-${i}`, DANA, b, RX + i, RX + i));
      for (const order of [msgs, [...msgs].reverse()]) {
        const items = threadModel(order, refOf);
        expect(shown(items), `n=${n}`).toEqual([...bodies.map((_, i) => `cycle ${n} part ${i}`), `answer to part 0 of ${n}`].sort());
        // Every cycle member is top-level; the child threads under part 0.
        expect(items.filter((i) => i.kind === "message" && i.text.startsWith(`cycle ${n}`))).toHaveLength(n);
        const p0 = items.find((i) => i.kind === "message" && i.text === `cycle ${n} part 0`)!;
        expect(p0.replies.map((r) => r.text)).toEqual([`answer to part 0 of ${n}`]);
      }
    }
  });
});
