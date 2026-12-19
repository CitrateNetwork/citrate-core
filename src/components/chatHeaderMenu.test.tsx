// 0.6.4 (lane UX-DECLUTTER-064): the chat header's "⋯" menu. Owner ask: the badges, toggles and
// routers above the chat crowd the window; one dropdown holds them. The header keeps the agent
// chip, the model chip, New chat, the local model's progress (only while it downloads) and the "⋯"
// button. The menu holds the command bar, Can see, History, Monitor, the provider label, the HIC
// control and the Simple/Advanced switch. It is a keyboard-usable disclosure: Enter or click opens
// it and focuses the first control, Up and Down move, Escape closes it and focus returns to "⋯".
//
// Data source (Rule 7): none new (AppState and the chat view slice, src/components/chatView.ts).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AgentChat } from "./AgentChat";
import { ChatHeaderMenu, ChatMenuItem, focusablesIn } from "./ChatHeaderMenu";
import { chatView, setChatView } from "./chatView";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import { setEnvelopeForAuthority } from "../fl/authority";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  setChatView("simple");
  store.setState({ ...freshState("p1"), chatStatus: "ready", chatQueue: [], chatHermesDown: null, chatProviderLabel: "local · llama-server", chatProviderKind: "local" });
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  setEnvelopeForAuthority(null);
  setChatView("simple");
  vi.restoreAllMocks();
});
const q = (id: string) => host.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const key = (el: Element, k: string) =>
  act(() => {
    el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
  });
const renderChat = (extra: { identitySlot?: JSX.Element; hicSlot?: JSX.Element } = {}) => act(() => root.render(<AgentChat store={store} s={store.state} {...extra} />));

describe("0.6.4 chat header: what stays visible", () => {
  it("header_shows_only_identity_model_new_chat_and_the_menu_button", () => {
    renderChat({ identitySlot: <span data-testid="l1-identity">Hermes</span>, hicSlot: <span data-testid="l2-hic">HIC-2</span> });
    const header = q("chat-header")!;
    const panel = q("chat-menu-panel")!;
    // Visible in the header row.
    for (const id of ["l1-identity", "model-chip", "new-chat", "chat-menu"]) {
      expect(header.contains(q(id)), id).toBe(true);
      expect(panel.contains(q(id)), id).toBe(false);
    }
    // Everything else lives in the closed menu panel.
    for (const id of ["open-command-bar", "open-context", "open-chat-history", "open-activity-monitor", "chat-provider", "l2-hic", "chat-view-switch"]) {
      expect(panel.contains(q(id)), id).toBe(true);
    }
    expect(panel.hidden).toBe(true);
    expect(q("chat-menu")!.getAttribute("aria-expanded")).toBe("false");
    expect(q("chat-menu")!.getAttribute("aria-controls")).toBe(panel.id);
    expect(q("chat-menu")!.getAttribute("aria-label")).toBe("Chat options");
  });

  it("download_status_shows_only_while_the_local_model_downloads", () => {
    renderChat();
    expect(q("dash-model-dl")).toBeNull();
    act(() => store.setState({ modelState: "downloading", modelTotalBytes: 100, modelDownloadedBytes: 40, modelRetryInSecs: null }));
    renderChat();
    expect(q("dash-model-dl")?.textContent).toBe("local model · 40%");
    expect(q("chat-header")!.contains(q("dash-model-dl"))).toBe(true);
    expect(q("chat-menu-panel")!.contains(q("dash-model-dl"))).toBe(false);
  });

  it("the_provider_label_moves_into_the_menu_with_its_live_text", () => {
    renderChat();
    expect(q("chat-provider")?.textContent).toBe("local · llama-server");
    expect(q("chat-header")!.firstElementChild?.textContent).toBe("Agent");
  });
});

describe("0.6.4 chat menu: keyboard and focus", () => {
  it("opening_focuses_the_first_control_and_escape_returns_focus_to_the_button", () => {
    renderChat();
    const btn = q("chat-menu") as HTMLButtonElement;
    btn.focus();
    act(() => btn.click());
    expect(btn.getAttribute("aria-expanded")).toBe("true");
    expect(q("chat-menu-panel")!.hidden).toBe(false);
    expect(document.activeElement).toBe(q("open-command-bar"));
    key(document.activeElement!, "Escape");
    expect(btn.getAttribute("aria-expanded")).toBe("false");
    expect(q("chat-menu-panel")!.hidden).toBe(true);
    expect(document.activeElement).toBe(btn);
  });

  it("escape_that_closes_the_menu_does_not_stop_a_live_run", () => {
    const stop = vi.spyOn(store, "stopAgentTurn").mockImplementation(() => undefined);
    store.setState({ chatStatus: "thinking" });
    renderChat();
    act(() => q("chat-menu")!.click());
    key(document.activeElement!, "Escape");
    expect(stop).not.toHaveBeenCalled();
    expect(q("chat-menu-panel")!.hidden).toBe(true);
  });

  it("arrow_keys_move_between_controls_and_wrap", () => {
    renderChat();
    act(() => q("chat-menu")!.click());
    const items = focusablesIn(q("chat-menu-panel"));
    expect(items[0]).toBe(q("open-command-bar"));
    key(document.activeElement!, "ArrowDown");
    expect(document.activeElement).toBe(q("open-context"));
    key(document.activeElement!, "ArrowUp");
    key(document.activeElement!, "ArrowUp");
    expect(document.activeElement).toBe(items[items.length - 1]);
    key(document.activeElement!, "Home");
    expect(document.activeElement).toBe(items[0]);
    key(document.activeElement!, "End");
    expect(document.activeElement).toBe(q("chat-view-switch"));
  });

  it("a_click_outside_closes_the_menu", () => {
    renderChat();
    act(() => q("chat-menu")!.click());
    act(() => {
      document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    });
    expect(q("chat-menu")!.getAttribute("aria-expanded")).toBe("false");
  });

  it("choosing_history_closes_the_menu_opens_history_and_returns_focus", () => {
    renderChat();
    act(() => q("chat-menu")!.click());
    act(() => q("open-chat-history")!.click());
    expect(q("chat-menu")!.getAttribute("aria-expanded")).toBe("false");
    expect(q("open-chat-history")!.getAttribute("aria-expanded")).toBe("true");
    expect(document.activeElement).toBe(q("chat-menu"));
  });

  it("commands_item_opens_the_command_bar", () => {
    renderChat();
    act(() => q("chat-menu")!.click());
    act(() => q("open-command-bar")!.click());
    expect(q("command-bar")).not.toBeNull();
  });

  it("the_hic_control_stays_mounted_while_the_menu_is_closed", () => {
    renderChat({ hicSlot: <span data-testid="l2-hic">HIC-2</span> });
    expect(q("chat-menu-panel")!.hidden).toBe(true);
    expect(q("l2-hic")).not.toBeNull();
    expect(q("chat-hic-slot")!.contains(q("l2-hic"))).toBe(true);
  });
});

describe("0.6.4 chat menu: the Simple/Advanced switch", () => {
  it("defaults_to_simple_and_the_switch_turns_advanced_on_and_off", () => {
    renderChat();
    const sw = q("chat-view-switch")!;
    expect(sw.getAttribute("role")).toBe("switch");
    expect(sw.getAttribute("aria-checked")).toBe("false");
    expect(document.getElementById(sw.getAttribute("aria-labelledby")!)?.textContent).toBe("Advanced view");
    act(() => q("chat-menu")!.click());
    act(() => sw.click());
    expect(chatView()).toBe("advanced");
    expect(q("chat-view-switch")!.getAttribute("aria-checked")).toBe("true");
    // Toggling keeps the menu open so the member sees the new state.
    expect(q("chat-menu")!.getAttribute("aria-expanded")).toBe("true");
    act(() => q("chat-view-switch")!.click());
    expect(chatView()).toBe("simple");
  });
});

describe("ChatHeaderMenu on its own", () => {
  it("renders_its_items_through_the_close_callback", () => {
    const picked = vi.fn();
    act(() =>
      root.render(
        <ChatHeaderMenu label="Options">
          {(close) => (
            <ChatMenuItem
              data-testid="one"
              hint="X"
              onClick={() => {
                picked();
                close(true);
              }}
            >
              One
            </ChatMenuItem>
          )}
        </ChatHeaderMenu>,
      ),
    );
    act(() => q("chat-menu")!.click());
    expect(q("one")!.textContent).toBe("OneX");
    act(() => q("one")!.click());
    expect(picked).toHaveBeenCalledTimes(1);
    expect(q("chat-menu")!.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(q("chat-menu"));
  });
});
