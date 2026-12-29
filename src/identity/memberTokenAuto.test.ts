/**
 * MEMBER-TOKEN-064: the member token scheduler and its onboarding hook. Red first.
 *
 * Given the member signed in, when the scheduler starts, then it calls `membership_auto_step` now
 * and again on the clock Core answers, inside 15 s .. 6 h, and stops when asked.
 * Given Core reports the account binding is the next step, when the member clicks once, then the
 * binding is prepared (ceremony opened, its summary shown) and nothing is signed; the next click
 * approves it.
 */
import { afterEach, describe, expect, it } from "vitest";
import type { StarkIo } from "./starkMembership";
import {
  MAX_CHECK_SECS,
  MIN_CHECK_SECS,
  __resetMemberTokenAutoForTests,
  hookStateOf,
  memberTokenHook,
  memberTokenProgress,
  nextDelaySecs,
  onMemberTokenProgress,
  startMemberTokenAuto,
  type MemberTokenProgress,
} from "./memberTokenAuto";

const P = (phase: MemberTokenProgress["phase"], nextCheckSecs = 30, extra: Partial<MemberTokenProgress> = {}): MemberTokenProgress => ({
  phase,
  message: `msg ${phase}`,
  kyc: null,
  account: "0x" + "11".repeat(20),
  tokenId: null,
  attestedUntil: null,
  nextCheckSecs,
  detail: null,
  ...extra,
});

function manualClock() {
  const timers: { fn: () => void; ms: number; id: number }[] = [];
  let id = 0;
  return {
    timers,
    setTimeout(fn: () => void, ms: number) {
      timers.push({ fn, ms, id: ++id });
      return id;
    },
    clearTimeout(h: unknown) {
      const i = timers.findIndex((t) => t.id === h);
      if (i >= 0) timers.splice(i, 1);
    },
    fire() {
      const t = timers.shift();
      t?.fn();
    },
  };
}

function io(answers: Record<string, unknown[] | unknown>, mode: "tauri" | "sim" = "tauri") {
  const calls: { cmd: string; args?: Record<string, unknown> }[] = [];
  const queues = new Map(Object.entries(answers).map(([k, v]) => [k, Array.isArray(v) ? [...v] : [v]]));
  const s: StarkIo = {
    mode,
    async invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
      calls.push({ cmd, args });
      const q = queues.get(cmd);
      if (!q || q.length === 0) throw new Error(`unscripted ${cmd}`);
      const v = q.length > 1 ? q.shift() : q[0];
      if (v instanceof Error) throw v;
      return v as T;
    },
    async listen() {
      return () => undefined;
    },
  };
  return { io: s, calls };
}

const flush = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => __resetMemberTokenAutoForTests());

describe("the scheduler", () => {
  it("bounds Core's clock to 15 s .. 6 h, and waits 2 min after a fault", () => {
    expect(nextDelaySecs(P("proving", 1))).toBe(MIN_CHECK_SECS);
    expect(nextDelaySecs(P("live", 10 * 86400))).toBe(MAX_CHECK_SECS);
    expect(nextDelaySecs(P("minting", 30))).toBe(30);
    expect(nextDelaySecs(null)).toBe(120);
  });

  it("calls the step now, then on the clock Core answers, and publishes each answer", async () => {
    const clock = manualClock();
    const { io: s, calls } = io({ membership_auto_step: [P("waiting_for_kyc", 60), P("registering", 45)] });
    const seen: string[] = [];
    onMemberTokenProgress((p) => p && seen.push(p.phase));
    startMemberTokenAuto({ io: s, clock });
    await flush();
    expect(calls.map((c) => c.cmd)).toEqual(["membership_auto_step"]);
    expect(calls[0]!.args).toBeUndefined();
    expect(clock.timers[0]!.ms).toBe(60_000);
    clock.fire();
    await flush();
    expect(seen).toEqual(["waiting_for_kyc", "registering"]);
    expect(memberTokenProgress()?.phase).toBe("registering");
    expect(clock.timers[0]!.ms).toBe(45_000);
  });

  it("starts once per session and stops cleanly", async () => {
    const clock = manualClock();
    const { io: s, calls } = io({ membership_auto_step: P("live", 3600) });
    const stop = startMemberTokenAuto({ io: s, clock });
    expect(startMemberTokenAuto({ io: s, clock })).toBe(stop);
    await flush();
    expect(calls).toHaveLength(1);
    stop();
    expect(clock.timers).toHaveLength(0);
  });

  it("keeps going after Core fails to answer", async () => {
    const clock = manualClock();
    const { io: s } = io({ membership_auto_step: [new Error("ipc down"), P("live", 3600)] });
    startMemberTokenAuto({ io: s, clock });
    await flush();
    expect(clock.timers[0]!.ms).toBe(120_000);
    clock.fire();
    await flush();
    expect(memberTokenProgress()?.phase).toBe("live");
  });

  it("in the browser build it says the token is made in the desktop app and calls nothing", async () => {
    const clock = manualClock();
    const { io: s, calls } = io({}, "sim");
    startMemberTokenAuto({ io: s, clock });
    await flush();
    expect(calls).toHaveLength(0);
    expect(memberTokenProgress()?.phase).toBe("not_available");
  });
});

describe("the onboarding hook", () => {
  it("maps Core's phases to the card's (CORE-ONBOARD-064 table)", () => {
    expect(hookStateOf(null, false).phase).toBe("idle");
    expect(hookStateOf(P("signed_out"), true).phase).toBe("idle");
    expect(hookStateOf(P("live"), true).phase).toBe("done");
    for (const ph of ["needs_bind_approval", "needs_mint_approval", "wallet_locked"] as const) {
      expect(hookStateOf(P(ph), true).phase).toBe("needs-approval");
    }
    for (const ph of ["waiting_for_payment", "waiting_for_kyc", "registering", "waiting_for_network", "proving", "minting", "reproving"] as const) {
      expect(hookStateOf(P(ph), true).phase).toBe("running");
    }
    for (const ph of ["lapsed", "revoked", "error"] as const) {
      expect(hookStateOf(P(ph), true).phase).toBe("failed");
    }
    expect(hookStateOf(P("not_available"), true).phase).toBe("unavailable");
    expect(hookStateOf(P("error", 30, { detail: "would_revert" }), true)).toEqual({ phase: "failed", text: "msg error", detail: "would_revert" });
  });

  it("the binding: the first click prepares and shows what is signed, the second approves", async () => {
    const clock = manualClock();
    const bind = {
      bound: false,
      account: "0x" + "11".repeat(20),
      ceremony: { id: "9", origin: "local-user", kind: "personal_sign", chainId: 40204, decoded: { action: "a", cost: "c", destination: "d" }, requiresRawAck: false },
      digest: "0x" + "dd".repeat(32),
      expiresInSecs: 270,
    };
    const { io: s, calls } = io({
      membership_auto_step: [P("needs_bind_approval", 20), P("waiting_for_kyc", 60)],
      membership_pq_bind_prepare: bind,
      membership_pq_account: { address: bind.account },
      sign_approve: { sigHex: "0x" + "ee".repeat(65) },
      membership_pq_bind_submit: { ...bind, bound: true, ceremony: null, digest: null, expiresInSecs: 0 },
    });
    startMemberTokenAuto({ io: s, clock });
    await flush();
    await memberTokenHook.run({ io: s });
    expect(calls.map((c) => c.cmd)).toEqual(["membership_auto_step", "membership_pq_bind_prepare"]);
    const shown = await memberTokenHook.read();
    expect(shown.phase).toBe("needs-approval");
    expect(shown.text).toContain(bind.digest);
    expect(shown.bindId).toBe("9");
    await memberTokenHook.run({ io: s });
    await memberTokenHook.run({ io: s, decision: { id: "stale", approve: true } });
    expect(calls.map((c) => c.cmd)).toEqual(["membership_auto_step", "membership_pq_bind_prepare"]);
    await memberTokenHook.run({ io: s, decision: { id: shown.bindId!, approve: true } });
    await flush();
    expect(calls.map((c) => c.cmd)).toEqual([
      "membership_auto_step",
      "membership_pq_bind_prepare",
      "membership_pq_account",
      "sign_approve",
      "membership_pq_bind_submit",
      "membership_auto_step",
    ]);
    expect(memberTokenProgress()?.phase).toBe("waiting_for_kyc");
  });

  it("run() in any other phase only starts the scheduler and signs nothing", async () => {
    const clock = manualClock();
    const { io: s, calls } = io({ membership_auto_step: P("waiting_for_kyc", 60) });
    startMemberTokenAuto({ io: s, clock });
    await flush();
    await memberTokenHook.run({ io: s });
    await flush();
    // UI-RECONCILE-066: an already running scheduler is woken (one more step), never a signature.
    expect(new Set(calls.map((c) => c.cmd))).toEqual(new Set(["membership_auto_step"]));
  });

  it("UI-RECONCILE-066: run() wakes a scheduler that is already running instead of waiting hours", async () => {
    const clock = manualClock();
    // Core held the mint for 6 h (relay unavailable); the token appeared on chain since.
    const { io: s, calls } = io({ membership_auto_step: [P("needs_mint_approval", 6 * 3600), P("live", 3600, { tokenId: "1" })] });
    startMemberTokenAuto({ io: s, clock });
    await flush();
    expect(clock.timers[0]!.ms).toBe(6 * 3600 * 1000);
    await memberTokenHook.run({ io: s });
    await flush();
    expect(calls.filter((c) => c.cmd === "membership_auto_step")).toHaveLength(2);
    expect(memberTokenProgress()?.phase).toBe("live");
    expect(clock.timers).toHaveLength(1);
    expect(clock.timers[0]!.ms).toBe(3600 * 1000);
    expect(await memberTokenHook.read()).toMatchObject({ phase: "done" });
  });

  it("UI-RECONCILE-066: run() starting the scheduler the first time asks once, not twice", async () => {
    const { io: s, calls } = io({ membership_auto_step: P("waiting_for_kyc", 60) });
    await memberTokenHook.run({ io: s });
    await flush();
    expect(calls.filter((c) => c.cmd === "membership_auto_step")).toHaveLength(1);
  });
});
