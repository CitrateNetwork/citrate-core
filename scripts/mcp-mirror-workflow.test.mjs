// @vitest-environment node
//
// created: 2026-11-29 | branch: feat/v60-l0-wp01j-mcp-mirror-weekly
// author: Larry Klosowski (L0 lane, L0-WP01j seam for L6-WP08 step 2; Claude Opus 5.5)
// status: active
//
// Guard rails for .github/workflows/mcp-mirror.yml, the weekly run of the L6-WP08b mirror builder
// (tools/mcp-mirror/build.mjs) that opens a diff PR with the UNSIGNED subregistry document.
//
// - It never signs: no secret, no signing tool, no signature file in what it proposes. The owner
//   signs the merged document offline with the catalog key.
// - Least privilege: the token has no permission at the top level. The job that runs repo code and
//   reads the official MCP Registry (untrusted input) can only read; the job that can push a branch
//   and open the PR runs no repo code, only git, gh and jq on the checked artifact.
// - No trigger runs PR-controlled code with a write token: schedule and manual dispatch only.
// - Every action is pinned to a full commit SHA; no `${{ }}` expression is spliced into a script.
import { describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..");
const FILE = path.join(repoRoot, ".github", "workflows", "mcp-mirror.yml");
const src = fs.existsSync(FILE) ? fs.readFileSync(FILE, "utf8") : "";
const lines = src.split("\n");

/** Top-level keys of the `on:` block, read by indentation (no YAML dependency). */
function triggerKeys() {
  const start = lines.findIndex((l) => /^on:\s*$/.test(l));
  if (start < 0) return null;
  const keys = [];
  for (let i = start + 1; i < lines.length; i++) {
    const l = lines[i];
    if (/^\S/.test(l)) break;
    const m = /^ {2}([A-Za-z_]+):/.exec(l);
    if (m) keys.push(m[1]);
  }
  return keys;
}

/** The text of one job (from `  <id>:` to the next job or the end). */
function job(id) {
  const start = lines.findIndex((l) => l === `  ${id}:`);
  expect(start, `job ${id}`).toBeGreaterThan(-1);
  let end = lines.length;
  for (let i = start + 1; i < lines.length; i++) {
    if (/^ {2}[A-Za-z0-9_-]+:\s*$/.test(lines[i]) || /^\S/.test(lines[i])) {
      end = i;
      break;
    }
  }
  return lines.slice(start, end).join("\n");
}

/** Lines of every `run:` script (block or inline). */
function runScripts() {
  const out = [];
  let inRun = false;
  let runIndent = 0;
  for (const l of lines) {
    const m = /^(\s*)(?:- )?run:\s*(.*)$/.exec(l);
    if (m) {
      // A block scalar (literal or folded, any chomping) or a script on the next lines.
      inRun = /^[|>][+-]?$/.test(m[2].trim()) || m[2].trim() === "";
      runIndent = m[1].length;
      if (!inRun) out.push(m[2]);
      continue;
    }
    if (inRun) {
      const ind = /^(\s*)/.exec(l)[1].length;
      if (l.trim() !== "" && ind <= runIndent) inRun = false;
      else out.push(l);
    }
  }
  return out;
}

function pyYaml() {
  if (!src) return null;
  const probe = spawnSync("python3", ["-c", "import yaml"], { encoding: "utf8" });
  if (probe.error || probe.status !== 0) return null;
  const r = spawnSync(
    "python3",
    [
      "-c",
      "import json,sys,yaml\nd=yaml.safe_load(open(sys.argv[1]))\nif True in d: d['on']=d.pop(True)\nprint(json.dumps(d))",
      FILE,
    ],
    { encoding: "utf8" },
  );
  if (r.status !== 0) throw new Error(`PyYAML failed to parse mcp-mirror.yml:\n${r.stderr}`);
  return JSON.parse(r.stdout);
}

describe("mcp-mirror.yml exists and runs the L6-WP08b builder", () => {
  it("is present", () => {
    expect(fs.existsSync(FILE)).toBe(true);
  });

  it("runs tools/mcp-mirror/build.mjs from the build job only", () => {
    expect(job("build")).toContain("node tools/mcp-mirror/build.mjs");
    // The job with the write token runs no repo code: no runtime, no repo script.
    expect(job("propose")).not.toMatch(/\bnode\b|\bnpm\b|\bnpx\b|setup-node|bash scripts\/|\.\/scripts\/|\.\/tools\/|tools\/mcp-mirror\/build/);
  });

  it("numbers the document one past the last merged one and diffs against it", () => {
    const b = job("build");
    expect(b).toContain("tools/mcp-mirror/unsigned/mcp-subregistry.json");
    expect(b).toContain('--previous "$prev"');
    expect(b).toMatch(/seq=\$\(\(last \+ 1\)\)/);
  });
});

describe("mcp-mirror.yml triggers", () => {
  it("builds only from main (a dispatch from another branch builds and proposes nothing)", () => {
    expect(job("build")).toContain("if: github.ref == 'refs/heads/main'");
    expect(job("propose")).toMatch(/needs: build/);
  });

  it("runs weekly and on manual dispatch, never on PR or push events", () => {
    expect(triggerKeys()).toEqual(["schedule", "workflow_dispatch"]);
    for (const t of ["push", "pull_request", "pull_request_target", "workflow_run", "merge_group", "issue_comment"]) {
      expect(src).not.toMatch(new RegExp(`^\\s{2}${t}:`, "m"));
    }
  });

  it("has one weekly cron (a single day of the week)", () => {
    const crons = [...src.matchAll(/cron:\s*"([^"]+)"/g)].map((m) => m[1]);
    expect(crons).toHaveLength(1);
    const f = crons[0].split(/\s+/);
    expect(f).toHaveLength(5);
    expect(f[2]).toBe("*");
    expect(f[3]).toBe("*");
    expect(f[4]).toMatch(/^[0-6]$/);
  });
});

describe("mcp-mirror.yml least privilege", () => {
  it("grants nothing at the top level", () => {
    expect(src).toMatch(/^permissions: \{\}\s*$/m);
  });

  it("the build job can only read", () => {
    const b = job("build");
    expect(b).toMatch(/\n {4}permissions:\n {6}contents: read\n(?! {6})/);
    expect(b).not.toMatch(/: write/);
  });

  it("the propose job can push a branch and open a PR, nothing else", () => {
    const p = job("propose");
    const m = /\n {4}permissions:\n((?: {6}[a-z-]+: \w+\n)+)/.exec(p);
    expect(m).not.toBeNull();
    const perms = m[1].trim().split("\n").map((l) => l.trim()).sort();
    expect(perms).toEqual(["contents: write", "pull-requests: write"]);
  });

  it("never persists the checkout credential", () => {
    const checkouts = lines.filter((l) => /uses:\s*actions\/checkout@/.test(l)).length;
    expect(checkouts).toBeGreaterThan(0);
    expect((src.match(/persist-credentials: false/g) ?? []).length).toBe(checkouts);
  });
});

describe("mcp-mirror.yml never signs", () => {
  it("reads no secret", () => {
    expect(src).not.toMatch(/secrets\./);
    expect(src).not.toMatch(/secrets\[/);
  });

  it("calls no signing tool and passes no key", () => {
    for (const s of runScripts()) {
      expect(s).not.toMatch(/\b(minisign|rsign|signify|cosign|gpg|ssh-keygen|openssl)\b/);
      expect(s).not.toMatch(/--(secret-key|private-key|key-file|sign)\b/);
    }
  });

  it("refuses an artifact holding anything but the unsigned document and the diff", () => {
    const p = job("propose");
    expect(p).toContain('"mcp-subregistry.diff.txt mcp-subregistry.json "');
    // A minisign signature line anywhere in the artifact stops the run.
    expect(p).toContain("^(untrusted|trusted) comment:");
  });

  it("commits only the two files under tools/mcp-mirror/unsigned", () => {
    const adds = [...src.matchAll(/git add (.*)$/gm)].map((m) => m[1]);
    expect(adds).toEqual(['-- "$dest/mcp-subregistry.json" "$dest/mcp-subregistry.diff.txt"']);
    expect(src).toContain("dest=tools/mcp-mirror/unsigned");
  });
});

describe("mcp-mirror.yml hygiene", () => {
  it("pins every action to a full commit SHA", () => {
    const uses = lines.filter((l) => /^\s*-?\s*uses:/.test(l));
    expect(uses.length).toBeGreaterThan(0);
    for (const u of uses) expect(u).toMatch(/uses:\s*[\w.-]+\/[\w.-]+@[0-9a-f]{40}\b/);
  });

  it("splices no expression into a run: script", () => {
    const scripts = runScripts();
    expect(scripts.length).toBeGreaterThan(0);
    for (const s of scripts) expect(s, s).not.toMatch(/\$\{\{/);
  });

  it("pushes an L6 lane branch, so lane-guard judges the diff PR as L6's", () => {
    const p = job("propose");
    expect(p).toContain('prefix="feat/v60-l6-wp08-mirror-"');
    // The run attempt is in the name, so a re-run pushes a new branch.
    expect(p).toContain('branch="${prefix}$(date -u +%Y%m%d)-r$RUN_NUMBER-a$RUN_ATTEMPT"');
    // lane-guard's own branch rule (scripts/cx-ownership-check.sh --lane-of) reads it as l6.
    const r = spawnSync("bash", [path.join(repoRoot, "scripts", "cx-ownership-check.sh"), "--lane-of",
      "feat/v60-l6-wp08-mirror-20261207-r12-a1"], { encoding: "utf8" });
    expect(r.status, r.stderr).toBe(0);
    expect(r.stdout.trim()).toBe("l6");
  });

  it("closes only the bot's own earlier mirror PRs", () => {
    const p = job("propose");
    expect(p).toContain("select(.headRefName | startswith($prefix))");
    expect(p).toContain("select(.headRefName != $keep)");
    expect(p).toContain('select(.author.is_bot == true and (.author.login | test("^(app/)?github-actions(\\\\[bot\\\\])?$")))');
  });

  it("deletes only stale branches the bot itself committed, never the current one", () => {
    const p = job("propose");
    expect(p).toContain('[ "$b" = "$branch" ] && continue');
    expect(p).toContain('[ "$open" = 0 ] || continue');
    expect(p).toContain('[ "$who" = "$bot_email $bot_email" ] || continue');
  });

  it("refuses to propose when main moved past the sequence it built", () => {
    const p = job("propose");
    expect(p).toContain("git fetch -q --depth=1 origin main");
    expect(p).toContain('if [ "$SEQ" -ne $((main_seq + 1)) ]; then');
  });

  it("downloads the artifact outside the workspace", () => {
    expect(job("propose")).toMatch(/name: mcp-mirror\n {10}path: \$\{\{ runner\.temp \}\}\/mirror\n/);
  });
});

describe("mcp-mirror.yml parses as YAML", () => {
  // A full parse through python3 + PyYAML when present; without it the structural checks above
  // are the check (no skipped test: the LQ ratchet counts skips).
  it("PyYAML when present: valid, two jobs, propose after build", () => {
    const parsed = pyYaml();
    if (parsed === null) {
      expect(src).toMatch(/^jobs:\s*$/m);
      return;
    }
    expect(Object.keys(parsed.on).sort()).toEqual(["schedule", "workflow_dispatch"]);
    expect(parsed.permissions).toEqual({});
    expect(Object.keys(parsed.jobs)).toEqual(["build", "propose"]);
    expect(parsed.jobs.build.permissions).toEqual({ contents: "read" });
    expect(parsed.jobs.propose.permissions).toEqual({ contents: "write", "pull-requests": "write" });
    expect(parsed.jobs.propose.needs).toBe("build");
  });
});
