// L3-WP08 part a: the webview keys tied to the signed-in member are cleared at sign-out, and
// nothing else is. The list and its rules live in sensitiveData.ts; the Rust side's inventory is
// src-tauri/src/lanes/l3/data_hygiene.rs.
import { describe, it, expect, vi, beforeEach } from "vitest";

const statusMock = vi.fn(async () => ({ signedIn: false }));
const logoutMock = vi.fn(async () => {});
vi.mock("../../bridge", () => ({
  bindSimHost: () => {},
  bridge: {
    mode: "tauri",
    auth: {
      status: () => statusMock(),
      userinfo: async () => {
        throw new Error("auth: not signed in");
      },
      logout: () => logoutMock(),
    },
    custody: { status: async () => ({ unlocked: false, autolockMins: 30 }) },
    conversations: { commsLinkErase: async () => {} },
  },
}));

import { SIGN_OUT_CLEARED_KEYS, KEPT_ACROSS_SIGN_OUT, clearSignOutKeys, clearMemberStorage, retryMemberCleanup, memberCleanup, CLEANUP_KEY } from "./sensitiveData";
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
    expect(clearSignOutKeys(null).failed).toEqual([...SIGN_OUT_CLEARED_KEYS]);
  });

  it("verifies each removal and retries only an owed cleanup after restart", () => {
    const key = "citrate-core.v60.l3.orchard-home";
    const storage = memoryStorage({ [key]: "private", [STORAGE_KEY]: "settings" });
    const remove = storage.removeItem;
    storage.removeItem = () => {}; // Some restricted webviews ignore the write.
    expect(clearSignOutKeys(storage).failed).toEqual([key]);
    expect(clearMemberStorage(storage)).toBe(false);
    expect(memberCleanup.get().pending).toBe(true);
    expect(storage.getItem(CLEANUP_KEY)).toBe("1");
    memberCleanup.set({ pending: false, recorded: false }); // fresh process
    storage.removeItem = remove;
    expect(retryMemberCleanup(storage)).toBe(true);
    expect(storage.getItem(CLEANUP_KEY)).toBeNull();
    expect(storage.getItem(key)).toBeNull();
    expect(storage.getItem(STORAGE_KEY)).toBe("settings");
    storage.setItem(key, "next member");
    expect(retryMemberCleanup(storage)).toBe(true);
    expect(storage.getItem(key)).toBe("next member");
  });

  it("reports unavailable storage and retries in memory when it becomes available", () => {
    const key = "citrate-core.v60.l3.orchard-home";
    const storage = memoryStorage({ [key]: "private" });
    expect(clearMemberStorage(null)).toBe(false);
    expect(memberCleanup.get()).toMatchObject({ pending: true, recorded: false });
    expect(retryMemberCleanup(null)).toBe(false);
    expect(retryMemberCleanup(storage)).toBe(true);
    expect(storage.getItem(key)).toBeNull();
    expect(memberCleanup.get().pending).toBe(false);
  });

  it("reports a failed cleanup marker removal and never treats it as a clean sign-out", () => {
    const key = "citrate-core.v60.l3.orchard-home";
    const storage = memoryStorage({ [key]: "private" });
    const remove = storage.removeItem;
    storage.removeItem = k => { if (k === CLEANUP_KEY) throw Error("blocked"); remove(k); };
    expect(clearMemberStorage(storage)).toBe(false);
    expect(storage.getItem(key)).toBeNull();
    expect(storage.getItem(CLEANUP_KEY)).toBe("1");
    storage.removeItem = remove;
    expect(retryMemberCleanup(storage)).toBe(true);
    expect(storage.getItem(CLEANUP_KEY)).toBeNull();
  });

  it("reports an unconfirmed local erase even when native logout succeeds", async () => {
    const home = "citrate-core.v60.l3.orchard-home";
    localStorage.setItem(home, "previous page");
    const remove = Storage.prototype.removeItem;
    const denied = vi.spyOn(Storage.prototype, "removeItem").mockImplementation(function (this: Storage, key) {
      if (key !== home) remove.call(this, key);
    });
    try {
      realStore.setState({ signedIn: true, authSub: "member" });
      await realStore.authLogout();
      expect(realStore.state.signedIn).toBe(false);
      expect(memberCleanup.get()).toMatchObject({ pending: true, recorded: true });
      expect(localStorage.getItem(CLEANUP_KEY)).toBe("1");
      await expect(realStore.authLogin()).rejects.toThrow("Local cleanup");
    } finally {
      denied.mockRestore();
      expect(retryMemberCleanup()).toBe(true);
      expect(localStorage.getItem(home)).toBeNull();
    }
  });

  it.each([true, false])("a refused startup read cannot erase or expose data before retry (owed %s)", owed => {
    const key = "citrate-core.v60.l3.orchard-home";
    const storage = memoryStorage({ [key]: "previous page" });
    if (owed) storage.setItem(CLEANUP_KEY, "1");
    const read = storage.getItem;
    storage.getItem = () => { throw new Error("access denied"); };
    expect(retryMemberCleanup(null)).toBe(false);
    expect(retryMemberCleanup(storage)).toBe(false);
    expect(memberCleanup.get()).toMatchObject({ pending: false, unavailable: true });
    storage.getItem = read;
    expect(storage.getItem(key)).toBe("previous page");
    expect(retryMemberCleanup(storage)).toBe(true);
    expect(storage.getItem(key)).toBe(owed ? null : "previous page");
    expect(memberCleanup.get()).toMatchObject({ pending: false, unavailable: false });
  });

  it.each(["ended", "unknown"])("checks the actual session after a reported logout failure (%s)", async state => {
    logoutMock.mockRejectedValueOnce(new Error("authority unreachable"));
    if (state === "unknown") statusMock.mockRejectedValueOnce(new Error("unavailable"));
    else statusMock.mockResolvedValueOnce({ signedIn: false });
    const key = "citrate.fl.roundDraft.v1";
    localStorage.setItem(key, "private draft");
    realStore.setState({ signedIn: true });
    await expect(realStore.authLogout()).rejects.toThrow("authority unreachable");
    expect(realStore.state.signedIn).toBe(state !== "ended");
    expect(localStorage.getItem(key)).toBe(state === "ended" ? null : "private draft");
  });

  it("drops a hydrated agent profile and ignores an avatar saved after sign-out", async () => {
    resetAgentProfile({ name: "Old member", avatar: { kind: "builtin", id: "blue" }, harness: "codex" });
    let finish!: (digest: string) => void;
    const saved = new Promise<string>(resolve => { finish = resolve; });
    const upload = keepAgentAvatar(new Uint8Array([0xff, 0xd8, 0xff, 0xe0]), () => saved);
    realStore.setState({ signedIn: true });
    await realStore.authLogout();
    finish("a".repeat(64));
    expect(await upload).not.toBeNull();
    expect(agentProfile()).toEqual({ name: "Agent", avatar: { kind: "builtin", id: "default" }, harness: "hermes" });
    expect(localStorage.getItem(AGENT_PROFILE_STORAGE_KEY)).toBeNull();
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
    statusMock.mockResolvedValueOnce({ signedIn: true });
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
import { AGENT_PROFILE_STORAGE_KEY, agentProfile, keepAgentAvatar, resetAgentProfile } from "../../agent/agentProfile";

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
