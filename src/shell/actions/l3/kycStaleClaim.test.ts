// CORE-ONBOARD-064 (TIER-064 finding): a none / revoked / expired KYC claim clears a stale local
// "pending" (and a stale "verified"); a verification this session just started keeps its
// "pending" while identity has not decided it.
import { beforeEach, describe, expect, it } from "vitest";
import { applyAuthStatus, s2FromKycClaim } from "./auth";
import { clearKycStarted, KYC_IN_FLIGHT_MS, kycStartInFlight, markKycStarted } from "./kycInFlight";
import { store } from "../../store";

const claim = (kycStatus: string | null) => ({
  signedIn: true,
  sub: "sub-kyc-stale",
  email: "member@example.test",
  tier: null,
  org: null,
  role: null,
  kycStatus,
});

beforeEach(() => {
  localStorage.clear();
  clearKycStarted(store);
  store.setState({ signedIn: false, s2: "none" });
});

describe("s2FromKycClaim", () => {
  it("maps the decided states as before", () => {
    expect(s2FromKycClaim("verified", "none", false)).toBe("verified");
    expect(s2FromKycClaim("pending", "none", false)).toBe("pending");
    expect(s2FromKycClaim("failed", "pending", false)).toBe("failed");
    expect(s2FromKycClaim("review", "pending", false)).toBe("review");
  });

  it("revoked and expired always ask for a new verification", () => {
    for (const cur of ["pending", "verified", "none", "failed", "review"] as const) {
      expect(s2FromKycClaim("revoked", cur, true)).toBe("none");
      expect(s2FromKycClaim("expired", cur, false)).toBe("none");
    }
  });

  it("none clears a stale pending and a stale verified", () => {
    expect(s2FromKycClaim("none", "pending", false)).toBe("none");
    expect(s2FromKycClaim("none", "verified", false)).toBe("none");
    expect(s2FromKycClaim("none", "verified", true)).toBe("none");
  });

  it("none keeps the pending of a verification still in flight in this session", () => {
    expect(s2FromKycClaim("none", "pending", true)).toBe("pending");
  });

  it("none leaves failed and review alone", () => {
    expect(s2FromKycClaim("none", "failed", false)).toBe("failed");
    expect(s2FromKycClaim("none", "review", false)).toBe("review");
  });

  it("a missing or unknown claim keeps the local state", () => {
    expect(s2FromKycClaim(null, "pending", false)).toBe("pending");
    expect(s2FromKycClaim(undefined, "verified", false)).toBe("verified");
    expect(s2FromKycClaim("something-new", "pending", false)).toBe("pending");
  });
});

describe("kycStartInFlight", () => {
  it("is true only inside the poll's bound after a start in this session", () => {
    expect(kycStartInFlight(store, 1_000)).toBe(false);
    markKycStarted(store, 1_000);
    expect(kycStartInFlight(store, 1_000)).toBe(true);
    expect(kycStartInFlight(store, 1_000 + KYC_IN_FLIGHT_MS - 1)).toBe(true);
    expect(kycStartInFlight(store, 1_000 + KYC_IN_FLIGHT_MS)).toBe(false);
    expect(kycStartInFlight(store, 999), "a clock that went back is not in flight").toBe(false);
    clearKycStarted(store);
    expect(kycStartInFlight(store, 1_000)).toBe(false);
  });
});

describe("applyAuthStatus folds the claim through s2FromKycClaim", () => {
  it("a persisted pending from an earlier session is cleared by none", () => {
    store.setState({ s2: "pending" });
    applyAuthStatus(store, claim("none"));
    expect(store.state.s2).toBe("none");
  });

  it("a pending started in this session survives none", () => {
    store.setState({ s2: "pending" });
    markKycStarted(store);
    applyAuthStatus(store, claim("none"));
    expect(store.state.s2).toBe("pending");
  });

  it("revoked clears verified", () => {
    store.setState({ s2: "verified" });
    applyAuthStatus(store, claim("revoked"));
    expect(store.state.s2).toBe("none");
  });

  it("expired clears pending", () => {
    store.setState({ s2: "pending" });
    applyAuthStatus(store, claim("expired"));
    expect(store.state.s2).toBe("none");
  });

  it("a claim with no kyc_status keeps pending", () => {
    store.setState({ s2: "pending" });
    applyAuthStatus(store, claim(null));
    expect(store.state.s2).toBe("pending");
  });
});
