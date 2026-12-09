// 0.5.1 -> 0.5.2 upgrade: the webview's saved state (UPGRADE_051_052 §1).
//
// The fixtures are what v0.5.1 (b521d98e) itself wrote: its freshState, its reconciledGrantPatch
// for a settled grant, and its Store.save() (the PERSIST_KEYS filter), run in a v0.5.1 checkout by
// the generator in fixtures/upgrade-v0.5.1/GENERATOR.md. These tests load them with this build.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// A 0.5.1 save is an r1005 save. These cases are the upgrade on the SAME network (every carried
// value comes back), so the build here targets alpha-r1005; since the RC52 fill the shipped build
// targets r1006, where the network-scoped values are archived instead (netScope.test.tsx, RC52 #505).
vi.mock("../../src-tauri/network/profiles.json", async (importOriginal) => {
  const real = (await importOriginal()) as { default: { active: string } };
  return { default: { ...real.default, active: "alpha-r1005" } };
});
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { loadState, freshState, PERSIST_KEYS, STORAGE_KEY, type AppState } from "./state";
import { store } from "./store";

// D-9 (2026-10-26): the keys a 0.5.1 save used for the retired liquid staking pool self-stake.
const RETIRED_POOL_KEYS: string[] = JSON.parse(
  readFileSync(join(__dirname, "../../fixtures/retired/liquid-staking-pool.json"), "utf8"),
).persistedKeys;

const DIR = join(__dirname, "../../fixtures/upgrade-v0.5.1/webview");
const fixture = (name: string): Record<string, unknown> =>
  JSON.parse(readFileSync(join(DIR, `localStorage.citrate-core-proto-v2.${name}.json`), "utf8"));

const MEMBER = fixture("member");
const ONBOARDING = fixture("onboarding-s6");

function loadFrom(blob: Record<string, unknown>): AppState {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(blob));
  return loadState();
}

describe("0.5.1 saved state loads in this build", () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => vi.useRealTimers());

  it("the fixture is a full 0.5.1 save: one value for every key 0.5.1 persisted", () => {
    // 70 keys (v0.5.1 state.ts:988 PERSIST_KEYS); a short fixture would make the checks below vacuous.
    expect(Object.keys(MEMBER).length).toBe(70);
    expect(MEMBER.stage).toBe("done");
    expect(MEMBER.s5BondStatus).toBe("Staked · unlocks at block 2,700,000");
  });

  it("every value this build still persists comes back unchanged (no data loss)", () => {
    const s = loadFrom(MEMBER) as unknown as Record<string, unknown>;
    const persisted = new Set<string>(PERSIST_KEYS as string[]);
    const checked: string[] = [];
    for (const [k, v] of Object.entries(MEMBER)) {
      if (!persisted.has(k)) continue;
      expect({ key: k, value: s[k] }).toEqual({ key: k, value: v });
      checked.push(k);
    }
    // The member's grant, wallet, journal, skills and settings are among them.
    for (const k of ["hasGrant", "s5StakeWei", "walletAddr", "jPages", "userSkills", "connections", "activity", "pins"]) {
      expect(checked).toContain(k);
    }
  });

  it("a key this build no longer persists is never restored from a 0.5.1 save", () => {
    // Removing a key from PERSIST_KEYS does not stop loadState's Object.assign from restoring the
    // value 0.5.1 saved. Whoever retires a key must also drop it on load (as contract v1.1 V10 does
    // for observed node state), or a stale 0.5.1 value lives in memory for the whole session.
    const s = loadFrom(MEMBER) as unknown as Record<string, unknown>;
    const fresh = freshState("p1") as unknown as Record<string, unknown>;
    const persisted = new Set<string>(PERSIST_KEYS as string[]);
    for (const [k, v] of Object.entries(MEMBER)) {
      if (persisted.has(k)) continue;
      if (JSON.stringify(v) === JSON.stringify(fresh[k])) continue;
      expect({ key: k, restored: s[k] }).not.toEqual({ key: k, restored: v });
    }
  });

  it("a 0.5.1 telemetry opt-in gets disclosure version 1, so join steps wait for the one-time note", () => {
    expect(MEMBER.telemetry).toBe(true);
    expect("telemetryConsentVersion" in MEMBER).toBe(false);
    const s = loadFrom(MEMBER);
    expect(s.telemetry).toBe(true);
    expect(s.telemetryConsentVersion).toBe(1);
  });

  it("a member's own choices (Hermes loop and terminal turned off) survive the one-time defaults", () => {
    expect(MEMBER.hermesSidecarLoopDefaultApplied).toBe(true);
    expect(MEMBER.hermesTerminalDefaultApplied).toBe(true);
    const s = loadFrom(MEMBER);
    expect(s.hermesSidecarLoop).toBe(false);
    expect(s.hermesTerminal).toBe(false);
  });

  // L3-WP01b (lead decision 2026-11-30): a member saved part-way through the 0.5.x wizard (s2..s7)
  // lands in the app with every onboarding field kept; the setup cards read the same state.
  it("a member part-way through onboarding resumes at the same step with the grant kept", () => {
    // L3-WP01b: the saved step is kept as the setup cards' state; the stage itself moves into the app.
    const s = loadFrom(ONBOARDING);
    expect(ONBOARDING.stage).toBe("s6");
    expect(s.stage).toBe("done");
    expect(s.hasGrant).toBe(true);
    expect(s.s5).toBe("settled");
    expect(s.telemetry).toBe(false);
    expect(s.telemetryConsentVersion).toBeNull();
  });

  it("the first save after the upgrade writes every carried value back (nothing dropped on disk)", () => {
    vi.useFakeTimers();
    store.state = loadFrom(MEMBER);
    localStorage.clear();
    store.save();
    vi.advanceTimersByTime(1000);
    const written = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null") as Record<string, unknown>;
    expect(written).not.toBeNull();
    for (const k of PERSIST_KEYS as string[]) {
      if (!(k in MEMBER)) continue;
      expect({ key: k, value: written[k] }).toEqual({ key: k, value: MEMBER[k] });
    }
    expect(written.telemetryConsentVersion).toBe(1);
  });

  // D-9: a 0.5.1 member who self-staked in the pool saved that figure. The pool is retired, so the
  // figure is not current: it is dropped on load, never reaches app state, and is not written back.
  it("a 0.5.1 pool self-stake is dropped on load and never written back", () => {
    expect(RETIRED_POOL_KEYS.length).toBeGreaterThan(0);
    for (const k of RETIRED_POOL_KEYS) expect(k in MEMBER).toBe(true);
    const blob: Record<string, unknown> = { ...MEMBER };
    for (const k of RETIRED_POOL_KEYS) blob[k] = 2500;
    const s = loadFrom(blob) as unknown as Record<string, unknown>;
    for (const k of RETIRED_POOL_KEYS) expect({ key: k, inState: k in s }).toEqual({ key: k, inState: false });
    // Everything else the member had still loads.
    expect(s.hasGrant).toBe(true);
    expect(s.liquid).toBe(MEMBER.liquid);
    vi.useFakeTimers();
    store.state = s as unknown as AppState;
    localStorage.clear();
    store.save();
    vi.advanceTimersByTime(1000);
    const written = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null") as Record<string, unknown>;
    for (const k of RETIRED_POOL_KEYS) expect(k in written).toBe(false);
  });

  it("a damaged pool self-stake value (not a number) loads without error and is dropped", () => {
    for (const bad of [null, "2500", { shares: "1" }, -1, Number.NaN]) {
      const blob: Record<string, unknown> = { ...MEMBER };
      for (const k of RETIRED_POOL_KEYS) blob[k] = bad;
      const s = loadFrom(blob) as unknown as Record<string, unknown>;
      for (const k of RETIRED_POOL_KEYS) expect(k in s).toBe(false);
      expect(s.stage).toBe("done");
    }
  });
});
