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
    expect(ids).toEqual(expect.arrayContaining(["node-synced", "local-model", "agent-voice", "join-group", "verify-identity", "membership", "bond-grant", "activate-validator"]));
  });

  it("every_card_names_a_source_and_progress_is_pure", async () => {
    const mod = (await import("../../bridge")) as unknown as { __calls: string[] };
    mod.__calls.length = 0;
    const ctx = cardContext(freshState("p1"), 1_000);
    for (const def of listSetupCards()) {
      const p = cardProgress(def, ctx);
      expect(p.source.trim(), def.id).not.toBe("");
      expect(def.ownerLane).toBe("L3");
    }
    expect(mod.__calls).toEqual([]);
  });
});

describe("App registers the cards", () => {
  it("app_imports_the_card_set_once", () => {
    const app = readFileSync("src/App.tsx", "utf8");
    expect(app.split('import "./setup/cards";').length).toBe(2);
  });
});
