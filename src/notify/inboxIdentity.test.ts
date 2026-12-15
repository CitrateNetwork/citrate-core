// L3-WP15: Inbox previews and read IDs cannot cross authenticated accounts.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { bridge } from "../bridge";
import { applyAuthStatus } from "../shell/actions/l3/auth";
import { store } from "../shell/store";
import { groupsSlice, refreshGroups, reloadMessages } from "../shell/slices/groups";
import type { Group, GroupMessage } from "../bridge/domains";
import { inboxItems, inboxSlice, markRead, pushItems } from "./inboxSlice";
import type { InboxItem } from "./types";
import { mentionsSource } from "./sources/mentions";
import { emitGroupActivity, setGroupActivityIdentity, resetGroupActivity } from "../surfaces/groups/groupActivity";

const item: InboxItem = {
  id: "mentions:g:r", kind: "mention", title: "Mentioned you in a group", detail: "private text",
  at: 100, route: "groups/chat", sourceId: "mentions", sticky: false, read: false,
};
const claim = (sub: string) => ({ signedIn: true, sub, email: `${sub}@example.test`, tier: null, org: null, role: null, kycStatus: null });

beforeEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  inboxSlice.set({ items: [], readIds: [], identityScope: null });
  store.setState({ signedIn: false, authSub: null, authEmail: null });
});

describe("Inbox identity isolation", () => {
  it("clears previews and read IDs after successful logout", async () => {
    applyAuthStatus(store, claim("A"));
    pushItems("mentions", [item]);
    markRead(item.id);
    vi.spyOn(bridge.auth, "logout").mockResolvedValue(undefined);
    await store.authLogout();
    expect(inboxItems()).toEqual([]);
    expect(inboxSlice.get().readIds).toEqual([]);
    expect(inboxSlice.get().identityScope).toBeNull();
  });

  it("clears A's previews and read IDs on direct A to B claim transition", () => {
    applyAuthStatus(store, claim("A"));
    pushItems("mentions", [item]);
    markRead(item.id);
    applyAuthStatus(store, claim("B"));
    expect(inboxItems()).toEqual([]);
    expect(inboxSlice.get().readIds).toEqual([]);
    expect(inboxSlice.get().identityScope).toBe("sub:B");
  });

  it("does not deliver an A group event delayed past the A to B switch", () => {
    applyAuthStatus(store, claim("A"));
    const me = "0x1111111111111111111111111111111111111111";
    const other = "0x2222222222222222222222222222222222222222";
    setGroupActivityIdentity({ me, names: ["Larry"] });
    resetGroupActivity();
    const stop = mentionsSource.start((items) => pushItems("mentions", items));
    try {
      applyAuthStatus(store, claim("B"));
      emitGroupActivity("a1".repeat(32), [{ id: "late", groupId: "a1".repeat(32), sender: other, body: "@Larry A-only detail", ts: 21 }], [], me);
      expect(inboxItems()).toEqual([]);
    } finally {
      stop();
    }
  });

  it("discards a daemon drain begun under A after B becomes active", async () => {
    applyAuthStatus(store, claim("A"));
    // L3-WP08c: group history opens for A once A's claim is answered; the drain begins after that.
    await new Promise((r) => setTimeout(r, 0));
    const groupId = "a1".repeat(32);
    const me = "0x1111111111111111111111111111111111111111";
    const other = "0x2222222222222222222222222222222222222222";
    setGroupActivityIdentity({ me, names: ["Larry"] });
    groupsSlice.set({ selectedId: groupId, history: {}, messages: [], historyLoaded: { [groupId]: true } });
    let deliver!: (messages: GroupMessage[]) => void;
    vi.spyOn(bridge.groups, "messages").mockImplementation(() => new Promise((resolve) => { deliver = resolve; }));
    const pending = reloadMessages(groupId);
    applyAuthStatus(store, claim("B"));
    setGroupActivityIdentity({ me: "0x3333333333333333333333333333333333333333", names: ["Bea"] });
    deliver([{ id: "late", groupId, sender: other, body: "@Larry A-only detail", ts: 22 }]);
    await pending;
    expect(inboxItems()).toEqual([]);
    expect(groupsSlice.get().history[groupId]).toBeUndefined();
  });

  it("discards an A group-list response after B becomes active", async () => {
    applyAuthStatus(store, claim("A"));
    let deliver!: (groups: Group[]) => void;
    vi.spyOn(bridge.groups, "list").mockImplementation(() => new Promise((resolve) => { deliver = resolve; }));
    const pending = refreshGroups();
    applyAuthStatus(store, claim("B"));
    deliver([{ id: "a1".repeat(32), name: "A-only group", owner: "0x1", kind: "forum", members: [] }]);
    await pending;
    expect(groupsSlice.get().groups).toEqual([]);
    expect(groupsSlice.get().history).toEqual({});
  });

  it("does not persist an email when the authority omits a subject", () => {
    applyAuthStatus(store, { ...claim("A"), sub: null, email: "private@example.test" });
    expect(inboxSlice.get().identityScope).toBeNull();
    expect(localStorage.getItem("citrate-core.v60.l3.inbox")).not.toContain("private@example.test");
  });

  it("keeps B's read IDs only when the saved scope matches B on restart", async () => {
    applyAuthStatus(store, claim("B"));
    pushItems("mentions", [item]);
    markRead(item.id);
    expect(JSON.parse(localStorage.getItem("citrate-core.v60.l3.inbox") ?? "null")).toMatchObject({ identityScope: "sub:B", readIds: [item.id] });
    applyAuthStatus(store, claim("B"));
    expect(inboxSlice.get().readIds).toEqual([item.id]);
    inboxSlice.set({ identityScope: "sub:A", readIds: [item.id] });
    applyAuthStatus(store, claim("B"));
    expect(inboxSlice.get().readIds).toEqual([]);
  });
});
