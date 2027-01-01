import { describe, it, expect } from "vitest";
import fs from "node:fs";
import { loadManifest, releaseAssets, workflowSteps } from "../component-pins.mjs";
import { provision } from "./native-toolchains.mjs";

const mac = "aarch64-apple-darwin";
const arm = "aarch64-unknown-linux-gnu";
const x86 = "x86_64-unknown-linux-gnu";
const override = (m, id) => m.components.find(c => c.id === id).build;


function candidate() {
  const m = loadManifest();
  override(m, "citrate-node").toolchain = "1.101.0";
  return m;
}
function probe(target, id, m = loadManifest()) {
  const calls = [];
  provision(m, target, id, (name, args) => {
    calls.push([name, ...args]);
    if (name === "rustc") return "host: " + target + "\nrelease: " + args[0].slice(1) + "\n";
  });
  return calls;
}

describe("native sidecar provisioning", () => {
  it.each([mac, arm])("installs every override using exact target and no global change on %s", target => {
    const m = loadManifest();
    const versions = [...new Set(m.components.filter(c => c.build.kind === "cargo" && !c.skip_targets?.[target])
      .map(c => c.build.toolchain).filter(v => v && v !== m.toolchain.rust))];
    const calls = probe(target);
    expect(calls).toEqual([["rustc", "+" + m.toolchain.rust, "-vV"], ...versions.flatMap(v => [
      ["rustup", "toolchain", "install", v, "--profile", "minimal", "--target", target, "--no-self-update"],
      ["rustc", "+" + v, "-vV"],
    ])]);
  });
  it("only installs the selected Linux compiler for each comparison", () => {
    const m = candidate();
    for (const id of ["citrate-node", "hermes-sidecar"]) {
      const version = override(m, id).toolchain;
      expect(version).toMatch(/^1\.\d+\.\d+$/);
      expect(probe(x86, id, m)).toEqual([
        ["rustc", "+" + m.toolchain.rust, "-vV"],
        ["rustup", "toolchain", "install", version, "--profile", "minimal", "--target", x86, "--no-self-update"],
        ["rustc", "+" + version, "-vV"],
      ]);
    }
    expect(probe(x86, "node-agent")).toEqual([["rustc", "+" + m.toolchain.rust, "-vV"]]);
  });
  it("deduplicates equal versions", () => {
    const m = candidate();
    override(m, "hermes-sidecar").toolchain = override(m, "citrate-node").toolchain;
    expect(probe(mac, undefined, m).filter(a => a[0] === "rustup")).toHaveLength(1);
  });
  it.each(["nightly", "stable", "1.2", "1.2.3\n", "--help", null, 0])("rejects %j before any process", value => {
    const m = loadManifest();
    override(m, "citrate-node").toolchain = value;
    expect(() => provision(m, arm, undefined, () => { throw new Error("unexpected call"); })).toThrow(/exact stable/);
  });
  it("fails on an unknown component, duplicate ID, cross host or failed install", () => {
    expect(() => probe(arm, "missing")).toThrow(/component/);
    const m = loadManifest();
    m.components.push(m.components.find(c => c.id === "citrate-node"));
    expect(() => probe(arm, "citrate-node", m)).toThrow(/ambiguous/);
    expect(() => probe("untrusted")).toThrow(/target/);
    expect(() => provision(loadManifest(), mac, undefined, () => "host: " + arm + "\nrelease: 1.96.0")).toThrow(/mismatch/);
    expect(() => provision(loadManifest(), mac, undefined, () => "host: " + mac + "\nrelease: 1.1.1")).toThrow(/mismatch/);
    expect(() => provision(candidate(), arm, "citrate-node", name => {
      if (name === "rustup") throw new Error("install failed");
      return "host: " + arm + "\nrelease: " + loadManifest().toolchain.rust;
    })).toThrow(/install failed/);
  });
});

const text = file => fs.readFileSync(new URL("../../" + file, import.meta.url), "utf8");
const wf = text(".github/workflows/release.yml");
describe("release input alignment", () => {
  it("binds literal ASSETS to the exact Chain source and the active cut", () => {
    const cut = JSON.parse(text("release/network-cut.json"));
    const node = loadManifest().components.find(c => c.id === "citrate-node");
    expect(cut.chainRev).toBe(node.source.rev);
    for (const target of [mac, arm]) {
      const name = "citrate-" + target + "-" + cut.chainRev.slice(0, 12);
      expect(releaseAssets(wf).filter(asset => asset.startsWith("citrate-" + target + "-"))).toEqual([name]);
      if (cut.node[target] !== null) expect(cut.node[target].runtime_deps_asset).toBe(name);
    }
    for (const target of [mac, arm, x86]) {
      const pin = cut.node[target];
      const artifact = node.artifacts[target];
      if (pin === null) {
        expect(artifact).toBeUndefined();
        expect(node.pending?.[target]).toBeTruthy();
        expect(cut.pending["node." + target]).toBeTruthy();
      } else {
        expect(node.pending?.[target]).toBeUndefined();
        expect(artifact.evidence).toBe(pin.evidence);
        if (target === x86) expect(artifact.sha256).toBe(pin.sha256);
        else expect(artifact.runtime_deps_asset).toBe(pin.runtime_deps_asset);
      }
    }
  });
  it("separates source dry runs from staged checks on both native jobs", () => {
    const steps = workflowSteps(wf);
    const setup = steps.filter(s => s.includes("native-toolchains.mjs"));
    const gates = steps.filter(s => s.includes("python3 scripts/network-cut.py check --release"));
    expect(setup).toHaveLength(2);
    expect(gates).toHaveLength(2);
    for (const [i, target] of [mac, arm].entries()) {
      expect(setup[i]).toContain("env.DRY_RUN == 'true' && env.STAGE_PINNED != 'true'");
      expect(setup[i]).toContain("native-toolchains.mjs " + target);
      expect(setup[i]).not.toContain("secrets.");
      expect(gates[i]).toContain("env.STAGE_PINNED == 'true'");
      expect(gates[i]).toContain("node scripts/component-pins.mjs check");
    }
  });
});
