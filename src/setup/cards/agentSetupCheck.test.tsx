// L3-WP05 card "agent-setup-check": done only when the agent's setup self-check verified every
// required item (hermesSetupSlice.complete, from hermes_setup_check plus hermes_status while the
// agent runs). The card reads L3's mirror of that slice; the action opens HermesSetupCard
// unchanged in the card's modal.
import { describe, expect, it } from "vitest";
import { freshState } from "../../shell/state";
import { hermesSetupSlice, type HermesSetupState, type SetupItem } from "../../shell/slices/hermesSetup";
import { HermesSetupCard } from "../../surfaces/hermes/HermesSetupCard";
import { cardContext, cardProgress } from "../progress";
import { AGENT_SETUP_SLICE_ID, agentSetupCheckCard, agentSetupSlice } from "./agentSetupCheck";

const item = (id: string, state: SetupItem["state"], need: SetupItem["need"] = "required"): SetupItem => ({ id, label: `${id} label`, need, state, detail: "" });
const checked = (patch: Partial<HermesSetupState>): HermesSetupState => ({
  items: [item("data-folders", "ok"), item("skills", "ok")],
  missingRequired: 0,
  firstRunDefaults: [],
  install: "new",
  complete: false,
  error: null,
  checkedAt: 1_000,
  ...patch,
});
const ctx = (st: object | undefined) => ({ s: freshState("p1"), slices: st === undefined ? {} : { [AGENT_SETUP_SLICE_ID]: st }, now: 2_000 });

describe("agent-setup-check card", () => {
  it("todo_when_source_empty", () => {
    const p = agentSetupCheckCard.progress(ctx({ items: null, missingRequired: 0, complete: false, error: null, checkedAt: null }));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/Not checked yet/);
    expect(p.source).toMatch(/hermes_setup_check/);
    expect(p.pct).toBeNull();
  });

  it("done_only_from_source", () => {
    expect(agentSetupCheckCard.progress(ctx(checked({ complete: true }))).status).toBe("done");
    // Not complete is never done, whatever else the rows say.
    expect(agentSetupCheckCard.progress(ctx(checked({ complete: false }))).status).toBe("todo");
    // Only a real true counts.
    expect(agentSetupCheckCard.progress(ctx(checked({ complete: "yes" as unknown as boolean }))).status).toBe("todo");
    // A missing required item wins over a stale complete flag.
    expect(agentSetupCheckCard.progress(ctx(checked({ complete: true, missingRequired: 1 }))).status).toBe("todo");
  });

  it("not_running_is_todo_and_says_so", () => {
    const p = agentSetupCheckCard.progress(ctx(checked({ items: [item("skills", "unchecked")], complete: false })));
    expect(p.status).toBe("todo");
    expect(p.detail).toMatch(/while your agent is running/);
  });

  it("missing_required_items_are_named", () => {
    const p = agentSetupCheckCard.progress(ctx(checked({ items: [item("data-folders", "missing"), item("node-mcp", "missing", "optional")], missingRequired: 1 })));
    expect(p.status).toBe("todo");
    expect(p.detail).toBe("Your agent is missing one thing it needs: data-folders label.");
    const two = agentSetupCheckCard.progress(ctx(checked({ items: [item("a", "missing"), item("b", "missing")], missingRequired: 2 })));
    expect(two.detail).toMatch(/2 things it needs: a label, b label\./);
  });

  it("unavailable_when_source_errors", () => {
    const p = agentSetupCheckCard.progress(ctx(checked({ error: "the setup check runs in the desktop app", missingRequired: 1 })));
    expect(p.status).toBe("unavailable");
    expect(p.detail).toMatch(/could not be checked: the setup check runs in the desktop app/);
    expect(p.pct).toBeNull();
  });

  it("revert_check_source_removed_reads_unavailable", () => {
    expect(agentSetupCheckCard.progress(ctx(undefined)).status).toBe("unavailable");
    expect(cardProgress(agentSetupCheckCard, ctx("nope" as unknown as object)).status).toBe("unavailable");
  });

  it("mirror_follows_the_agent_setup_slice", () => {
    const before = hermesSetupSlice.get();
    try {
      hermesSetupSlice.set(checked({ complete: true }));
      expect(agentSetupSlice.get().complete).toBe(true);
      const p = cardProgress(agentSetupCheckCard, cardContext(freshState("p1"), 3_000));
      expect(p.status).toBe("done");
    } finally {
      hermesSetupSlice.set(before);
    }
    expect(agentSetupSlice.get()).toEqual(before);
  });

  it("action_opens_the_existing_setup_card", () => {
    expect(agentSetupCheckCard.action.kind).toBe("modal");
    if (agentSetupCheckCard.action.kind === "modal") expect(agentSetupCheckCard.action.body).toBe(HermesSetupCard);
    expect(`${agentSetupCheckCard.title} ${agentSetupCheckCard.why} ${agentSetupCheckCard.teach.changes}`).not.toMatch(/Hermes|—/);
  });
});
