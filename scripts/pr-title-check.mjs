#!/usr/bin/env node
// created: 2026-11-30 | branch: feat/v60-l0-wp14-pr-title-warning
// author: Larry Klosowski (L0 lane, L0-WP14; Claude Opus 5.5)
// status: active
//
//   PR_BRANCH=<head ref> PR_TITLE=<title> node scripts/pr-title-check.mjs [--enforce]
//
// L0-WP14: a feat/v60-l<N>-wpNN-<slug> (or feat/v60-lq-wpNN-) PR's title carries a WP id of its
// branch's lane, AR-L<N>-WPNN[a-z] (the board item key, L0-WP13). Other branches are not judged.
// Lead ruling 2026-11-30: a bad title is a ::warning annotation and exit 0 until the open titles are
// fixed; --enforce (exit 1) comes after. The title is attacker-controlled text: it arrives only
// through the environment and is printed with workflow-command characters neutralised.
import path from "node:path";
import fs from "node:fs";
import { fileURLToPath } from "node:url";

const BRANCH = /^feat\/v60-(l[0-9]|lq)-wp[0-9]{2}[a-z0-9]*-/;

export function titleVerdict({ branch, title }) {
  const m = BRANCH.exec(String(branch || ""));
  if (!m) return { applies: false, ok: true, why: "" };
  const lane = m[1].toUpperCase();
  const ok = new RegExp(`(^|[^A-Za-z0-9-])AR-${lane}-WP[0-9]{2}[a-z]?([^A-Za-z0-9]|$)`).test(String(title || ""));
  return { applies: true, ok, why: ok ? "" : `branch is lane ${lane}: the title should carry AR-${lane}-WPNN (its board item id)` };
}

// One line, no workflow-command syntax: '%', CR and LF as the runner escapes them, '::' broken.
const safe = (s) => String(s).replace(/%/g, "%25").replace(/\r/g, "%0D").replace(/\n/g, "%0A").replace(/::/g, ": :").slice(0, 200);

const real = (p) => {
  try {
    return fs.realpathSync(p);
  } catch {
    return path.resolve(p);
  }
};
if (process.argv[1] && real(process.argv[1]) === real(fileURLToPath(import.meta.url))) {
  const enforce = process.argv.includes("--enforce");
  const v = titleVerdict({ branch: process.env.PR_BRANCH, title: process.env.PR_TITLE });
  if (!v.applies) console.log("pr-title: not a lane branch, not judged");
  else if (v.ok) console.log("pr-title: ok");
  else console.log(`::${enforce ? "error" : "warning"} title=pr-title::${safe(v.why)}; title was: ${safe(process.env.PR_TITLE)}`);
  process.exit(v.applies && !v.ok && enforce ? 1 : 0);
}
