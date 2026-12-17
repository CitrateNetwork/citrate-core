// 0.6.3 (AI-6, owner D6): the ACP permission card tells the member the agent's run waits for them.
// Data source (Rule 7): the card spec handed to the store's approval queue (`requestSig`).
import { describe, it, expect } from "vitest";
import { answerAgentPermission, approveAgentPermission, AGENT_PARKED_ROW } from "./turn";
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

// 0.6.3 (AI-6) review: the main chat passes the turn's abort signal, so Stop ends the card.
describe("Stop ends the agent's permission card (AI-6)", () => {
  /** A store whose card waits for the member and is withdrawn ("expired") when `signal` aborts. */
  function waitingStore() {
    let approve: (() => void) | null = null;
    let cards = 0;
    const store = {
      requestSig: (_spec: CerSpec, signal?: AbortSignal) =>
        new Promise<string>((resolve) => {
          cards += 1;
          approve = () => resolve("approved");
          signal?.addEventListener("abort", () => resolve("expired"), { once: true });
        }),
    } as unknown as Store;
    return { store, approveLater: () => approve?.(), cards: () => cards };
  }

  it("stop_while_the_card_is_open_refuses_and_a_later_approve_does_not_count", async () => {
    const w = waitingStore();
    const ac = new AbortController();
    const answer = answerAgentPermission(w.store, ask, ac.signal);
    ac.abort();
    w.approveLater();
    expect(await answer).toBe(false);
  });

  it("a_turn_already_stopped_opens_no_card", async () => {
    const w = waitingStore();
    const ac = new AbortController();
    ac.abort();
    expect(await answerAgentPermission(w.store, ask, ac.signal)).toBe(false);
    expect(w.cards()).toBe(0);
  });

  it("an_approve_before_stop_is_true", async () => {
    const w = waitingStore();
    const ac = new AbortController();
    const answer = answerAgentPermission(w.store, ask, ac.signal);
    w.approveLater();
    expect(await answer).toBe(true);
  });

  it("the_chat_turn_passes_its_abort_signal", async () => {
    const { readFileSync } = await import("node:fs");
    const { join, dirname } = await import("node:path");
    const { fileURLToPath } = await import("node:url");
    const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "turn.ts"), "utf8");
    expect(src).toContain("onAgentPermission: (a) => answerAgentPermission(store, a, ac.signal),");
  });
});

