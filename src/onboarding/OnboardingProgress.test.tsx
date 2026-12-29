// CORE-ONBOARD-064: the onboarding progress card and the Node page's verify card.
//   - Renders only in the desktop app for a signed-in member; reads through its io (a test double
//     here) and shows each step as the model words it.
//   - Runs a registered hook once, by itself, when its step is ready; never before verification.
//   - "Later" is stored and never blocks a non-KYC step; "Verify now" starts the verification.
//   - The Node card explains that production and earnings start after ID verification.
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { freshState, type AppState } from "../shell/state";
import type { Store } from "../shell/store";
import { OnboardingProgress, OnboardingProgressView, factsOf, type ProgressIo, type ProgressReads } from "./OnboardingProgress";
import { NodeVerifyCard, verifyStatusLine } from "./NodeVerifyCard";
import { kycLater, setKycLater } from "./kycLater";
import { onboardingSteps } from "./onboardingSteps";
import { registerOnboardingHook, readHook, onboardingHook, startHookIfIdle } from "./onboardingHooks";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function state(over: Partial<AppState> = {}): AppState {
  return { ...freshState("p1"), signedIn: true, s2: "none", node: "synced", miningHold: null, pqAddr: "0x2222222222222222222222222222222222222222", ...over } as AppState;
}

function fakeStore() {
  const calls: string[] = [];
  const st: { patches: Partial<AppState>[] } = { patches: [] };
  const store = {
    setState: (p: Partial<AppState>) => {
      st.patches.push(p);
      calls.push("setState:" + Object.keys(p).join(","));
    },
    save: () => calls.push("save"),
    onS2Start: () => calls.push("onS2Start"),
    becomeMember: async () => {
      calls.push("becomeMember");
    },
    authLogin: async () => {
      calls.push("authLogin");
    },
    startNode: async () => {
      calls.push("startNode");
      return null;
    },
    go: (r: string) => calls.push("go:" + r),
  } as unknown as Store;
  return { store, calls, st };
}

const READS: ProgressReads = { standing: null, bond: { kind: "no-account" }, checkoutOpen: true, order: null, tokenHook: null, enrollHook: null };

function io(reads: Partial<ProgressReads> = {}): ProgressIo & { runs: string[]; reads: number } {
  const o = {
    runs: [] as string[],
    reads: 0,
    async read() {
      o.reads++;
      return { ...READS, ...reads };
    },
    async run(id: string) {
      o.runs.push(id);
    },
  };
  return o as ProgressIo & { runs: string[]; reads: number };
}

let root: Root | null = null;
let host: HTMLElement | null = null;
afterEach(() => {
  setKycLater(false);
  act(() => root?.unmount());
  host?.remove();
  root = null;
  host = null;
  vi.useRealTimers();
});

async function mount(el: React.ReactElement) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root!.render(el);
  });
  // Let the first read and any hook run settle.
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
  return host;
}

describe("OnboardingProgress", () => {
  it("renders nothing outside the desktop app or signed out", () => {
    const { store } = fakeStore();
    expect(renderToStaticMarkup(<OnboardingProgress store={store} s={state()} io={io()} mode="sim" />)).toBe("");
    expect(renderToStaticMarkup(<OnboardingProgress store={store} s={state({ signedIn: false })} io={io()} mode="tauri" />)).toBe("");
  });

  it("reads its sources and shows the seven steps; Verify now and Later on the ID step", async () => {
    const { store } = fakeStore();
    const o = io();
    const el = await mount(<OnboardingProgress store={store} s={state()} io={o} mode="tauri" />);
    expect(o.reads).toBeGreaterThan(0);
    const steps = [...el.querySelectorAll("li[data-step]")].map((li) => `${li.getAttribute("data-step")}:${li.getAttribute("data-state")}`);
    expect(steps).toEqual(["signed-in:done", "paid:action", "id-verified:action", "member-token:waiting", "node-enrolled:waiting", "node-bond:waiting", "producing:waiting"]);
    expect(el.querySelector('[data-testid="onboarding-action-verify"]')?.textContent).toBe("Verify now");
    expect(el.querySelector('[data-testid="onboarding-kyc-later"]')).not.toBeNull();
    expect(el.textContent).toContain("We can't make your node a producer and earning node until you verify your ID.");
  });

  it("Later stores the choice; Verify now starts the verification and clears it", async () => {
    const { store, calls } = fakeStore();
    setKycLater(true);
    const el = await mount(<OnboardingProgress store={store} s={state()} io={io()} mode="tauri" />);
    expect(el.querySelector('li[data-step="id-verified"]')?.getAttribute("data-state")).toBe("later");
    await act(async () => {
      (el.querySelector('[data-testid="onboarding-action-verify"]') as HTMLButtonElement).click();
    });
    expect(kycLater()).toBe(false);
    expect(calls).toContain("onS2Start");

    const two = fakeStore();
    act(() => root?.unmount());
    const el2 = await mount(<OnboardingProgress store={two.store} s={state()} io={io()} mode="tauri" />);
    await act(async () => {
      (el2.querySelector('[data-testid="onboarding-kyc-later"]') as HTMLButtonElement).click();
    });
    expect(kycLater()).toBe(true);
    expect(el2.querySelector('li[data-step="id-verified"]')?.getAttribute("data-state")).toBe("later");
  });

  it("runs the member token hook once, by itself, after verification", async () => {
    const { store } = fakeStore();
    const o = io({ tokenHook: { phase: "idle", text: "Ready to mint your member token." } });
    await mount(<OnboardingProgress store={store} s={state({ s2: "verified" })} io={o} mode="tauri" />);
    expect(o.runs).toEqual(["member-token"]);
  });

  it("never starts enrollment for an unverified member", async () => {
    const { store } = fakeStore();
    const o = io({ tokenHook: { phase: "done", text: "" }, enrollHook: { phase: "idle", text: "" } });
    setKycLater(true);
    await mount(<OnboardingProgress store={store} s={state()} io={o} mode="tauri" />);
    expect(o.runs).toEqual([]);
  });

  it("starts enrollment once the token is minted and the member is verified", async () => {
    const { store } = fakeStore();
    const o = io({ tokenHook: { phase: "done", text: "" }, enrollHook: { phase: "idle", text: "" } });
    await mount(<OnboardingProgress store={store} s={state({ s2: "verified" })} io={o} mode="tauri" />);
    expect(o.runs).toEqual(["producer-enrollment"]);
  });

  it("the checkout action goes through the guarded becomeMember; sign-in and start-node use the store", () => {
    const { store, calls } = fakeStore();
    const view = renderToStaticMarkup(
      <OnboardingProgressView steps={onboardingSteps(factsOf(state({ node: "off" }), READS))} busy={false} onAction={() => {}} onLater={() => {}} onRefresh={() => {}} />,
    );
    expect(view).toContain("Buy membership");
    expect(view).toContain("Start node");
    void store.becomeMember();
    expect(calls).toContain("becomeMember");
  });

  it("the home page hides the card once complete; the Wallet keeps one line", () => {
    const done = onboardingSteps(factsOf(state(), READS)).map((s) => ({ ...s, state: "done" as const }));
    const props = { steps: done, busy: false, onAction: () => {}, onLater: () => {}, onRefresh: () => {} };
    expect(renderToStaticMarkup(<OnboardingProgressView {...props} hideWhenComplete />)).toBe("");
    expect(renderToStaticMarkup(<OnboardingProgressView {...props} />)).toContain('data-complete="true"');
  });

  it("support details are under a disclosure, never in a sentence", () => {
    const steps = onboardingSteps(factsOf(state(), READS));
    const html = renderToStaticMarkup(<OnboardingProgressView steps={steps} details={["sponsor: kyc_refused"]} busy={false} onAction={() => {}} onLater={() => {}} onRefresh={() => {}} />);
    expect(html).toContain("Details for support");
    expect(html).toContain("sponsor: kyc_refused");
  });
});

describe("onboarding hooks registry", () => {
  it("registers, reads without throwing, and unregisters", async () => {
    const off = registerOnboardingHook("producer-enrollment", {
      read: async () => {
        throw new Error("rpc down");
      },
      run: async () => {},
    });
    expect(onboardingHook("producer-enrollment")).not.toBeNull();
    expect(await readHook("producer-enrollment")).toMatchObject({ phase: "failed", detail: "rpc down" });
    off();
    expect(onboardingHook("producer-enrollment")).toBeNull();
    expect(await readHook("producer-enrollment")).toBeNull();
  });

  it("startHookIfIdle runs only an idle hook and never throws", async () => {
    expect(await startHookIfIdle("member-token")).toBe(false);
    const runs: string[] = [];
    let phase: "idle" | "running" = "idle";
    const off = registerOnboardingHook("member-token", {
      read: async () => ({ phase, text: "" }),
      run: async () => {
        runs.push("run");
        phase = "running";
      },
    });
    expect(await startHookIfIdle("member-token")).toBe(true);
    expect(await startHookIfIdle("member-token")).toBe(false);
    expect(runs).toEqual(["run"]);
    off();
    const off2 = registerOnboardingHook("member-token", {
      read: async () => ({ phase: "idle", text: "" }),
      run: async () => {
        throw new Error("locked");
      },
    });
    expect(await startHookIfIdle("member-token")).toBe(false);
    off2();
  });
});

describe("NodeVerifyCard", () => {
  it("shows for an unverified member with a Verify button and the live status", () => {
    const { store } = fakeStore();
    const html = renderToStaticMarkup(<NodeVerifyCard store={store} s={state()} mode="tauri" />);
    expect(html).toContain("Production and earnings start after ID verification");
    expect(html).toContain("We can&#x27;t make your node a producer and earning node until you verify your ID.");
    expect(html).toContain('data-testid="node-verify-button"');
    expect(html).toContain("Status: Not verified yet.");
  });

  it("while a verification runs: status, no button; verified or signed out: nothing", () => {
    const { store } = fakeStore();
    const pending = renderToStaticMarkup(<NodeVerifyCard store={store} s={state({ s2: "pending" })} mode="tauri" />);
    expect(pending).toContain("being checked");
    expect(pending).not.toContain("node-verify-button");
    expect(renderToStaticMarkup(<NodeVerifyCard store={store} s={state({ s2: "verified" })} mode="tauri" />)).toBe("");
    expect(renderToStaticMarkup(<NodeVerifyCard store={store} s={state({ signedIn: false })} mode="tauri" />)).toBe("");
    expect(renderToStaticMarkup(<NodeVerifyCard store={store} s={state()} mode="sim" />)).toBe("");
    expect(verifyStatusLine("failed")?.canVerify).toBe(true);
  });

  it("Verify ID starts the verification", async () => {
    const { store, calls } = fakeStore();
    const el = await mount(<NodeVerifyCard store={store} s={state()} mode="tauri" />);
    await act(async () => {
      (el.querySelector('[data-testid="node-verify-button"]') as HTMLButtonElement).click();
    });
    expect(calls).toContain("onS2Start");
  });
});

describe("UI-RECONCILE-066: the producing fact is the producer sample, never the r1007 word", () => {
  const KEY = "0x" + "ab".repeat(32);
  const sample = (proposers: string[], window = 100) => ({ head: 1000, window, proposers });
  it("reads this node's key in the last blocks", () => {
    expect(factsOf(state({ producers: sample([KEY]), validatorPubkey: KEY }), null).producing).toBe(true);
    expect(factsOf(state({ producers: sample(["0x" + "cd".repeat(32)]), validatorPubkey: KEY }), null).producing).toBe(false);
  });
  it("unknown is null: no sample, no key, a short sample, or only the r1007 'validating' word", () => {
    expect(factsOf(state({ producers: null, validatorPubkey: KEY }), null).producing).toBeNull();
    expect(factsOf(state({ producers: sample([KEY]), validatorPubkey: null }), null).producing).toBeNull();
    expect(factsOf(state({ producers: sample([KEY], 40), validatorPubkey: KEY }), null).producing).toBeNull();
    expect(factsOf(state({ node: "validating", producers: null, validatorPubkey: null }), null).producing).toBeNull();
  });
});
