// HUP-S2.2 (US-2.2 AC2) — a held shell_run reaches the member on the existing ceremony queue with
// its command card and the HIC banner; only an explicit Approve yields true.
import { describe, it, expect, vi, afterEach } from "vitest";
import { store } from "./store";
import type { ShellPendingView } from "../bridge/domains";

const pending: ShellPendingView = {
  id: "sh-9",
  callId: "c1",
  tool: "shell_run",
  hic: "required",
  argv: ["npm", "test"],
  resolvedProgram: "/opt/homebrew/bin/npm",
  cwd: "/Users/m/app",
  timeoutSecs: 60,
  expiresInSecs: 300,
  sandbox: { backend: "seatbelt", enforced: true, network: "denied", writable: ["/Users/m/app"], readable_extra: [], summary: "macOS Seatbelt: no network" },
};

afterEach(() => {
  vi.restoreAllMocks();
  store.setState({ queue: [] });
});

describe("store.approveShellRun", () => {
  it("queues the command card with the HIC banner and resolves true only on Approve", async () => {
    const sig = vi.spyOn(store, "requestSig").mockResolvedValueOnce("approved").mockResolvedValueOnce("declined");
    expect(await store.approveShellRun(pending)).toBe(true);
    expect(await store.approveShellRun(pending)).toBe(false);
    const spec = sig.mock.calls[0][0];
    expect(spec.card?.kind).toBe("command");
    if (spec.card?.kind === "command") {
      expect(spec.card.argv).toEqual(["npm", "test"]);
      expect(spec.card.cwd).toBe("/Users/m/app");
    }
    expect(spec.hic?.reason).toMatch(/explicit decision/);
    expect(spec.chainless).toBe(true);
  });
});

// 0.6.4 (owner A1; ADR-2026-12-19-agent-runs-ordinary-commands): Hermes's command card offers
// "Allow for this session" when it knows the Hermes session. Data source (Rule 7): core's
// hic_hermes_session_allow_prepare, hic_envelope_grant_confirm, hic_level_lower_confirm (faked).
describe("Allow for this session on Hermes's command card (0.6.4)", () => {
  async function run(answer: string, pick: boolean, sessionId?: string, fail?: string) {
    const { approveShellRun } = await import("./actions/l1/turn");
    const calls: string[] = [];
    const toasts: string[] = [];
    vi.spyOn(store, "requestSig").mockImplementation(async (spec) => {
      if (pick) spec.sessionAllow?.onPick();
      calls.push(spec.sessionAllow ? "offered" : "not-offered");
      return answer as never;
    });
    vi.spyOn(store, "toast").mockImplementation((t: string) => {
      toasts.push(t);
    });
    const io = {
      hermesSessionAllowPrepare: async (sid: string, id: string) => {
        calls.push(`prep:${sid}:${id}`);
        if (fail) throw new Error(fail);
        return { sessionId: sid, folders: ["/Users/m/app"], hours: 8, confirmation: { id: "h-c", sessionId: sid, expiresAtMs: 1, consequences: [] }, level: null };
      },
      envelopeGrantConfirm: async (id: string) => {
        calls.push(`env:${id}`);
        return {} as never;
      },
      levelLowerConfirm: async (id: string) => {
        calls.push(`lvl:${id}`);
      },
    };
    const ok = await approveShellRun(store, pending, sessionId, io);
    return { ok, calls, toasts };
  }

  it("with_no_session_it_is_not_offered", async () => {
    const r = await run("approved", false);
    expect(r.ok).toBe(true);
    expect(r.calls).toEqual(["not-offered"]);
  });

  it("picking_it_grants_the_session_through_core_with_only_ids", async () => {
    const r = await run("approved", true, "hermes-s1");
    expect(r.ok).toBe(true);
    expect(r.calls).toEqual(["offered", "prep:hermes-s1:sh-9", "env:h-c"]);
    expect(r.toasts.join(" ")).toContain("/Users/m/app");
  });

  it("a_refusal_still_allows_this_one_command_and_says_why", async () => {
    const r = await run("approved", true, "hermes-s1", "not a folder you granted for writing");
    expect(r.ok).toBe(true);
    expect(r.toasts.join(" ")).toMatch(/this one command only/);
    expect(r.toasts.join(" ")).toMatch(/granted for writing/);
  });

  it("a_declined_card_never_grants_the_session", async () => {
    const r = await run("declined", true, "hermes-s1");
    expect(r.ok).toBe(false);
    expect(r.calls).toEqual(["offered"]);
  });
});
