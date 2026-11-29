// #691 (core #731): a branched conversation opens its Hermes session with the earlier turns as
// history, never in the system prompt, and names the sessions they came from (their taint).
import { describe, it, expect, vi } from "vitest";
import { BRANCH_HISTORY_REFUSED, createSidecarProvider, historyRefused, type SidecarSessionApi } from "./sidecarProvider";
import type { TurnActivityEvent } from "./harness";

const answered = {
  events: [
    { seq: 1, event: { type: "final", content: "Peers: 4." } },
    { seq: 2, event: { type: "done", outcome: "answered" } },
  ],
  lastSeq: 2,
  busy: false,
};

function api(): SidecarSessionApi {
  return {
    open: vi.fn(async () => "s1"),
    send: vi.fn(async () => "t-1"),
    events: vi.fn(async () => answered),
    toolResult: vi.fn(async () => undefined),
    stop: vi.fn(async () => undefined),
  };
}

const cb = (seen: TurnActivityEvent[]) => ({ onStatus: vi.fn(), onToken: vi.fn(), onToolCall: vi.fn(async () => "r"), onActivity: (e: TurnActivityEvent) => seen.push(e) });
const turns = [
  { role: "user" as const, content: "Network status" },
  { role: "assistant" as const, content: "Synced at block 10." },
];
const seed = { turns, branchOf: ["s0-parent"] };

describe("#691 sidecar provider: a branch opens with its earlier turns", () => {
  it("passes them to the session open as history, and the prompt stays as composed", async () => {
    const a = api();
    const p = createSidecarProvider(a, () => "base prompt", () => [], () => null, { history: () => seed });
    await p.send({ messages: [{ role: "user", content: "and peers?" }], callbacks: cb([]) });
    expect(a.open).toHaveBeenCalledWith("base prompt", "[]", undefined, turns, ["s0-parent"]);
  });

  it("an older Hermes that refuses the history key: the branch opens without it and says so", async () => {
    const a = api();
    vi.mocked(a.open).mockRejectedValueOnce(new Error("hermes control returned 400: unknown field `history`")).mockResolvedValueOnce("s2");
    const seen: TurnActivityEvent[] = [];
    const p = createSidecarProvider(a, () => "base prompt", () => [], () => null, { history: () => seed });
    await p.send({ messages: [{ role: "user", content: "and peers?" }], callbacks: cb(seen) });
    expect(a.open).toHaveBeenLastCalledWith("base prompt", "[]");
    expect(seen).toContainEqual({ kind: "notice", text: BRANCH_HISTORY_REFUSED });
  });

  it("any other open failure is not mistaken for a refused history", () => {
    expect(historyRefused(new Error("hermes control returned 400: unknown field `history`"))).toBe(true);
    expect(historyRefused(new Error("hermes control returned 400: bad request: unknown field `branchOf`, expected one of `history`"))).toBe(true);
    expect(historyRefused(new Error("hermes control returned 503: emergency stop engaged"))).toBe(false);
    expect(historyRefused(new Error('hermes control returned 400: history message 3 has role "tool"'))).toBe(false);
  });
});
