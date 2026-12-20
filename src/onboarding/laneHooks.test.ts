// CORE-ONBOARD-064: the member-token hook is MEMBER-TOKEN-064's memberTokenHook, behind a lazy adapter.
import { afterEach, describe, expect, it, vi } from "vitest";

const read = vi.fn(async () => ({ phase: "running" as const, text: "Making your member token." }));
const run = vi.fn(async () => undefined);
vi.mock("../identity/memberTokenAuto", () => ({ memberTokenHook: { read, run } }));

afterEach(() => {
  read.mockClear();
  run.mockClear();
});

describe("registerLaneHooks", () => {
  it("registers member-token once, delegating read and run to memberTokenHook", async () => {
    const { onboardingHook, readHook, startHookIfIdle } = await import("./onboardingHooks");
    const { registerLaneHooks } = await import("./laneHooks");
    expect(onboardingHook("member-token")).toBeNull();
    registerLaneHooks();
    const first = onboardingHook("member-token");
    expect(first).not.toBeNull();
    registerLaneHooks();
    expect(onboardingHook("member-token")).toBe(first);

    expect(await readHook("member-token")).toEqual({ phase: "running", text: "Making your member token." });
    expect(read).toHaveBeenCalledTimes(1);
    // Running, so not started again.
    expect(await startHookIfIdle("member-token")).toBe(false);
    expect(run).not.toHaveBeenCalled();

    read.mockResolvedValueOnce({ phase: "idle" as never, text: "Not started." });
    expect(await startHookIfIdle("member-token")).toBe(true);
    expect(run).toHaveBeenCalledTimes(1);
    expect(onboardingHook("producer-enrollment")).toBeNull();
  });
});
