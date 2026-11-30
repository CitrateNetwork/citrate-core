// L4-WP19 (F-16): one agent-chat message that fails to render never breaks the conversation. Each
// message renders inside its own MessageBoundary.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AgentChat } from "./AgentChat";
import { store } from "../shell/store";
import { freshState, type ChatMsg } from "../shell/state";
import { setEnvelopeForAuthority } from "../fl/authority";

vi.mock("./Markdown", async (orig) => {
  const real = await orig<typeof import("./Markdown")>();
  return {
    ...real,
    Markdown: (p: { text: string }) => {
      if (p.text.includes("RENDER-THROWS")) throw new Error("render failed");
      return <real.Markdown {...p} />;
    },
  };
});

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const agent = (id: string, text: string): ChatMsg => ({ id, who: "Hermes", text, chips: [], streaming: false });

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host, { onCaughtError: () => {} });
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  setEnvelopeForAuthority(null);
  vi.restoreAllMocks();
});
const render = () => act(() => root.render(<AgentChat store={store} s={store.state} />));
const fallbacks = () => host.querySelectorAll("[data-testid=message-boundary]");

describe("L4-WP19: a message boundary per agent-chat message", () => {
  it("each_message_wrapped_in_boundary", () => {
    store.setState({ ...freshState("p1"), chatStatus: "ready", chatQueue: [], chatHermesDown: null, chatMsgs: [agent("a1", "RENDER-THROWS one"), agent("a2", "RENDER-THROWS two"), agent("a3", "RENDER-THROWS three")] });
    render();
    // Every message failing gives one fallback each, and the transcript itself still renders.
    expect(fallbacks()).toHaveLength(3);
    expect(host.querySelector("[data-testid=chat-messages]")?.getAttribute("role")).toBe("log");
    expect(host.querySelector("[data-testid=chat-composer]")).not.toBeNull();
  });

  it("throwing_preview_contained", () => {
    store.setState({ ...freshState("p1"), chatStatus: "ready", chatQueue: [], chatHermesDown: null, chatMsgs: [agent("a1", "before"), agent("a2", "RENDER-THROWS here"), agent("a3", "after")] });
    render();
    expect(fallbacks()).toHaveLength(1);
    expect(fallbacks()[0].textContent).toContain("This message could not be shown. Its text is kept.");
    const text = host.querySelector("[data-testid=chat-messages]")?.textContent ?? "";
    expect(text).toContain("before");
    expect(text).toContain("after");
  });
});
