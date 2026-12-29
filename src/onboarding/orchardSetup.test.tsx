// ORCHARD-068 WP1: presentation never supplies session, entitlement or progress data.
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { axeFindings, cleanupMounted, mount, press } from "../a11y/axeHarness";
import { bridge } from "../bridge";
import * as flags from "../shell/flags";
import { freshState, type AppState } from "../shell/state";
import type { Store } from "../shell/store";
import { controlLevelSlice } from "../setup/cards/controlLevel";
import { HicStep, HIC_SIGNING_LINE } from "../setup/firstRun/HicStep";
import { AccessStoreError } from "./AccessPassGate";
import { Onboarding } from "./Onboarding";
import { SetupBadgeView } from "./SetupBadge";
import { setSetupBadgeExpanded } from "./setupBadgePref";
import type { ProgressStep } from "./onboardingSteps";

vi.mock("../shell/networkCompat", () => ({ useNetworkLabel: () => "Network not checked yet" }));

function reviewMode(enable: boolean) {
  const read = flags.flag;
  vi.spyOn(flags, "flag").mockImplementation((id) => id === "ORCHARD_UI" ? enable : read(id));
}

function screen(state: Partial<AppState>) {
  const actions = {
    onJoin: vi.fn(), onExplore: vi.fn(), onS1Start: vi.fn(), onS1Cancel: vi.fn(), onEnter: vi.fn(),
    identity: () => ({ name: "Member", real: true }), setState: vi.fn(), save: vi.fn(), authLogout: vi.fn(),
  };
  const s = { ...freshState("p1"), ...state };
  const ui = mount(<Onboarding store={actions as unknown as Store} s={s} />);
  return { ...ui, actions };
}

const button = (host: HTMLElement, text: string) => {
  const item = [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === text);
  if (!item) throw Error("Missing control " + text);
  return item;
};

afterEach(() => {
  cleanupMounted();
  vi.restoreAllMocks();
  setSetupBadgeExpanded(false);
  controlLevelSlice.set({ view: null, error: null, readAt: null });
});

describe("Orchard setup", () => {
  it("starts the production build on the Orchard welcome screen without a flag override", () => {
    expect(flags.flag("ORCHARD_UI")).toBe(true);
    const { host, actions } = screen({ stage: "s0" });
    expect(host.querySelector(".oset-entry h1")?.textContent).toBe("Welcome to Citrate Core");
    expect(actions.onJoin).not.toHaveBeenCalled();
    expect(actions.onExplore).not.toHaveBeenCalled();
  });

  it.each([false, true])("keeps the actual welcome action and reviewed free-node disclosure, enabled=%s", async (enabled) => {
    reviewMode(enabled);
    const { host, actions } = screen({ stage: "s0" });
    expect(Boolean(host.querySelector(".oset-entry"))).toBe(enabled);
    expect(host.textContent).toContain("Running a node is free");
    expect(host.textContent).toContain("Membership and its bond are optional");
    expect(host.textContent).toContain("Your keys stay here");
    if (enabled) {
      expect(host.querySelector("h1")?.textContent).toBe("Welcome to Citrate Core");
      expect(host.querySelector(".oset-scene")?.getAttribute("alt")).toBe("");
      expect(await axeFindings(host)).toEqual([]);
    }
    act(() => button(host, "Join the network").click());
    expect(actions.onJoin).toHaveBeenCalledTimes(1);
    expect(actions.onExplore).not.toHaveBeenCalled();
  });

  it("keeps the current step, sign-in cancellation and keyboard focus while the rail folds", async () => {
    reviewMode(true);
    const { host, actions } = screen({ stage: "s1", s1: "waiting" });
    const toggle = button(host, "Hide steps");
    const list = host.querySelector<HTMLElement>("#orchard-setup-steps")!;
    const cancel = button(host, "Cancel");
    expect(toggle.getAttribute("aria-controls")).toBe(list.id);
    toggle.focus();
    act(() => toggle.click());
    expect(list.hidden).toBe(true);
    expect(button(host, "Show steps")).toBe(toggle);
    expect(document.activeElement).toBe(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(host.querySelector(".oset-step-summary")?.textContent).toContain("1 of 2 · Sign in");
    expect(button(host, "Cancel")).toBe(cancel);
    expect(host.textContent).toContain("auth.citrate.ai");
    expect(host.querySelector('input[type="password"]')).toBeNull();
    expect(await axeFindings(host)).toEqual([]);
    act(() => cancel.click());
    expect(actions.onS1Cancel).toHaveBeenCalledOnce();
    act(() => toggle.click());
    expect(list.hidden).toBe(false);
    expect(list.querySelector('[aria-current="step"]')?.textContent).toContain("Sign in");
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
  });

  it("keeps logout and the legacy verification decision outside the collapsed list", () => {
    reviewMode(true);
    const { host, actions } = screen({ stage: "s2", signedIn: true, authEmail: "member@example.org" });
    act(() => button(host, "Hide steps").click());
    expect(host.querySelector(".oset-step-summary")?.textContent).toContain("2 of 7 · Verify identity");
    expect(host.querySelector(".oset-stage")?.textContent).toContain("Verification is optional");
    expect(host.querySelector('[data-logout="onboarding"]')?.closest("[hidden]")).toBeNull();
    expect(host.querySelector('[data-logout="onboarding"]')).not.toBeNull();
    expect(actions.authLogout).not.toHaveBeenCalled();
    expect(actions.setState).not.toHaveBeenCalled();
  });

  it("keeps the first-run consent review and lets the member defer it", async () => {
    reviewMode(true);
    const view = { level: "1", answered: false, answeredAtMs: null, preselect: "1", loadError: null } as const;
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view);
    const confirm = vi.spyOn(bridge.hic, "defaultSetConfirm");
    controlLevelSlice.set({ view, error: null, readAt: 1 });
    const done = vi.fn();
    const { host } = mount(<HicStep onDone={done} />);
    await act(async () => {});
    expect(host.textContent).toContain(HIC_SIGNING_LINE);
    expect(host.querySelector<HTMLInputElement>('input[type="radio"]:checked')?.value).toBe("1");
    expect(button(host, "Review this level")).toBeDefined();
    expect(await axeFindings(host)).toEqual([]);
    act(() => button(host, "Not now").click());
    expect(done).toHaveBeenCalledOnce();
    expect(confirm).not.toHaveBeenCalled();
    expect(controlLevelSlice.get().view?.answered).toBe(false);
  });

  it("keeps storage recovery available without asking for access codes", () => {
    reviewMode(true);
    const retry = vi.fn();
    const { host } = mount(<AccessStoreError message="Cannot read the local record" onRetry={retry} />);
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("Cannot read");
    expect(host.querySelector("input")).toBeNull();
    act(() => button(host, "Try again").click());
    expect(retry).toHaveBeenCalledOnce();
  });

  it("uses the live membership count, preserves Later and returns focus on Escape", async () => {
    reviewMode(true);
    setSetupBadgeExpanded(false);
    const steps: ProgressStep[] = [
      { id: "signed-in", title: "Account", state: "done", optional: false, text: "Signed in", action: null },
      { id: "id-verified", title: "Verify identity", state: "action", optional: true, text: "Choose when to verify", action: "verify" },
    ];
    const onAction = vi.fn();
    const onLater = vi.fn();
    const { host } = mount(<SetupBadgeView steps={steps} details={["Support information"]} busy={false} loaded onRefresh={vi.fn()} onAction={onAction} onLater={onLater} />);
    act(() => host.querySelector<HTMLButtonElement>('[data-testid="setup-badge"]')!.click());
    expect(host.querySelector<HTMLElement>(".oset-track > span")?.style.width).toBe("50%");
    expect(host.querySelector("summary")?.textContent).toBe("Details for support");
    expect(host.querySelector('[data-testid="onboarding-action-verify"]')).not.toBeNull();
    expect(await axeFindings(host)).toEqual([]);
    act(() => button(host, "Later").click());
    expect(onLater).toHaveBeenCalledOnce();
    expect(onAction).not.toHaveBeenCalled();
    press("Escape", { target: host.querySelector("#setup-badge-card") });
    expect(document.activeElement?.getAttribute("data-testid")).toBe("setup-badge");
  });
});
