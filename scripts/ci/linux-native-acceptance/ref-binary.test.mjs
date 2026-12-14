// @vitest-environment node
//
// L0-WP24i: after an update, the acceptance harness hashes each running sidecar against the new
// package. The AppImage ships llama-server twice: usr/bin/llama-server (the externalBin, rpath-patched
// by the AppImage bundler) and usr/lib/Citrate Core/llama/llama-server (the llama runtime the app
// actually starts). Comparing every sidecar with usr/bin/<name> failed the update check on a correct
// package (release.yml run 48464134103: "llama-server runs dadc3167, new package has 32c17e77").
// The reference is the file at the SAME path inside the new package's tree.
import { describe, expect, it } from "vitest";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const lib = path.join(path.dirname(fileURLToPath(import.meta.url)), "ref-binary.sh");
const refBinary = (...args) => {
  try {
    return execFileSync("bash", ["-c", `. "$0"; ref_binary "$@"`, lib, ...args], { encoding: "utf8" }).trim();
  } catch {
    return null; // non-zero exit: not inside a package tree
  }
};

describe("ref_binary", () => {
  const REF = "/w/ref-appimage-to/squashfs-root";
  it("maps an AppImage sidecar to the same path in the reference tree", () => {
    expect(refBinary("appimage", "/tmp/appimage_extracted_37e96d5fa5/usr/bin/citrate", REF)).toBe(`${REF}/usr/bin/citrate`);
  });
  it("maps the llama runtime to its own path, not usr/bin/llama-server", () => {
    expect(refBinary("appimage", "/tmp/appimage_extracted_37e96d5fa5/usr/lib/Citrate Core/llama/llama-server", REF)).toBe(
      `${REF}/usr/lib/Citrate Core/llama/llama-server`,
    );
  });
  it("maps a mounted AppImage (squashfs-root) too", () => {
    expect(refBinary("appimage", "/x/squashfs-root/usr/bin/hermes", REF)).toBe(`${REF}/usr/bin/hermes`);
  });
  it("maps a deb sidecar inside the dpkg root, whatever the root's mount path", () => {
    expect(refBinary("deb", "/mnt/work/root-deb/usr/lib/Citrate Core/llama/llama-server", "/w/root-deb")).toBe(
      "/w/root-deb/usr/lib/Citrate Core/llama/llama-server",
    );
    expect(refBinary("deb", "/mnt/work/root-deb/usr/bin/ipfs (deleted)", "/w/root-deb")).toBe("/w/root-deb/usr/bin/ipfs");
  });
  it("refuses an executable outside the package tree, or a path that climbs out", () => {
    expect(refBinary("appimage", "/usr/bin/llama-server", REF)).toBeNull();
    expect(refBinary("deb", "/opt/old/usr/bin/citrate", "/w/root-deb")).toBeNull();
    expect(refBinary("deb", "/mnt/work/root-deb/usr/../../etc/x", "/w/root-deb")).toBeNull();
  });
});

// The inner side runs from a copy of the harness in the run dir (linux-native-acceptance.sh, the
// cp list after "runs from a copy of the harness"); every helper the script sources from $HERE must
// be in that copy, or the inner run cannot load it (release.yml run 48475935000: "ref-binary.sh: No
// such file or directory", then "ref_binary: command not found").
describe("harness copy", () => {
  const script = fs.readFileSync(path.join(path.dirname(lib), "..", "linux-native-acceptance.sh"), "utf8");
  const sourced = [...script.matchAll(/^\s*\.\s+"\$HERE\/([^"]+)"/gm)].map((m) => m[1]);
  const copyBlock = script.slice(script.indexOf('mkdir -p "$RUN/harness/scripts/ci/lib"'), script.indexOf("|| return 2", script.indexOf('mkdir -p "$RUN/harness/scripts/ci/lib"')));
  it("sources ref-binary.sh", () => expect(sourced).toContain("ref-binary.sh"));
  it.each(sourced)("copies the sourced helper %s into the run's harness", (f) => expect(copyBlock).toContain(`"$HERE/${f}"`));
  it("stops when a sourced helper is missing", () => {
    expect(script).toMatch(/^\. "\$HERE\/ref-binary\.sh" \|\| \{[^\n]*exit 2; \}$/m);
  });
});
