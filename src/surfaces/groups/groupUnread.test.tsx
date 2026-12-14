// 0.6.2 L4-WP22b: which groups have something new, and where it starts.
//
// A message from another member that arrives in this session is unread until the member reads the
// group: a count on the group in the list, and a line in the thread above the first message that
// was unread when the group was opened. The other groups' mailboxes are read every 20 s while the
// board is open, only where what is read can be kept on this device. Nothing here is persisted.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { GroupChat, BACKGROUND_DRAIN_MS, NEW_SINCE_LINE, unreadLabel, unreadShown } from "./GroupChat";
import type { RoundsToday } from "./RoundCards";
import { PINS_SNAPSHOT_PREFIX } from "../groupControlMessages";
import { bridge } from "../../bridge";
import { freshState, type AppState } from "../../shell/state";
import { clearGroupSessionView, drainInBackground, eraseAllGroupHistory, groupsSlice, markGroupRead, reloadMessages, selectGroup, sendMessageTo, unreadCount } from "../../shell/slices/groups";
import type { Store } from "../../shell/store";
import type { Group, GroupMember, GroupMessage } from "../../bridge/domains";
import type { HistoryMsg } from "../../bridge/lanes/l4";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ME = "0x1111111111111111111111111111111111111111";
const DANA = "0x2222222222222222222222222222222222222222";
const ROSTER: GroupMember[] = [
  { address: DANA, role: "owner" },
  { address: ME, role: "admin" },
];
const A: Group = { id: "g-orchard", name: "Orchard Lab", owner: DANA, kind: "forum", members: ROSTER };
const B: Group = { id: "g-pier", name: "Pier Street", owner: DANA, kind: "forum", members: ROSTER };
const TODAY: RoundsToday = { kind: "not-live", detail: "Both ledgers are deployed, no rounds." };

let host: HTMLDivElement;
let root: Root;
let append: ReturnType<typeof vi.spyOn>;
/** What each group's mailbox hands over on its next read (each message once). */
let mailbox: Record<string, GroupMessage[]>;

const store = (): Store =>
  ({ toast: vi.fn(), go: vi.fn(), identity: () => ({ wallet: "", name: "Me" }), refreshPeople: async () => {} }) as unknown as Store;
const state = (over: Partial<AppState> = {}): AppState => ({ ...freshState("p1"), commsAddr: ME, ...over });
const msg = (groupId: string, id: string, sender: string, body: string, ts: number): GroupMessage => ({ id, groupId, sender, body, ts });

const EMPTY = { groups: [] as Group[], selectedId: null, roster: [] as GroupMember[], messages: [] as GroupMessage[], history: {}, names: {}, error: null, sending: false, historyNote: null, historyLoaded: {}, historyLoading: {}, openError: {}, unread: {}, legacyImport: "done" as const };

function seed(history: Record<string, GroupMessage[]> = {}, selectedId: string | null = A.id) {
  groupsSlice.set({ ...EMPTY, groups: [A, B], selectedId, roster: ROSTER, messages: selectedId ? history[selectedId] ?? [] : [], history, historyLoaded: { [A.id]: true, [B.id]: true } });
}

beforeEach(async () => {
  vi.restoreAllMocks();
  localStorage.clear();
  mailbox = {};
  vi.spyOn(bridge.groups, "list").mockResolvedValue([A, B]);
  vi.spyOn(bridge.groups, "selfAddress").mockResolvedValue(ME);
  vi.spyOn(bridge.groups, "roster").mockResolvedValue(ROSTER);
  vi.spyOn(bridge.groups, "messages").mockImplementation(async (gid) => {
    const out = mailbox[gid] ?? [];
    delete mailbox[gid];
    return out;
  });
  vi.spyOn(bridge.groups, "send").mockResolvedValue();
  vi.spyOn(bridge.groups, "relayStatus").mockResolvedValue("connected");
  vi.spyOn(bridge.social, "resolve").mockResolvedValue([]);
  vi.spyOn(bridge.social, "ingestBinding").mockResolvedValue(false);
  vi.spyOn(bridge.cluster, "devices").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.cluster, "status").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.invites, "myRequests").mockResolvedValue([]);
  vi.spyOn(bridge.invites, "requests").mockResolvedValue([]);
  vi.spyOn(bridge.contracts, "codeSize").mockResolvedValue(100);
  vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
  append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  groupsSlice.set({ ...EMPTY });
  // The slice learns which address is mine the way the app does: from a send.
  seed();
  await sendMessageTo(A.id, "warm up");
  await Promise.resolve();
  append.mockClear();
});
afterEach(async () => {
  vi.useRealTimers();
  await act(async () => root.unmount());
  host.remove();
  groupsSlice.set({ ...EMPTY });
});

async function render(over: Partial<AppState> = {}) {
  await act(async () => root.render(<GroupChat store={store()} s={state(over)} view="groups" rounds={TODAY} />));
}
const badge = (g: Group) => host.querySelector(`[data-testid=group-unread][data-group=${g.id}]`) as HTMLElement | null;
const groupButton = (g: Group) => [...host.querySelectorAll("nav[aria-label=Groups] button")].find((b) => (b.textContent ?? "").includes(g.name)) as HTMLButtonElement;
const line = () => host.querySelector("[data-testid=group-new-since]") as HTMLElement | null;
const arrive = async (g: Group, ...m: GroupMessage[]) => {
  mailbox[g.id] = m;
  await act(async () => reloadMessages(g.id));
};
const sealed = () => append.mock.calls.flatMap((c) => (c[1] as HistoryMsg[]).map((m) => m.body));

describe("0.6.2 L4-WP22b: the slice knows what is unread", () => {
  it("a_message_from_another_member_is_unread_until_the_group_is_read", async () => {
    seed();
    mailbox[B.id] = [msg(B.id, "b1", DANA, "are you there?", 10), msg(B.id, "b2", DANA, "second", 11)];
    await reloadMessages(B.id);
    expect(unreadCount(groupsSlice.get(), B.id)).toBe(2);
    expect(unreadCount(groupsSlice.get(), A.id)).toBe(0);
    markGroupRead(B.id);
    expect(unreadCount(groupsSlice.get(), B.id)).toBe(0);
    expect(groupsSlice.get().unread).toEqual({});
  });

  it("my_own_messages_and_control_messages_are_never_unread", async () => {
    seed();
    await sendMessageTo(B.id, "my own words");
    mailbox[B.id] = [msg(B.id, "o1", ME, "mine, read back from the mailbox", 12), msg(B.id, "c1", DANA, PINS_SNAPSHOT_PREFIX + "{}", 13), msg(B.id, "c2", DANA, "\u0001hidden", 14)];
    await reloadMessages(B.id);
    expect(unreadCount(groupsSlice.get(), B.id)).toBe(0);
  });

  it("history_read_back_from_this_device_is_not_unread", async () => {
    groupsSlice.set({ ...EMPTY, groups: [A, B] });
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [{ id: "s1", sender: DANA, body: "from last week", ts: 5, sentAt: null, receivedAt: 5 }], more: false });
    await selectGroup(B.id);
    expect(groupsSlice.get().history[B.id].map((m) => m.body)).toEqual(["from last week"]);
    expect(unreadCount(groupsSlice.get(), B.id)).toBe(0);
  });

  it("the_same_message_read_twice_is_counted_once", async () => {
    seed();
    mailbox[B.id] = [msg(B.id, "b1", DANA, "once", 10)];
    await reloadMessages(B.id);
    mailbox[B.id] = [msg(B.id, "b1", DANA, "once", 10)];
    await reloadMessages(B.id);
    expect(unreadCount(groupsSlice.get(), B.id)).toBe(1);
  });

  it("sign_out_and_an_erase_leave_nothing_marked_unread", async () => {
    seed();
    mailbox[B.id] = [msg(B.id, "b1", DANA, "x", 10)];
    await reloadMessages(B.id);
    expect(unreadCount(groupsSlice.get(), B.id)).toBe(1);
    vi.spyOn(bridge.conversations, "historyErase").mockResolvedValue();
    await eraseAllGroupHistory();
    expect(groupsSlice.get().unread).toEqual({});
    seed();
    mailbox[B.id] = [msg(B.id, "b2", DANA, "y", 11)];
    await reloadMessages(B.id);
    clearGroupSessionView();
    expect(groupsSlice.get().unread).toEqual({});
  });

  it("nothing_about_unread_is_written_to_localstorage", async () => {
    const setItem = vi.spyOn(Storage.prototype, "setItem");
    seed();
    mailbox[B.id] = [msg(B.id, "b1", DANA, "x", 10)];
    await reloadMessages(B.id);
    markGroupRead(B.id);
    expect(setItem).not.toHaveBeenCalled();
  });
});

describe("0.6.2 L4-WP22b: a background read only where the messages can be kept", () => {
  it("reads_a_group_whose_sealed_history_is_readable_and_keeps_what_it_read", async () => {
    seed();
    mailbox[B.id] = [msg(B.id, "b1", DANA, "kept", 10)];
    expect(await drainInBackground(B.id)).toBe("read");
    expect(groupsSlice.get().history[B.id].map((m) => m.body)).toEqual(["kept"]);
    expect(sealed()).toEqual(["kept"]);
  });

  it("leaves_the_mailbox_alone_when_sealed_history_is_not_readable_here", async () => {
    const read = vi.mocked(bridge.groups.messages);
    seed();
    read.mockClear();
    groupsSlice.set({ historyNote: "Group history is kept for this session only: the OS keyring is not reachable." });
    mailbox[B.id] = [msg(B.id, "b1", DANA, "still in the mailbox", 10)];
    expect(await drainInBackground(B.id)).toBe("skipped");
    groupsSlice.set({ historyNote: null, historyLoaded: { [A.id]: true } });
    expect(await drainInBackground(B.id)).toBe("skipped");
    groupsSlice.set({ historyLoaded: { [A.id]: true, [B.id]: true }, historyLoading: { [B.id]: true } });
    expect(await drainInBackground(B.id)).toBe("skipped");
    expect(read).not.toHaveBeenCalled();
    expect(mailbox[B.id]).toHaveLength(1);
  });

  it("a_failed_background_read_says_nothing_on_the_open_group", async () => {
    seed();
    vi.mocked(bridge.groups.messages).mockRejectedValueOnce(new Error("relay unavailable"));
    expect(await drainInBackground(B.id)).toBe("failed");
    expect(groupsSlice.get().error).toBeNull();
    expect(groupsSlice.get().openError).toEqual({});
  });

  it("the_board_reads_the_other_groups_every_20_seconds_and_never_the_open_one_twice", async () => {
    vi.useFakeTimers();
    seed();
    await render();
    const read = vi.mocked(bridge.groups.messages);
    read.mockClear();
    mailbox[B.id] = [msg(B.id, "b1", DANA, "while you were in Orchard", 10)];
    await act(async () => {
      await vi.advanceTimersByTimeAsync(BACKGROUND_DRAIN_MS - 1);
    });
    expect(read.mock.calls.filter((c) => c[0] === B.id)).toHaveLength(0);
    expect(badge(B)).toBeNull();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(read.mock.calls.filter((c) => c[0] === B.id)).toHaveLength(1);
    expect(BACKGROUND_DRAIN_MS).toBe(20_000);
    expect(badge(B)?.textContent).toContain("1 unread message");
  });
});

describe("0.6.2 L4-WP22b: the count in the list and the line in the thread", () => {
  it("a_group_that_is_not_open_shows_its_unread_count_in_its_name", async () => {
    seed();
    await render();
    expect(badge(B)).toBeNull();
    await arrive(B, msg(B.id, "b1", DANA, "one", 10), msg(B.id, "b2", DANA, "two", 11), msg(B.id, "b3", DANA, "three", 12));
    const chip = badge(B)!;
    expect(chip.querySelector("[aria-hidden=true]")?.textContent).toBe("3");
    expect(chip.querySelector(".sr-only")?.textContent).toBe("3 unread messages");
    // The sentence is part of the button a screen reader lands on.
    expect(groupButton(B).textContent).toContain("3 unread messages");
    expect(badge(A)).toBeNull();
  });

  it("the_count_reads_right_for_one_and_stops_at_99", () => {
    expect(unreadLabel(1)).toBe("1 unread message");
    expect(unreadLabel(2)).toBe("2 unread messages");
    expect(unreadShown(99)).toBe("99");
    expect(unreadShown(100)).toBe("99+");
    expect(unreadLabel(250)).toBe("99+ unread messages");
  });

  it("opening_the_group_clears_its_count_and_marks_where_the_new_messages_start", async () => {
    seed({ [B.id]: [msg(B.id, "old1", DANA, "read last time", 1), msg(B.id, "old2", ME, "my answer", 2)] });
    await render();
    await arrive(B, msg(B.id, "b1", DANA, "first new", 10), msg(B.id, "b2", DANA, "second new", 11));
    expect(badge(B)).not.toBeNull();
    await act(async () => groupButton(B).click());
    await act(async () => {});
    expect(badge(B)).toBeNull();
    expect(unreadCount(groupsSlice.get(), B.id)).toBe(0);
    const sep = line()!;
    expect(sep.getAttribute("role")).toBe("separator");
    expect(sep.getAttribute("aria-label")).toBe(NEW_SINCE_LINE);
    // Above "first new", below everything read before.
    const rows = [...host.querySelectorAll("[data-testid=group-thread] > *")];
    const at = rows.indexOf(sep);
    expect(rows[at - 1].textContent).toContain("my answer");
    expect(rows[at + 1].textContent).toContain("first new");
    expect(host.querySelectorAll("[data-testid=group-new-since]")).toHaveLength(1);
  });

  it("the_line_stays_while_the_group_is_open_and_goes_when_another_is_opened", async () => {
    seed({ [B.id]: [msg(B.id, "old1", DANA, "read last time", 1)] });
    await render();
    await arrive(B, msg(B.id, "b1", DANA, "first new", 10));
    await act(async () => groupButton(B).click());
    await act(async () => {});
    expect(line()).not.toBeNull();
    // More arrives while reading at the bottom: read at once, and the line does not move.
    await arrive(B, msg(B.id, "b2", DANA, "later", 20));
    expect(badge(B)).toBeNull();
    const rows = [...host.querySelectorAll("[data-testid=group-thread] > *")];
    expect(rows[rows.indexOf(line()!) + 1].textContent).toContain("first new");
    await act(async () => groupButton(A).click());
    await act(async () => {});
    expect(line()).toBeNull();
    await act(async () => groupButton(B).click());
    await act(async () => {});
    expect(line()).toBeNull();
  });

  it("a_group_with_nothing_unread_opens_with_no_line", async () => {
    seed({ [A.id]: [msg(A.id, "a1", DANA, "hello", 1)] });
    await render();
    expect(line()).toBeNull();
  });

  it("a_message_in_the_open_group_is_read_as_it_arrives_at_the_bottom", async () => {
    seed({ [A.id]: [msg(A.id, "a1", DANA, "hello", 1)] });
    await render();
    await arrive(A, msg(A.id, "a2", DANA, "new here", 10));
    await act(async () => {});
    expect(badge(A)).toBeNull();
    expect(unreadCount(groupsSlice.get(), A.id)).toBe(0);
    expect(line()).toBeNull();
  });

  it("a_window_that_is_not_in_view_reads_nothing", async () => {
    seed({ [A.id]: [msg(A.id, "a1", DANA, "hello", 1)] });
    const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await render();
    await arrive(A, msg(A.id, "a2", DANA, "while you were away", 10));
    await act(async () => {});
    expect(unreadCount(groupsSlice.get(), A.id)).toBe(1);
    expect(badge(A)?.textContent).toContain("1 unread message");
    visibility.mockReturnValue("visible");
    await act(async () => document.dispatchEvent(new Event("visibilitychange")));
    await act(async () => {});
    expect(unreadCount(groupsSlice.get(), A.id)).toBe(0);
    expect(badge(A)).toBeNull();
  });

  it("the_copy_has_no_dash", () => {
    for (const t of [NEW_SINCE_LINE, unreadLabel(1), unreadLabel(5)]) {
      expect(t.includes("—")).toBe(false);
      expect(t.includes("–")).toBe(false);
    }
  });
});
