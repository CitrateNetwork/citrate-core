import { afterEach, expect, it, vi } from "vitest";
import { bridge } from "../bridge";
import { store } from "./store";
import { storeInternals } from "./storeInternals";
import { applyAuthStatus, endSession } from "./actions/l3/auth";

const link = "citrate://invite?g=g&t=private";
const signIn = (sub: string) => applyAuthStatus(store, { signedIn: true, sub, tier: null, role: null, org: null, kycStatus: null });
afterEach(() => { vi.restoreAllMocks(); });

it("keeps a deep link through first login and same-account refresh, clears it on account change", () => {
  store.setState({ signedIn: false, authSub: null, stage: "s1" });
  store.handleDeepLink(link);
  signIn("one");
  expect(store.state.inviteLink).toBe(link);
  signIn("one");
  expect(store.state.inviteLink).toBe(link);
  signIn("two");
  expect(store.state.inviteLink).toBeNull();
});

it.each(["expiry", "logout"])("clears an invite on %s even if setup is done", async transition => {
  signIn("one");
  store.setState({ stage: "done", inviteLink: link });
  expect(store.canJoinNow()).toBe(true);
  vi.spyOn(bridge.auth, "logout").mockResolvedValue(undefined);
  storeInternals(store).claimSession.recovery.prompted = false;
  if (transition === "expiry") endSession(store, "notUnlocked");
  else await store.authLogout();
  expect(store.state.inviteLink).toBeNull();
  expect(store.canJoinNow()).toBe(false);
});
