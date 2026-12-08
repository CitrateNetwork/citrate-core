// @vitest-environment node
//
// B17 (#1541 review P1): a release job stages each sidecar by the exact runtime-deps asset name it
// downloaded and verified, so a manifest that moves one sidecar to its digest-qualified name
// (<bin>-<triple>-<rev12>-sha256-<64 hex>) still stages, next to sidecars on plain rev names.
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const script = path.join(repo, "scripts", "ci", "pinned-sidecar-asset.sh");
const pick = (...args) => spawnSync("bash", [script, ...args], { encoding: "utf8" });
const D = "a".repeat(64);

for (const triple of ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"]) {
  describe(`pinned-sidecar-asset.sh on ${triple}`, () => {
    // A mixed set: node-agent digest-qualified, the rest on plain rev names (and non-sidecar assets).
    const assets = [
      "bge-base-en-v1.5.tar.gz",
      "knowledge-corpus.tar.gz",
      `citrate-${triple}-68434069de70`,
      `node-agent-${triple}-1d8cb8e4e24a-sha256-${D}`,
      `mem-mcp-${triple}-5aeda3172369`,
      `comms-member-daemon-${triple}-f6652a56b92f`,
      `cluster-daemon-${triple}-2fb60c906302`,
      `hermes-${triple}-7b8d06ffa7c9`,
      `llama-server-${triple}-b9438`,
    ];

    it("names the digest-qualified asset for the sidecar that moved", () => {
      const r = pick("node-agent", triple, ...assets);
      expect(r.status).toBe(0);
      expect(r.stdout.trim()).toBe(`node-agent-${triple}-1d8cb8e4e24a-sha256-${D}`);
    });

    it("names the plain rev asset for every other sidecar", () => {
      for (const [b, rev] of [["citrate", "68434069de70"], ["mem-mcp", "5aeda3172369"], ["comms-member-daemon", "f6652a56b92f"], ["cluster-daemon", "2fb60c906302"], ["hermes", "7b8d06ffa7c9"]]) {
        const r = pick(b, triple, ...assets);
        expect(r.status, b).toBe(0);
        expect(r.stdout.trim()).toBe(`${b}-${triple}-${rev}`);
      }
    });

    it("fails closed when the sidecar has no asset for this target", () => {
      const r = pick("node-agent", triple, ...assets.filter((a) => !a.startsWith("node-agent-")));
      expect(r.status).toBe(1);
      expect(r.stderr).toMatch(/found 0/);
    });

    it("fails closed when two assets name the same sidecar (plain and digest-qualified)", () => {
      const r = pick("node-agent", triple, ...assets, `node-agent-${triple}-1d8cb8e4e24a`);
      expect(r.status).toBe(1);
      expect(r.stderr).toMatch(/found 2/);
    });

    it("refuses a malformed suffix (short digest, other target, wrong separator)", () => {
      for (const bad of [`node-agent-${triple}-1d8cb8e4e24a-sha256-${"a".repeat(63)}`, `node-agent-${triple}-1d8cb8e4e24`, `node-agent-${triple}-1d8cb8e4e24a.sha256`]) {
        expect(pick("node-agent", triple, bad).status, bad).toBe(1);
      }
      expect(pick("node-agent", triple, "node-agent-x86_64-pc-windows-msvc-1d8cb8e4e24a").status).toBe(1);
    });
  });
}

describe("release.yml stages sidecars by exact asset name", () => {
  const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "release.yml"), "utf8");
  it("no staging loop picks a sidecar with a 12-character rev glob", () => {
    expect(wf).not.toMatch(/\?{12}/);
  });
  it("macOS and Linux aarch64 both stage through pinned-sidecar-asset.sh over the verified ASSETS", () => {
    expect(wf).toContain('scripts/ci/pinned-sidecar-asset.sh "$b" aarch64-apple-darwin "${ASSETS[@]}"');
    expect(wf).toContain('scripts/ci/pinned-sidecar-asset.sh "$b" "$TRIPLE" "${ASSETS[@]}"');
  });
});
