// L1-WP01 CH-13 (characterization, citrate-core 3b6180d7). LQ registry: surface
// "harness-provider-selection" (.agentile/coverage/characterization.json), which lists
// src/agent/modelRouter.ts and src/agent/modelRouterSources.ts; until this suite no registered
// suite covered either file, so LQ rule 3 refused any lane change to them (core #1100 dropped its
// router note for that reason).
//
// Pins today's model router: the four live sources (local, cloud, registry, gateway) mapped onto
// one choice list in a fixed order (local, cloud, registry, gateway), the cloud filter (a stored
// key, an adapter, no halt, never a delegate or the gateway kind, a custom endpoint only once
// confirmed, at most 60 models per provider, approved before listed, no repeats), Local model only
// listing cloud models as not ready with the same note, a registry model already present locally
// shown once as the local choice, the gateway terminal always ready from the live sources, and the
// send path serving the active choice only while it is ready, else the gateway. The expected values
// are today's output. A PR that changes one of them names CH-13 in a separate commit that says why.
import { describe, it, expect } from "vitest";
import {
  LOCAL_ONLY_CLOUD_NOTE,
  MAX_MODELS_PER_PROVIDER,
  choicesFromSources,
  cloudChoiceInput,
  cloudModelOptions,
  gatewayConfigured,
  liveEnumerateInput,
  modelLabel,
  registryModelsToChoiceInput,
  routerChoicesFor,
} from "../../../../agent/modelRouterSources";
import {
  GATEWAY_CHOICE,
  GATEWAY_ID,
  activeRouterId,
  canSelect,
  cloudChoiceId,
  enumerateChoices,
  gatewayChoice,
  resolveActive,
} from "../../../../agent/modelRouter";
import type { AiProviderStatus, ModelDescriptor, ProviderStatus, RegistryModel } from "../../../../bridge/domains";

const local = (id: string, file: string, repo = "org/repo"): ModelDescriptor =>
  ({ id, source: "hf", repo, file, sizeBytes: 1, sha256: "00", kind: "gguf" }) as ModelDescriptor;

const registry = (id: string, name: string): RegistryModel => ({ id, name, owner: "0x01", ipfsCid: "bafy" }) as RegistryModel;

const provider = (over: Partial<ProviderStatus>): ProviderStatus =>
  ({
    id: "openai",
    name: "OpenAI",
    kind: "vendor",
    verified: true,
    baseUrl: "https://api.openai.com",
    host: "api.openai.com",
    adapter: "native",
    keyConfigured: true,
    keySetMs: 1,
    keyPage: null,
    revokePage: null,
    confirmed: false,
    halt: null,
    caps: { dailyTokens: null, monthlyTokens: null, dailyMicros: null, monthlyMicros: null },
    approvedModels: [],
    listedModels: [],
    prices: {},
    models: [],
    ...over,
  }) as ProviderStatus;

const PROVIDERS: ProviderStatus[] = [
  provider({ id: "openai", name: "OpenAI", approvedModels: ["gpt-a", "gpt-b"], listedModels: ["gpt-b", "gpt-c"] }),
  provider({ id: "nokey", name: "NoKey", keyConfigured: false, approvedModels: ["x"] }),
  provider({ id: "noadapter", name: "NoAdapter", adapter: null, approvedModels: ["x"] }),
  provider({ id: "halted", name: "Halted", halt: { kind: "member", message: "paused", atMs: 1 }, approvedModels: ["x"] }),
  provider({ id: "cognition", name: "Cognition", kind: "delegate", approvedModels: ["devin"] }),
  provider({ id: "gw", name: "Gateway", kind: "gateway", approvedModels: ["gemma"] }),
  provider({ id: "custom-off", name: "Mine", kind: "custom", verified: false, confirmed: false, listedModels: ["m1"] }),
  provider({ id: "custom-on", name: "Lab", kind: "custom", verified: false, confirmed: true, listedModels: ["m2"] }),
];

describe("CH-13 cloud filter and order", () => {
  it("keeps only usable providers, approved before listed, no repeats, custom marked unverified", () => {
    expect(cloudModelOptions(PROVIDERS)).toEqual([
      { providerId: "openai", providerName: "OpenAI", model: "gpt-a", unverified: false },
      { providerId: "openai", providerName: "OpenAI", model: "gpt-b", unverified: false },
      { providerId: "openai", providerName: "OpenAI", model: "gpt-c", unverified: false },
      { providerId: "custom-on", providerName: "Lab", model: "m2", unverified: true },
    ]);
  });

  it("caps each provider at 60 models", () => {
    expect(MAX_MODELS_PER_PROVIDER).toBe(60);
    const many = Array.from({ length: 75 }, (_, i) => `m${i}`);
    const out = cloudModelOptions([provider({ listedModels: many })]);
    expect(out).toHaveLength(60);
    expect(out[59].model).toBe("m59");
  });

  it("labels cloud choices with the provider name, a middle dot and an unverified suffix", () => {
    expect(cloudChoiceInput(PROVIDERS).map((c) => [c.label, c.ready, c.note])).toEqual([
      ["OpenAI · gpt-a", true, undefined],
      ["OpenAI · gpt-b", true, undefined],
      ["OpenAI · gpt-c", true, undefined],
      ["Lab · m2 (unverified)", true, undefined],
    ]);
  });

  it("under Local model only lists cloud models as not ready with one note", () => {
    expect(LOCAL_ONLY_CLOUD_NOTE).toBe("Local model only is on");
    const input = cloudChoiceInput(PROVIDERS, "local_only");
    expect(input.every((c) => c.ready === false && c.note === LOCAL_ONLY_CLOUD_NOTE)).toBe(true);
    expect(input).toHaveLength(4);
  });
});

describe("CH-13 the full router list from the live sources", () => {
  const models = {
    local: [local("loc-a", "a.gguf"), local("0xreg1", "reg1.gguf"), local("loc-b", "", "org/b")],
    registry: [registry("0xreg1", "Reg One"), registry("0xreg2", ""), registry("0xreg3", "Reg Three")],
    cloud: PROVIDERS,
  };

  it("orders local, cloud, registry, gateway; a registry model present locally appears once as local", () => {
    expect(routerChoicesFor(models).map((c) => [c.id, c.label, c.source, c.ready])).toEqual([
      ["loc-a", "a.gguf", "local", true],
      ["0xreg1", "reg1.gguf", "local", true],
      ["loc-b", "org/b", "local", true],
      ["cloud:openai::gpt-a", "OpenAI · gpt-a", "cloud", true],
      ["cloud:openai::gpt-b", "OpenAI · gpt-b", "cloud", true],
      ["cloud:openai::gpt-c", "OpenAI · gpt-c", "cloud", true],
      ["cloud:custom-on::m2", "Lab · m2 (unverified)", "cloud", true],
      ["0xreg2", "0xreg2", "registry", false],
      ["0xreg3", "Reg Three", "registry", false],
      [GATEWAY_ID, "Citrate gateway", "gateway", true],
    ]);
  });

  it("cloud choices carry their provider and model; only local-only adds a note", () => {
    const c = routerChoicesFor(models, "local_only").find((x) => x.id === "cloud:openai::gpt-a");
    expect(c).toEqual({
      id: "cloud:openai::gpt-a",
      label: "OpenAI · gpt-a",
      source: "cloud",
      ready: false,
      cloud: { providerId: "openai", model: "gpt-a" },
      note: LOCAL_ONLY_CLOUD_NOTE,
    });
  });

  it("with nothing connected the list is the ready gateway alone", () => {
    expect(routerChoicesFor({ local: [], registry: [], cloud: [] })).toEqual([GATEWAY_CHOICE]);
    expect(choicesFromSources([])).toEqual([GATEWAY_CHOICE]);
  });

  it("the live input always marks the gateway ready", () => {
    expect(liveEnumerateInput([]).gatewayReady).toBe(true);
    expect(enumerateChoices({ local: [], registry: [], gatewayReady: false })).toEqual([{ ...GATEWAY_CHOICE, ready: false }]);
  });

  it("drops a repeated cloud id", () => {
    const dup = [
      { providerId: "p", model: "m", label: "first", ready: true },
      { providerId: "p", model: "m", label: "second", ready: false },
    ];
    expect(enumerateChoices({ local: [], registry: [], cloud: dup }).filter((c) => c.source === "cloud")).toEqual([
      { id: "cloud:p::m", label: "first", source: "cloud", ready: true, cloud: { providerId: "p", model: "m" } },
    ]);
  });
});

describe("CH-13 labels and ids", () => {
  it("model label is the file, then the repo, then the id", () => {
    expect(modelLabel(local("i", "f.gguf", "r"))).toBe("f.gguf");
    expect(modelLabel(local("i", "", "r"))).toBe("r");
    expect(modelLabel(local("i", "", ""))).toBe("i");
  });

  it("registry label is the name, else the id", () => {
    expect(registryModelsToChoiceInput([registry("0x1", "N"), registry("0x2", "")])).toEqual([
      { id: "0x1", label: "N" },
      { id: "0x2", label: "0x2" },
    ]);
  });

  it("cloud id shape and the picker's selected id", () => {
    expect(cloudChoiceId("openai", "gpt-a")).toBe("cloud:openai::gpt-a");
    expect(activeRouterId("loc-a", { providerId: "openai", model: "gpt-a" })).toBe("cloud:openai::gpt-a");
    expect(activeRouterId("loc-a", null)).toBe("loc-a");
    expect(activeRouterId(null, undefined)).toBeNull();
  });

  it("gateway configured is a label hint: true iff some provider is configured", () => {
    const p = (configured: boolean) => ({ id: "g", configured }) as AiProviderStatus;
    expect(gatewayConfigured([])).toBe(false);
    expect(gatewayConfigured([p(false), p(true)])).toBe(true);
  });
});

describe("CH-13 what the send path serves", () => {
  const choices = enumerateChoices({
    local: [{ id: "loc", label: "L" }],
    registry: [{ id: "reg", label: "R" }],
    cloud: [{ providerId: "p", model: "m", label: "P · m", ready: false, note: LOCAL_ONLY_CLOUD_NOTE }],
  });

  it("the active choice while ready, else the gateway; unknown and null ids fall back too", () => {
    expect(resolveActive("loc", choices).id).toBe("loc");
    expect(resolveActive("reg", choices).id).toBe(GATEWAY_ID);
    expect(resolveActive("cloud:p::m", choices).id).toBe(GATEWAY_ID);
    expect(resolveActive("phantom", choices).id).toBe(GATEWAY_ID);
    expect(resolveActive(null, choices).id).toBe(GATEWAY_ID);
  });

  it("only an enumerated id is selectable; a not-ready one still is", () => {
    expect(canSelect("reg", choices)).toBe(true);
    expect(canSelect("phantom", choices)).toBe(false);
  });

  it("a list without a gateway entry falls back to the constant", () => {
    expect(gatewayChoice([])).toEqual(GATEWAY_CHOICE);
    expect(resolveActive(null, [])).toEqual(GATEWAY_CHOICE);
  });
});
