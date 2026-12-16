// L1-WP26a: the approval card for a gateway connector tool call.
import { describe, it, expect, vi } from "vitest";
import type { ApprovalCardOpen } from "../../../bridge/lanes/l1";
import { FIRST_READ_TITLE, RAW_ACK_TITLE, RAW_TITLE, decideGatewayCard, gatewayCardSpec, gatewayCardWatcher, type GatewayCardDeps } from "./gatewayCards";

const decoded: ApprovalCardOpen = {
  cardId: "ap-1",
  sessionId: "goose:s1",
  route: "control",
  summary: "goose: Create an issue (github) (this call always asks)",
  expiresAtMs: 1,
  detail: {
    rows: [
      ["Connector", "native:github"],
      ["Account", "account not shown (Core does not record which account this connection is signed in to)"],
      ["Tool", "github__create_issue"],
      ["Kind", "write (changes something in the service)"],
      ["Sends to", "api.github.com"],
      ["Argument: title", "Crash on start"],
    ],
    raw: null,
    requiresRawAck: false,
  },
};
const raw: ApprovalCardOpen = { ...decoded, cardId: "ap-2", detail: { rows: decoded.detail!.rows.slice(0, 5), raw: '{"blob":"AAAA"}', requiresRawAck: true } };

function deps(answers: string[], over: Partial<GatewayCardDeps> = {}) {
  const asked: { title: string; rows: { k: string; v: string }[] }[] = [];
  const decided: [string, boolean, boolean | undefined][] = [];
  const notes: string[] = [];
  const d: GatewayCardDeps = {
    cards: async () => [],
    decide: async (id, allow, ack) => {
      decided.push([id, allow, ack]);
    },
    ask: async (spec) => {
      const s = spec as unknown as { title: string; card: { rows: { k: string; v: string }[] } };
      asked.push({ title: s.title, rows: s.card.rows });
      return answers.shift() ?? "declined";
    },
    notify: (l) => notes.push(l),
    ...over,
  };
  return { d, asked, decided, notes };
}

describe("the gateway connector card", () => {
  it("shows core's decoded call: connector, tool, kind, where it goes and each argument", () => {
    const spec = gatewayCardSpec(decoded) as unknown as { title: string; requester: string; card: { summary: string; rows: { k: string; v: string }[] } };
    expect(spec.title).toBe("Approve a connector action");
    expect(spec.requester).toBe("goose:s1");
    const row = (k: string) => spec.card.rows.find((r) => r.k === k)?.v;
    expect(row("Connector")).toBe("native:github");
    expect(row("Tool")).toBe("github__create_issue");
    expect(row("Sends to")).toBe("api.github.com");
    expect(row("Argument: title")).toBe("Crash on start");
    expect(row("Allows")).toBe("this one call only");
  });

  it("a call core could not decode is titled as raw data and shows the raw arguments", () => {
    const spec = gatewayCardSpec(raw) as unknown as { title: string; card: { rows: { k: string; v: string }[] } };
    expect(spec.title).toBe(RAW_TITLE);
    expect(spec.card.rows.find((r) => r.k === "Arguments (raw, not decoded)")?.v).toBe('{"blob":"AAAA"}');
  });

  it("an approval is sent to core as an allow with no acknowledgement for a decoded call", async () => {
    const f = deps(["approved"]);
    await decideGatewayCard(decoded, f.d);
    expect(f.asked.map((a) => a.title)).toEqual(["Approve a connector action"]);
    expect(f.decided).toEqual([["ap-1", true, undefined]]);
  });

  it("a decline, a closed card or a throw is a refusal", async () => {
    for (const answer of ["declined", "expired", ""]) {
      const f = deps([answer]);
      await decideGatewayCard(decoded, f.d);
      expect(f.decided).toEqual([["ap-1", false, undefined]]);
    }
    const f = deps([], {
      ask: async () => {
        throw new Error("closed");
      },
    });
    await decideGatewayCard(decoded, f.d);
    expect(f.decided).toEqual([["ap-1", false, undefined]]);
  });

  it("a raw call is allowed only after the second, explicit acknowledgement", async () => {
    const yes = deps(["approved", "approved"]);
    await decideGatewayCard(raw, yes.d);
    expect(yes.asked.map((a) => a.title)).toEqual([RAW_TITLE, RAW_ACK_TITLE]);
    expect(yes.decided).toEqual([["ap-2", true, true]]);
    const no = deps(["approved", "declined"]);
    await decideGatewayCard(raw, no.d);
    expect(no.decided).toEqual([["ap-2", false, undefined]]);
    const first = deps(["declined"]);
    await decideGatewayCard(raw, first.d);
    expect(first.asked).toHaveLength(1);
    expect(first.decided).toEqual([["ap-2", false, undefined]]);
  });

  it("an answer core no longer takes is told to the member, never retried as an allow", async () => {
    const f = deps(["approved"], {
      decide: async () => {
        throw new Error("this card has expired");
      },
    });
    await decideGatewayCard(decoded, f.d);
    expect(f.notes).toEqual(["The approval was not recorded: this card has expired"]);
  });

  it("the watcher shows each gateway card once and leaves a chat's own ACP card alone", async () => {
    const acpOwn: ApprovalCardOpen = { cardId: "ap-acp", sessionId: "goose:s1", route: "control", summary: "x", expiresAtMs: 1 };
    const ask = vi.fn(async () => "approved");
    const f = deps([], { cards: async () => [decoded, acpOwn], ask });
    const tick = gatewayCardWatcher(f.d);
    await tick();
    await tick();
    await new Promise((r) => setTimeout(r, 0));
    expect(ask).toHaveBeenCalledTimes(1);
    expect(f.decided).toEqual([["ap-1", true, undefined]]);
  });
});

describe("a first-read card (L1-WP26b)", () => {
  const firstRead: ApprovalCardOpen = {
    ...decoded,
    cardId: "ap-3",
    summary: "goose: Search issues (github) (this call always asks)",
    detail: {
      rows: [
        ["Connector", "native:github"],
        ["Tool", "github__search_issues"],
        ["Kind", "read"],
        ["Sends to", "api.github.com"],
        ["Argument: query", "open bugs"],
        ["Asks", "the first read from this connector in this session; later reads in this session follow your agent control level"],
      ],
      raw: null,
      requiresRawAck: false,
    },
  };
  const rowsOf = (c: ApprovalCardOpen) => (gatewayCardSpec(c) as unknown as { title: string; card: { rows: { k: string; v: string }[] } });

  it("says what allowing covers: this read and the agent's later reads from the connector in the session", () => {
    const spec = rowsOf(firstRead);
    expect(spec.title).toBe(FIRST_READ_TITLE);
    expect(spec.card.rows.at(-1)).toEqual({ k: "Allows", v: "this read, and this agent's later reads from this connector in this session" });
  });

  it("a write card still allows one call only, and an argument named like core's row does not change that", () => {
    expect(rowsOf(decoded).card.rows.at(-1)).toEqual({ k: "Allows", v: "this one call only" });
    const named: ApprovalCardOpen = { ...decoded, detail: { ...decoded.detail!, rows: [...decoded.detail!.rows, ["Argument: Asks", "nothing"], ["Argument: Allows", "everything"]] } };
    const spec = rowsOf(named);
    expect(spec.title).toBe("Approve a connector action");
    expect(spec.card.rows.filter((r) => r.k === "Allows")).toEqual([{ k: "Allows", v: "this one call only" }]);
  });
});

describe("the account row (L1-WP26c)", () => {
  it("core's Account row is shown as core wrote it, right after the connector", () => {
    const spec = gatewayCardSpec(decoded) as unknown as { card: { rows: { k: string; v: string }[] } };
    expect(spec.card.rows[0].k).toBe("Connector");
    expect(spec.card.rows[1]).toEqual({ k: "Account", v: "account not shown (Core does not record which account this connection is signed in to)" });
  });
});
