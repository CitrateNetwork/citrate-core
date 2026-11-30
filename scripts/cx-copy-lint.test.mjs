// @vitest-environment node
//
// L0-WP12: copy and claim lint for v60 (scripts/cx-copy-lint.sh with scripts/cx-copy-strings.mjs).
// Each case builds a small repo in a temp dir and runs the lint with --root on it. The banned words
// are assembled from parts so this file never carries them whole.
import { afterEach, describe, expect, it, vi } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const lint = path.join(repo, "scripts", "cx-copy-lint.sh");
const EM = "—";
const W = {
  qa: ["dog", "food"].join(""),
  acr: ["HI", "TL"].join(""),
  pq: ["quantum", "-safe"].join(""),
  money: ["earn", "SALT", "by", "storing"].join(" "),
};

// Every case spawns the bash lint one to five times; under load that passes vitest's 5 s default
// and ejected unrelated merge-queue groups (2026-11-30), so the whole file gets 60 s per test.
vi.setConfig({ testTimeout: 60_000 });

const dirs = [];
afterEach(() => {
  for (const d of dirs.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});

function fixture(files, { pqc = false } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "copy-lint-"));
  dirs.push(root);
  const flags = { version: 1, flags: [{ id: "PQC_CLAIMS_ALLOWED", lane: "L9", where: "release/flags.json", default: pqc, signoff: "required" }] };
  const all = { "release/flags.json": JSON.stringify(flags), "src/keep.ts": "export const k = 1;\n", ...files };
  for (const [f, body] of Object.entries(all)) {
    fs.mkdirSync(path.dirname(path.join(root, f)), { recursive: true });
    fs.writeFileSync(path.join(root, f), body);
  }
  return root;
}
const run = (root, ...args) => spawnSync("bash", [lint, "--root", root, ...args], { encoding: "utf8" });
const git = (root, ...args) => spawnSync("git", ["-C", root, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], { encoding: "utf8" });

describe("L0-WP12 copy and claim lint", () => {
  it("an em-dash in a TSX string on a line the change adds fails; one in a comment or an old line passes", () => {
    const root = fixture({ "src/a.tsx": `export const A = () => <p>old ${EM} kept</p>;\n` });
    git(root, "init", "-q");
    git(root, "add", "-A");
    git(root, "commit", "-qm", "base");
    fs.appendFileSync(path.join(root, "src/a.tsx"), `// a comment ${EM} is not copy\nexport const B = () => <p>new ${EM} copy</p>;\nexport const c = "x ${EM} y";\n`);
    const r = run(root, "--base", "HEAD");
    expect(r.status).toBe(1);
    expect(r.stdout).toContain("src/a.tsx:3");
    expect(r.stdout).toContain("src/a.tsx:4");
    expect(r.stdout).not.toContain("src/a.tsx:1");
    expect(r.stdout).not.toContain("src/a.tsx:2");
  });

  it("an em-dash written as an entity or an escape on an added line fails too (#1178 review B1)", () => {
    const root = fixture({ "src/a.tsx": "export const k = 1;\n" });
    git(root, "init", "-q");
    git(root, "add", "-A");
    git(root, "commit", "-qm", "base");
    fs.appendFileSync(
      path.join(root, "src/a.tsx"),
      ["export const A = () => <p>Ready &mdash; go</p>;", "export const B = () => <p>Ready &#8212; go</p>;", 'export const c = "Ready \\u2014 go";', "export const d = `x &#x2014; y`;", ""].join("\n"),
    );
    const r = run(root, "--base", "HEAD");
    expect(r.status).toBe(1);
    for (const n of [2, 3, 4, 5]) expect(r.stdout).toContain(`src/a.tsx:${n}`);
  });

  it("module specifiers and underscore keys are not copy (#1178 review N2)", () => {
    const root = fixture({
      "src/a.ts": 'import { kem } from "./post-quantum/kem";\nexport { x } from "./human-in-the-loop";\nexport const k = { post_quantum_kem: "post_quantum_kem", human_in_the_loop: 1 };\nexport const l = () => import("./quantum-safe/lazy");\n',
    });
    expect(run(root).status).toBe(0);
  });

  it("the internal QA term and the retired human-review acronym in shipped strings fail; in a comment they pass", () => {
    expect(run(fixture({ "src/a.tsx": `export const A = () => <p>We ${W.qa} it.</p>;\n` })).status).toBe(1);
    expect(run(fixture({ "src/b.ts": `export const b = "an ${W.acr} step";\n` })).status).toBe(1);
    expect(run(fixture({ "src/c.ts": `export const c = "human-in-the-loop";\n` })).status).toBe(1);
    expect(run(fixture({ "src/d.ts": `// ${W.qa} and ${W.acr} in a comment\nexport const d = 1;\n` })).status).toBe(0);
  });

  it("a post-quantum claim in shipped copy fails while PQC_CLAIMS_ALLOWED is false, and passes once it is true", () => {
    const files = { "src/a.tsx": `export const A = () => <p>Your files are ${W.pq}.</p>;\n` };
    const off = run(fixture(files));
    expect(off.status).toBe(1);
    expect(off.stdout).toMatch(/PQC_CLAIMS_ALLOWED/);
    expect(run(fixture(files, { pqc: true })).status).toBe(0);
    expect(run(fixture({ "src/b.ts": `export const b = "post-quantum keys";\n` })).status).toBe(1);
  });

  // Owner (2026-11-30, via L7 #1242 / #1213): the honest denial "Encrypted, not post-quantum" is on
  // every screen with a classical link. That exact phrase is not a claim; any other post-quantum
  // wording in the same string still is.
  it("the exact denial 'Encrypted, not post-quantum' passes while claims are held; a claim next to it still fails", () => {
    expect(run(fixture({ "src/a.tsx": `export const A = () => <span>Encrypted, not post-quantum</span>;\n` })).status).toBe(0);
    expect(run(fixture({ "src/b.ts": `export const b = "Encrypted, not post-quantum";\n` })).status).toBe(0);
    expect(run(fixture({ "src/c.ts": `export const c = "Encrypted, not post-quantum. Upgrade to post-quantum links";\n` })).status).toBe(1);
    expect(run(fixture({ "src/d.ts": `export const d = "not post-quantum";\n` })).status).toBe(1);
    expect(run(fixture({ "src/e.ts": `export const e = "Encrypted, NOT post-quantum";\n` })).status).toBe(1);
  });

  // L7 lead (run 3): bash 3.2's ${var//pat/} is superlinear, and /bin/bash is 3.2 on the Mac that
  // runs the pre-push hook, so the denial strip must not use it on the whole tree's strings.
  // Skipped only where there is no /bin/bash to time (#1363).
  it.skipIf(!fs.existsSync("/bin/bash"))("the denial strip stays fast on a tree-sized string list under /bin/bash", () => {
    // The cost is in what follows a match, so the denial comes first (as in the real src/).
    const lines = [`export const d = "Encrypted, not post-quantum";`];
    for (let i = 0; i < 40_000; i++) lines.push(`export const s${i} = "plain copy line ${i}";`);
    const root = fixture({ "src/big.ts": lines.join("\n") + "\n" });
    const t0 = Date.now();
    const r = spawnSync("/bin/bash", [lint, "--root", root], { encoding: "utf8", timeout: 45_000 });
    expect(r.signal, "the lint was killed by the timeout").toBeNull();
    expect(r.status, r.stdout + r.stderr).toBe(0);
    expect(Date.now() - t0).toBeLessThan(45_000);
  });

  it("an unreadable flags table counts as claims not allowed (fails closed)", () => {
    const root = fixture({ "src/a.ts": `export const a = "${W.pq}";\n` });
    fs.writeFileSync(path.join(root, "release/flags.json"), "{");
    expect(run(root).status).toBe(1);
  });

  it("the money patterns still fire, and test files (not shipped) are not linted", () => {
    expect(run(fixture({ "src/a.tsx": `export const A = () => <p>You can ${W.money} files</p>;\n` })).status).toBe(1);
    expect(run(fixture({ "src/a.test.tsx": `expect(x).not.toContain("${W.money} ${W.qa} ${W.pq}");\n` })).status).toBe(0);
  });

  it("the selftest passes, and this repo's shipped copy is clean", () => {
    const self = spawnSync("bash", [lint, "--selftest"], { encoding: "utf8" });
    expect(self.stdout).toContain("SELFTEST: PASS");
    expect(self.status).toBe(0);
    const tree = spawnSync("bash", [lint], { encoding: "utf8" });
    expect(tree.stdout + tree.stderr).toContain("copy-lint OK");
    expect(tree.status).toBe(0);
  }, 60_000); // two full runs of the bash lint over src/: 5 s+ on a busy CI runner (vitest's 5 s default timed out)
});
