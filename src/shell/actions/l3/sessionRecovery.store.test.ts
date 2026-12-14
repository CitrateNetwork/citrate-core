// L3-WP19c (core#1754): through the store, a session the authority no longer accepts stops every
// poll and puts the member on the sign-in prompt.
//
// The report (identity access log, 2026-12-14): one Core install called /me about every 2 s, every
// call a 401, for hours. What allowed it:
//   - the S2 identity poll (pollKyc) read /userinfo every 5 s for as long as S2 stayed "pending",
//     with no bound, no stop on a failed read, and one more chain of ticks for every "Start
//     verification" (nothing kept it to a single poll);
//   - it read through store.authUserinfo, which never renewed an expired access token, so once the
//     hour-long token expired every tick was a 401 and S2 could never leave "pending";
//   - even a caller that did renew (the entitlement poll, L3-WP19) could not: the refresh token is a
//     custody slot, and the vault locks itself 30 minutes after it was unlocked while the access
//     token lasts an hour, so on an app left open the refresh met a locked vault every time;
//   - nothing told the member: the app kept showing "Verification in progress".
// Under test: the calls are bounded, the session ends signed out with the sign-in prompt saying why,
// nothing is asked of the authority after that, and a sign-in starts clean.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

/** The kit's AuthError texts (kit/src/oidc.rs Display). */
const UNAUTHORIZED = "auth: session expired or not authorized — sign in again";
const DECLINED = "auth: token exchange rejected";
const VAULT_LOCKED = "auth: custody vault locked or unavailable";

const PENDING = {
  signedIn: true,
  sub: "usr_x",
  tier: null as string | null,
  org: null,
  role: "member",
  kycStatus: "pending" as string | null,
  walletAddr: "0xabc",
  expiresAt: null as string | null,
  email: "m@example.invalid",
};

/** What the authority does: `expired` makes /userinfo answer 401; `refreshError` fails the refresh. */
const authority = { expired: false, refreshError: null as string | null, claim: PENDING as typeof PENDING };
/** The custody vault in core: locked after the auto-lock window; the keychain unlocks it, or cannot. */
const vault = { locked: false, keychainOk: true };

const userinfoMock = vi.fn(async () => {
  if (authority.expired) throw UNAUTHORIZED;
  return authority.claim;
});
const ensureUnlockedMock = vi.fn(async () => {
  if (!vault.keychainOk) throw "custody: device secret unavailable";
  vault.locked = false;
  return { unlocked: true, autolockMins: 30 };
});
const refreshMock = vi.fn(async () => {
  if (vault.locked) throw VAULT_LOCKED; // the refresh token is a custody slot
  if (authority.refreshError) throw authority.refreshError;
  authority.expired = false;
  return authority.claim;
});
/** How long the member spends in the browser before core seals the new session. */
const BROWSER_MS = 1_000;
const loginMock = vi.fn(async () => {
  await new Promise((r) => setTimeout(r, BROWSER_MS));
  if (vault.locked) throw VAULT_LOCKED; // core cannot seal the new refresh token: fails closed
  authority.expired = false;
  authority.refreshError = null;
  return authority.claim;
});
const logoutMock = vi.fn(async () => {});
const grantStatusMock = vi.fn(async (_a: string) => ({ attributedStakeWei: "0", stakeRequirementWei: "1", hasSbt: false }));

vi.mock("../../../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    membership: { checkout: async () => {}, grantStatus: (a: string) => grantStatusMock(a) },
    auth: {
      status: async () => ({ signedIn: false }),
      userinfo: () => userinfoMock(),
      refresh: () => refreshMock(),
      login: () => loginMock(),
      cancelLogin: async () => false,
      logout: () => logoutMock(),
    },
    custody: {
      status: async () => ({ unlocked: !vault.locked, autolockMins: 30 }),
      ensureUnlocked: () => ensureUnlockedMock(),
    },
  },
}));

vi.mock("../../../bridge/mode", () => ({
  BRIDGE_MODE: "tauri",
  assertSimAllowed: () => {},
}));

import { Store, ENTITLEMENT_POLL_MAX_MS } from "../../store";
import { storeInternals } from "../../storeInternals";
import { authResume } from "../../session/resume";
import { SESSION_RETRY_MAX } from "./membership";
import { KYC_POLL_MAX_ATTEMPTS } from "./onboarding";

const HOUR = 60 * 60_000;

/** A signed-in member on the identity step of onboarding. */
function memberAtS2(): Store {
  const store = new Store();
  store.setState({ signedIn: true, authEmail: "m@example.invalid", walletAddr: "0xabc", tier: "free", entitlement: "lapsed", s2: "none", stage: "s2" });
  return store;
}

beforeEach(() => {
  vi.useFakeTimers();
  for (const m of [userinfoMock, refreshMock, loginMock, logoutMock, grantStatusMock, ensureUnlockedMock]) m.mockClear();
  vault.locked = false;
  vault.keychainOk = true;
  authority.expired = false;
  authority.refreshError = null;
  authority.claim = PENDING;
  authResume.set({ authResume: "signedIn", ended: null });
  localStorage.clear();
});
afterEach(() => {
  vi.useRealTimers();
});

describe("core#1754: the S2 identity poll on a session the authority no longer accepts", () => {
  it("the report: the token expired and the vault auto-locked. The vault is unlocked, one refresh, the poll carries on", async () => {
    const store = memberAtS2();
    store.onS2Start();
    authority.expired = true;
    vault.locked = true;
    await vi.advanceTimersByTimeAsync(5_000);
    expect(ensureUnlockedMock).toHaveBeenCalledTimes(1);
    expect(refreshMock).toHaveBeenCalledTimes(1);
    expect(ensureUnlockedMock.mock.invocationCallOrder[0]).toBeLessThan(refreshMock.mock.invocationCallOrder[0]);
    expect(userinfoMock).toHaveBeenCalledTimes(2); // the 401, then the read with the renewed session
    expect(store.state.signedIn).toBe(true);
    expect(store.state.custodyLock).toBe("unlocked");
    expect(logoutMock).not.toHaveBeenCalled();
    // A healthy session is not unlocked or refreshed again.
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ensureUnlockedMock).toHaveBeenCalledTimes(1);
    expect(refreshMock).toHaveBeenCalledTimes(1);
  });

  it("a vault that stays locked: a bounded number of reads, then signed out with the prompt", async () => {
    const store = memberAtS2();
    store.onS2Start();
    expect(store.state.s2).toBe("pending");
    // The node is left open: the access token expires, the custody vault has auto-locked, and the
    // keychain cannot unlock it (a reset keychain).
    authority.expired = true;
    vault.locked = true;
    vault.keychainOk = false;
    await vi.advanceTimersByTimeAsync(HOUR);
    expect(userinfoMock.mock.calls.length).toBeLessThanOrEqual(SESSION_RETRY_MAX);
    expect(refreshMock.mock.calls.length).toBeLessThanOrEqual(SESSION_RETRY_MAX);
    expect(store.state.signedIn).toBe(false);
    expect(store.state.authEmail).toBeNull();
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: "notUnlocked" });
    // The stale session is cleared in core too (best effort), once.
    expect(logoutMock).toHaveBeenCalledTimes(1);
    // Nothing more is asked of the authority, for as long as the app stays open.
    const reads = userinfoMock.mock.calls.length;
    const refreshes = refreshMock.mock.calls.length;
    await vi.advanceTimersByTimeAsync(24 * HOUR);
    expect(userinfoMock).toHaveBeenCalledTimes(reads);
    expect(refreshMock).toHaveBeenCalledTimes(refreshes);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("a refresh the authority declines: one read, one refresh, then the prompt", async () => {
    const store = memberAtS2();
    store.onS2Start();
    authority.expired = true;
    authority.refreshError = DECLINED;
    await vi.advanceTimersByTimeAsync(HOUR);
    expect(userinfoMock).toHaveBeenCalledTimes(1);
    expect(refreshMock).toHaveBeenCalledTimes(1);
    expect(store.state.signedIn).toBe(false);
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: "ended" });
    expect(logoutMock).toHaveBeenCalledTimes(1);
  });

  it("an expired access token alone is renewed once and the poll carries on (no sign-out)", async () => {
    const store = memberAtS2();
    store.onS2Start();
    authority.expired = true; // the refresh works
    await vi.advanceTimersByTimeAsync(5_000);
    expect(refreshMock).toHaveBeenCalledTimes(1);
    expect(store.state.signedIn).toBe(true);
    authority.claim = { ...PENDING, kycStatus: "verified" };
    await vi.advanceTimersByTimeAsync(5_000);
    expect(store.state.s2).toBe("verified");
    expect(logoutMock).not.toHaveBeenCalled();
  });

  it("starting verification again does not add a second poll", async () => {
    const store = memberAtS2();
    store.onS2Start();
    store.onS2Start();
    store.onS2Start();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(userinfoMock).toHaveBeenCalledTimes(12); // one read per 5 s, not three
  });

  it("a healthy session that stays pending is polled a bounded number of times", async () => {
    const store = memberAtS2();
    store.onS2Start();
    await vi.advanceTimersByTimeAsync(48 * HOUR);
    expect(store.state.s2).toBe("pending");
    expect(userinfoMock).toHaveBeenCalledTimes(KYC_POLL_MAX_ATTEMPTS);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("the poll stops when the member signs out", async () => {
    const store = memberAtS2();
    store.onS2Start();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(userinfoMock).toHaveBeenCalledTimes(1);
    store.setState({ signedIn: false });
    await vi.advanceTimersByTimeAsync(HOUR);
    expect(userinfoMock).toHaveBeenCalledTimes(1);
  });
});

describe("core#1754: the other readers of the live claim", () => {
  it("the post-checkout entitlement poll ends the session the same way and stops", async () => {
    const store = memberAtS2();
    store.setState({ stage: "done", s2: "verified" });
    authority.expired = true;
    authority.refreshError = DECLINED;
    store.startEntitlementPoll();
    await vi.advanceTimersByTimeAsync(ENTITLEMENT_POLL_MAX_MS + HOUR);
    expect(userinfoMock).toHaveBeenCalledTimes(1);
    expect(refreshMock).toHaveBeenCalledTimes(1);
    expect(store.state.signedIn).toBe(false);
    expect(store.entitlementPollActive()).toBe(false);
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: "ended" });
  });

  it("a payout check on an ended session asks the authority nothing", async () => {
    const store = memberAtS2();
    authority.expired = true;
    authority.refreshError = DECLINED;
    await expect(store.assertPayoutKyc("Claiming")).resolves.toBe(false);
    expect(store.state.signedIn).toBe(false);
    const reads = userinfoMock.mock.calls.length;
    await expect(store.assertPayoutKyc("Claiming")).resolves.toBe(false);
    expect(userinfoMock).toHaveBeenCalledTimes(reads);
  });
});

describe("core#1754: signing in again starts clean", () => {
  it("a successful sign-in clears the ended state and the live claim reads again", async () => {
    const store = memberAtS2();
    store.onS2Start();
    authority.expired = true;
    authority.refreshError = DECLINED;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(store.state.signedIn).toBe(false);
    expect(storeInternals(store).claimSession.recovery.ended).toBe("ended");

    userinfoMock.mockClear();
    ensureUnlockedMock.mockClear();
    vault.locked = true; // the app sat on the prompt past the auto-lock window
    const login = store.authLogin();
    await vi.advanceTimersByTimeAsync(0); // the ended session's wipe had settled: nothing to wait for
    // Core is asked, and the unlock runs alongside (it is not waited for).
    expect(loginMock).toHaveBeenCalledTimes(1);
    expect(ensureUnlockedMock).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(BROWSER_MS);
    await login;
    expect(store.state.signedIn).toBe(true);
    expect(store.state.authEmail).toBe("m@example.invalid");
    expect(authResume.get()).toEqual({ authResume: "signedIn", ended: null });
    expect(storeInternals(store).claimSession.recovery).toEqual({ failures: 0, notBefore: 0, ended: null, lastRound: null, wiping: null });
    expect(userinfoMock).toHaveBeenCalledTimes(1); // the sign-in's own claim read went through
    await expect(store.authUserinfo()).resolves.toBeUndefined();
    // The identity check is still pending, so its poll is back: one poll, at its cadence.
    userinfoMock.mockClear();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(userinfoMock).toHaveBeenCalledTimes(2);
  });

  it("the sign-in waits for the ended session's wipe, so the wipe cannot end the new session", async () => {
    const store = memberAtS2();
    let releaseWipe: () => void = () => {};
    logoutMock.mockImplementationOnce(() => new Promise<void>((r) => (releaseWipe = r)));
    authority.expired = true;
    authority.refreshError = DECLINED;
    await store.authUserinfo().catch(() => {});
    expect(store.state.signedIn).toBe(false);
    const login = store.authLogin();
    await vi.advanceTimersByTimeAsync(0);
    expect(loginMock).not.toHaveBeenCalled(); // still wiping
    releaseWipe();
    await vi.advanceTimersByTimeAsync(BROWSER_MS);
    await login;
    expect(loginMock).toHaveBeenCalledTimes(1);
    expect(store.state.signedIn).toBe(true);
  });

  it("Cancel during that wait ends the sign-in before core is asked", async () => {
    const store = memberAtS2();
    let releaseWipe: () => void = () => {};
    logoutMock.mockImplementationOnce(() => new Promise<void>((r) => (releaseWipe = r)));
    authority.expired = true;
    authority.refreshError = DECLINED;
    await store.authUserinfo().catch(() => {});
    const login = store.authLogin();
    const refused = expect(login).rejects.toThrow("auth: sign-in cancelled");
    await store.cancelSignIn();
    releaseWipe();
    await refused;
    expect(loginMock).not.toHaveBeenCalled();
    expect(store.state.signedIn).toBe(false);
  });
});
