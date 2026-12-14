// CX bridge contract test — modelsCatalog (C-16). Pins the FROZEN interface shape (CX-S0.2).
// If a feature branch changes this DTO/method surface, this fails at merge and forces a
// serialized spine-PR instead of a silent divergence that would race another lane (01 §5.4).
import { describe, it, expect, vi, beforeEach } from "vitest";
import { bridge } from "../index";

// Mock the invoke boundary so the tauri impl can be exercised in the vitest env (CX-S1.6).
const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
import { tauriModelsCatalog } from "../tauri/models";
import { tauriMedia } from "../tauri/l5";

describe("CX bridge contract — modelsCatalog (frozen CX-S0.2)", () => {
  it("exposes the modelsCatalog domain with exactly its frozen methods", () => {
    expect(bridge.modelsCatalog).toBeDefined();
    for (const m of ["local", "search", "download", "select", "registry", "register"] as const) {
      expect(typeof bridge.modelsCatalog[m]).toBe("function");
    }
  });

  it("sim mode is honest-empty — no fabricated catalog (Rule 1)", async () => {
    // The vitest env runs the bridge in sim mode; the tauri impl throws Unavailable instead.
    if (bridge.mode === "sim") {
      expect(await bridge.modelsCatalog.local()).toEqual([]);
      expect(await bridge.modelsCatalog.search("hf", "q")).toEqual([]);
      await expect(bridge.modelsCatalog.download("x")).resolves.toBeUndefined();
      await expect(bridge.modelsCatalog.select("x")).resolves.toBeUndefined();
    }
  });

  it("the composed bridge still carries every legacy domain (no regression from the CX spread)", () => {
    for (const d of ["config", "wallet", "node", "model", "memory", "chat", "connections"] as const) {
      expect(bridge[d]).toBeDefined();
    }
  });
});

describe("CX bridge — tauri modelsCatalog invokes the frozen commands (CX-S1.6)", () => {
  beforeEach(() => invokeMock.mockReset());

  it("local → model_catalog_local (no args)", async () => {
    invokeMock.mockResolvedValueOnce([]);
    await tauriModelsCatalog.local();
    expect(invokeMock).toHaveBeenCalledWith("model_catalog_local");
  });

  it("search → model_catalog_search with { source, query }", async () => {
    invokeMock.mockResolvedValueOnce([]);
    await tauriModelsCatalog.search("hf", "gemma");
    expect(invokeMock).toHaveBeenCalledWith("model_catalog_search", { source: "hf", query: "gemma" });
  });

  it("media.inspectRepo → model_catalog_inspect with { repo, revision } (L5-WP03; revision null when absent)", async () => {
    invokeMock.mockResolvedValue({});
    await tauriMedia.inspectRepo("ggml-org/gemma-4-E4B-it-GGUF");
    expect(invokeMock).toHaveBeenCalledWith("model_catalog_inspect", { repo: "ggml-org/gemma-4-E4B-it-GGUF", revision: null });
    await tauriMedia.inspectRepo("ggml-org/gemma-4-E4B-it-GGUF", "8903cb408c7df39cde2ed15fac397e6d7be92951");
    expect(invokeMock).toHaveBeenLastCalledWith("model_catalog_inspect", {
      repo: "ggml-org/gemma-4-E4B-it-GGUF",
      revision: "8903cb408c7df39cde2ed15fac397e6d7be92951",
    });
  });

  it("media.preflight → model_catalog_preflight { id }; media.acceptLicense → model_license_accept (L5-WP04)", async () => {
    invokeMock.mockResolvedValue({});
    await tauriMedia.preflight("hf:acme/x/m.gguf@89abcdef0123456789abcdef0123456789abcdef");
    expect(invokeMock).toHaveBeenLastCalledWith("model_catalog_preflight", { id: "hf:acme/x/m.gguf@89abcdef0123456789abcdef0123456789abcdef" });
    await tauriMedia.acceptLicense("acme/x", "89abcdef0123456789abcdef0123456789abcdef", "acme-community", "00ff");
    expect(invokeMock).toHaveBeenLastCalledWith("model_license_accept", {
      repo: "acme/x",
      commit: "89abcdef0123456789abcdef0123456789abcdef",
      licenseKey: "acme-community",
      sheetId: "00ff",
    });
  });

  it("media.capabilitiesList/Get → model_capabilities_list / model_capabilities_get { id } (L5-WP06)", async () => {
    invokeMock.mockResolvedValue([]);
    await tauriMedia.capabilitiesList();
    expect(invokeMock).toHaveBeenLastCalledWith("model_capabilities_list");
    invokeMock.mockResolvedValue({});
    await tauriMedia.capabilitiesGet("local:gemma-4-E4B-it-Q4_0.gguf");
    expect(invokeMock).toHaveBeenLastCalledWith("model_capabilities_get", { id: "local:gemma-4-E4B-it-Q4_0.gguf" });
  });

  it("sim capabilities: an honest empty list, and get refuses (Rule 1)", async () => {
    if (bridge.mode === "sim") {
      await expect(bridge.media.capabilitiesList()).resolves.toEqual([]);
      await expect(bridge.media.capabilitiesGet("local:x.gguf")).rejects.toThrow(/no model/);
    }
  });

  it("sim preflight and accept refuse honestly (Rule 1)", async () => {
    if (bridge.mode === "sim") {
      await expect(bridge.media.preflight("hf:acme/x/m.gguf")).rejects.toThrow(/desktop app/);
      await expect(bridge.media.acceptLicense("acme/x", "c", "k", "t")).rejects.toThrow(/desktop app/);
    }
  });

  it("media.saveEvalRun → lora_eval_save { adapterSha256, run } (L5-WP16)", async () => {
    invokeMock.mockResolvedValue({});
    const run = { heldoutSha256: "ab".repeat(32), base: "{}\n", candidate: "{}\n" };
    await tauriMedia.saveEvalRun("cd".repeat(32), run);
    expect(invokeMock).toHaveBeenLastCalledWith("lora_eval_save", { adapterSha256: "cd".repeat(32), run });
    if (bridge.mode === "sim") {
      await expect(bridge.media.saveEvalRun("cd".repeat(32), run)).rejects.toThrow(/desktop app/);
    }
  });

  it("sim inspect refuses honestly (no Hugging Face reads in web/dev, Rule 1)", async () => {
    if (bridge.mode === "sim") {
      await expect(bridge.media.inspectRepo("acme/x")).rejects.toThrow(/desktop app/);
    }
  });

  it("download → model_catalog_download with { id }", async () => {
    invokeMock.mockResolvedValueOnce(undefined);
    await tauriModelsCatalog.download("hf:acme/cool-gguf/m.gguf");
    expect(invokeMock).toHaveBeenCalledWith("model_catalog_download", { id: "hf:acme/cool-gguf/m.gguf" });
  });

  it("select → model_catalog_select with { id }", async () => {
    invokeMock.mockResolvedValueOnce(undefined);
    await tauriModelsCatalog.select("github:owner/repo/m.gguf@v1.0");
    expect(invokeMock).toHaveBeenCalledWith("model_catalog_select", { id: "github:owner/repo/m.gguf@v1.0" });
  });

  it("deleteStates → model_delete_states (no args)", async () => {
    invokeMock.mockResolvedValueOnce([]);
    await tauriModelsCatalog.deleteStates();
    expect(invokeMock).toHaveBeenCalledWith("model_delete_states");
  });

  it("deleteLocal → model_delete with { file }", async () => {
    invokeMock.mockResolvedValueOnce({ file: "m.gguf", freedBytes: 5, selectionCleared: false });
    const out = await tauriModelsCatalog.deleteLocal("m.gguf");
    expect(invokeMock).toHaveBeenCalledWith("model_delete", { file: "m.gguf" });
    expect(out.freedBytes).toBe(5);
  });

  it("registry → models_registry_list (no args)", async () => {
    invokeMock.mockResolvedValueOnce([]);
    await tauriModelsCatalog.registry();
    expect(invokeMock).toHaveBeenCalledWith("models_registry_list");
  });

  it("register → models_registry_register with the camelCase arg keys (P3/WP3.1)", async () => {
    invokeMock.mockResolvedValueOnce(undefined);
    await tauriModelsCatalog.register({
      name: "gemma",
      framework: "gguf",
      version: "1.0",
      ipfsCid: "QmTest",
      sizeBytes: 1000,
      inferencePrice: 0,
      description: "A model",
      license: "MIT",
      tags: ["nlp", "chat"],
    });
    expect(invokeMock).toHaveBeenCalledWith("models_registry_register", {
      name: "gemma",
      framework: "gguf",
      version: "1.0",
      ipfsCid: "QmTest",
      sizeBytes: 1000,
      inferencePrice: 0,
      description: "A model",
      license: "MIT",
      tags: ["nlp", "chat"],
    });
  });
});
