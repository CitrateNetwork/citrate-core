// @vitest-environment node
// L6-WP08b: the Citrate subregistry builder. It reads the official MCP Registry and the reviewed
// overlay (curation.json) and writes the UNSIGNED subregistry document plus a human diff. It never
// signs: the owner signs offline with the catalog key.
//
// Run: npx vitest run tools/mcp-mirror (vitest.config.ts includes tools/**/*.test.mjs, the L0
// seam #852, so the default `npm test` and CI run it).
import { test } from "vitest";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import {
  REGISTRY_BASE,
  fetchAllServers,
  fetchCuratedServers,
  buildDocument,
  isExactPin,
  isHttpsUrl,
  readBounded,
  renderDocument,
  diffDocuments,
} from "../build.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const TOOL = path.join(HERE, "..", "build.mjs");
const ISSUED = 1_795_000_000;

function item(name, { remotes = [], packages = [], version = "1.0.0", title, description = "A server." } = {}) {
  return {
    server: { name, ...(title ? { title } : {}), description, version, remotes, packages },
    _meta: { "io.modelcontextprotocol.registry/official": { status: "active", isLatest: true } },
  };
}

// A fake registry: pages keyed by cursor (null = first page). Records every URL asked for.
function fakeFetch(pages) {
  const asked = [];
  const impl = async (url) => {
    asked.push(url);
    const cursor = new URL(url).searchParams.get("cursor");
    const page = pages[cursor ?? ""];
    if (!page) return new Response("not found", { status: 404 });
    return new Response(JSON.stringify(page), { status: 200 });
  };
  return { impl, asked };
}

const NOTION = item("com.notion/mcp", {
  remotes: [{ type: "streamable-http", url: "https://mcp.notion.com/mcp" }],
});
const FILES = item("io.github.example/files", {
  packages: [{ registryType: "npm", identifier: "@example/files-mcp", version: "0.4.2" }],
});

const CURATION = {
  entries: {
    "com.notion/mcp": {
      title: "Notion",
      trust: "verified_brand",
      reviewedAt: "2026-11-28",
      remoteUrls: ["https://mcp.notion.com/mcp"],
    },
    "io.github.example/files": {
      title: "Example files",
      trust: "curated",
      reviewedAt: "2026-11-28",
      packages: [{ registryType: "npm", identifier: "@example/files-mcp", version: "0.4.2" }],
      toolSnapshotSha256: "ab".repeat(32),
    },
  },
};

test("paginates_with_cursor", async () => {
  const { impl, asked } = fakeFetch({
    "": { servers: [NOTION], metadata: { nextCursor: "c2", count: 1 } },
    c2: { servers: [FILES], metadata: { nextCursor: "c3", count: 1 } },
    c3: { servers: [], metadata: { count: 0 } },
  });
  const all = await fetchAllServers(impl, REGISTRY_BASE);
  assert.deepEqual(
    all.map((s) => s.name),
    ["com.notion/mcp", "io.github.example/files"],
  );
  assert.equal(asked.length, 3);
  assert.ok(asked[0].startsWith("https://registry.modelcontextprotocol.io/v0.1/servers?"), asked[0]);
  assert.equal(new URL(asked[1]).searchParams.get("cursor"), "c2");
});

test("curated fetch searches each name and keeps exact matches only", async () => {
  const asked = [];
  const impl = async (url) => {
    asked.push(url);
    const u = new URL(url);
    const search = u.searchParams.get("search");
    const servers =
      search === "com.notion/mcp"
        ? [NOTION, item("com.notion/mcp-lookalike", { remotes: [{ type: "streamable-http", url: "https://x.example/mcp" }] })]
        : [FILES];
    return new Response(JSON.stringify({ servers, metadata: {} }), { status: 200 });
  };
  const got = await fetchCuratedServers(impl, ["io.github.example/files", "com.notion/mcp"], REGISTRY_BASE);
  assert.deepEqual(got.map((s) => s.name), ["com.notion/mcp", "io.github.example/files"]);
  assert.equal(new URL(asked[0]).searchParams.get("search"), "com.notion/mcp");
});

test("an inactive or older version upstream is not mirrored", async () => {
  const old = { ...NOTION, _meta: { "io.modelcontextprotocol.registry/official": { status: "active", isLatest: false } } };
  const gone = { ...FILES, _meta: { "io.modelcontextprotocol.registry/official": { status: "deleted", isLatest: true } } };
  const { impl } = fakeFetch({ "": { servers: [old, gone], metadata: {} } });
  assert.deepEqual(await fetchAllServers(impl, REGISTRY_BASE), []);
});

test("pagination stops on a repeated cursor and on a page limit", async () => {
  const loop = fakeFetch({
    "": { servers: [NOTION], metadata: { nextCursor: "a" } },
    a: { servers: [], metadata: { nextCursor: "a" } },
  });
  await assert.rejects(fetchAllServers(loop.impl, REGISTRY_BASE), /cursor repeated/);
  const bad = fakeFetch({});
  await assert.rejects(fetchAllServers(bad.impl, REGISTRY_BASE), /404/);
});

test("an oversized registry page is refused", async () => {
  const impl = async () => new Response("x".repeat(9 << 20), { status: 200 });
  await assert.rejects(fetchAllServers(impl, REGISTRY_BASE), /larger than/);
});

test("an endless streamed page is cut off at the cap, not buffered", async () => {
  let pulled = 0;
  let cancelled = false;
  const chunk = new Uint8Array(1 << 20).fill(0x20);
  const body = new ReadableStream({
    pull(c) {
      pulled += 1;
      c.enqueue(chunk);
    },
    cancel() {
      cancelled = true;
    },
  });
  const impl = async () => new Response(body, { status: 200 });
  await assert.rejects(fetchAllServers(impl, REGISTRY_BASE), /larger than/);
  assert.ok(cancelled, "the stream is cancelled at the cap");
  // 8 MiB cap with 1 MiB chunks: the read stops within a couple of chunks past it.
  assert.ok(pulled <= 11, `pulled ${pulled} chunks`);
});

test("the cap counts bytes, so a multibyte page over 8 MiB is refused", async () => {
  // 4.5 Mi two-byte characters: under 8 Mi UTF-16 units but 9 MiB of UTF-8.
  const text = JSON.stringify({ servers: [], pad: "\u00e9".repeat(4.5 * (1 << 20)) });
  assert.ok(text.length < 8 << 20 && Buffer.byteLength(text) > 8 << 20);
  await assert.rejects(readBounded(new Response(text, { status: 200 })), /larger than/);
  // A declared length over the cap is refused before reading.
  const declared = new Response("{}", { status: 200, headers: { "content-length": String(9 << 20) } });
  await assert.rejects(readBounded(declared), /larger than/);
  assert.equal(await readBounded(new Response("{\"ok\":\"\u00e9\"}", { status: 200 })), '{"ok":"\u00e9"}');
});

test("package pins follow each registry: no wildcards or dist-tags", () => {
  for (const v of ["1.2.3", "0.4.2", "1.0.0-rc.1", "1.0.0-beta.2+build.7"]) assert.ok(isExactPin("npm", v), v);
  for (const v of ["next", "beta", "canary", "1.x", "1.2.x", "1.2.*", "1", "1.2", "^1.2.0", "~1.2.0", "v1.2.3", "01.2.3", "1.2.3-01"]) {
    assert.ok(!isExactPin("npm", v), v);
  }
  for (const v of ["1.0", "2.1.0", "1.0rc1", "1.0.post1", "1.0.dev2", "1!2.0"]) assert.ok(isExactPin("pypi", v), v);
  for (const v of ["next", "1.*", "==1.0", "~=1.0", "1.0rc"]) assert.ok(!isExactPin("pypi", v), v);
  assert.ok(isExactPin("oci", `sha256:${"0a".repeat(32)}`));
  for (const v of ["1.0.0", "latest", "sha256:AB"]) assert.ok(!isExactPin("oci", v), v);

  // In the builder: an npm `next` that matches upstream exactly is still dropped.
  const next = item("com.example/next", {
    packages: [{ registryType: "npm", identifier: "@example/next", version: "next" }],
  }).server;
  const oci = item("com.example/img", {
    packages: [{ registryType: "oci", identifier: "ghcr.io/example/img", version: "1.0.0" }],
  }).server;
  const curation = {
    entries: {
      "com.example/next": {
        title: "Next",
        trust: "curated",
        reviewedAt: "2026-11-28",
        packages: [{ registryType: "npm", identifier: "@example/next", version: "next" }],
      },
      "com.example/img": {
        title: "Image",
        trust: "curated",
        reviewedAt: "2026-11-28",
        packages: [{ registryType: "oci", identifier: "ghcr.io/example/img", version: "1.0.0" }],
      },
    },
  };
  const { document, dropped } = buildDocument([next, oci], curation, { sequence: 1, issuedAt: ISSUED });
  assert.deepEqual(document.servers, []);
  for (const n of ["com.example/next", "com.example/img"]) {
    assert.match(dropped.find((d) => d.name === n).reason, /exact version/);
  }
});

test("remote URLs need a parsed DNS host", () => {
  for (const u of ["https://mcp.notion.com/mcp", "https://mcp.notion.com:8443/mcp", "https://mcp.notion.com"]) {
    assert.ok(isHttpsUrl(u), u);
  }
  for (const u of [
    "https://:443/mcp",
    "https://localhost/mcp",
    "https://127.0.0.1/mcp",
    "https://[::1]/mcp",
    "https://mcp.notion.com:0/mcp",
    "https://mcp.notion.com:/mcp",
    "https://user@mcp.notion.com/mcp",
    "https://mcp..notion.com/mcp",
    "https://mcp.notion.com\\@evil.example/",
    "https://127.0.0.0x1/mcp",
    "https://0x7f.0x1/mcp",
    "https://0177.0.0.0x1/mcp",
    "https://a.0x/mcp",
    "https://foo.localhost/mcp",
  ]) {
    assert.ok(!isHttpsUrl(u), u);
  }
});

test("package identifiers carry no selector past the pin", () => {
  const curated = (name, pkg) => ({
    title: name,
    trust: "curated",
    reviewedAt: "2026-11-28",
    packages: [pkg],
  });
  const cases = [
    { registryType: "npm", identifier: "foo@latest", version: "1.0.0" },
    { registryType: "npm", identifier: "npm:other-pkg", version: "1.0.0" },
    { registryType: "npm", identifier: "github:org/repo", version: "1.0.0" },
    { registryType: "npm", identifier: "Foo", version: "1.0.0" },
    { registryType: "pypi", identifier: "pkg@https://evil.example/x.whl", version: "1.0" },
    { registryType: "pypi", identifier: "a:b", version: "1.0" },
    { registryType: "oci", identifier: "ghcr.io/example/img:latest", version: `sha256:${"0a".repeat(32)}` },
  ];
  const upstream = [];
  const curation = { entries: {} };
  cases.forEach((pkg, i) => {
    const name = `com.example/p${i}`;
    upstream.push(item(name, { packages: [pkg] }).server);
    curation.entries[name] = curated(name, pkg);
  });
  const good = { registryType: "npm", identifier: "@example/files-mcp", version: "0.4.2" };
  upstream.push(item("com.example/good", { packages: [good] }).server);
  curation.entries["com.example/good"] = curated("com.example/good", good);
  const { document, dropped } = buildDocument(upstream, curation, { sequence: 1, issuedAt: ISSUED });
  assert.deepEqual(document.servers.map((s) => s.name), ["com.example/good"]);
  assert.equal(dropped.length, cases.length);
  for (const d of dropped) assert.match(d.reason, /not a supported registry package/);
});

test("offline input is filtered like the live registry: deleted and older records are not mirrored", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "mcp-mirror-offline-"));
  try {
    const olderNotion = {
      server: { ...NOTION.server, version: "0.9.0", remotes: [{ type: "streamable-http", url: "https://old.notion.example/mcp" }] },
      _meta: { "io.modelcontextprotocol.registry/official": { status: "active", isLatest: false } },
    };
    const deletedFiles = {
      ...FILES,
      _meta: { "io.modelcontextprotocol.registry/official": { status: "deleted", isLatest: true } },
    };
    const up = path.join(dir, "upstream.json");
    // The older record comes first: it must neither be mirrored nor hide the latest one.
    fs.writeFileSync(up, JSON.stringify({ servers: [olderNotion, NOTION, deletedFiles] }));
    const cur = path.join(dir, "curation.json");
    fs.writeFileSync(cur, JSON.stringify(CURATION));
    const out = path.join(dir, "out");
    execFileSync(process.execPath, [
      TOOL, "--from-file", up, "--curation", cur, "--sequence", "1", "--issued-at", String(ISSUED), "--out", out,
    ]);
    const doc = JSON.parse(fs.readFileSync(path.join(out, "mcp-subregistry.json"), "utf8"));
    assert.deepEqual(doc.servers.map((s) => s.name), ["com.notion/mcp"]);
    assert.equal(doc.servers[0].version, "1.0.0");
    const diff = fs.readFileSync(path.join(out, "mcp-subregistry.diff.txt"), "utf8");
    assert.match(diff, /^! io\.github\.example\/files: not listed upstream/m);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("two latest records under one name are dropped, never resolved by order", () => {
  const twin = item("com.notion/mcp", {
    version: "1.0.1",
    remotes: [{ type: "streamable-http", url: "https://mcp.notion.com/mcp" }],
  }).server;
  const { document, dropped } = buildDocument([NOTION.server, twin, FILES.server], CURATION, {
    sequence: 1,
    issuedAt: ISSUED,
  });
  assert.deepEqual(document.servers.map((s) => s.name), ["io.github.example/files"]);
  assert.match(dropped.find((d) => d.name === "com.notion/mcp").reason, /more than one/);
});

test("keeps_only_entries_with_https_remotes_or_pinned_packages", () => {
  const upstream = [
    NOTION.server,
    item("com.example/plain-http", { remotes: [{ type: "streamable-http", url: "http://example.com/mcp" }] }).server,
    item("com.example/latest", {
      packages: [{ registryType: "npm", identifier: "@example/latest", version: "latest" }],
    }).server,
    item("com.example/range", {
      packages: [{ registryType: "pypi", identifier: "example", version: "^1.2" }],
    }).server,
    item("com.example/ws", { remotes: [{ type: "websocket", url: "https://example.com/ws" }] }).server,
  ];
  const curation = { entries: { ...CURATION.entries } };
  for (const n of ["com.example/plain-http", "com.example/latest", "com.example/range", "com.example/ws"]) {
    curation.entries[n] = { title: n, trust: "curated", reviewedAt: "2026-11-28" };
  }
  curation.entries["com.example/plain-http"].remoteUrls = ["http://example.com/mcp"];
  curation.entries["com.example/ws"].remoteUrls = ["https://example.com/ws"];
  curation.entries["com.example/latest"].packages = [{ registryType: "npm", identifier: "@example/latest", version: "latest" }];
  curation.entries["com.example/range"].packages = [{ registryType: "pypi", identifier: "example", version: "^1.2" }];
  const { document, dropped } = buildDocument(upstream, curation, { sequence: 1, issuedAt: ISSUED });
  assert.deepEqual(
    document.servers.map((s) => s.name),
    ["com.notion/mcp"],
  );
  for (const n of ["com.example/plain-http", "com.example/latest", "com.example/range", "com.example/ws"]) {
    assert.ok(dropped.some((d) => d.name === n), `${n} dropped`);
  }
  for (const s of document.servers) {
    for (const r of s.remotes) assert.ok(r.url.startsWith("https://"));
  }
});

test("only curated names are mirrored, with the Citrate curation record", () => {
  const upstream = [NOTION.server, FILES.server, item("com.unknown/server", {
    remotes: [{ type: "streamable-http", url: "https://unknown.example/mcp" }],
  }).server];
  const { document } = buildDocument(upstream, CURATION, { sequence: 3, issuedAt: ISSUED });
  assert.deepEqual(
    document.servers.map((s) => s.name),
    ["com.notion/mcp", "io.github.example/files"],
  );
  const notion = document.servers[0];
  assert.deepEqual(notion._meta, {
    "ai.citrate/curation": { trust: "verified_brand", reviewedAt: "2026-11-28" },
  });
  assert.equal(notion.title, "Notion");
  const files = document.servers[1];
  assert.equal(files._meta["ai.citrate/curation"].toolSnapshotSha256, "ab".repeat(32));
  assert.deepEqual(files.packages, [{ registryType: "npm", identifier: "@example/files-mcp", version: "0.4.2" }]);
  assert.equal(document.schema, 1);
  assert.equal(document.sequence, 3);
  assert.equal(document.issued_at, ISSUED);
  assert.ok(document.expires_at > ISSUED && document.expires_at - ISSUED <= 31 * 86400);
});

test("url_change_drops_trust", () => {
  const moved = item("com.notion/mcp", {
    remotes: [{ type: "streamable-http", url: "https://mcp.notion-new.example/mcp" }],
  }).server;
  const { document, dropped } = buildDocument([moved, FILES.server], CURATION, { sequence: 2, issuedAt: ISSUED });
  assert.ok(!document.servers.some((s) => s.name === "com.notion/mcp"), "a moved server is not mirrored");
  const d = dropped.find((x) => x.name === "com.notion/mcp");
  assert.match(d.reason, /remote URL changed/);
  // A package version bump is the same: it needs a new review.
  const bumped = item("io.github.example/files", {
    packages: [{ registryType: "npm", identifier: "@example/files-mcp", version: "0.5.0" }],
  }).server;
  const r2 = buildDocument([NOTION.server, bumped], CURATION, { sequence: 2, issuedAt: ISSUED });
  assert.match(r2.dropped.find((x) => x.name === "io.github.example/files").reason, /package changed/);
});

test("a curation record with an unknown trust value is refused", () => {
  const bad = { entries: { "com.notion/mcp": { ...CURATION.entries["com.notion/mcp"], trust: "registry_unreviewed" } } };
  assert.throws(() => buildDocument([NOTION.server], bad, { sequence: 1, issuedAt: ISSUED }), /trust/);
});

test("output_is_deterministic", () => {
  const a = renderDocument(
    buildDocument([FILES.server, NOTION.server], CURATION, { sequence: 5, issuedAt: ISSUED }).document,
  );
  const b = renderDocument(
    buildDocument([NOTION.server, FILES.server], CURATION, { sequence: 5, issuedAt: ISSUED }).document,
  );
  assert.equal(a, b);
  assert.ok(a.endsWith("\n"));
  // Key order is fixed, so the bytes the owner signs never depend on the upstream order.
  assert.ok(a.indexOf('"schema"') < a.indexOf('"sequence"'));
  assert.ok(a.indexOf('"sequence"') < a.indexOf('"servers"'));
});

test("the diff names added, removed and changed servers", () => {
  const prev = buildDocument([NOTION.server], CURATION, { sequence: 1, issuedAt: ISSUED }).document;
  const next = buildDocument([FILES.server], CURATION, { sequence: 2, issuedAt: ISSUED }).document;
  const text = diffDocuments(prev, next, [{ name: "com.notion/mcp", reason: "remote URL changed" }]);
  assert.match(text, /^\+ io\.github\.example\/files/m);
  assert.match(text, /^- com\.notion\/mcp/m);
  assert.match(text, /^! com\.notion\/mcp: remote URL changed/m);
});

test("the sequence must go up from the previous document", () => {
  const prev = buildDocument([NOTION.server], CURATION, { sequence: 4, issuedAt: ISSUED }).document;
  assert.throws(
    () => buildDocument([NOTION.server], CURATION, { sequence: 4, issuedAt: ISSUED, previous: prev }),
    /sequence/,
  );
});

test("never_signs", () => {
  const src = fs.readFileSync(TOOL, "utf8");
  for (const word of ["minisign", "createSign", "privateKey", "secretKey", "signSync", ".minisig", "generateKeyPair"]) {
    assert.ok(!src.includes(word), `build.mjs mentions ${word}`);
  }
  // The CLI writes the document and the diff, nothing else.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "mcp-mirror-"));
  try {
    const up = path.join(dir, "upstream.json");
    fs.writeFileSync(up, JSON.stringify({ servers: [NOTION, FILES] }));
    const cur = path.join(dir, "curation.json");
    fs.writeFileSync(cur, JSON.stringify(CURATION));
    const out = path.join(dir, "out");
    execFileSync(process.execPath, [
      TOOL, "--from-file", up, "--curation", cur, "--sequence", "1", "--issued-at", String(ISSUED), "--out", out,
    ]);
    assert.deepEqual(fs.readdirSync(out).sort(), ["mcp-subregistry.diff.txt", "mcp-subregistry.json"]);
    const doc = JSON.parse(fs.readFileSync(path.join(out, "mcp-subregistry.json"), "utf8"));
    assert.equal(doc.servers.length, 2);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("the checked-in curation overlay is valid", () => {
  const cur = JSON.parse(fs.readFileSync(path.join(HERE, "..", "curation.json"), "utf8"));
  // Building over an empty upstream validates every record without network.
  assert.doesNotThrow(() => buildDocument([], cur, { sequence: 1, issuedAt: ISSUED }));
  for (const [name, c] of Object.entries(cur.entries)) {
    assert.match(name, /^[A-Za-z0-9][A-Za-z0-9.-]*\/[A-Za-z0-9._-]+$/);
    assert.ok(["verified_brand", "curated"].includes(c.trust), name);
    for (const u of c.remoteUrls ?? []) assert.ok(isHttpsUrl(u), `${name}: ${u}`);
    for (const p of c.packages ?? []) assert.ok(isExactPin(p.registryType, p.version), `${name}: ${p.version}`);
  }
});

// L6-WP08 step 2 (weekly CI run): registry text in an error never starts a line, so a CI log cannot
// read it as a workflow command (`::error::`, `::add-mask::`).
test("registry text in errors stays on one line", async () => {
  const loop = fakeFetch({
    "": { servers: [], metadata: { nextCursor: "a\n::error::injected" } },
    "a\n::error::injected": { servers: [], metadata: { nextCursor: "a\n::error::injected" } },
  });
  await assert.rejects(fetchAllServers(loop.impl, REGISTRY_BASE), (e) => {
    assert.match(e.message, /cursor repeated/);
    assert.ok(!/[\r\n]/.test(e.message), e.message);
    return true;
  });
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "mcp-mirror-err-"));
  const bad = path.join(dir, "upstream.json");
  fs.writeFileSync(bad, '{"servers": [\n::error::injected\n');
  let stderr = "";
  try {
    execFileSync(process.execPath, [TOOL, "--sequence", "1", "--out", path.join(dir, "out"), "--from-file", bad], {
      stdio: ["ignore", "ignore", "pipe"],
    });
  } catch (e) {
    stderr = String(e.stderr);
  }
  assert.match(stderr, /^mcp-mirror: /);
  assert.equal(stderr.split("\n").filter((l) => l !== "").length, 1, stderr);
  assert.ok(!/^::/m.test(stderr), stderr);
  fs.rmSync(dir, { recursive: true, force: true });
});
