// 0.6.2 (A-02, A-04): the session switcher lists the main chat and every open agent session with
// its status in words, switches without closing, asks before closing, and the New chat picker
// shows core's availability per agent, the safety note and the bound.
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AgentSessionSwitcher, type AgentSessionSwitcherProps, type SwitcherRuntimeRow } from "./AgentSessionSwitcher";
import { MAIN_SESSION_ID, MAX_AGENT_SESSIONS, emptySessions, withActive, withOpened, withSession, type SessionsState } from "./sessionsModel";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const row = (over: Partial<SwitcherRuntimeRow>): SwitcherRuntimeRow => ({
  id: "hermes", label: "Hermes", version: "4e0f6f9165c7", license: "Apache-2.0", delivery: "bundled", acp: "supported", runnable: true, acpDefault: false, reason: null, ...over,
});
const ROWS = [row({}), row({ id: "goose", label: "goose" }), row({ id: "codex", label: "Codex" })];
const WINDOWS_ROWS = [
  row({}),
  row({ id: "goose", label: "goose", runnable: false, reason: "goose: not on Windows yet (external agents run on Windows once the Windows agent sandbox (L2-WP09) lands)" }),
  row({ id: "codex", label: "Codex", runnable: false, reason: "Codex: not on Windows yet (external agents run on Windows once the Windows agent sandbox (L2-WP09) lands)" }),
];

let host: HTMLDivElement;
let root: Root;
let shown: string[];
let closed: string[];
let openedRows: string[];
let hermes: number;

beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  shown = [];
  closed = [];
  openedRows = [];
  hermes = 0;
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

async function mount(state: SessionsState, over: Partial<AgentSessionSwitcherProps> = {}) {
  await act(async () => {
    root.render(
      <AgentSessionSwitcher
        state={state}
        main={{ title: "Main chat", status: "idle" }}
        mainPanelId="main-panel"
        list={async () => ROWS}
        onShow={(id) => shown.push(id)}
        onClose={(id) => closed.push(id)}
        onOpen={(r) => {
          openedRows.push(r.id);
          return null;
        }}
        onNewHermes={() => {
          hermes += 1;
          return null;
        }}
        {...over}
      />,
    );
  });
}

function two(): { state: SessionsState; a: string; b: string } {
  const a = withOpened(emptySessions(), "goose", "goose");
  const b = withOpened(a.state, "codex", "Codex");
  return { state: b.state, a: a.id!, b: b.id! };
}

const tab = (id: string) => host.querySelector<HTMLButtonElement>(`[data-session-tab="${id}"]`)!;
const q = <T extends HTMLElement>(testId: string) => host.querySelector<T>(`[data-testid="${testId}"]`);
const press = async (el: Element, key: string) => {
  await act(async () => {
    el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
  });
};

describe("agent session switcher (A-02, A-04)", () => {
  it("lists the main chat and every open session as tabs, with status in words", async () => {
    let { state, a, b } = two();
    state = withSession(state, a, (s) => ({ ...s, working: true }));
    state = withSession(state, b, (s) => ({ ...s, working: true, pendingApprovals: 2 }));
    await mount(state);
    const list = host.querySelector('[role="tablist"]')!;
    expect(list.getAttribute("aria-label")).toBe("Open chats and agent sessions");
    expect([...list.querySelectorAll('[role="tab"]')].map((t) => t.getAttribute("data-session-tab"))).toEqual([MAIN_SESSION_ID, a, b]);
    expect(tab(MAIN_SESSION_ID).getAttribute("aria-label")).toBe("Main chat: Idle");
    expect(tab(a).getAttribute("aria-label")).toBe("goose: Working");
    expect(tab(b).getAttribute("aria-label")).toBe("Codex: Waiting for your approval, 2 approvals waiting");
    expect(q(`agent-session-badge-${b}`)?.textContent).toBe("2");
    // The shown session is the selected tab and the only one in the tab order.
    expect(tab(b).getAttribute("aria-selected")).toBe("true");
    expect(tab(b).tabIndex).toBe(0);
    expect(tab(a).tabIndex).toBe(-1);
    expect(tab(a).getAttribute("aria-controls")).toBe(`agent-session-panel-${a}`);
    expect(tab(MAIN_SESSION_ID).getAttribute("aria-controls")).toBe("main-panel");
  });

  it("a press shows a session; arrows, Home and End move between them; nothing closes", async () => {
    const { state, a, b } = two();
    await mount(state);
    await act(async () => tab(a).click());
    await press(tab(b), "ArrowRight");
    await press(tab(b), "ArrowLeft");
    await press(tab(b), "Home");
    await press(tab(a), "End");
    expect(shown).toEqual([a, MAIN_SESSION_ID, a, MAIN_SESSION_ID, b]);
    expect(closed).toEqual([]);
  });

  it("closing asks first, lands on Keep open, and closes only on the explicit answer", async () => {
    const { state, a } = two();
    await mount(withSession(state, a, (s) => ({ ...s, working: true, pendingApprovals: 1 })));
    await act(async () => q<HTMLButtonElement>(`agent-session-close-${a}`)!.click());
    const confirm = q("agent-session-close-confirm")!;
    expect(confirm.getAttribute("role")).toBe("alertdialog");
    expect(confirm.textContent).toContain("Close goose?");
    expect(confirm.textContent).toContain("The reply in progress is stopped.");
    expect(confirm.textContent).toContain("Its waiting approval is declined.");
    expect(document.activeElement).toBe(q("agent-session-close-cancel"));
    expect(closed).toEqual([]);
    await act(async () => q<HTMLButtonElement>("agent-session-close-cancel")!.click());
    expect(q("agent-session-close-confirm")).toBeNull();
    expect(closed).toEqual([]);
    await act(async () => q<HTMLButtonElement>(`agent-session-close-${a}`)!.click());
    await act(async () => q<HTMLButtonElement>("agent-session-close-ok")!.click());
    expect(closed).toEqual([a]);
  });

  it("Delete on a session tab asks to close it, Escape keeps it, and the main chat cannot be closed", async () => {
    const { state, a } = two();
    await mount(state);
    await press(tab(MAIN_SESSION_ID), "Delete");
    expect(q("agent-session-close-confirm")).toBeNull();
    expect(q(`agent-session-close-${MAIN_SESSION_ID}`)).toBeNull();
    await press(tab(a), "Delete");
    expect(q("agent-session-close-confirm")).not.toBeNull();
    await press(q("agent-session-close-confirm")!, "Escape");
    expect(q("agent-session-close-confirm")).toBeNull();
    expect(closed).toEqual([]);
  });

  it("New chat lists Hermes, goose and Codex with core's availability and the safety note", async () => {
    await mount(emptySessions());
    const open = q<HTMLButtonElement>("agent-new-chat-open")!;
    expect(open.getAttribute("aria-expanded")).toBe("false");
    await act(async () => open.click());
    expect(open.getAttribute("aria-expanded")).toBe("true");
    const dialog = q("agent-new-chat")!;
    expect(dialog.getAttribute("role")).toBe("dialog");
    expect(dialog.getAttribute("aria-label")).toBe("Start a new chat");
    expect([...dialog.querySelectorAll("[data-harness]")].map((x) => x.getAttribute("data-harness"))).toEqual(["hermes", "goose", "codex"]);
    expect(q("agent-new-chat-status-goose")?.textContent).toBe("Ready");
    expect(q("agent-new-chat-safety")?.textContent).toContain("asks before it acts");
    expect(q("agent-new-chat-bound")?.textContent).toContain(`Up to ${MAX_AGENT_SESSIONS} agent sessions`);
    await act(async () => q<HTMLButtonElement>("agent-new-chat-start-codex")!.click());
    expect(openedRows).toEqual(["codex"]);
    expect(q("agent-new-chat")).toBeNull();
    expect(document.activeElement).toBe(q("agent-new-chat-open"));
  });

  it("on Windows goose and Codex say not available on Windows yet and cannot be started; Hermes can", async () => {
    await mount(emptySessions(), { list: async () => WINDOWS_ROWS });
    await act(async () => q<HTMLButtonElement>("agent-new-chat-open")!.click());
    expect(q("agent-new-chat-status-goose")?.textContent).toBe("Not available on Windows yet");
    expect(q("agent-new-chat-status-codex")?.textContent).toBe("Not available on Windows yet");
    expect(q<HTMLButtonElement>("agent-new-chat-start-goose")!.disabled).toBe(true);
    expect(q<HTMLButtonElement>("agent-new-chat-start-codex")!.disabled).toBe(true);
    expect(q<HTMLButtonElement>("agent-new-chat-start-hermes")!.disabled).toBe(false);
    await act(async () => q<HTMLButtonElement>("agent-new-chat-start-hermes")!.click());
    expect(hermes).toBe(1);
    expect(openedRows).toEqual([]);
  });

  it("the picker words each row as the Agents page does: Hermes is built in, core's reason is a detail line (review 1771 item 5)", async () => {
    await mount(emptySessions(), { list: async () => WINDOWS_ROWS });
    await act(async () => q<HTMLButtonElement>("agent-new-chat-open")!.click());
    expect(q("agent-new-chat-status-hermes")?.textContent).toBe("Built in");
    expect(q("agent-new-chat-why-hermes")).toBeNull();
    expect(q("agent-new-chat-why-goose")?.textContent).toBe("Details from this build: not on Windows yet (external agents run on Windows once the Windows agent sandbox (L2-WP09) lands)");
    const ids = q("agent-new-chat-start-goose")!.getAttribute("aria-describedby")!.split(" ");
    expect(ids.length).toBe(2);
    expect(host.querySelector(`#${ids[0]}`)?.textContent).toBe("This agent does not run on Windows in this build.");
  });

  it("at the bound, goose and Codex cannot be started and the picker says why; Hermes still can", async () => {
    let state = emptySessions();
    for (let i = 0; i < MAX_AGENT_SESSIONS; i++) state = withOpened(state, "goose", "goose").state;
    await mount(withActive(state, MAIN_SESSION_ID));
    await act(async () => q<HTMLButtonElement>("agent-new-chat-open")!.click());
    expect(q<HTMLButtonElement>("agent-new-chat-start-goose")!.disabled).toBe(true);
    expect(q<HTMLButtonElement>("agent-new-chat-start-hermes")!.disabled).toBe(false);
    expect(q("agent-new-chat-bound")?.textContent).toContain("Close a session to start another.");
  });

  it("a refusal from the app stays in the picker as a status line", async () => {
    await mount(emptySessions(), { onNewHermes: () => "Finish or stop the current reply in the main chat first." });
    await act(async () => q<HTMLButtonElement>("agent-new-chat-open")!.click());
    await act(async () => q<HTMLButtonElement>("agent-new-chat-start-hermes")!.click());
    expect(q("agent-new-chat-note")?.textContent).toBe("Finish or stop the current reply in the main chat first.");
    expect(q("agent-new-chat")).not.toBeNull();
  });

  it("an unreadable agent list says so and offers nothing to start", async () => {
    await mount(emptySessions(), {
      list: async () => {
        throw new Error("unavailable");
      },
    });
    await act(async () => q<HTMLButtonElement>("agent-new-chat-open")!.click());
    expect(q("agent-new-chat")?.querySelector('[role="alert"]')?.textContent).toContain("unavailable");
    expect(q("agent-new-chat-list")).toBeNull();
  });
});
