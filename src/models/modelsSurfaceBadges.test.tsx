// L5-WP06b: the Models surface shows each installed model's capability badges, from core's
// capability records. `bridge.media.capabilitiesList` is replaced by a fixture here (Rule 1: a
// stand-in for the command, never evidence of what a real model can do).
import { describe, it, expect, afterEach, beforeEach, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { Models } from "../surfaces/Models";
import { bridge } from "../bridge";
import { modelsSlice } from "../shell/slices/models";
import { freshState } from "../shell/state";
import type { Store } from "../shell/store";
import type { ModelDescriptor } from "../bridge/domains";
import type { ModelCapabilities } from "../bridge/lanes/l5";
import { capsStore } from "./capabilityBadges";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const gemma: ModelDescriptor = { id: "local:gemma-4-E4B-it-Q4_0.gguf", source: "bundled", repo: "", file: "gemma-4-E4B-it-Q4_0.gguf", sizeBytes: 4_590_807_392, sha256: "", kind: "gguf" };
const none = { text: false, vision: false, audioIn: false, audioOut: false, imageGen: false, tools: false, reasoning: false };
const unknown = { text: "unknown", vision: "unknown", audioIn: "unknown", audioOut: "unknown", imageGen: "unknown", tools: "unknown", reasoning: "unknown" } as const;
const record: ModelCapabilities = {
  schema: 1,
  id: gemma.id,
  origin: "local",
  caps: { ...unknown, text: "yes", tools: "yes", vision: "yes" },
  usable: { ...none, text: true, tools: true },
  needs: [{ cap: "vision", action: "download_companion", bytes: 559_874_848, label: "Download the vision projector" }],
  context: { trainedTokens: 131072, servedTokens: 8192 },
  license: { spdx: "Apache-2.0", name: null, url: null, gated: false, acceptance: "not_needed" },
  evidence: {},
};

async function mountModels() {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(<Models store={{} as unknown as Store} s={freshState("p1")} />));
  await act(async () => void (await Promise.resolve()));
  await act(async () => void (await Promise.resolve()));
  return {
    el,
    done: () => {
      act(() => root.unmount());
      el.remove();
    },
  };
}

beforeEach(() => {
  capsStore.reset();
  // The surface re-reads the installed models on mount; keep the one this test installed.
  vi.spyOn(bridge.modelsCatalog, "local").mockResolvedValue([gemma]);
  modelsSlice.set({ local: [gemma] });
});

afterEach(() => {
  vi.restoreAllMocks();
  modelsSlice.set({ local: [] });
  capsStore.reset();
});

describe("L5-WP06b Models surface: capability badges", () => {
  it("an installed model shows what it can do now and what a capability needs", async () => {
    vi.spyOn(bridge.media, "capabilitiesList").mockResolvedValue([record]);
    const m = await mountModels();
    const badges = m.el.querySelector("[data-cap-badges]");
    expect(badges?.getAttribute("aria-label")).toBe("Can do now: Text, Tools");
    expect(m.el.textContent).toContain("Vision: Download the vision projector (560 MB)");
    m.done();
  });

  it("no badge is drawn when core's records cannot be read", async () => {
    vi.spyOn(bridge.media, "capabilitiesList").mockRejectedValue(new Error("unavailable"));
    const m = await mountModels();
    expect(m.el.textContent).toContain("gemma-4-E4B-it-Q4_0.gguf");
    expect(m.el.querySelector("[data-cap-badges]")).toBeNull();
    m.done();
  });
});
