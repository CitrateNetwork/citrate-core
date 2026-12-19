// L3-WP05 card "control-level": done when the member answered the setup question for the HIC
// level new agent sessions start at. Data source (Rule 7): core's `hic_default_get` over
// `<app data>/agent/hic-levels.json` (L2-WP04), read through `bridge.hic.defaultGet`. The action
// opens a chooser that prepares the change in core, shows core's consequences, and confirms it.
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { bridge, Unavailable } from "../../bridge";
import type { HicDefaultView, HicLevelConfirmation } from "../../agent/hic";
import { freshState, type AppState } from "../../shell/state";
import { CONTROL_LEVEL_SLICE_ID, controlLevelCard, controlLevelSlice, refreshControlLevel } from "./controlLevel";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const view = (patch: Partial<HicDefaultView> = {}): HicDefaultView => ({ level: "1", answered: false, answeredAtMs: null, preselect: "1", loadError: null, ...patch });
const ctx = (slice: unknown) => ({ s: freshState("p1") as AppState, slices: slice === undefined ? {} : { [CONTROL_LEVEL_SLICE_ID]: slice as object }, now: 1_000 });
const read = (v: HicDefaultView | null, error: string | null = null) => ({ view: v, error, readAt: 900 });

afterEach(() => {
  vi.restoreAllMocks();
  controlLevelSlice.set({ view: null, error: null, readAt: null });
  document.body.innerHTML = "";
});

describe("control-level card", () => {
  it("todo_when_source_empty", () => {
    const p = controlLevelCard.progress(ctx(read(view())));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/HIC-1/);
    expect(p.source).toMatch(/hic_default_get/);
    expect(p.pct).toBeNull();
  });

  it("done_only_from_source", () => {
    const p = controlLevelCard.progress(ctx(read(view({ level: "2", answered: true, answeredAtMs: 500 }))));
    expect(p.status).toBe("done");
    expect(p.detail).toMatch(/HIC-2/);
    // A preselected level is a suggestion, never an answer.
    expect(controlLevelCard.progress(ctx(read(view({ preselect: "3" })))).status).toBe("todo");
  });

  it("unavailable_when_source_errors", () => {
    const err = controlLevelCard.progress(ctx(read(null, "This build has no control level store.")));
    expect(err.status).toBe("unavailable");
    expect(err.detail).toMatch(/no control level store/);
    // Core could not read its store: the session runs at HIC-1 (H-9), and the card says so.
    const load = controlLevelCard.progress(ctx(read(view({ answered: true, loadError: "corrupt" }))));
    expect(load.status).toBe("unavailable");
    expect(load.detail).toMatch(/HIC-1/);
  });

  it("unread_is_not_a_missing_answer", () => {
    const p = controlLevelCard.progress(ctx({ view: null, error: null, readAt: null }));
    expect(p.status).toBe("unavailable");
    expect(p.detail).toMatch(/not been read yet/);
  });

  it("revert_check_source_removed_reads_unavailable", () => {
    expect(controlLevelCard.progress(ctx(undefined)).status).toBe("unavailable");
    expect(controlLevelCard.progress(ctx({ view: "broken", error: null, readAt: 1 })).status).toBe("unavailable");
  });

  it("refresh_reads_core_and_checks_the_view", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view({ level: "0", answered: true }));
    await refreshControlLevel(42);
    expect(controlLevelSlice.get()).toEqual({ view: view({ level: "0", answered: true }), error: null, readAt: 42 });
    // A malformed answer from core never reads as done.
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue({ level: "9", answered: true } as unknown as HicDefaultView);
    await refreshControlLevel(43);
    expect(controlLevelSlice.get().view).toBeNull();
    expect(controlLevelSlice.get().error).toMatch(/could not be read/);
  });

  it("refresh_in_a_build_without_the_store_is_unavailable", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockRejectedValue(new Unavailable("hic", "defaultGet", "no store"));
    await refreshControlLevel(7);
    const st = controlLevelSlice.get();
    expect(st.view).toBeNull();
    expect(st.error).toMatch(/This build cannot read/);
    expect(st.error).not.toMatch(/—/);
    expect(controlLevelCard.progress(ctx(st)).status).toBe("unavailable");
  });

  it("the_chooser_prepares_in_core_shows_consequences_then_confirms", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view({ preselect: "1" }));
    const confirmation: HicLevelConfirmation = { id: "c1", from: "1", to: "3", expiresAtMs: Date.now() + 120_000, consequences: ["Your agent works without asking inside its sandbox."] };
    const prepare = vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue(confirmation);
    const confirm = vi.spyOn(bridge.hic, "defaultSetConfirm").mockResolvedValue(view({ level: "3", answered: true, answeredAtMs: 2 }));
    expect(controlLevelCard.action.kind).toBe("modal");
    if (controlLevelCard.action.kind !== "modal") return;
    const Body = controlLevelCard.action.body;
    const onClose = vi.fn();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => root.render(<Body onClose={onClose} />));
    const radios = [...host.querySelectorAll<HTMLInputElement>('input[type="radio"]')];
    expect(radios.map((r) => r.value)).toEqual(["0", "1", "2", "3"]);
    // Core's preselect is checked; nothing is saved by opening the chooser.
    expect(radios.find((r) => r.checked)?.value).toBe("1");
    expect(prepare).not.toHaveBeenCalled();
    await act(async () => radios[3].click());
    const button = (label: RegExp) => [...host.querySelectorAll("button")].find((b) => label.test(b.textContent ?? ""));
    await act(async () => button(/Review/)?.click());
    expect(prepare).toHaveBeenCalledWith("3");
    expect(host.textContent).toContain("Your agent works without asking inside its sandbox.");
    // Focus is on core's summary, not on Confirm; a confirm right away is ignored.
    expect(document.activeElement?.tagName).toBe("P");
    await act(async () => button(/Confirm/)?.click());
    expect(confirm).not.toHaveBeenCalled();
    vi.spyOn(Date, "now").mockReturnValue(Date.now() + 1_000);
    await act(async () => button(/Confirm/)?.click());
    expect(confirm).toHaveBeenCalledWith("c1");
    expect(controlLevelSlice.get().view?.answered).toBe(true);
    expect(onClose).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it("a_confirm_reply_it_cannot_read_keeps_the_chooser_open", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view());
    vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue({ id: "c2", from: "1", to: "0", expiresAtMs: Date.now() + 1000, consequences: ["Reads only.", "Reads only."] });
    vi.spyOn(bridge.hic, "defaultSetConfirm").mockResolvedValue({ answered: "yes" } as unknown as HicDefaultView);
    if (controlLevelCard.action.kind !== "modal") throw new Error("modal expected");
    const Body = controlLevelCard.action.body;
    const onClose = vi.fn();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => root.render(<Body onClose={onClose} />));
    const click = async (label: RegExp) => act(async () => [...host.querySelectorAll("button")].find((b) => label.test(b.textContent ?? ""))?.click());
    await click(/Review/);
    vi.spyOn(Date, "now").mockReturnValue(Date.now() + 1_000);
    await click(/Confirm/);
    expect(onClose).not.toHaveBeenCalled();
    expect(host.querySelector('[role="alert"]')?.textContent).toMatch(/could not be read/);
    expect(controlLevelSlice.get().view?.answered).toBe(false);
    act(() => root.unmount());
  });

  it("level_copy_does_not_promise_more_than_core_gives", () => {
    const all = JSON.stringify(controlLevelCard);
    // HIC-2 without limits and HIC-3 without a sandbox both still ask (core store.rs consequences).
    if (controlLevelCard.action.kind !== "modal") throw new Error("modal expected");
    expect(controlLevelCard.teach.changes).toMatch(/including ones running now/);
    expect(all).not.toMatch(/New agent sessions start at/);
  });

  it("a_malformed_prepare_reply_is_refused", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view());
    vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue({ id: "c3", from: "1", to: "2", expiresAtMs: 1, consequences: "nope" } as unknown as HicLevelConfirmation);
    if (controlLevelCard.action.kind !== "modal") throw new Error("modal expected");
    const Body = controlLevelCard.action.body;
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => root.render(<Body onClose={() => {}} />));
    await act(async () => [...host.querySelectorAll("button")].find((b) => /Review/.test(b.textContent ?? ""))?.click());
    expect(host.querySelector('[role="alert"]')?.textContent).toMatch(/could not be read/);
    expect([...host.querySelectorAll("button")].some((b) => /Confirm/.test(b.textContent ?? ""))).toBe(false);
    act(() => root.unmount());
  });

  it("a_refused_change_says_so_and_saves_nothing", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view());
    vi.spyOn(bridge.hic, "defaultSetPrepare").mockRejectedValue(new Error("level 3 needs an enforced sandbox"));
    const confirm = vi.spyOn(bridge.hic, "defaultSetConfirm");
    if (controlLevelCard.action.kind !== "modal") throw new Error("modal expected");
    const Body = controlLevelCard.action.body;
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => root.render(<Body onClose={() => {}} />));
    await act(async () => host.querySelectorAll<HTMLInputElement>('input[type="radio"]')[3].click());
    await act(async () => [...host.querySelectorAll("button")].find((b) => /Review/.test(b.textContent ?? ""))?.click());
    expect(host.querySelector('[role="alert"]')?.textContent).toMatch(/level 3 needs an enforced sandbox/);
    expect(confirm).not.toHaveBeenCalled();
    expect(controlLevelSlice.get().view?.answered).toBe(false);
    act(() => root.unmount());
  });
});

// 0.6.4 (owner: fewer prompts; ADR-2026-12-18-fewer-prompts): setup preselects HIC-2 with Auto for
// safe actions over the workspace folder, which the card names. Core decides every step.
describe("control-level card: Auto for safe actions in the workspace (0.6.4)", () => {
  const WS = "/home/m/Citrate Workspace";
  const safe = { folders: [WS], hours: 8, confirmation: { id: "safe-c", sessionId: null, expiresAtMs: Date.now() + 120_000, consequences: [`Only inside: ${WS}.`] } };
  const toTwo: HicLevelConfirmation = { id: "c2", from: "1", to: "2", expiresAtMs: Date.now() + 120_000, consequences: ["Work inside an envelope you grant runs without asking you each time."] };
  const envView = { id: "env-1", sessionId: null, actionClasses: ["FsRead", "FsWrite", "ShellExec", "GitLocal"], scopeRoots: [WS], maxOps: 1000, opsUsed: 0, maxWallMs: 1, wallUsedMs: 0, expiresAtMs: Date.now() + 1, modelSpendMicroUsd: 0, modelSpentMicroUsd: 0, faucet: false, grantedAtMs: 1 };

  async function open() {
    if (controlLevelCard.action.kind !== "modal") throw new Error("modal expected");
    const Body = controlLevelCard.action.body;
    const onClose = vi.fn();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => root.render(<Body onClose={onClose} />));
    const click = async (label: RegExp) => act(async () => [...host.querySelectorAll("button")].find((b) => label.test(b.textContent ?? ""))?.click());
    return { host, root, onClose, click };
  }

  it("level_two_is_auto_for_safe_actions_and_money_keys_publishing_still_ask", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view({ preselect: "2" }));
    const { host, root } = await open();
    const radio = [...host.querySelectorAll<HTMLInputElement>('input[type="radio"]')].find((r) => r.checked);
    expect(radio?.value).toBe("2");
    expect(host.textContent).toContain("Auto for safe actions");
    expect(controlLevelCard.teach.changes).toMatch(/money/);
    expect(controlLevelCard.teach.changes).toMatch(/publishing/);
    act(() => root.unmount());
  });

  it("review_names_the_workspace_folder_and_confirm_grants_the_envelope_then_the_level", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view({ preselect: "2" }));
    const status = vi.spyOn(bridge.acp, "workspaceStatus").mockResolvedValue({ path: WS, granted: true, freshDefault: true });
    const grant = vi.spyOn(bridge.acp, "workspaceGrant");
    const safePrep = vi.spyOn(bridge.hic, "modeSafePrepare").mockResolvedValue(safe);
    const prepare = vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue(toTwo);
    const order: string[] = [];
    const envConfirm = vi.spyOn(bridge.hic, "envelopeGrantConfirm").mockImplementation(async () => {
      order.push("envelope");
      return envView;
    });
    const confirm = vi.spyOn(bridge.hic, "defaultSetConfirm").mockImplementation(async () => {
      order.push("level");
      return view({ level: "2", answered: true, answeredAtMs: 3, preselect: "2" });
    });
    const { host, root, onClose, click } = await open();
    await click(/Review/);
    expect(status).toHaveBeenCalled();
    expect(safePrep).toHaveBeenCalledWith(8, WS);
    expect(prepare).toHaveBeenCalledWith("2");
    expect(host.textContent).toContain(WS);
    expect(host.textContent).toContain(`Only inside: ${WS}.`);
    expect(host.textContent).toMatch(/still ask you/);
    expect(envConfirm).not.toHaveBeenCalled();
    vi.spyOn(Date, "now").mockReturnValue(Date.now() + 1_000);
    await click(/Confirm/);
    expect(grant).not.toHaveBeenCalled();
    expect(envConfirm).toHaveBeenCalledWith("safe-c");
    expect(confirm).toHaveBeenCalledWith("c2");
    expect(order).toEqual(["envelope", "level"]);
    expect(onClose).toHaveBeenCalled();
    expect(controlLevelSlice.get().view?.level).toBe("2");
    act(() => root.unmount());
  });

  it("an_ungranted_workspace_is_granted_on_confirm_never_on_review", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view({ preselect: "2" }));
    vi.spyOn(bridge.acp, "workspaceStatus").mockResolvedValue({ path: WS, granted: false, freshDefault: false });
    const grant = vi.spyOn(bridge.acp, "workspaceGrant").mockResolvedValue({ path: WS, granted: true, freshDefault: false });
    const safePrep = vi.spyOn(bridge.hic, "modeSafePrepare").mockResolvedValue(safe);
    vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue(toTwo);
    vi.spyOn(bridge.hic, "envelopeGrantConfirm").mockResolvedValue(envView);
    vi.spyOn(bridge.hic, "defaultSetConfirm").mockResolvedValue(view({ level: "2", answered: true, answeredAtMs: 3, preselect: "2" }));
    const { host, root, onClose, click } = await open();
    await click(/Review/);
    expect(grant).not.toHaveBeenCalled();
    expect(safePrep).not.toHaveBeenCalled();
    expect(host.textContent).toContain(WS);
    expect(host.textContent).toMatch(/creates this folder if it is missing/);
    vi.spyOn(Date, "now").mockReturnValue(Date.now() + 1_000);
    await click(/Confirm/);
    expect(grant).toHaveBeenCalledTimes(1);
    expect(safePrep).toHaveBeenCalledWith(8, WS);
    expect(onClose).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it("a_refused_workspace_keeps_the_chooser_open_and_sets_no_level", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view({ preselect: "2" }));
    vi.spyOn(bridge.acp, "workspaceStatus").mockResolvedValue({ path: WS, granted: false, freshDefault: false });
    vi.spyOn(bridge.acp, "workspaceGrant").mockRejectedValue(new Error("other users can write to it"));
    vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue(toTwo);
    const confirm = vi.spyOn(bridge.hic, "defaultSetConfirm");
    const { host, root, onClose, click } = await open();
    await click(/Review/);
    vi.spyOn(Date, "now").mockReturnValue(Date.now() + 1_000);
    await click(/Confirm/);
    expect(host.querySelector('[role="alert"]')?.textContent).toMatch(/other users can write to it/);
    expect(confirm).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    act(() => root.unmount());
  });

  it("other_levels_never_touch_the_workspace", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(view({ preselect: "2" }));
    const status = vi.spyOn(bridge.acp, "workspaceStatus");
    vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue({ ...toTwo, to: "1" });
    const { host, root, click } = await open();
    await act(async () => host.querySelectorAll<HTMLInputElement>('input[type="radio"]')[1].click());
    await click(/Review/);
    expect(status).not.toHaveBeenCalled();
    act(() => root.unmount());
  });
});
