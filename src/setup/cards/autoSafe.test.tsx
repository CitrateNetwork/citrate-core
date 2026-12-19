// 0.6.4 (owner: fewer prompts; ADR-2026-12-18-fewer-prompts) card "auto-safe": an existing member is
// never moved to Auto for safe actions silently. The card suggests it once (dismissible through the
// setup checklist's own dismiss), names the folder, and turns it on only on the member's confirm.
// Data source (Rule 7): core's hic_default_get and hic_envelope_list, through bridge.hic.
// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { bridge } from "../../bridge";
import type { HicDefaultView, HicEnvelopeView } from "../../agent/hic";
import { freshState, type AppState } from "../../shell/state";
import { AUTO_SAFE_SLICE_ID, autoSafeCard, autoSafeSlice, refreshAutoSafe } from "./autoSafe";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NOW = 1_800_000_000_000;
const WS = "/home/m/Citrate Workspace";
const def = (level: HicDefaultView["level"]): HicDefaultView => ({ level, answered: true, answeredAtMs: 1, preselect: "2", loadError: null });
const env = (over: Partial<HicEnvelopeView> = {}): HicEnvelopeView => ({
  id: "env-1",
  sessionId: null,
  actionClasses: ["FsRead", "FsWrite", "ShellExec", "GitLocal"],
  scopeRoots: [WS],
  maxOps: 1000,
  opsUsed: 0,
  maxWallMs: 8 * 3_600_000,
  wallUsedMs: 0,
  expiresAtMs: NOW + 3_600_000,
  modelSpendMicroUsd: 0,
  modelSpentMicroUsd: 0,
  faucet: false,
  grantedAtMs: NOW,
  ...over,
});
const ctx = (slice: unknown) => ({ s: freshState("p1") as AppState, slices: slice === undefined ? {} : { [AUTO_SAFE_SLICE_ID]: slice as object }, now: NOW });

afterEach(() => {
  vi.restoreAllMocks();
  autoSafeSlice.set({ def: null, envelopes: [], error: null, readAt: null });
  document.body.innerHTML = "";
});

describe("auto-safe card", () => {
  it("suggests_auto_for_safe_actions_to_a_member_who_asks_each_time", () => {
    const p = autoSafeCard.progress(ctx({ def: def("1"), envelopes: [], error: null, readAt: NOW }));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/asks you before each change/);
    expect(p.source).toMatch(/hic_envelope_list/);
    expect(autoSafeCard.requires).toEqual(["control-level"]);
  });

  it("done_only_when_core_has_the_safe_mode_on", () => {
    const on = autoSafeCard.progress(ctx({ def: def("2"), envelopes: [env()], error: null, readAt: NOW }));
    expect(on.status).toBe("done");
    expect(on.detail).toMatch(/renews while you use Core/);
    // HIC-2 with no live envelope (it ended) is not "on": the card says so and offers it again.
    const ended = autoSafeCard.progress(ctx({ def: def("2"), envelopes: [env({ expiresAtMs: NOW - 1 })], error: null, readAt: NOW }));
    expect(ended.status).toBe("todo");
    expect(ended.detail).toMatch(/ended/);
    // A plan's envelope is not the safe mode.
    const plan = autoSafeCard.progress(ctx({ def: def("2"), envelopes: [env({ actionClasses: ["FsRead", "FsWrite"] })], error: null, readAt: NOW }));
    expect(plan.status).toBe("todo");
  });

  it("unavailable_until_read_or_when_core_errors", () => {
    expect(autoSafeCard.progress(ctx(undefined)).status).toBe("unavailable");
    expect(autoSafeCard.progress(ctx({ def: null, envelopes: [], error: null, readAt: null })).status).toBe("unavailable");
    expect(autoSafeCard.progress(ctx({ def: null, envelopes: [], error: "no store", readAt: NOW })).status).toBe("unavailable");
  });

  it("refresh_reads_core_and_never_throws", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(def("2"));
    vi.spyOn(bridge.hic, "envelopeList").mockResolvedValue([env()]);
    await refreshAutoSafe(NOW);
    expect(autoSafeSlice.get().def?.level).toBe("2");
    expect(autoSafeSlice.get().envelopes).toHaveLength(1);
    vi.spyOn(bridge.hic, "defaultGet").mockRejectedValue(new Error("down"));
    await refreshAutoSafe(NOW + 1);
    expect(autoSafeSlice.get().error).toMatch(/could not be read/);
  });

  it("the_suggestion_names_the_folder_and_turns_on_only_on_confirm", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(def("1"));
    vi.spyOn(bridge.hic, "envelopeList").mockResolvedValue([]);
    vi.spyOn(bridge.acp, "workspaceStatus").mockResolvedValue({ path: WS, granted: true, freshDefault: false });
    vi.spyOn(bridge.hic, "modeSafePrepare").mockResolvedValue({ folders: [WS], hours: 8, confirmation: { id: "safe-c", sessionId: null, expiresAtMs: NOW + 120_000, consequences: [`Only inside: ${WS}.`] } });
    vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue({ id: "c2", from: "1", to: "2", expiresAtMs: NOW + 120_000, consequences: ["HIC-2."] });
    const grant = vi.spyOn(bridge.hic, "envelopeGrantConfirm").mockResolvedValue(env());
    const level = vi.spyOn(bridge.hic, "defaultSetConfirm").mockResolvedValue(def("2"));
    if (autoSafeCard.action.kind !== "modal") throw new Error("modal expected");
    const Body = autoSafeCard.action.body;
    const onClose = vi.fn();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => root.render(<Body onClose={onClose} />));
    await act(async () => {});
    expect(host.textContent).toContain(WS);
    expect(host.textContent).toContain(`Only inside: ${WS}.`);
    expect(grant).not.toHaveBeenCalled();
    const click = async (label: RegExp) => act(async () => [...host.querySelectorAll("button")].find((b) => label.test(b.textContent ?? ""))?.click());
    // A confirm in the first moments is ignored (the chooser's guard).
    await click(/Turn on/);
    expect(grant).not.toHaveBeenCalled();
    vi.spyOn(Date, "now").mockReturnValue(Date.now() + 1_000);
    await click(/Turn on/);
    expect(grant).toHaveBeenCalledWith("safe-c");
    expect(level).toHaveBeenCalledWith("c2");
    expect(onClose).toHaveBeenCalled();
    act(() => root.unmount());
  });

  it("not_now_changes_nothing", async () => {
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue(def("1"));
    vi.spyOn(bridge.hic, "envelopeList").mockResolvedValue([]);
    vi.spyOn(bridge.acp, "workspaceStatus").mockResolvedValue({ path: WS, granted: false, freshDefault: false });
    vi.spyOn(bridge.hic, "defaultSetPrepare").mockResolvedValue({ id: "c2", from: "1", to: "2", expiresAtMs: NOW + 120_000, consequences: ["HIC-2."] });
    const grant = vi.spyOn(bridge.acp, "workspaceGrant");
    const level = vi.spyOn(bridge.hic, "defaultSetConfirm");
    if (autoSafeCard.action.kind !== "modal") throw new Error("modal expected");
    const Body = autoSafeCard.action.body;
    const onClose = vi.fn();
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    await act(async () => root.render(<Body onClose={onClose} />));
    await act(async () => {});
    await act(async () => [...host.querySelectorAll("button")].find((b) => /Not now/.test(b.textContent ?? ""))?.click());
    expect(onClose).toHaveBeenCalled();
    expect(grant).not.toHaveBeenCalled();
    expect(level).not.toHaveBeenCalled();
    act(() => root.unmount());
  });
});
