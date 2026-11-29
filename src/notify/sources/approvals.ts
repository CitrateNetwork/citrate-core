// L3-WP15 inbox source "approvals". Data source (Rule 7): agentSlice.approvals
// (src/shell/slices/agent.ts), the pending agent approvals that badge Agent Work. Each is a sticky
// "waiting" item until it is decided (it leaves the list). An approval carries no time of its own,
// so the item keeps the time it was first seen.
import { agentSlice } from "../../shell/slices/agent";
import type { AgentApproval } from "../../bridge/domains/agentHarness";
import type { InboxItem, InboxSource } from "../types";

const TITLE: Record<AgentApproval["kind"], string> = {
  code: "Your agent asks to change code",
  shell: "Your agent asks to run a command",
  chain: "Your agent asks you to sign a transaction",
};

const cut = (t: string, n: number) => (t.length <= n ? t : t.slice(0, n - 1).trimEnd() + "…");
const plain = (t: string) => t.replace(/[<>]/g, " ");

export const approvalsSource: InboxSource = {
  id: "approvals",
  start(push) {
    const firstSeen = new Map<string, number>();
    const emit = () => {
      const approvals = agentSlice.get().approvals;
      const now = Date.now();
      const items: InboxItem[] = approvals.map((a) => {
        if (!firstSeen.has(a.id)) firstSeen.set(a.id, now);
        return {
          id: `approvals:${a.id}`,
          kind: "waiting",
          title: TITLE[a.kind] ?? "Your agent asks for approval",
          detail: cut(plain(a.summary || ""), 180),
          at: firstSeen.get(a.id) ?? now,
          route: "hermes/work",
          sourceId: "approvals",
          sticky: true,
          read: false,
        };
      });
      for (const id of [...firstSeen.keys()]) if (!approvals.some((a) => a.id === id)) firstSeen.delete(id);
      push(items);
    };
    emit();
    return agentSlice.subscribe(emit);
  },
};
