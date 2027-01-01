// Native source probes install only the exact per-component overrides. The
// release app keeps the workflow's default compiler. Never change rustup default.
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { loadManifest } from "../component-pins.mjs";

export function provision(m, target, id, run = execFileSync) {
  if (!["aarch64-apple-darwin", "aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"].includes(target)) {
    throw new Error("unsupported native target");
  }
  const cargo = m.components.filter(c => c.build?.kind === "cargo" && !c.skip_targets?.[target]);
  const chosen = id === undefined ? cargo : cargo.filter(c => c.id === id);
  if (!chosen.length || new Set(chosen.map(c => c.id)).size !== chosen.length) {
    throw new Error("missing or ambiguous cargo component");
  }
  const base = m.toolchain.rust;
  const versions = new Set([base]);
  for (const c of chosen) {
    if (Object.hasOwn(c.build, "toolchain")) versions.add(c.build.toolchain);
  }
  for (const v of versions) {
    if (typeof v !== "string" || !/^1\.[0-9]+\.[0-9]+$/.test(v)) throw new Error("expected exact stable Rust version");
  }
  for (const v of versions) {
    if (v !== base) {
      run("rustup", ["toolchain", "install", v, "--profile", "minimal", "--target", target, "--no-self-update"], { stdio: "inherit" });
    }
    const output = run("rustc", ["+" + v, "-vV"], { encoding: "utf8" });
    const fields = output.split(/\r?\n/);
    if (!fields.includes("host: " + target) || !fields.includes("release: " + v)) {
      throw new Error("Rust version or native host mismatch for " + v + " on " + target);
    }
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (![3, 4].includes(process.argv.length)) throw new Error("usage: native-toolchains.mjs <native-target> [component]");
  provision(loadManifest(), process.argv[2], process.argv[3]);
}
