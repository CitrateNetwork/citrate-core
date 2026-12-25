// SETUP-BADGE-066 (Core 0.6.6, issue #1979): the membership setup as a corner badge.
//   - Folded to a small badge by default ("Membership 3/7"), bottom-right, with a gentle alert when
//     a step needs the member (an action to take, or a refusal to read).
//   - A click opens a compact card with the steps and their actions; Hide or Escape folds it back
//     and returns focus to the badge. The choice is kept on this device and cleared at sign-out.
//   - Nothing once every step is done (no "complete" card); back, with the alert, when a step
//     regresses. Nothing before the first read, so a finished member never sees it flash.
//   - Layout contract: neither the badge nor the card ever sits over the chat composer.
//   - The home page (chat) no longer mounts the full card; the shell mounts the badge once.
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { freshState, type AppState } from "../shell/state";
import type { Store } from "../shell/store";
import type { NodeGrantRead, NodeGrantStatus } from "../wallet/nodeGrant";
import { SIGN_OUT_CLEARED_KEYS } from "../shell/session/sensitiveData";
import { factsOf, PROGRESS_POLL_COMPLETE_MS, type ProgressIo, type ProgressReads } from "./OnboardingProgress";
import { onboardingSteps, type ProgressStep, type StepState } from "./onboardingSteps";
import {
  BADGE_HEIGHT,
  BADGE_MARGIN,
  CARD_WIDTH,
  SETUP_BADGE_Z,
  SetupBadge,
  SetupBadgeView,
  setupBadgePlacement,
  setupBadgeSummary,
  type BadgeRect,
} from "./SetupBadge";
import { SETUP_BADGE_STORAGE_KEY, setSetupBadgeExpanded, setupBadgeExpanded } from "./setupBadgePref";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function state(over: Partial<AppState> = {}): AppState {
  return { ...freshState("p1"), signedIn: true, s2: "none", node: "synced", miningHold: null, pqAddr: "0x2222222222222222222222222222222222222222", ...over } as AppState;
}

const READS: ProgressReads = { standing: null, bond: { kind: "no-account" }, checkoutOpen: true, order: null, tokenHook: null, enrollHook: null };

/** The seven live steps with the states given in order (the model's own titles and actions). */
function steps(...states: StepState[]): ProgressStep[] {
  const base = onboardingSteps(factsOf(state(), READS));
  return base.map((st, i) => ({ ...st, state: states[i] ?? "done", action: states[i] === "action" ? st.action ?? "member-token" : null }));
}
const ALL_DONE = steps("done", "done", "done", "done", "done", "done", "done");
const THREE_DONE_WAITING = steps("done", "done", "done", "running", "waiting", "waiting", "waiting");
const TOKEN_READY = steps("done", "done", "done", "action", "waiting", "waiting", "waiting");

const noop = () => {};
function viewProps(over: Partial<Parameters<typeof SetupBadgeView>[0]> = {}) {
  return { steps: THREE_DONE_WAITING, busy: false, loaded: true, onAction: noop, onLater: noop, onRefresh: noop, ...over };
}

let root: Root | null = null;
let host: HTMLElement | null = null;
const extra: HTMLElement[] = [];
beforeEach(() => {
  setSetupBadgeExpanded(false);
});
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  for (const e of extra.splice(0)) e.remove();
  root = null;
  host = null;
  setSetupBadgeExpanded(false);
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

async function mount(el: React.ReactElement) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root!.render(el);
  });
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
  return host;
}

const q = (sel: string) => document.querySelector(sel) as HTMLElement | null;

describe("setupBadgeSummary", () => {
  it("counts done steps; alert on an action or a refusal; complete only when every step is done", () => {
    expect(setupBadgeSummary(THREE_DONE_WAITING)).toEqual({ done: 3, total: 7, alert: false, complete: false });
    expect(setupBadgeSummary(TOKEN_READY)).toMatchObject({ done: 3, alert: true, complete: false });
    expect(setupBadgeSummary(steps("done", "done", "done", "done", "blocked", "waiting", "waiting")).alert).toBe(true);
    // "Later" for the optional ID step is the member's choice, not an alert.
    expect(setupBadgeSummary(steps("done", "done", "later", "running", "waiting", "waiting", "waiting")).alert).toBe(false);
    expect(setupBadgeSummary(ALL_DONE)).toEqual({ done: 7, total: 7, alert: false, complete: true });
  });
});

describe("SetupBadgeView", () => {
  it("is a small badge by default: progress, no card, labelled for screen readers", async () => {
    await mount(<SetupBadgeView {...viewProps()} />);
    const badge = q('[data-testid="setup-badge"]');
    expect(badge).not.toBeNull();
    expect(badge?.tagName).toBe("BUTTON");
    expect(badge?.textContent).toContain("Membership 3/7");
    expect(badge?.getAttribute("aria-expanded")).toBe("false");
    expect(badge?.getAttribute("aria-label")).toBe("Membership setup: 3 of 7 steps done. Show the steps");
    expect(badge?.getAttribute("data-alert")).toBe("false");
    expect(q('[data-testid="setup-badge-card"]')).toBeNull();
    // Fixed to the corner, under every dialog (ModalDialog call sites use 55 and up).
    const wrap = q('[data-testid="setup-badge-anchor"]');
    expect(wrap?.style.position).toBe("fixed");
    expect(SETUP_BADGE_Z).toBeLessThan(55);
  });

  it("shows a gentle alert when a step needs the member (token ready to mint)", async () => {
    await mount(<SetupBadgeView {...viewProps({ steps: TOKEN_READY })} />);
    const badge = q('[data-testid="setup-badge"]');
    expect(badge?.getAttribute("data-alert")).toBe("true");
    expect(badge?.getAttribute("aria-label")).toBe("Membership setup: 3 of 7 steps done. A step needs you. Show the steps");
    expect(q('[data-testid="setup-badge-alert-dot"]')).not.toBeNull();
  });

  it("opens to a compact card with the steps and actions; Hide folds it back and refocuses the badge", async () => {
    const onAction = vi.fn();
    await mount(<SetupBadgeView {...viewProps({ steps: TOKEN_READY, onAction })} />);
    await act(async () => q('[data-testid="setup-badge"]')?.click());
    const card = q('[data-testid="setup-badge-card"]');
    expect(card).not.toBeNull();
    expect(card?.getAttribute("role")).toBe("region");
    expect(card?.getAttribute("aria-labelledby")).toBe("setup-badge-card-title");
    expect(setupBadgeExpanded()).toBe(true);
    // Focus moves into the card (its title), so the keyboard lands on the steps.
    expect(document.activeElement?.id).toBe("setup-badge-card-title");
    const rows = [...document.querySelectorAll('[data-testid="setup-badge-card"] li[data-step]')].map((li) => li.getAttribute("data-state"));
    expect(rows).toEqual(["done", "done", "done", "action", "waiting", "waiting", "waiting"]);
    const mint = q('[data-testid="setup-badge-card"] [data-testid="onboarding-action-member-token"]');
    expect(mint?.textContent).toBe("Mint member token");
    await act(async () => mint?.click());
    expect(onAction).toHaveBeenCalledWith("member-token");
    await act(async () => q('[data-testid="setup-badge-hide"]')?.click());
    expect(q('[data-testid="setup-badge-card"]')).toBeNull();
    expect(setupBadgeExpanded()).toBe(false);
    expect(document.activeElement?.getAttribute("data-testid")).toBe("setup-badge");
  });

  it("Escape folds the card back to the badge", async () => {
    setSetupBadgeExpanded(true);
    await mount(<SetupBadgeView {...viewProps()} />);
    const card = q('[data-testid="setup-badge-card"]');
    expect(card).not.toBeNull();
    await act(async () => {
      card?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(q('[data-testid="setup-badge-card"]')).toBeNull();
    expect(document.activeElement?.getAttribute("data-testid")).toBe("setup-badge");
  });

  it("keeps the member's choice: a saved open card opens on the next mount; sign-out clears it", async () => {
    setSetupBadgeExpanded(true);
    await mount(<SetupBadgeView {...viewProps()} />);
    expect(q('[data-testid="setup-badge-card"]')).not.toBeNull();
    expect(q('[data-testid="setup-badge"]')).toBeNull();
    expect(SIGN_OUT_CLEARED_KEYS).toContain(SETUP_BADGE_STORAGE_KEY);
  });

  it("renders nothing when every step is done, and nothing before the first read", () => {
    expect(renderToStaticMarkup(<SetupBadgeView {...viewProps({ steps: ALL_DONE })} />)).toBe("");
    setSetupBadgeExpanded(true);
    expect(renderToStaticMarkup(<SetupBadgeView {...viewProps({ steps: ALL_DONE })} />)).toBe("");
    expect(renderToStaticMarkup(<SetupBadgeView {...viewProps({ loaded: false })} />)).toBe("");
  });

  it("comes back, with the alert, when a step regresses after setup was complete", async () => {
    await mount(<SetupBadgeView {...viewProps({ steps: ALL_DONE })} />);
    expect(q('[data-testid="setup-badge"]')).toBeNull();
    const lapsed = steps("done", "done", "done", "action", "done", "done", "done");
    await act(async () => root!.render(<SetupBadgeView {...viewProps({ steps: lapsed })} />));
    const badge = q('[data-testid="setup-badge"]');
    expect(badge?.textContent).toContain("Membership 6/7");
    expect(badge?.getAttribute("data-alert")).toBe("true");
  });

  it("uses no motion when the member asks for reduced motion", async () => {
    vi.stubGlobal("matchMedia", (query: string) => ({ matches: query.includes("reduce"), media: query, addEventListener: noop, removeEventListener: noop }));
    setSetupBadgeExpanded(true);
    await mount(<SetupBadgeView {...viewProps()} />);
    expect(q('[data-testid="setup-badge-card"]')?.style.transition).toBe("none");
  });

  it("member copy has no em-dash", async () => {
    setSetupBadgeExpanded(true);
    const html = renderToStaticMarkup(<SetupBadgeView {...viewProps({ steps: TOKEN_READY })} />);
    expect(html).not.toContain("—");
  });
});

describe("layout contract: never over the chat composer", () => {
  const VIEW = { width: 1280, height: 800 };
  const rect = (left: number, top: number, right: number, bottom: number): BadgeRect => ({ left, top, right, bottom });
  const overlaps = (a: BadgeRect, b: BadgeRect) => a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
  const badgeRect = (p: ReturnType<typeof setupBadgePlacement>, vw = VIEW) =>
    rect(vw.width - p.right - p.badgeMaxWidth, vw.height - p.badgeBottom - BADGE_HEIGHT, vw.width - p.right, vw.height - p.badgeBottom);
  const cardRect = (p: ReturnType<typeof setupBadgePlacement>, vw = VIEW) =>
    rect(vw.width - p.right - p.cardWidth, vw.height - p.cardBottom - p.cardMaxHeight, vw.width - p.right, vw.height - p.cardBottom);

  it("sits in the corner margin when no composer is on screen", () => {
    const p = setupBadgePlacement(VIEW, null);
    expect(p.right).toBe(BADGE_MARGIN);
    expect(p.badgeBottom).toBe(BADGE_MARGIN);
    expect(p.cardWidth).toBe(CARD_WIDTH);
    expect(p.cardBottom).toBe(BADGE_MARGIN);
  });

  it("stays in the corner when the composer is clear of it (the home page rail is to its right)", () => {
    const composer = rect(240, 690, 900, 780);
    const p = setupBadgePlacement(VIEW, composer);
    expect(p.badgeBottom).toBe(BADGE_MARGIN);
    expect(overlaps(badgeRect(p), composer)).toBe(false);
    expect(overlaps(cardRect(p), composer)).toBe(false);
  });

  it("lifts the badge and the card above a composer that reaches the corner (full-width agent chat)", () => {
    for (const composer of [rect(240, 690, 1272, 790), rect(0, 600, 1280, 800), rect(900, 700, 1270, 760)]) {
      const p = setupBadgePlacement(VIEW, composer);
      expect(overlaps(badgeRect(p), composer)).toBe(false);
      expect(overlaps(cardRect(p), composer)).toBe(false);
      expect(p.cardMaxHeight).toBeGreaterThan(0);
    }
  });

  it("fits small windows: the card never runs off the left edge", () => {
    const small = { width: 340, height: 560 };
    const p = setupBadgePlacement(small, rect(0, 480, 340, 560));
    expect(p.cardWidth).toBeLessThanOrEqual(small.width - 2 * BADGE_MARGIN);
    expect(overlaps(cardRect(p, small), rect(0, 480, 340, 560))).toBe(false);
    expect(overlaps(badgeRect(p, small), rect(0, 480, 340, 560))).toBe(false);
  });

  it("the mounted badge reads the composer on the page and lifts itself above it", async () => {
    vi.stubGlobal("innerWidth", 1280);
    vi.stubGlobal("innerHeight", 800);
    const composer = document.createElement("div");
    composer.setAttribute("data-testid", "chat-composer");
    composer.getBoundingClientRect = () => ({ left: 240, top: 690, right: 1272, bottom: 790, width: 1032, height: 100, x: 240, y: 690, toJSON: () => ({}) }) as DOMRect;
    document.body.appendChild(composer);
    extra.push(composer);
    await mount(<SetupBadgeView {...viewProps()} />);
    const anchor = q('[data-testid="setup-badge-anchor"]');
    const bottom = Number(anchor?.getAttribute("data-bottom"));
    expect(bottom).toBeGreaterThanOrEqual(800 - 690);
  });
});

describe("SetupBadge (live reads through OnboardingProgress)", () => {
  const STATUS: NodeGrantStatus = {
      available: true,
      reason: null,
      pool: "0xb5033704675414a784e0b82a4d8dba7e18b635cb",
      tokenId: "7",
      memberStatus: 1,
      bondStatus: "active",
      grantedWei: "200000000000000000000",
      ownStakeWei: "0",
      unbondAt: 0,
      bondOwner: "0x1111111111111111111111111111111111111111",
      bondRequirementWei: "200000000000000000000",
  };
  const BONDED: NodeGrantRead = { kind: "read", status: STATUS };
  const COMPLETE: Partial<ProgressReads> = {
    standing: {
      applies: true,
      copy: null,
      facts: { signedIn: true, kyc: "verified", memberKey: true, account: "bound", deployed: true, commitment: "committed", minted: true },
      detail: null,
    },
    bond: BONDED,
    enrollHook: { phase: "done", text: "Your node is enrolled." },
  };
  // Complete under the producer-sample rule too (UI-RECONCILE-066): this node's key is in a full
  // 100-block sample.
  const KEY = "0xabc0000000000000000000000000000000000000000000000000000000000001";
  const DONE_STATE: Partial<AppState> = {
    s2: "verified",
    s3: "settled",
    node: "validating",
    miningArmed: true,
    get nodeStatusAt() { return Date.now(); },
    validatorPubkey: KEY,
    producers: { head: 1000, window: 100, proposers: [KEY] },
  };

  function io(first: Partial<ProgressReads>): ProgressIo & { reads: number; now: Partial<ProgressReads> } {
    const o = {
      reads: 0,
      now: first,
      async read() {
        o.reads++;
        return { ...READS, ...o.now };
      },
      async run() {},
    };
    return o;
  }
  const store = { setState: noop, save: noop, go: noop } as unknown as Store;

  it("renders nothing outside the desktop app or signed out", () => {
    expect(renderToStaticMarkup(<SetupBadge store={store} s={state()} io={io({})} mode="sim" />)).toBe("");
    expect(renderToStaticMarkup(<SetupBadge store={store} s={state({ signedIn: false })} io={io({})} mode="tauri" />)).toBe("");
  });

  it("shows the badge from the live reads for a member mid-setup", async () => {
    await mount(<SetupBadge store={store} s={state()} io={io({})} mode="tauri" />);
    expect(q('[data-testid="setup-badge"]')?.textContent).toMatch(/Membership \d\/7/);
  });

  it("a complete member sees nothing; a later read that regresses brings the badge back", async () => {
    vi.useFakeTimers();
    const lapsed: Partial<ProgressReads> = { ...COMPLETE, bond: { kind: "read", status: { ...STATUS, bondStatus: "none", grantedWei: "0" } } };
    const o = io(COMPLETE);
    await mount(<SetupBadge store={store} s={state(DONE_STATE)} io={o} mode="tauri" />);
    expect(o.reads).toBeGreaterThan(0);
    expect(q('[data-testid="setup-badge"]')).toBeNull();
    const before = o.reads;
    o.now = lapsed;
    // Complete still reads now and then, so a lapse is noticed without a restart.
    await act(async () => {
      vi.advanceTimersByTime(PROGRESS_POLL_COMPLETE_MS);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(o.reads).toBeGreaterThan(before);
    expect(q('[data-testid="setup-badge"]')).not.toBeNull();
  });
});

describe("where it is mounted", () => {
  const strip = (f: string) => readFileSync(f, "utf8").replace(/\{\/\*[\s\S]*?\*\/\}/g, " ").replace(/\/\/.*$/gm, " ");

  it("the home page (chat) no longer mounts the full setup card in front of the chat", () => {
    expect(strip("src/surfaces/Dashboard.tsx")).not.toContain("<OnboardingProgress");
  });

  it("the shell mounts the badge once, on every page", () => {
    const app = strip("src/App.tsx");
    expect(app.split("<SetupBadge ").length).toBe(2);
    const shell = app.slice(app.indexOf("function Shell("), app.indexOf("function Root()"));
    expect(shell).toContain("<SetupBadge store={store} s={s} />");
  });

  it("the Wallet page no longer carries a second full copy of the card", () => {
    expect(strip("src/surfaces/Wallet.tsx")).not.toContain("<OnboardingProgress");
  });
});
