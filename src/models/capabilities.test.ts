// L5-WP06: the badges L4 draws from a capability record (`model_capabilities_list/get`, Rust
// `lanes::l5::model_caps::ModelCapabilities`). A badge is drawn only for a capability that is
// usable now; a `yes` that needs something shows what it needs instead. Never a guess.
import { describe, it, expect } from "vitest";
import type { ModelCapabilities } from "../bridge/lanes/l5";
import { needLine, usableBadges } from "./capabilities";

const none = { text: false, vision: false, audioIn: false, audioOut: false, imageGen: false, tools: false, reasoning: false };
const unknown = { text: "unknown", vision: "unknown", audioIn: "unknown", audioOut: "unknown", imageGen: "unknown", tools: "unknown", reasoning: "unknown" } as const;

function caps(over: Partial<ModelCapabilities> = {}): ModelCapabilities {
  return {
    schema: 1,
    id: "local:gemma-4-E4B-it-Q4_0.gguf",
    origin: "local",
    caps: { ...unknown, text: "yes", tools: "yes", vision: "yes" },
    usable: { ...none, text: true, tools: true },
    needs: [{ cap: "vision", action: "download_companion", bytes: 559_874_848, label: "Download the vision projector" }],
    context: { trainedTokens: 131072, servedTokens: 8192 },
    license: { spdx: "Apache-2.0", name: null, url: null, gated: false, acceptance: "not_needed" },
    evidence: {},
    ...over,
  };
}

describe("L5-WP06 usable badges", () => {
  it("usableBadges(caps) lists only what is usable now, in a fixed order", () => {
    expect(usableBadges(caps())).toEqual(["text", "tools"]);
    expect(usableBadges(caps({ usable: { ...none, vision: true, text: true, reasoning: true } }))).toEqual(["text", "vision", "reasoning"]);
    expect(usableBadges(caps({ usable: none }))).toEqual([]);
  });

  it("a yes that needs something says what, with the size", () => {
    expect(needLine(caps())).toEqual(["Vision: Download the vision projector (560 MB)"]);
    expect(needLine(caps({ needs: [] }))).toEqual([]);
  });
});
