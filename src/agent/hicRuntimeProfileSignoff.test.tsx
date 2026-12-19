// 0.6.3 (AUTONOMY-IMPL AI-3): the runtime permission profile sign-off screen and its first-use
// gate (spec AUTONOMY-REVIEW 4.6, 4.7 and the 4.8 scenarios "First use of Codex asks for a
// sign-off", "Choosing ask each time is honoured", "A damaged profile file never widens anything",
// "A runtime outside the verified set gets only ask each time"). Core's runtime_profile_* replies
// are stubbed on the bridge; the screen and the gate are the real ones.
// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { bridge } from "../bridge";
import type { ProfileConfirmation, ProfileTerms, ProfileVersion, RuntimeProfileView } from "./hicRuntimeProfile";
import { currentSignoff, finishSignoff, needsSignoff, registerSignoffHost, resetSignoffGateForTests, runtimeProfileGate, signoffHostMounted } from "./hicRuntimeProfileGate";
import { folderLooksUsable, RuntimeProfileSignoff, RuntimeProfileSignoffHost, SIGNOFF_GUARD_MS, signoffCopy, termsToSign } from "./hicRuntimeProfileSignoff";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement | null = null;
let root: Root | null = null;
afterEach(() => {
  act(() => root?.unmount());
  host?.remove();
  host = null;
  root = null;
  vi.restoreAllMocks();
  vi.useRealTimers();
  resetSignoffGateForTests();
});

const terms = (runtimeId: string, patch: Partial<ProfileTerms> = {}): ProfileTerms => ({
  runtimeId,
  profileId: runtimeId === "codex" ? "coding-in-a-repo" : "long-tasks",
  mode: "auto_safe",
  folders: runtimeId === "codex" ? { kind: "session_worktree", roots: [] } : { kind: "granted", roots: [] },
  commands: "any_in_folder",
  network: { kind: "open", hosts: [] },
  installs: "ask",
  gitRemote: "ask",
  turnLimit: "long",
  stillAsks: [],
  ...patch,
});

const view = (runtimeId: string, patch: Partial<RuntimeProfileView> = {}): RuntimeProfileView => ({
  runtimeId,
  state: "none",
  reason: null,
  current: null,
  offered: terms(runtimeId),
  offersAuto: true,
  ...patch,
});

const confirmation = (runtimeId: string): ProfileConfirmation => ({
  id: "pc-1",
  runtimeId,
  version: 1,
  termsHash: "0xabc",
  widens: true,
  // Core's own lines (runtime_profile.rs `changes`) for the default Codex profile.
  changes: [
    "How it works: acts without asking inside these limits.",
    "Folders: only the copy of the repo Core makes for each session.",
    "Push and pull requests: asks before every push and pull request.",
    "Always asks you: signing, spending or sending SALT, your keys, and any change to its own permissions.",
  ],
  expiresAtMs: Date.now() + 120_000,
});

const signed = (t: ProfileTerms): ProfileVersion => ({ version: 1, terms: t, termsHash: "0xabc", signedAtMs: 1, signedBy: "local-member", deviceId: "unknown-device", supersedes: null, revokedAtMs: null });

async function mount(node: ReactNode) {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  await act(async () => {
    root?.render(node);
  });
}

const flush = () => new Promise((r) => setTimeout(r, 0));
const q = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const button = (text: string) => [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === text) ?? null;
const click = async (b: HTMLElement | null) => {
  expect(b).not.toBeNull();
  await act(async () => {
    b?.click();
  });
};
const type = async (el: HTMLElement | null, value: string) => {
  const input = el as HTMLInputElement;
  await act(async () => {
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
    set?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
};

describe("sign-off copy", () => {
  it("says what each runtime may do, what still asks, and no em-dash or overclaim", () => {
    for (const rt of ["codex", "goose", "hermes", "gemini"]) {
      for (const auto of [true, false]) {
        const c = signoffCopy(rt, auto);
        const all = [c.title, ...c.paragraphs].join(" ");
        expect(all).not.toMatch(/\u2014|\u2013/);
        expect(all).not.toMatch(/dogfood/i);
        // Lines the spec has that this build does not keep yet are not promised.
        expect(all).not.toMatch(/up to an hour|Settings, Agent, Runtimes|from the listed sites/);
      }
    }
    expect(signoffCopy("codex", true).title).toBe("Set up Codex for coding in your repo");
    expect(signoffCopy("codex", true).paragraphs.join(" ")).toMatch(/asks you before it pushes code, opens a pull request/);
    expect(signoffCopy("goose", true).title).toBe("Set up goose for long tasks");
    // Review of #1875: only what this build keeps.
    const goose = signoffCopy("goose", true).paragraphs.join(" ");
    expect(goose).toMatch(/runs commands in that folder without asking you, and they are not run in a sandbox/);
    expect(goose).toMatch(/outside the folder too/);
    expect(goose).toMatch(/best effort/);
    expect(goose).not.toMatch(/asks you before it writes outside the folder/i);
    expect(goose).not.toMatch(/sign anything|change its own permissions/);
    const codex = signoffCopy("codex", true).paragraphs.join(" ");
    expect(codex).toMatch(/every commit ask you first/);
    expect(codex).not.toMatch(/make commits without asking|run commands in its sandbox and/);
    const hermes = signoffCopy("hermes", true).paragraphs.join(" ");
    expect(hermes).toMatch(/asks you before every command, builds, tests and local commits included/);
    expect(hermes).not.toMatch(/make local commits/);
    expect(signoffCopy("goose", true).asksFolder).toBe(true);
    expect(signoffCopy("hermes", true).title).toBe("Set up Hermes");
    expect(signoffCopy("gemini", false).paragraphs.join(" ")).toMatch(/asks you before each action/);
  });

  it("fills the member's folder only where the profile names granted folders", () => {
    expect(termsToSign(view("goose"), " /Users/m/Work ").folders).toEqual({ kind: "granted", roots: ["/Users/m/Work"] });
    expect(termsToSign(view("codex"), "/Users/m/Work").folders).toEqual({ kind: "session_worktree", roots: [] });
    expect(folderLooksUsable("/Users/m/Work")).toBe(true);
    expect(folderLooksUsable("C:\\Users\\m\\Work")).toBe(true);
    for (const bad of ["", "  ", "Work", "~/Work", "/Users/m/../x"]) expect(folderLooksUsable(bad)).toBe(false);
  });
});

describe("the sign-off screen", () => {
  it("signs a Codex profile through prepare and confirm, after the read guard", async () => {
    vi.spyOn(bridge.hic, "runtimeProfileGet").mockResolvedValue(view("codex"));
    const prepare = vi.spyOn(bridge.hic, "runtimeProfilePrepare").mockResolvedValue(confirmation("codex"));
    const confirm = vi.spyOn(bridge.hic, "runtimeProfileConfirm").mockResolvedValue(signed(terms("codex")));
    const done = vi.fn();
    await mount(<RuntimeProfileSignoff runtimeId="codex" onDone={done} />);
    expect(document.body.textContent).toMatch(/Set up Codex for coding in your repo/);
    await click(button("Review and sign"));
    expect(prepare).toHaveBeenCalledWith(terms("codex"));
    // Core's list is shown as it is, under a heading that does not claim every line runs unasked.
    expect(q("runtime-profile-changes")?.querySelectorAll("li")).toHaveLength(4);
    expect(q("runtime-profile-changes")?.textContent).toContain("Always asks you: signing, spending or sending SALT");
    expect(document.body.textContent).toMatch(/Version 1\. What this profile does:/);
    expect(document.body.textContent).not.toMatch(/without asking you:/);
    // A confirm in the first moments (a held Enter, a double click) is ignored.
    await click(button("Sign and start"));
    expect(confirm).not.toHaveBeenCalled();
    await act(async () => {
      await new Promise((r) => setTimeout(r, SIGNOFF_GUARD_MS + 20));
    });
    await click(button("Sign and start"));
    expect(confirm).toHaveBeenCalledWith("pc-1");
    expect(done).toHaveBeenCalledWith("signed");
  });

  it("goose needs a usable folder before it can be reviewed, and sends it", async () => {
    vi.spyOn(bridge.hic, "runtimeProfileGet").mockResolvedValue(view("goose"));
    const prepare = vi.spyOn(bridge.hic, "runtimeProfilePrepare").mockResolvedValue(confirmation("goose"));
    await mount(<RuntimeProfileSignoff runtimeId="goose" onDone={vi.fn()} />);
    expect(button("Review and sign")).toBeNull();
    await type(q("runtime-profile-folder"), "Work");
    expect(button("Review and sign")).toBeNull();
    await type(q("runtime-profile-folder"), "/Users/m/Work/report");
    await click(button("Review and sign"));
    expect(prepare.mock.calls[0][0].folders).toEqual({ kind: "granted", roots: ["/Users/m/Work/report"] });
  });

  it("ask me each time stores nothing and discards a prepared profile", async () => {
    vi.spyOn(bridge.hic, "runtimeProfileGet").mockResolvedValue(view("codex"));
    vi.spyOn(bridge.hic, "runtimeProfilePrepare").mockResolvedValue(confirmation("codex"));
    const confirm = vi.spyOn(bridge.hic, "runtimeProfileConfirm");
    const discard = vi.spyOn(bridge.hic, "runtimeProfileDiscard").mockResolvedValue(undefined);
    const done = vi.fn();
    await mount(<RuntimeProfileSignoff runtimeId="codex" onDone={done} />);
    await click(button("Review and sign"));
    await click(button("Ask me each time instead"));
    expect(discard).toHaveBeenCalledWith("pc-1");
    expect(confirm).not.toHaveBeenCalled();
    expect(done).toHaveBeenCalledWith("ask_each_time");
  });

  it("core's refusal is shown and nothing is signed", async () => {
    vi.spyOn(bridge.hic, "runtimeProfileGet").mockResolvedValue(view("codex"));
    vi.spyOn(bridge.hic, "runtimeProfilePrepare").mockRejectedValue(new Error("the OS keyring is unavailable"));
    const done = vi.fn();
    await mount(<RuntimeProfileSignoff runtimeId="codex" onDone={done} />);
    await click(button("Review and sign"));
    expect(document.querySelector('[role="alert"]')?.textContent).toMatch(/Core did not sign this profile: the OS keyring is unavailable/);
    expect(done).not.toHaveBeenCalled();
    expect(button("Sign and start")).toBeNull();
  });

  it("a profile core cannot read offers only asking each time", async () => {
    vi.spyOn(bridge.hic, "runtimeProfileGet").mockResolvedValue(view("codex", { state: "unreadable", reason: "the saved runtime profiles do not verify" }));
    const prepare = vi.spyOn(bridge.hic, "runtimeProfilePrepare");
    await mount(<RuntimeProfileSignoff runtimeId="codex" onDone={vi.fn()} />);
    expect(document.body.textContent).toMatch(/could not read the saved profile \(the saved runtime profiles do not verify\)/);
    expect(button("Review and sign")).toBeNull();
    expect(button("Continue")).not.toBeNull();
    expect(prepare).not.toHaveBeenCalled();
  });

  it("a runtime outside the verified set is offered only ask each time", async () => {
    vi.spyOn(bridge.hic, "runtimeProfileGet").mockResolvedValue(view("gemini", { offersAuto: false, offered: terms("gemini", { mode: "ask_each_time" }) }));
    await mount(<RuntimeProfileSignoff runtimeId="gemini" onDone={vi.fn()} />);
    expect(document.body.textContent).toMatch(/asks you before each action/);
    expect(button("Review and sign")).toBeNull();
  });
});

describe("the first-use gate", () => {
  it("needs a sign-off only for a runtime with no profile that this build offers one for", () => {
    expect(needsSignoff(view("codex"))).toBe(true);
    expect(needsSignoff(view("codex", { state: "signed" }))).toBe(false);
    expect(needsSignoff(view("codex", { state: "unreadable" }))).toBe(false);
    expect(needsSignoff(view("gemini", { offersAuto: false }))).toBe(false);
    expect(needsSignoff(null)).toBe(false);
  });

  it("with no screen mounted, or a profile it cannot read, the session starts at once", async () => {
    const read = vi.fn(async () => view("codex"));
    expect(signoffHostMounted()).toBe(false);
    expect(await runtimeProfileGate("codex", read)).toBeNull();
    expect(read).not.toHaveBeenCalled();
    const off = registerSignoffHost();
    expect(signoffHostMounted()).toBe(true);
    expect(await runtimeProfileGate("codex", () => Promise.reject(new Error("no store")))).toBeNull();
    expect(await runtimeProfileGate("codex", async () => view("codex", { state: "signed" }))).toBeNull();
    off();
  });

  it("waits for the member, remembers ask each time for this run, and releases waiters when the screen goes", async () => {
    const off = registerSignoffHost();
    const first = runtimeProfileGate("codex", async () => view("codex"));
    await flush();
    expect(currentSignoff()?.runtimeId).toBe("codex");
    // A second session of the same runtime waits for the same answer.
    const second = runtimeProfileGate("codex", async () => view("codex"));
    await flush();
    finishSignoff("codex", "ask_each_time");
    expect(await first).toBe("ask_each_time");
    expect(await second).toBe("ask_each_time");
    expect(currentSignoff()).toBeNull();
    expect(await runtimeProfileGate("codex", async () => view("codex"))).toBeNull();
    const goose = runtimeProfileGate("goose", async () => view("goose"));
    await flush();
    off();
    expect(await goose).toBe("ask_each_time");
  });

  it("the host shows the waiting runtime's screen and answers the gate", async () => {
    vi.spyOn(bridge.hic, "runtimeProfileGet").mockResolvedValue(view("codex"));
    await mount(<RuntimeProfileSignoffHost />);
    expect(q("runtime-profile-signoff-dialog")).toBeNull();
    let answer: unknown = "pending";
    await act(async () => {
      void runtimeProfileGate("codex").then((o) => (answer = o));
      await new Promise((r) => setTimeout(r, 5));
    });
    expect(q("runtime-profile-signoff-dialog")?.getAttribute("aria-modal")).toBe("true");
    expect(q("runtime-profile-signoff")?.dataset.runtime).toBe("codex");
    await click(button("Ask me each time instead"));
    expect(answer).toBe("ask_each_time");
    expect(q("runtime-profile-signoff-dialog")).toBeNull();
  });

  // 0.6.4 (UX-DECLUTTER-064): the HIC control, and with it this host, sits in the chat's "⋯" menu,
  // which is hidden while closed. The dialog still shows: it renders into document.body.
  it("the dialog shows even when the host sits inside a hidden menu", async () => {
    vi.spyOn(bridge.hic, "runtimeProfileGet").mockResolvedValue(view("codex"));
    await mount(
      <div hidden data-testid="closed-menu">
        <RuntimeProfileSignoffHost />
      </div>,
    );
    await act(async () => {
      void runtimeProfileGate("codex");
      await new Promise((r) => setTimeout(r, 5));
    });
    const dialog = q("runtime-profile-signoff-dialog");
    expect(dialog).not.toBeNull();
    expect(dialog?.closest("[hidden]")).toBeNull();
    expect(q("closed-menu")?.contains(dialog)).toBe(false);
    expect(dialog?.parentElement).toBe(document.body);
    await click(button("Ask me each time instead"));
  });
});
