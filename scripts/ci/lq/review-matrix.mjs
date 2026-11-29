#!/usr/bin/env node
// created: 2026-11-28 | branch: feat/v60-lq-wp18-review-record
// author: Larry Klosowski (LQ lane, LQ-WP18; Claude Opus 5.5)
// status: active
//
// lq / review-record (LQ-WP18, planset 2026-11-07-v060 lanes/LQ_NON_REGRESSION_GUARD.md): the
// two-independent-reviewer protocol as a check. The required Trail of Bits skills are computed from
// the diff's paths (the matrix below, step 4 of the protocol), never chosen by the author, and the
// PR body's `## Review record` must show that two independent reviewers between them ran every one:
//
//   1. At least two reviewer blocks, each with reviewer:, context:, skills:, findings:, measured:.
//      Template placeholders (<...>) and text inside HTML comments do not count.
//   2. No two blocks share a context id ("reviewers not independent").
//   3. The union of the blocks' skills covers every required skill (each missing one is named).
//   4. A money, authz or state-machine path needs a mutation campaign (mutation: ... surviving N)
//      in some block, and a surviving mutant there blocks (step 5).
//
// Honest limits: the record is author-written text. The check proves the record is complete and
// self-consistent, not that the reviews happened; the reviewer agents' posted approvals and the
// owner review (step 3, CODEOWNERS) are the evidence behind it. "At least one reviewer is another
// model family" is not machine-verifiable and is not enforced here.
//
// Data sources (Rule 7): `git diff --name-only` and `--numstat` from the merge-base of --base and
// --head; the PR body, title and labels from the read-only REST API at run time (event mode), so an
// edit followed by a re-run is judged on the current body.
//
// Usage:
//   node scripts/ci/lq/review-matrix.mjs --base <ref> [--head <ref>] [--root <dir>] [--title t] [--labels a,b]
//        prints the required skills and why
//   node scripts/ci/lq/review-matrix.mjs check --base <ref> --body <file> [--root] [--title] [--labels]
//   node scripts/ci/lq/review-matrix.mjs check --from-event [--base <ref>] [--head <ref>]   (GitHub Actions)
// --head (default HEAD) is diffed, never checked out: the pull_request_target workflow passes the PR
// head it fetched into refs/lq/judged.
//   node scripts/ci/lq/review-matrix.mjs --self-test
// Exit: 0 pass, 1 refused (or unreadable input: fail closed), 2 usage.
//
// Zero dependencies: node built-ins and git.

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

class UsageError extends Error {}

// Text that came from the PR is printed with control characters replaced, so it can never start a
// line and so never forms a workflow command.
export function clean(s) {
  return String(s).replace(/[\u0000-\u001f\u007f]/g, "?");
}

function globToRegExp(glob) {
  let re = "";
  for (let i = 0; i < glob.length; ) {
    if (glob.startsWith("**/", i)) { re += "(?:.*/)?"; i += 3; continue; }
    if (glob.startsWith("**", i)) { re += ".*"; i += 2; continue; }
    const ch = glob[i++];
    if (ch === "*") re += "[^/]*";
    else re += ch.replace(/[.+?^${}()|[\]\\]/g, "\\$&");
  }
  return new RegExp(`^${re}$`, "i");
}

const TEST_FILE = [/(^|\/)tests?\//, /_tests?\.rs$/, /\.test\.[cm]?[jt]sx?$/, /\.spec\.[cm]?[jt]sx?$/, /(^|\/)fixtures\//];
export const isTestFile = (f) => TEST_FILE.some((re) => re.test(f));
const PROD_CODE = /\.(rs|ts|tsx|js|jsx|mjs|cjs|py|sh|sol)$/;

// The matrix (LQ-WP18 step 4). `paths` are globs over the changed files; `prod: true` rows ignore
// test files (a test-only change to a money path does not need a mutation campaign).
export const MATRIX = [
  { id: "every-pr", skills: ["differential-review"], always: true },
  { id: "config", skills: ["sharp-edges", "insecure-defaults"],
    paths: ["src/shell/state.ts", "src/shell/state/**", "**/tauri.conf.json", "src-tauri/capabilities/**", "src-tauri/permissions/**", "src-tauri/config/**", "**/*flags*.json", "**/*flags*.ts", "**/*feature_flags*", "**/.gitattributes"] },
  { id: "dependency", skills: ["supply-chain-risk-auditor"],
    paths: ["**/Cargo.toml", "**/Cargo.lock", "**/package.json", "**/package-lock.json", "**/npm-shrinkwrap.json", "release/components.json", "src-tauri/runtime-deps.sha256", "**/requirements*.txt", "**/.cargo/config*"] },
  { id: "workflow", skills: ["agentic-actions-auditor"], paths: [".github/workflows/**", ".github/actions/**"] },
  { id: "crypto", skills: ["constant-time-analysis", "zeroize-audit"],
    paths: ["kit/src/custody*", "kit/src/custody*/**", "**/*custody*", "**/*wallet_key*", "**/sign.rs", "**/signer*", "**/secret.rs", "**/secret_*.rs", "**/siwe*", "**/eip712*", "**/*keychain*", "**/*mls*", "**/*pqc*", "**/updater*sign*", "**/*signing*", "**/*crypto*"], prod: true },
  { id: "contracts", skills: ["entry-point-analyzer", "building-secure-contracts", "spec-to-code-compliance"], paths: ["contracts/**", "**/*.sol"] },
  { id: "money-authz-state", skills: ["property-based-testing", "mutation-testing"], mutation: true,
    paths: ["kit/src/ceremony*", "kit/src/ceremony*/**", "kit/src/custody*", "kit/src/custody*/**", "**/*custody*", "**/*ceremony*", "**/*wallet*", "**/*transfer*", "**/*reward*", "**/*price*", "**/*payout*", "**/*moneypath*", "**/*grant*", "**/*approval*", "**/*_gate.rs", "**/*Gate.ts", "**/*Gate.tsx", "**/*authz*", "**/*entitlement*", "**/*budget*", "**/*state_machine*", "**/*parser*", "**/*parse.rs"], prod: true },
  { id: "production-code", skills: ["semgrep", "codeql"], prodCode: true },
  { id: "protocol", skills: ["spec-to-code-compliance"], paths: ["**/*acp*", "**/*mcp*", "**/*oauth*", "**/*cimd*", "**/*hic*"], prod: true },
  { id: "large-surface", skills: ["audit-context-building"], minLines: 1000 },
  { id: "finding-fixed", skills: ["variant-analysis"], fix: true },
  { id: "units", skills: ["dimensional-analysis"],
    paths: ["release/budgets.json", "release/perf-budgets.json", "**/*budget*", "**/*gas*", "**/*fee*", "**/*quota*", "**/*_limit*"], prod: true },
];
const COMPILED = MATRIX.map((r) => ({ ...r, res: (r.paths || []).map(globToRegExp) }));
const FIX_TITLE = /^fix(\([^)]*\))?!?:/i;

// Which rows fire, with the files that fired each. opts: { title, labels, changedLines }.
export function requiredRows(files, opts = {}) {
  const out = [];
  for (const r of COMPILED) {
    let hits = [];
    if (r.always) hits = ["(every PR)"];
    else if (r.prodCode) hits = files.filter((f) => PROD_CODE.test(f) && !isTestFile(f) && !f.startsWith(".github/"));
    else if (r.minLines) hits = (opts.changedLines || 0) >= r.minLines ? [`${opts.changedLines} changed lines`] : [];
    else if (r.fix) hits = FIX_TITLE.test(opts.title || "") || (opts.labels || []).includes("finding-fix") ? ["fix title or finding-fix label"] : [];
    else hits = files.filter((f) => (!r.prod || !isTestFile(f)) && r.res.some((re) => re.test(f)));
    if (hits.length) out.push({ row: r, hits });
  }
  return out;
}

export function requiredSkills(files, opts = {}) {
  const seen = new Map();
  for (const { row, hits } of requiredRows(files, opts)) {
    for (const s of row.skills) if (!seen.has(s)) seen.set(s, { skill: s, why: `${row.id}: ${hits.slice(0, 3).join(", ")}${hits.length > 3 ? ", ..." : ""}` });
  }
  return [...seen.values()];
}

// D-1 categories (owner merge policy 2026-11-28): crypto, signing, money/payout, secret-key or
// chain-consensus changes still get ONE independent agent review before merge. In advisory mode the
// check only WARNS when a diff hits one; it never decides the merge.
const CONSENSUS_PATHS = ["release/network-cut.json", "release/chain-touch.json", "release/components.json", "release/consensus-reviewers.json", "src-tauri/src/node.rs", "src-tauri/src/node_genesis.rs", "src-tauri/src/network_profile.rs", "src-tauri/config/member-node.toml", "src-tauri/network/profiles.json", "src-tauri/runtime-deps.sha256", "scripts/build-sidecar.sh", "scripts/ci/consensus-fingerprint.py"];
export function d1Categories(files) {
  const out = [];
  const rows = requiredRows(files);
  const hit = (id) => rows.find(({ row }) => row.id === id)?.hits || [];
  const crypto = hit("crypto");
  if (crypto.length) out.push({ category: "crypto/signing/secret-key", files: crypto });
  const money = hit("money-authz-state");
  if (money.length) out.push({ category: "money/payout/authz", files: money });
  const consensus = files.filter((f) => CONSENSUS_PATHS.some((g) => globToRegExp(g).test(f)));
  if (consensus.length) out.push({ category: "chain-consensus", files: consensus });
  return out;
}

// "static-analysis:codeql", "trailofbits/Sharp-Edges " -> "codeql", "sharp-edges".
// A plugin-scoped skill also counts for its plugin: "building-secure-contracts:solana-vulnerability-scanner"
// satisfies the matrix's "building-secure-contracts" (the plugin has no skill of that bare name).
export function skillNames(s) {
  const parts = String(s).trim().replace(/^[`*_]+|[`*_]+$/g, "").split(/[:/]/).map((x) => x.trim().toLowerCase());
  return parts.length > 1 ? [normalizeSkill(s), parts[0]] : [normalizeSkill(s)];
}

export function normalizeSkill(s) {
  return String(s).trim().replace(/^[`*_]+|[`*_]+$/g, "").split(/[:/]/).pop().trim().toLowerCase();
}

const PLACEHOLDER = /^(<[^>]*>|tbd|todo|n\/a|none|-|\.\.\.)?$/i;
const KEYS = ["reviewer", "context", "model", "skills", "findings", "measured", "mutation"];

// The `## Review record` section of a PR body, as blocks of fields. A block starts at reviewer:.
export function parseReviewRecord(body) {
  const text = String(body || "").replace(/\r\n?/g, "\n").replace(/<!--[\s\S]*?(-->|$)/g, "");
  // Fenced code is never part of the record (a template quoted in the body, or blocks a reader would
  // see as code): its lines are blanked before the section is found or read.
  let fence = null;
  const lines = text.split("\n").map((l) => {
    const f = /^\s{0,3}(`{3,}|~{3,})/.exec(l);
    if (fence) {
      if (f && f[1][0] === fence[0] && f[1].length >= fence.length) fence = null;
      return "";
    }
    if (f) { fence = f[1]; return ""; }
    return l;
  });
  const start = lines.findIndex((l) => /^#{2,3}\s+review record\s*$/i.test(l.trim()));
  if (start < 0) return { found: false, blocks: [] };
  const blocks = [];
  let cur = null, lastKey = null;
  for (let i = start + 1; i < lines.length; i++) {
    const raw = lines[i];
    if (/^#{1,2}\s/.test(raw.trim()) && !/^###/.test(raw.trim())) break;
    const l = raw.replace(/^\s*(?:>\s*)?(?:[-*+]\s+)?/, "").replace(/\*\*/g, "").replace(/`/g, "");
    const m = /^([A-Za-z]+)\s*:\s*(.*)$/.exec(l.trim());
    const key = m && KEYS.includes(m[1].toLowerCase()) ? m[1].toLowerCase() : null;
    if (key) {
      if (key === "reviewer") { cur = { skills: [] }; blocks.push(cur); }
      if (!cur) continue;
      lastKey = key;
      const v = m[2].trim();
      if (key === "skills") cur.skills.push(...v.split(",").flatMap(skillNames).filter((s) => s && !PLACEHOLDER.test(s)));
      else cur[key] = PLACEHOLDER.test(v) ? "" : v;
    } else if (cur && lastKey === "skills" && /^\s+[-*+]\s+\S/.test(raw)) {
      for (const s of skillNames(raw.replace(/^\s+[-*+]\s+/, ""))) if (s && !PLACEHOLDER.test(s)) cur.skills.push(s);
    } else if (cur && lastKey && lastKey !== "skills" && /^\s+\S/.test(raw) && cur[lastKey]) {
      cur[lastKey] += ` ${raw.trim()}`;
    } else if (raw.trim() === "") {
      lastKey = null;
    }
  }
  return { found: true, blocks };
}

// The rules. input: { files, body, title, labels, changedLines }.
export function evaluate({ files, body, title = "", labels = [], changedLines = 0 }) {
  const errors = [];
  const rows = requiredRows(files, { title, labels, changedLines });
  const required = requiredSkills(files, { title, labels, changedLines });
  const rec = parseReviewRecord(body);
  if (!rec.found) {
    errors.push("the PR body has no `## Review record` section (one block per reviewer: reviewer:, context:, skills:, findings:, measured:)");
    return { ok: false, errors, required, blocks: [] };
  }
  const blocks = rec.blocks.filter((b) => b.reviewer);
  if (blocks.length < 2) errors.push(`two independent reviewers are required; the review record has ${blocks.length} reviewer block(s)`);
  blocks.forEach((b, i) => {
    const who = `reviewer ${i + 1} (${clean(b.reviewer).slice(0, 60)})`;
    for (const k of ["context", "findings", "measured"]) if (!b[k]) errors.push(`${who}: ${k}: is missing or a placeholder`);
    if (!b.skills.length) errors.push(`${who}: skills: lists no skill`);
  });
  const ctx = new Map();
  for (const b of blocks) {
    if (!b.context) continue;
    const k = b.context.normalize("NFKC").replace(/\p{Cf}/gu, "").replace(/\s+/g, " ").trim().toLowerCase();
    if (ctx.has(k)) errors.push(`reviewers not independent: two review blocks carry the same context id '${clean(b.context).slice(0, 80)}'`);
    ctx.set(k, b);
  }
  const ran = new Set(blocks.flatMap((b) => b.skills));
  for (const r of required) if (!ran.has(r.skill)) errors.push(`missing skill ${r.skill} (required by ${clean(r.why)}): no review record lists it`);
  if (rows.some(({ row }) => row.mutation)) {
    const campaigns = blocks.map((b) => b.mutation).filter(Boolean);
    if (!campaigns.length) errors.push("money, authz or state-machine path changed: the review record needs a mutation campaign (mutation: generated N, killed N, surviving N, and why)");
    for (const c of campaigns) {
      const counts = (word) => [...c.matchAll(new RegExp(`${word}\\w*\\s*[:=]?\\s*(\\d+)`, "gi"))].map((m) => Number(m[1]));
      const [gen, kill, surv] = [counts("generat"), counts("kill"), counts("surviv")];
      if (gen.length !== 1 || kill.length !== 1 || surv.length !== 1) errors.push(`mutation campaign must state generated N, killed N and surviving N once each: '${clean(c).slice(0, 120)}'`);
      else if (gen[0] !== kill[0] + surv[0]) errors.push(`mutation campaign counts do not add up (generated ${gen[0]} != killed ${kill[0]} + surviving ${surv[0]})`);
      else if (gen[0] === 0) errors.push("mutation campaign generated no mutants");
      if (surv.some((n) => n > 0)) errors.push(`mutation campaign has ${Math.max(...surv)} surviving mutant(s) on a money, authz or state-machine path: kill them before merge`);
    }
  }
  return { ok: errors.length === 0, errors, required, blocks };
}

// ---- git --------------------------------------------------------------------------------------

function gitIn(root) {
  return (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], maxBuffer: 64 << 20 });
}

export function diffOf(root, base, head = "HEAD") {
  const git = gitIn(root);
  let mb;
  try { mb = git("merge-base", base, head).trim(); } catch { throw new UsageError(`no merge-base for '${clean(base)}' and '${clean(head)}'`); }
  const files = git("diff", "--name-only", "-z", "--no-renames", mb, head).split("\0").filter(Boolean);
  let changedLines = 0;
  for (const l of git("diff", "--numstat", "--no-renames", mb, head).split("\n")) {
    const [a, d] = l.split("\t");
    if (/^\d+$/.test(a)) changedLines += Number(a);
    if (/^\d+$/.test(d)) changedLines += Number(d);
    // '-' is a binary file or a -diff attribute (which a PR's own .gitattributes can set): its size
    // is unknown, so it counts as a large surface (fail closed).
    if (a === "-" || d === "-") changedLines += 1000;
  }
  return { mergeBase: mb, files, changedLines };
}

// ---- GitHub (event mode) ---------------------------------------------------------------------

// The PR number, the base to diff against and the head sha the event names. pull_request_target
// (LQ-WP19 part 2) is judged by the default branch's workflow and script; its diff base is the
// trusted checkout the workflow passes as --base, and the head must be the commit it fetched.
export function eventInputs(name, ev) {
  if (name === "pull_request" || name === "pull_request_target") return { number: ev.pull_request?.number, base: ev.pull_request?.base?.sha, headSha: ev.pull_request?.head?.sha };
  if (name === "merge_group") {
    const m = /\/pr-(\d+)-[0-9a-f]+$/.exec(ev.merge_group?.head_ref || "");
    if (!m) throw new Error("merge_group head_ref names no PR (fail closed)");
    return { number: Number(m[1]), base: "HEAD^1", headSha: ev.merge_group?.head_sha }; // the group commit's parent: main plus the entries ahead
  }
  throw new UsageError(`unsupported event '${clean(name)}'`);
}

async function eventContext(env) {
  const name = env.GITHUB_EVENT_NAME;
  if (!env.GITHUB_EVENT_PATH) throw new UsageError("--from-event needs GITHUB_EVENT_PATH");
  const ev = JSON.parse(fs.readFileSync(env.GITHUB_EVENT_PATH, "utf8"));
  const token = env.GH_TOKEN || env.GITHUB_TOKEN;
  const apiUrl = (env.GITHUB_API_URL || "https://api.github.com").replace(/\/$/, "");
  const repo = env.GITHUB_REPOSITORY || "";
  if (!token) throw new Error("no GH_TOKEN for the read-only GitHub API (fail closed)");
  if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) throw new Error("GITHUB_REPOSITORY is not owner/name");
  const { number, base, headSha } = eventInputs(name, ev);
  if (!Number.isInteger(number)) throw new Error("event has no pull request (fail closed)");
  // The body is read at run time, not from the event payload, so a re-run sees the current record.
  const r = await fetch(`${apiUrl}/repos/${repo}/pulls/${number}`, { headers: { Authorization: `Bearer ${token}`, Accept: "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28" } });
  if (!r.ok) throw new Error(`GitHub API ${r.status} reading the pull request (fail closed)`);
  const pr = await r.json();
  return { number, base, headSha: pr.head?.sha || headSha, body: pr.body || "", title: pr.title || "", labels: (pr.labels || []).map((l) => l.name) };
}

// ---- self-test -------------------------------------------------------------------------------

export function selfTest() {
  const failures = [], lines = [];
  const want = (label, cond) => (cond ? lines : failures).push(label);
  const has = (files, skill, opts) => requiredSkills(files, opts).some((r) => r.skill === skill);
  want("workflow -> agentic-actions-auditor", has([".github/workflows/ci.yml"], "agentic-actions-auditor"));
  want("README -> differential-review only", requiredSkills(["README.md"]).length === 1);
  want("test file is not production code", !has(["src/a.test.ts"], "semgrep"));
  want("money path -> mutation-testing", has(["kit/src/ceremony.rs"], "mutation-testing"));
  const rec = "## Review record\nreviewer: a\ncontext: x\nskills: differential-review\nfindings: 0\nmeasured: m\n\nreviewer: b\ncontext: X\nskills: differential-review\nfindings: 0\nmeasured: m\n";
  want("same context id refused", evaluate({ files: ["README.md"], body: rec }).errors.some((e) => /not independent/.test(e)));
  want("distinct contexts pass", evaluate({ files: ["README.md"], body: rec.replace("context: X", "context: y") }).ok);
  want("control characters cleaned", clean("a\u001b::b") === "a?::b");
  return { failures, lines };
}

// ---- CLI -------------------------------------------------------------------------------------

function parseArgs(argv) {
  const o = { labels: [] };
  const flags = new Set(["--base", "--head", "--root", "--body", "--title", "--labels"]);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--from-event") { o.fromEvent = true; continue; }
    if (a === "--advisory") { o.advisory = true; continue; }
    if (!flags.has(a)) throw new UsageError(`unknown argument '${clean(a)}'`);
    const v = argv[++i];
    if (v === undefined) throw new UsageError(`${a} needs a value`);
    o[a.slice(2)] = v;
  }
  if (typeof o.labels === "string") o.labels = o.labels.split(",").map((s) => s.trim()).filter(Boolean);
  return o;
}

// Advisory mode (owner 2026-11-28: required reviews removed; the merge queue must never wait on a
// review record). Findings become a notice, D-1 categories a warning annotation, both also in the
// step summary and as outputs (record=complete|incomplete, d1=<categories>). Always exits 0.
export function advisoryLines(r, d1) {
  const lines = [];
  if (r.ok) lines.push("::notice title=lq / review-record (advisory)::review record complete");
  else lines.push(`::notice title=lq / review-record (advisory)::${r.errors.length} gap(s) in the review record: ${r.errors.map(clean).join(" | ").slice(0, 900)}`);
  for (const c of d1) lines.push(`::warning title=D-1 ${c.category}::this change touches ${c.category} paths (${c.files.slice(0, 5).map(clean).join(", ")}${c.files.length > 5 ? ", ..." : ""}): one independent agent review before merge`);
  return lines;
}

function advisoryReport(r, d1, env) {
  for (const l of advisoryLines(r, d1)) console.log(l);
  const summary = ["### lq / review-record (advisory)", "", r.ok ? "Review record complete." : `Review record gaps (advisory, not blocking):\n${r.errors.map((e) => `- ${clean(e)}`).join("\n")}`, "", d1.length ? `**D-1 categories:** ${d1.map((c) => c.category).join(", ")} (one independent agent review before merge)` : "No D-1 category paths.", ""].join("\n");
  try { if (env.GITHUB_STEP_SUMMARY) fs.appendFileSync(env.GITHUB_STEP_SUMMARY, `${summary}\n`); } catch { /* advisory: never fail */ }
  try { if (env.GITHUB_OUTPUT) fs.appendFileSync(env.GITHUB_OUTPUT, `record=${r.ok ? "complete" : "incomplete"}\nd1=${d1.map((c) => c.category).join(",")}\n`); } catch { /* advisory: never fail */ }
  console.log(r.ok ? "PASS (advisory)" : "ADVISORY: review record incomplete (not blocking)");
  return 0;
}

async function main(argv) {
  if (argv[0] === "--self-test") {
    const r = selfTest();
    for (const l of r.lines) console.log(`  ok: ${l}`);
    for (const l of r.failures) console.log(`  SELFTEST FAIL: ${l}`);
    console.log(r.failures.length ? "SELFTEST: FAIL" : "SELFTEST: PASS");
    return r.failures.length ? 1 : 0;
  }
  const isCheck = argv[0] === "check";
  const o = parseArgs(isCheck ? argv.slice(1) : argv);
  const root = o.root || process.cwd();
  let body = null, title = o.title || "", labels = o.labels, base = o.base, pr = null, evHead = null;
  if (o.fromEvent) {
    const ev = await eventContext(process.env);
    ({ body, title, labels } = ev);
    base = o.base || ev.base;
    pr = ev.number;
    evHead = ev.headSha || null;
  } else if (o.body) body = fs.readFileSync(o.body, "utf8");
  if (!base) throw new UsageError("usage: review-matrix.mjs --base <ref> | check --base <ref> --body <file> | check --from-event | --self-test");
  const d = diffOf(root, base, o.head || "HEAD");
  // The judged commit must be the PR head now; a newer push has its own run (fail closed).
  if (evHead && o.head && gitIn(root)("rev-parse", "--verify", `${o.head}^{commit}`).trim() !== evHead) throw new Error(`the PR head is now ${clean(evHead).slice(0, 12)}, not the judged commit; the newer event re-runs`);
  const required = requiredSkills(d.files, { title, labels, changedLines: d.changedLines });
  console.log(`lq / review-record: ${pr ? `PR #${pr} ` : ""}merge-base ${d.mergeBase.slice(0, 12)}; ${d.files.length} changed file(s), ${d.changedLines} line(s)`);
  console.log("required skills:");
  for (const r of required) console.log(`  - ${r.skill}  (${clean(r.why)})`);
  if (!isCheck) return 0;
  if (body === null) throw new UsageError("check needs --body <file> or --from-event");
  const r = evaluate({ files: d.files, body, title, labels, changedLines: d.changedLines });
  for (const [i, b] of r.blocks.entries()) console.log(`  record ${i + 1}: reviewer ${clean(b.reviewer || "?").slice(0, 60)}, context ${clean(b.context || "?").slice(0, 60)}, skills [${b.skills.map(clean).join(", ")}]`);
  if (o.advisory) return advisoryReport(r, d1Categories(d.files), process.env);
  if (r.ok) { console.log("PASS"); return 0; }
  console.log("REFUSED:");
  for (const e of r.errors) console.log(`  - ${clean(e)}`);
  return 1;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).then((code) => process.exit(code), (e) => {
    if (process.argv.includes("--advisory")) { console.log(`::notice title=lq / review-record (advisory)::could not evaluate the record: ${clean(e.message).slice(0, 300)}`); process.exit(0); }
    if (e instanceof UsageError) { console.error(`review-matrix: ${clean(e.message)}`); process.exit(2); }
    console.error(`review-matrix: REFUSED (fail closed): ${clean(e.message)}`);
    process.exit(1);
  });
}
