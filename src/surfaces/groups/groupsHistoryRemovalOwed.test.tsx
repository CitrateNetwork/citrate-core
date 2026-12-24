// L4-WP08g (0.6.2): from the start of sign-out until a member's claim at the next sign-in, the
// groups slice reads nothing from the relay, keeps nothing in memory and seals nothing; a removal
// that is owed is recorded on disk first; and a different member's sign-in empties what the
// previous member's session left. Red first: written before the slice had any of this.
//
// Data sources (Rule 7): bridge.conversations.historyRemovalBegin / Cancel / Settle and historyClaim
// (the Rust `groups_history_removal_*` and `groups_history_claim`, spied here), and
// bridge.groups.messages (the daemon drain, spied as in groupsHistory.test.tsx).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { bridge } from "../../bridge";
import { Unavailable } from "../../bridge/types";
import type { HistoryMsg } from "../../bridge/lanes/l4";
import type { Group, GroupMessage } from "../../bridge/domains";
import {
  beginGroupHistoryRemoval,
  cancelGroupHistoryRemoval,
  claimGroupHistory,
  groupHistoryOpen,
  groupsSlice,
  refreshGroups,
  reloadMessages,
  selectGroup,
  sendMessageTo,
  settleGroupHistoryRemoval,
} from "../../shell/slices/groups";

const HISTORY_KEY = "citrate.groups.history.v1";
const G1 = "a1".repeat(32);
const DANA = "0x2222222222222222222222222222222222222222";
const ME = "0x1111111111111111111111111111111111111111";
const GROUP: Group = { id: G1, name: "Orchard Lab", owner: DANA, kind: "forum", members: [] };
const msg = (id: string, body: string, ts: number): GroupMessage => ({ id, groupId: G1, sender: DANA, body, ts });
const row = (id: string, body: string, ts: number): HistoryMsg => ({ id, sender: DANA, body, ts, sentAt: null, receivedAt: ts });
const flush = () => new Promise((r) => setTimeout(r, 0));
const noStore = (op: string) => new Unavailable("conversations", op, "no sealed store in this build");

function fresh() {
  groupsSlice.set({ groups: [GROUP], selectedId: null, roster: [], messages: [], history: {}, names: {}, error: null, sending: false, historyNote: null, historyLoaded: {}, legacyImport: "done" });
}

let drain: ReturnType<typeof vi.spyOn>;
let append: ReturnType<typeof vi.spyOn>;
let load: ReturnType<typeof vi.spyOn>;
let send: ReturnType<typeof vi.spyOn>;
let begin: ReturnType<typeof vi.spyOn>;
let cancel: ReturnType<typeof vi.spyOn>;
let claim: ReturnType<typeof vi.spyOn>;

beforeEach(async () => {
  vi.restoreAllMocks();
  localStorage.clear();
  fresh();
  vi.spyOn(bridge.groups, "roster").mockResolvedValue([]);
  vi.spyOn(bridge.groups, "selfAddress").mockResolvedValue(ME);
  drain = vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  send = vi.spyOn(bridge.groups, "send").mockResolvedValue();
  append = vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue();
  load = vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
  begin = vi.spyOn(bridge.conversations, "historyRemovalBegin").mockResolvedValue();
  cancel = vi.spyOn(bridge.conversations, "historyRemovalCancel").mockResolvedValue();
  claim = vi.spyOn(bridge.conversations, "historyClaim").mockResolvedValue("kept");
  // Every test starts with the history open for a signed-in member.
  await claimGroupHistory("sub-a");
  // The claim reads the list's histories as it opens; let that land, then start clean.
  await flush();
  fresh();
  claim.mockClear();
  load.mockClear();
  drain.mockClear();
});
afterEach(() => fresh());

describe("L4-WP08g: the history is closed from the start of sign-out", () => {
  it("beginning_a_removal_records_it_and_closes_the_history", async () => {
    expect(groupHistoryOpen()).toBe(true);
    await beginGroupHistoryRemoval();
    expect(begin).toHaveBeenCalledTimes(1);
    expect(groupHistoryOpen()).toBe(false);
  });

  it("the_history_is_closed_before_the_record_is_written", async () => {
    let openWhenRecorded: boolean | null = null;
    begin.mockImplementation(async () => {
      openWhenRecorded = groupHistoryOpen();
    });
    await beginGroupHistoryRemoval();
    expect(openWhenRecorded).toBe(false);
  });

  it("a_record_that_cannot_be_written_still_closes_the_history_and_says_so", async () => {
    begin.mockRejectedValue(new Error("the disk is full"));
    await expect(beginGroupHistoryRemoval()).rejects.toThrow("the disk is full");
    expect(groupHistoryOpen()).toBe(false);
  });

  it("a_build_with_no_sealed_store_has_nothing_to_record", async () => {
    begin.mockRejectedValue(noStore("historyRemovalBegin"));
    await expect(beginGroupHistoryRemoval()).resolves.toBeUndefined();
    expect(groupHistoryOpen()).toBe(false);
  });

  it("no_relay_read_and_no_seal_while_closed", async () => {
    await beginGroupHistoryRemoval();
    drain.mockResolvedValue([msg("rx1", "arrived after sign-out began", 10)]);
    await reloadMessages(G1);
    await flush();
    expect(drain).not.toHaveBeenCalled();
    expect(append).not.toHaveBeenCalled();
    expect(groupsSlice.get().history[G1] ?? []).toEqual([]);
  });

  it("a_relay_read_already_on_its_way_seals_nothing_after_sign_out_began", async () => {
    let deliver: (m: GroupMessage[]) => void = () => {};
    drain.mockImplementation(() => new Promise<GroupMessage[]>((r) => (deliver = r)));
    const reading = reloadMessages(G1);
    await flush();
    expect(drain).toHaveBeenCalledTimes(1);
    await beginGroupHistoryRemoval();
    deliver([msg("rx1", "landed during sign-out", 10)]);
    await reading;
    await flush();
    expect(append).not.toHaveBeenCalled();
    expect(groupsSlice.get().history[G1] ?? []).toEqual([]);
    expect(groupsSlice.get().messages).toEqual([]);
  });

  it("selecting_a_group_while_closed_reads_no_history_and_no_relay", async () => {
    await beginGroupHistoryRemoval();
    await selectGroup(G1);
    await flush();
    expect(groupsSlice.get().selectedId).toBe(G1);
    expect(drain).not.toHaveBeenCalled();
    expect(load).not.toHaveBeenCalled();
    expect(append).not.toHaveBeenCalled();
    expect(groupsSlice.get().messages).toEqual([]);
  });

  it("nothing_is_sent_or_sealed_while_closed", async () => {
    await beginGroupHistoryRemoval();
    await sendMessageTo(G1, "typed during sign-out").catch(() => {});
    await flush();
    expect(send).not.toHaveBeenCalled();
    expect(append).not.toHaveBeenCalled();
    expect(groupsSlice.get().error).toMatch(/closed/i);
    expect(groupsSlice.get().sending).toBe(false);
  });

  it("a_sign_out_that_did_not_end_the_session_opens_the_history_again", async () => {
    await beginGroupHistoryRemoval();
    await cancelGroupHistoryRemoval();
    expect(cancel).toHaveBeenCalledTimes(1);
    // Second review round: calling the removal off does not open the slice by itself; the member's
    // claim does, so the slice and the store agree.
    expect(groupHistoryOpen()).toBe(false);
    await claimGroupHistory("sub-a");
    expect(groupHistoryOpen()).toBe(true);
    drain.mockResolvedValue([msg("rx1", "back to normal", 10)]);
    await reloadMessages(G1);
    await flush();
    expect(append).toHaveBeenCalledTimes(1);
  });

  it("a_record_that_cannot_be_called_off_keeps_the_history_closed", async () => {
    await beginGroupHistoryRemoval();
    cancel.mockRejectedValue(new Error("the record could not be removed"));
    await expect(cancelGroupHistoryRemoval()).rejects.toThrow("could not be removed");
    expect(groupHistoryOpen()).toBe(false);
  });
});

describe("L4-WP08g: a member claims the history at sign-in", () => {
  it("the_same_member_keeps_what_is_there_and_the_open_group_loads", async () => {
    await beginGroupHistoryRemoval();
    await selectGroup(G1);
    load.mockResolvedValue({ messages: [row("s1", "kept from before", 5)], more: false });
    await expect(claimGroupHistory("sub-a")).resolves.toBe("kept");
    expect(claim).toHaveBeenCalledWith("sub-a");
    expect(groupHistoryOpen()).toBe(true);
    await flush();
    await flush();
    expect(load).toHaveBeenCalled();
    expect(groupsSlice.get().messages.map((m) => m.body)).toEqual(["kept from before"]);
  });

  it("the_history_stays_closed_while_the_claim_is_being_answered", async () => {
    let answer: (c: "kept") => void = () => {};
    claim.mockImplementation(() => new Promise<"kept">((r) => (answer = r)));
    const claiming = claimGroupHistory("sub-b");
    await flush();
    expect(groupHistoryOpen()).toBe(false);
    await reloadMessages(G1);
    expect(drain).not.toHaveBeenCalled();
    answer("kept");
    await claiming;
    expect(groupHistoryOpen()).toBe(true);
  });

  it("a_different_member_starts_with_nothing_from_the_previous_member", async () => {
    drain.mockResolvedValue([msg("rx1", "member A read this", 10)]);
    await selectGroup(G1);
    await flush();
    expect(groupsSlice.get().messages.length).toBe(1);
    localStorage.setItem(HISTORY_KEY, JSON.stringify({ [G1]: [msg("old", "an earlier plain copy", 1)] }));
    drain.mockResolvedValue([]);
    claim.mockResolvedValue("removed_other_member");
    await expect(claimGroupHistory("sub-b")).resolves.toBe("removed_other_member");
    await flush();
    expect(groupsSlice.get().history[G1] ?? []).toEqual([]);
    expect(groupsSlice.get().messages).toEqual([]);
    expect(localStorage.getItem(HISTORY_KEY)).toBeNull();
    expect(groupHistoryOpen()).toBe(true);
  });

  it("a_removal_owed_from_the_last_sign_out_is_finished_by_the_claim", async () => {
    claim.mockResolvedValue("removed_owed");
    await expect(claimGroupHistory("sub-a")).resolves.toBe("removed_owed");
    expect(groupsSlice.get().history).toEqual({});
    expect(groupHistoryOpen()).toBe(true);
  });

  it("a_claim_that_fails_leaves_the_history_closed", async () => {
    claim.mockRejectedValue(new Error("the keychain is locked"));
    await expect(claimGroupHistory("sub-b")).rejects.toThrow("the keychain is locked");
    expect(groupHistoryOpen()).toBe(false);
    await reloadMessages(G1);
    expect(drain).not.toHaveBeenCalled();
    expect(groupsSlice.get().history).toEqual({});
  });

  it("only_the_last_of_two_claims_decides", async () => {
    let first: (c: "kept") => void = () => {};
    claim.mockImplementationOnce(() => new Promise<"kept">((r) => (first = r)));
    claim.mockRejectedValueOnce(new Error("the keychain is locked"));
    const a = claimGroupHistory("sub-a");
    await flush();
    await expect(claimGroupHistory("sub-b")).rejects.toThrow();
    first("kept");
    await a;
    expect(groupHistoryOpen()).toBe(false);
  });

  it("a_build_with_no_sealed_store_opens_for_the_session", async () => {
    await beginGroupHistoryRemoval();
    claim.mockRejectedValue(noStore("historyClaim"));
    await expect(claimGroupHistory("sub-a")).resolves.toBe("kept");
    expect(groupHistoryOpen()).toBe(true);
  });
});

describe("L4-WP08g, second review round", () => {
  it("calling_a_removal_off_never_opens_the_slice_while_the_store_still_owes_one", async () => {
    await beginGroupHistoryRemoval();
    await cancelGroupHistoryRemoval();
    // The store answers the claim: a removal owed since an earlier sign-out could not be finished.
    claim.mockRejectedValue(new Error("group history on this device is waiting to be removed"));
    await expect(claimGroupHistory("sub-a")).rejects.toThrow("waiting to be removed");
    expect(groupHistoryOpen()).toBe(false);
    drain.mockResolvedValue([msg("rx1", "must stay on the relay", 10)]);
    await reloadMessages(G1);
    expect(drain).not.toHaveBeenCalled();
    expect(append).not.toHaveBeenCalled();
  });

  it("the_group_list_reads_no_sealed_history_while_closed_and_leaves_no_note", async () => {
    vi.spyOn(bridge.groups, "list").mockResolvedValue([GROUP]);
    load.mockRejectedValue(new Error("group history on this device is closed until a member is signed in"));
    await beginGroupHistoryRemoval();
    await refreshGroups();
    await flush();
    expect(load).not.toHaveBeenCalled();
    expect(groupsSlice.get().historyNote).toBeNull();
  });
});

describe("L4-WP08g: a removal that is owed is finished at the next start", () => {
  it("settling_says_whether_one_was_owed", async () => {
    const settle = vi.spyOn(bridge.conversations, "historyRemovalSettle").mockResolvedValue(true);
    await expect(settleGroupHistoryRemoval()).resolves.toBe(true);
    settle.mockResolvedValue(false);
    await expect(settleGroupHistoryRemoval()).resolves.toBe(false);
  });

  it("a_removal_that_still_fails_is_said_to_the_caller", async () => {
    vi.spyOn(bridge.conversations, "historyRemovalSettle").mockRejectedValue(new Error("the keychain is locked"));
    await expect(settleGroupHistoryRemoval()).rejects.toThrow("the keychain is locked");
  });

  it("a_build_with_no_sealed_store_owes_nothing", async () => {
    vi.spyOn(bridge.conversations, "historyRemovalSettle").mockRejectedValue(noStore("historyRemovalSettle"));
    await expect(settleGroupHistoryRemoval()).resolves.toBe(false);
  });
});

it("UI-01: signing out invalidates even a successful claim still in flight", async () => {
  let finish!: (result: "kept") => void;
  claim.mockImplementationOnce(() => new Promise<"kept">(resolve => { finish = resolve; }));
  const opening = claimGroupHistory("sub-a");
  await beginGroupHistoryRemoval();
  finish("kept");
  await opening;
  expect(groupHistoryOpen()).toBe(false);
  await reloadMessages(G1);
  expect(drain).not.toHaveBeenCalled();
});
