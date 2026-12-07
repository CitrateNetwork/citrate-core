#!/usr/bin/env node
// created: 2026-11-30 | branch: feat/v60-lq-wp16d-first-token | author: Larry Klosowski | status: active
// =====================================================================
// LQ-WP16 (0.6.0): first_token_ms_t0 for release/perf-budgets.json, measured on a GitHub-hosted
// runner by .github/workflows/lq-perf-first-token.yml.
//
//   node scripts/ci/lq/first-token.mjs pins                      prints model_url, model_size, model_sha256,
//                                                                llama_asset, llama_sha256 lines ($GITHUB_OUTPUT)
//   node scripts/ci/lq/first-token.mjs verify <file> <sha256> [<size>]    exit 1 unless the file matches
//   node scripts/ci/lq/first-token.mjs args <model path> <port>  prints the llama-server argv, one per line
//   node scripts/ci/lq/first-token.mjs measure <base url> --version v --runner r --url u
//        --model-sha256 h --llama-sha256 h --out <run.json>
//
// Data source (Rule 7): the app's own pins, read from its sources (one source of truth, Rule 9):
// src-tauri/src/model.rs DEFAULT_PIN (Gemma 4 E4B Q4_0: file, size, sha256, Hugging Face revision),
// src-tauri/runtime-deps.sha256 (the Linux aarch64 llama-server, llama.cpp b9438, the bytes 0.5.x
// ships), and src-tauri/src/serve.rs spawn_args at T0's 16k context (serve_plan.rs). The measure is
// llama-server's own `timings.prompt_ms` for FIXED_PROMPT with the prompt cache off, after one warm
// request that loads the model: the value the app carries as firstTokenMs (turnActivity.ts, ai.rs).
// Hosted runners have no GPU, so this is CPU first-token on that runner type, and a budget built from
// it is relative to that runner type (perf-budget.mjs refuses a run from another).
// No dependencies beyond Node's standard library.
// =====================================================================
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..", "..", "..");

export const T0_CTX = 16384;
export const LLAMA_ASSET = "llama-server-aarch64-unknown-linux-gnu-b9438";
// Fixed, deterministic and long enough that prompt processing dominates (about 120 tokens).
export const FIXED_PROMPT =
  "You are the assistant inside Citrate Core, a desktop app that runs a full node of the Citrate " +
  "network. A member asks: my node shows it is syncing, the wallet balance has not changed since " +
  "yesterday, and the peers count is three. Explain in two sentences what the sync state means for " +
  "the balance they see, and say what they can check next in the app, without guessing any number " +
  "you were not given. Answer:";

const need = (src, re, what) => {
  const m = re.exec(src);
  if (!m) throw new Error(`cannot read ${what} from the source (fail closed)`);
  return m[1];
};

/** The default model pin from model.rs: { file, size, sha256, url }. */
export function modelPin(src) {
  const file = need(src, /pub const MODEL_FILE: &str = "([^"]+)";/, "MODEL_FILE");
  const size = Number(need(src, /pub const MODEL_SIZE_BYTES: u64 = ([0-9_]+);/, "MODEL_SIZE_BYTES").replace(/_/g, ""));
  const sha256 = need(src, /pub const MODEL_SHA256: &str = "([0-9a-f]{64})";/, "MODEL_SHA256");
  const pin = need(src, /pub const DEFAULT_PIN: PinnedModel = PinnedModel \{([\s\S]*?)\n\};/, "DEFAULT_PIN");
  const repoId = need(pin, /hf_repo: "([^"]+)"/, "DEFAULT_PIN hf_repo");
  const rev = need(pin, /hf_revision: "([0-9a-f]{40})"/, "DEFAULT_PIN hf_revision");
  if (!/file: MODEL_FILE,/.test(pin) || !/sha256: MODEL_SHA256,/.test(pin) || !/size_bytes: MODEL_SIZE_BYTES,/.test(pin)) {
    throw new Error("DEFAULT_PIN no longer uses MODEL_FILE / MODEL_SIZE_BYTES / MODEL_SHA256 (fail closed)");
  }
  return { file, size, sha256, url: `https://huggingface.co/${repoId}/resolve/${rev}/${file}` };
}

/** The Linux aarch64 llama-server pin from runtime-deps.sha256: { asset, sha256 }. */
export function llamaPin(src) {
  for (const line of src.split("\n")) {
    const m = /^([0-9a-f]{64})\s+(\S+)$/.exec(line.trim());
    if (m && m[2] === LLAMA_ASSET) return { asset: m[2], sha256: m[1] };
  }
  throw new Error(`no ${LLAMA_ASSET} pin in runtime-deps.sha256 (fail closed)`);
}

/** serve.rs spawn_args for a CPU host (no -ngl, no mmproj, no LoRA) at T0's context. */
export function serverArgs(model, port) {
  return ["-m", model, "--host", "127.0.0.1", "--port", String(port), "--ctx-size", String(T0_CTX),
    "--jinja", "--reasoning-format", "deepseek", "--no-webui", "--no-slots"];
}

export function sha256File(p) {
  return new Promise((ok, bad) => {
    const h = crypto.createHash("sha256");
    fs.createReadStream(p).on("data", (c) => h.update(c)).on("error", bad).on("end", () => ok(h.digest("hex")));
  });
}

async function complete(base) {
  const res = await fetch(`${base}/completion`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ prompt: FIXED_PROMPT, n_predict: 1, cache_prompt: false, temperature: 0 }),
  });
  if (!res.ok) throw new Error(`llama-server /completion answered ${res.status}`);
  const j = await res.json();
  const ms = j?.timings?.prompt_ms;
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) throw new Error("llama-server reply has no numeric timings.prompt_ms");
  return { ms, n: j.timings.prompt_n ?? null };
}

/** One warm request (loads the model), then the measured one. */
export async function measure(base) {
  await complete(base);
  const r = await complete(base);
  return { first_token_ms_t0: r.ms, prompt_n: r.n };
}

/** The run record perf-budget.mjs reads (this workflow's measure only). */
export function record(m, meta) {
  for (const k of ["version", "runner", "url"]) if (typeof meta[k] !== "string" || !meta[k]) throw new Error(`record: ${k} is required`);
  return {
    version: meta.version, runner: meta.runner, url: meta.url,
    first_token_ms_t0: m.first_token_ms_t0, prompt_n: m.prompt_n,
    model_sha256: meta.model_sha256, llama_server_sha256: meta.llama_sha256, ctx_size: T0_CTX,
  };
}

function opts(rest, names) {
  const o = {};
  for (let i = 0; i < rest.length; i += 2) {
    const k = rest[i].replace(/^--/, "");
    if (!rest[i].startsWith("--") || !names.includes(k) || rest[i + 1] === undefined) throw new Error(`unexpected argument ${rest[i]}`);
    o[k] = rest[i + 1];
  }
  for (const n of names) if (!o[n]) throw new Error(`--${n} is required`);
  return o;
}

export async function main(argv) {
  const [cmd, ...rest] = argv;
  try {
    if (cmd === "pins") {
      const m = modelPin(fs.readFileSync(path.join(repo, "src-tauri", "src", "model.rs"), "utf8"));
      const l = llamaPin(fs.readFileSync(path.join(repo, "src-tauri", "runtime-deps.sha256"), "utf8"));
      console.log(`model_url=${m.url}\nmodel_file=${m.file}\nmodel_size=${m.size}\nmodel_sha256=${m.sha256}\nllama_asset=${l.asset}\nllama_sha256=${l.sha256}`);
      return 0;
    }
    if (cmd === "verify") {
      const [file, want, size] = rest;
      if (!file || !/^[0-9a-f]{64}$/.test(want ?? "")) throw new Error("usage: verify <file> <sha256> [<size>]");
      if (size !== undefined && fs.statSync(file).size !== Number(size)) { console.error(`${file}: size ${fs.statSync(file).size}, pinned ${size}`); return 1; }
      const got = await sha256File(file);
      if (got !== want) { console.error(`${file}: sha256 ${got}, pinned ${want}`); return 1; }
      console.log(`${file}: sha256 ${got} matches the pin`);
      return 0;
    }
    if (cmd === "args") {
      const [model, port] = rest;
      if (!model || !/^\d+$/.test(port ?? "")) throw new Error("usage: args <model path> <port>");
      console.log(serverArgs(model, Number(port)).join("\n"));
      return 0;
    }
    if (cmd === "measure") {
      const [base, ...more] = rest;
      if (!/^http:\/\/127\.0\.0\.1:\d+$/.test(base ?? "")) throw new Error("measure needs a loopback base URL http://127.0.0.1:<port>");
      const o = opts(more, ["version", "runner", "url", "model-sha256", "llama-sha256", "out"]);
      const r = record(await measure(base), { version: o.version, runner: o.runner, url: o.url, model_sha256: o["model-sha256"], llama_sha256: o["llama-sha256"] });
      fs.writeFileSync(o.out, JSON.stringify(r, null, 2) + "\n");
      console.log(`first_token_ms_t0 ${r.first_token_ms_t0} (prompt_n ${r.prompt_n}) -> ${o.out}`);
      return 0;
    }
    console.error("usage: first-token.mjs pins | verify <f> <sha> [<size>] | args <model> <port> | measure <base> --version --runner --url --model-sha256 --llama-sha256 --out");
    return 2;
  } catch (e) {
    console.error(String(e.message || e));
    return 2;
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) process.exit(await main(process.argv.slice(2)));
