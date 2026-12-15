// created: 2026-11-28 | branch: feat/v60-l0-wp09-flags
// author: Larry Klosowski (L0 lane, L0-WP09; Claude Opus 5.5)
// status: active
//
// L0-WP09: src/shell/flags.gen.ts is generated from release/flags.json (scripts/gen-flags.mjs), so
// the webview and the Rust consts read one table, and src/shell/flags.ts exports flag(id) over it
// (L0_INTEGRATION_SEAMS 3.7). cargo test ties the table to the consts
// (src-tauri/src/flags_tests.rs); this file ties the generated module to the table.
import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { OUT, render, TABLE } from "../../scripts/gen-flags.mjs";
import { ROOT } from "../../scripts/seams-snapshot.mjs";
import { flag, type FlagId } from "./flags";
import { FLAG_ROWS, FLAGS } from "./flags.gen";

const read = (rel: string) => readFileSync(join(ROOT, rel), "utf8");

const good = {
  version: 1,
  flags: [
    {
      id: "ALPHA",
      lane: "L1",
      where: "src-tauri/src/alpha.rs",
      default: false,
      signoff: "required",
      record: "release/signoffs/ALPHA.json",
    },
  ],
};

describe("flags.gen.ts", () => {
  it("flags_gen_is_current", () => {
    expect(read(OUT)).toBe(render(read(TABLE)));
  });

  it("holds each row's value and sign-off, and no repo paths", () => {
    const table = JSON.parse(read(TABLE));
    expect(FLAG_ROWS.map((r) => r.id)).toEqual(table.flags.map((r: { id: string }) => r.id));
    for (const r of table.flags) {
      expect(FLAGS[r.id as keyof typeof FLAGS]).toBe(r.default);
      expect(flag(r.id as FlagId)).toBe(r.default);
      if (r.where !== TABLE) expect(read(OUT)).not.toContain(r.where);
      if (r.record) expect(read(OUT)).not.toContain(r.record);
    }
  });

  it("keeps today's values (a sign-off flips them, never this table alone)", () => {
    // On with the owner and security-lead record release/signoffs/HERMES_NODE_WRITE_TOOLS.json.
    expect(flag("HERMES_NODE_WRITE_TOOLS")).toBe(true);
    expect(flag("TRANSPORT_SIGNED_OFF")).toBe(false);
    expect(flag("MULTI_GROUP_DAEMON")).toBe(true);
    // 0.6.0 RC2 (owner 2026-12-12, go day): connections v2 ships on.
    expect(flag("CONNECTIONS_V2")).toBe(true);
    expect(flag("MCP_REMOTE_AUTH")).toBe(false);
    expect(flag("PQC_CLAIMS_ALLOWED")).toBe(false);
    expect(flag("MODELS_LOCAL_VISION")).toBe(false);
    expect(flag("NET_CONNECT_CHOICE")).toBe(true);
    expect(flag("HERMES_ACP_PARITY")).toBe(false);
    expect(flag("MARKETPLACE_INSTALL")).toBe(false);
    // 0.6.0 RC2 (owner 2026-12-12): automatic webhook delivery ships on (#1716).
    expect(flag("WEBHOOKS")).toBe(true);
  });

  it("HERMES_ACP_PARITY, MARKETPLACE_INSTALL and WEBHOOKS are rows on their marked consts", () => {
    // L0-WP09i (LASTWORK-REVIEW F-22): three shipped switches join the table at the values main
    // already compiles. HERMES_ACP_PARITY needs a verified record before it can be true.
    const rows = JSON.parse(read(TABLE)).flags;
    const want = [
      {
        id: "HERMES_ACP_PARITY",
        lane: "L1",
        where: "src-tauri/src/lanes/l1/acp_chat.rs",
        default: false,
        signoff: "required",
        record: "release/signoffs/HERMES_ACP_PARITY.json",
      },
      {
        id: "MARKETPLACE_INSTALL",
        lane: "L6",
        where: "src-tauri/src/lanes/l6/mcp_catalog/install.rs",
        default: false,
        signoff: "none",
      },
      { id: "WEBHOOKS", lane: "L6", where: "src-tauri/src/lanes/l6/webhooks/events.rs", default: true, signoff: "none" },
    ];
    for (const row of want) {
      expect(rows.find((r: { id: string }) => r.id === row.id)).toEqual(row);
      const marked = read(row.where).split(`// @flag ${row.id}\n`);
      expect(marked.length).toBe(2);
      const decl = `const ${row.id}: bool = ${row.default};`;
      expect([`pub ${decl}`, `pub(crate) ${decl}`]).toContain(marked[1].split("\n")[0]);
    }
  });

  it("MODELS_LOCAL_VISION is a table-only L5 flag, off until L5 flips its own row", () => {
    // L5-WP07 (L5_MODELS_MULTIMODAL_LORA 4, risk/rollback flag models.local_vision): the Local
    // model card's "Add image understanding" row reads flag(). Off by default (Rule 1: images in
    // chat wait on L1-REQ-1), no sign-off, and no Rust const reads it.
    const row = JSON.parse(read(TABLE)).flags.find((r: { id: string }) => r.id === "MODELS_LOCAL_VISION");
    expect(row).toEqual({ id: "MODELS_LOCAL_VISION", lane: "L5", where: TABLE, default: false, signoff: "none" });
  });

  it("NET_CONNECT_CHOICE is a table-only L7 flag, on, and turning it off is the WP08 rollback", () => {
    // L7-WP08 (L7_NETWORKING 4, rollback flag net.connectChoice): Node > Machines reads flag().
    // On: "Add a machine" asks for the link first and the old Connect my machines wizard shows
    // only in high-control mode. Off: the old wizard and the direct Add a machine sheet come back.
    // No sign-off (no claim or risk rides on it), and no Rust const reads it.
    const row = JSON.parse(read(TABLE)).flags.find((r: { id: string }) => r.id === "NET_CONNECT_CHOICE");
    expect(row).toEqual({ id: "NET_CONNECT_CHOICE", lane: "L7", where: TABLE, default: true, signoff: "none" });
  });

  it("flag() reads an id the table does not hold as off", () => {
    for (const id of ["NOT_A_FLAG", "__proto__", "constructor", "toString", "hasOwnProperty"]) {
      expect(flag(id as FlagId)).toBe(false);
    }
  });

  it("a code owner approves every change to the table", () => {
    // Dropping a row's signoff and flipping the const in one PR would pass cargo test, so the
    // table is pinned after every lane rule (last match wins in CODEOWNERS). Owner decision
    // 2026-11-28 (#838): the pin names the maintainers team, not one personal account.
    const rules = read(".github/CODEOWNERS").split("\n").filter((l) => l.trim() && !l.startsWith("#"));
    const at = rules.lastIndexOf(`/${TABLE} @CitrateNetwork/maintainers`);
    const tailStart = rules.lastIndexOf("/.agentile/coverage/tripwires.json @CitrateNetwork/maintainers");
    expect(tailStart).toBeGreaterThan(0);
    expect(at).toBeGreaterThan(tailStart);
    expect(rules.slice(at + 1).some((l) => l.split(/\s+/)[0] === `/${TABLE}`)).toBe(false);
  });

  it("refuses a table it cannot render faithfully", () => {
    expect(() => render(JSON.stringify(good))).not.toThrow();
    const bad = (edit: (r: Record<string, unknown>) => void) => {
      const t = structuredClone(good) as { flags: Record<string, unknown>[] };
      edit(t.flags[0]);
      return () => render(JSON.stringify(t));
    };
    expect(bad((r) => (r.default = "false"))).toThrow(/true or false/);
    expect(bad((r) => (r.id = "alpha"))).toThrow(/SCREAMING_CASE/);
    expect(bad((r) => (r.id = "A: true, B"))).toThrow(/SCREAMING_CASE/);
    expect(bad((r) => (r.lane = "l1"))).toThrow(/lane/);
    expect(bad((r) => (r.lane = "L10"))).toThrow(/lane/);
    expect(bad((r) => (r.signoff = { id: "ALPHA" }))).toThrow(/signoff/);
    expect(bad((r) => (r.signoff = "maybe"))).toThrow(/signoff/);
    const dup = { ...good, flags: [good.flags[0], good.flags[0]] };
    expect(() => render(JSON.stringify(dup))).toThrow(/twice/);
    expect(() => render(JSON.stringify({ flags: [] }))).toThrow(/version/);
    expect(() => render(JSON.stringify({ version: 1 }))).toThrow(/flags/);
  });
});
