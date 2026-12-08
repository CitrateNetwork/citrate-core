// L3-WP08 part a: the webview keys tied to the signed-in member are cleared at sign-out, and
// nothing else is. The list and its rules live in sensitiveData.ts; the Rust side's inventory is
// src-tauri/src/lanes/l3/data_hygiene.rs.
import { describe, it, expect, vi, beforeEach } from "vitest";

const logoutMock = vi.fn(async () => {});
vi.mock("../../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: {
      status: async () => ({ signedIn: false }),
      userinfo: async () => {
        throw new Error("auth: not signed in");
      },
      logout: () => logoutMock(),
    },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
    conversations: { commsLinkErase: async () => {} },
  },
}));

import { SIGN_OUT_CLEARED_KEYS, KEPT_ACROSS_SIGN_OUT, clearSignOutKeys } from "./sensitiveData";
import { store as realStore } from "../store";
import { STORAGE_KEY } from "../state";
import { JOIN_FUNNEL_STORAGE_KEY } from "../../privacy/joinFunnel";
import { NET_ARCHIVE_KEY } from "../netScope";
import { LEGACY_PLAINTEXT_KEY } from "../slices/chatHistory";

function memoryStorage(seed: Record<string, string>): Storage {
  const m = new Map(Object.entries(seed));
  return {
    get length() {
      return m.size;
    },
    clear: () => m.clear(),
    getItem: (k) => (m.has(k) ? (m.get(k) as string) : null),
    key: (i) => [...m.keys()][i] ?? null,
    removeItem: (k) => void m.delete(k),
    setItem: (k, v) => void m.set(k, String(v)),
  };
}

describe("L3-WP08 sign-out clears identity-derived webview keys", () => {
  beforeEach(() => {
    localStorage.clear();
    logoutMock.mockClear();
  });

  it("names the keys the app writes for a signed-in member", () => {
    expect(SIGN_OUT_CLEARED_KEYS).toEqual(
      expect.arrayContaining([
        "citrate.hermes.sidecarSession.v1",
        "citrate.fl.roundDraft.v1",
        "citrate.groups.hermesPosted.v1",
        "citrate.groups.history.v1",
        LEGACY_PLAINTEXT_KEY,
        JOIN_FUNNEL_STORAGE_KEY,
      ]),
    );
    // The app's own saved state is written by store.save after sign-out (it holds no account PII,
    // state/l3.ts) and the network archive holds chain reads that are re-made: both are kept.
    expect(KEPT_ACROSS_SIGN_OUT).toEqual(expect.arrayContaining([STORAGE_KEY, NET_ARCHIVE_KEY]));
    for (const k of KEPT_ACROSS_SIGN_OUT) expect(SIGN_OUT_CLEARED_KEYS).not.toContain(k);
  });

  it("clears exactly the listed keys and reports them", () => {
    const seed: Record<string, string> = { [STORAGE_KEY]: "{}", [NET_ARCHIVE_KEY]: "{}", "other.app": "1" };
    for (const k of SIGN_OUT_CLEARED_KEYS) seed[k] = "x";
    const s = memoryStorage(seed);
    const out = clearSignOutKeys(s);
    for (const k of SIGN_OUT_CLEARED_KEYS) expect(s.getItem(k)).toBeNull();
    expect(s.getItem(STORAGE_KEY)).toBe("{}");
    expect(s.getItem(NET_ARCHIVE_KEY)).toBe("{}");
    expect(s.getItem("other.app")).toBe("1");
    expect(out.cleared.sort()).toEqual([...SIGN_OUT_CLEARED_KEYS].sort());
    expect(out.failed).toEqual([]);
  });

  it("a storage that throws does not stop sign-out and is reported", () => {
    const s = memoryStorage({ "citrate.fl.roundDraft.v1": "x" });
    s.removeItem = () => {
      throw new Error("denied");
    };
    const out = clearSignOutKeys(s);
    expect(out.cleared).toEqual([]);
    expect(out.failed).toContain("citrate.fl.roundDraft.v1");
    expect(clearSignOutKeys(null).failed).toEqual([]);
  });

  it("logout_clears_identity_derived_local_keys", async () => {
    for (const k of SIGN_OUT_CLEARED_KEYS) localStorage.setItem(k, "x");
    realStore.setState({ signedIn: true, authEmail: "member@example.org" });
    await realStore.authLogout();
    expect(logoutMock).toHaveBeenCalledTimes(1);
    for (const k of SIGN_OUT_CLEARED_KEYS) expect(localStorage.getItem(k)).toBeNull();
    expect(realStore.state.signedIn).toBe(false);
  });

  it("a failed revoke leaves the keys in place (still signed in)", async () => {
    logoutMock.mockImplementationOnce(async () => {
      throw new Error("auth: could not reach the authority");
    });
    localStorage.setItem("citrate.fl.roundDraft.v1", "x");
    realStore.setState({ signedIn: true });
    await expect(realStore.authLogout()).rejects.toThrow();
    expect(localStorage.getItem("citrate.fl.roundDraft.v1")).toBe("x");
  });
});
