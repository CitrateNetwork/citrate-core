// L4-WP18g (AR-E7.1; WP18 steps 3-5): the media tray is mounted in the agent composer. "Add files"
// sits in the actions row next to the @ attach button, a pasted file becomes a chip above the
// message box, the chips go with the message (store.sendChat media, the #1170 seam part 2), and
// the member's message shows its chips in the transcript, described (the model got one line per
// item; L5 sends files later). Red first: written before the mount.
// Data source (Rule 7): bridge.conversations.mediaPut (spied; the tauri impl invokes
// media_intake_put), the store's chat messages.
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AgentChat } from "./AgentChat";
import { store } from "../shell/store";
import { freshState } from "../shell/state";
import { bridge } from "../bridge";
import type { MediaAttachment } from "./mediaIntake";

(globalThis as unknown as { IS_REACT_ACT_ENVIRONMENT: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const IMG: MediaAttachment = { id: "a1", kind: "image", mime: "image/png", name: "lemon.png", bytes: 2_200_000, sha256: "ab".repeat(32), blobId: "cd".repeat(16), source: "picker" };
const flush = () => act(async () => { for (let i = 0; i < 5; i++) await Promise.resolve(); });

describe("AgentChat: the media tray in the composer", () => {
  let host: HTMLDivElement;
  let root: Root;
  beforeEach(() => {
    host = document.createElement("div");
    document.body.appendChild(host);
    root = createRoot(host);
    store.setState({ ...freshState("p1"), chatMsgs: [], chatStatus: "ready" });
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
    vi.restoreAllMocks();
  });
  const render = () => act(() => root.render(<AgentChat store={store} s={store.state} />));
  const q = (id: string) => host.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;

  it("add_files_sits_in_the_actions_row_beside_the_attach_button", () => {
    render();
    const actions = q("chat-composer-actions")!;
    const add = q("media-add-files")!;
    expect(actions.contains(add)).toBe(true);
    expect(add.getAttribute("aria-label")).toBe("Add files");
    expect(q("chat-attach")!.nextElementSibling).toBe(add);
  });

  it("a_pasted_file_becomes_a_chip_and_goes_with_the_message", async () => {
    const put = vi.spyOn(bridge.conversations, "mediaPut").mockResolvedValue({ blobId: "ef".repeat(16), sha256: "12".repeat(32), bytes: 4 });
    const send = vi.spyOn(store, "sendChat").mockResolvedValue();
    render();
    const input = q("chat-input") as HTMLTextAreaElement;
    const file = new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47])], "shot.png", { type: "image/png" });
    const ev = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(ev, "clipboardData", { value: { files: [file], getData: () => "" } });
    await act(async () => {
      input.dispatchEvent(ev);
    });
    await flush();
    expect(put).toHaveBeenCalledTimes(1);
    expect(q("media-tray")?.textContent).toContain("shot.png");
    input.value = "what is this?";
    await act(async () => {
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    });
    expect(send).toHaveBeenCalledWith("what is this?", { media: [expect.objectContaining({ name: "shot.png", blobId: "ef".repeat(16) })] });
    await flush();
    expect(q("media-tray")).toBeNull();
  });

  it("the_members_message_shows_its_media_chips_described", () => {
    store.setState({ chatMsgs: [{ id: "u1", who: "You", text: "look", chips: [], streaming: false, media: [IMG] }] });
    render();
    const chips = q("msg-media")!;
    expect(chips.textContent).toContain("lemon.png");
    expect(chips.textContent).toMatch(/described to .+, not sent/);
    // A sent message's chips cannot be removed.
    expect(chips.querySelector("button[aria-label^='Remove']")).toBeNull();
  });
});
