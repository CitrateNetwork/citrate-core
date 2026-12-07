// L3-WP08b (lead decisions a and b, run 4; the L3 half of L4-WP08e):
//   - sign-out clears the group thread held in memory BEFORE the session ends, so nothing held
//     there is handed to link ingest afterwards (Rust also refuses link ingest while signed out);
//   - when the last sign-out could not erase the group identity link files, the next sign-in shows
//     it: a toast and an inbox item that stays; no notice, nothing shown; a failed read never
//     blocks sign-in.
// Data sources (Rule 7): bridge.auth (spied), bridge.conversations.commsLinkErase /
// commsLinkEraseNotice (spied; the tauri impl invokes comms_link_erase / comms_link_erase_notice).
import { beforeEach, describe, expect, it, vi } from "vitest";

const order: string[] = [];
// How many messages the groups thread holds at each bridge call (set once the slice is imported).
const held = vi.hoisted(() => ({ count: () => -1 }));
const noticeMock = vi.fn(async (): Promise<string | null> => null);
vi.mock("wagmi", async (orig) => ({
  ...(await orig<typeof import("wagmi")>()),
  useBlock: () => ({ data: undefined }),
}));
vi.mock("../../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: {
      status: async () => ({ signedIn: false }),
      login: async () => ({ signedIn: true, sub: "s", tier: "free", org: null, role: null, kycStatus: null, walletAddr: null, expiresAt: null, email: "member@example.invalid" }),
      userinfo: async () => {
        throw new Error("auth: not signed in");
      },
      logout: async () => {
        order.push(`logout:${held.count()}`);
      },
    },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
    conversations: {
      commsLinkErase: async () => {
        order.push(`erase:${held.count()}`);
      },
      commsLinkEraseNotice: () => noticeMock(),
    },
  },
}));

import { store } from "../store";
import { groupsSlice } from "../slices/groups";
import { inboxItems, inboxSlice } from "../../notify/inboxSlice";
import type { GroupMessage } from "../../bridge/domains";

const G = "d4".repeat(32);
const DANA = "0x2222222222222222222222222222222222222222";
const linkMsg: GroupMessage = { id: "m1", groupId: G, sender: DANA, body: "\u0001clink1:{}", ts: 1 };
held.count = () => groupsSlice.get().messages.length;
const NOTICE = "When you last signed out, this device could not erase the group identity links it had verified. Sign out again to retry, or remove this app's local data.";

beforeEach(() => {
  order.length = 0;
  noticeMock.mockReset();
  noticeMock.mockResolvedValue(null);
  inboxSlice.set({ items: [], readIds: [] });
  store.setState({ toast: null });
});

describe("L3-WP08b: sign-out and the group identity links", () => {
  it("sign_out_clears_the_held_thread_before_the_session_ends", async () => {
    groupsSlice.set({ selectedId: G, messages: [linkMsg], history: { [G]: [linkMsg] }, historyLoaded: { [G]: true } });
    store.setState({ signedIn: true });
    await store.authLogout();
    expect(groupsSlice.get().messages).toEqual([]);
    expect(groupsSlice.get().history).toEqual({});
    // Cleared before the session ends, and the link files are erased after it.
    expect(order).toEqual(["logout:0", "erase:0"]);
  });

  it("the_next_sign_in_shows_a_failed_erase_once_as_a_toast_and_an_inbox_item", async () => {
    noticeMock.mockResolvedValueOnce(NOTICE);
    await store.authLogin();
    expect(store.state.signedIn).toBe(true);
    expect(store.state.toast).toBe(NOTICE);
    const items = inboxItems().filter((i) => i.id.startsWith("node:link-erase-failed:"));
    expect(items).toHaveLength(1);
    expect(items[0].detail).toBe(NOTICE);
    expect(items[0].route).toBe("groups/chat");
    expect(noticeMock).toHaveBeenCalledTimes(1);
  });

  it("no_notice_shows_nothing_and_a_failed_read_never_blocks_sign_in", async () => {
    await store.authLogin();
    expect(store.state.toast).toBeNull();
    noticeMock.mockRejectedValueOnce(new Error("no app data folder"));
    await store.authLogin();
    expect(store.state.signedIn).toBe(true);
    expect(inboxItems().filter((i) => i.id.startsWith("node:link-erase-failed:"))).toHaveLength(0);
  });
});
