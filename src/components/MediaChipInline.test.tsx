// L4-WP18i (0.6.2 MEDIA, owner 2026-12-15 "images and video rendered in the chat and stored
// locally"): an image or video on a message is shown inline from its sealed blob, a video only when
// the member asks to play it. Every source is a blob: URL made here from the sealed bytes; nothing
// is fetched from a URL. Pin and Delete act on the sealed store and say what happened.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { INLINE_IMAGE_MAX, MediaInline, MediaInlineList, type InlineMediaDeps } from "./MediaChipInline";
import type { MediaAttachment } from "./mediaIntake";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const att = (over: Partial<MediaAttachment> = {}): MediaAttachment => ({
  id: "c1",
  kind: "image",
  mime: "image/png",
  name: "lemon.png",
  bytes: 2_100_000,
  sha256: "ab".repeat(32),
  blobId: "cd".repeat(16),
  source: "generated",
  ...over,
});

let host: HTMLDivElement;
let root: Root;
const created: { url: string; type: string }[] = [];
const revoked: string[] = [];
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  created.length = 0;
  revoked.length = 0;
  let n = 0;
  vi.stubGlobal(
    "URL",
    Object.assign(URL, {
      createObjectURL: vi.fn((b: Blob) => {
        const u = "blob:inline-" + ++n;
        created.push({ url: u, type: b.type });
        return u;
      }),
      revokeObjectURL: vi.fn((u: string) => {
        revoked.push(u);
      }),
    }),
  );
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

function deps(over: Partial<InlineMediaDeps> = {}) {
  const calls = { load: [] as string[], pin: [] as [string, boolean][], del: [] as string[] };
  const d: InlineMediaDeps = {
    load: async (id) => {
      calls.load.push(id);
      return new Uint8Array([0x89, 0x50, 0x4e, 0x47]);
    },
    pinned: async () => false,
    pin: async (id, on) => {
      calls.pin.push([id, on]);
    },
    del: async (id) => {
      calls.del.push(id);
    },
    ...over,
  };
  return { d, calls };
}

const flush = () => act(async () => {
  for (let i = 0; i < 5; i++) await Promise.resolve();
});
const q = (id: string) => host.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;
const click = async (el: Element | null) => {
  expect(el).not.toBeNull();
  await act(async () => {
    (el as HTMLElement).click();
  });
  await flush();
};

describe("inline media in the chat (L4-WP18i)", () => {
  it("an image is shown from its sealed blob, typed by its image mime", async () => {
    const { d, calls } = deps();
    act(() => root.render(<MediaInline a={att()} deps={d} />));
    await flush();
    const img = q("media-inline-image") as HTMLImageElement;
    expect(img).not.toBeNull();
    expect(img.getAttribute("src")).toBe("blob:inline-1");
    expect(img.getAttribute("alt")).toBe("lemon.png");
    expect(calls.load).toEqual(["cd".repeat(16)]);
    expect(created).toEqual([{ url: "blob:inline-1", type: "image/png" }]);
  });

  it("a video plays only when the member asks, then shows native controls", async () => {
    const { d, calls } = deps();
    act(() => root.render(<MediaInline a={att({ kind: "video", mime: "video/mp4", name: "walk.mp4", bytes: 30_000_000 })} deps={d} />));
    await flush();
    expect(calls.load).toEqual([]);
    expect(q("media-inline-video")).toBeNull();
    const play = q("media-inline-play");
    expect(play?.textContent).toContain("Play video");
    expect(play?.textContent).toContain("28.6 MB");
    await click(play);
    const v = q("media-inline-video") as HTMLVideoElement;
    expect(v).not.toBeNull();
    expect(v.hasAttribute("controls")).toBe(true);
    expect(v.getAttribute("src")).toBe("blob:inline-1");
    expect(created[0].type).toBe("video/mp4");
  });

  it("a large image waits for a click too", async () => {
    const { d, calls } = deps();
    act(() => root.render(<MediaInline a={att({ bytes: INLINE_IMAGE_MAX + 1 })} deps={d} />));
    await flush();
    expect(calls.load).toEqual([]);
    expect(q("media-inline-play")?.textContent).toContain("Show image");
  });

  it("a mime that does not match the kind is not used to type the blob", async () => {
    const { d } = deps();
    act(() => root.render(<MediaInline a={att({ mime: "text/html" })} deps={d} />));
    await flush();
    expect(created[0].type).toBe("");
  });

  it("media that is gone, or kept by reference, says so and loads nothing more", async () => {
    const gone = deps({
      load: async () => {
        throw new Error("that media is not on this device");
      },
    });
    act(() => root.render(<MediaInline a={att()} deps={gone.d} />));
    await flush();
    expect(q("media-inline-note")?.textContent).toBe("This media is no longer on this device.");
    expect(q("media-inline-image")).toBeNull();

    const other = deps({
      load: async () => {
        throw new Error("the keychain is not reachable; media stays closed");
      },
    });
    act(() => root.render(<MediaInline a={att({ id: "c2", blobId: "ef".repeat(16) })} deps={other.d} />));
    await flush();
    expect(q("media-inline-note")?.textContent).toBe("This media could not be opened (the keychain is not reachable; media stays closed).");

    const ref = deps();
    act(() => root.render(<MediaInline a={att({ id: "c3", blobId: null })} deps={ref.d} />));
    await flush();
    expect(ref.calls.load).toEqual([]);
    expect(q("media-inline-note")?.textContent).toContain("not kept on this device");
  });

  it("Pin reads the sealed state and flips it; Delete removes the sealed copy and says so", async () => {
    const { d, calls } = deps({ pinned: async () => true });
    act(() => root.render(<MediaInline a={att()} deps={d} />));
    await flush();
    const pin = q("media-inline-pin");
    expect(pin?.textContent).toBe("Unpin");
    await click(pin);
    expect(calls.pin).toEqual([["cd".repeat(16), false]]);
    expect(q("media-inline-pin")?.textContent).toBe("Pin");

    await click(q("media-inline-delete"));
    expect(calls.del).toEqual(["cd".repeat(16)]);
    expect(q("media-inline-image")).toBeNull();
    expect(q("media-inline-note")?.textContent).toBe("Deleted from this device.");
    expect(revoked).toContain("blob:inline-1");
  });

  it("a failed pin or delete says why and changes nothing", async () => {
    const { d } = deps({
      pin: async () => {
        throw new Error("the keychain is not reachable; media stays closed");
      },
      del: async () => {
        throw new Error("the media could not be removed (permission denied)");
      },
    });
    act(() => root.render(<MediaInline a={att()} deps={d} />));
    await flush();
    await click(q("media-inline-pin"));
    expect(q("media-inline-pin")?.textContent).toBe("Pin");
    expect(q("media-inline-error")?.textContent).toContain("keychain is not reachable");
    await click(q("media-inline-delete"));
    expect(q("media-inline-image")).not.toBeNull();
    expect(q("media-inline-error")?.textContent).toContain("could not be removed");
  });

  it("the list shows images and video only, and the blob URL goes when the message goes", async () => {
    const { d } = deps();
    const media = [att(), att({ id: "c2", kind: "pdf", mime: "application/pdf", name: "a.pdf" }), att({ id: "c3", kind: "audio", mime: "audio/mpeg" })];
    act(() => root.render(<MediaInlineList media={media} deps={d} />));
    await flush();
    expect(host.querySelectorAll('[data-testid="media-inline"]').length).toBe(1);
    act(() => root.render(<div />));
    expect(revoked).toContain("blob:inline-1");
  });

  it("nothing is ever loaded from a URL: every src is a blob: URL made here", async () => {
    const { d } = deps();
    act(() => root.render(<MediaInline a={att()} deps={d} />));
    await flush();
    for (const el of host.querySelectorAll("img, video, source")) {
      expect(el.getAttribute("src") ?? "").toMatch(/^blob:inline-/);
    }
  });
});
