// L4-WP18c (AR-E7.1, F-16): the composer's media tray and its intake hook. Files come from the OS
// picker (paths), a desktop drop (paths, from the webview's drag-drop event) or a paste (bytes);
// each becomes a chip, none is refused, and nothing is sent from here (the composer sends).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { AddFilesButton, DROP_PROMPT, MediaStorageLine, MediaTray, useMediaIntake, type DropEvent, type MediaIntakeDeps, type MediaStorageDeps } from "./MediaTray";
import type { MediaAttachment } from "./mediaIntake";
import { Unavailable } from "../bridge/types";
import { NO_MEDIA_STORE } from "../bridge/sim/l4";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const flush = async () => {
  await act(async () => {
    for (let i = 0; i < 6; i++) await Promise.resolve();
  });
};

const ref = (n: number) => ({ blobId: String(n).padStart(32, "0"), sha256: "ab".repeat(32), bytes: 10 * n });

function deps(over: Partial<MediaIntakeDeps> = {}): MediaIntakeDeps & { drop: (e: DropEvent) => void } {
  let n = 0;
  let listener: ((e: DropEvent) => void) | null = null;
  const d = {
    put: vi.fn(async () => ref(++n)),
    del: vi.fn(async () => {}),
    pick: vi.fn(async () => ["/home/m/a.png", "/home/m/notes"]),
    subscribeDrop: vi.fn(async (fn: (e: DropEvent) => void) => {
      listener = fn;
      return () => {
        listener = null;
      };
    }),
    ...over,
  };
  return { ...d, drop: (e: DropEvent) => listener?.(e) };
}

type Api = ReturnType<typeof useMediaIntake>;
function Harness({ d, onApi }: { d: MediaIntakeDeps; onApi: (a: Api) => void }) {
  const api = useMediaIntake(d);
  onApi(api);
  return (
    <div>
      <textarea data-testid="ta" onPaste={api.onPaste} />
      <AddFilesButton onClick={api.pickFiles} />
      <MediaTray items={api.items} busy={api.busy} dragging={api.dragging} model="Qwen 7B" caps={null} onRemove={api.remove} />
    </div>
  );
}

function mount(d: MediaIntakeDeps) {
  let api!: Api;
  act(() => root.render(<Harness d={d} onApi={(a) => (api = a)} />));
  return () => api;
}

describe("L4-WP18c media tray", () => {
  it("picker_button_opens_dialog", async () => {
    const d = deps();
    mount(d);
    const btn = host.querySelector('[data-testid="media-add-files"]') as HTMLButtonElement;
    expect(btn.getAttribute("aria-label")).toBe("Add files");
    await act(async () => btn.click());
    await flush();
    expect(d.pick).toHaveBeenCalledTimes(1);
    // Picked files go by path: Rust reads them, the webview never does.
    expect(d.put).toHaveBeenNthCalledWith(1, "a.png", "", "/home/m/a.png", null);
    expect(d.put).toHaveBeenNthCalledWith(2, "notes", "", "/home/m/notes", null);
    const chips = host.querySelectorAll('[data-testid="media-chip"]');
    expect(chips).toHaveLength(2);
    expect(chips[0].getAttribute("data-kind")).toBe("image");
    expect(chips[1].getAttribute("data-kind")).toBe("other");
  });

  it("picker_cancel_adds_nothing", async () => {
    const d = deps({ pick: vi.fn(async () => []) });
    mount(d);
    await act(async () => (host.querySelector('[data-testid="media-add-files"]') as HTMLButtonElement).click());
    await flush();
    expect(d.put).not.toHaveBeenCalled();
    expect(host.querySelector('[data-testid="media-tray"]')).toBeNull();
  });

  it("drop_zone_announced_to_screen_readers", async () => {
    const d = deps();
    mount(d);
    await flush();
    act(() => d.drop({ type: "enter" }));
    const zone = host.querySelector('[data-testid="media-drop-zone"]')!;
    expect(zone.textContent).toBe(DROP_PROMPT);
    const live = host.querySelector('[data-testid="media-announce"]')!;
    expect(live.getAttribute("role")).toBe("status");
    expect(live.getAttribute("aria-live")).toBe("polite");
    expect(live.textContent).toBe(DROP_PROMPT);
    act(() => d.drop({ type: "leave" }));
    expect(host.querySelector('[data-testid="media-drop-zone"]')).toBeNull();
  });

  it("desktop_drop_paths_become_chips", async () => {
    const d = deps();
    mount(d);
    await flush();
    act(() => d.drop({ type: "over" }));
    await act(async () => d.drop({ type: "drop", paths: ["/m/a.wav", "/m/b.mp4", "/m/c.sol"] }));
    await flush();
    expect(d.put).toHaveBeenCalledTimes(3);
    expect(d.put).toHaveBeenNthCalledWith(1, "a.wav", "", "/m/a.wav", null);
    const kinds = [...host.querySelectorAll('[data-testid="media-chip"]')].map((c) => c.getAttribute("data-kind"));
    expect(kinds).toEqual(["audio", "video", "code"]);
    expect(host.querySelector('[data-testid="media-drop-zone"]')).toBeNull();
    expect(host.querySelector('[data-testid="media-announce"]')!.textContent).toBe("3 files attached");
  });

  it("paste_files_become_chips_and_text_paste_is_untouched", async () => {
    const d = deps();
    mount(d);
    const ta = host.querySelector('[data-testid="ta"]') as HTMLTextAreaElement;
    const png = new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])], "image.png", { type: "image/png" });
    const withFile = new Event("paste", { bubbles: true, cancelable: true }) as Event & { clipboardData: unknown };
    withFile.clipboardData = { files: [png], getData: () => "" };
    await act(async () => {
      ta.dispatchEvent(withFile);
    });
    await flush();
    expect(withFile.defaultPrevented).toBe(true);
    expect(d.put).toHaveBeenCalledTimes(1);
    const [name, mime, path, bytes] = (d.put as ReturnType<typeof vi.fn>).mock.calls[0];
    expect([name, mime, path]).toEqual(["image.png", "image/png", null]);
    expect(Array.from(bytes as Uint8Array).slice(0, 4)).toEqual([0x89, 0x50, 0x4e, 0x47]);
    const chip = host.querySelector('[data-testid="media-chip"]')!;
    expect(chip.getAttribute("data-kind")).toBe("image");

    const textOnly = new Event("paste", { bubbles: true, cancelable: true }) as Event & { clipboardData: unknown };
    textOnly.clipboardData = { files: [], getData: () => "hello" };
    await act(async () => {
      ta.dispatchEvent(textOnly);
    });
    expect(textOnly.defaultPrevented).toBe(false);
    expect(d.put).toHaveBeenCalledTimes(1);
  });

  it("intake_error_labels_chip_and_preview_has_no_store", async () => {
    const d = deps({
      put: vi.fn(async () => {
        throw new Unavailable("conversations", "mediaPut", NO_MEDIA_STORE);
      }),
    });
    mount(d);
    await act(async () => (host.querySelector('[data-testid="media-add-files"]') as HTMLButtonElement).click());
    await flush();
    const fits = [...host.querySelectorAll('[data-testid="media-fit"]')].map((f) => f.textContent);
    expect(fits).toEqual([`kept as a name only: ${NO_MEDIA_STORE}`, `kept as a name only: ${NO_MEDIA_STORE}`]);
  });

  it("remove_chip_deletes_its_blob", async () => {
    const d = deps();
    const api = mount(d);
    await act(async () => (host.querySelector('[data-testid="media-add-files"]') as HTMLButtonElement).click());
    await flush();
    const first = api().items[0];
    await act(async () => (host.querySelector('button[aria-label="Remove a.png"]') as HTMLButtonElement).click());
    await flush();
    expect(d.del).toHaveBeenCalledWith(first.blobId);
    expect(api().items.map((a) => a.name)).toEqual(["notes"]);
  });

  it("remove_a_failed_chip_deletes_nothing", async () => {
    const d = deps({ put: vi.fn(async () => Promise.reject(new Error("disk full"))) });
    const api = mount(d);
    await act(async () => (host.querySelector('[data-testid="media-add-files"]') as HTMLButtonElement).click());
    await flush();
    await act(async () => (host.querySelector('button[aria-label="Remove a.png"]') as HTMLButtonElement).click());
    expect(d.del).not.toHaveBeenCalled();
    expect(api().items).toHaveLength(1);
  });

  it("take_hands_over_the_chips_and_empties_the_tray", async () => {
    const d = deps();
    const api = mount(d);
    await act(async () => (host.querySelector('[data-testid="media-add-files"]') as HTMLButtonElement).click());
    await flush();
    let taken: MediaAttachment[] = [];
    act(() => {
      taken = api().take();
    });
    expect(taken.map((a) => a.name)).toEqual(["a.png", "notes"]);
    expect(api().items).toEqual([]);
    // Handed over, not removed: the blobs now belong to the message.
    expect(d.del).not.toHaveBeenCalled();
  });

  it("busy_is_announced_while_files_are_taken_in", async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const d = deps({
      put: vi.fn(async () => {
        await gate;
        return ref(1);
      }),
      pick: vi.fn(async () => ["/m/a.png"]),
    });
    mount(d);
    await act(async () => (host.querySelector('[data-testid="media-add-files"]') as HTMLButtonElement).click());
    await flush();
    expect(host.querySelector('[data-testid="media-announce"]')!.textContent).toBe("Adding 1 file");
    await act(async () => release());
    await flush();
    expect(host.querySelector('[data-testid="media-announce"]')!.textContent).toBe("1 file attached");
  });

  it("drop_listener_is_released_on_unmount", async () => {
    const un = vi.fn();
    const d = deps({ subscribeDrop: vi.fn(async () => un) });
    mount(d);
    await flush();
    act(() => root.render(<></>));
    expect(un).toHaveBeenCalledTimes(1);
  });

  it("unsent_chips_delete_their_blobs_on_unmount", async () => {
    const d = deps();
    mount(d);
    await act(async () => (host.querySelector('[data-testid="media-add-files"]') as HTMLButtonElement).click());
    await flush();
    act(() => root.render(<></>));
    // Neither chip was sent, so both sealed copies go with the tray.
    expect((d.del as ReturnType<typeof vi.fn>).mock.calls.map((c) => c[0])).toEqual([ref(1).blobId, ref(2).blobId]);
  });

  it("taken_chips_keep_their_blobs_on_unmount", async () => {
    const d = deps();
    const api = mount(d);
    await act(async () => (host.querySelector('[data-testid="media-add-files"]') as HTMLButtonElement).click());
    await flush();
    act(() => {
      api().take();
    });
    act(() => root.render(<></>));
    expect(d.del).not.toHaveBeenCalled();
  });
});

// L4-WP18i (0.6.2 MEDIA): the tray says how much sealed media this device keeps against the 5 GB
// cap, offers Delete all media, and says when older media was removed to make room.
describe("L4-WP18i media storage in the tray", () => {
  const storage = (over: Partial<MediaStorageDeps> = {}) => {
    const calls = { erase: 0 };
    const s: MediaStorageDeps = {
      usage: vi.fn(async () => ({ bytes: 1_240_000_000, items: 12, cap: 5_000_000_000 })),
      eraseAll: vi.fn(async () => {
        calls.erase++;
      }),
      confirm: () => true,
      ...over,
    };
    return { s, calls };
  };
  const q = (id: string) => host.querySelector(`[data-testid="${id}"]`) as HTMLElement | null;

  it("shows the sealed bytes against the 5 GB cap", async () => {
    const { s } = storage();
    act(() => root.render(<MediaStorageLine storage={s} refreshKey={1} evicted={0} />));
    await flush();
    expect(q("media-storage")?.textContent).toContain("Media on this device: 1.2 GB of 5.0 GB (12 items), sealed");
    expect(q("media-evicted")).toBeNull();
  });

  it("Delete all media asks first, erases, and reads the usage again", async () => {
    const { s, calls } = storage();
    act(() => root.render(<MediaStorageLine storage={s} refreshKey={1} evicted={0} />));
    await flush();
    await act(async () => q("media-delete-all")?.click());
    await flush();
    expect(calls.erase).toBe(1);
    expect(s.usage).toHaveBeenCalledTimes(2);

    const no = storage({ confirm: () => false });
    act(() => root.render(<MediaStorageLine storage={no.s} refreshKey={2} evicted={0} />));
    await flush();
    await act(async () => q("media-delete-all")?.click());
    await flush();
    expect(no.calls.erase).toBe(0);
  });

  it("says when older media was removed to stay under the cap", async () => {
    const { s } = storage();
    act(() => root.render(<MediaStorageLine storage={s} refreshKey={1} evicted={2} />));
    await flush();
    expect(q("media-evicted")?.textContent).toBe("2 older media items were removed to stay under 5 GB. Pin media to keep it.");
  });

  it("with no media store (the preview) it shows nothing", async () => {
    const { s } = storage({ usage: vi.fn(async () => Promise.reject(new Unavailable("conversations", "mediaUsage", NO_MEDIA_STORE))) });
    act(() => root.render(<MediaStorageLine storage={s} refreshKey={1} evicted={0} />));
    await flush();
    expect(q("media-storage")).toBeNull();
  });

  it("the intake hook counts what each put removed", async () => {
    let n = 0;
    const d = deps({ put: vi.fn(async () => ({ ...ref(++n), ...(n === 2 ? { evicted: ["a".repeat(32), "b".repeat(32)] } : {}) })) });
    let api: Api | null = null;
    act(() => root.render(<Harness d={d} onApi={(a) => (api = a)} />));
    await flush();
    await act(async () => {
      await api!.addPaths(["/x/1.png", "/x/2.png"], "picker");
    });
    await flush();
    expect(api!.evicted).toBe(2);
  });
});
