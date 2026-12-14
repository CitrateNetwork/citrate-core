// ACP-061 (A61-1b): the bundled Node agents' resources are staged only from their pinned bytes,
// and Core's committed preload is the text the launch pins.
import { afterEach, describe, expect, it } from "vitest";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { nodeRows, preloadErrors, preloadText, stageRow, PRELOAD } from "./stage-agent-resources.mjs";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const sha = (b) => createHash("sha256").update(b).digest("hex");
const tmp = [];
afterEach(() => {
  for (const d of tmp.splice(0)) fs.rmSync(d, { recursive: true, force: true });
});
const mk = () => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), "stage-agent-"));
  tmp.push(d);
  return d;
};

/** An npm-shaped tarball (package/<entry>, package/LICENSE) and its sha256. */
function tgz(entryText, entry = "dist/index.js") {
  const d = mk();
  fs.mkdirSync(path.join(d, "package", path.dirname(entry)), { recursive: true });
  fs.writeFileSync(path.join(d, "package", entry), entryText);
  fs.writeFileSync(path.join(d, "package", "LICENSE"), "Apache License 2.0 (test)\n");
  fs.writeFileSync(path.join(d, "package", "extra.js"), "never staged");
  const out = path.join(d, "pkg.tgz");
  execFileSync("tar", ["-czf", out, "-C", d, "package"]);
  const b = fs.readFileSync(out);
  return { bytes: b, sha: sha(b) };
}

describe("stage-agent-resources", () => {
  it("the committed preload is Core's NODE_PRELOAD_JS", () => {
    expect(preloadErrors(repo)).toEqual([]);
    expect(fs.readFileSync(path.join(repo, PRELOAD), "utf8")).toBe(preloadText(repo));
  });

  it("stages Codex's codex-acp where Core's launch table looks for it", () => {
    const rows = nodeRows(repo);
    const c = rows.find((r) => r.id === "codex");
    expect(c.dir).toBe("src-tauri/agents/codex-acp");
    expect(c.entry).toBe("dist/index.js");
    const table = fs.readFileSync(path.join(repo, "src-tauri/src/lanes/l1/acp_chat.rs"), "utf8");
    expect(table).toContain('dir: "agents/codex-acp"');
    expect(table).toContain('preload: "agents/node/citrate/preload.cjs"');
  });

  it("writes only the pinned entry and LICENSE", () => {
    const root = mk();
    const t = tgz("// entry\n");
    const row = { id: "codex", url: "https://registry.npmjs.org/x/-/x-1.0.0.tgz", sha256: t.sha, entry: "dist/index.js", entrySha256: sha("// entry\n"), dir: "src-tauri/agents/x" };
    stageRow(root, row, t.bytes);
    const dest = path.join(root, "src-tauri/agents/x");
    expect(fs.readFileSync(path.join(dest, "dist/index.js"), "utf8")).toBe("// entry\n");
    expect(fs.existsSync(path.join(dest, "LICENSE"))).toBe(true);
    expect(fs.existsSync(path.join(dest, "extra.js"))).toBe(false);
  });

  it("refuses a tarball or an entry that is not the pinned one, and writes nothing", () => {
    const root = mk();
    const t = tgz("// entry\n");
    const row = { id: "codex", url: "https://registry.npmjs.org/x/-/x-1.0.0.tgz", sha256: t.sha, entry: "dist/index.js", entrySha256: sha("// entry\n"), dir: "src-tauri/agents/x" };
    expect(() => stageRow(root, { ...row, sha256: "0".repeat(64) }, t.bytes)).toThrow(/nothing staged/);
    expect(() => stageRow(root, { ...row, entrySha256: "1".repeat(64) }, t.bytes)).toThrow(/dist\/index.js has sha256 .* nothing staged/);
    expect(fs.existsSync(path.join(root, "src-tauri/agents/x"))).toBe(false);
  });
});
