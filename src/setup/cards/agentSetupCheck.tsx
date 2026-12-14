// =====================================================================
// citrate-core: setup card "agent-setup-check" (L3-WP05, lanes/L3 section L3-WP05 table)
//
// Done when the agent's setup self-check verified every required item (`complete` in
// hermesSetupSlice). Data source (Rule 7): `hermes_setup_check` (core's report on the data
// folders, the pinned starter capsules and the node MCP tools) plus the app's own rows, with the
// skills the agent loaded read through `hermes_status` only while it runs
// (src/shell/slices/hermesSetup.ts, runHermesSelfCheck; Store.start runs it at launch and the
// setup card runs it again when it opens). L3 mirrors that slice into its own registered slice
// `l3.agentSetup`, so the card's progress reads a named snapshot and does no I/O. The action opens
// the existing setup card (HermesSetupCard), unchanged, in the card's modal.
// =====================================================================
import { HermesSetupCard } from "../../surfaces/hermes/HermesSetupCard";
import { createSlice } from "../../shell/slices/createSlice";
import { hermesSetupSlice, type HermesSetupState } from "../../shell/slices/hermesSetup";
import { registerSlice } from "../../shell/slices/registry";
import type { CardProgress, SetupCardDef } from "../types";

export const AGENT_SETUP_SLICE_ID = "l3.agentSetup";

/** A read-only copy of the agent's setup self-check, kept in step with hermesSetupSlice. */
export const agentSetupSlice = registerSlice({
  id: AGENT_SETUP_SLICE_ID,
  lane: "L3",
  slice: createSlice<HermesSetupState>(hermesSetupSlice.get()),
});

hermesSetupSlice.subscribe(() => agentSetupSlice.set(hermesSetupSlice.get()));

export const AGENT_SETUP_SOURCE = "the agent's setup self-check (hermes_setup_check, and hermes_status while the agent runs)";

const at = (status: CardProgress["status"], detail: string): CardProgress => ({ status, detail, source: AGENT_SETUP_SOURCE, pct: null });

export const agentSetupCheckCard: SetupCardDef = {
  id: "agent-setup-check",
  setup: "first-run",
  ownerLane: "L3",
  eyebrow: "Agent",
  title: "Check your agent's setup",
  why: "Your agent has the folders, starter skills and node tools it needs to work.",
  teach: { changes: "Reads what is installed for your agent. Repair or turning on node tools happens only when you choose it." },
  order: 45,
  agentOfferable: true,
  progress: ({ slices }) => {
    const st = slices[AGENT_SETUP_SLICE_ID] as Partial<HermesSetupState> | undefined;
    if (!st || typeof st !== "object") return at("unavailable", "Your agent's setup could not be read.");
    if (typeof st.error === "string" && st.error) return at("unavailable", `Your agent's setup could not be checked: ${st.error}`);
    if (st.checkedAt == null || !Array.isArray(st.items)) return at("todo", "Not checked yet. Open this step to run the check.");
    const missing = st.items.filter((i) => i && i.need === "required" && i.state === "missing").map((i) => i.label);
    const count = typeof st.missingRequired === "number" ? Math.max(st.missingRequired, missing.length) : missing.length;
    if (count > 0) {
      const what = count === 1 ? "one thing it needs" : `${count} things it needs`;
      return at("todo", missing.length > 0 ? `Your agent is missing ${what}: ${missing.join(", ")}.` : `Your agent is missing ${what}.`);
    }
    if (st.complete === true) return at("done", "Everything your agent needs is in place and checked.");
    return at("todo", "Checked what can be checked now. The rest is checked while your agent is running.");
  },
  action: { kind: "modal", label: "Check setup", body: HermesSetupCard },
};
