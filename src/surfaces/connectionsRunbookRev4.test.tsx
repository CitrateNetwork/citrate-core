// L6-WP21 (AR-E8.4): doc lint for docs/CONNECTIONS_RUNBOOK.md rev 4, the owner's portal
// registration runbook, and its pointer docs/OAUTH_SETUP_RUNBOOK.md (Rule 9).
//
// Data source (Rule 7): the two docs, plus the code constants the runbook must agree with, read from
// source so a changed constant fails here before an owner registers a stale URI:
//   OAUTH_REDIRECT_URI, HOSTED_REDIRECT_URI   src-tauri/src/connections.rs
//   RELAY_PATH_PREFIX and the RelayOp segments src-tauri/src/oauth_client/relay.rs
//   CIMD_CLIENT_ID                            src-tauri/src/mcp_auth/mod.rs
//   SUBREGISTRY_URL                           src-tauri/src/lanes/l6/mcp_catalog/subregistry.rs
//   the LinkedIn relay callback               docs/LINKEDIN_RELAY_SPEC.md (citrate-identity route)
// The file sits under src/surfaces/ because lane-guard gives L6 `src/surfaces/connections*.test.tsx`;
// the lane file names `src/docs/runbookRev4.test.ts`, which is L0's path.
import { describe, it, expect } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(__dirname, "../..");
const read = (p: string) => readFileSync(join(root, p), "utf8");

const runbook = read("docs/CONNECTIONS_RUNBOOK.md");
const pointer = read("docs/OAUTH_SETUP_RUNBOOK.md");

/** The string value of `const NAME: &str = "..."` in a Rust source file (fails loudly if absent). */
function rustStr(src: string, name: string): string {
  const m = src.match(new RegExp(`const ${name}: &str =\\s*"([^"]+)"`));
  if (!m) throw new Error(`constant ${name} not found`);
  return m[1];
}

const connectionsRs = read("src-tauri/src/connections.rs");
const relayRs = read("src-tauri/src/oauth_client/relay.rs");
const OAUTH_REDIRECT_URI = rustStr(connectionsRs, "OAUTH_REDIRECT_URI");
const HOSTED_REDIRECT_URI = rustStr(connectionsRs, "HOSTED_REDIRECT_URI");
const RELAY_PATH_PREFIX = rustStr(relayRs, "RELAY_PATH_PREFIX");
const RELAY_OPS = [...relayRs.matchAll(/RelayOp::\w+ => "([a-z]+)"/g)].map((m) => m[1]);
const CIMD_CLIENT_ID = rustStr(read("src-tauri/src/mcp_auth/mod.rs"), "CIMD_CLIENT_ID");
const SUBREGISTRY_URL = rustStr(
  read("src-tauri/src/lanes/l6/mcp_catalog/subregistry.rs"),
  "SUBREGISTRY_URL",
);
const linkedinSpec = read("docs/LINKEDIN_RELAY_SPEC.md");
const LINKEDIN_CALLBACK = (() => {
  const m = linkedinSpec.match(/Authorized redirect URLs\*\*:\s*`([^`]+)`/);
  if (!m) throw new Error("LinkedIn callback not found in docs/LINKEDIN_RELAY_SPEC.md");
  return m[1];
})();
// Homestead's broker is a separate registration (citrate-homestead
// .agentile/planset/2026-09-10-HOME-CONNECT/RUNBOOK.md); the runbook may name it only to say so.
const HOMESTEAD_URIS = [
  "https://connect.citrate.ai/oauth/callback",
  "http://127.0.0.1:8717/oauth/callback",
];

/** A string as a literal inside a RegExp. */
function escapeRe(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");
}

function frontmatter(doc: string): Record<string, string> {
  const m = doc.match(/^---\n([\s\S]*?)\n---\n/);
  if (!m) return {};
  const out: Record<string, string> = {};
  for (const line of m[1].split("\n")) {
    const kv = line.match(/^([a-z_]+):\s*(.*)$/);
    if (kv) out[kv[1]] = kv[2].trim();
  }
  return out;
}

function body(doc: string): string {
  return doc.replace(/^---\n[\s\S]*?\n---\n/, "");
}

/** The rows of the portal summary table (header starts `| # | Portal |`), as trimmed cells. */
function portalRows(doc: string): string[][] {
  const lines = doc.split("\n");
  const start = lines.findIndex((l) => /^\|\s*#\s*\|\s*Portal\s*\|/.test(l));
  if (start < 0) return [];
  const header = lines[start].split("|").slice(1, -1).map((c) => c.trim());
  const rows: string[][] = [];
  for (const l of lines.slice(start + 2)) {
    if (!l.startsWith("|")) break;
    const cells = l.split("|").slice(1, -1).map((c) => c.trim());
    if (cells.length !== header.length) throw new Error(`row has ${cells.length} cells: ${l}`);
    rows.push(cells);
  }
  return rows;
}

function column(doc: string, name: string): number {
  const header = doc.split("\n").find((l) => /^\|\s*#\s*\|\s*Portal\s*\|/.test(l)) ?? "";
  return header
    .split("|")
    .slice(1, -1)
    .map((c) => c.trim())
    .indexOf(name);
}

/** Every http(s) URI in a text, trailing sentence punctuation stripped. */
function uris(text: string): string[] {
  return [...text.matchAll(/https?:\/\/[^\s`)"'<>|*]+/g)].map((m) => m[0].replace(/[.,;:]+$/, ""));
}

describe("CONNECTIONS_RUNBOOK rev 4 (L6-WP21)", () => {
  it("has_rule5_frontmatter", () => {
    const fm = frontmatter(runbook);
    for (const k of ["created", "branch", "author", "status"]) expect(fm[k], k).toBeTruthy();
    expect(fm.status).toMatch(/^active, owner action/);
    expect(fm.revision).toBe("4");
    expect(fm.branch).toBe("feat/v60-l6-wp21-runbook-rev4");
    const pfm = frontmatter(pointer);
    for (const k of ["created", "branch", "author", "status"]) expect(pfm[k], `pointer ${k}`).toBeTruthy();
  });

  it("every_row_has_redirect_or_none", () => {
    const rows = portalRows(runbook);
    expect(rows.map((r) => r[0])).toEqual(Array.from({ length: 21 }, (_, i) => String(i + 1)));
    const redirect = column(runbook, "Redirect URI(s)");
    const secret = column(runbook, "Secret goes to");
    const verified = column(runbook, "Verified");
    expect(redirect).toBeGreaterThan(0);
    expect(secret).toBeGreaterThan(0);
    expect(verified).toBeGreaterThan(0);
    for (const r of rows) {
      const cell = r[redirect];
      const ok = /^none\b/.test(cell) || /`https?:\/\/[^`]+`/.test(cell);
      expect(ok, `row ${r[0]} (${r[1]}) redirect: "${cell}"`).toBe(true);
      expect(r[secret].length, `row ${r[0]} secret`).toBeGreaterThan(0);
      // A date when a WP proved the row, else "pending" with the reason.
      const v = r[verified];
      const dated = /\b\d{4}-\d{2}-\d{2}\b/.test(v);
      const pending = /^pending: .{8,}/.test(v);
      expect(dated || pending, `row ${r[0]} verified: "${v}"`).toBe(true);
    }
  });

  it("every portal row has its own section with the required fields", () => {
    const rows = portalRows(runbook);
    const sections = body(runbook).split(/\n(?=### 2\.\d+ )/).slice(1);
    expect(rows.length).toBe(21);
    expect(sections.length).toBe(rows.length);
    sections.forEach((s, i) => {
      expect(s.startsWith(`### 2.${i + 1} `), s.slice(0, 40)).toBe(true);
      for (const f of ["Portal:", "Owner account:", "Registration:", "Redirect URI:", "Scopes:", "Secret:", "Status:"]) {
        expect(s, `section 2.${i + 1} ${f}`).toContain(`- **${f}**`);
      }
    });
  });

  it("no_em_dash", () => {
    expect(runbook).not.toContain("—");
    expect(pointer).not.toContain("—");
  });

  it("no_reward_wording", () => {
    const banned = [/reward/i, /\bSALT\b/, /airdrop/i, /gamif/i, /milestone program/i, /growth (engine|loop)/i, /dogfood/i, /\bHITL\b/];
    for (const doc of [runbook, pointer]) for (const b of banned) expect(doc, String(b)).not.toMatch(b);
  });

  it("drops the WIRED claims D8 showed false", () => {
    expect(runbook).not.toMatch(/\bWIRED\b/);
    expect(runbook).not.toMatch(/mounted as agent tool/i);
  });

  it("redirects_match_code_constants", () => {
    expect(RELAY_OPS.sort()).toEqual(["refresh", "revoke", "token"]);
    expect(runbook).toContain(OAUTH_REDIRECT_URI);
    expect(runbook).toContain(HOSTED_REDIRECT_URI);
    expect(runbook).toContain(CIMD_CLIENT_ID);
    expect(runbook).toContain(SUBREGISTRY_URL);
    expect(runbook).toContain(LINKEDIN_CALLBACK);
    const ops = RELAY_OPS.map(escapeRe).join("|");
    const relayForm = new RegExp(
      `^https://auth\\.citrate\\.ai${escapeRe(RELAY_PATH_PREFIX)}/(\\{provider\\}|[a-z]+)/(${ops}|\\{(${ops})(,(${ops}))*\\})$`,
    );
    for (const u of uris(runbook)) {
      // Classify by the parsed host, never by a string prefix (a prefix also matches
      // auth.citrate.ai.example or 127.0.0.1.example).
      const host = new URL(u).hostname;
      if (host === "localhost") throw new Error(`localhost is not the registered loopback: ${u}`);
      if (host !== "auth.citrate.ai" && /^auth\.citrate\.ai\b/.test(host)) {
        throw new Error(`look-alike of auth.citrate.ai: ${u}`);
      }
      if (host === "127.0.0.1") {
        expect([OAUTH_REDIRECT_URI, ...HOMESTEAD_URIS], u).toContain(u);
      } else if (host === "auth.citrate.ai") {
        const ok = u === HOSTED_REDIRECT_URI || u === LINKEDIN_CALLBACK || relayForm.test(u);
        expect(ok, `auth.citrate.ai URI not in code: ${u}`).toBe(true);
      }
    }
    // Relay paths written without the host use the code's prefix and operations too.
    for (const m of runbook.matchAll(/`(\/oauth\/relay\/[^`]*)`/g)) {
      expect(m[1].startsWith(`${RELAY_PATH_PREFIX}/`), m[1]).toBe(true);
    }
    // Homestead URIs appear only where the runbook says they are a separate registration.
    for (const h of HOMESTEAD_URIS) {
      for (const line of runbook.split("\n").filter((l) => l.includes(h))) {
        expect(line, h).toMatch(/Homestead/);
      }
    }
  });

  it("OAUTH_SETUP_RUNBOOK is a one-paragraph pointer to rev 4", () => {
    const paras = body(pointer)
      .split(/\n\s*\n/)
      .map((p) => p.trim())
      .filter((p) => p && !p.startsWith("#"));
    expect(paras.length).toBe(1);
    expect(paras[0]).toContain("CONNECTIONS_RUNBOOK.md");
  });
});
