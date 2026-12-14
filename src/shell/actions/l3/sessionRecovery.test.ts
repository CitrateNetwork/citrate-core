// L3-WP19c (core#1754): a session the authority no longer accepts is recovered once, then left alone.
//
// The report: one install called the identity authority's /me (the kit's `auth_userinfo`) about
// every 2 s, each call a 401, with no end. Under test here is the policy readLiveClaim applies for
// every caller of the live claim:
//   - a 401 gets ONE silent refresh and one more read (L3-WP19, unchanged);
//   - a refresh the authority declines ends the session at once: no later call reaches the authority;
//   - a refresh that fails for another reason (the custody vault is locked, the network is down)
//     backs off, doubling up to a cap with jitter, and after SESSION_RETRY_MAX rounds ends the session;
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
} from "./membership";
import type { AuthStatus } from "../../../bridge/types";

/** The kit's AuthError texts (kit/src/oidc.rs Display). */
const UNAUTHORIZED = "auth: session expired or not authorized — sign in again";
const DECLINED = "auth: token exchange rejected";
const VAULT_LOCKED = "auth: custody vault locked or unavailable";
const NETWORK = "auth: could not reach the authority";

const CLAIM: AuthStatus = { signedIn: true, sub: "s", tier: "commercial", org: null, role: null, kycStatus: null, walletAddr: null, expiresAt: null, email: null };

/** A clock the test moves by hand; `random: 1` asks for the whole (unjittered) delay. */
function manualClock(random = 1) {
  const c = { t: 1_000_000, now: () => c.t, random: () => random };
  return c;
}

function deadAuth(refreshError: string) {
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

  it("the bound is small", () => {
    expect(SESSION_RETRY_MAX).toBeGreaterThanOrEqual(2);
    expect(SESSION_RETRY_MAX).toBeLessThanOrEqual(6);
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

  it("a 4xx from the token endpoint is a decline too", async () => {
    const auth = deadAuth("auth: the authority rejected the request (HTTP 400)");
    const session = newClaimSession();
    await expect(readLiveClaim(auth, session, manualClock())).rejects.toBeDefined();
    expect(session.recovery.ended).toBe("ended");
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

  it("ends the session after SESSION_RETRY_MAX rounds however often it is called", async () => {
    for (const failure of [VAULT_LOCKED, NETWORK]) {
      const auth = deadAuth(failure);
      const session = newClaimSession();
      const clock = manualClock();
      // A caller every 2 s for an hour (the rounds are over in the first minutes).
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
    expect(session.recovery.ended).toBe("ended");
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
    expect(session.recovery).toEqual({ failures: 0, notBefore: 0, ended: null, lastRound: null, wiping: null });
    const healthy = { userinfo: vi.fn(async () => CLAIM), refresh: vi.fn(async () => CLAIM), logout: vi.fn(async () => {}) };
    await expect(readLiveClaim(healthy, session, clock)).resolves.toEqual(CLAIM);
  });

  it("an offline read (not a 401) is thrown unchanged and counts nothing", async () => {
    const auth = { userinfo: vi.fn(async (): Promise<AuthStatus> => { throw NETWORK; }), refresh: vi.fn(async () => CLAIM), logout: vi.fn(async () => {}) };
    const session = newClaimSession();
    await expect(readLiveClaim(auth, session, manualClock())).rejects.toBe(NETWORK);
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
