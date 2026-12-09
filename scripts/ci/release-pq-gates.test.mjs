// @vitest-environment node
//
// PQB-14 (AGENTILE-PQ, medium; owner decision 2026-12-07 genesis gate): every workflow that
// produces a Citrate Core release candidate runs BOTH post-quantum gates before it bundles the
// app, with the app version from tauri.conf.json:
//   - scripts/ci/pq-release-keys.mjs (updater + catalog Ed25519 + ML-DSA-65 keys pinned), and
//   - scripts/ci/capsule-pq-key.mjs  (the pinned agent-runtime carries the capsule ML-DSA-65 key).
// release.yml had them (macOS and Linux); release-windows.yml did not, so with the keys unpinned
// a Windows 0.6.0+ candidate could be built and signed on the classical check alone.
// Red first: release-windows.yml ran neither gate. Plain text, no YAML dependency.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { workflowSteps } from "../component-pins.mjs";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const read = (f) => fs.readFileSync(path.join(repo, ".github", "workflows", f), "utf8");

/** { name: text } for each job under `jobs:` (a job starts at a two-space key). */
function jobs(text) {
  const body = text.slice(text.indexOf("\njobs:\n") + 7);
  const out = {};
  const marks = [...body.matchAll(/^ {2}([a-z0-9-]+):\n/gm)];
  marks.forEach((m, i) => {
    out[m[1]] = body.slice(m.index, i + 1 < marks.length ? marks[i + 1].index : body.length);
  });
  return out;
}

const VERSION_ARG = `"$(node -p 'require("./src-tauri/tauri.conf.json").version')"`;
const GATES = ["scripts/ci/pq-release-keys.mjs", "scripts/ci/capsule-pq-key.mjs"];
/** The workflows and the jobs in them that bundle a release candidate of the app. */
const CANDIDATE_JOBS = {
  "release.yml": ["release-macos-arm", "release-linux-aarch64"],
  "release-windows.yml": ["bundle"],
};
const BUNDLES = /npx tauri build/;

describe("post-quantum release gates run before every candidate bundle (PQB-14)", () => {
  for (const [file, names] of Object.entries(CANDIDATE_JOBS)) {
    const J = jobs(read(file));
    for (const name of names) {
      describe(`${file} ${name}`, () => {
        const steps = () => workflowSteps(J[name] ?? "");

        it("exists and bundles the app", () => {
          expect(J[name], `${file} job ${name}`).toBeTruthy();
          expect(steps().some((s) => BUNDLES.test(s))).toBe(true);
        });

        for (const gate of GATES) {
          it(`runs ${gate} with the app version before the first bundle step`, () => {
            const s = steps();
            const at = s.findIndex((x) => x.includes(`node ${gate} ${VERSION_ARG}`));
            const bundleAt = s.findIndex((x) => BUNDLES.test(x));
            expect(at, `${file} ${name}: no step runs ${gate}`).toBeGreaterThanOrEqual(0);
            expect(at).toBeLessThan(bundleAt);
            // Never continue-on-error: a refused gate must stop the job.
            expect(s[at]).not.toMatch(/continue-on-error:\s*true/);
          });
        }
      });
    }
  }

  it("release-windows.yml skips the gates only for a build-stage probe, never for a candidate", () => {
    const s = workflowSteps(jobs(read("release-windows.yml")).bundle);
    for (const gate of GATES) {
      const step = s.find((x) => x.includes(`node ${gate}`));
      expect(step, gate).toBeTruthy();
      const cond = /^\s*if: (.*)$/m.exec(step);
      // Either unconditional, or skipped only when this run bundles fresh source builds (a probe
      // that is never pinned or distributed; L0-WP21m).
      if (cond) expect(cond[1].trim()).toBe("env.STAGE != 'build'");
    }
  });
});
