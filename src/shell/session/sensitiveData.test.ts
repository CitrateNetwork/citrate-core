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

// ---- L3-WP08 part b: every key the webview persists is classified (review notes 1 and 2) -------
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { KEPT_PREFIXES, resetMemberSlices } from "./sensitiveData";
import { inboxSlice } from "../../notify/inboxSlice";
import { AGENT_PROFILE_STORAGE_KEY } from "../../agent/agentProfile";

function sources(dir: string): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) {
      if (name !== "node_modules" && name !== "__fixtures__") out.push(...sources(p));
    } else if (/\.(ts|tsx)$/.test(name) && !/\.test\.tsx?$/.test(name)) out.push(p);
  }
  return out;
}

/** Every localStorage key the webview source names: storageKey rows, get/set/removeItem calls and
 *  default key parameters, with identifiers resolved to their string constants anywhere in src. */
function persistedKeys(): { keys: Set<string>; unresolved: string[] } {
  const files = sources(join(process.cwd(), "src"));
  const text = files.map((f) => [f, readFileSync(f, "utf8")] as const);
  const consts = new Map<string, string>();
  for (const [, t] of text) for (const m of t.matchAll(/\b([A-Z][A-Z0-9_]*)\s*=\s*"([^"]+)"/g)) consts.set(m[1], m[2]);
  const keys = new Set<string>();
  const unresolved: string[] = [];
  const take = (f: string, raw: string) => {
    const lit = raw.match(/^"([^"]+)"$/);
    if (lit) return void keys.add(lit[1]);
    const tpl = raw.match(/^`\$\{([A-Za-z_][A-Za-z0-9_]*)\}/);
    const id = tpl ? tpl[1] : raw;
    const v = consts.get(id);
    if (v) keys.add(v);
    else if (id === "key") return; // the default parameter, taken above
    else unresolved.push(`${f}: ${raw}`);
  };
  for (const [f, t] of text) {
    if (f.endsWith(join("shell", "slices", "registry.ts"))) continue; // the generic slice writer
    for (const m of t.matchAll(/storageKey:\s*("[^"]+"|[A-Z][A-Z0-9_]*)/g)) take(f, m[1]);
    // A store whose key is a default parameter (agent/sidecarProvider.ts localSessionStore).
    for (const m of t.matchAll(/\(\s*key\s*=\s*("[^"]+")/g)) take(f, m[1]);
    for (const m of t.matchAll(/localStorage\.(?:getItem|setItem|removeItem)\(\s*("[^"]+"|`\$\{[A-Za-z_][A-Za-z0-9_]*\}[^`]*`|[A-Za-z_][A-Za-z0-9_]*)/g)) take(f, m[1]);
  }
  return { keys, unresolved };
}

describe("L3-WP08 part b: every persisted webview key is cleared at sign-out or kept with a reason", () => {
  it("every_persisted_key_is_classified", () => {
    const { keys, unresolved } = persistedKeys();
    expect(unresolved).toEqual([]);
    expect(keys.size).toBeGreaterThan(10);
    const classified = (k: string) =>
      SIGN_OUT_CLEARED_KEYS.includes(k) || KEPT_ACROSS_SIGN_OUT.includes(k) || KEPT_PREFIXES.some((p) => k.startsWith(p));
    expect([...keys].filter((k) => !classified(k)).sort()).toEqual([]);
  });

  it("a_renamed_key_is_caught: each cleared key is still named by the code that writes it", () => {
    const { keys } = persistedKeys();
    for (const k of SIGN_OUT_CLEARED_KEYS) expect(keys.has(k), k).toBe(true);
  });

  it("the_previous_members_inbox_and_agent_profile_are_cleared", () => {
    expect(SIGN_OUT_CLEARED_KEYS).toEqual(expect.arrayContaining(["citrate-core.v60.l3.inbox", AGENT_PROFILE_STORAGE_KEY]));
  });

  it("sign_out_empties_the_inbox_in_memory_too", () => {
    inboxSlice.set({ items: [{ id: "x:1", sourceId: "x", title: "t", at: 1, route: "inbox" } as never], readIds: ["x:1"] });
    resetMemberSlices();
    expect(inboxSlice.get().items).toEqual([]);
    expect(inboxSlice.get().readIds).toEqual([]);
  });
});
