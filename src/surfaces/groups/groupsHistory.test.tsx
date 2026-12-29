// L4-WP03b (D16, AR-E15.4 consumer part): the groups slice keeps history in the sealed store
// (L4-WP03a `groups_history_*`, ML-KEM-768 + AES-256-GCM at rest), never in localStorage. The old
// plain localStorage history is moved once and its key removed only after a verified import.
//
// The lane file names src/shell/slices/groupsHistory.test.ts; that path is not L4's in
// .agentile/v60-ownership.map (only slices/groups.ts is), so the suite lives with the surface.
//
// Data source (Rule 7): `bridge.conversations.history*` (spied here; the tauri impl invokes the
// L4 commands) and `bridge.groups.messages` (the daemon drain, spied as in groupChat.test.tsx).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { bridge } from "../../bridge";
import { Unavailable } from "../../bridge/types";
import { SESSION_ONLY_HISTORY } from "../../bridge/sim/l4";
import type { HistoryMsg, ImportReport } from "../../bridge/lanes/l4";
import type { Group, GroupMessage } from "../../bridge/domains";
import { eraseAllGroupHistory, groupsSlice, reloadMessages, selectGroup, sendMessageTo } from "../../shell/slices/groups";
import { GroupChat } from "./GroupChat";
import { freshState } from "../../shell/state";
import type { Store } from "../../shell/store";

const HISTORY_KEY = "citrate.groups.history.v1";
const G1 = "a1".repeat(32);
const G2 = "b2".repeat(32);
const DANA = "0x2222222222222222222222222222222222222222";
const ME = "0x1111111111111111111111111111111111111111";
const GROUP: Group = { id: G1, name: "Orchard Lab", owner: DANA, kind: "forum", members: [] };
const msg = (id: string, body: string, ts: number, group = G1): GroupMessage => ({ id, groupId: group, sender: DANA, body, ts });
const row = (id: string, body: string, ts: number): HistoryMsg => ({ id, sender: DANA, body, ts, sentAt: null, receivedAt: ts });
const report = (over: Partial<ImportReport> = {}): ImportReport => ({ groups: 0, messages: 0, already: 0, dropped: 0, rejected: 0, ...over });
const flush = () => new Promise((r) => setTimeout(r, 0));

let setItem: ReturnType<typeof vi.spyOn>;

function fresh() {
  groupsSlice.set({ groups: [GROUP], selectedId: null, roster: [], messages: [], history: {}, names: {}, error: null, sending: false, historyNote: null, historyLoaded: {}, legacyImport: "unchecked" });
}

beforeEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  fresh();
  vi.spyOn(bridge.groups, "roster").mockResolvedValue([]);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  vi.spyOn(bridge.groups, "selfAddress").mockResolvedValue(ME);
  vi.spyOn(bridge.groups, "send").mockResolvedValue();
  setItem = vi.spyOn(Storage.prototype, "setItem");
});
afterEach(() => fresh());

const historyWrites = () => setItem.mock.calls.filter((c) => c[0] === HISTORY_KEY);

describe("L4-WP03b: sealed group history in the groups slice", () => {
  it("no_localstorage_write_after_load", async () => {
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [row("s1", "sealed one", 5)], more: false });
    const append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
    await selectGroup(G1);
    vi.spyOn(bridge.groups, "messages").mockResolvedValue([msg("rx1", "drained", 10)]);
    await reloadMessages(G1);
    await sendMessageTo(G1, "my own words");
    await flush();
    expect(historyWrites()).toEqual([]);
    expect(localStorage.getItem(HISTORY_KEY)).toBeNull();
    // What was drained and echoed went to the sealed store; what was loaded was not written back.
    const appended = append.mock.calls.flatMap((c) => (c[0] === G1 ? c[1] : []));
    expect(appended.map((m) => m.body)).toEqual(["drained", "my own words"]);
    expect(appended[0]).toEqual({ id: "rx1", sender: DANA, body: "drained", ts: 10, sentAt: null, receivedAt: 10 });
    expect(groupsSlice.get().messages.map((m) => m.body)).toEqual(["sealed one", "drained", "my own words"]);
    expect(groupsSlice.get().historyNote).toBeNull();
  });

  it("sealed_history_loads_once_per_group_with_the_memory_window", async () => {
    const load = vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [row("s1", "sealed one", 5)], more: true });
    vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
    await selectGroup(G1);
    await selectGroup(G1);
    expect(load).toHaveBeenCalledTimes(1);
    // The newest 500 (the in-memory window); the store keeps up to 5,000.
    expect(load).toHaveBeenCalledWith(G1, null, 500);
    expect(groupsSlice.get().history[G1].map((m) => m.groupId)).toEqual([G1]);
  });

  it("legacy_key_removed_only_after_import_ok", async () => {
    const legacy = JSON.stringify({ [G1]: [msg("a", "old one", 1), msg("b", "old two", 2)], [G2]: [msg("c", "old three", 3, G2)] });
    localStorage.setItem(HISTORY_KEY, legacy);
    setItem.mockClear();
    const imp = vi.spyOn(bridge.conversations, "historyImportLegacy").mockResolvedValue(report({ groups: 2, messages: 3 }));
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [row("a", "old one", 1), row("b", "old two", 2)], more: false });
    await selectGroup(G1);
    expect(imp).toHaveBeenCalledTimes(1);
    expect(imp).toHaveBeenCalledWith(legacy);
    expect(localStorage.getItem(HISTORY_KEY)).toBeNull();
    expect(groupsSlice.get().messages.map((m) => m.body)).toEqual(["old one", "old two"]);
    // Once per session.
    await selectGroup(G2);
    expect(imp).toHaveBeenCalledTimes(1);
  });

  it("an_import_that_does_not_account_for_every_entry_keeps_the_legacy_key", async () => {
    const legacy = JSON.stringify({ [G1]: [msg("a", "old one", 1), msg("b", "old two", 2)] });
    localStorage.setItem(HISTORY_KEY, legacy);
    vi.spyOn(bridge.conversations, "historyImportLegacy").mockResolvedValue(report({ groups: 1, messages: 1 }));
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
    await selectGroup(G1);
    expect(localStorage.getItem(HISTORY_KEY)).toBe(legacy);
    expect(groupsSlice.get().historyNote).toMatch(/1 of 2 earlier messages/);
  });

  it("import_failure_keeps_legacy_key_and_shows_error", async () => {
    const legacy = JSON.stringify({ [G1]: [msg("a", "old one", 1)] });
    localStorage.setItem(HISTORY_KEY, legacy);
    setItem.mockClear();
    vi.spyOn(bridge.conversations, "historyImportLegacy").mockRejectedValue(new Error("the OS keyring is not reachable"));
    vi.spyOn(bridge.conversations, "historyLoad").mockRejectedValue(new Error("the OS keyring is not reachable"));
    await selectGroup(G1);
    expect(localStorage.getItem(HISTORY_KEY)).toBe(legacy);
    expect(groupsSlice.get().historyNote).toContain("the OS keyring is not reachable");
    // The earlier history is still shown for this session (read, never written back).
    expect(groupsSlice.get().messages.map((m) => m.body)).toEqual(["old one"]);
    expect(historyWrites()).toEqual([]);
  });

  it("preview_mode_session_only_note", async () => {
    vi.spyOn(bridge.conversations, "historyLoad").mockRejectedValue(new Unavailable("conversations", "historyLoad", SESSION_ONLY_HISTORY));
    vi.spyOn(bridge.conversations, "historyAppend").mockRejectedValue(new Unavailable("conversations", "historyAppend", SESSION_ONLY_HISTORY));
    await selectGroup(G1);
    vi.spyOn(bridge.groups, "messages").mockResolvedValue([msg("rx1", "this session only", 10)]);
    await reloadMessages(G1);
    await flush();
    const note = groupsSlice.get().historyNote ?? "";
    expect(note).toContain("kept for this session only");
    expect(groupsSlice.get().messages.map((m) => m.body)).toEqual(["this session only"]);
    expect(historyWrites()).toEqual([]);
    // The panel says so.
    groupsSlice.set({ selectedId: G1 });
    const html = renderToStaticMarkup(<GroupChat store={{ toast: () => {}, identity: () => ({ wallet: "" }) } as unknown as Store} s={freshState("p1")} rounds={{ kind: "reading" }} />);
    expect(html).toContain('data-testid="group-history-note"');
    expect(html).toContain("kept for this session only");
  });

  it("an_append_failure_is_shown_and_never_falls_back_to_localstorage", async () => {
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
    vi.spyOn(bridge.conversations, "historyAppend").mockRejectedValue(new Error("sealed group history is off on this device"));
    await selectGroup(G1);
    vi.spyOn(bridge.groups, "messages").mockResolvedValue([msg("rx1", "drained", 10)]);
    await reloadMessages(G1);
    await flush();
    expect(groupsSlice.get().historyNote).toContain("sealed group history is off on this device");
    expect(historyWrites()).toEqual([]);
  });

  it("the_import_check_counts_dropped_and_rejected_entries", async () => {
    // Three entries: one kept, one past the cap, one malformed. All accounted for, so the key goes.
    const legacy = JSON.stringify({ [G1]: [msg("a", "kept", 1), msg("b", "capped", 2), { id: "" }], [G2]: "not a list" });
    localStorage.setItem(HISTORY_KEY, legacy);
    vi.spyOn(bridge.conversations, "historyImportLegacy").mockResolvedValue(report({ groups: 1, messages: 1, dropped: 1, rejected: 1 }));
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
    await selectGroup(G1);
    expect(localStorage.getItem(HISTORY_KEY)).toBeNull();
    expect(groupsSlice.get().historyNote).toBeNull();
  });

  it("two_first_loads_at_once_read_the_store_once", async () => {
    const load = vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [row("s1", "sealed one", 5)], more: false });
    await Promise.all([selectGroup(G1), selectGroup(G1)]);
    expect(load).toHaveBeenCalledTimes(1);
    expect(groupsSlice.get().messages.map((m) => m.body)).toEqual(["sealed one"]);
  });

  it("a_failed_load_is_tried_again_on_the_next_select", async () => {
    const load = vi
      .spyOn(bridge.conversations, "historyLoad")
      .mockRejectedValueOnce(new Error("the OS keyring is not reachable"))
      .mockResolvedValueOnce({ messages: [row("s1", "sealed one", 5)], more: false });
    await selectGroup(G1);
    expect(groupsSlice.get().messages).toEqual([]);
    await selectGroup(G1);
    expect(load).toHaveBeenCalledTimes(2);
    expect(groupsSlice.get().messages.map((m) => m.body)).toEqual(["sealed one"]);
  });

  it("erase_all_also_removes_a_kept_plain_copy", async () => {
    const legacy = JSON.stringify({ [G1]: [msg("a", "old one", 1)] });
    localStorage.setItem(HISTORY_KEY, legacy);
    vi.spyOn(bridge.conversations, "historyImportLegacy").mockRejectedValue(new Error("the OS keyring is not reachable"));
    vi.spyOn(bridge.conversations, "historyLoad").mockRejectedValue(new Error("the OS keyring is not reachable"));
    const erase = vi.spyOn(bridge.conversations, "historyErase").mockResolvedValue();
    await selectGroup(G1);
    expect(localStorage.getItem(HISTORY_KEY)).toBe(legacy);
    await eraseAllGroupHistory();
    expect(erase).toHaveBeenCalledWith(null);
    expect(localStorage.getItem(HISTORY_KEY)).toBeNull();
    expect(groupsSlice.get().messages).toEqual([]);
    expect(groupsSlice.get().historyNote).toBeNull();
  });

  it("a_load_in_flight_during_erase_never_puts_messages_back", async () => {
    let answer: (v: { messages: HistoryMsg[]; more: boolean }) => void = () => {};
    vi.spyOn(bridge.conversations, "historyLoad").mockReturnValue(new Promise((r) => (answer = r)));
    vi.spyOn(bridge.conversations, "historyErase").mockResolvedValue();
    const selecting = selectGroup(G1);
    await flush();
    await eraseAllGroupHistory();
    answer({ messages: [row("s1", "erased already", 5)], more: false });
    await selecting;
    expect(groupsSlice.get().history[G1] ?? []).toEqual([]);
  });

  it("an_erase_waits_for_appends_already_on_their_way", async () => {
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
    const order: string[] = [];
    let landed: () => void = () => {};
    vi.spyOn(bridge.conversations, "historyAppend").mockImplementation(
      () =>
        new Promise<void>((r) => {
          landed = () => {
            order.push("append");
            r();
          };
        }),
    );
    vi.spyOn(bridge.conversations, "historyErase").mockImplementation(async () => {
      order.push("erase");
    });
    await selectGroup(G1);
    vi.spyOn(bridge.groups, "messages").mockResolvedValue([msg("rx1", "drained", 10)]);
    await reloadMessages(G1);
    const erasing = eraseAllGroupHistory();
    await flush();
    expect(order).toEqual([]);
    landed();
    await erasing;
    expect(order).toEqual(["append", "erase"]);
  });

  it("an_erase_waits_for_a_legacy_import_on_its_way", async () => {
    localStorage.setItem(HISTORY_KEY, JSON.stringify({ [G1]: [msg("a", "old one", 1)] }));
    const order: string[] = [];
    let done: () => void = () => {};
    vi.spyOn(bridge.conversations, "historyImportLegacy").mockImplementation(
      () =>
        new Promise((r) => {
          done = () => {
            order.push("import");
            r(report({ groups: 1, messages: 1 }));
          };
        }),
    );
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
    vi.spyOn(bridge.conversations, "historyErase").mockImplementation(async () => {
      order.push("erase");
    });
    const selecting = selectGroup(G1);
    await flush();
    const erasing = eraseAllGroupHistory();
    await flush();
    expect(order).toEqual([]);
    done();
    await erasing;
    await selecting;
    expect(order).toEqual(["import", "erase"]);
    expect(groupsSlice.get().history[G1] ?? []).toEqual([]);
  });

  it("erase_all_wipes_the_store_and_the_memory", async () => {
    vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [row("s1", "sealed one", 5)], more: false });
    const erase = vi.spyOn(bridge.conversations, "historyErase").mockResolvedValue();
    await selectGroup(G1);
    await eraseAllGroupHistory();
    expect(erase).toHaveBeenCalledWith(null);
    expect(groupsSlice.get().history).toEqual({});
    expect(groupsSlice.get().messages).toEqual([]);
    expect(groupsSlice.get().historyLoaded).toEqual({});
  });
});

it("UI-01: legacy fallback rejects mismatched groups and preserves older rows without group IDs", async () => {
  const raw = JSON.stringify({ [G1]: [msg("a", "not for A", 1, G2), row("b", "for A", 2)] });
  localStorage.setItem(HISTORY_KEY, raw);
  vi.spyOn(bridge.conversations, "historyImportLegacy").mockRejectedValue(new Error("offline"));
  const append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
  vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
  await selectGroup(G1);
  expect(groupsSlice.get().messages.map(m => [m.groupId, m.body])).toEqual([[G1, "for A"]]);
  expect(append).not.toHaveBeenCalled();
  expect(localStorage.getItem(HISTORY_KEY)).toBe(raw);
});

it("UI-01: late history and a duplicate poll settle only in their original group", async () => {
  let finishPoll!: (rows: GroupMessage[]) => void;
  let finishLoad!: (rows: HistoryMsg[]) => void;
  vi.mocked(bridge.groups.messages).mockReturnValueOnce(new Promise(resolve => { finishPoll = resolve; }));
  vi.spyOn(bridge.conversations, "historyLoad").mockImplementation(async gid => {
    if (gid === G2) return { messages: [row("same-id", "beta-only", 3)], more: false };
    return new Promise(resolve => { finishLoad = rows => resolve({ messages: rows, more: false }); });
  });
  const append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
  const opening = selectGroup(G1);
  await selectGroup(G2);
  const a = msg("same-id", "alpha-only", 1);
  finishPoll([a, a]);
  await flush();
  finishLoad([row(a.id, a.body, a.ts), row("old", "older alpha", 0)]);
  await opening;
  expect(groupsSlice.get().messages.map(m => m.body)).toEqual(["beta-only"]);
  expect(append).toHaveBeenCalledExactlyOnceWith(G1, [row(a.id, a.body, a.ts)]);
  await selectGroup(G1);
  expect(groupsSlice.get().messages.map(m => m.body)).toEqual(["older alpha", "alpha-only"]);
  await selectGroup(G2);
  expect(groupsSlice.get().messages.map(m => m.body)).toEqual(["beta-only"]);
});

it("UI-01: the preview bridge and the local echo display one row per accepted send", async () => {
  const { simGroups } = await import("../../bridge/sim/comms");
  const sim = simGroups({} as never);
  const g = await sim.create("channel", "Alpha");
  vi.mocked(bridge.groups.send).mockImplementation(sim.send);
  vi.mocked(bridge.groups.messages).mockImplementation(sim.messages);
  vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
  await selectGroup(g.id);
  await sendMessageTo(g.id, "single marker");
  await reloadMessages(g.id);
  expect(groupsSlice.get().messages.map(m => m.body)).toEqual(["single marker"]);
  await sendMessageTo(g.id, "single marker");
  expect(groupsSlice.get().messages.map(m => m.body)).toEqual(["single marker", "single marker"]);
});
