// L3-WP02 (lane L3 section 4, F-12): the persistent session, as the member sees it.
//
// The session already survives a restart: the refresh token is sealed in the custody vault and
// resumeSession (actions/l3/auth.ts) refreshes it after the custody unlock. What the member saw
// was different: `signedIn` is never persisted, so the AuthGate rendered "Sign in to continue"
// while the resume ran. Under test:
//   - in a Tauri build the resume state starts at "resuming", so the gate shows "Unlocking your
//     session" (no sign-in button) until the resume settles;
//   - a refresh the authority declines ends on "Your session ended. Sign in again.";
//   - a member who never signed in (no sealed token) gets the plain sign-in prompt, no notice;
//   - a resume that never settles is bounded: after 20 s the sign-in prompt says so;
//   - the identity fields stay out of webview storage (HIPAA: no account PII in localStorage).
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { createElement } from "react";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { readFileSync } from "node:fs";

const refreshMock = vi.fn<() => Promise<unknown>>();
vi.mock("../../bridge/mode", () => ({ BRIDGE_MODE: "tauri", assertSimAllowed: () => {} }));
vi.mock("../../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: {
      refresh: () => refreshMock(),
      status: async () => ({ signedIn: false }),
      userinfo: async () => {
        throw new Error("auth: not signed in");
      },
      logout: async () => {},
    },
    membership: {
      grantStatus: async () => {
        throw new Error("rpc: unavailable in this test");
      },
    },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
  },
}));
// The gate reads the genesis-checked network name through wagmi; no provider in a unit render.
vi.mock("../networkCompat", () => ({ useNetworkLabel: () => "Citrate test network" }));

import { authResume, initialAuthResume, resumeTimedOut, RESUME_BOUND_MS, classifyRefreshFailure } from "./resume";
import { CLEANUP_KEY, memberCleanup } from "./sensitiveData";
import { HOME_STORAGE_KEY } from "../../surfaces/orchardHomeData";
import { AuthGate } from "../AuthGate";
import { applyAuthStatus, refreshAuth, resumeSession } from "../actions/l3/auth";
import { store } from "../store";
import { PERSIST_KEYS } from "../state";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let el: HTMLDivElement;
let root: Root;
beforeEach(() => {
  el = document.createElement("div");
  document.body.appendChild(el);
  root = createRoot(el);
  refreshMock.mockReset();
  authResume.set(initialAuthResume("tauri"));
});
afterEach(() => {
  act(() => root.unmount());
  el.remove();
  vi.useRealTimers();
});

const gate = async () => {
  await act(async () => root.render(createElement(AuthGate)));
  return el.textContent ?? "";
};
const signInButton = () => Array.from(el.querySelectorAll("button")).find((b) => /continue in your browser/i.test(b.textContent ?? ""));

describe("L3-WP02 persistent session: resume state", () => {
  it("retries an owed local erase before resuming and offers another attempt without opening a session", async () => {
    localStorage.setItem(CLEANUP_KEY, "1");
    localStorage.setItem(HOME_STORAGE_KEY, "private contents");
    const remove = Storage.prototype.removeItem;
    const denied = vi.spyOn(Storage.prototype, "removeItem").mockImplementation(function (this: Storage, key) {
      if (key === HOME_STORAGE_KEY) throw new Error("private diagnostic");
      remove.call(this, key);
    });
    try {
      await resumeSession(store);
      expect(refreshMock).not.toHaveBeenCalled();
      const text = await gate();
      expect(text).toContain("Local cleanup is incomplete");
      expect(text).not.toContain("private diagnostic");
      expect(text).not.toContain("private contents");
      expect(signInButton()).toBeUndefined();
      expect(localStorage.getItem(CLEANUP_KEY)).toBe("1");
      denied.mockRestore();
      const retry = [...el.querySelectorAll("button")].find(b => b.textContent === "Retry local cleanup");
      await act(async () => retry!.click());
      expect(localStorage.getItem(HOME_STORAGE_KEY)).toBeNull();
      expect(localStorage.getItem(CLEANUP_KEY)).toBeNull();
      expect(signInButton()).toBeDefined();
      expect(refreshMock).not.toHaveBeenCalled();
    } finally {
      denied.mockRestore();
      localStorage.clear();
      act(() => memberCleanup.set({ pending: false, recorded: false }));
    }
  });

  it("does not admit a status refresh until the cleanup marker can be read", async () => {
    store.setState({ signedIn: false });
    localStorage.setItem(HOME_STORAGE_KEY, "retain on ordinary expiry");
    const read = Storage.prototype.getItem;
    const blocked = vi.spyOn(Storage.prototype, "getItem").mockImplementation(function (this: Storage, key) {
      if (key === CLEANUP_KEY) throw new Error("storage unavailable");
      return read.call(this, key);
    });
    try {
      await refreshAuth(store);
      applyAuthStatus(store, { signedIn: true, sub: "member", tier: null, role: null, org: null, kycStatus: null });
      expect(store.state.signedIn).toBe(false);
      await resumeSession(store);
      expect(refreshMock).not.toHaveBeenCalled();
      expect(await gate()).toContain("Local storage is unavailable");
      expect(signInButton()).toBeUndefined();
      blocked.mockRestore();
      const retry = [...el.querySelectorAll("button")].find(b => b.textContent === "Check local storage again");
      await act(async () => retry!.click());
      expect(localStorage.getItem(HOME_STORAGE_KEY)).toBe("retain on ordinary expiry");
      expect(signInButton()).toBeDefined();
    } finally {
      blocked.mockRestore();
      localStorage.clear();
      act(() => memberCleanup.set({ pending: false, recorded: false, unavailable: false }));
    }
  });

  it("auth_resume_state_starts_resuming_in_tauri", () => {
    expect(initialAuthResume("tauri")).toEqual({ authResume: "resuming", ended: null });
    // web-dev (sim) has no sealed session to resume and no gate.
    expect(initialAuthResume("sim")).toEqual({ authResume: "signedOut", ended: null });
    // The module's slice starts from the build's mode (mocked to Tauri here).
    expect(authResume.get().authResume).toBe("resuming");
  });

  it("gate_shows_unlocking_while_resuming", async () => {
    const text = await gate();
    expect(text).toContain("Unlocking your session");
    expect(text).not.toContain("Sign in to continue");
    expect(signInButton()).toBeUndefined();
  });

  it("gate_shows_session_ended_after_declined_refresh", async () => {
    // The authority answers invalid_grant (HTTP 400) for a revoked or expired refresh token.
    refreshMock.mockRejectedValue(new Error("auth: the authority rejected the request (HTTP 400)"));
    await resumeSession(store);
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: "ended" });
    const text = await gate();
    expect(text).toContain("Your session ended. Sign in again.");
    expect(text).toContain("Sign in to continue");
    expect(signInButton()).toBeDefined();
  });

  it("never_signed_in_shows_sign_in", async () => {
    // No sealed refresh token: the kit reports the custody slot as unavailable.
    refreshMock.mockRejectedValue(new Error("auth: custody vault locked or unavailable"));
    await resumeSession(store);
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: null });
    const text = await gate();
    expect(text).toContain("Sign in to continue");
    expect(text).not.toContain("Your session ended");
    expect(text).not.toContain("could not unlock");
    expect(signInButton()).toBeDefined();
  });

  it("resume_settles_signed_in_after_a_refresh", async () => {
    refreshMock.mockResolvedValue({ signedIn: true, sub: "usr_w2", email: "m@example.invalid", tier: "commercial", org: null, role: "member", kycStatus: null, expiresAt: null });
    await resumeSession(store);
    expect(authResume.get()).toEqual({ authResume: "signedIn", ended: null });
    expect(store.state.signedIn).toBe(true);
  });

  it("resume_is_bounded_then_offers_sign_in", async () => {
    vi.useFakeTimers();
    await gate();
    expect(el.textContent).toContain("Unlocking your session");
    await act(async () => {
      vi.advanceTimersByTime(RESUME_BOUND_MS - 1);
    });
    expect(authResume.get().authResume).toBe("resuming");
    await act(async () => {
      vi.advanceTimersByTime(1);
    });
    expect(authResume.get()).toEqual({ authResume: "signedOut", ended: "notUnlocked" });
    expect(el.textContent).toContain("We could not unlock your session");
    expect(signInButton()).toBeDefined();
  });

  it("a_timed_out_resume_never_overrides_a_settled_one", () => {
    authResume.set({ authResume: "signedIn", ended: null });
    resumeTimedOut();
    expect(authResume.get()).toEqual({ authResume: "signedIn", ended: null });
  });

  it("refresh_failures_are_classified_by_the_kit_error", () => {
    // Declined by the authority: the session is over.
    expect(classifyRefreshFailure(new Error("auth: the authority rejected the request (HTTP 400)"))).toBe("ended");
    expect(classifyRefreshFailure(new Error("auth: session expired or not authorized"))).toBe("ended");
    expect(classifyRefreshFailure(new Error("auth: token exchange rejected"))).toBe("ended");
    expect(classifyRefreshFailure(new Error("auth: id_token validation failed"))).toBe("ended");
    // No sealed session to resume: plain sign-in.
    expect(classifyRefreshFailure(new Error("auth: custody vault locked or unavailable"))).toBeNull();
    expect(classifyRefreshFailure(new Error("auth: not signed in"))).toBeNull();
    // The authority could not be reached or failed itself: the session may still be valid.
    expect(classifyRefreshFailure(new Error("auth: could not reach the authority"))).toBe("notUnlocked");
    expect(classifyRefreshFailure(new Error("auth: authority unavailable"))).toBe("notUnlocked");
    expect(classifyRefreshFailure(new Error("auth: the authority rejected the request (HTTP 503)"))).toBe("notUnlocked");
    expect(classifyRefreshFailure("something else")).toBe("notUnlocked");
  });

  it("classified_errors_are_the_kit_wording", () => {
    // classifyRefreshFailure reads the kit's AuthError text; if the kit rewords one, this fails
    // instead of the gate silently showing the wrong notice.
    const kit = readFileSync("kit/src/oidc.rs", "utf8");
    for (const msg of [
      "auth: custody vault locked or unavailable",
      "auth: not signed in",
      "auth: session expired or not authorized",
      "auth: token exchange rejected",
      "auth: id_token validation failed",
      "auth: could not reach the authority",
      "auth: authority unavailable",
      "auth: the authority rejected the request (HTTP {status})",
    ]) {
      expect(kit, msg).toContain(msg);
    }
  });

  it("identity_fields_still_not_persisted", () => {
    // Strengthens state.ts PERSIST_SCOPE (WP00 signed_in_fields_not_persisted): the identity and
    // the new resume state never reach webview storage.
    for (const k of ["signedIn", "authEmail", "authName", "authSub", "authInitials", "authResume", "ended"]) {
      expect(PERSIST_KEYS as string[], k).not.toContain(k);
    }
    const saved: string[] = [];
    const setItem = vi.spyOn(Storage.prototype, "setItem").mockImplementation((key: string, value: string) => {
      saved.push(key + "=" + value);
    });
    try {
      authResume.set({ authResume: "signedOut", ended: "ended" });
      authResume.set({ authResume: "signedIn", ended: null });
    } finally {
      setItem.mockRestore();
    }
    // The resume slice is not persisted: changing it writes nothing.
    expect(saved).toEqual([]);
  });
});
