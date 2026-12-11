#!/usr/bin/env node
// Owner decision 2026-12-07 (genesis gate): 0.6.0 enforces Ed25519 + ML-DSA-65 dual signatures
// on capsules, so a signed 0.6.0+ release must not bundle an agent-runtime (hermes-sidecar)
// revision whose BUNDLED_PUBLISHER_PQ_KEY is empty. release.yml and release-windows.yml (PQB-14)
// run this after the PQ release keys gate (not in a dry run or a build-stage probe). It reads the pinned revision from release/components.json and
// that revision's agent/core/src/capsule/bundled_key.rs from GitHub (a public repository).
//
// Usage: node scripts/ci/capsule-pq-key.mjs <app version>
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { gateApplies } from "./pq-release-keys.mjs";

const KEY_FILE = "agent/core/src/capsule/bundled_key.rs";
const ML_DSA_65_PK = 1952;

/** The agent-runtime source pin (repo, rev) of the hermes sidecar in release/components.json. */
export function agentRuntimePin(components) {
  const c = (components.components ?? []).find((x) => x.id === "hermes-sidecar");
  const s = c?.source ?? {};
  if (s.repo !== "CitrateNetwork/citrate-agent-runtime" || !/^[0-9a-f]{40}$/.test(s.rev ?? "")) {
    throw new Error("release/components.json has no hermes-sidecar agent-runtime pin");
  }
  return { repo: s.repo, rev: s.rev };
}

/**
 * `src` with Rust comments removed: line comments (two slashes, doc comments included) to the end
 * of the line, and block comments (slash-star to star-slash), which nest in Rust. String literals
 * are kept as they are, so two slashes inside one
 * is not a comment. A definition that exists only inside a comment is then not seen (REVIEWER-D,
 * #1689 review 6294945889).
 */
export function stripRustComments(src) {
  let out = "";
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    const d = src[i + 1];
    if (c === '"') {
      let j = i + 1;
      while (j < src.length && src[j] !== '"') j += src[j] === "\\" ? 2 : 1;
      out += src.slice(i, j + 1);
      i = j + 1;
    } else if (c === "/" && d === "/") {
      while (i < src.length && src[i] !== "\n") i++;
    } else if (c === "/" && d === "*") {
      let depth = 1;
      i += 2;
      while (i < src.length && depth > 0) {
        if (src[i] === "/" && src[i + 1] === "*") {
          depth++;
          i += 2;
        } else if (src[i] === "*" && src[i + 1] === "/") {
          depth--;
          i += 2;
        } else i++;
      }
      out += " ";
    } else {
      out += c;
      i++;
    }
  }
  return out;
}

/** null when bundled_key.rs pins a well-formed ML-DSA-65 key; otherwise the reason. */
export function checkBundledPqKey(text) {
  const src = stripRustComments(text);
  const m = /pub const BUNDLED_PUBLISHER_PQ_KEY\s*:\s*Option<&\[u8\]>\s*=\s*([\s\S]*?);\s*\n/.exec(src);
  if (!m) return "BUNDLED_PUBLISHER_PQ_KEY not found in bundled_key.rs";
  const rhs = m[1].trim();
  if (rhs === "None") return "BUNDLED_PUBLISHER_PQ_KEY is not pinned (None): run the key ceremony and pin the capsule key";
  if (/^Some\(\s*include_bytes!\(\s*"[^"]+"\s*\)\s*\)$/.test(rhs)) return null;
  const lit = /^Some\(\s*&\[([\s\S]*)\]\s*\)$/.exec(rhs);
  if (lit) return byteCount(lit[1], "BUNDLED_PUBLISHER_PQ_KEY");
  // B-6 (agent-runtime e8008c36, #163): `Some(&NAME)` with `[pub] const NAME: [u8; 1952] = [..];` in the
  // same file. Both the declared length and the listed bytes must be 1952.
  const ref = /^Some\(\s*&\s*([A-Z_][A-Z0-9_]*)\s*\)$/.exec(rhs);
  if (!ref) return "BUNDLED_PUBLISHER_PQ_KEY is not Some(&[..]), Some(&NAME) or Some(include_bytes!(..))";
  const def = new RegExp(`(?:^|\\n)\\s*(?:pub(?:\\([a-z]+\\))?\\s+)?const\\s+${ref[1]}\\s*:\\s*\\[u8;\\s*(\\d+)\\]\\s*=\\s*\\[([\\s\\S]*?)\\];`).exec(src);
  if (!def) return `${ref[1]} (referenced by BUNDLED_PUBLISHER_PQ_KEY) not found in bundled_key.rs`;
  if (Number(def[1]) !== ML_DSA_65_PK) return `${ref[1]} is declared [u8; ${def[1]}]; an ML-DSA-65 key is ${ML_DSA_65_PK}`;
  return byteCount(def[2], ref[1]);
}

/**
 * null when `list` holds exactly an ML-DSA-65 public key's number of byte literals and they are not
 * all the same value (an all-zero or single-valued array is a placeholder, never a minted key).
 */
function byteCount(list, what) {
  const lits = list.match(/0x[0-9a-fA-F]{2}/g) ?? [];
  const n = lits.length;
  if (n !== ML_DSA_65_PK) return `${what} has ${n} bytes; an ML-DSA-65 key is ${ML_DSA_65_PK}`;
  const first = lits[0].toLowerCase();
  if (lits.every((b) => b.toLowerCase() === first)) {
    return first === "0x00" ? `${what} is all zero, not a pinned key` : `${what} has the same byte (${first}) in every position, not a pinned key`;
  }
  return null;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const version = process.argv[2];
  if (!version) {
    console.error("usage: capsule-pq-key.mjs <app version>");
    process.exit(2);
  }
  if (!gateApplies(version)) {
    console.log(`capsule pq key: not gated for ${version}`);
    process.exit(0);
  }
  const pin = agentRuntimePin(JSON.parse(readFileSync(new URL("../../release/components.json", import.meta.url), "utf8")));
  const url = `https://raw.githubusercontent.com/${pin.repo}/${pin.rev}/${KEY_FILE}`;
  const res = await fetch(url);
  if (!res.ok) {
    console.error(`::error::cannot read ${KEY_FILE} at ${pin.rev} (HTTP ${res.status}); refusing to cut ${version}`);
    process.exit(1);
  }
  const why = checkBundledPqKey(await res.text());
  if (why) {
    console.error(`::error::refusing to cut ${version}: agent-runtime ${pin.rev.slice(0, 12)}: ${why}`);
    process.exit(1);
  }
  console.log(`capsule pq key: pinned in agent-runtime ${pin.rev.slice(0, 12)} for ${version}`);
}
