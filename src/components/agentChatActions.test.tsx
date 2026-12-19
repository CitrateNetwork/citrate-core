// L4-WP15 (AR-E6.2, F-15): message actions stay out of the way. Copy, Retry, Retry with another
// model, Branch from here (and Edit on the member's own message) are 14 px icon buttons shown on
// hover or keyboard focus, always shown on touch screens, with tooltips and the same accessible
// names as before. The header takes L1's identity slot and L2's HIC slot first, and the composer's
// authority badge gives way to L2's control when that slot is given.
//
// Data source (Rule 7): none new (AppState.chatMsgs and the authority envelope, as today).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createRoot, type Root } from "react-dom/client";
import { AgentChat } from "./AgentChat";
import { store } from "../shell/store";
import { freshState, type ChatMsg } from "../shell/state";
import { setEnvelopeForAuthority } from "../fl/authority";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const you = (text: string): ChatMsg => ({ id: "u1", who: "You", text, chips: [], streaming: false });
const agent = (text: string): ChatMsg => ({ id: "a1", who: "Hermes", text, chips: [], streaming: false });
const sheet = () => readFileSync(join(__dirname, "chatBubbles.css"), "utf8");

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  store.setState({ ...freshState("p1"), chatMsgs: [you("Network status"), agent("Your node is synced.")], chatStatus: "ready", chatQueue: [], chatHermesDown: null });
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  setEnvelopeForAuthority(null);
  vi.restoreAllMocks();
});
const render = (extra: { identitySlot?: JSX.Element; hicSlot?: JSX.Element } = {}) => act(() => root.render(<AgentChat store={store} s={store.state} {...extra} />));
const q = (id: string) => host.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;

describe("L4-WP15: quiet message actions and header slots", () => {
  it("actions_hidden_until_hover_or_focus", () => {
    render();
    for (const id of ["msg-retry", "msg-edit"]) {
      expect(q(id)!.closest(".chat-actions"), id).not.toBeNull();
    }
    const css = sheet();
    expect(css).toMatch(/\.chat-actions \{[^}]*opacity: 0/);
    expect(css).toMatch(/\.chat-msg-agent:hover \.chat-actions,[^{]*\.chat-msg-agent:focus-within \.chat-actions,[^{]*\.chat-msg-you:hover \.chat-actions,[^{]*\.chat-msg-you:focus-within \.chat-actions \{[^}]*opacity: 1/);
    expect(css).toMatch(/@media \(hover: none\) \{\s*\.chat-actions \{[^}]*opacity: 1/);
    // Opacity only: never out of the tab order.
    expect(css.match(/\.chat-actions \{[^}]*\}/)?.[0]).not.toMatch(/display: none|visibility: hidden/);
  });

  it("actions_have_accessible_names_equal_to_old_labels", () => {
    render();
    const reply = host.querySelector("[data-testid=msg-agent]") as HTMLElement;
    const names = [...reply.querySelectorAll(".chat-actions button")].map((b) => b.textContent);
    expect(names).toEqual(["Copy", "Retry", "Retry with another model", "Branch from here"]);
    for (const b of reply.querySelectorAll<HTMLButtonElement>(".chat-actions button")) {
      const svg = b.querySelector("svg")!;
      expect(svg.getAttribute("width")).toBe("14");
      expect(svg.getAttribute("aria-hidden")).toBe("true");
      expect(b.getAttribute("title")).toBeTruthy();
    }
    expect([...(host.querySelector("[data-testid=msg-you]") as HTMLElement).querySelectorAll(".chat-actions button")].map((b) => b.textContent)).toEqual(["Edit", "Copy"]);
    // The test ids other suites target are kept.
    for (const id of ["msg-edit", "msg-retry", "msg-retry-with", "msg-branch"]) expect(q(id), id).not.toBeNull();
  });

  it("retry_disabled_while_busy_kept", () => {
    store.setState({ chatStatus: "thinking" });
    render();
    expect((q("msg-retry") as HTMLButtonElement).disabled).toBe(true);
    expect((q("msg-branch") as HTMLButtonElement).disabled).toBe(true);
    expect((q("msg-retry-with") as HTMLButtonElement).disabled).toBe(true);
  });

  it("identity_and_hic_slots_render_when_given", () => {
    render({ identitySlot: <span data-testid="l1-identity">Hermes · v3</span>, hicSlot: <span data-testid="l2-hic">HIC-2 · 3 left</span> });
    const id = q("l1-identity")!;
    const hic = q("l2-hic")!;
    // 0.6.4 (UX-DECLUTTER-064): the identity chip is first in the header row; the HIC control sits
    // in the "⋯" menu, before the view switch.
    const header = q("chat-header")!;
    const menu = q("chat-menu-panel")!;
    expect(header.firstElementChild?.contains(id)).toBe(true);
    expect(menu.contains(id)).toBe(false);
    expect(menu.contains(hic)).toBe(true);
    expect(id.compareDocumentPosition(hic) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(hic.compareDocumentPosition(q("chat-view-switch")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    render();
    expect(q("l1-identity")).toBeNull();
    expect(q("l2-hic")).toBeNull();
  });

  it("authority_badge_stays_in_composer_until_hic_slot_given", () => {
    render();
    expect(q("chat-composer")!.contains(q("authority-badge"))).toBe(true);
    render({ hicSlot: <span data-testid="l2-hic">HIC-2</span> });
    expect(q("authority-badge")).toBeNull();
    expect(q("l2-hic")).not.toBeNull();
  });
});
