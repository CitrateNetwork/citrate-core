// 0.6.3 AI-5: the autonomy mode switch. BDD (AUTONOMY-REVIEW 3.9, held to what this build
// enforces):
//   Given the member picks "Auto for safe actions" for 8 hours, when they review, then core's
//     consequences show and nothing changes until they confirm (after the guard).
//   Given the member writes a plan, when they check it, then the plan card shows the goal, the steps
//     verbatim, the folders, what runs without asking and what still asks; approving grants it.
//   Given a mode is on, when the member switches to Ask each time, then the default envelope is
//     revoked and the default level goes back to HIC-1.
//   The panel says what a mode covers today, and never claims more.
// Data sources (Rule 7): core's hic_default_get, hic_envelope_list, hic_mode_safe_prepare,
// hic_mode_plan_prepare, hic_mode_plan_confirm, hic_envelope_grant_confirm, hic_envelope_revoke and
// hic_default_set_prepare/confirm, faked here in their shapes through ModesIo.
import { describe, expect, it } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import type { HicDefaultView, HicEnvelopeView, HicLevelConfirmation } from "../hic";
import { AutonomyModesPanel, MODE_CONFIRM_GUARD_MS } from "./AutonomyModesPanel";
import { MODE_COPY, MODES_TODAY, SAFE_CLASSES, confirmSwitch, defaultEnvelope, endsText, modeOf, planCardBody, prepareSafe, switchToAsk, type HicPlanPrepared, type ModesIo } from "./autonomyModes";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NOW = 1_800_000_000_000;
const H = 3_600_000;

const def = (level: HicDefaultView["level"]): HicDefaultView => ({ level, answered: true, answeredAtMs: 1, preselect: "1", loadError: null });
const env = (over: Partial<HicEnvelopeView> = {}): HicEnvelopeView => ({
  id: "env-1",
  sessionId: null,
  actionClasses: [...SAFE_CLASSES],
  scopeRoots: ["/home/m/work"],
  maxOps: 1000,
  opsUsed: 3,
  maxWallMs: 8 * H,
  wallUsedMs: 0,
  expiresAtMs: NOW + 2 * H,
  modelSpendMicroUsd: 0,
  modelSpentMicroUsd: 0,
  faucet: false,
  grantedAtMs: NOW - H,
  ...over,
});
const levelConf = (to: "1" | "2"): HicLevelConfirmation => ({ id: `lvl-${to}`, from: to === "2" ? "1" : "2", to, expiresAtMs: NOW + 120_000, consequences: [`Every new session runs at HIC-${to}.`] });
const PLAN: HicPlanPrepared = {
  plan: {
    goal: "fix the failing login test",
    steps: ["Run the tests", "Fix the login check"],
    folders: ["/home/m/work/app"],
    actions: ["read files", "edit files", "run commands"],
    stillAsks: ["Pushing a branch or opening a pull request"],
    hours: 3,
    planSha256: `0x${"ab".repeat(32)}`,
  },
  confirmation: { id: "plan-c1", sessionId: null, expiresAtMs: NOW + 120_000, consequences: ["Only inside: /home/m/work/app."] },
};

/** A ModesIo over an in-memory core: the calls are recorded, the clock is the test's. */
function fakeIo(start: { level?: HicDefaultView["level"]; envs?: HicEnvelopeView[] } = {}) {
  const calls: string[] = [];
  const st = { level: start.level ?? "1", envs: start.envs ?? [] as HicEnvelopeView[], now: NOW };
  const io: ModesIo = {
    defaultGet: async () => (calls.push("defaultGet"), def(st.level)),
    defaultSetPrepare: async (l) => (calls.push(`defaultSetPrepare:${l}`), levelConf(l as "1" | "2")),
    defaultSetConfirm: async (id) => {
      calls.push(`defaultSetConfirm:${id}`);
      st.level = id === "lvl-2" ? "2" : "1";
      return def(st.level);
    },
    envelopeList: async () => (calls.push("envelopeList"), st.envs),
    envelopeGrantConfirm: async (id) => {
      calls.push(`envelopeGrantConfirm:${id}`);
      const e = env({ id: "env-safe", grantedAtMs: st.now });
      st.envs = [e];
      return e;
    },
    envelopeRevoke: async (id) => {
      calls.push(`envelopeRevoke:${id}`);
      st.envs = st.envs.filter((e) => e.id !== id);
      return st.envs;
    },
    safePrepare: async (hours) => (calls.push(`safePrepare:${hours}`), { folders: ["/home/m/work"], hours, confirmation: { id: "safe-c1", sessionId: null, expiresAtMs: NOW + 120_000, consequences: ["Actions: FsRead, FsWrite, ShellExec, GitLocal."] } }),
    planPrepare: async (text) => (calls.push(`planPrepare:${text.length}`), PLAN),
    planConfirm: async (id) => {
      calls.push(`planConfirm:${id}`);
      const e = env({ id: "env-plan", actionClasses: ["FsRead", "FsWrite", "ShellExec"], scopeRoots: ["/home/m/work/app"], grantedAtMs: st.now });
      st.envs = [e];
      return e;
    },
    now: () => st.now,
  };
  return { io, calls, st };
}

const flush = async () => {
  for (let i = 0; i < 10; i++) await act(async () => Promise.resolve());
};

async function mount(io: ModesIo) {
  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  await act(async () => root.render(<AutonomyModesPanel io={io} />));
  await flush();
  const q = (sel: string) => host.querySelector(sel) as HTMLElement | null;
  const click = async (el: Element | null) => {
    expect(el).not.toBeNull();
    await act(async () => (el as HTMLElement).click());
    await flush();
  };
  const radio = (m: string) => host.querySelector(`input[type=radio][value=${m}]`) as HTMLInputElement;
  return { host, root, q, click, radio };
}

describe("modeOf", () => {
  it("a_default_envelope_at_hic_2_is_a_mode_and_its_classes_say_which", () => {
    expect(modeOf(def("2"), [env()], NOW).mode).toBe("safe");
    expect(modeOf(def("2"), [env({ actionClasses: ["FsRead", "FsDelete"] })], NOW).mode).toBe("plan");
  });

  it("anything_else_asks_each_time", () => {
    expect(modeOf(def("1"), [env()], NOW).mode).toBe("ask");
    expect(modeOf(def("2"), [], NOW).mode).toBe("ask");
    expect(modeOf(def("2"), [env({ expiresAtMs: NOW })], NOW).mode).toBe("ask");
    expect(modeOf(def("2"), [env({ sessionId: "s1" })], NOW).mode).toBe("ask");
    expect(modeOf(null, [env()], NOW).mode).toBe("ask");
  });

  it("the_newest_live_default_envelope_counts", () => {
    const older = env({ id: "a", grantedAtMs: NOW - 2 * H });
    const newer = env({ id: "b", grantedAtMs: NOW - H });
    expect(defaultEnvelope([older, newer], NOW)?.id).toBe("b");
    expect(defaultEnvelope([newer, older], NOW)?.id).toBe("b");
  });

  it("the_end_text_says_when_and_how_long", () => {
    const t = endsText(NOW + 2 * H + 5 * 60_000, NOW);
    expect(t).toContain("2 h 5 m left");
    expect(endsText(NOW + 30 * 60_000, NOW)).toContain("30 m left");
  });
});

describe("mode actions", () => {
  it("safe_prepares_the_level_only_when_the_default_is_not_hic_2", async () => {
    const a = fakeIo({ level: "1" });
    const p = await prepareSafe(a.io, 8, def("1"));
    expect(p.kind === "safe" && p.level?.id).toBe("lvl-2");
    const b = fakeIo({ level: "2" });
    const q = await prepareSafe(b.io, 8, def("2"));
    expect(q.level).toBeNull();
    expect(b.calls).not.toContain("defaultSetPrepare:2");
  });

  it("confirm_grants_the_envelope_before_the_level_and_a_refused_envelope_leaves_the_level", async () => {
    const a = fakeIo({ level: "1" });
    const p = await prepareSafe(a.io, 8, def("1"));
    await confirmSwitch(a.io, p);
    expect(a.calls.filter((c) => c.includes("Confirm"))).toEqual(["envelopeGrantConfirm:safe-c1", "defaultSetConfirm:lvl-2"]);
    const b = fakeIo({ level: "1" });
    b.io.envelopeGrantConfirm = async () => {
      throw new Error("the time to confirm has passed");
    };
    const q = await prepareSafe(b.io, 8, def("1"));
    await expect(confirmSwitch(b.io, q)).rejects.toThrow("passed");
    expect(b.calls).not.toContain("defaultSetConfirm:lvl-2");
  });

  it("ask_each_time_revokes_every_live_default_envelope_and_returns_to_hic_1", async () => {
    const a = fakeIo({ level: "2", envs: [env({ id: "d1" }), env({ id: "s1", sessionId: "sess" }), env({ id: "old", expiresAtMs: NOW - 1 })] });
    await switchToAsk(a.io);
    expect(a.calls).toContain("envelopeRevoke:d1");
    expect(a.calls).not.toContain("envelopeRevoke:s1");
    expect(a.calls).not.toContain("envelopeRevoke:old");
    expect(a.calls).toContain("defaultSetConfirm:lvl-1");
    expect(a.st.level).toBe("1");
  });

  it("ask_each_time_keeps_a_member_who_chose_observe_only", async () => {
    const a = fakeIo({ level: "0" });
    await switchToAsk(a.io);
    expect(a.calls.some((c) => c.startsWith("defaultSetPrepare"))).toBe(false);
  });
});

describe("AutonomyModesPanel", () => {
  it("shows_the_mode_in_force_and_what_a_mode_covers_today", async () => {
    const a = fakeIo({ level: "2", envs: [env()] });
    const m = await mount(a.io);
    expect(m.q("[data-testid=autonomy-mode-now]")?.textContent).toContain("Auto for safe actions");
    expect(m.q("[data-testid=autonomy-mode-now]")?.textContent).toContain("left");
    expect(m.host.textContent).toContain(MODES_TODAY);
    expect(m.radio("safe").checked).toBe(true);
    expect(m.host.textContent).not.toContain("—");
    m.root.unmount();
  });

  // 0.6.4 (ADR-2026-12-18-fewer-prompts): the safe mode renews while the member uses Core, and the
  // panel says so beside its end time and Revoke; a plan does not renew and says nothing of it.
  it("the_safe_mode_says_it_renews_while_in_use_and_a_plan_does_not", async () => {
    const a = fakeIo({ level: "2", envs: [env()] });
    const m = await mount(a.io);
    expect(m.q("[data-testid=autonomy-mode-now]")?.textContent).toContain("renews while you use Core");
    expect(MODES_TODAY).toContain("Allow for this session");
    m.root.unmount();
    const p = fakeIo({ level: "2", envs: [env({ actionClasses: ["FsRead", "FsWrite"] })] });
    const pm = await mount(p.io);
    expect(pm.q("[data-testid=autonomy-mode-now]")?.textContent).not.toContain("renews");
    pm.root.unmount();
  });

  // 0.6.4 (owner A1, B1, C1; ADR-2026-12-19-agent-runs-ordinary-commands): the copy says what
  // the engine now does: ordinary commands run, the owner's list still asks, Codex and goose are
  // covered, and what always asked still asks.
  it("what_a_mode_covers_today_names_what_runs_and_what_still_asks", () => {
    for (const w of ["ordinary commands", "Codex", "goose", "pushing", "sending data out", "installing", "sudo", "screen control", "outside your folders", "web page", "Signing", "money", "keys", "publishing"]) {
      expect(MODES_TODAY, w).toContain(w);
    }
    expect(MODES_TODAY).not.toContain("not covered by a mode yet");
    expect(MODE_COPY.safe.what).toContain("ordinary commands");
    expect(MODE_COPY.safe.what).toContain("still ask");
    for (const t of [MODES_TODAY, MODE_COPY.safe.what]) expect(t).not.toMatch(/—/);
  });

  it("auto_for_safe_actions_changes_nothing_until_confirmed_after_the_guard", async () => {
    const a = fakeIo({ level: "1" });
    const m = await mount(a.io);
    await act(async () => m.radio("safe").click());
    await m.click(m.q("[data-testid=mode-review]"));
    expect(a.calls).toContain("safePrepare:8");
    expect(m.q("[data-testid=mode-consequences]")?.textContent).toContain("ShellExec");
    expect(m.q("[data-testid=mode-consequences]")?.textContent).toContain("HIC-2");
    // A confirm inside the guard is ignored.
    await m.click(m.q("[data-testid=mode-confirm]"));
    expect(a.calls.some((c) => c.startsWith("envelopeGrantConfirm"))).toBe(false);
    a.st.now += MODE_CONFIRM_GUARD_MS + 1;
    await m.click(m.q("[data-testid=mode-confirm]"));
    expect(a.calls).toContain("envelopeGrantConfirm:safe-c1");
    expect(a.calls).toContain("defaultSetConfirm:lvl-2");
    expect(m.host.textContent).toContain("Auto for safe actions is on.");
    m.root.unmount();
  });

  it("a_plan_card_shows_the_plan_verbatim_and_what_still_asks_then_approves_it", async () => {
    const a = fakeIo({ level: "1" });
    const m = await mount(a.io);
    await act(async () => m.radio("plan").click());
    expect(m.q("[data-testid=plan-text]")).not.toBeNull();
    await m.click(m.q("[data-testid=mode-review]"));
    const card = m.q("[data-testid=autonomy-mode-confirm]");
    expect(card?.textContent).toContain("Approve this plan?");
    expect(card?.textContent).toContain(planCardBody(3));
    expect([...(m.q("[data-testid=plan-steps]")?.querySelectorAll("li") ?? [])].map((li) => li.textContent)).toEqual(PLAN.plan.steps);
    expect(m.q("[data-testid=plan-still-asks]")?.textContent).toContain("Pushing a branch");
    expect(card?.textContent).toContain("/home/m/work/app");
    a.st.now += MODE_CONFIRM_GUARD_MS + 1;
    await m.click(m.q("[data-testid=mode-confirm]"));
    expect(a.calls).toContain("planConfirm:plan-c1");
    expect(m.q("[data-testid=autonomy-mode-now]")?.textContent).toContain("Approve the plan");
    m.root.unmount();
  });

  it("a_refused_plan_says_why_and_grants_nothing", async () => {
    const a = fakeIo({ level: "1" });
    a.io.planPrepare = async () => {
      throw new Error("/home/m/other is not inside a folder the member granted for writing");
    };
    const m = await mount(a.io);
    await act(async () => m.radio("plan").click());
    await m.click(m.q("[data-testid=mode-review]"));
    expect(m.host.querySelector("[role=alert]")?.textContent).toContain("not inside a folder");
    expect(m.q("[data-testid=autonomy-mode-confirm]")).toBeNull();
    m.root.unmount();
  });

  it("switching_to_ask_each_time_revokes_and_says_so", async () => {
    const a = fakeIo({ level: "2", envs: [env({ id: "d1" })] });
    const m = await mount(a.io);
    await act(async () => m.radio("ask").click());
    await m.click(m.q("[data-testid=mode-review]"));
    expect(a.calls).toContain("envelopeRevoke:d1");
    expect(m.q("[data-testid=autonomy-mode-now]")?.textContent).toContain(MODE_COPY.ask.name);
    m.root.unmount();
  });

  it("each_live_envelope_is_listed_with_a_revoke", async () => {
    const a = fakeIo({ level: "2", envs: [env({ id: "d1" }), env({ id: "s9", sessionId: "hermes:s9" })] });
    const m = await mount(a.io);
    const list = m.q("[data-testid=envelope-list]");
    expect(list?.textContent).toContain("Every new session");
    expect(list?.textContent).toContain("Session hermes:s9");
    expect(list?.textContent).toContain("3 of 1000 actions used");
    const revoke = [...(list?.querySelectorAll("button") ?? [])].find((b) => b.textContent === "Revoke");
    await m.click(revoke ?? null);
    expect(a.calls).toContain("envelopeRevoke:d1");
    // Honest: revoking stops what comes next; a command already running is not stopped yet.
    expect(m.host.querySelector("[role=status]")?.textContent).toContain("already running");
    m.root.unmount();
  });

  it("an_unreadable_mode_is_said_never_invented", async () => {
    const a = fakeIo();
    a.io.defaultGet = async () => {
      throw new Error("the level store is unreadable");
    };
    const m = await mount(a.io);
    expect(m.host.querySelector("[role=alert]")?.textContent).toContain("could not be read");
    expect(m.q("[data-testid=autonomy-mode-now]")).toBeNull();
    m.root.unmount();
  });
});
