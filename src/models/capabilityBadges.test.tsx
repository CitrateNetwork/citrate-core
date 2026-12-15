// L5-WP06b: capability badges on screen. The badges come from core's capability records
// (`model_capabilities_list`); the media object here is a test fixture standing in for that
// command (Rule 1: never evidence of what a real model can do).
import { describe, it, expect, vi } from "vitest";
import { act } from "react";
import { createRoot } from "react-dom/client";
import { renderToStaticMarkup } from "react-dom/server";
import type { ModelCapabilities } from "../bridge/lanes/l5";
import { CapabilityBadges, ChoiceBadges, ModelBadges, capsIdForChoice, createCapsStore } from "./capabilityBadges";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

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

const flush = () => act(async () => void (await Promise.resolve()));

async function mount(node: React.ReactElement) {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  await act(async () => root.render(node));
  await flush();
  return {
    el,
    done: () => {
      act(() => root.unmount());
      el.remove();
    },
  };
}

describe("L5-WP06b capsIdForChoice: the router's choice to core's capability id", () => {
  it("a local choice keeps its id", () => {
    expect(capsIdForChoice({ id: "local:gemma-4-E4B-it-Q4_0.gguf", source: "local" })).toBe("local:gemma-4-E4B-it-Q4_0.gguf");
  });
  it("a cloud choice is cloud:<provider>:<model> (core's cloud_id)", () => {
    expect(capsIdForChoice({ id: "cloud:openai::gpt-5", source: "cloud", cloud: { providerId: "openai", model: "gpt-5" } })).toBe("cloud:openai:gpt-5");
    expect(capsIdForChoice({ id: "cloud:openai::gpt-5", source: "cloud" })).toBeNull();
  });
  it("a registry choice is registry:<id>, and the gateway has no record", () => {
    expect(capsIdForChoice({ id: "0xabc", source: "registry" })).toBe("registry:0xabc");
    expect(capsIdForChoice({ id: "gateway", source: "gateway" })).toBeNull();
  });
});

describe("L5-WP06b CapabilityBadges", () => {
  it("draws only what is usable now, in the fixed order", () => {
    const html = renderToStaticMarkup(<CapabilityBadges caps={caps()} />);
    expect(html).toContain('aria-label="Can do now: Text, Tools"');
    expect(html).toContain('data-cap="text"');
    expect(html).toContain('data-cap="tools"');
    // Vision is a yes that needs the projector: not usable now, so no badge.
    expect(html).not.toContain('data-cap="vision"');
  });
  it("draws nothing without a record or with nothing usable", () => {
    expect(renderToStaticMarkup(<CapabilityBadges caps={undefined} />)).toBe("");
    expect(renderToStaticMarkup(<CapabilityBadges caps={caps({ usable: none, needs: [] })} />)).toBe("");
  });
  it("says what a capability needs only when asked to", () => {
    const withNeeds = renderToStaticMarkup(<CapabilityBadges caps={caps()} needs />);
    expect(withNeeds).toContain("Vision: Download the vision projector (560 MB)");
    expect(renderToStaticMarkup(<CapabilityBadges caps={caps()} />)).not.toContain("Download the vision projector");
  });
  it("can leave a badge out (the picker leaves out Text)", () => {
    const html = renderToStaticMarkup(<CapabilityBadges caps={caps()} omit={["text"]} />);
    expect(html).not.toContain('data-cap="text"');
    expect(html).toContain('aria-label="Can do now: Tools"');
  });
});

describe("L5-WP06b caps store", () => {
  it("reads core's list once for readers that ask together, and again when asked to refresh", async () => {
    const list = vi.fn(async () => [caps()]);
    const store = createCapsStore({ capabilitiesList: list }, () => 1_000);
    await Promise.all([store.ensureFresh(), store.ensureFresh()]);
    expect(list).toHaveBeenCalledTimes(1);
    expect(store.get().byId.get("local:gemma-4-E4B-it-Q4_0.gguf")?.usable.tools).toBe(true);
    await store.ensureFresh();
    expect(list).toHaveBeenCalledTimes(1);
    await store.refresh();
    expect(list).toHaveBeenCalledTimes(2);
  });
  it("a read older than the freshness window is read again", async () => {
    let t = 1_000;
    const list = vi.fn(async () => [caps()]);
    const store = createCapsStore({ capabilitiesList: list }, () => t);
    await store.ensureFresh();
    t += 60_000;
    await store.ensureFresh();
    expect(list).toHaveBeenCalledTimes(2);
  });
  it("a failed read leaves no record: nothing is guessed", async () => {
    const store = createCapsStore({ capabilitiesList: vi.fn(async () => Promise.reject(new Error("no core"))) }, () => 1);
    await store.refresh();
    expect(store.get().byId.size).toBe(0);
    expect(store.get().error).toBe("no core");
  });
  it("a failed read after a good one drops the old records", async () => {
    const list = vi.fn<() => Promise<ModelCapabilities[]>>(async () => [caps()]);
    const store = createCapsStore({ capabilitiesList: list }, () => 1);
    await store.refresh();
    list.mockRejectedValueOnce(new Error("gone"));
    await store.refresh();
    expect(store.get().byId.size).toBe(0);
  });
});

describe("L5-WP06b badges on a model row and a picker choice", () => {
  it("ModelBadges shows the model's badges once core answered", async () => {
    const store = createCapsStore({ capabilitiesList: async () => [caps()] }, () => 1);
    const m = await mount(<ModelBadges id="local:gemma-4-E4B-it-Q4_0.gguf" store={store} needs />);
    expect(m.el.querySelector("[data-cap-badges]")?.getAttribute("aria-label")).toBe("Can do now: Text, Tools");
    expect(m.el.textContent).toContain("Vision: Download the vision projector (560 MB)");
    m.done();
  });
  it("a model core has no record for gets no badge", async () => {
    const store = createCapsStore({ capabilitiesList: async () => [caps()] }, () => 1);
    const m = await mount(<ModelBadges id="local:other.gguf" store={store} />);
    expect(m.el.innerHTML).toBe("");
    m.done();
  });
  it("ChoiceBadges joins a cloud choice to its record and leaves out Text", async () => {
    const rec = caps({ id: "cloud:openai:gpt-5", origin: "cloud", usable: { ...none, text: true, vision: true, tools: true }, needs: [] });
    const store = createCapsStore({ capabilitiesList: async () => [rec] }, () => 1);
    const m = await mount(<ChoiceBadges choice={{ id: "cloud:openai::gpt-5", source: "cloud", cloud: { providerId: "openai", model: "gpt-5" } }} store={store} />);
    expect(m.el.querySelector("[data-cap-badges]")?.getAttribute("aria-label")).toBe("Can do now: Vision, Tools");
    expect(m.el.querySelector('[data-cap="text"]')).toBeNull();
    m.done();
  });
  it("the gateway choice reads nothing and shows nothing", async () => {
    const list = vi.fn(async () => [caps()]);
    const store = createCapsStore({ capabilitiesList: list }, () => 1);
    const m = await mount(<ChoiceBadges choice={{ id: "gateway", source: "gateway" }} store={store} />);
    expect(m.el.innerHTML).toBe("");
    expect(list).not.toHaveBeenCalled();
    m.done();
  });
});
