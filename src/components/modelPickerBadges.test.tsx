// L0-WP10f (for L5-WP06b): the chat model picker shows each choice's capability badges, from
// core's capability records. `bridge.media.capabilitiesList` is replaced by a fixture here
// (Rule 1: a stand-in for the command, never evidence of what a real model can do).
import { describe, it, expect, afterEach, beforeEach, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { ModelPicker } from "./ModelPicker";
import { bridge } from "../bridge";
import { capsStore } from "../models/capabilityBadges";
import type { ModelChoice } from "../agent/modelRouter";
import type { ModelCapabilities } from "../bridge/lanes/l5";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const CHOICES: ModelChoice[] = [
  { id: "local:gemma-4-E4B-it-Q4_0.gguf", label: "gemma-4-E4B-it-Q4_0.gguf", source: "local", ready: true },
  { id: "cloud:openai::gpt-5", label: "OpenAI · gpt-5", source: "cloud", ready: true, cloud: { providerId: "openai", model: "gpt-5" } },
  { id: "gateway", label: "Citrate gateway", source: "gateway", ready: true },
];
const none = { text: false, vision: false, audioIn: false, audioOut: false, imageGen: false, tools: false, reasoning: false };
const unknown = { text: "unknown", vision: "unknown", audioIn: "unknown", audioOut: "unknown", imageGen: "unknown", tools: "unknown", reasoning: "unknown" } as const;
const rec = (id: string, origin: ModelCapabilities["origin"], usable: Partial<typeof none>): ModelCapabilities => ({
  schema: 1,
  id,
  origin,
  caps: unknown,
  usable: { ...none, ...usable },
  needs: [],
  context: { trainedTokens: null, servedTokens: null },
  license: { spdx: null, name: null, url: null, gated: false, acceptance: "not_needed" },
  evidence: {},
});

async function mountPicker() {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(<ModelPicker choices={CHOICES} activeId={null} onSelect={() => {}} />));
  await act(async () => void (await Promise.resolve()));
  return {
    el,
    done: () => {
      act(() => root.unmount());
      el.remove();
    },
  };
}

beforeEach(() => capsStore.reset());
afterEach(() => {
  vi.restoreAllMocks();
  capsStore.reset();
});

describe("ModelPicker: capability badges", () => {
  it("each choice shows what core says it can do now; the gateway shows none", async () => {
    vi.spyOn(bridge.media, "capabilitiesList").mockResolvedValue([
      rec("local:gemma-4-E4B-it-Q4_0.gguf", "local", { text: true, tools: true }),
      rec("cloud:openai:gpt-5", "cloud", { text: true, vision: true, tools: true }),
    ]);
    const m = await mountPicker();
    const rows = [...m.el.querySelectorAll('[role="option"]')];
    const badges = (i: number) => rows[i].querySelector("[data-cap-badges]")?.getAttribute("aria-label") ?? null;
    expect(badges(0)).toBe("Can do now: Tools");
    expect(badges(1)).toBe("Can do now: Vision, Tools");
    expect(badges(2)).toBeNull();
    m.done();
  });

  it("no badge is drawn when core's records cannot be read", async () => {
    vi.spyOn(bridge.media, "capabilitiesList").mockRejectedValue(new Error("unavailable"));
    const m = await mountPicker();
    expect(m.el.querySelectorAll('[role="option"]').length).toBe(3);
    expect(m.el.querySelector("[data-cap-badges]")).toBeNull();
    m.done();
  });
});
