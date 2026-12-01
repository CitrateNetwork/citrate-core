// 0.6.0 L3-WP12: the five People navigator honesty cases (peopleNavigatorHonesty.test.tsx, CONNECT-S4),
// ported to Groups › Members when the unrouted People surface was deleted. Members is where a
// member now sees a group's roles: each case keeps its rule (the real role from the live roster,
// manage actions only for a group you manage, never a fabricated role before the roster loads, an
// honest empty state, a one-click way back to the group), checked here against GroupMembers.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { GroupMembers } from "./GroupMembers";
import { roleWord } from "./memberRoles";
import { bridge } from "../../bridge";
import { freshState, type AppState } from "../../shell/state";
import { groupsSlice } from "../../shell/slices/groups";
import type { Store } from "../../shell/store";
import type { Group, GroupMember } from "../../bridge/domains";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ME = "0x1111111111111111111111111111111111111111";
const ANA = "0x2222222222222222222222222222222222222222";
const BEA = "0x3333333333333333333333333333333333333333";
const ROSTER: GroupMember[] = [
  { address: ME, role: "owner" },
  { address: ANA, role: "member" },
];
const GROUP: Group = { id: "g-honesty", name: "Design", owner: ME, kind: "channel", members: ROSTER };

let host: HTMLDivElement;
let root: Root;
const go = vi.fn();

const store = (): Store =>
  ({ toast: () => {}, go, identity: () => ({ wallet: "", name: "Me" }), refreshPeople: async () => {}, requestSig: async () => "approved" }) as unknown as Store;
const state = (over: Partial<AppState> = {}): AppState => ({ ...freshState("p1"), commsAddr: ME, ...over });

function seat(groups: Group[], roster: GroupMember[]) {
  vi.spyOn(bridge.groups, "list").mockResolvedValue(groups);
  vi.spyOn(bridge.groups, "roster").mockResolvedValue(roster);
  groupsSlice.set({ groups, selectedId: groups[0]?.id ?? null, roster, names: {}, busyMember: null, error: null });
}

beforeEach(() => {
  vi.restoreAllMocks();
  go.mockReset();
  vi.spyOn(bridge.groups, "messages").mockResolvedValue([]);
  vi.spyOn(bridge.social, "resolve").mockResolvedValue([]);
  vi.spyOn(bridge.cluster, "devices").mockRejectedValue(new Error("cluster daemon not running"));
  vi.spyOn(bridge.invites, "list").mockResolvedValue([]);
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  groupsSlice.set({ groups: [], selectedId: null, roster: [], names: {}, busyMember: null, error: null });
});

async function render(s: AppState = state()): Promise<void> {
  await act(async () => root.render(<GroupMembers store={store()} s={s} />));
}
const row = (addr: string) => host.querySelector(`tr[data-member="${addr}"]`) as HTMLTableRowElement | null;
const buttons = (scope: ParentNode) => [...scope.querySelectorAll("button")].map((b) => b.textContent ?? "");

describe("Groups › Members: the People navigator honesty rules (L3-WP12 port)", () => {
  it("badges each member's real role from the roster and counts the people", async () => {
    seat([GROUP], ROSTER);
    await render();
    expect(host.textContent).toContain("Design members");
    expect(row(ME)?.textContent).toContain(roleWord("owner"));
    expect(row(ANA)?.textContent).toContain(roleWord("member"));
    expect(host.textContent).toContain("2 people");
  });

  it("offers manage actions only in a group you manage", async () => {
    seat([GROUP], ROSTER);
    await render();
    const managed = row(ANA);
    expect(managed && buttons(managed).length).toBeGreaterThan(0);

    await act(async () => root.unmount());
    root = createRoot(host);
    // As a plain member: no manage action on anyone, the owner or a fellow member. BEA's row is the
    // one a "manage actions for everyone" mutant would light up (an owner row has none either way).
    const asMember: GroupMember[] = [
      { address: ANA, role: "owner" },
      { address: ME, role: "member" },
      { address: BEA, role: "member" },
    ];
    seat([{ ...GROUP, owner: ANA, members: asMember }], asMember);
    await render();
    for (const addr of [ANA, BEA]) {
      const other = row(addr);
      expect(other).not.toBeNull();
      expect(buttons(other as HTMLTableRowElement)).toEqual([]);
    }
  });

  it("shows no role before the roster loads, never a fabricated one", async () => {
    seat([GROUP], []);
    await render();
    expect(host.textContent).toContain("Roster not read yet");
    // NEGATIVE CONTROL: no invented role for an unread seat: no roster table, no member row, no
    // role cell (the roles legend below the board names roles in general, not anyone's).
    expect(host.querySelector("tr[data-member]")).toBeNull();
    expect(host.querySelector("table")).toBeNull();
    expect(host.textContent).not.toContain("1 person");
  });

  it("honest empty state when you're in no groups", async () => {
    seat([], []);
    await render();
    expect(host.textContent?.toLowerCase()).toContain("not in a group yet");
    expect(host.querySelector("tr[data-member]")).toBeNull();
  });

  it("each group offers a one-click jump back to its chat", async () => {
    seat([GROUP], ROSTER);
    await render();
    const back = [...host.querySelectorAll("button")].find((b) => b.textContent === "Back to chat");
    expect(back).toBeDefined();
    await act(async () => back?.click());
    expect(go).toHaveBeenCalledWith("groups/chat");
  });
});
