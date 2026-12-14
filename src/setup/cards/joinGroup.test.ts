// L3-WP05 card "join-group": done when the comms roster read (Store.refreshPeople: groups.list +
// each roster) lists at least one group you are in. Not read yet is not "no groups".
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { cardCopy } from "../copy";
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

  // L3-WP07 (AR-E4.6): these replace src/shell/coachIa.test.tsx one for one. The coach's Groups
  // step said "you already have a model running" whatever the model's state; the join-group card
  // is the honest replacement.
  it("join_group_card_routes_to_groups", () => {
    expect(joinGroupCard.action.kind).toBe("route");
    const route = joinGroupCard.action.kind === "route" ? joinGroupCard.action.route : "";
    expect(route.split("/")[0]).toBe("groups");
    expect(joinGroupCard.action.label.length).toBeGreaterThan(0);
  });

  it("join_group_copy_mentions_model_only_when_ready", () => {
    // The card's copy is static, so it cannot know the model's state: it never mentions a model.
    expect(cardCopy(joinGroupCard).join(" ")).not.toMatch(/\bmodel/i);
    for (const peopleState of ["ready", "loading", "unavailable"] as const) {
      for (const modelState of ["notPresent", "downloading", "ready"] as const) {
        const p = joinGroupCard.progress(ctx({ peopleState, myGroups: [], modelState } as Partial<AppState>));
        expect(p.detail, `${peopleState}/${modelState}`).not.toMatch(/\bmodel/i);
      }
    }
  });

  it("no_first_run_copy_claims_model_running_unless_ready", () => {
    // A source scan over the first-run copy (src/setup and seed.ts): no string claims a running
    // model. A card that reports a ready model says so from modelState in its progress detail,
    // which is not a source literal that claims it unconditionally.
    const files = [...sourceFiles(join(process.cwd(), "src", "setup")), join(process.cwd(), "src", "data", "seed.ts")];
    const claim = /(?:have|has|with) +a +model +running|model +(?:is +)?(?:already +)?running|running +model/i;
    const hits = files.flatMap((f) =>
      readFileSync(f, "utf8")
        .split("\n")
        .map((line, i) => [f, i + 1, line] as const)
        .filter(([, , line]) => claim.test(line)),
    );
    expect(hits.map(([f, n]) => `${f}:${n}`)).toEqual([]);
  });
});

function sourceFiles(dir: string): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...sourceFiles(p));
    else if (/\.(ts|tsx)$/.test(name) && !/\.test\.tsx?$/.test(name)) out.push(p);
  }
  return out;
}
