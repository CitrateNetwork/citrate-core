import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { bridge } from "../../bridge";
import type { Group } from "../../bridge/domains";
import { endSession } from "../actions/l3/auth";
import { Store } from "../store";

const group = (id: string): Group => ({ id, kind: "channel", name: id, owner: "", members: [] });
let store: Store;
beforeEach(() => {
  store = new Store();
  store.setState({ signedIn: true, authSub: "member-a" });
  vi.spyOn(store, "save").mockImplementation(() => {});
  vi.spyOn(bridge.groups, "list").mockResolvedValue([group("beta")]);
  vi.spyOn(bridge.groups, "roster").mockImplementation(async id => [
    { address: "self", role: "member" }, { address: id, role: "guest" },
  ]);
  vi.spyOn(bridge.groups, "selfAddress").mockResolvedValue("self");
  vi.spyOn(bridge.social, "resolve").mockResolvedValue([]);
});
afterEach(() => vi.restoreAllMocks());

it("UI-01: expiry clears the directory and a previous read cannot block or overwrite the next member", async () => {
  const list = vi.mocked(bridge.groups.list);
  await store.refreshPeople();
  expect(store.state.people).toHaveLength(1);
  let finish!: (rows: Group[]) => void;
  list.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  const pending = store.refreshPeople();
  endSession(store, "notUnlocked");
  expect(store.state.people).toEqual([]);
  expect(store.state.myGroups).toEqual([]);
  store.setState({ signedIn: true, authSub: "member-b" });
  await store.refreshPeople();
  expect(store.state.people.map(p => p.address)).toEqual(["beta"]);
  finish([group("alpha")]);
  await pending;
  expect(store.state.myGroups.map(g => g.id)).toEqual(["beta"]);
  expect(bridge.groups.roster).not.toHaveBeenCalledWith("alpha");
});

it("UI-01: a join while the directory is loading schedules exactly one new roster read", async () => {
  let finish!: (rows: Group[]) => void;
  const list = vi.mocked(bridge.groups.list);
  list.mockReturnValueOnce(new Promise(resolve => { finish = resolve; }));
  const pending = store.refreshPeople();
  void store.refreshPeople();
  void store.refreshPeople();
  expect(list).toHaveBeenCalledOnce();
  finish([group("alpha")]);
  await pending;
  await vi.waitFor(() => expect(store.state.myGroups.map(g => g.id)).toEqual(["beta"]));
  expect(list).toHaveBeenCalledTimes(2);
});
