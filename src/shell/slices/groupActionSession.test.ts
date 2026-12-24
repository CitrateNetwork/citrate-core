// Actions started under one member cannot drive the next member's selection,
// mailbox, roster or status, even when both members open the same group.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { bridge } from "../../bridge";
import type { Group, GroupMember, GroupMessage } from "../../bridge/domains";
import { invalidateGroupActivitySession } from "../../surfaces/groups/groupActivity";
import {
  addMemberToGroup, assignRole, clearGroupSessionView, createGroup, groupsSlice,
  joinGroup, offboardMember, pollSelectedGroup, refreshGroups, reloadMessages, selectGroup,
} from "./groups";

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: Error) => void;
  const promise = new Promise<T>((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
}
const group: Group = { id: "g", kind: "channel", name: "Lab", members: [], owner: "" };
const newer: GroupMember[] = [{ address: "current", role: "member" }];
const previous: GroupMember[] = [{ address: "previous", role: "admin" }];
function switchAccount() {
  invalidateGroupActivitySession();
  clearGroupSessionView();
  groupsSlice.set({ selectedId: group.id, groups: [group], roster: newer, busyMember: "current", error: "current" });
}

beforeEach(() => {
  clearGroupSessionView();
  groupsSlice.set({ selectedId: group.id, groups: [group], legacyImport: "done" });
  vi.spyOn(bridge.groups, "list").mockResolvedValue([group]);
  vi.spyOn(bridge.groups, "roster").mockResolvedValue(newer);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  vi.spyOn(bridge.conversations, "historyLoad").mockResolvedValue({ messages: [], more: false });
  vi.spyOn(bridge.conversations, "historyAppend").mockResolvedValue(undefined);
});
afterEach(() => {
  vi.restoreAllMocks();
  clearGroupSessionView();
});

it.each(["create", "join"])("a switch during the %s refresh cannot navigate or drain", async kind => {
  const list = deferred<Group[]>();
  vi.mocked(bridge.groups.list).mockReturnValueOnce(list.promise);
  vi.spyOn(bridge.groups, "create").mockResolvedValue({ ...group, id: "old" });
  vi.spyOn(bridge.groups, "join").mockResolvedValue();
  const pending = kind === "create" ? createGroup("channel", "Old") : joinGroup("old");
  await Promise.resolve();
  expect(bridge.groups.list).toHaveBeenCalledOnce();
  switchAccount();
  list.resolve([{ ...group, id: "old" }]);
  await pending;
  expect(groupsSlice.get()).toMatchObject({ selectedId: "g", roster: newer, error: "current", groups: [group] });
  expect(bridge.groups.roster).not.toHaveBeenCalled();
  expect(bridge.groups.messages).not.toHaveBeenCalled();
});

it("a late join does not even request the next account's group list", async () => {
  const join = deferred<void>();
  vi.spyOn(bridge.groups, "join").mockReturnValueOnce(join.promise);
  const pending = joinGroup("old");
  switchAccount();
  join.resolve();
  await pending;
  expect(bridge.groups.list).not.toHaveBeenCalled();
});

it("an active create still opens its group and reports success", async () => {
  vi.spyOn(bridge.groups, "create").mockResolvedValue(group);
  expect(await createGroup("channel", "Lab")).toBe(true);
  expect(groupsSlice.get()).toMatchObject({ creating: false, selectedId: "g", roster: newer });
  expect(bridge.groups.messages).toHaveBeenCalledWith("g");
});

it("UI-01: an empty visible drain can change a role, without repeatedly replacing a stable roster", async () => {
  groupsSlice.set({ roster: previous });
  expect(await pollSelectedGroup("g")).toBe(true);
  expect(vi.mocked(bridge.groups.messages).mock.invocationCallOrder[0])
    .toBeLessThan(vi.mocked(bridge.groups.roster).mock.invocationCallOrder[0]);
  expect(groupsSlice.get().roster).toEqual(newer);
  expect(await pollSelectedGroup("g")).toBe(false);
});

it("UI-01: a delayed role poll cannot carry an old admin role across members", async () => {
  const roster = deferred<GroupMember[]>();
  vi.mocked(bridge.groups.roster).mockReturnValueOnce(roster.promise);
  const pending = pollSelectedGroup("g");
  await vi.waitFor(() => expect(bridge.groups.roster).toHaveBeenCalledOnce());
  switchAccount();
  roster.resolve(previous);
  expect(await pending).toBe(false);
  expect(groupsSlice.get().roster).toEqual(newer);
});

it("a newer group list wins even within a session", async () => {
  const first = deferred<Group[]>();
  vi.mocked(bridge.groups.list).mockReturnValueOnce(first.promise);
  const pending = refreshGroups();
  await refreshGroups();
  first.resolve([]);
  await pending;
  expect(groupsSlice.get().groups).toEqual([group]);
});

it.each(["role", "add", "offboard"])("a delayed %s roster cannot replace another member's same-group roster", async action => {
  const roster = deferred<GroupMember[]>();
  vi.mocked(bridge.groups.roster).mockReturnValueOnce(roster.promise);
  vi.spyOn(bridge.groups, "assignRole").mockResolvedValue();
  vi.spyOn(bridge.groups, "offboard").mockResolvedValue();
  vi.spyOn(bridge.groups, "addMember").mockResolvedValue();
  const pending = action === "role" ? assignRole("g", "old", "admin")
    : action === "add" ? addMemberToGroup("g", "old") : offboardMember("g", "old");
  await Promise.resolve();
  expect(bridge.groups.roster).toHaveBeenCalledOnce();
  switchAccount();
  roster.resolve(previous);
  await pending;
  expect(groupsSlice.get()).toMatchObject({ roster: newer, busyMember: "current", error: "current" });
});

it.each(["success", "failure"])("late offboard %s cannot clear a newer operation or start a reload", async result => {
  const offboard = deferred<void>();
  vi.spyOn(bridge.groups, "offboard").mockReturnValueOnce(offboard.promise);
  const pending = offboardMember("g", "old");
  expect(bridge.groups.offboard).toHaveBeenCalledWith("g", "old");
  switchAccount();
  if (result === "success") offboard.resolve();
  else offboard.reject(new Error("old error"));
  await pending;
  expect(groupsSlice.get()).toMatchObject({ roster: newer, busyMember: "current", error: "current" });
  expect(bridge.groups.roster).not.toHaveBeenCalled();
});

it("reselecting a group cannot restore its older roster or lose a live session's drain", async () => {
  const older = deferred<GroupMember[]>();
  const drain = deferred<GroupMessage[]>();
  vi.mocked(bridge.groups.roster).mockReturnValueOnce(older.promise);
  vi.mocked(bridge.groups.messages).mockReturnValueOnce(drain.promise);
  const first = selectGroup("g");
  await selectGroup("other");
  await selectGroup("g");
  older.resolve(previous);
  drain.resolve([{ id: "m", groupId: "g", body: "received", sender: "them", ts: 1 }]);
  await first;
  expect(groupsSlice.get().roster).toEqual(newer);
  expect(groupsSlice.get().messages.map(m => m.body)).toEqual(["received"]);
  expect(bridge.conversations.historyAppend).toHaveBeenCalledOnce();
});

it("stale drain and append errors cannot appear under the next member", async () => {
  const append = deferred<void>();
  const drain = deferred<GroupMessage[]>();
  vi.mocked(bridge.conversations.historyAppend).mockReturnValueOnce(append.promise);
  vi.mocked(bridge.groups.messages).mockResolvedValueOnce([{ id: "m", groupId: "g", sender: "them", body: "hello", ts: 1 }])
    .mockReturnValueOnce(drain.promise);
  await reloadMessages("g");
  const pending = reloadMessages("g");
  switchAccount();
  append.reject(new Error("previous history"));
  drain.reject(new Error("previous drain"));
  await pending;
  expect(groupsSlice.get()).toMatchObject({ historyNote: null, error: "current", history: {} });
});

it.each(["select", "poll"])("a consumed %s still reaches the same member's history across temporary expiry", async kind => {
  const { store } = await import("../store");
  const { applyAuthStatus, endSession } = await import("../actions/l3/auth");
  const claim = { signedIn: true, sub: "returning-" + kind, tier: null, org: null, role: null, kycStatus: null };
  vi.spyOn(bridge.conversations, "historyClaim").mockResolvedValue("kept");
  applyAuthStatus(store, claim);
  await new Promise(resolve => setTimeout(resolve, 0));
  const drain = deferred<GroupMessage[]>();
  vi.mocked(bridge.groups.messages).mockReturnValueOnce(drain.promise);
  const pending = kind === "poll" ? reloadMessages("g") : selectGroup("g");
  expect(bridge.groups.messages).toHaveBeenCalledWith("g");
  endSession(store, "notUnlocked");
  applyAuthStatus(store, claim);
  drain.resolve([{ id: "keep", groupId: "g", body: "already consumed", sender: "them", ts: 2 }]);
  await pending;
  expect(groupsSlice.get().history.g.map(m => m.id)).toEqual(["keep"]);
  expect(bridge.conversations.historyAppend).toHaveBeenCalledOnce();
  expect(groupsSlice.get().roster).toEqual([]);
});

it("a consumed selection never enters a different member's history", async () => {
  const drain = deferred<GroupMessage[]>();
  vi.mocked(bridge.groups.messages).mockReturnValueOnce(drain.promise);
  const pending = selectGroup("g");
  switchAccount();
  drain.resolve([{ id: "old", groupId: "g", body: "private", sender: "them", ts: 3 }]);
  await pending;
  expect(groupsSlice.get().history).toEqual({});
  expect(bridge.conversations.historyAppend).not.toHaveBeenCalled();
});
