// L5-WP07 part c: the Local model card's image-understanding row and its two bridge calls.
// Data source: core's model_companion_status / model_companion_download (the pinned projector of
// the selected model, its verify record and the running server's --mmproj). Nothing here invents a
// state: the row renders only what core reported.
import { describe, it, expect, vi, beforeEach } from "vitest";
import type { ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
import { tauriMedia } from "../bridge/tauri/l5";
import { bridge } from "../bridge";
import { LocalVisionRow, visionSizeLabel, TEXT_ONLY_NOTE } from "./localVision";
import type { CompanionStatus } from "../bridge/lanes/l5";

const base = (over: Partial<CompanionStatus>): CompanionStatus => ({
  baseFile: "gemma-4-E4B-it-Q4_0.gguf",
  file: "mmproj-gemma-4-E4B-it-Q8_0.gguf",
  sizeBytes: 559_874_848,
  verified: false,
  inUse: false,
  ...over,
});
const html = (el: ReactElement) => renderToStaticMarkup(el).replace(/<!-- -->/g, "");
const noop = () => undefined;

describe("L5-WP07c bridge: model_companion_status / model_companion_download", () => {
  beforeEach(() => invokeMock.mockReset());

  it("the tauri impl invokes the two registered L5 commands with no arguments", async () => {
    invokeMock.mockResolvedValue(base({}));
    await tauriMedia.companionStatus();
    expect(invokeMock).toHaveBeenLastCalledWith("model_companion_status", {});
    await tauriMedia.companionDownload();
    expect(invokeMock).toHaveBeenLastCalledWith("model_companion_download", {});
    // A long download: no invoke deadline (the download drives its own state).
    const src = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "..", "bridge", "tauri", "l5.ts"), "utf8");
    expect(src).toMatch(/"model_companion_download", \{\}, Infinity\)/);
  });

  it("sim refuses honestly (no projector in the web preview, Rule 1)", async () => {
    if (bridge.mode === "sim") {
      await expect(bridge.media.companionStatus()).rejects.toThrow(/desktop app/);
      await expect(bridge.media.companionDownload()).rejects.toThrow(/desktop app/);
    }
  });
});

describe("L5-WP07c Local model card: image understanding row", () => {
  it("offers the pinned projector with its real size and says chat stays text only", () => {
    expect(visionSizeLabel(559_874_848)).toBe("560 MB");
    const h = html(<LocalVisionRow status={base({})} busy={false} error={null} onAdd={noop} />);
    expect(h).toContain("Add image understanding (560 MB)");
    expect(h).toContain(TEXT_ONLY_NOTE);
    expect(h).toContain('data-testid="models-local-vision"');
  });

  it("a model with no pinned projector shows nothing", () => {
    expect(html(<LocalVisionRow status={base({ file: null, sizeBytes: null })} busy={false} error={null} onAdd={noop} />)).toBe("");
    expect(html(<LocalVisionRow status={null} busy={false} error={null} onAdd={noop} />)).toBe("");
  });

  it("downloaded and in use, downloaded and waiting for a start, downloading, failed", () => {
    const on = html(<LocalVisionRow status={base({ verified: true, inUse: true })} busy={false} error={null} onAdd={noop} />);
    expect(on).toContain("Image understanding is on");
    expect(on).not.toContain("Add image understanding");
    expect(on).toContain(TEXT_ONLY_NOTE);
    const waiting = html(<LocalVisionRow status={base({ verified: true, inUse: false })} busy={false} error={null} onAdd={noop} />);
    expect(waiting).toContain("loads the next time the local model starts");
    expect(waiting).not.toContain("Add image understanding");
    const busy = html(<LocalVisionRow status={base({})} busy={true} error={null} onAdd={noop} />);
    expect(busy).toContain("Downloading image understanding");
    expect(busy).toContain("disabled");
    const failed = html(<LocalVisionRow status={base({})} busy={false} error="the projector did not verify against its pinned checksum" onAdd={noop} />);
    expect(failed).toContain("the projector did not verify against its pinned checksum");
    expect(failed).toContain("Add image understanding (560 MB)");
  });

  it("the note is honest until images reach chat (L1-REQ-1)", () => {
    expect(TEXT_ONLY_NOTE).toMatch(/text only/);
    expect(TEXT_ONLY_NOTE).not.toMatch(/can see|understands images/);
  });
});
