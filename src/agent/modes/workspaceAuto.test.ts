// 0.6.4 (owner: fewer prompts; ADR-2026-12-18-fewer-prompts). BDD, held to what this build enforces:
//   Given a new member confirms "Auto for safe actions" at setup, when the workspace is granted,
//     then core's safe envelope over that one folder is confirmed first and the default level
//     after it; when it is not granted yet, core grants the folder the card named first.
//   Given the envelope or the folder is refused, then the level is left as it was.
//   Given the member uses Core, then a safe envelope past half its hours is renewed, at most once
//     per interval, and a failure is quiet (the mode then ends at its time, visibly).
//   Given an ACP card, when the member picks "Allow for this session", then core prepares the
//     session's envelope from the card itself and the envelope is confirmed before the level.
//   "Allow for this session" is offered for local edits, reads and commands (core reads and
//     checks each command, ADR-2026-12-19), never for deletes, the network, signing or unknown tools.
// Data sources (Rule 7): core's workspace_default_status / workspace_default_grant,
// hic_mode_safe_prepare (one folder), hic_envelope_grant_confirm, hic_default_set_prepare/confirm,
// hic_mode_safe_renew, hic_session_allow_prepare and hic_level_lower_confirm, faked in their shapes.
import { describe, expect, it } from "vitest";
import type { HicDefaultView, HicEnvelopeView, HicLevelConfirmation } from "../hic";
import type { HicSafePrepared, HicSessionAllowPrepared } from "./autonomyModes";
import {
  RENEW_EVERY_MS,
  SESSION_ALLOW_COVERS,
  WORKSPACE_AUTO_COVERS,
  allowForSession,
  allowHermesForSession,
  confirmWorkspaceAuto,
  offersSessionAllow,
  prepareWorkspaceAuto,
  renewWhileInUse,
  type HermesSessionAllowIo,
  type SessionAllowIo,
  type WorkspaceAutoIo,
} from "./workspaceAuto";

const WS = "/home/m/Citrate Workspace";
const NOW = 1_800_000_000_000;

const def = (level: HicDefaultView["level"], answered = true): HicDefaultView => ({ level, answered, answeredAtMs: answered ? 1 : null, preselect: "2", loadError: null });
const envView = (over: Partial<HicEnvelopeView> = {}): HicEnvelopeView => ({
  id: "env-1",
  sessionId: null,
  actionClasses: ["FsRead", "FsWrite", "ShellExec", "GitLocal"],
  scopeRoots: [WS],
  maxOps: 1000,
  opsUsed: 0,
  maxWallMs: 8 * 3_600_000,
  wallUsedMs: 0,
  expiresAtMs: NOW + 8 * 3_600_000,
  modelSpendMicroUsd: 0,
  modelSpentMicroUsd: 0,
  faucet: false,
  grantedAtMs: NOW,
  ...over,
});
const safe = (folder: string): HicSafePrepared => ({ folders: [folder], hours: 8, confirmation: { id: `safe-${folder}`, sessionId: null, expiresAtMs: NOW + 120_000, consequences: [`Only inside: ${folder}.`] } });
const lvl = (to: "2"): HicLevelConfirmation => ({ id: `lvl-${to}`, from: "1", to, expiresAtMs: NOW + 120_000, consequences: [`Every agent session runs at HIC-${to}.`] });

function fakeIo(granted: boolean, fail: Partial<Record<"grant" | "safe" | "confirm", string>> = {}) {
  const calls: string[] = [];
  let isGranted = granted;
  const io: WorkspaceAutoIo = {
    workspaceStatus: async () => {
      calls.push("status");
      return { path: WS, granted: isGranted, freshDefault: false };
    },
    workspaceGrant: async () => {
      calls.push("grant");
      if (fail.grant) throw new Error(fail.grant);
      isGranted = true;
      return { path: WS, granted: true, freshDefault: false };
    },
    safePrepare: async (hours, folder) => {
      calls.push(`safe:${hours}:${folder}`);
      if (fail.safe) throw new Error(fail.safe);
      return safe(folder ?? "all");
    },
    envelopeGrantConfirm: async (id) => {
      calls.push(`env:${id}`);
      if (fail.confirm) throw new Error(fail.confirm);
      return envView();
    },
    defaultSetPrepare: async (level) => {
      calls.push(`lvlPrep:${level}`);
      return lvl("2");
    },
    defaultSetConfirm: async (id) => {
      calls.push(`lvl:${id}`);
      return def("2");
    },
  };
  return { io, calls };
}

describe("workspace auto (the setup default)", () => {
  it("a granted workspace: core's safe envelope over that one folder, then the level", async () => {
    const { io, calls } = fakeIo(true);
    const p = await prepareWorkspaceAuto(io, def("1", false));
    expect(p.folder).toBe(WS);
    expect(p.needsGrant).toBe(false);
    expect(p.safe?.folders).toEqual([WS]);
    expect(p.level?.to).toBe("2");
    expect(calls).toEqual(["status", `safe:8:${WS}`, "lvlPrep:2"]);
    const done = await confirmWorkspaceAuto(io, p);
    expect(calls.slice(3)).toEqual([`env:safe-${WS}`, "lvl:lvl-2"]);
    expect(done.def?.level).toBe("2");
    expect(done.envelope?.scopeRoots).toEqual([WS]);
  });

  it("no workspace grant yet: nothing is granted at review; confirm grants the named folder first", async () => {
    const { io, calls } = fakeIo(false);
    const p = await prepareWorkspaceAuto(io, def("1", false));
    expect(p.needsGrant).toBe(true);
    expect(p.safe).toBeNull();
    expect(calls).not.toContain("grant");
    await confirmWorkspaceAuto(io, p);
    expect(calls.slice(calls.indexOf("grant"))).toEqual(["grant", `safe:8:${WS}`, `env:safe-${WS}`, "lvl:lvl-2"]);
  });

  it("already at HIC-2: only the envelope is prepared and confirmed", async () => {
    const { io, calls } = fakeIo(true);
    const p = await prepareWorkspaceAuto(io, def("2"));
    expect(p.level).toBeNull();
    await confirmWorkspaceAuto(io, p);
    expect(calls.filter((c) => c.startsWith("lvl"))).toEqual([]);
  });

  it("a refused folder or envelope leaves the level as it was", async () => {
    for (const fail of [{ grant: "other users can write to it" }, { confirm: "the grant changed" }] as const) {
      const { io, calls } = fakeIo(fail.grant ? false : true, fail);
      const p = await prepareWorkspaceAuto(io, def("1", false));
      await expect(confirmWorkspaceAuto(io, p)).rejects.toThrow(fail.grant ?? fail.confirm);
      expect(calls).not.toContain("lvl:lvl-2");
    }
  });

  it("the setup copy names what still asks and claims nothing it does not do", () => {
    expect(WORKSPACE_AUTO_COVERS).toMatch(/money/);
    expect(WORKSPACE_AUTO_COVERS).toMatch(/keys/);
    expect(WORKSPACE_AUTO_COVERS).toMatch(/publish/);
    expect(WORKSPACE_AUTO_COVERS).toMatch(/permissions/);
    expect(WORKSPACE_AUTO_COVERS).toMatch(/renews while you use Core/);
    expect(WORKSPACE_AUTO_COVERS).not.toMatch(/—/);
  });
});

describe("renewal while in use", () => {
  it("renews at most once per interval and never throws", async () => {
    const state = { last: 0 };
    let n = 0;
    const renew = async () => {
      n++;
      return null;
    };
    await renewWhileInUse(renew, NOW, state);
    await renewWhileInUse(renew, NOW + 1_000, state);
    expect(n).toBe(1);
    await renewWhileInUse(renew, NOW + RENEW_EVERY_MS, state);
    expect(n).toBe(2);
    const failing = async () => {
      throw new Error("core older than 0.6.4");
    };
    await expect(renewWhileInUse(failing, NOW + 3 * RENEW_EVERY_MS, state)).resolves.toBeUndefined();
  });
});

describe("Allow for this session", () => {
  const prepared = (level: HicLevelConfirmation | null): HicSessionAllowPrepared => ({
    sessionId: "codex:s1",
    folders: ["/home/m/Citrate Workspace/app"],
    hours: 8,
    confirmation: { id: "sess-c1", sessionId: "codex:s1", expiresAtMs: NOW + 120_000, consequences: [] },
    level,
  });

  it("core prepares from the card; the envelope is confirmed before the session level", async () => {
    const calls: string[] = [];
    const io: SessionAllowIo = {
      sessionAllowPrepare: async (cardId) => {
        calls.push(`prep:${cardId}`);
        return prepared({ id: "lvl-s", from: "1", to: "2", expiresAtMs: NOW + 120_000, consequences: [] });
      },
      envelopeGrantConfirm: async (id) => {
        calls.push(`env:${id}`);
        return envView({ sessionId: "codex:s1" });
      },
      levelLowerConfirm: async (id) => {
        calls.push(`lvl:${id}`);
      },
    };
    const r = await allowForSession(io, "card-9");
    expect(calls).toEqual(["prep:card-9", "env:sess-c1", "lvl:lvl-s"]);
    expect(r.folders).toEqual(["/home/m/Citrate Workspace/app"]);
  });

  it("a session already at HIC-2 changes no level; a refused envelope changes no level", async () => {
    const calls: string[] = [];
    const io: SessionAllowIo = {
      sessionAllowPrepare: async () => prepared(null),
      envelopeGrantConfirm: async () => {
        calls.push("env");
        return envView();
      },
      levelLowerConfirm: async () => {
        calls.push("lvl");
      },
    };
    await allowForSession(io, "c");
    expect(calls).toEqual(["env"]);
    const refusing: SessionAllowIo = {
      ...io,
      sessionAllowPrepare: async () => prepared({ id: "l", from: "1", to: "2", expiresAtMs: 1, consequences: [] }),
      envelopeGrantConfirm: async () => {
        throw new Error("not inside a folder you granted for writing");
      },
    };
    calls.length = 0;
    await expect(allowForSession(refusing, "c")).rejects.toThrow(/granted for writing/);
    expect(calls).toEqual([]);
  });

  // 0.6.4 (owner A1; ADR-2026-12-19-agent-runs-ordinary-commands): renamed from "is offered only
  // for local reads and edits"; commands offer it too (core reads and checks each one).
  it("is offered for local reads, edits and commands", () => {
    for (const k of ["edit", "move", "read", "search", "execute"]) expect(offersSessionAllow(k, "edit a file"), k).toBe(true);
    for (const k of ["delete", "fetch", "think", "other", ""]) expect(offersSessionAllow(k, "work"), k).toBe(false);
    // A title that names a signing call is the signature ceremony's, never a session allowance.
    for (const t of ["eth_sendTransaction", "personal_sign the login", "node__tx_propose", "Call faucet_request for gas"]) {
      expect(offersSessionAllow("edit", t), t).toBe(false);
    }
  });

  it("hermes_session_allow_sends_only_ids_and_confirms_what_core_prepared", async () => {
    const calls: string[] = [];
    const hio: HermesSessionAllowIo = {
      hermesSessionAllowPrepare: async (sid, id) => {
        calls.push(`prep:${sid}:${id}`);
        return { sessionId: sid, folders: ["/home/m/work/app"], hours: 8, confirmation: { id: "h-c", sessionId: sid, expiresAtMs: 1, consequences: [] }, level: { id: "h-l", from: "1", to: "2", expiresAtMs: 1, consequences: [] } };
      },
      envelopeGrantConfirm: async (id) => {
        calls.push(`env:${id}`);
        return {} as never;
      },
      levelLowerConfirm: async (id) => {
        calls.push(`lvl:${id}`);
      },
    };
    const p = await allowHermesForSession(hio, "hermes-s1", "sh-7");
    expect(p.folders).toEqual(["/home/m/work/app"]);
    expect(calls).toEqual(["prep:hermes-s1:sh-7", "env:h-c", "lvl:h-l"]);
    const broken: HermesSessionAllowIo = { ...hio, hermesSessionAllowPrepare: async () => ({}) as never };
    calls.length = 0;
    await expect(allowHermesForSession(broken, "hermes-s1", "sh-7")).rejects.toThrow(/could not be read/);
    expect(calls).toEqual([]);
  });

  it("says in one line what it covers and what still asks", () => {
    expect(SESSION_ALLOW_COVERS.split("\n")).toHaveLength(1);
    expect(SESSION_ALLOW_COVERS).toMatch(/this session/);
    expect(SESSION_ALLOW_COVERS).toMatch(/still ask/);
    expect(SESSION_ALLOW_COVERS).toMatch(/money/);
    expect(SESSION_ALLOW_COVERS).not.toMatch(/—/);
  });
});
