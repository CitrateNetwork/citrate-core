// @vitest-environment node
//
// L0-WP01q: a dev-only crate under crates/ (L1's ACP test agent, `crates/citrate-acp-test-agent`)
// is something tests build and no bundle ships. No workspace member may take it as a normal or a
// build dependency (a `[dev-dependencies]` entry is the only way in), and the crate itself is
// `publish = false`. The crate does not exist yet; L1 moves its test agent there. Until then the
// tree check passes with nothing to check, and the synthetic cases below show the checker refuses.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "..");

/** Crates under crates/ that only tests may depend on. */
export const DEV_ONLY = ["citrate-acp-test-agent"];

/** `[section]` headers that are not dev-only: dependencies, build-dependencies, and their
 * `[target.'cfg(..)'.*]` forms, and a single-crate `[dependencies.<name>]` table. */
function isShippingSection(header) {
  const h = header.replace(/\s+/g, "");
  return /^(target\..+\.)?(dependencies|build-dependencies)(\..+)?$/.test(h);
}

/** Every `<file>: <crate>` where a shipping dependency section of `toml` names a dev-only crate. */
export function devOnlyViolations(file, toml) {
  const out = [];
  let section = "";
  for (const raw of toml.split("\n")) {
    const line = raw.replace(/#.*$/, "").trim();
    const header = /^\[([^\]]+)\]$/.exec(line);
    if (header) {
      section = header[1];
      // `[dependencies.citrate-acp-test-agent]` names the crate in the header itself.
      for (const name of DEV_ONLY) {
        if (isShippingSection(section) && section.replace(/["'\s]/g, "").endsWith(`.${name}`)) {
          out.push(`${file}: ${name} in [${section}]`);
        }
      }
      continue;
    }
    if (!isShippingSection(section)) continue;
    for (const name of DEV_ONLY) {
      // `name = ..`, `"name" = ..`, or another key with `package = "name"` (a renamed dependency).
      const key = new RegExp(`^["']?${name}["']?\\s*=`);
      const pkg = new RegExp(`package\\s*=\\s*["']${name}["']`);
      if (key.test(line) || pkg.test(line)) out.push(`${file}: ${name} in [${section}]`);
    }
  }
  return out;
}

/** The manifests of every workspace member: the root's listed members, and each crates/* dir. */
function memberManifests() {
  const fixed = ["src-tauri", "kit", "templates/renderer", "components"];
  const crates = fs
    .readdirSync(path.join(repoRoot, "crates"), { withFileTypes: true })
    .filter((e) => e.isDirectory())
    .map((e) => `crates/${e.name}`);
  return [...fixed, ...crates]
    .map((d) => `${d}/Cargo.toml`)
    .filter((f) => fs.existsSync(path.join(repoRoot, f)));
}

describe("dev-only crates (L0-WP01q)", () => {
  it("refuses a dev-only crate in every shipping dependency form", () => {
    for (const toml of [
      '[dependencies]\ncitrate-acp-test-agent = { path = "../crates/citrate-acp-test-agent" }\n',
      '[build-dependencies]\n"citrate-acp-test-agent" = { path = "x" }\n',
      "[target.'cfg(unix)'.dependencies]\ncitrate-acp-test-agent = { path = \"x\" }\n",
      '[dependencies]\nagent = { package = "citrate-acp-test-agent", path = "x" }\n',
      '[dependencies.citrate-acp-test-agent]\npath = "x"\n',
      '[target."cfg(windows)".build-dependencies]\ncitrate-acp-test-agent = "0.1"\n',
    ]) {
      expect(devOnlyViolations("x/Cargo.toml", toml), toml).toHaveLength(1);
    }
  });

  it("takes a dev-dependency, and other crates anywhere", () => {
    for (const toml of [
      '[dev-dependencies]\ncitrate-acp-test-agent = { path = "../crates/citrate-acp-test-agent" }\n',
      "[target.'cfg(unix)'.dev-dependencies]\ncitrate-acp-test-agent = { path = \"x\" }\n",
      '[dependencies]\ncitrate-acp-host = { path = "../crates/citrate-acp-host" }\n',
      '[dependencies]\n# citrate-acp-test-agent = { path = "x" }\n',
    ]) {
      expect(devOnlyViolations("x/Cargo.toml", toml), toml).toEqual([]);
    }
  });

  it("no workspace member ships a dev-only crate", () => {
    const manifests = memberManifests();
    expect(manifests).toContain("src-tauri/Cargo.toml");
    const found = manifests.flatMap((f) =>
      devOnlyViolations(f, fs.readFileSync(path.join(repoRoot, f), "utf8")),
    );
    expect(found).toEqual([]);
  });

  it("a dev-only crate that exists is publish = false", () => {
    for (const name of DEV_ONLY) {
      const f = path.join(repoRoot, "crates", name, "Cargo.toml");
      if (!fs.existsSync(f)) continue;
      expect(fs.readFileSync(f, "utf8"), name).toMatch(/^publish\s*=\s*false\s*$/m);
    }
  });
});
