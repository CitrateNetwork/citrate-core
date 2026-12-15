// MINT-062: registering the membership commitment with Citrate, and waiting for it on the network.
import { describe, expect, it } from "vitest";
import type { StarkIo } from "./starkMembership";
import { INVOKE_TIMEOUT_MS, deadlineFor } from "../bridge/tauri/invoke";
import {
  POLL_GAVE_UP,
  POLL_MS,
  POLL_TRIES,
  REGISTER_UNSURE,
  REGISTRATION_READ_SLOW,
  RegistrationError,
  canCheckAgain,
  canRegister,
  stopOf,
  toRegistrationError,
  isWaiting,
  pollRegistration,
  registerStark,
  starkRegistration,
  type RegistrationView,
} from "./starkRegister";

const ATTESTOR = "0x" + "a7".repeat(20);

const view = (state: RegistrationView["state"], over: Partial<RegistrationView> = {}): RegistrationView => ({
  state,
  kycStatus: state === "none" ? null : "verified",
  kycExpiresAt: null,
  attestor: state === "none" ? null : ATTESTOR,
  leafIndex: state === "committed" ? 4 : null,
  mintReady: state === "committed",
  message: `state ${state}`,
  ...over,
});

function fakeIo(answers: (() => Promise<unknown>)[]) {
  const calls: { cmd: string; args?: Record<string, unknown> }[] = [];
  let i = 0;
  const io: StarkIo = {
    mode: "tauri",
    invoke: async <T,>(cmd: string, args?: Record<string, unknown>) => {
      calls.push({ cmd, args });
      const a = answers[Math.min(i++, answers.length - 1)];
      return (await a()) as T;
    },
    listen: async () => () => {},
  };
  return { io, calls };
}

describe("register and status calls", () => {
  it("call core with no argument: core reads the commitment itself, so the webview cannot send the secret", async () => {
    const { io, calls } = fakeIo([async () => view("queued"), async () => view("committed")]);
    expect((await registerStark(io)).state).toBe("queued");
    expect((await starkRegistration(io)).state).toBe("committed");
    expect(calls).toEqual([
      { cmd: "membership_stark_register", args: undefined },
      { cmd: "membership_stark_registration", args: undefined },
    ]);
  });

  it("refuse outside the desktop app without calling core", async () => {
    const { io, calls } = fakeIo([async () => view("queued")]);
    const sim: StarkIo = { ...io, mode: "sim" };
    await expect(registerStark(sim)).rejects.toThrow("desktop app");
    await expect(starkRegistration(sim)).rejects.toThrow("desktop app");
    expect(calls).toEqual([]);
  });

  // Each identity refusal arrives as core's sentence (membership_stark_register.rs
  // register_error); the card shows it as is.
  it.each([
    ["403 kyc_not_verified", "Your identity is not verified yet. Finish identity verification, then try again. Nothing was registered."],
    ["403 no_person", "Your verification has not finished Citrate's one-person check, so a membership cannot be registered for it yet."],
    ["409 commitment_already_registered", "Your Citrate identity already has a different membership identity registered"],
    ["503 stark_attestor_starting", "Citrate's membership service is starting up. Try again in a few minutes. Nothing was registered."],
    ["502 chain_or_store_unavailable", "It may have been recorded; trying again is safe."],
    ["not signed in", "Sign in to your Citrate identity first: registration uses your signed-in session. Nothing was registered."],
  ])("passes core's sentence through for %s", async (_label, sentence) => {
    const { io } = fakeIo([async () => Promise.reject(sentence)]);
    // Core's refusal is `{ message, stop }` (0.6.2 follow-up); an older bare sentence reads the same.
    await expect(registerStark(io)).rejects.toThrow(sentence);
    const coded = fakeIo([async () => Promise.reject({ message: sentence, stop: null })]);
    const err = await registerStark(coded.io).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(RegistrationError);
    expect((err as RegistrationError).message).toBe(sentence);
    expect((err as RegistrationError).stop).toBeNull();
  });
});

describe("states", () => {
  it("Register shows only with no registration; the poll runs only while queued", () => {
    expect(canRegister(null)).toBe(false);
    expect(canRegister(view("none"))).toBe(true);
    for (const s of ["queued", "committed", "revoked", "elsewhere"] as const) expect(canRegister(view(s))).toBe(false);
    expect(isWaiting(view("queued"))).toBe(true);
    for (const s of ["none", "committed", "revoked", "elsewhere"] as const) expect(isWaiting(view(s))).toBe(false);
    expect(isWaiting(null)).toBe(false);
  });

  it("the bound is 30 s x 40 tries = 20 minutes, as the gave-up line says", () => {
    expect(POLL_MS).toBe(30_000);
    expect(POLL_TRIES).toBe(40);
    expect((POLL_MS * POLL_TRIES) / 60_000).toBe(20);
    expect(POLL_GAVE_UP).toContain("20 minutes");
  });

  it("one poll run stays inside identity's status-read limit and covers two flush windows", () => {
    // identity allows 120 status reads per member per hour (STATUS_REQUESTS_PER_USER_PER_HOUR in
    // citrate-identity src/attestor/stark-routes.ts). One run reads at most POLL_TRIES times, so
    // it uses at most half of that and leaves room for the card's own reads and a second run.
    expect(POLL_TRIES).toBeLessThanOrEqual(120 / 2);
    // identity posts a root when a batch fills or the oldest entry has waited 600 s (default).
    expect((POLL_MS * POLL_TRIES) / 1000).toBeGreaterThanOrEqual(2 * 600);
  });
});

describe("pollRegistration", () => {
  const noWait = async () => {};

  it("stops as soon as the commitment is on the network", async () => {
    const seen: RegistrationView[] = [];
    const answers = [view("queued"), view("queued"), view("committed")];
    let n = 0;
    const r = await pollRegistration(async () => answers[n++], (v) => seen.push(v), { wait: noWait, tries: 10 });
    expect(r.gaveUp).toBe(false);
    expect(r.last?.state).toBe("committed");
    expect(n).toBe(3);
    expect(seen.map((v) => v.state)).toEqual(["queued", "queued", "committed"]);
  });

  it("gives up after the bound while still queued, and waits before every read", async () => {
    let reads = 0;
    const waits: number[] = [];
    const r = await pollRegistration(
      async () => {
        reads++;
        return view("queued");
      },
      () => {},
      { wait: async (ms) => void waits.push(ms), tries: 5, everyMs: 7 },
    );
    expect(r.gaveUp).toBe(true);
    expect(reads).toBe(5);
    expect(waits).toEqual([7, 7, 7, 7, 7]);
  });

  it("stops on revoked or another device's commitment (nothing to wait for)", async () => {
    for (const s of ["revoked", "elsewhere", "none"] as const) {
      const r = await pollRegistration(async () => view(s), () => {}, { wait: noWait });
      expect(r).toEqual({ last: view(s), gaveUp: false });
    }
  });

  it("reports a failed read and keeps asking", async () => {
    const errors: unknown[] = [];
    let n = 0;
    const r = await pollRegistration(
      async () => {
        n++;
        if (n === 1) throw new Error("Citrate's membership service is starting up. Try again in a few minutes.");
        return view("committed");
      },
      () => {},
      { wait: noWait, onError: (e) => errors.push(e) },
    );
    expect(errors).toHaveLength(1);
    expect(r.last?.state).toBe("committed");
  });

  it("stops quietly when the card is gone", async () => {
    let live = true;
    const seen: RegistrationView[] = [];
    const r = await pollRegistration(
      async () => {
        live = false;
        return view("committed");
      },
      (v) => seen.push(v),
      { wait: noWait, live: () => live },
    );
    expect(r.gaveUp).toBe(false);
    expect(seen).toEqual([]);
  });
});

// ------------------------------------------------------------------ 0.6.2 follow-up (M1 to M4)

const timeout = (cmd: string, ms: number) => Object.assign(new Error(`command "${cmd}" timed out after ${ms}ms`), { name: "InvokeTimeout", command: cmd, ms });

describe("M1: the registration calls have a deadline above their Rust bound, and a timeout is said honestly", () => {
  it("both commands outlive the 15 s identity call", () => {
    for (const c of ["membership_stark_register", "membership_stark_registration"]) {
      expect(deadlineFor(c)).toBeGreaterThan(15_000);
      expect(deadlineFor(c)).toBeGreaterThan(INVOKE_TIMEOUT_MS);
      expect(deadlineFor(c)).toBeLessThanOrEqual(30_000);
    }
  });

  it("a register that outlives its deadline says it may or may not have been recorded, and never the command's name", async () => {
    const { io } = fakeIo([async () => Promise.reject(timeout("membership_stark_register", 20000))]);
    const err = (await registerStark(io).catch((e: unknown) => e)) as RegistrationError;
    expect(err).toBeInstanceOf(RegistrationError);
    expect(err.message).toBe(REGISTER_UNSURE);
    expect(err.message).toContain("cannot say whether your registration was recorded");
    expect(err.message).toContain("Check again");
    expect(err.message).not.toContain("Nothing was registered");
    expect(err.message).not.toMatch(/membership_stark|20000|timed out after/);
    expect(err.unsure).toBe(true);
    // It may pass: not a reason to stop asking.
    expect(err.stop).toBeNull();
  });

  it("a status read that outlives its deadline claims nothing about a registration", async () => {
    const { io } = fakeIo([async () => Promise.reject(timeout("membership_stark_registration", 20000))]);
    const err = (await starkRegistration(io).catch((e: unknown) => e)) as RegistrationError;
    expect(err.message).toBe(REGISTRATION_READ_SLOW);
    expect(err.message).not.toMatch(/membership_stark|20000|timed out after/);
    expect(err.unsure).toBe(false);
  });

  it("the timeout copy has no long dash", () => {
    for (const m of [REGISTER_UNSURE, REGISTRATION_READ_SLOW]) expect(m).not.toMatch(/[–—]/);
  });
});

describe("M2: the poll stops on an answer that asking again cannot change", () => {
  const SIGNED_OUT = { message: "Your Citrate sign-in has expired. Sign in again, then try again.", stop: "sign-in" };
  const LIMITED = { message: "Core has asked Citrate about your registration too many times this hour. Check again in an hour; nothing needs to be redone.", stop: "rate-limit" };
  const NOT_PERMITTED = { message: "Citrate's identity service does not accept membership registration from this app. Update Citrate Core.", stop: "not-permitted" };

  it("reads core's stop word, and only the three it knows", () => {
    expect(stopOf(toRegistrationError(SIGNED_OUT, false))).toBe("sign-in");
    expect(stopOf(toRegistrationError(LIMITED, false))).toBe("rate-limit");
    expect(stopOf(toRegistrationError(NOT_PERMITTED, true))).toBe("not-permitted");
    expect(stopOf(toRegistrationError({ message: "x", stop: "something-else" }, false))).toBeNull();
    expect(stopOf(toRegistrationError({ message: "x", stop: null }, false))).toBeNull();
    expect(stopOf(toRegistrationError("a bare sentence", false))).toBeNull();
    expect(stopOf(new Error("not ours"))).toBeNull();
    expect(toRegistrationError({ nothing: 1 }, false).message).not.toContain("[object");
  });

  it.each([
    ["the sign-in ended (401)", SIGNED_OUT],
    ["the hourly limit is reached (429)", LIMITED],
    ["the app is not accepted", NOT_PERMITTED],
  ])("stops asking when %s, and says why", async (_label, refusal) => {
    const { io, calls } = fakeIo([async () => view("queued"), async () => Promise.reject(refusal), async () => view("committed"), async () => view("committed")]);
    const errors: unknown[] = [];
    const waits: number[] = [];
    const r = await pollRegistration(
      () => starkRegistration(io),
      () => {},
      {
        tries: 40,
        wait: async (ms) => {
          waits.push(ms);
        },
        onError: (e) => errors.push(e),
      },
    );
    // Two reads: the one that was refused is the last one.
    expect(calls).toHaveLength(2);
    expect(waits).toHaveLength(2);
    expect(r.gaveUp).toBe(false);
    expect(r.stopped).toBeInstanceOf(RegistrationError);
    expect(r.stopped?.message).toBe(refusal.message);
    expect(r.stopped?.stop).toBe(refusal.stop);
    expect(r.last?.state).toBe("queued");
    expect(errors).toHaveLength(1);
  });

  it("goes on after a failure that may pass by itself", async () => {
    const { io, calls } = fakeIo([
      async () => Promise.reject({ message: "Citrate's membership service is starting up. Try again in a few minutes.", stop: null }),
      async () => Promise.reject(timeout("membership_stark_registration", 20000)),
      async () => view("committed"),
    ]);
    const r = await pollRegistration(() => starkRegistration(io), () => {}, { wait: async () => {} });
    expect(calls).toHaveLength(3);
    expect(r.stopped).toBeUndefined();
    expect(r.last?.state).toBe("committed");
  });
});

describe("M3: Check again is offered whenever the mint is not ready and no poll is asking", () => {
  it("resting states offer it; a ready mint and a running poll do not", () => {
    // Not read yet, and no failure: the first read is still under way.
    expect(canCheckAgain(null, false, false)).toBe(false);
    expect(canCheckAgain(null, true, false)).toBe(true);
    expect(canCheckAgain(view("committed", { mintReady: true }), false, false)).toBe(false);
    // On the network, but the verification is not current: the member renews, then re-reads.
    expect(canCheckAgain(view("committed", { mintReady: false, kycStatus: "kyc_expired" }), false, false)).toBe(true);
    expect(canCheckAgain(view("revoked", { mintReady: false }), false, false)).toBe(true);
    expect(canCheckAgain(view("elsewhere", { mintReady: false }), false, false)).toBe(true);
    expect(canCheckAgain(view("none", { mintReady: false }), false, false)).toBe(true);
    // Queued: the poll is asking, until it gives up or is stopped.
    expect(canCheckAgain(view("queued", { mintReady: false }), false, false)).toBe(false);
    expect(canCheckAgain(view("queued", { mintReady: false }), true, false)).toBe(false);
    expect(canCheckAgain(view("queued", { mintReady: false }), false, true)).toBe(true);
  });
});
