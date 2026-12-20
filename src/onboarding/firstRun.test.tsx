// L3-WP01 part a (AR-E4.1, F-11): first run is sign in, then the control level, then the app.
// S2..S7 stop being wizard steps for a new member (their work is setup cards, L3-WP05/WP06); the
// node already starts in the background, so nothing waits on peers. The control level is core's
// setup answer (hic_default_get / hic_default_set_*, L2-WP04), the same source as the
// control-level card. "Explore free" is gone from packaged builds (owner answer L3-Q5).
// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import { bridge } from "../bridge";
import type { HicDefaultView } from "../agent/hic";
import { freshState, type AppState } from "../shell/state";
import type { Store } from "../shell/store";
import { Onboarding } from "./Onboarding";
import { HicStep, HIC_SIGNING_LINE } from "../setup/firstRun/HicStep";
import { FIRST_RUN_STAGES, firstRunSlice, needsHicStep, finishHicStep } from "../setup/firstRun/firstRun";
import { controlLevelSlice } from "../setup/cards/controlLevel";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const view = (patch: Partial<HicDefaultView> = {}): HicDefaultView => ({ level: "1", answered: false, answeredAtMs: null, preselect: "1", loadError: null, ...patch });
const textOf = (html: string) => html.replace(/<[^>]*>/g, " ").replace(/\s+/g, " ");

function storeStub(over: Record<string, unknown> = {}) {
  return {
    onEnter: vi.fn(),
    onJoin: vi.fn(),
    onExplore: vi.fn(),
    go: vi.fn(),
    save: vi.fn(),
    setState: vi.fn(),
    identity: () => ({ name: "Dana", email: "d@example.org", real: true, sub: "s", wallet: "0x1" }),
    authLogout: vi.fn(async () => {}),
    ...over,
  } as unknown as Store & { onEnter: ReturnType<typeof vi.fn>; go: ReturnType<typeof vi.fn> };
}

function mount(el: React.ReactElement) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  act(() => root.render(el));
  return { host, unmount: () => act(() => root.unmount()) };
}

const button = (host: HTMLElement, name: RegExp) => [...host.querySelectorAll<HTMLButtonElement>("button")].find((b) => name.test(b.textContent ?? ""));

beforeEach(() => {
  firstRunSlice.set({ hicStepSeen: false });
  controlLevelSlice.set({ view: null, error: null, readAt: null });
});
afterEach(() => {
  vi.restoreAllMocks();
  document.body.innerHTML = "";
});

describe("L3-WP01a first run", () => {
  it("stages_are_s0_s1_hic_done", () => {
    expect(FIRST_RUN_STAGES).toEqual([
      ["s1", "Sign in"],
      ["hic", "Control level"],
    ]);
    const s = { ...freshState("p1"), stage: "s1" } as AppState;
    const text = textOf(renderToStaticMarkup(<Onboarding store={storeStub()} s={s} />));
    expect(text).toContain("Sign in");
    expect(text).toContain("Control level");
    expect(text).not.toContain("Verify identity");
    expect(text).not.toContain("Node ignition");
  });

  it("s1_continue_enters_the_app", () => {
    const store = storeStub();
    const s = { ...freshState("p1"), stage: "s1", s1: "done" } as AppState;
    const m = mount(<Onboarding store={store} s={s} />);
    const go = button(m.host, /^Continue$/);
    expect(go).toBeDefined();
    act(() => go?.click());
    expect(store.onEnter).toHaveBeenCalledTimes(1);
    expect(store.setState).not.toHaveBeenCalledWith(expect.objectContaining({ stage: "s2" }));
    m.unmount();
  });

  it("enter_never_waits_for_peers", () => {
    // Signed in, node syncing with no peer: Continue is there and enters the app at once.
    const store = storeStub();
    const s = { ...freshState("p1"), stage: "s1", s1: "done", node: "syncing", peers: 0 } as AppState;
    const m = mount(<Onboarding store={store} s={s} />);
    const go = button(m.host, /^Continue$/);
    expect(go?.disabled).toBe(false);
    act(() => go?.click());
    expect(store.onEnter).toHaveBeenCalledTimes(1);
    m.unmount();
  });

  it("hic_step_shows_once_for_an_unanswered_level", () => {
    expect(needsHicStep(controlLevelSlice.get(), firstRunSlice.get())).toBe(false); // not read yet
    controlLevelSlice.set({ view: view(), error: null, readAt: 1 });
    expect(needsHicStep(controlLevelSlice.get(), firstRunSlice.get())).toBe(true);
    controlLevelSlice.set({ view: view({ answered: true, level: "2" }), error: null, readAt: 1 });
    expect(needsHicStep(controlLevelSlice.get(), firstRunSlice.get())).toBe(false);
    // Core could not read its store: the member is not held on a step that cannot be answered.
    controlLevelSlice.set({ view: view({ loadError: "damaged" }), error: null, readAt: 1 });
    expect(needsHicStep(controlLevelSlice.get(), firstRunSlice.get())).toBe(false);
    controlLevelSlice.set({ view: null, error: "unreadable", readAt: 1 });
    expect(needsHicStep(controlLevelSlice.get(), firstRunSlice.get())).toBe(false);
    // Seen once (answered or "Not now"): never again; the control-level card stays.
    controlLevelSlice.set({ view: view(), error: null, readAt: 1 });
    finishHicStep(storeStub());
    expect(needsHicStep(controlLevelSlice.get(), firstRunSlice.get())).toBe(false);
  });

  it("hic_step_records_the_setup_answer_in_core", async () => {
    controlLevelSlice.set({ view: view(), error: null, readAt: 1 });
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view());
    const prepare = vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue({ id: "c1", from: "1", to: "2", consequences: ["Your agent acts inside signed limits."] } as never);
    const confirm = vi.spyOn(bridge.hic, "defaultSetConfirm").mockResolvedValue(view({ answered: true, level: "2", answeredAtMs: 5 }));
    // 0.6.4 (ADR-2026-12-18-fewer-prompts): HIC-2 also turns on Auto for safe actions over the
    // workspace folder, which the step names; the envelope is confirmed before the level.
    vi.spyOn(bridge.acp, "workspaceStatus").mockResolvedValue({ path: "/home/m/Citrate Workspace", granted: true, freshDefault: true });
    vi.spyOn(bridge.hic, "modeSafePrepare").mockResolvedValue({ folders: ["/home/m/Citrate Workspace"], hours: 8, confirmation: { id: "e1", sessionId: null, expiresAtMs: Date.now() + 120_000, consequences: ["Your agent edits in /home/m/Citrate Workspace."] } } as never);
    const envConfirm = vi.spyOn(bridge.hic, "envelopeGrantConfirm").mockResolvedValue({} as never);
    vi.spyOn(bridge.hic, "envelopeList").mockResolvedValue([]);
    const onDone = vi.fn();
    const m = mount(<HicStep onDone={onDone} />);
    const radio = m.host.querySelector<HTMLInputElement>('input[type="radio"][value="2"]');
    act(() => radio?.click());
    await act(async () => button(m.host, /Review this level/)?.click());
    expect(prepare).toHaveBeenCalledWith("2");
    vi.spyOn(Date, "now").mockReturnValue(Number.MAX_SAFE_INTEGER);
    await act(async () => button(m.host, /Confirm this level/)?.click());
    expect(envConfirm).toHaveBeenCalledWith("e1");
    expect(confirm).toHaveBeenCalledWith("c1");
    expect(onDone).toHaveBeenCalledTimes(1);
    m.unmount();
  });

  it("hic_step_does_not_offer_X", () => {
    controlLevelSlice.set({ view: view(), error: null, readAt: 1 });
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view());
    const m = mount(<HicStep onDone={() => {}} />);
    const values = [...m.host.querySelectorAll<HTMLInputElement>('input[type="radio"]')].map((r) => r.value);
    expect(values).toEqual(["0", "1", "2", "3"]);
    expect(m.host.textContent).not.toContain("HIC-X");
    m.unmount();
  });

  it("hic_step_states_chain_signing_always_waits", () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view());
    const m = mount(<HicStep onDone={() => {}} />);
    expect(HIC_SIGNING_LINE).toBe("At every level, signing and key operations wait for you.");
    expect(m.host.textContent).toContain(HIC_SIGNING_LINE);
    expect(m.host.textContent).not.toMatch(/—/);
    m.unmount();
  });

  it("hic_choice_lands_on_agent_chat", () => {
    const store = storeStub();
    finishHicStep(store);
    expect(store.go).toHaveBeenCalledWith("hermes/chat");
    expect(firstRunSlice.get().hicStepSeen).toBe(true);
  });

  it("shell_shows_the_step_before_the_app", () => {
    // App.tsx's Shell renders HicStep instead of the places while the step is needed; the launch
    // gate order before the Shell is unchanged (L3-GATES).
    const app = readFileSync(join(process.cwd(), "src", "App.tsx"), "utf8").replace(/\s+/g, " ");
    expect(app).toContain("if (needsHicStep(controlLevel, firstRun)) return <HicStep onDone={() => finishHicStep(store)} />;");
    expect(app.indexOf("needsHicStep(controlLevel, firstRun)")).toBeLessThan(app.indexOf("<PlaceView store={store} s={s} />"));
  });
});
