// 0.6.3 (AI-6, owner D6): the ACP permission card tells the member the agent's run waits for them.
// Data source (Rule 7): the card spec handed to the store's approval queue (`requestSig`).
import { describe, it, expect } from "vitest";
import { answerAgentPermission, approveAgentPermission, AGENT_PARKED_ROW } from "./turn";
import type { Store } from "../../store";
import type { CerSpec } from "../../state";
import { SESSION_ALLOW_COVERS, type SessionAllowIo } from "../../../agent/modes/workspaceAuto";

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


// 0.6.4 (owner: fewer prompts; ADR-2026-12-18-fewer-prompts): "Allow for this session" on the ACP
// card. Data source (Rule 7): core's hic_session_allow_prepare, hic_envelope_grant_confirm and
// hic_level_lower_confirm, faked here through SessionAllowIo.

describe("Allow for this session on the ACP card (0.6.4)", () => {
  function store(answer: string, pick: boolean) {
    const specs: CerSpec[] = [];
    const toasts: string[] = [];
    const s = {
      requestSig: async (spec: CerSpec) => {
        specs.push(spec);
        if (pick) spec.sessionAllow?.onPick();
        return answer;
      },
      toast: (t: string) => toasts.push(t),
    } as unknown as Store;
    return { store: s, specs, toasts };
  }
  function io(fail?: string, level: { id: string } | null = null) {
    const calls: string[] = [];
    const sessionIo: SessionAllowIo = {
      sessionAllowPrepare: async (cardId) => {
        calls.push(`prep:${cardId}`);
        if (fail) throw new Error(fail);
        return { sessionId: "codex:s1", folders: ["/home/m/Citrate Workspace/app"], hours: 8, confirmation: { id: "sess-c", sessionId: "codex:s1", expiresAtMs: 1, consequences: [] }, level: level as never };
      },
      envelopeGrantConfirm: async (id) => {
        calls.push(`env:${id}`);
        return {} as never;
      },
      levelLowerConfirm: async (id) => {
        calls.push(`lvl:${id}`);
      },
    };
    return { sessionIo, calls };
  }

  it("an_edit_card_offers_it_with_one_line_on_what_it_covers", async () => {
    const { store: s, specs } = store("approved", false);
    const { sessionIo, calls } = io();
    expect(await approveAgentPermission(s, ask, undefined, sessionIo)).toBe(true);
    expect(specs[0].sessionAllow?.covers).toBe(SESSION_ALLOW_COVERS);
    // Approve alone answers this one call and grants nothing for the session.
    expect(calls).toEqual([]);
  });

  // 0.6.4 (owner A1; ADR-2026-12-19-agent-runs-ordinary-commands): renamed from
  // "commands_deletes_the_network_unknown_tools_and_signing_never_offer_it"; a command card offers it.
  it("a_command_card_offers_it", async () => {
    const { store: s, specs } = store("approved", false);
    await approveAgentPermission(s, { ...ask, toolKind: "execute", title: "cargo test" }, undefined, io().sessionIo);
    expect(specs[0].sessionAllow?.covers).toBe(SESSION_ALLOW_COVERS);
  });

  it("deletes_the_network_unknown_tools_and_signing_never_offer_it", async () => {
    for (const a of [
      { ...ask, toolKind: "delete" },
      { ...ask, toolKind: "fetch" },
      { ...ask, toolKind: "other" },
      { ...ask, title: "eth_sendTransaction to 0xabc" },
    ]) {
      const { store: s, specs } = store("approved", false);
      await approveAgentPermission(s, a, undefined, io().sessionIo);
      expect(specs[0].sessionAllow, `${a.toolKind} ${a.title}`).toBeUndefined();
    }
  });

  it("picking_it_grants_the_session_through_core_then_answers_this_call", async () => {
    const { store: s, toasts } = store("approved", true);
    const { sessionIo, calls } = io();
    expect(await approveAgentPermission(s, ask, undefined, sessionIo)).toBe(true);
    expect(calls).toEqual(["prep:c1", "env:sess-c"]);
    expect(toasts.join(" ")).toContain("/home/m/Citrate Workspace/app");
  });

  it("a_refused_session_allowance_still_allows_this_one_call_and_says_why", async () => {
    const { store: s, toasts } = store("approved", true);
    const { sessionIo, calls } = io("not inside a folder you granted for writing");
    expect(await approveAgentPermission(s, ask, undefined, sessionIo)).toBe(true);
    expect(calls).toEqual(["prep:c1"]);
    expect(toasts.join(" ")).toMatch(/granted for writing/);
    expect(toasts.join(" ")).toMatch(/this one call/);
  });

  // Review note on #1931: the card says the click may change the session's level, and the result
  // says whether it did.
  it("the_card_line_says_a_hic1_session_moves_to_hic2", async () => {
    expect(SESSION_ALLOW_COVERS).toMatch(/HIC-1.*HIC-2/);
    expect(SESSION_ALLOW_COVERS).not.toContain("\n");
  });

  it("the_result_says_when_the_session_moved_to_hic2_and_only_then", async () => {
    const raised = store("approved", true);
    const r = io(undefined, { id: "lvl-c" });
    await approveAgentPermission(raised.store, ask, undefined, r.sessionIo);
    expect(r.calls).toEqual(["prep:c1", "env:sess-c", "lvl:lvl-c"]);
    expect(raised.toasts.join(" ")).toContain("moved this session to HIC-2");
    const kept = store("approved", true);
    await approveAgentPermission(kept.store, ask, undefined, io().sessionIo);
    expect(kept.toasts.join(" ")).not.toContain("HIC-2");
  });

  it("a_declined_card_never_grants_the_session", async () => {
    const { store: s } = store("declined", true);
    const { sessionIo, calls } = io();
    expect(await approveAgentPermission(s, ask, undefined, sessionIo)).toBe(false);
    expect(calls).toEqual([]);
  });
});
