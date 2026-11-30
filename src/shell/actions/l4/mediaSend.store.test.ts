// L4-WP18f (AR-E7.1, the #1170 seam part 2): media sent with a message stays on the member's
// message (and on retry and in the queue), and until L5's buildModelContent sends files, the model
// is told one line per item; the file stays on this device (L4 section 3.2 fallback). Red first.
// Data source (Rule 7): the sealed intake's MediaAttachment (media_intake_put); the provider is a
// test fixture standing in for Hermes.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { store } from "../../store";
import type { ChatProvider } from "../../../agent/harness";
import type { MediaAttachment } from "../../../components/mediaIntake";
import { mediaPreamble } from "../../../components/mediaFit";

const fakeProvider = (send: ChatProvider["send"]): ChatProvider => ({ kind: "sidecar", label: "test", send }) as unknown as ChatProvider;
const IMG: MediaAttachment = { id: "a1", kind: "image", mime: "image/png", name: "lemon.png", bytes: 2_200_000, sha256: "ab".repeat(32), blobId: "cd".repeat(16), source: "picker" };

beforeEach(() => store.setState({ chatMsgs: [], chatStatus: "ready", chatQueue: [], chatContextOff: [], chatThreadId: "tmedia-" + Math.random().toString(36).slice(2) }));
afterEach(() => {
  vi.restoreAllMocks();
  store.provider = null;
});

describe("L4-WP18f: media sent with a message", () => {
  it("the member's message keeps its media and the model is told one line per item", async () => {
    let seen = "";
    store.provider = fakeProvider(async ({ messages, callbacks }) => {
      seen = messages[messages.length - 1].content;
      callbacks.onToken("ok");
      return { role: "assistant", content: "" };
    });
    await store.sendChat("What is in this picture?", { media: [IMG] });
    const you = store.state.chatMsgs.find((m) => m.who === "You")!;
    expect(you.text).toBe("What is in this picture?");
    expect(you.media).toEqual([IMG]);
    expect(seen).toBe(mediaPreamble([IMG]) + "What is in this picture?");
    // The kind and size go; the file, its name and its blob id stay on this device.
    expect(seen).toContain("an image, 2.2 MB");
    expect(seen).not.toContain("lemon.png");
    expect(seen).not.toContain(IMG.blobId!);
  });

  it("a queued follow-up keeps its media and sends it", async () => {
    vi.spyOn(store, "rebuildProvider").mockResolvedValue();
    store.queueChat("and this one", [], [IMG]);
    expect(store.state.chatQueue[0]).toMatchObject({ text: "and this one", media: [IMG] });
  });

  it("a retried message keeps its media", async () => {
    store.setState({
      chatMsgs: [
        { id: "u1", who: "You", text: "look", chips: [], streaming: false, media: [IMG] },
        { id: "e1", who: "Agent", text: "", chips: [], streaming: false, error: "down", retryText: "look" },
      ],
    });
    const send = vi.spyOn(store, "sendChat").mockResolvedValue();
    await store.retryChat("e1");
    expect(send).toHaveBeenCalledWith("look", { media: [IMG] });
  });

  it("the preamble names kind and size only, never the name, a path or a blob id; none is empty", () => {
    expect(mediaPreamble([])).toBe("");
    expect(mediaPreamble(undefined)).toBe("");
    const line = mediaPreamble([IMG]);
    expect(line).toBe("[Attached: an image, 2.2 MB, kept on this device; only this line was sent to the model.]\n");
    const odd = mediaPreamble([{ ...IMG, name: "a]\nb[ secret-plan.png" }]);
    expect(odd.split("\n").length).toBe(2);
    expect(odd).not.toContain("secret-plan");
  });
});
