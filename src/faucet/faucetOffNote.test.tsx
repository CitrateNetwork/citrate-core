// SETUP-BADGE-066 (owner, 0.6.6 soak): while the faucet reports itself off (core reads
// `GET {faucetUrl}/status` and sets `offNote`), every faucet surface says the owner's note instead
// of a link, button or "get SALT from the Daily SALT card" pointer:
//   - Settings › Budgets (FaucetPanel), the deploy top-up (FaucetTopUp), the Wallet's Daily SALT
//     card (StarterSaltCard, which then asks identity nothing);
//   - once the faucet answers "on" again (`offNote` null) each one is what it was before.
// `FaucetApi` and `StarterIo` are test doubles here (Rule 1: stand-ins for core's commands).
import { afterEach, describe, expect, it } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { FaucetPanel, FaucetTopUp } from "./FaucetPanel";
import { FAUCET_OFF_NOTE, type FaucetApi, type FaucetStatus } from "./faucet";
import { StarterSaltCard } from "../wallet/StarterSaltCard";
import type { StarterIo } from "../wallet/starterSalt";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NOTE = "Faucet off during the soak. Member token, node bond and enrollment are sponsored.";
const RETIRED = "The deploy-gas faucet is retired on this network, so Core no longer asks it for SALT and nothing was sent. Get SALT from the Daily SALT card in the Wallet.";

function status(over: Partial<FaucetStatus> = {}): FaucetStatus {
  return {
    enabled: false,
    retired: true,
    budget: null,
    wallet: null,
    walletError: null,
    walletMatches: false,
    storeError: null,
    health: { reachable: false, ready: null, detail: RETIRED },
    nextEligibleAtMs: null,
    faucetNextEligibleAtMs: null,
    faucetEligibilityKnown: false,
    ledger: [],
    faucetUrl: "",
    faucetPage: "",
    deployGasLimit: 0,
    dripWei: "0",
    windowHours: 24,
    maxPerWindow: 1,
    pendingOwnerSignOff: [],
    nowMs: 0,
    offNote: null,
    ...over,
  };
}

function api(st: FaucetStatus): FaucetApi & { statusCalls: number } {
  const a = {
    statusCalls: 0,
    async status() {
      a.statusCalls++;
      return st;
    },
    async grant() {
      throw new Error("not in this test");
    },
    async revoke() {
      throw new Error("not in this test");
    },
    async request() {
      throw new Error("not in this test");
    },
    async openChallenge() {
      return "";
    },
  };
  return a as unknown as FaucetApi & { statusCalls: number };
}

function starterIo(): StarterIo & { calls: number } {
  const o = {
    calls: 0,
    mode: "tauri" as const,
    async invoke<T>(): Promise<T> {
      o.calls++;
      return { state: "unavailable" } as T;
    },
  };
  return o;
}

let root: Root | null = null;
let host: HTMLElement | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  root = null;
  host = null;
});

async function mount(el: React.ReactElement) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => root!.render(el));
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
  return host;
}

describe("the faucet off note", () => {
  it("is the owner's sentence, with no em-dash", () => {
    expect(FAUCET_OFF_NOTE).toBe(NOTE);
    expect(NOTE).not.toContain("—");
  });

  it("Settings › Budgets says the note and offers no Wallet pointer while the faucet is off", () => {
    const html = renderToStaticMarkup(<FaucetPanel initial={status({ offNote: NOTE })} api={null} onOpenWallet={() => {}} />);
    expect(html).toContain('data-testid="faucet-off-note"');
    expect(html).toContain(NOTE);
    expect(html).not.toContain("Daily SALT");
    expect(html).not.toContain('data-testid="faucet-open-wallet"');
  });

  it("Settings › Budgets is unchanged once the faucet is on again", () => {
    const html = renderToStaticMarkup(<FaucetPanel initial={status()} api={null} onOpenWallet={() => {}} />);
    expect(html).not.toContain('data-testid="faucet-off-note"');
    expect(html).toContain('data-testid="faucet-retired"');
    expect(html).toContain('data-testid="faucet-open-wallet"');
  });

  it("the deploy top-up says the note instead of pointing at Daily SALT", () => {
    const a = api(status());
    const off = renderToStaticMarkup(<FaucetTopUp initcodeHash={"0x" + "ab".repeat(32)} api={a} initial={status({ offNote: NOTE })} />);
    expect(off).toContain(NOTE);
    expect(off).not.toContain("Daily SALT");
    const on = renderToStaticMarkup(<FaucetTopUp initcodeHash={"0x" + "ab".repeat(32)} api={a} initial={status()} />);
    expect(on).toContain("Daily SALT");
  });

  it("the Wallet's Daily SALT card is the note while the faucet is off, and asks identity nothing", async () => {
    const io = starterIo();
    const el = await mount(<StarterSaltCard io={io} faucet={api(status({ offNote: NOTE }))} />);
    expect(el.querySelector('[data-testid="faucet-off-note"]')?.textContent).toContain(NOTE);
    expect(io.calls).toBe(0);
  });

  it("the Wallet's card asks identity as before once the faucet is on", async () => {
    const io = starterIo();
    const el = await mount(<StarterSaltCard io={io} faucet={api(status())} />);
    expect(el.querySelector('[data-testid="faucet-off-note"]')).toBeNull();
    expect(io.calls).toBeGreaterThan(0);
  });

  it("the Wallet's card asks identity as before when the faucet status is not read", async () => {
    const io = starterIo();
    const failing = { ...api(status()), status: async () => Promise.reject(new Error("no core")) } as unknown as FaucetApi;
    const el = await mount(<StarterSaltCard io={io} faucet={failing} />);
    expect(el.querySelector('[data-testid="faucet-off-note"]')).toBeNull();
    expect(io.calls).toBeGreaterThan(0);
  });
});
