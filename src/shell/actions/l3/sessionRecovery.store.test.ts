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
// nothing is asked of the authority after that, and a sign-in starts clean. And what may end it:
// only the token endpoint's refusal ends a session at once and erases the sealed one; any other
// failed refresh is waited out for tens of minutes and, if it never recovers, the member is put on
// the prompt with the sealed session left in core.
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

/** A failed refresh as it crosses the bridge: core's kind plus its text (kit oidc.rs RefreshFailure). */
function failure(kind: string, message: string): Error {
  return Object.assign(new Error(message), { kind });
}

/** The kit's AuthError texts (kit/src/oidc.rs Display). */
const UNAUTHORIZED = "auth: session expired or not authorized — sign in again";
/** The token endpoint answered invalid_grant: the one refusal. */
const DECLINED = failure("refused", "auth: token exchange rejected: the authority declined this session");
const VAULT_LOCKED = failure("locked", "auth: custody vault locked or unavailable");
/** Refresh failures that are not a refusal (see sessionRecovery.test.ts for the full list). */
const NOT_A_REFUSAL: [string, unknown][] = [
  ["no answer from the token endpoint", failure("transient", "auth: could not reach the authority")],
  ["HTTP 503", failure("transient", "auth: the authority rejected the request (HTTP 503)")],
  ["HTTP 429", failure("transient", "auth: the authority rejected the request (HTTP 429)")],
  ["HTTP 400 that is not invalid_grant", failure("transient", "auth: the authority rejected the request (HTTP 400)")],
  ["an answer that fails a check", failure("invalid", "auth: id_token validation failed")],
  ["overtaken by a sign-out", failure("notSignedIn", "auth: not signed in")],
  ["the invoke timed out", new Error("invoke auth_refresh timed out after 12000 ms")],
  ["plain text from an older core (ambiguous)", "auth: token exchange rejected"],
];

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
const authority = { expired: false, refreshError: null as unknown, claim: PENDING as typeof PENDING };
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
/**
 * Core's auth_refresh (L0-WP29): the refresh token is a custody slot, so core opens a locked vault
 * for the refresh alone and locks it again. `vault.locked` is therefore the same after as before.
 */
const refreshMock = vi.fn(async () => {
  if (vault.locked && !vault.keychainOk) throw VAULT_LOCKED;
  if (authority.refreshError) throw authority.refreshError;
  authority.expired = false;
  return authority.claim;
});
/** How long the member spends in the browser before core seals the new session. */
const BROWSER_MS = 1_000;
const loginMock = vi.fn(async () => {
  await new Promise((r) => setTimeout(r, BROWSER_MS));
  if (vault.locked) throw "auth: custody vault locked or unavailable"; // core cannot seal the new refresh token: fails closed
  authority.expired = false;
  authority.refreshError = null;
  return authority.claim;
});
const logoutMock = vi.fn(async () => {});
const NO_GRANT = { attributedStakeWei: "0", stakeRequirementWei: "1", hasSbt: false };
/** The membership grant on chain: the SBT and the full requirement attributed. */
const GRANTED = { attributedStakeWei: "32", stakeRequirementWei: "32", hasSbt: true };
const chain = { grant: NO_GRANT };
const grantStatusMock = vi.fn(async (_a: string) => chain.grant);

vi.mock("../../../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    membership: {
      checkout: async () => {},
      grantStatus: (a: string) => grantStatusMock(a),
      signerHealth: async () => ({ signerReady: true }),
    },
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
import { SESSION_BACKOFF_CAP_MS, SESSION_RETRY_MAX } from "./membership";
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
  chain.grant = NO_GRANT;
  authResume.set({ authResume: "signedIn", ended: null });
  localStorage.clear();
});
afterEach(() => {
  vi.useRealTimers();
});

describe("core#1754: the S2 identity poll on a session the authority no longer accepts", () => {
  it("the report: the token expired and the vault auto-locked. One refresh, the poll carries on, the vault is left locked", async () => {
    const store = memberAtS2();
    store.onS2Start();
    authority.expired = true;
    vault.locked = true;
    await vi.advanceTimersByTimeAsync(5_000);
    expect(refreshMock).toHaveBeenCalledTimes(1);
    expect(userinfoMock).toHaveBeenCalledTimes(2); // the 401, then the read with the renewed session
    expect(store.state.signedIn).toBe(true);
    expect(logoutMock).not.toHaveBeenCalled();
    // The refresh is core's business (it opens the vault for the refresh alone and locks it
    // again): a read from a timer asks for no unlock from this side and leaves the vault locked.
    expect(ensureUnlockedMock).not.toHaveBeenCalled();
    expect(vault.locked).toBe(true);
    // A healthy session is not refreshed again.
    await vi.advanceTimersByTimeAsync(60_000);
    expect(ensureUnlockedMock).not.toHaveBeenCalled();
    expect(refreshMock).toHaveBeenCalledTimes(1);
  });

  it("a_vault_that_stays_locked_is_retried_for_tens_of_minutes_then_the_prompt_and_the_sealed_session_is_kept", async () => {
    const store = memberAtS2();
    store.onS2Start();
    expect(store.state.s2).toBe("pending");
    // The node is left open: the access token expires, the custody vault has auto-locked, and the
    // keychain cannot unlock it (a reset keychain, or a prompt nobody answers).
    authority.expired = true;
    vault.locked = true;
    vault.keychainOk = false;
    // Ten minutes in, the member is still signed in: this is not given up in about a minute.
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    expect(store.state.signedIn).toBe(true);
    expect(authResume.get()).toEqual({ authResume: "signedIn", ended: null });
    expect(refreshMock.mock.calls.length).toBeGreaterThanOrEqual(6);
    expect(refreshMock.mock.calls.length).toBeLessThan(SESSION_RETRY_MAX);
    // Reads keep coming (the S2 poll, then the member's own actions) until the rounds are used up.
    await vi.advanceTimersByTimeAsync(50 * 60_000);
    for (let i = 0; i < SESSION_RETRY_MAX && store.state.signedIn; i++) {
      await vi.advanceTimersByTimeAsync(SESSION_BACKOFF_CAP_MS);
      await store.authUserinfo().catch(() => {});
    }
    expect(userinfoMock).toHaveBeenCalledTimes(SESSION_RETRY_MAX);
    expect(refreshMock).toHaveBeenCalledTimes(SESSION_RETRY_MAX);
    expect(store.state.signedIn).toBe(false);
    expect(store.state.authEmail).toBeNull();
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: "notUnlocked" });
    // Nothing says the authority gave this session up, so it is NOT erased or revoked in core:
    // the sealed session stays for the next launch, as when a launch resume cannot run.
    expect(logoutMock).not.toHaveBeenCalled();
    expect(storeInternals(store).claimSession.recovery.wiping).toBeNull();
    // Nothing more is asked of the authority, for as long as the app stays open.
    await vi.advanceTimersByTimeAsync(24 * HOUR);
    await store.authUserinfo().catch(() => {});
    expect(userinfoMock).toHaveBeenCalledTimes(SESSION_RETRY_MAX);
    expect(refreshMock).toHaveBeenCalledTimes(SESSION_RETRY_MAX);
    expect(logoutMock).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("one_failed_refresh_that_is_not_a_refusal_leaves_the_member_signed_in_and_the_session_intact", async () => {
    for (const [name, err] of NOT_A_REFUSAL) {
      refreshMock.mockClear();
      logoutMock.mockClear();
      authResume.set({ authResume: "signedIn", ended: null });
      const store = memberAtS2();
      store.onS2Start();
      authority.expired = true;
      authority.refreshError = err;
      await vi.advanceTimersByTimeAsync(5_000);
      expect(refreshMock, name).toHaveBeenCalledTimes(1);
      expect(store.state.signedIn, name).toBe(true);
      expect(store.state.authEmail, name).toBe("m@example.invalid");
      expect(authResume.get(), name).toEqual({ authResume: "signedIn", ended: null });
      expect(logoutMock, name).not.toHaveBeenCalled();
      expect(storeInternals(store).claimSession.recovery.ended, name).toBeNull();
      // The token endpoint comes back a few minutes later: the same session carries on.
      await vi.advanceTimersByTimeAsync(3 * 60_000);
      expect(store.state.signedIn, name).toBe(true);
      authority.refreshError = null;
      await vi.advanceTimersByTimeAsync(SESSION_BACKOFF_CAP_MS);
      expect(store.state.signedIn, name).toBe(true);
      expect(authority.expired, name).toBe(false); // a later refresh renewed it
      expect(logoutMock, name).not.toHaveBeenCalled();
      expect(storeInternals(store).claimSession.recovery.failures, name).toBe(0);
      store.setState({ signedIn: false }); // stop this store's poll before the next case
      await vi.advanceTimersByTimeAsync(60_000);
    }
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

describe("core#1754: the chain grant read does not depend on the claim read beside it", () => {
  it("the_membership_poll_settles_on_the_chain_grant_while_the_claim_read_is_refused", async () => {
    const store = memberAtS2();
    store.setState({ stage: "s3", s2: "verified", s3: "paying" });
    // The session is in a waited round: every claim read is refused (locally, or by the authority).
    authority.expired = true;
    authority.refreshError = failure("transient", "auth: could not reach the authority");
    storeInternals(store).pollMembership();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(grantStatusMock).toHaveBeenCalled();
    expect(store.state.s3).toBe("paying"); // no grant yet: nothing is made up
    // The grant lands on chain. The claim read is still failing.
    chain.grant = GRANTED;
    await vi.advanceTimersByTimeAsync(5_000);
    expect(store.state.s3).toBe("settled");
    expect(store.state.signedIn).toBe(true);
  });

  it("the_grant_poll_settles_on_the_chain_grant_while_the_claim_read_is_refused", async () => {
    const store = memberAtS2();
    store.setState({ stage: "s5", s2: "verified", s3: "settled", s5: "settling" });
    authority.expired = true;
    authority.refreshError = failure("transient", "auth: could not reach the authority");
    storeInternals(store).pollGrant();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(store.state.s5).toBe("settling");
    expect(store.state.hasGrant).toBeFalsy();
    chain.grant = GRANTED;
    await vi.advanceTimersByTimeAsync(5_000);
    expect(store.state.s5).toBe("settled");
    expect(store.state.hasGrant).toBe(true);
    expect(store.state.hasSbt).toBe(true);
  });

  it("a_failed_chain_read_still_settles_nothing", async () => {
    const store = memberAtS2();
    store.setState({ stage: "s3", s2: "verified", s3: "paying" });
    grantStatusMock.mockRejectedValue(new Error("rpc: unreachable"));
    storeInternals(store).pollMembership();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(store.state.s3).toBe("paying");
    grantStatusMock.mockImplementation(async (_a: string) => chain.grant);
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
    expect(storeInternals(store).claimSession.recovery).toEqual({ failures: 0, notBefore: 0, ended: null, prompted: false, lastRound: null, wiping: null });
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

  it("a_session_that_was_only_given_up_has_no_wipe_to_wait_for_and_the_sign_in_goes_straight_to_core", async () => {
    const store = memberAtS2();
    authority.expired = true;
    authority.refreshError = failure("transient", "auth: could not reach the authority");
    for (let i = 0; i < SESSION_RETRY_MAX; i++) {
      await store.authUserinfo().catch(() => {});
      await vi.advanceTimersByTimeAsync(SESSION_BACKOFF_CAP_MS);
    }
    expect(store.state.signedIn).toBe(false);
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: "notUnlocked" });
    expect(logoutMock).not.toHaveBeenCalled();
    const login = store.authLogin();
    expect(loginMock).toHaveBeenCalledTimes(1); // in the same tick: Cancel has a wait to cancel
    await vi.advanceTimersByTimeAsync(BROWSER_MS);
    await login;
    expect(store.state.signedIn).toBe(true);
    expect(logoutMock).not.toHaveBeenCalled();
    expect(authResume.get()).toEqual({ authResume: "signedIn", ended: null });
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
