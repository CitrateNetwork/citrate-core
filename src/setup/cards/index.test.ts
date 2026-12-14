// L3-WP05: importing the card set registers every L3 card with a real data source (Rule 7), and
// each card's progress is pure (no bridge call).
import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";

vi.mock("../../bridge", async (orig) => {
  const real = (await orig()) as { bridge: Record<string, unknown> };
  const calls: string[] = [];
  const spy = new Proxy(real.bridge, {
    get(t, k) {
      calls.push(String(k));
      return Reflect.get(t, k);
    },
  });
  return { ...real, bridge: spy, __calls: calls };
});

import { freshState } from "../../shell/state";
import { cardContext, cardProgress } from "../progress";
import { listSetupCards } from "../registry";
import "./index";

describe("L3 card set A", () => {
  it("registers_the_cards_with_live_sources", () => {
    const ids = listSetupCards().map((c) => c.id);
    expect(ids).toEqual(expect.arrayContaining(["control-level", "node-synced", "local-model", "agent-voice", "agent-setup-check", "join-group", "verify-identity", "membership", "bond-grant", "activate-validator", "link-machine"]));
  });

  // L8 IR 2026-11-30 (core #1395, L8-WP18a): L3 registers the Train together card.
  it("registers_the_train_together_card_from_l8", () => {
    const card = listSetupCards().find((c) => c.id === "train-together");
    expect(card?.setup).toBe("train");
    expect(card?.ownerLane).toBe("L8");
  });

  it("every_card_names_a_source_and_progress_is_pure", async () => {
    const mod = (await import("../../bridge")) as unknown as { __calls: string[] };
    mod.__calls.length = 0;
    const ctx = cardContext(freshState("p1"), 1_000);
    for (const def of listSetupCards()) {
      const p = cardProgress(def, ctx);
      expect(p.source.trim(), def.id).not.toBe("");
      // L8-WP18a's Train together card is the one card another lane owns; L3 mounts it.
      expect(def.ownerLane, def.id).toBe(def.id === "train-together" ? "L8" : "L3");
    }
    expect(mod.__calls).toEqual([]);
  });
});

describe("App registers the cards", () => {
  it("app_imports_the_card_set_once", () => {
    const app = readFileSync("src/App.tsx", "utf8");
    expect(app.split('from "./setup/cards";').length).toBe(2);
  });

  it("app_reads_card_sources_when_the_shell_mounts", () => {
    const app = readFileSync("src/App.tsx", "utf8");
    const shell = app.slice(app.indexOf("function Shell("), app.indexOf("return (", app.indexOf("function Shell(")));
    expect(shell).toContain("useEffect(() => refreshCardSources(), []);");
  });

  it("refresh_reads_the_control_level_from_core", async () => {
    const { bridge } = await import("../../bridge");
    const { controlLevelSlice } = await import("./controlLevel");
    const { refreshCardSources } = await import("./index");
    const get = vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue({ level: "1", answered: true, answeredAtMs: 1, preselect: "1", loadError: null });
    refreshCardSources();
    await vi.waitFor(() => expect(controlLevelSlice.get().view?.answered).toBe(true));
    expect(get).toHaveBeenCalledTimes(1);
    get.mockRestore();
  });

  it("refresh_reads_the_train_together_sources_from_core", async () => {
    const { bridge } = await import("../../bridge");
    const { TRAIN_TOGETHER_CARD_SLICE_ID, trainTogetherCardSlice } = await import("../../fl/trainTogetherCard");
    const { refreshCardSources } = await import("./index");
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue({ level: "1", answered: true, answeredAtMs: 1, preselect: "1", loadError: null });
    const rounds = vi.spyOn(bridge.trainTogether, "rounds");
    const overview = vi.spyOn(bridge.flRounds, "overview");
    refreshCardSources();
    await vi.waitFor(() => expect(trainTogetherCardSlice.get().readAt).not.toBeNull());
    expect(rounds).toHaveBeenCalledTimes(1);
    expect(overview).toHaveBeenCalledTimes(1);
    expect(TRAIN_TOGETHER_CARD_SLICE_ID).toBe("l8.trainTogetherCard");
    vi.restoreAllMocks();
  });
});

describe("link-machine source refresh", () => {
  it("refresh_reads_the_linked_machines_from_core", async () => {
    const { bridge } = await import("../../bridge");
    const { linkMachineSlice } = await import("./linkMachine");
    const { refreshCardSources } = await import("./index");
    vi.spyOn(bridge.hic, "defaultGet").mockResolvedValue({ level: "1", answered: true, answeredAtMs: 1, preselect: "1", loadError: null });
    const get = vi.spyOn(bridge.cluster, "myDevices").mockResolvedValue({ thisDevice: null, links: [], revoked: [] });
    refreshCardSources();
    await vi.waitFor(() => expect(linkMachineSlice.get().readAt).not.toBeNull());
    expect(get).toHaveBeenCalledTimes(1);
    vi.restoreAllMocks();
  });
});
