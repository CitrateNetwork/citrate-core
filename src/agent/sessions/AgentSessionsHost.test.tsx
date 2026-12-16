// 0.6.2 (A-04): the chat surface with sessions. Switching hides, never unmounts: the main chat and
// every session keep their unsent text, and a reading position is put back when a view returns.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { store } from "../../shell/store";
import { agentProfile, resetAgentProfile, setAgentHarness } from "../agentProfile";
import { AgentSessionsHost, MAIN_PANEL_ID, mainStatusOf } from "./AgentSessionsHost";
import { AcpReplay } from "./fixtures/acpSessionReplay";
import { MAIN_SESSION_ID } from "./sessionsModel";
import { agentSessions, configureAgentSessions, draftOf, openAgentSession, resetAgentSessions, sendInSession, showSession } from "./sessionsRuntime";
import type { SwitcherRuntimeRow } from "./AgentSessionSwitcher";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const ROWS: SwitcherRuntimeRow[] = [
  { id: "hermes", label: "Hermes", version: "4e0f6f9165c7", license: "Apache-2.0", delivery: "bundled", acp: "supported", runnable: true, acpDefault: false, reason: null },
  { id: "goose", label: "goose", version: "1.63.0", license: "Apache-2.0", delivery: "bundled", acp: "supported", runnable: true, acpDefault: false, reason: null },
];
const goose = { id: "goose", label: "goose", runnable: true, reason: null };

let host: HTMLDivElement;
let root: Root;
let api: AcpReplay;

function wire() {
  api = new AcpReplay();
  configureAgentSessions({ api, systemPrompt: () => "system", cloud: () => false, approve: async () => false, notify: () => undefined });
}

beforeEach(() => {
  resetAgentSessions();
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});

afterEach(() => {
  act(() => root.unmount());
  host.remove();
  resetAgentSessions();
});

async function mount(enabled = true) {
  await act(async () => {
    root.render(
      <AgentSessionsHost store={store} s={store.state} enabled={enabled} list={async () => ROWS}>
        <textarea data-testid="main-input" defaultValue="" />
      </AgentSessionsHost>,
    );
  });
  // The host wires the app's own bridge on mount; the tests then drive the replay instead.
  wire();
}

const q = <T extends HTMLElement>(testId: string) => host.querySelector<T>(`[data-testid="${testId}"]`);

/** Give a transcript a size and a settable position (jsdom lays nothing out). */
function sized(el: HTMLElement, height: number, pane: number) {
  let top = 0;
  Object.defineProperty(el, "scrollHeight", { configurable: true, get: () => height });
  Object.defineProperty(el, "clientHeight", { configurable: true, get: () => pane });
  Object.defineProperty(el, "scrollTop", { configurable: true, get: () => top, set: (v: number) => { top = v; } });
}

describe("agent sessions host (A-04)", () => {
  it("without an ACP host it renders the main chat alone", async () => {
    await mount(false);
    expect(q("agent-session-switcher")).toBeNull();
    expect(q("main-input")).not.toBeNull();
  });

  it("opening a session hides the main chat without unmounting it, so its unsent text stays", async () => {
    await mount();
    const main = q<HTMLTextAreaElement>("main-input")!;
    main.value = "half a thought";
    let id = "";
    await act(async () => {
      const r = openAgentSession(goose);
      if (r.ok) id = r.id;
    });
    const panel = host.querySelector<HTMLElement>(`#${MAIN_PANEL_ID}`)!;
    expect(panel.hidden).toBe(true);
    expect(panel.style.display).toBe("none");
    expect(q<HTMLTextAreaElement>("main-input")).toBe(main);
    expect(main.value).toBe("half a thought");
    const pane = q(`agent-session-pane-${id}`)!;
    expect(pane.hidden).toBe(false);
    expect(pane.getAttribute("role")).toBe("tabpanel");
    expect(pane.getAttribute("aria-labelledby")).toBe(`agent-session-tab-${id}`);
    // Back to the main chat: the session's pane is hidden, still mounted, with its own text.
    const input = q<HTMLTextAreaElement>(`agent-session-input-${id}`)!;
    await act(async () => {
      input.value = "for goose";
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => showSession(MAIN_SESSION_ID));
    expect(panel.hidden).toBe(false);
    expect(q(`agent-session-pane-${id}`)!.hidden).toBe(true);
    expect(q<HTMLTextAreaElement>(`agent-session-input-${id}`)).toBe(input);
    expect(input.value).toBe("for goose");
    expect(api.closed).toEqual([]);
  });

  it("a session's unsent text survives leaving the Chat tab (the pane unmounts) and returns with it", async () => {
    await mount();
    let id = "";
    await act(async () => {
      const r = openAgentSession(goose);
      if (r.ok) id = r.id;
    });
    const input = q<HTMLTextAreaElement>(`agent-session-input-${id}`)!;
    // React reads a textarea's change from its native value setter.
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
    await act(async () => {
      set.call(input, "kept across tabs");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(draftOf(id)).toBe("kept across tabs");
    act(() => root.unmount());
    root = createRoot(host);
    await mount();
    expect(agentSessions.get().sessions.map((s) => s.id)).toEqual([id]);
    expect(q<HTMLTextAreaElement>(`agent-session-input-${id}`)!.value).toBe("kept across tabs");
  });

  it("a session returns to the place the member was reading, even if the webview dropped the offset while hidden", async () => {
    await mount();
    let id = "";
    await act(async () => {
      const r = openAgentSession(goose);
      if (r.ok) id = r.id;
    });
    const log = q(`agent-session-log-${id}`)!;
    sized(log, 1000, 300);
    await act(async () => {
      log.scrollTop = 120;
      log.dispatchEvent(new Event("scroll", { bubbles: true }));
    });
    await act(async () => showSession(MAIN_SESSION_ID));
    // A hidden element loses its offset in some webviews; a scroll event while hidden is ignored.
    await act(async () => {
      log.scrollTop = 0;
      log.dispatchEvent(new Event("scroll", { bubbles: true }));
    });
    await act(async () => showSession(id));
    expect(log.scrollTop).toBe(120);
  });

  it("signing out closes every agent session through the host's wiring", async () => {
    act(() => store.setState({ signedIn: true }));
    await mount();
    const a = openAgentSession(goose);
    const b = openAgentSession({ ...goose, id: "codex", label: "Codex" });
    if (!a.ok || !b.ok) throw new Error("not opened");
    const turn = sendInSession(a.id, "hi");
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts).toEqual(["hi"]));
    expect(agentSessions.get().sessions.length).toBe(2);
    // The member signs out: nothing calls closeAllAgentSessions but the host's subscription.
    act(() => store.setState({ signedIn: false }));
    expect(agentSessions.get().sessions).toEqual([]);
    expect(agentSessions.get().activeId).toBe(MAIN_SESSION_ID);
    await turn;
    expect(api.cancelled).toEqual([api.id(1)]);
    expect(api.closed).toEqual([api.id(1)]);
  });

  it("a state change while signed out (a preview that never signed in) closes no session", async () => {
    act(() => store.setState({ signedIn: false }));
    await mount();
    const a = openAgentSession(goose);
    if (!a.ok) throw new Error("not opened");
    act(() => store.setState({ signedIn: false }));
    expect(agentSessions.get().sessions.map((x) => x.id)).toEqual([a.id]);
  });

  it("a session's reply sits in the agent bubble, as the main chat's does; the member's text stays in their own (L4-WP13b)", async () => {
    await mount();
    let id = "";
    await act(async () => {
      const r = openAgentSession(goose);
      if (r.ok) id = r.id;
    });
    const turn = sendInSession(id, "plan my week");
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts).toEqual(["plan my week"]));
    const log = () => q(`agent-session-pane-${id}`)!;
    // While the agent is working, its placeholder already sits in the bubble (the main chat bubbles a streaming turn too).
    await vi.waitFor(() => expect(log().querySelector(".chat-msg-agent .chat-bubble-agent")?.textContent).toContain("Working"));
    await act(async () => {
      api.say(api.id(1), "Here is the plan.");
      api.finish(api.id(1));
      await turn;
    });
    const agentBubbles = log().querySelectorAll(".chat-bubble-agent");
    expect(agentBubbles).toHaveLength(1);
    expect(agentBubbles[0].textContent).toContain("Here is the plan.");
    // The agent's name stays above its bubble, not inside it.
    expect(agentBubbles[0].textContent).not.toContain("goose");
    expect(agentBubbles[0].closest(".chat-msg-agent")?.textContent).toContain("goose");
    const you = log().querySelector(".chat-msg-you .chat-bubble-you");
    expect(you?.textContent).toContain("plan my week");
    expect(you?.querySelector(".chat-bubble-agent")).toBeNull();
  });

  it("leaving the Chat tab counts a session's reply as unread and says so; coming back clears it (review 1782 item 7)", async () => {
    await mount();
    const notes: string[] = [];
    configureAgentSessions({ api, systemPrompt: () => "system", cloud: () => false, approve: async () => false, notify: (t) => notes.push(t) });
    let id = "";
    await act(async () => {
      const r = openAgentSession(goose);
      if (r.ok) id = r.id;
    });
    const turn = sendInSession(id, "hi");
    await vi.waitFor(() => expect(api.core(api.id(1)).prompts).toEqual(["hi"]));
    // The member opens another place: the chat surface (and this host) unmounts; the tab stays active.
    act(() => root.unmount());
    api.say(api.id(1), "hello");
    api.finish(api.id(1));
    await turn;
    expect(agentSessions.get().activeId).toBe(id);
    expect(agentSessions.get().sessions[0].unread).toBe(1);
    expect(notes).toContain("goose answered.");
    root = createRoot(host);
    await mount();
    expect(agentSessions.get().sessions[0].unread).toBe(0);
  });

  it("New Hermes chat says the main chat now runs on Hermes; a refused one puts the earlier agent back as it was (review 1782 item 6)", async () => {
    resetAgentProfile();
    expect(setAgentHarness("goose", [goose])).toBeNull();
    const toasts: string[] = [];
    const toast = vi.spyOn(store, "toast").mockImplementation((t: string) => void toasts.push(t));
    const newChat = vi.spyOn(store, "newChat").mockReturnValueOnce(false).mockReturnValueOnce(true);
    try {
      await mount();
      await act(async () => q<HTMLButtonElement>("agent-new-chat-open")!.click());
      await act(async () => q<HTMLButtonElement>("agent-new-chat-start-hermes")!.click());
      // Refused (a reply is running in the main chat): the member's agent is goose again, untouched.
      expect(q("agent-new-chat-note")?.textContent).toBe("Finish or stop the current reply in the main chat first.");
      expect(agentProfile().harness).toBe("goose");
      expect(toasts).toEqual([]);
      await act(async () => q<HTMLButtonElement>("agent-new-chat-start-hermes")!.click());
      expect(agentProfile().harness).toBe("hermes");
      expect(toasts).toEqual(["New chats in the main chat now run on Hermes. You can change this under Agent, Agents."]);
    } finally {
      toast.mockRestore();
      newChat.mockRestore();
      resetAgentProfile();
    }
  });

  it("New Hermes chat when Hermes already answers says nothing extra", async () => {
    resetAgentProfile();
    const toasts: string[] = [];
    const toast = vi.spyOn(store, "toast").mockImplementation((t: string) => void toasts.push(t));
    const newChat = vi.spyOn(store, "newChat").mockReturnValue(true);
    try {
      await mount();
      await act(async () => q<HTMLButtonElement>("agent-new-chat-open")!.click());
      await act(async () => q<HTMLButtonElement>("agent-new-chat-start-hermes")!.click());
      expect(agentProfile().harness).toBe("hermes");
      expect(toasts).toEqual([]);
    } finally {
      toast.mockRestore();
      newChat.mockRestore();
    }
  });

  it("the main chat's status comes from the store: idle, working, or waiting on its own card", () => {
    const card = (origin: string) => ({ origin }) as never;
    expect(mainStatusOf({ chatStatus: "ready", queue: [] } as never, 0)).toBe("idle");
    expect(mainStatusOf({ chatStatus: "streaming", queue: [] } as never, 0)).toBe("working");
    expect(mainStatusOf({ chatStatus: "streaming", queue: [card("chat agent")] } as never, 0)).toBe("approval");
    // A card that belongs to a side session does not make the main chat "waiting".
    expect(mainStatusOf({ chatStatus: "streaming", queue: [card("chat agent")] } as never, 1)).toBe("working");
    expect(mainStatusOf({ chatStatus: "streaming", queue: [card("wallet")] } as never, 0)).toBe("working");
  });
});
