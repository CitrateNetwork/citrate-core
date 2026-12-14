// L3-WP19c (core#1754): a session the authority no longer accepts is recovered once, then left alone.
//
// The report: one install called the identity authority's /me (the kit's `auth_userinfo`) about
// every 2 s, each call a 401, with no end. Under test here is the policy readLiveClaim applies for
// every caller of the live claim:
//   - a 401 gets ONE silent refresh and one more read (L3-WP19, unchanged);
//   - a refresh the token endpoint refused (core's kind "refused") ends the session at once: no
//     later call reaches the authority;
//   - a refresh that fails for any other reason (the custody vault is locked, the network is down,
//     the authority answers an error or too slowly) is never an end: it backs off, doubling up to
//     a cap with jitter, and only after SESSION_RETRY_MAX rounds in a row is the session given up,
//     as "notUnlocked", which erases nothing;
//   - the kind decides, never the error text;
//   - a read that works, or a sign-in, clears the count.
// The store side (the polls stop, the member sees the sign-in prompt) is sessionRecovery.store.test.ts.
import { describe, it, expect, vi } from "vitest";
import {
  newClaimSession,
  readLiveClaim,
  resetSessionRecovery,
  sessionBackoffMs,
  SESSION_BACKING_OFF,
  SESSION_BACKOFF_BASE_MS,
  SESSION_BACKOFF_CAP_MS,
  SESSION_ENDED,
  SESSION_RETRY_MAX,
  sessionRetrySchedule,
} from "./membership";
import { classifyRefreshFailure, refreshFailureKind } from "../../session/resume";
import type { AuthStatus } from "../../../bridge/types";

/** A failed refresh as it crosses the bridge: core's kind plus its text (kit oidc.rs RefreshFailure). */
function failure(kind: string, message: string): Error {
  return Object.assign(new Error(message), { kind });
}

/** The kit's AuthError texts (kit/src/oidc.rs Display). */
const UNAUTHORIZED = "auth: session expired or not authorized — sign in again";
/** The token endpoint answered invalid_grant: the one refusal. */
const DECLINED = failure("refused", "auth: token exchange rejected: the authority declined this session");
const VAULT_LOCKED = failure("locked", "auth: custody vault locked or unavailable");
const NETWORK = failure("transient", "auth: could not reach the authority");
/** A /userinfo read that could not reach the authority (auth_userinfo rejects with plain text). */
const OFFLINE_READ = "auth: could not reach the authority";

/**
 * Every refresh failure that is not the token endpoint's refusal: each kind core can give, the
 * status answers a token endpoint in trouble sends, and rejections that carry no kind at all (the
 * invoke timed out; a core from before the kinds, whose one text covered both a refusal and a
 * lost request).
 */
const NOT_A_REFUSAL: [string, unknown][] = [
  ["no answer from the token endpoint", NETWORK],
  ["HTTP 500", failure("transient", "auth: the authority rejected the request (HTTP 500)")],
  ["HTTP 502", failure("transient", "auth: the authority rejected the request (HTTP 502)")],
  ["HTTP 503", failure("transient", "auth: the authority rejected the request (HTTP 503)")],
  ["HTTP 429", failure("transient", "auth: the authority rejected the request (HTTP 429)")],
  ["HTTP 408", failure("transient", "auth: the authority rejected the request (HTTP 408)")],
  ["HTTP 400 that is not invalid_grant", failure("transient", "auth: the authority rejected the request (HTTP 400)")],
  ["a 401 on the claim read inside the refresh", failure("transient", UNAUTHORIZED)],
  ["vault locked", VAULT_LOCKED],
  ["overtaken by a sign-out", failure("notSignedIn", "auth: not signed in")],
  ["an answer that fails a check", failure("invalid", "auth: id_token validation failed")],
  ["a kind this build does not know", failure("somethingNew", "auth: token exchange rejected")],
  ["the invoke timed out", new Error("invoke auth_refresh timed out after 12000 ms")],
  ["plain text from an older core (ambiguous)", "auth: token exchange rejected"],
  ["an Error with that text and no kind", new Error("auth: token exchange rejected")],
  ["plain 4xx text and no kind", "auth: the authority rejected the request (HTTP 400)"],
  ["transient kind, refusal wording", failure("transient", "auth: token exchange rejected: the authority declined this session")],
];

const CLAIM: AuthStatus = { signedIn: true, sub: "s", tier: "commercial", org: null, role: null, kycStatus: null, walletAddr: null, expiresAt: null, email: null };

/** A clock the test moves by hand; `random: 1` asks for the whole (unjittered) delay. */
function manualClock(random = 1) {
  const c = { t: 1_000_000, now: () => c.t, random: () => random };
  return c;
}

function deadAuth(refreshError: unknown) {
  return {
    userinfo: vi.fn(async (): Promise<AuthStatus> => {
      throw UNAUTHORIZED;
    }),
    refresh: vi.fn(async (): Promise<AuthStatus> => {
      throw refreshError;
    }),
    logout: vi.fn(async () => {}),
  };
}

describe("sessionBackoffMs", () => {
  it("doubles from the base and stops at the cap", () => {
    expect(sessionBackoffMs(1, 1)).toBe(SESSION_BACKOFF_BASE_MS);
    expect(sessionBackoffMs(2, 1)).toBe(SESSION_BACKOFF_BASE_MS * 2);
    expect(sessionBackoffMs(3, 1)).toBe(SESSION_BACKOFF_BASE_MS * 4);
    expect(sessionBackoffMs(40, 1)).toBe(SESSION_BACKOFF_CAP_MS);
    expect(sessionBackoffMs(4000, 1)).toBe(SESSION_BACKOFF_CAP_MS); // no overflow past the cap
  });

  it("jitters between half and the whole delay, never zero", () => {
    expect(sessionBackoffMs(1, 0)).toBe(SESSION_BACKOFF_BASE_MS / 2);
    expect(sessionBackoffMs(1, 0.5)).toBe(SESSION_BACKOFF_BASE_MS * 0.75);
    for (const r of [0, 0.25, 0.999]) {
      const d = sessionBackoffMs(3, r);
      expect(d).toBeGreaterThanOrEqual(SESSION_BACKOFF_BASE_MS * 2);
      expect(d).toBeLessThanOrEqual(SESSION_BACKOFF_BASE_MS * 4);
    }
  });

  it("the_schedule_reaches_the_five_minute_cap_and_spans_tens_of_minutes", () => {
    const S = 1_000;
    // Longest (no jitter taken off): 5, 10, 20, 40, 80, 160 s, then the cap nine times.
    const longest = sessionRetrySchedule(1);
    expect(longest).toEqual([5 * S, 10 * S, 20 * S, 40 * S, 80 * S, 160 * S, ...Array(9).fill(300 * S)]);
    expect(longest).toHaveLength(SESSION_RETRY_MAX - 1);
    // The documented cap is reached, and more than once.
    expect(SESSION_BACKOFF_CAP_MS).toBe(5 * 60 * S);
    expect(Math.max(...longest)).toBe(SESSION_BACKOFF_CAP_MS);
    expect(longest.filter((w) => w === SESSION_BACKOFF_CAP_MS).length).toBeGreaterThanOrEqual(9);
    // From the first failed round to the one that gives up: 50 min 15 s at the longest,
    // 25 min 7.5 s at the shortest. Never the 75 s of the first version.
    const sum = (ws: number[]) => ws.reduce((a, b) => a + b, 0);
    expect(sum(longest)).toBe(3_015 * S);
    expect(sum(sessionRetrySchedule(0))).toBe(1_507.5 * S);
    expect(sum(sessionRetrySchedule(0))).toBeGreaterThanOrEqual(25 * 60 * S);
    // At the cap that is at most 12 rounds an hour: not a loop.
    expect((60 * 60 * S) / SESSION_BACKOFF_CAP_MS).toBe(12);
    expect(SESSION_RETRY_MAX).toBe(16);
  });
});

describe("refreshFailureKind: the kind decides, never the text", () => {
  it("reads_core_s_kind_from_the_rejection", () => {
    expect(refreshFailureKind(DECLINED)).toBe("refused");
    expect(refreshFailureKind(NETWORK)).toBe("transient");
    expect(refreshFailureKind(VAULT_LOCKED)).toBe("locked");
    expect(refreshFailureKind({ kind: "notSignedIn", message: "x" })).toBe("notSignedIn");
    expect(refreshFailureKind({ kind: "invalid", message: "x" })).toBe("invalid");
  });

  it("a_rejection_without_a_known_kind_has_none_whatever_it_says", () => {
    for (const raw of ["auth: token exchange rejected", new Error("auth: token exchange rejected"), { kind: "unavailable" }, { kind: 7 }, null, undefined, 401]) {
      expect(refreshFailureKind(raw)).toBeNull();
    }
  });

  it("only_refused_is_a_refusal_among_everything_else_a_refresh_can_fail_with", () => {
    for (const [name, err] of NOT_A_REFUSAL) expect(refreshFailureKind(err), name).not.toBe("refused");
  });

  it("the_launch_notice_follows_the_kind_when_there_is_one", () => {
    expect(classifyRefreshFailure(DECLINED)).toBe("ended");
    expect(classifyRefreshFailure(VAULT_LOCKED)).toBeNull();
    expect(classifyRefreshFailure(failure("notSignedIn", "auth: not signed in"))).toBeNull();
    expect(classifyRefreshFailure(NETWORK)).toBe("notUnlocked");
    expect(classifyRefreshFailure(failure("invalid", "auth: id_token validation failed"))).toBe("notUnlocked");
    // The wording of a transient failure cannot make it an end.
    expect(classifyRefreshFailure(failure("transient", "auth: token exchange rejected"))).toBe("notUnlocked");
    expect(classifyRefreshFailure(failure("transient", "auth: the authority rejected the request (HTTP 429)"))).toBe("notUnlocked");
  });
});

describe("readLiveClaim: a session the authority declines", () => {
  it("ends at once, and no later call reaches the authority", async () => {
    const auth = deadAuth(DECLINED);
    const session = newClaimSession();
    const clock = manualClock();
    await expect(readLiveClaim(auth, session, clock)).rejects.toBe(DECLINED); // thrown unchanged
    expect(session.recovery.ended).toBe("ended");
    expect(auth.userinfo).toHaveBeenCalledTimes(1);
    expect(auth.refresh).toHaveBeenCalledTimes(1);
    // The report's loop: a caller every 2 s for an hour.
    for (let i = 0; i < 1800; i++) {
      clock.t += 2_000;
      await expect(readLiveClaim(auth, session, clock)).rejects.toThrow(SESSION_ENDED);
    }
    expect(auth.userinfo).toHaveBeenCalledTimes(1);
    expect(auth.refresh).toHaveBeenCalledTimes(1);
  });

});

describe("readLiveClaim: a refresh failure that is not the token endpoint's refusal", () => {
  it("one_failed_refresh_never_ends_the_session_whatever_it_failed_with", async () => {
    for (const [name, err] of NOT_A_REFUSAL) {
      const auth = deadAuth(err);
      const session = newClaimSession();
      const clock = manualClock();
      await expect(readLiveClaim(auth, session, clock), name).rejects.toBe(err); // thrown unchanged
      expect(session.recovery.ended, name).toBeNull();
      expect(session.recovery.failures, name).toBe(1);
      expect(auth.refresh, name).toHaveBeenCalledTimes(1);
      expect(auth.logout, name).not.toHaveBeenCalled();
      // It is waited out, then tried again.
      await expect(readLiveClaim(auth, session, clock), name).rejects.toThrow(SESSION_BACKING_OFF);
      clock.t += SESSION_BACKOFF_BASE_MS;
      await expect(readLiveClaim(auth, session, clock), name).rejects.toBe(err);
      expect(auth.refresh, name).toHaveBeenCalledTimes(2);
      expect(session.recovery.ended, name).toBeNull();
    }
  });

  it("a_token_endpoint_that_fails_for_twenty_minutes_and_comes_back_costs_the_member_nothing", async () => {
    for (const [name, err] of NOT_A_REFUSAL) {
      let down = true;
      let expired = true;
      const auth = {
        userinfo: vi.fn(async (): Promise<AuthStatus> => {
          if (expired) throw UNAUTHORIZED;
          return CLAIM;
        }),
        refresh: vi.fn(async (): Promise<AuthStatus> => {
          if (down) throw err;
          expired = false;
          return CLAIM;
        }),
        logout: vi.fn(async () => {}),
      };
      const session = newClaimSession();
      const clock = manualClock();
      // A caller every 2 s through a 20 minute outage.
      for (let i = 0; i < 600; i++) {
        await readLiveClaim(auth, session, clock).catch(() => {});
        clock.t += 2_000;
      }
      expect(session.recovery.ended, name).toBeNull();
      // 5 + 10 + 20 + 40 + 80 + 160 s, then the cap: ten rounds in 20 minutes, not six hundred.
      expect(auth.refresh.mock.calls.length, name).toBeLessThanOrEqual(10);
      expect(auth.refresh.mock.calls.length, name).toBeLessThan(SESSION_RETRY_MAX);
      down = false;
      clock.t += SESSION_BACKOFF_CAP_MS;
      await expect(readLiveClaim(auth, session, clock), name).resolves.toEqual(CLAIM);
      expect(session.recovery, name).toEqual({ failures: 0, notBefore: 0, ended: null, prompted: false, lastRound: null, wiping: null });
      expect(auth.logout, name).not.toHaveBeenCalled();
    }
  });
});

describe("readLiveClaim: a refresh that cannot run (vault locked, network down)", () => {
  it("waits out a doubling delay between rounds and makes no request while it waits", async () => {
    const auth = deadAuth(VAULT_LOCKED);
    const session = newClaimSession();
    const clock = manualClock();
    await expect(readLiveClaim(auth, session, clock)).rejects.toBe(VAULT_LOCKED);
    expect(session.recovery.ended).toBeNull();
    expect(session.recovery.failures).toBe(1);
    // Inside the first delay: refused locally.
    clock.t += SESSION_BACKOFF_BASE_MS - 1;
    await expect(readLiveClaim(auth, session, clock)).rejects.toThrow(SESSION_BACKING_OFF);
    expect(auth.userinfo).toHaveBeenCalledTimes(1);
    // The delay has passed: one more round.
    clock.t += 1;
    await expect(readLiveClaim(auth, session, clock)).rejects.toBe(VAULT_LOCKED);
    expect(auth.userinfo).toHaveBeenCalledTimes(2);
    expect(auth.refresh).toHaveBeenCalledTimes(2);
    // The second delay is twice the first.
    clock.t += SESSION_BACKOFF_BASE_MS * 2 - 1;
    await expect(readLiveClaim(auth, session, clock)).rejects.toThrow(SESSION_BACKING_OFF);
    expect(auth.userinfo).toHaveBeenCalledTimes(2);
  });

  it("the_waits_between_rounds_are_the_stated_schedule_and_sit_at_the_cap", async () => {
    const auth = deadAuth(NETWORK);
    const session = newClaimSession();
    const clock = manualClock();
    const waits: number[] = [];
    await readLiveClaim(auth, session, clock).catch(() => {});
    while (!session.recovery.ended) {
      const wait = session.recovery.notBefore - clock.t;
      waits.push(wait);
      // One millisecond short of the wait: still refused locally, no request.
      clock.t += wait - 1;
      const before = auth.refresh.mock.calls.length;
      await expect(readLiveClaim(auth, session, clock)).rejects.toThrow(SESSION_BACKING_OFF);
      expect(auth.refresh).toHaveBeenCalledTimes(before);
      clock.t += 1;
      await readLiveClaim(auth, session, clock).catch(() => {});
      expect(auth.refresh).toHaveBeenCalledTimes(before + 1);
    }
    expect(waits).toEqual(sessionRetrySchedule(1));
    expect(waits.slice(-9)).toEqual(Array(9).fill(SESSION_BACKOFF_CAP_MS));
    expect(auth.refresh).toHaveBeenCalledTimes(SESSION_RETRY_MAX);
    expect(session.recovery.ended).toBe("notUnlocked");
    // From the first failed round to giving up: 50 minutes 15 seconds.
    expect(clock.t - 1_000_000).toBe(3_015_000);
  });

  it("ends the session after SESSION_RETRY_MAX rounds however often it is called", async () => {
    for (const failure of [VAULT_LOCKED, NETWORK]) {
      const auth = deadAuth(failure);
      const session = newClaimSession();
      const clock = manualClock();
      // A caller every 2 s for an hour (the rounds are over within 51 minutes).
      for (let i = 0; i < 1_800; i++) {
        await readLiveClaim(auth, session, clock).catch(() => {});
        clock.t += 2_000;
      }
      expect(auth.userinfo).toHaveBeenCalledTimes(SESSION_RETRY_MAX);
      expect(auth.refresh).toHaveBeenCalledTimes(SESSION_RETRY_MAX);
      expect(session.recovery.ended).toBe("notUnlocked");
      await expect(readLiveClaim(auth, session, clock)).rejects.toThrow(SESSION_ENDED);
    }
  });

  it("a refresh that works but still reads 401 is a failed round as well", async () => {
    const auth = { ...deadAuth(DECLINED), refresh: vi.fn(async () => CLAIM) };
    const session = newClaimSession();
    const clock = manualClock();
    for (let i = 0; i < 1_800; i++) {
      await readLiveClaim(auth, session, clock).catch(() => {});
      clock.t += 2_000;
    }
    expect(auth.refresh).toHaveBeenCalledTimes(SESSION_RETRY_MAX);
    expect(auth.userinfo).toHaveBeenCalledTimes(SESSION_RETRY_MAX * 2);
    // Given up, not refused: the token endpoint granted every refresh, so nothing is erased.
    expect(session.recovery.ended).toBe("notUnlocked");
  });

  it("two callers that share one failed refresh count one round", async () => {
    const auth = deadAuth(VAULT_LOCKED);
    const session = newClaimSession();
    const clock = manualClock();
    await Promise.allSettled([readLiveClaim(auth, session, clock), readLiveClaim(auth, session, clock)]);
    expect(auth.refresh).toHaveBeenCalledTimes(1);
    expect(session.recovery.failures).toBe(1);
  });
});

describe("readLiveClaim: recovery clears", () => {
  it("a read that works clears the count", async () => {
    let dead = true;
    const auth = {
      userinfo: vi.fn(async (): Promise<AuthStatus> => {
        if (dead) throw UNAUTHORIZED;
        return CLAIM;
      }),
      refresh: vi.fn(async (): Promise<AuthStatus> => {
        throw VAULT_LOCKED;
      }),
      logout: vi.fn(async () => {}),
    };
    const session = newClaimSession();
    const clock = manualClock();
    await readLiveClaim(auth, session, clock).catch(() => {});
    clock.t += SESSION_BACKOFF_BASE_MS;
    await readLiveClaim(auth, session, clock).catch(() => {});
    expect(session.recovery.failures).toBe(2);
    dead = false; // the member unlocked the vault and a refresh elsewhere renewed the session
    clock.t += SESSION_BACKOFF_BASE_MS * 2;
    await expect(readLiveClaim(auth, session, clock)).resolves.toEqual(CLAIM);
    expect(session.recovery.failures).toBe(0);
    expect(session.recovery.notBefore).toBe(0);
  });

  it("a sign-in clears an ended session", async () => {
    const auth = deadAuth(DECLINED);
    const session = newClaimSession();
    const clock = manualClock();
    await readLiveClaim(auth, session, clock).catch(() => {});
    expect(session.recovery.ended).toBe("ended");
    resetSessionRecovery(session);
    expect(session.recovery).toEqual({ failures: 0, notBefore: 0, ended: null, prompted: false, lastRound: null, wiping: null });
    const healthy = { userinfo: vi.fn(async () => CLAIM), refresh: vi.fn(async () => CLAIM), logout: vi.fn(async () => {}) };
    await expect(readLiveClaim(healthy, session, clock)).resolves.toEqual(CLAIM);
  });

  it("an offline read (not a 401) is thrown unchanged and counts nothing", async () => {
    const auth = { userinfo: vi.fn(async (): Promise<AuthStatus> => { throw OFFLINE_READ; }), refresh: vi.fn(async () => CLAIM), logout: vi.fn(async () => {}) };
    const session = newClaimSession();
    await expect(readLiveClaim(auth, session, manualClock())).rejects.toBe(OFFLINE_READ);
    expect(auth.refresh).not.toHaveBeenCalled();
    expect(session.recovery.failures).toBe(0);
  });

  it("the local refusals carry no token and no claim", () => {
    for (const text of [SESSION_ENDED, SESSION_BACKING_OFF]) {
      expect(text).toMatch(/^auth: /);
      expect(text).not.toMatch(/eyJ|bearer|token=/i);
    }
  });
});
