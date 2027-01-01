import { describe, expect, it } from "vitest";
import { comparison } from "./node-comparison.mjs";

const rev = "9a95422aded99bf86ad360a1f0a791e029313130";
const old = "bcffc3854fae10b282088898933dc57961a3b53d";
const plan = () => ({
  toolchain: { rust: "1.96.0" },
  components: [{
    id: "citrate-node", source: { repo: "CitrateNetwork/citrate-chain", rev },
    build: { kind: "cargo", strip: false, reproducible: true, toolchain: "1.101.0", script: "scripts/build-sidecar.sh" },
  }],
});
const cut = { chainRev: rev };

describe("release comparison inputs", () => {
  it("requires strict checking of the precise source and compiler pair", () => {
    expect(comparison(plan(), cut)).toBe("strict");
    const m = plan();
    m.components[0].source.rev = old;
    expect(() => comparison(m, { chainRev: old })).toThrow();
    delete m.components[0].build.toolchain;
    expect(() => comparison(m, { chainRev: old })).toThrow();
  });
  it("blocks the retired source even when its original default compiler is restored", () => {
    const m = plan();
    m.components[0].source.rev = old;
    delete m.components[0].build.toolchain;
    expect(() => comparison(m, { chainRev: old })).toThrow(/unreviewed node and compiler/);
    m.components[0].source.rev = rev;
    expect(() => comparison(m, cut)).toThrow(/unreviewed node and compiler/);
  });
  it("rejects a moved cut and any mixed or ambiguous inputs", () => {
    expect(() => comparison(plan(), { chainRev: old })).toThrow();
    for (const edit of [
      m => { m.components.push(m.components[0]); },
      m => { m.components[0].source.target_revs = {}; },
      m => { m.components[0].source.repo = "elsewhere"; },
      m => { m.components[0].build.reproducible = false; },
      m => { delete m.components[0].build.toolchain; },
      m => { m.toolchain.rust = "nightly"; },
    ]) {
      const m = plan();
      edit(m);
      expect(() => comparison(m, cut)).toThrow();
    }
  });
  it("requires the whole six-component native matrix", () => {
    const ids = ["citrate-node", "node-agent", "mem-mcp", "comms-member-daemon", "cluster-daemon", "hermes-sidecar"];
    const digest = "a".repeat(64);
    const lines = ids.map(id => [id, "same", digest, digest].join(" ")).join("\n");
    expect(comparison(plan(), cut, lines)).toBe("strict");
    expect(() => comparison(plan(), cut, lines.replace("citrate-node", "other"))).toThrow();
    expect(() => comparison(plan(), cut, lines.split("\n").slice(1).join("\n"))).toThrow();
  });
});
