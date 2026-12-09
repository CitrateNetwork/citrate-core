// L4-WP19 (F-16): one agent-chat message that fails to render never breaks the conversation. Each
// message renders inside its own MessageBoundary.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AgentChat } from "./AgentChat";
import { store } from "../shell/store";
import { freshState, type ChatMsg } from "../shell/state";
import { setEnvelopeForAuthority } from "../fl/authority";
import type { MediaAttachment } from "./mediaIntake";
import { routerChoicesFor } from "../agent/modelRouterSources";
import { modelsSlice } from "../shell/slices/models";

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

// L4-WP19 (per-turn provenance): a sent message's chips name the model that turn ran on (the
// reply's `model`, recorded by the L1 send when the turn began), never the model picked later.
describe("L4-WP19: media chips name the turn's model", () => {
  const img = (id: string): MediaAttachment => ({ id, kind: "image", mime: "image/png", name: `${id}.png`, bytes: 10, sha256: "ab".repeat(32), blobId: "cd".repeat(16), source: "picker" });
  const you = (id: string, media: MediaAttachment[]): ChatMsg => ({ id, who: "You", text: "look", chips: [], streaming: false, media });
  const reply = (id: string, model?: string): ChatMsg => ({ id, who: "Hermes", text: "ok", chips: [], streaming: false, ...(model ? { model } : {}) });

  it("two_turn_model_switch_keeps_each_turns_model", () => {
    store.setState({ ...freshState("p1"), chatStatus: "ready", chatQueue: [], chatHermesDown: null, chatMsgs: [you("u1", [img("one")]), reply("r1", "Qwen 7B"), you("u2", [img("two")]), reply("r2", "Gemma 4 E4B")] });
    render();
    const all = Array.from(host.querySelectorAll("[data-testid=msg-media]")).map((n) => n.textContent ?? "");
    expect(all).toHaveLength(2);
    expect(all[0]).toContain("Qwen 7B");
    expect(all[0]).not.toContain("Gemma");
    expect(all[1]).toContain("Gemma 4 E4B");
  });

  it("a_turn_without_a_recorded_model_names_the_active_model", () => {
    store.setState({ ...freshState("p1"), chatStatus: "ready", chatQueue: [], chatHermesDown: null, chatMsgs: [you("u1", [img("one")]), reply("r1")] });
    render();
    const active = store.routerActive(routerChoicesFor(modelsSlice.get(), store.state.chatRoute)).label;
    const chip = host.querySelector("[data-testid=msg-media]")?.textContent ?? "";
    expect(chip).toContain(active);
  });

  it("the_next_turns_model_is_never_borrowed", () => {
    // u1's turn has no reply yet; r2 belongs to a later turn.
    store.setState({ ...freshState("p1"), chatStatus: "ready", chatQueue: [], chatHermesDown: null, chatMsgs: [you("u1", [img("one")]), you("u2", []), reply("r2", "Qwen 7B")] });
    render();
    const chip = host.querySelector("[data-testid=msg-media]")?.textContent ?? "";
    expect(chip).not.toContain("Qwen 7B");
  });
});
