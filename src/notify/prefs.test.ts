// L3-WP13 part a: the member's notification choices. Settings checks them before saving (Rust
// checks again), the desktop bridge reads and writes them only through the two registered L3
// commands, and the browser preview says they are unavailable instead of inventing values.
import { describe, expect, it, vi } from "vitest";

vi.mock("../bridge/tauri/invoke", () => ({ invoke: vi.fn(async (cmd: string, args?: unknown) => ({ cmd, args })) }));

import { invoke } from "../bridge/tauri/invoke";
import { tauriNotify } from "../bridge/tauri/l3";
import { simNotify } from "../bridge/sim/l3";
import { isUnavailable } from "../bridge/types";
import { categoryOn, prefsProblems, type NotifyPrefs } from "./prefs";

const base: NotifyPrefs = { enabled: true, categories: {}, quietHours: { enabled: true, start: "22:00", end: "07:00" }, agentPingsPerHour: 4 };

describe("notification prefs", () => {
  it("prefs_problems_checks_quiet_hours_and_ping_cap", () => {
    expect(prefsProblems(base)).toEqual([]);
    expect(prefsProblems({ ...base, quietHours: { ...base.quietHours, start: "24:00" } })).toHaveLength(1);
    expect(prefsProblems({ ...base, quietHours: { ...base.quietHours, end: "7:00" } })).toHaveLength(1);
    expect(prefsProblems({ ...base, agentPingsPerHour: 0 })).toHaveLength(1);
    expect(prefsProblems({ ...base, agentPingsPerHour: 13 })).toHaveLength(1);
    expect(prefsProblems({ ...base, agentPingsPerHour: 2.5 })).toHaveLength(1);
    for (const p of prefsProblems({ ...base, agentPingsPerHour: 99 })) expect(p).not.toMatch(/—/);
  });

  it("missing_category_counts_as_on", () => {
    expect(categoryOn(base, "agentPing")).toBe(true);
    expect(categoryOn({ ...base, categories: { agentPing: false } }, "agentPing")).toBe(false);
  });

  it("tauri_bridge_invokes_only_the_registered_commands", async () => {
    await tauriNotify.prefsGet();
    await tauriNotify.prefsSet(base);
    const request = { category: "agentTask" as const, title: "Done", body: "b", route: "agent/chat", itemId: "agent:1" };
    await tauriNotify.post(request);
    expect(vi.mocked(invoke).mock.calls).toEqual([["notify_prefs_get"], ["notify_prefs_set", { prefs: base }], ["notify_post", { request }]]);
  });

  it("sim_bridge_is_unavailable_not_invented", async () => {
    const sim = simNotify({} as never);
    await expect(sim.prefsGet()).rejects.toSatisfy(isUnavailable);
    await expect(sim.prefsSet(base)).rejects.toSatisfy(isUnavailable);
    await expect(sim.post({ category: "node", title: "t", body: "b", route: "inbox", itemId: "node:1" })).rejects.toSatisfy(isUnavailable);
  });
});
