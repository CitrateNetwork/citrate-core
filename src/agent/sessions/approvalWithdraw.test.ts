// 0.6.2 (A-04): an agent session that closes withdraws its approval card. The withdrawn card
// answers as a refusal (never an approval) and leaves the queue, so no card is left for a session
// that no longer exists.
import { describe, it, expect } from "vitest";
import { store } from "../../shell/store";
import { approveAgentPermission } from "../../shell/actions/l1/turn";

const ask = { cardId: "card-1", callId: "call-1", title: "write notes.md", toolKind: "edit", agent: "goose 2", harness: "goose" };

describe("approval card of a closing session (A-04)", () => {
  it("is withdrawn as a refusal when its session's signal aborts", async () => {
    const before = store.state.queue.length;
    const life = new AbortController();
    const answer = approveAgentPermission(store, ask, life.signal);
    expect(store.state.queue.length).toBe(before + 1);
    const card = store.state.queue[store.state.queue.length - 1];
    expect(card.requester).toBe("goose 2 · goose over ACP");
    life.abort();
    expect(await answer).toBe(false);
    expect(store.state.queue.length).toBe(before);
  });

  it("a signal already aborted never queues a card", async () => {
    const before = store.state.queue.length;
    const life = new AbortController();
    life.abort();
    expect(await approveAgentPermission(store, ask, life.signal)).toBe(false);
    expect(store.state.queue.length).toBe(before);
  });

  it("without a signal the card waits for the member, as in the main chat", async () => {
    const before = store.state.queue.length;
    const answer = approveAgentPermission(store, ask);
    expect(store.state.queue.length).toBe(before + 1);
    const id = store.state.queue[store.state.queue.length - 1].id!;
    store.withdrawCer(id);
    expect(await answer).toBe(false);
  });
});
