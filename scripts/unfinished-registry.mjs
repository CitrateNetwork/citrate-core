#!/usr/bin/env node
// L0-WP16 (AR-E12, F-17, D14): the registry of every stated-unfinished spot in shipped copy.
//
//   node scripts/unfinished-registry.mjs check     the tree and .agentile/v60/unfinished.json agree
//   node scripts/unfinished-registry.mjs release   G-REL: fails listing every open "unfinished" row
//
// A hit is a shipped string (scripts/cx-copy-strings.mjs: string literals, template parts and JSX
// text of src/**/*.ts(x) minus tests) matching PATTERN. check fails when:
//   - a hit is not covered by a row (same file, and the string contains one of the row's match
//     texts, case-insensitive): a new "not available yet" needs an E12 row with a lane and a card;
//   - a row's match text is in no shipped string of its file: a fixed item takes its row with it;
//   - a network-gated row has no gate (what it waits for) or no gate_test, an existing test file
//     that holds one of its match texts (the honest-state test; removing the honest string before
//     the data source exists is a Rule 1 violation);
//   - more rows are open with category "unfinished" than max_open (lowered as items close, never
//     raised: Rule 2's ratchet for E12), or a row's id, lane, card, category or status is malformed.
// The board README's 2026-11-26 audit table stays canonical (Rule 9); this file is the code-side
// check. An E12 card closes only with the feature working against its data source, never by
// rewording the string (lane spec L0-WP16 risks). Exit 0 ok, 1 defects or blockers, 2 usage.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { shipped, stringsOf } from "./cx-copy-strings.mjs";

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
export const REGISTRY = ".agentile/v60/unfinished.json";
export const PATTERN = /not available yet|coming soon|isn['’]t available yet|not live yet/i;
const CATEGORIES = new Set(["unfinished", "network-gated", "sign-off-gated", "honest-state", "framework", "orphan", "false-claim"]);
const STATUS = new Set(["open", "closed"]);
const LANE = /^L[0-9]$/;
const CARD = /^AR-(L[0-9]-WP[0-9]{2}[a-z]?|E12\/U[0-9]+)$/;

function walk(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const e of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) e.name !== "node_modules" && walk(p, out);
    else if (shipped(p)) out.push(p);
  }
  return out;
}

/** Map<repo-relative file, [{line, text}]> of the shipped strings under src/. */
function shippedStrings(root) {
  const out = new Map();
  for (const abs of walk(path.join(root, "src"))) out.set(path.relative(root, abs).split(path.sep).join("/"), stringsOf(abs, fs.readFileSync(abs, "utf8")));
  return out;
}

const has = (text, m) => text.toLowerCase().includes(m.toLowerCase());

export function checkRegistry(reg, root = REPO) {
  const errs = [];
  const rows = Array.isArray(reg?.rows) ? reg.rows : [];
  if (!Number.isInteger(reg?.max_open) || reg.max_open < 0) errs.push(`${REGISTRY}: max_open must be a non-negative integer`);
  const strings = shippedStrings(root);
  const ids = new Set();
  for (const r of rows) {
    const id = r?.id ?? "?";
    if (!/^U[0-9]+$/.test(id) || ids.has(id)) errs.push(`${id}: id must be U<n> and unique`);
    ids.add(id);
    if (!LANE.test(r.lane ?? "")) errs.push(`${id}: lane must be L0..L9`);
    if (!CARD.test(r.card ?? "")) errs.push(`${id}: card must be AR-L<N>-WP<NN> or AR-E12/U<n>`);
    if (!CATEGORIES.has(r.category)) errs.push(`${id}: category must be one of ${[...CATEGORIES].join(", ")}`);
    if (!STATUS.has(r.status)) errs.push(`${id}: status must be open or closed`);
    const match = Array.isArray(r.match) ? r.match.filter((m) => typeof m === "string" && m.trim()) : [];
    if (!match.length) errs.push(`${id}: match must list the text(s) of its string`);
    const file = strings.get(r.file);
    for (const m of match) if (!(file ?? []).some((s) => has(s.text, m))) errs.push(`${id}: no shipped string in ${r.file} contains "${m}"`);
    if (r.category === "network-gated") {
      if (!r.gate || !r.gate_test) errs.push(`${id}: network-gated row needs gate (what it waits for) and gate_test (its honest-state test)`);
      else if (!fs.existsSync(path.join(root, r.gate_test))) errs.push(`${id}: gate_test ${r.gate_test} does not exist`);
      else if (!match.some((m) => has(fs.readFileSync(path.join(root, r.gate_test), "utf8"), m))) errs.push(`${id}: gate_test ${r.gate_test} does not contain any of its match texts`);
    }
  }
  for (const [file, list] of strings) {
    for (const s of list) {
      if (!PATTERN.test(s.text)) continue;
      const covered = rows.some((r) => r.file === file && (r.match ?? []).some((m) => typeof m === "string" && m.trim() && has(s.text, m)));
      if (!covered) errs.push(`${file}:${s.line} "${s.text.trim().slice(0, 80)}" is not in ${REGISTRY} (add a row with its lane and AR-E12 card)`);
    }
  }
  const open = rows.filter((r) => r.status === "open" && r.category === "unfinished").length;
  if (Number.isInteger(reg?.max_open) && open > reg.max_open) errs.push(`${open} open unfinished rows, above max_open ${reg.max_open} (the count never rises)`);
  return errs;
}

/** G-REL: the open rows of category "unfinished" (network-gated rows pass with their honest-state test). */
export const releaseBlockers = (reg) => (reg?.rows ?? []).filter((r) => r.status === "open" && r.category === "unfinished");

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const cmd = process.argv[2];
  let reg;
  try {
    reg = JSON.parse(fs.readFileSync(path.join(REPO, REGISTRY), "utf8"));
  } catch (e) {
    console.error(`unfinished-registry: cannot read ${REGISTRY}: ${e instanceof Error ? e.message : String(e)}`);
    process.exit(2);
  }
  if (cmd === "check") {
    const errs = checkRegistry(reg);
    for (const e of errs) console.error(`unfinished-registry: ${e}`);
    if (!errs.length) console.log(`unfinished-registry: ok (${reg.rows.length} rows)`);
    process.exit(errs.length ? 1 : 0);
  } else if (cmd === "release") {
    const b = releaseBlockers(reg);
    for (const r of b) console.error(`G-REL: ${r.id} ${r.file} (${r.lane}, ${r.card}) is unfinished and open`);
    process.exit(b.length ? 1 : 0);
  } else {
    console.error("usage: unfinished-registry.mjs check | release");
    process.exit(2);
  }
}
