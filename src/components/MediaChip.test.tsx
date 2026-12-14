// L4-WP18c / WP19 (AR-E7.1, F-16): one media chip. It names the kind, the file and its size, says
// what happens to it with the model (mediaFit), and shows an image thumbnail from the sealed blob
// only. A preview that fails never breaks the chip.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MediaChip, THUMB_MAX_BYTES, formatSize } from "./MediaChip";
import type { MediaAttachment } from "./mediaIntake";
import { MEDIA_COPY_LIMIT } from "./mediaIntake";
import type { CapsView } from "./mediaFit";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const VISION: CapsView = { text: true, vision: true, audioIn: false, video: false, pdf: false };
const att = (over: Partial<MediaAttachment> = {}): MediaAttachment => ({
  id: "c1",
  kind: "image",
  mime: "image/png",
  name: "shot.png",
  bytes: 2_100_000,
  sha256: "ab".repeat(32),
  blobId: "cd".repeat(16),
  source: "paste",
  ...over,
});

let host: HTMLDivElement;
let root: Root;
const created: string[] = [];
const revoked: string[] = [];
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
  created.length = 0;
  revoked.length = 0;
  let n = 0;
  vi.stubGlobal("URL", Object.assign(URL, {
    createObjectURL: vi.fn(() => {
      const u = "blob:thumb-" + ++n;
      created.push(u);
      return u;
    }),
    revokeObjectURL: vi.fn((u: string) => {
      revoked.push(u);
    }),
  }));
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

const flush = async () => {
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
  });
};

describe("L4-WP18c MediaChip", () => {
  it("chip_names_kind_name_and_size", () => {
    act(() => root.render(<MediaChip a={att({ kind: "audio", name: "note.wav", mime: "audio/wav", bytes: 1536 })} model="Qwen 7B" caps={VISION} />));
    const chip = host.querySelector('[data-testid="media-chip"]')!;
    expect(chip.getAttribute("data-kind")).toBe("audio");
    expect(chip.textContent).toContain("Audio");
    expect(chip.textContent).toContain("note.wav");
    expect(chip.textContent).toContain("1.5 KB");
  });

  it("badges_render_in_composer_before_send", () => {
    act(() => root.render(<MediaChip a={att()} model="Qwen 7B" caps={VISION} />));
    const fit = host.querySelector('[data-testid="media-fit"]')!;
    expect(fit.textContent).toBe("will be sent to Qwen 7B");
    expect(host.querySelector('[data-testid="media-chip"]')!.getAttribute("data-outcome")).toBe("pending");
  });

  it("badge_unknown_capability_never_reads_not_supported", () => {
    act(() => root.render(<MediaChip a={att()} model="Qwen 7B" caps={null} />));
    const fit = host.querySelector('[data-testid="media-fit"]')!.textContent ?? "";
    expect(fit).toBe("kept, capabilities not reported for Qwen 7B");
    expect(fit).not.toMatch(/not supported|cannot/);
  });

  it("badge_kept_when_the_model_cannot_hear_audio", () => {
    act(() => root.render(<MediaChip a={att({ kind: "audio", name: "v.wav" })} model="Qwen 7B" caps={VISION} />));
    expect(host.querySelector('[data-testid="media-fit"]')!.textContent).toBe("kept, Qwen 7B cannot hear audio");
  });

  it("intake_error_chip_shows_the_reason", () => {
    const reason = "kept as a name only: could not be saved on this device (disk full)";
    act(() => root.render(<MediaChip a={att({ blobId: null, sha256: "", intakeError: reason })} model="Qwen 7B" caps={VISION} load={vi.fn()} />));
    expect(host.querySelector('[data-testid="media-fit"]')!.textContent).toBe(reason);
    expect(host.querySelector("img")).toBeNull();
  });

  it("by_reference_chip_says_so", () => {
    act(() => root.render(<MediaChip a={att({ kind: "video", name: "big.mp4", bytes: MEDIA_COPY_LIMIT + 1, source: "picker" })} model="Qwen 7B" caps={VISION} />));
    expect(host.querySelector('[data-testid="media-chip"]')!.textContent).toContain("kept by reference, not copied");
  });

  it("image_thumbnail_from_the_sealed_blob_revoked_on_unmount", async () => {
    const load = vi.fn(async () => new Uint8Array([137, 80, 78, 71]));
    act(() => root.render(<MediaChip a={att()} model="Qwen 7B" caps={VISION} load={load} />));
    await flush();
    expect(load).toHaveBeenCalledWith("cd".repeat(16));
    const img = host.querySelector("img")!;
    expect(img.getAttribute("src")).toBe("blob:thumb-1");
    expect(img.getAttribute("alt")).toBe("");
    act(() => root.render(<></>));
    expect(revoked).toEqual(["blob:thumb-1"]);
  });

  it("no_thumbnail_for_other_kinds_large_images_or_without_a_blob", async () => {
    const load = vi.fn(async () => new Uint8Array([1]));
    act(() => root.render(
      <>
        <MediaChip a={att({ id: "a", kind: "pdf", name: "x.pdf" })} model="M" caps={VISION} load={load} />
        <MediaChip a={att({ id: "b", bytes: THUMB_MAX_BYTES + 1 })} model="M" caps={VISION} load={load} />
        <MediaChip a={att({ id: "c", blobId: null })} model="M" caps={VISION} load={load} />
      </>,
    ));
    await flush();
    expect(load).not.toHaveBeenCalled();
    expect(host.querySelector("img")).toBeNull();
  });

  it("throwing_preview_contained", async () => {
    const load = vi.fn(async () => {
      throw new Error("sealed blob could not be opened");
    });
    act(() => root.render(<MediaChip a={att()} model="Qwen 7B" caps={VISION} load={load} />));
    await flush();
    const chip = host.querySelector('[data-testid="media-chip"]')!;
    expect(chip.textContent).toContain("shot.png");
    expect(chip.querySelector("img")).toBeNull();
    expect(chip.getAttribute("title")).toContain("preview not available");
    expect(created).toEqual([]);
  });

  it("remove_button_names_the_file", () => {
    const onRemove = vi.fn();
    const a = att();
    act(() => root.render(<MediaChip a={a} model="M" caps={VISION} onRemove={onRemove} />));
    const btn = host.querySelector('button[aria-label="Remove shot.png"]') as HTMLButtonElement;
    act(() => btn.click());
    expect(onRemove).toHaveBeenCalledWith(a);
  });

  it("format_size_is_plain", () => {
    expect(formatSize(0)).toBe("0 B");
    expect(formatSize(999)).toBe("999 B");
    expect(formatSize(1536)).toBe("1.5 KB");
    expect(formatSize(2_100_000)).toBe("2.0 MB");
    expect(formatSize(3 * 1024 ** 3)).toBe("3.0 GB");
  });
});
