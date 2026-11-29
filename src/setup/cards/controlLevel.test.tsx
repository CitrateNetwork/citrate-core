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
