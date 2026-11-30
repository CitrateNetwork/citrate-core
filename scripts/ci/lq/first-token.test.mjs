// @vitest-environment node
//
// LQ-WP16 (0.6.0): first_token_ms_t0, measured on a GitHub-hosted runner (lq-perf-first-token.yml).
// The pins come from the app's own sources (one source of truth): the default model from
// src-tauri/src/model.rs DEFAULT_PIN, the Linux llama-server from src-tauri/runtime-deps.sha256, the
// llama-server argv from src-tauri/src/serve.rs spawn_args and the T0 context from the tier profile.
// The measure is llama-server's own timings.prompt_ms for a fixed prompt after a warm load, the
// value the app carries as firstTokenMs.
import { describe, expect, it } from "vitest";
import http from "node:http";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import * as F from "./first-token.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..", "..", "..");

describe("pins read from the app's sources", () => {
  it("the default model: file, size, sha256 and the pinned Hugging Face revision URL", () => {
    const m = F.modelPin(fs.readFileSync(path.join(repo, "src-tauri", "src", "model.rs"), "utf8"));
    expect(m.file).toBe("gemma-4-E4B-it-Q4_0.gguf");
    expect(m.size).toBe(4590807392);
    expect(m.sha256).toMatch(/^[0-9a-f]{64}$/);
    expect(m.url).toMatch(/^https:\/\/huggingface\.co\/ggml-org\/gemma-4-E4B-it-GGUF\/resolve\/[0-9a-f]{40}\/gemma-4-E4B-it-Q4_0\.gguf$/);
  });
  it("refuses a model.rs it cannot read the pin from (fail closed)", () => {
    expect(() => F.modelPin("pub const MODEL_FILE: &str = \"x.gguf\";")).toThrow(/MODEL_SIZE_BYTES|MODEL_SHA256|DEFAULT_PIN/);
  });
  it("the Linux aarch64 llama-server asset and its sha256 from runtime-deps.sha256", () => {
    const p = F.llamaPin(fs.readFileSync(path.join(repo, "src-tauri", "runtime-deps.sha256"), "utf8"));
    expect(p.asset).toBe("llama-server-aarch64-unknown-linux-gnu-b9438");
    expect(p.sha256).toMatch(/^[0-9a-f]{64}$/);
    expect(() => F.llamaPin("# nothing here\n")).toThrow(/llama-server-aarch64-unknown-linux-gnu/);
  });
  it("the app's llama-server flags, and T0's context", () => {
    const serve = fs.readFileSync(path.join(repo, "src-tauri", "src", "serve.rs"), "utf8");
    for (const f of ["--jinja", "--reasoning-format", "deepseek", "--no-webui", "--no-slots", "--ctx-size", "--host"]) expect(serve, f).toContain(`"${f}"`);
    expect(F.serverArgs("/m.gguf", 18080)).toEqual([
      "-m", "/m.gguf", "--host", "127.0.0.1", "--port", "18080", "--ctx-size", String(F.T0_CTX),
      "--jinja", "--reasoning-format", "deepseek", "--no-webui", "--no-slots",
    ]);
    expect(F.T0_CTX).toBe(16384);
    expect(fs.readFileSync(path.join(repo, "src-tauri", "src", "serve_plan.rs"), "utf8")).toMatch(/T0 16k/);
  });
});

// A stand-in llama-server: /health, then /completion answering with timings.prompt_ms.
function stub(promptMs, { failFirst = false } = {}) {
  const seen = [];
  const srv = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      if (req.url === "/health") { res.writeHead(200); res.end('{"status":"ok"}'); return; }
      seen.push(JSON.parse(body));
      if (failFirst && seen.length === 1) { res.writeHead(503); res.end("loading"); return; }
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ content: "x", timings: { prompt_ms: promptMs[seen.length - 1] ?? 1, prompt_n: 120 } }));
    });
  });
  return new Promise((ok) => srv.listen(0, "127.0.0.1", () => ok({ srv, seen, base: `http://127.0.0.1:${srv.address().port}` })));
}

describe("measure", () => {
  it("warms the model with one request, then records the fixed prompt's timings.prompt_ms (no prompt cache)", async () => {
    const s = await stub([5000, 812.5]);
    try {
      const r = await F.measure(s.base);
      expect(r.first_token_ms_t0).toBe(812.5);
      expect(s.seen).toHaveLength(2);
      for (const b of s.seen) expect(b).toMatchObject({ prompt: F.FIXED_PROMPT, n_predict: 1, cache_prompt: false });
      expect(r.prompt_n).toBe(120);
    } finally { s.srv.close(); }
  });
  it("refuses a reply without a numeric timings.prompt_ms (nothing is guessed)", async () => {
    const s = await stub(["n/a", "n/a"]);
    try { await expect(F.measure(s.base)).rejects.toThrow(/prompt_ms/); } finally { s.srv.close(); }
  });
  it("refuses a server that errors (no record is written from a failed request)", async () => {
    const s = await stub([1, 2], { failFirst: true });
    try { await expect(F.measure(s.base)).rejects.toThrow(/503/); } finally { s.srv.close(); }
  });
});

describe("record", () => {
  it("is a perf-budget run: version, runner, url, the measure and what produced it", () => {
    const r = F.record({ first_token_ms_t0: 812.5, prompt_n: 120 }, { version: "0.5.9", runner: "ubuntu-24.04-arm", url: "https://github.com/CitrateNetwork/citrate-core/actions/runs/1", model_sha256: "a".repeat(64), llama_sha256: "b".repeat(64) });
    expect(r).toEqual({
      version: "0.5.9", runner: "ubuntu-24.04-arm", url: "https://github.com/CitrateNetwork/citrate-core/actions/runs/1",
      first_token_ms_t0: 812.5, prompt_n: 120, model_sha256: "a".repeat(64), llama_server_sha256: "b".repeat(64), ctx_size: 16384,
    });
  });
  it("refuses an empty version, runner or url (fail closed)", () => {
    for (const k of ["version", "runner", "url"]) {
      const meta = { version: "0.5.9", runner: "r", url: "https://x/actions/runs/1", model_sha256: "a", llama_sha256: "b", [k]: "" };
      expect(() => F.record({ first_token_ms_t0: 1, prompt_n: 1 }, meta), k).toThrow(new RegExp(k));
    }
  });
});

describe("sha256 of a file", () => {
  it("matches node's own digest", async () => {
    const p = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "lq-ft-")), "f");
    fs.writeFileSync(p, "abc");
    expect(await F.sha256File(p)).toBe("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
  });
});
