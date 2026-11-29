// #691: the sidecar provider steers the running turn in place: the member's message is posted to
// the live session, bound to the run the sidecar named for this turn, and the loop's `steered`
// event is reported as an activity. Ported from core #731 onto the current provider.
import { describe, it, expect, vi } from "vitest";
import { STEER_TOO_OLD, createSidecarProvider, type SidecarSessionApi } from "./sidecarProvider";
import type { TurnActivityEvent } from "./harness";

type Page = { events: { seq: number; event: Record<string, unknown> }[]; lastSeq: number; busy: boolean };

/** A session api whose first events read waits until `release()`, so the turn stays live. */
function liveApi(pages: Page[]) {
  let i = 0;
  let release: () => void = () => undefined;
  const gate = new Promise<void>((r) => (release = r));
  const api: SidecarSessionApi = {
    open: vi.fn(async () => "s1"),
    send: vi.fn(async () => "t-1" as string | null),
    events: vi.fn(async () => {
      if (i === 0) await gate;
      return pages[Math.min(i++, pages.length - 1)];
    }),
    toolResult: vi.fn(async () => undefined),
    stop: vi.fn(async () => undefined),
    steer: vi.fn(async () => 1),
  };
  return { api, release };
}

const answered: Page = {
  events: [
    { seq: 1, event: { type: "step_start", step: 1 } },
    { seq: 2, event: { type: "steered", step: 2, text: "also skip Fridays" } },
    { seq: 3, event: { type: "step_start", step: 2 } },
    { seq: 4, event: { type: "final", content: "Weeknights only." } },
    { seq: 5, event: { type: "done", outcome: "answered" } },
  ],
  lastSeq: 5,
  busy: false,
};

const cb = (seen: TurnActivityEvent[]) => ({ onStatus: vi.fn(), onToken: vi.fn(), onToolCall: vi.fn(async () => "r"), onActivity: (e: TurnActivityEvent) => seen.push(e) });

describe("#691 sidecar provider: steering the running turn", () => {
  it("posts the steer to the live session and run, and reports where Hermes took it", async () => {
    const { api, release } = liveApi([answered]);
    const p = createSidecarProvider(api, () => "p", () => []);
    const seen: TurnActivityEvent[] = [];
    const turn = p.send({ messages: [{ role: "user", content: "nights?" }], callbacks: cb(seen) });
    await vi.waitFor(() => expect(api.events).toHaveBeenCalled());
    expect(await p.steer!("  also skip Fridays ")).toEqual({ ok: true, waiting: 1 });
    // Bound to the run the sidecar named for this turn (Matr0xshka on agent-runtime#109).
    expect(api.steer).toHaveBeenCalledWith("s1", "t-1", "also skip Fridays");
    release();
    await turn;
    expect(seen).toContainEqual({ kind: "steered", step: 2, text: "also skip Fridays" });
    // Between turns there is nothing to steer.
    expect(await p.steer!("x")).toEqual({ ok: false, reason: "no run is live" });
  });

  it("names why a steer was not taken: run finishing (409), an older Hermes (404), empty, no support", async () => {
    const { api, release } = liveApi([answered]);
    const p = createSidecarProvider(api, () => "p", () => []);
    const turn = p.send({ messages: [{ role: "user", content: "x" }], callbacks: cb([]) });
    await vi.waitFor(() => expect(api.events).toHaveBeenCalled());
    vi.mocked(api.steer!).mockRejectedValueOnce(new Error("hermes control returned 409: no turn"));
    expect(await p.steer!("a")).toEqual({ ok: false, reason: "the run was already finishing" });
    vi.mocked(api.steer!).mockRejectedValueOnce(new Error("hermes control returned 404: "));
    expect(await p.steer!("a")).toEqual({ ok: false, reason: STEER_TOO_OLD });
    vi.mocked(api.steer!).mockRejectedValueOnce(new Error('hermes control returned 404: {"error":"no such session"}'));
    expect(await p.steer!("a")).toEqual({ ok: false, reason: "the Hermes session ended" });
    expect(await p.steer!("   ")).toEqual({ ok: false, reason: "the message is empty" });
    release();
    await turn;
    const { api: old } = liveApi([answered]);
    delete old.steer;
    expect(await createSidecarProvider(old, () => "p", () => []).steer!("a")).toEqual({ ok: false, reason: "this chat's Hermes cannot take messages mid-run" });
  });

  it("a sidecar that names no run for the turn cannot be steered: nothing is posted", async () => {
    const { api, release } = liveApi([answered]);
    vi.mocked(api.send).mockResolvedValue(null);
    const p = createSidecarProvider(api, () => "p", () => []);
    const turn = p.send({ messages: [{ role: "user", content: "x" }], callbacks: cb([]) });
    await vi.waitFor(() => expect(api.events).toHaveBeenCalled());
    expect(await p.steer!("a")).toEqual({ ok: false, reason: STEER_TOO_OLD });
    expect(api.steer).not.toHaveBeenCalled();
    release();
    await turn;
  });

  it("a steer typed while the turn is still being sent waits for its run instead of being refused", async () => {
    const { api, release } = liveApi([answered]);
    let sent: (v: string) => void = () => undefined;
    vi.mocked(api.send).mockReturnValueOnce(new Promise<string>((r) => (sent = r)));
    const p = createSidecarProvider(api, () => "p", () => []);
    const turn = p.send({ messages: [{ role: "user", content: "x" }], callbacks: cb([]) });
    await vi.waitFor(() => expect(api.send).toHaveBeenCalled());
    const steering = p.steer!("also skip Fridays");
    sent("t-2");
    expect(await steering).toEqual({ ok: true, waiting: 1 });
    expect(api.steer).toHaveBeenCalledWith("s1", "t-2", "also skip Fridays");
    release();
    await turn;
  });
});
