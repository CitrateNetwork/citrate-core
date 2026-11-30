#!/usr/bin/env node
// L0-WP16 (AR-E12, F-17, D14): the registry of every stated-unfinished spot in shipped copy.
//
//   node scripts/unfinished-registry.mjs check [--base <rev>]
//                                                   the tree and .agentile/v60/unfinished.json agree;
//                                                   with --base, also checkAgainstBase (CI)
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
//   - more rows are open with category "unfinished" than max_open, a match text that is not itself
//     an unfinished phrase, a closed row whose string still ships, or a malformed row;
//   - with --base: max_open or the open unfinished count rose against the base copy, or an open
//     unfinished row was re-labelled, under its id or a new one (checkAgainstBase; the ratchet,
//     Rule 2 for E12). The ratchet compares against the base branch's COMMITTED registry (ci.yml:
//     the merge commit's first parent for a pull_request), which is sound because a PR that raises
//     max_open in its own diff is refused here, with or without a new row under the raised cap
//     (lead ruling 2026-11-30; end-to-end test "the ratchet" in unfinished.tripwire.test.mjs).
// The board README's 2026-11-26 audit table stays canonical (Rule 9); this file is the code-side
// check. An E12 card closes only with the feature working against its data source, never by
// rewording the string (lane spec L0-WP16 risks). Exit 0 ok, 1 defects or blockers, 2 usage.
import { spawnSync } from "node:child_process";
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
    for (const m of match) if (!PATTERN.test(m)) errs.push(`${id}: match text "${m}" does not match the unfinished pattern (a row covers its own string, not its whole file)`);
    const file = strings.get(r.file);
    const shippedNow = match.filter((m) => (file ?? []).some((s) => has(s.text, m)));
    if (r.status === "closed") {
      // A closed row is a record of a fixed item: its string must be gone (else it would hide an
      // unfinished string from G-REL while it still ships).
      if (shippedNow.length) errs.push(`${id}: closed, but its string still ships in ${r.file} ("${shippedNow[0]}")`);
      continue;
    }
    for (const m of match) if (!shippedNow.includes(m)) errs.push(`${id}: no shipped string in ${r.file} contains "${m}"`);
    if (r.category === "network-gated") {
      if (!r.gate || !r.gate_test) errs.push(`${id}: network-gated row needs gate (what it waits for) and gate_test (its honest-state test)`);
      else if (!fs.existsSync(path.join(root, r.gate_test))) errs.push(`${id}: gate_test ${r.gate_test} does not exist`);
      else if (!match.some((m) => has(fs.readFileSync(path.join(root, r.gate_test), "utf8"), m))) errs.push(`${id}: gate_test ${r.gate_test} does not contain any of its match texts`);
    }
  }
  for (const [file, list] of strings) {
    for (const s of list) {
      if (!PATTERN.test(s.text)) continue;
      const covered = rows.some((r) => r.status === "open" && r.file === file && (r.match ?? []).some((m) => typeof m === "string" && m.trim() && has(s.text, m)));
      if (!covered) errs.push(`${file}:${s.line} "${s.text.trim().slice(0, 80)}" is not in ${REGISTRY} (add a row with its lane and AR-E12 card)`);
    }
  }
  const open = rows.filter((r) => r.status === "open" && r.category === "unfinished").length;
  if (Number.isInteger(reg?.max_open) && open > reg.max_open) errs.push(`${open} open unfinished rows, above max_open ${reg.max_open} (the count never rises)`);
  return errs;
}

/**
 * Against the merge base's registry (null when the base has none): max_open and the count of open
 * unfinished rows never rise, and a row open and "unfinished" at the base keeps that category while
 * it stays open (moving it to framework, honest-state and so on would drop it from G-REL). Closing
 * is judged on the tree by checkRegistry (a closed row's string must be gone).
 */
export function checkAgainstBase(base, head) {
  if (!base) return [];
  const errs = [];
  const openUnfinished = (reg) => (reg?.rows ?? []).filter((r) => r.status === "open" && r.category === "unfinished");
  if (Number.isInteger(base.max_open) && Number.isInteger(head?.max_open) && head.max_open > base.max_open) errs.push(`max_open rose ${base.max_open} -> ${head.max_open} (it only goes down, as items close)`);
  const [b, h] = [openUnfinished(base).length, openUnfinished(head).length];
  if (h > b) errs.push(`open unfinished rows rose ${b} -> ${h} (finish one before adding one, or register it with the base's cap)`);
  const now = new Map((head?.rows ?? []).map((r) => [r.id, r]));
  const texts = (r) => (Array.isArray(r?.match) ? r.match.filter((m) => typeof m === "string" && m.trim()) : []);
  const sameTexts = (a, b) => JSON.stringify([...texts(a)].sort()) === JSON.stringify([...texts(b)].sort());
  const overlaps = (a, b) => texts(a).some((x) => texts(b).some((y) => has(x, y) || has(y, x)));
  for (const r of openUnfinished(base)) {
    const n = now.get(r.id);
    if (n && n.status === "open" && n.category !== "unfinished") errs.push(`${r.id}: was open unfinished at the base, now ${n.category} (finish it, do not re-label it)`);
    // A row that lost its id, or moved its file or match texts, must not reappear as another
    // category over the same string (a new id would otherwise slip past the check above). Its
    // string gone for real is checkRegistry's to judge.
    if (n && n.file === r.file && sameTexts(n, r)) continue;
    for (const o of head?.rows ?? []) {
      if (o.status === "open" && o.category !== "unfinished" && o.file === r.file && overlaps(o, r)) {
        errs.push(`${r.id}: was open unfinished at the base; ${o.id} (${o.category}) now covers its string in ${r.file} (finish it, do not re-label it)`);
      }
    }
  }
  return errs;
}

/** G-REL: the open rows of category "unfinished" (network-gated rows pass with their honest-state test). */
export const releaseBlockers = (reg) => (reg?.rows ?? []).filter((r) => r.status === "open" && r.category === "unfinished");

// Run as a CLI when this file is argv[1], compared by real path: through a symlinked path (macOS
// /var -> /private/var, a symlinked checkout) a plain path.resolve comparison never matched, so the
// gate printed nothing and exited 0 (fail open). Found by the end-to-end ratchet test.
const realOrSelf = (p) => {
  try {
    return fs.realpathSync(p);
  } catch {
    return path.resolve(p);
  }
};
if (process.argv[1] && realOrSelf(process.argv[1]) === realOrSelf(fileURLToPath(import.meta.url))) {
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
    const bi = process.argv.indexOf("--base");
    if (bi > 0) {
      const rev = process.argv[bi + 1];
      if (!rev) {
        console.error("usage: unfinished-registry.mjs check [--base <rev>] | release");
        process.exit(2);
      }
      const r = spawnSync("git", ["-C", REPO, "cat-file", "-e", `${rev}:${REGISTRY}`]);
      if (r.status === 0) {
        const shown = spawnSync("git", ["-C", REPO, "show", `${rev}:${REGISTRY}`], { encoding: "utf8", maxBuffer: 16 << 20 });
        if (shown.status !== 0) {
          console.error(`unfinished-registry: cannot read ${REGISTRY} at ${rev}`);
          process.exit(2);
        }
        errs.push(...checkAgainstBase(JSON.parse(shown.stdout), reg));
      } else if (spawnSync("git", ["-C", REPO, "cat-file", "-e", `${rev}^{commit}`]).status !== 0) {
        console.error(`unfinished-registry: base ${rev} is not a commit here (fetch it first)`);
        process.exit(2);
      }
    }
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
