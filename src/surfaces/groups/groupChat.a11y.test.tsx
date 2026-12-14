// L4-WP21 (part a, G-UX gux-a11y): accessibility of the Groups thread on main. axe-core (WCAG 2.0
// to 2.2 A + AA and best practice; contrast is checked against the register tokens elsewhere) over
// no groups, a joined group's thread with a reply fold open, a group answer from Hermes, and a
// read-only member. Plus the copy rule: no projected earnings or dollar amounts on these screens.
//
// Data source (Rule 7): the groups slice as the comms daemon fills it (list, roster, messages);
// bridge reads are spied, never invented in production.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { GroupChat } from "./GroupChat";
import { encodeHermes, encodeReply, messageRef } from "./groupEnvelope";
import type { RoundsToday } from "./RoundCards";
import { bridge } from "../../bridge";
import { freshState, type AppState } from "../../shell/state";
import { groupsSlice } from "../../shell/slices/groups";
import type { Store } from "../../shell/store";
import type { Group, GroupMember, GroupMessage } from "../../bridge/domains";
import { axeFindings, cleanupMounted, mount } from "../../a11y/axeHarness";

vi.mock("../../privacy/disclosureScan", () => ({
  SCAN_NEEDS_DESKTOP: "the private-information check runs only in the desktop app",
  scanForDisclosure: (t: string) => Promise.resolve({ scanner: "citrate-pii-scan/1", passed: true, found: [], redacted: t, coverage: "Checked." }),
}));

const ME = "0x1111111111111111111111111111111111111111";
const DANA = "0x2222222222222222222222222222222222222222";
const ROSTER: GroupMember[] = [
  { address: DANA, role: "owner" },
  { address: ME, role: "admin" },
];
const GROUP: Group = { id: "g-a11y", name: "Orchard Lab", owner: DANA, kind: "forum", members: ROSTER };
const TODAY: RoundsToday = { kind: "not-live", detail: "Both ledgers are deployed, no rounds." };
const PARENT = "Could we run a round this week?";

const store = (): Store =>
  ({
    toast: vi.fn(),
    go: vi.fn(),
    identity: () => ({ wallet: "", name: "Me" }),
    refreshPeople: async () => {},
    requestSig: vi.fn(),
    canJoinNow: () => true,
    openInviteLink: () => {},
    clearInviteLink: () => {},
  }) as unknown as Store;
const state = (over: Partial<AppState> = {}): AppState => ({ ...freshState("p1"), commsAddr: ME, ...over });

function seed(messages: GroupMessage[] = [], roster: GroupMember[] = ROSTER, groups: Group[] = [GROUP]) {
  vi.spyOn(bridge.groups, "list").mockResolvedValue(groups);
  vi.spyOn(bridge.groups, "roster").mockResolvedValue(roster);
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  groupsSlice.set({ groups, selectedId: groups[0]?.id ?? null, roster, messages, history: groups[0] ? { [groups[0].id]: messages } : {}, names: {}, error: null, sending: false });
}

const THREAD: GroupMessage[] = [
  { id: "1", groupId: GROUP.id, sender: DANA, body: PARENT, ts: 1 },
  { id: "2", groupId: GROUP.id, sender: ME, body: encodeReply(messageRef(GROUP.id, DANA, PARENT), "Mine is on battery most nights."), ts: 2 },
  { id: "3", groupId: GROUP.id, sender: DANA, body: "Notes: https://citrate.ai/docs/rounds", ts: 3 },
];

beforeEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  vi.spyOn(bridge.groups, "selfAddress").mockResolvedValue(ME);
  vi.spyOn(bridge.social, "resolve").mockResolvedValue([]);
  vi.spyOn(bridge.cluster, "devices").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.cluster, "status").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.invites, "myRequests").mockResolvedValue([]);
  vi.spyOn(bridge.invites, "requests").mockResolvedValue([]);
  vi.spyOn(bridge.contracts, "codeSize").mockResolvedValue(100);
});
afterEach(() => {
  cleanupMounted();
  groupsSlice.set({ groups: [], selectedId: null, roster: [], messages: [], history: {}, names: {}, error: null });
});

async function render(over: Partial<AppState> = {}) {
  const m = mount(<GroupChat store={store()} s={state(over)} view="groups" rounds={TODAY} />);
  await act(async () => {
    await Promise.resolve();
  });
  return m;
}
const button = (host: HTMLElement, text: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === text) as HTMLButtonElement | undefined;

// Earnings or money promises never appear on the group screens (copy rule, lane close).
const MONEY = /\$\s?\d|\bUSD\b|\bearn(s|ings)?\b|\bprojected\b|\bAPY\b|\bprofit/i;

describe("L4-WP21a: Groups thread accessibility", () => {
  it("no_groups_has_no_axe_violations", async () => {
    seed([], ROSTER, []);
    const m = await render();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("thread_with_an_open_reply_fold_has_no_axe_violations", async () => {
    seed(THREAD);
    const m = await render();
    const toggle = button(m.host, "1 reply")!;
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await act(async () => toggle.click());
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(m.host.textContent).toContain("Mine is on battery most nights.");
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("a_group_answer_from_hermes_with_a_round_draft_has_no_axe_violations", async () => {
    const ask = `@Hermes ${PARENT}`;
    seed([
      { id: "1", groupId: GROUP.id, sender: DANA, body: ask, ts: 1 },
      { id: "2", groupId: GROUP.id, sender: DANA, body: encodeHermes({ to: messageRef(GROUP.id, DANA, ask), text: "Two members are free on Thursday.", read: ["Group roster and roles"], draft: { title: "tune the support model", budgetSalt: 600, rateSalt: 1.5, workers: 8, deadline: "2026-11-22" } }), ts: 2 },
    ]);
    const m = await render();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("a_read_only_member_has_no_axe_violations", async () => {
    seed(THREAD, [
      { address: DANA, role: "owner" },
      { address: ME, role: "guest" },
    ]);
    const m = await render();
    expect(await axeFindings(m.host)).toEqual([]);
  });

  it("no_projected_earnings_or_usd_copy", async () => {
    seed(THREAD);
    const m = await render();
    await act(async () => button(m.host, "1 reply")!.click());
    expect(m.host.textContent ?? "").not.toMatch(MONEY);
    seed([], ROSTER, []);
    const empty = await render();
    expect(empty.host.textContent ?? "").not.toMatch(MONEY);
  });
});
