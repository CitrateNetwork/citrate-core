// 0.6.3 (AI-6, owner D6): the ACP permission card tells the member the agent's run waits for them.
// Data source (Rule 7): the card spec handed to the store's approval queue (`requestSig`).
import { describe, it, expect } from "vitest";
import { approveAgentPermission, AGENT_PARKED_ROW } from "./turn";
import type { Store } from "../../store";
import type { CerSpec } from "../../state";

function fakeStore(answer: string) {
  const specs: CerSpec[] = [];
  const store = {
    requestSig: async (spec: CerSpec) => {
      specs.push(spec);
      return answer;
    },
  } as unknown as Store;
  return { store, specs };
}

const ask = { cardId: "c1", callId: "t1", title: "edit src/a.ts", toolKind: "edit", agent: "Codex", harness: "codex" };

describe("ACP permission card (AI-6)", () => {
  it("says_the_run_waits_for_the_member_with_no_deadline", async () => {
    const { store, specs } = fakeStore("approved");
    expect(await approveAgentPermission(store, ask)).toBe(true);
    const rows = (specs[0].card as { rows: { k: string; v: string }[] }).rows;
    expect(rows.find((r) => r.k === "While you decide")?.v).toBe(AGENT_PARKED_ROW);
    expect(AGENT_PARKED_ROW).toContain("nothing runs until you answer");
    expect(AGENT_PARKED_ROW).not.toMatch(/expire|minutes|—/);
    // The one-call scope is unchanged.
    expect(rows.find((r) => r.k === "Allows")?.v).toBe("this one call only");
  });

  it("only_an_explicit_approval_is_true", async () => {
    for (const answer of ["declined", "expired", "cancelled"]) {
      const { store } = fakeStore(answer);
      expect(await approveAgentPermission(store, ask)).toBe(false);
    }
  });
});
