// L3-WP05 card "join-group": done when the comms roster read (Store.refreshPeople: groups.list +
// each roster) lists at least one group you are in. Not read yet is not "no groups".
import { describe, expect, it } from "vitest";
import { freshState, type AppState } from "../../shell/state";
import { joinGroupCard } from "./joinGroup";

const ctx = (patch: Partial<AppState>) => ({ s: { ...freshState("p1"), ...patch } as AppState, slices: {}, now: 1_000 });
const row = { id: "g1", name: "Lab", kind: "group", role: "member" } as unknown as AppState["myGroups"][number];

describe("join-group card", () => {
  it("todo_when_source_empty", () => {
    const p = joinGroupCard.progress(ctx({ peopleState: "ready", myGroups: [] }));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/not in a group/);
    expect(p.source).toMatch(/roster/);
  });

  it("done_only_from_source", () => {
    expect(joinGroupCard.progress(ctx({ peopleState: "ready", myGroups: [row] })).status).toBe("done");
    // Rows left over while a new read is in flight still come from a real read.
    expect(joinGroupCard.progress(ctx({ peopleState: "loading", myGroups: [row] })).status).toBe("done");
  });

  it("not_read_yet_is_not_no_groups", () => {
    const p = joinGroupCard.progress(ctx({ peopleState: "loading", myGroups: [] }));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/not been read/);
  });

  it("unavailable_when_source_errors", () => {
    const p = joinGroupCard.progress(ctx({ peopleState: "unavailable", myGroups: [] }));
    expect(p.status).toBe("unavailable");
  });

  it("revert_check_source_removed_reads_unavailable", () => {
    const s = { ...freshState("p1") } as Partial<AppState>;
    delete s.myGroups;
    expect(joinGroupCard.progress({ s: s as AppState, slices: {}, now: 1 }).status).toBe("unavailable");
  });

  it("opens_groups", () => {
    expect(joinGroupCard.action).toMatchObject({ kind: "route", route: "groups/chat" });
    expect(joinGroupCard.setup).toBe("network");
  });
});
