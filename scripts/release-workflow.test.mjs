// @vitest-environment node
//
// Lint of .github/workflows/release.yml beyond the pins (component-pins.mjs check covers staging,
// the dry-run guards and the GitHub-release upload ban). Each case is one review finding on #608:
// the chain read token never reaches a step that builds third-party code, the tag is checked
// before anything is signed, a manual release builds the tag it names, the workflow artifacts are
// short-lived, and each job writes its updater-feed fragment. Plain text, no YAML dependency.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { workflowSteps } from "./component-pins.mjs";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const wf = fs.readFileSync(path.join(repo, ".github", "workflows", "release.yml"), "utf8");
const windowsWf = fs.readFileSync(path.join(repo, ".github", "workflows", "release-windows.yml"), "utf8");
const ci = fs.readFileSync(path.join(repo, ".github", "workflows", "ci.yml"), "utf8");

/** { name: text } for each job under `jobs:` (a job starts at a two-space `name:` key). */
function jobs(text) {
  const body = text.slice(text.indexOf("\njobs:\n") + 7);
  const out = {};
  const re = /^ {2}([a-z0-9-]+):\n/gm;
  const marks = [...body.matchAll(re)];
  marks.forEach((m, i) => {
    out[m[1]] = body.slice(m.index, i + 1 < marks.length ? marks[i + 1].index : body.length);
  });
  return out;
}
const J = jobs(wf);
const NAMES = ["release-macos-arm", "release-linux-aarch64"];
// LQ-WP15: the jobs that accept a build job's own packages (reusable linux-native-acceptance.yml).
const ACCEPTANCE = ["acceptance-linux-aarch64", "acceptance-macos", "acceptance-macos-smoke"];
const stepName = (s) => (/name: (.*)/.exec(s) || [])[1] || s.split("\n")[0].trim();
const SIGNING = /secrets\.(TAURI_SIGNING|APPLE_|KEYCHAIN|OP_SERVICE_ACCOUNT_TOKEN)|steps\.op\.outputs\./;
const CHECKOUT_REF = "ref: ${{ github.event_name == 'workflow_dispatch' && inputs.dry_run != true && format('refs/tags/{0}', inputs.tag) || github.ref }}";
const expandPowerShellString = (text, variables) =>
  text.replace(/\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)/g, (_, braced, bare) => variables[braced ?? bare] ?? "");

describe("release-windows.yml unsigned updater handoff", () => {
  const overlay = JSON.parse(fs.readFileSync(path.join(repo, "src-tauri", "tauri.bundle-windows.conf.json"), "utf8"));

  it("commits updater artifact intent but keeps hosted CI unsigned and non-publishing", () => {
    expect(overlay.bundle.createUpdaterArtifacts).toBe(true);
    expect(windowsWf).toMatch(/^permissions:\n  contents: read$/m);
    expect(windowsWf).toContain("npx tauri build --no-sign");
    expect(windowsWf).toContain(`--config '{"bundle":{"createUpdaterArtifacts":false}}'`);
    expect(windowsWf).not.toMatch(/gh release (create|upload|edit)|s3api put-object|TAURI_SIGNING_PRIVATE_KEY/);
  });

  it("collects exactly one NSIS exe into the canonical name and writes its bound JSON provenance", () => {
    expect(windowsWf).toContain("$setup = @(Get-ChildItem $nsis -Filter \"*.exe\" -File)");
    expect(windowsWf).toContain('if ($setup.Count -ne 1)');
    const expectedSetup = /\$expectedSetup = "([^"]+)"/.exec(windowsWf);
    expect(expectedSetup).not.toBeNull();
    expect(expandPowerShellString(expectedSetup[1], { V: "0.5.9" })).toBe("Citrate Core_0.5.9_x64-setup.exe");
    expect(windowsWf).toContain('if ($setup[0].Name -ne $expectedSetup)');
    expect(windowsWf).toContain('$inst = "Citrate-Core-windows-x86_64-setup.exe"');
    expect(windowsWf).toContain('$manifest = "$inst.provenance.json"');
    for (const field of ["version", "commit", "runId", "runAttempt", "target", "filename", "sha256", "stage", "sidecarsRun", "unpinned"]) {
      expect(windowsWf).toContain(`${field} =`);
    }
    // REVIEWER-4 on #1605: the record says how the sidecars were staged, so release-local can
    // refuse a probe (dry_run_stage build), reused sidecars, or sidecars with no Windows pin.
    expect(windowsWf).toContain("stage = $env:STAGE");
    expect(windowsWf).toContain("sidecarsRun = [string]$env:REUSE_SIDECARS_RUN");
    expect(windowsWf).toContain("unpinned = @(");
    expect(windowsWf).toContain('echo "UNPINNED_SIDECARS=');
    expect(windowsWf).toContain("runId = [long]$env:GITHUB_RUN_ID");
    expect(windowsWf).toContain("runAttempt = [int]$env:GITHUB_RUN_ATTEMPT");
    expect(windowsWf).toContain("[ordered]@{");
    expect(windowsWf).toContain("ConvertTo-Json -Compress");
    expect(windowsWf).not.toContain(".nsis.zip");
    expect(windowsWf).toMatch(/path: \|\n\s+out\/Citrate-Core-windows-x86_64-setup\.exe\n\s+out\/Citrate-Core-windows-x86_64-setup\.exe\.provenance\.json/);
  });

  it("smoke-tests the exact canonical handoff rather than a wildcard-selected installer", () => {
    expect(windowsWf).toContain('$setup = Join-Path "$env:RUNNER_TEMP\\pkg" "Citrate-Core-windows-x86_64-setup.exe"');
    expect(windowsWf).toContain("-Installer $setup");
    expect(windowsWf).not.toMatch(/Get-ChildItem[^\n]*Citrate-Core_\*/);
  });

  it("verifies installer provenance before install and labels reused bundles as bring-up", () => {
    const smoke = jobs(windowsWf).smoke;
    const verify = smoke.indexOf("- name: Verify installer provenance before install");
    const install = smoke.indexOf("- name: Install, launch, check the node, quit, uninstall");
    expect(verify).toBeGreaterThan(0);
    expect(verify).toBeLessThan(install);
    const step = smoke.slice(verify, install);
    expect(step).toContain("Get-FileHash -LiteralPath $setup -Algorithm SHA256");
    for (const field of ["filename", "sha256", "target", "version", "commit", "runId", "runAttempt", "stage", "sidecarsRun", "unpinned"]) {
      expect(step).toContain(`$manifest.${field}`);
    }
    expect(step).toContain("$manifest.stage -cne $env:STAGE");
    expect(step).toContain("$manifest.sidecarsRun -cne [string]$env:REUSE_SIDECARS_RUN");
    expect(step).toContain("probe; not a release candidate");
    expect(step).toContain("$env:GITHUB_SHA");
    expect(step).toContain("$env:GITHUB_RUN_ID");
    expect(step).toContain("$env:GITHUB_RUN_ATTEMPT");
    expect(step).toContain("src-tauri/tauri.conf.json");
    expect(step).toContain("bring-up reuse; not exact RC acceptance");
    expect(smoke).toContain("src-tauri/tauri.conf.json");
    expect(step).toContain("if ($env:REUSE_BUNDLE) {");
    expect(step).toContain("$manifest.runId -cne $env:REUSE_BUNDLE");
    expect(step).toContain("$manifest.sha256 -cne $actual");
    expect(step).toContain("$manifest.version -cne $expectedVersion");
    expect(step).toContain("$manifest.commit -cne $env:GITHUB_SHA");
    expect(step).toContain("$manifest.runAttempt -cne $env:GITHUB_RUN_ATTEMPT");
    // A singleton JSON array can make PowerShell's -cne yield an empty (false) collection.
    expect(step).toContain("$manifest -isnot [pscustomobject]");
    expect(step).toContain("ConvertFrom-Json -NoEnumerate");
    expect(step).toContain("$manifest.$field -isnot [string]");
    expect(step).toContain("$manifest.$field -isnot [long]");
    expect(step).toContain("$manifest.$field -isnot [int]");
    expect(step).toContain("$expectedKeys");
  });

  it("runs the Windows provenance negative fixtures before downloading an installer", () => {
    const smoke = jobs(windowsWf).smoke;
    const fixture = smoke.indexOf("- name: Test installer provenance with dummy bytes");
    const download = smoke.indexOf("- uses: actions/download-artifact@");
    expect(fixture).toBeGreaterThan(0);
    expect(fixture).toBeLessThan(download);
    expect(smoke).toContain("scripts/ci/test-windows-installer-provenance.ps1");
    const pushPaths = windowsWf.slice(windowsWf.indexOf("  push:\n"), windowsWf.indexOf("\npermissions:"));
    expect(pushPaths).toContain('"scripts/ci/test-windows-installer-provenance.ps1"');
  });

  it("rechecks Windows packaging when either Tauri bundle input changes", () => {
    const pushPaths = windowsWf.slice(windowsWf.indexOf("  push:\n"), windowsWf.indexOf("\npermissions:"));
    expect(pushPaths).toContain('"src-tauri/tauri.conf.json"');
    expect(pushPaths).toContain('"src-tauri/tauri.bundle-windows.conf.json"');
  });

  it("rechecks pinned Windows staging when the runtime digest manifest changes", () => {
    const pushPaths = windowsWf.slice(windowsWf.indexOf("  push:\n"), windowsWf.indexOf("\npermissions:"));
    expect(windowsWf).toContain("verify-runtime-deps.sh src-tauri/runtime-deps.sha256");
    expect(pushPaths).toContain('"src-tauri/runtime-deps.sha256"');
  });

  it("rechecks every directly invoked Windows staging and smoke input", () => {
    const pushPaths = windowsWf.slice(windowsWf.indexOf("  push:\n"), windowsWf.indexOf("\npermissions:"));
    const directInputs = [
      "scripts/windows-pinned-names.mjs", "scripts/network-cut.py", "release/network-cut.json",
      "scripts/check-network-profile.sh", "scripts/ci/verify-runtime-deps.sh",
      "scripts/stage-skills-bundle.mjs", "scripts/stage-knowledge-corpus.mjs",
      "scripts/check-staged-corpus.mjs", "scripts/third-party-notices.mjs",
      "scripts/licence-inventory.mjs", "package.json", "package-lock.json",
    ];
    for (const input of directInputs) expect(pushPaths, input).toContain(`"${input}"`);
    expect(windowsWf).toContain("- run: npm ci");
  });

  it("grants Actions read only to jobs that can download artifacts from another run", () => {
    const winJobs = jobs(windowsWf);
    for (const name of ["bundle", "smoke"]) {
      expect(winJobs[name], name).toMatch(/^ {4}permissions:\n {6}contents: read\n {6}actions: read$/m);
    }
    expect(windowsWf).not.toMatch(/actions: write/);
  });

  // core #1764: the shared /MT llama build crashed every GGUF load (0xC0000409); only the static
  // tiers ship, and the installed package must load a GGUF before a candidate passes (#1766).
  it("ships only the static llama tiers and loads a GGUF from the installed package", () => {
    const winJobs = jobs(windowsWf);
    expect(winJobs.llama).toContain("build-llama-windows.ps1 -Src llama.cpp -Tier portable");
    expect(winJobs.llama).toContain("build-llama-windows.ps1 -Src llama.cpp -Tier haswell");
    expect(winJobs.llama).not.toMatch(/BUILD_SHARED_LIBS=ON|GGML_BACKEND_DL=ON/);
    expect(winJobs.smoke).toContain("-LlamaLoadScript");
    expect(winJobs.smoke).toContain("scripts/ci/windows-llama-load.ps1");
    expect(winJobs.smoke).toMatch(/-LlamaModelSha256 [0-9a-f]{64}/);
    const pushPaths = windowsWf.slice(windowsWf.indexOf("  push:\n"), windowsWf.indexOf("\npermissions:"));
    for (const p of ["scripts/ci/windows-llama-load.ps1", "scripts/ci/build-llama-windows.ps1", "scripts/ci/windows-update-over.ps1"]) {
      expect(pushPaths, p).toContain(`"${p}"`);
    }
  });

  // core #777: the rolling update job hands over the way tauri-plugin-updater 2.10.1 does on Windows.
  it("keeps the rolling update gate on the published 0.6.9 installer", () => {
    const update = jobs(windowsWf).update;
    expect(update).toContain("OLD_URL: https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater/v0.6.9/Citrate-Core-windows-x86_64-setup.exe");
    expect(update).toContain("OLD_SHA256: 720e6326b760fe7484db830811448a73e0a9fd0b39697bb2937f3519f576942c");
    expect(update).not.toContain("/v0.6.2/");
    expect(update).toContain("sha256sum -c -");
    expect(update).toContain("scripts/ci/windows-update-over.ps1");
    expect(update).toMatch(/^ {4}permissions:\n {6}contents: read\n {6}actions: read$/m);
    const script = fs.readFileSync(path.join(repo, "scripts", "ci", "windows-update-over.ps1"), "utf8");
    expect(script).toContain("-ArgumentList '/P', '/R', '/UPDATE', '/ARGS'");
  });

  it("updates the published 0.6.2 install in place with the updater's NSIS arguments", () => {
    const legacy = jobs(windowsWf)["legacy-llama-cleanup"];
    const update = jobs(windowsWf).update;
    expect(legacy).toBeDefined();
    expect(legacy).toContain("    needs: [plan, bundle, network]");
    expect(/^ {4}if: .*$/m.exec(legacy)?.[0]).toBe(/^ {4}if: .*$/m.exec(update)?.[0]);
    expect(legacy).toContain("    runs-on: windows-2022");
    expect(legacy).not.toMatch(/^ {4}strategy:/m);
    expect(legacy).toMatch(/^ {4}permissions:\n {6}contents: read\n {6}actions: read$/m);
    expect(legacy).toContain("OLD_URL: https://citrate-cdn.nyc3.cdn.digitaloceanspaces.com/downloads/updater/v0.6.2/Citrate-Core-windows-x86_64-setup.exe");
    expect(legacy).toContain("OLD_SHA256: 991c14d82cd37a16c24b1781ee6fb845259a8faad0db4f8678a014abc1b1f8b7");
    expect(legacy).toContain("sha256sum -c -");
    expect(legacy).toContain("Get-FileHash $new -Algorithm SHA256");
    expect(legacy).toContain("-cne $manifest.sha256");
    expect(legacy).toContain("scripts/ci/windows-update-over.ps1");
    const script = fs.readFileSync(path.join(repo, "scripts", "ci", "windows-update-over.ps1"), "utf8");
    expect(script).toContain("-ArgumentList '/P', '/R', '/UPDATE', '/ARGS'");
    expect(legacy).toContain("-Evidence \"$env:GITHUB_WORKSPACE\\legacy-llama-cleanup-evidence\"");
    expect(legacy).toContain("name: legacy-llama-cleanup-windows-2022-${{ env.LABEL }}");
    expect(legacy).toContain("path: legacy-llama-cleanup-evidence");
  });

  it("fails update-in-place acceptance when any llama DLL remains", () => {
    const script = fs.readFileSync(path.join(repo, "scripts", "ci", "windows-update-over.ps1"), "utf8");
    expect(script).toContain("$Facts.staleLlamaDlls = $stale");
    expect(script).toMatch(/Check 'no stale llama DLLs remain' \(\$stale\.Count -eq 0\)/);
    expect(script).toContain("none remain in llama\\ after the update");
  });

  it("deletes only the verified 0.6.2 llama DLL payload after install", () => {
    const hooks = fs.readFileSync(path.join(repo, "src-tauri", "windows", "installer-hooks.nsh"), "utf8");
    const names = [
      "ggml-base.dll",
      "ggml-cpu-alderlake.dll",
      "ggml-cpu-cannonlake.dll",
      "ggml-cpu-cascadelake.dll",
      "ggml-cpu-cooperlake.dll",
      "ggml-cpu-haswell.dll",
      "ggml-cpu-icelake.dll",
      "ggml-cpu-ivybridge.dll",
      "ggml-cpu-piledriver.dll",
      "ggml-cpu-sandybridge.dll",
      "ggml-cpu-sapphirerapids.dll",
      "ggml-cpu-skylakex.dll",
      "ggml-cpu-sse42.dll",
      "ggml-cpu-x64.dll",
      "ggml-cpu-zen4.dll",
      "ggml.dll",
      "llama-batched-bench-impl.dll",
      "llama-bench-impl.dll",
      "llama-cli-impl.dll",
      "llama-common.dll",
      "llama-completion-impl.dll",
      "llama-fit-params-impl.dll",
      "llama-perplexity-impl.dll",
      "llama-quantize-impl.dll",
      "llama-server-impl.dll",
      "llama.dll",
      "mtmd.dll",
    ];
    const start = hooks.indexOf("!macro NSIS_HOOK_POSTINSTALL");
    expect(start).toBeGreaterThan(0);
    const postinstall = hooks.slice(start, hooks.indexOf("!macroend", start));
    const deletes = [...postinstall.matchAll(/^\s*Delete "([^"]+)"$/gm)].map((m) => m[1]);
    expect(deletes).toEqual(names.map((name) => `$INSTDIR\\llama\\${name}`));
    expect(hooks).not.toMatch(/^\s*Delete[^\r\n]*[*?]/m);
    expect(hooks).not.toMatch(/^\s*RMDir\b/m);
  });
});

describe("release.yml jobs", () => {
  it("has exactly the macOS and Linux aarch64 jobs", () => {
    // The jobs that build (run on a runner); the acceptance jobs call a reusable workflow instead.
    expect(Object.keys(J).filter((n) => /^ {4}runs-on: /m.test(J[n])).sort()).toEqual([...NAMES].sort());
  });

  it("every other job is an acceptance job that calls a reusable workflow", () => {
    expect(Object.keys(J).filter((n) => !NAMES.includes(n)).sort()).toEqual([...ACCEPTANCE].sort());
    for (const n of ACCEPTANCE) expect(J[n]).toMatch(/^ {4}uses: \.\/\.github\/workflows\/[a-z-]+\.yml\n/m);
  });

  for (const name of NAMES) {
    describe(name, () => {
      const text = () => J[name];
      const steps = () => workflowSteps(text());

      it("reads no secret in its job-level env", () => {
        const env = /^ {4}env:\n((?: {6}.*\n)+)/m.exec(text());
        expect(env, "job env").not.toBeNull();
        expect(env[1]).not.toMatch(/secrets\./);
      });

      it("hands the chain read token only to steps that clone, never to a build", () => {
        const withToken = steps().filter((s) => s.includes("CITRATE_CHAIN_READ_TOKEN"));
        for (const s of withToken) {
          expect(stepName(s)).toMatch(/^Clone /);
          expect(s).not.toMatch(/cargo |build-component|build-sidecar|build-hermes|tauri build|npm |npx /);
        }
        expect(text()).not.toMatch(/git config --global/);
      });

      it("checks the tag right after checkout, before any step that reads a signing secret", () => {
        const s = steps();
        const check = s.findIndex((x) => stepName(x) === "Check the tag");
        expect(check).toBe(1);
        expect(s[check]).toContain("^v[0-9]+\\.[0-9]+\\.[0-9]+$");
        expect(s[check]).toMatch(/tauri\.conf\.json/);
        expect(s[check]).not.toMatch(/\$\{\{/);
        const firstSecret = s.findIndex((x) => SIGNING.test(x));
        if (firstSecret >= 0) expect(firstSecret).toBeGreaterThan(check);
      });

      it("checks out the tag a manual release names, not the dispatch ref", () => {
        expect(steps()[0]).toContain("actions/checkout@");
        expect(steps()[0]).toContain(CHECKOUT_REF);
      });

      it("can read, not write, the repository", () => {
        expect(text()).toMatch(/^ {4}permissions:\n {6}contents: read\n/m);
      });

      it("keeps its workflow artifacts at most two days", () => {
        const days = [...text().matchAll(/retention-days: (\d+)/g)].map((m) => Number(m[1]));
        expect(days.length).toBeGreaterThan(0);
        for (const d of days) expect(d).toBeLessThanOrEqual(2);
      });
    });
  }

  // 2026-11-28: signing runs in the GitHub environment `release` (required reviewer, main and v*
  // only); the Developer ID and notarization credentials come from the citrate-release vault
  // through 1password/load-secrets-action pinned by commit, never from repository secrets.
  for (const name of NAMES) {
    it(`${name} signs only in the release environment, and a dry run runs outside it`, () => {
      expect(J[name]).toContain("    environment: ${{ (github.event_name != 'workflow_dispatch' || inputs.dry_run != true) && 'release' || '' }}\n");
    });
  }

  it("has no pull_request trigger (its jobs use the release environment)", () => {
    const on = wf.slice(wf.indexOf("\non:\n"), wf.indexOf("\njobs:\n"));
    expect(on).not.toMatch(/pull_request/);
  });

  it("loads the Apple credentials from citrate-release with load-secrets-action pinned by commit", () => {
    const s = workflowSteps(J["release-macos-arm"]);
    const load = s.find((x) => x.includes("1password/load-secrets-action"));
    expect(load).toBeDefined();
    expect(load).toMatch(/uses: 1password\/load-secrets-action@[0-9a-f]{40} # v\d/);
    expect(load).toMatch(/export-env: false/);
    for (const [v, f] of [["APPLE_CERTIFICATE_PASSWORD", "P12_PASSWORD"], ["APPLE_ID", "APPLE_ID"], ["APPLE_PASSWORD", "APPLE_PASSWORD"], ["APPLE_TEAM_ID", "APPLE_TEAM_ID"]]) {
      expect(load).toContain(`${v}: op://citrate-release/apple.developer-id/${f}`);
    }
    expect(J["release-macos-arm"]).toContain("op://citrate-release/apple.developer-id/developer-id/p12");
    expect(J["release-macos-arm"]).not.toMatch(/secrets\.(APPLE_CERTIFICATE|APPLE_ID|APPLE_PASSWORD|APPLE_TEAM_ID)\b/);
  });

  it("hands the 1Password service account token only to the 1Password steps, never to a build", () => {
    for (const name of NAMES) {
      for (const st of workflowSteps(J[name]).filter((x) => x.includes("OP_SERVICE_ACCOUNT_TOKEN"))) {
        expect(st).toMatch(/1password\/load-secrets-action|op read /);
        expect(st).not.toMatch(/cargo |tauri build|npm |npx /);
      }
    }
    expect(wf.match(/OP_SERVICE_ACCOUNT_TOKEN: \$\{\{ secrets\.OP_SERVICE_ACCOUNT_TOKEN \}\}/g)).toHaveLength(3);
  });

  // 2026-11-28 (owner-approved): every signing credential has a citrate-release source; none is a
  // repository secret, and the temporary keychain password is generated per run, never stored.
  it("reads no signing credential from repository secrets", () => {
    expect(wf).not.toMatch(/secrets\.(TAURI_SIGNING|APPLE_|KEYCHAIN)/);
  });

  it("loads the updater key and the signing identity from citrate-release in each job that signs", () => {
    const refs = [
      ["TAURI_SIGNING_PRIVATE_KEY", "op://citrate-release/tauri.updater-v2/TAURI_SIGNING_PRIVATE_KEY"],
      ["TAURI_SIGNING_PRIVATE_KEY_PASSWORD", "op://citrate-release/tauri.updater-v2/TAURI_SIGNING_PRIVATE_KEY_PASSWORD"],
    ];
    for (const name of NAMES) {
      const load = workflowSteps(J[name]).find((x) => x.includes("1password/load-secrets-action"));
      expect(load, name).toBeDefined();
      expect(load).toMatch(/uses: 1password\/load-secrets-action@70062d7a876d3eb6334754fa26efd2fbd90c32f2 # v5\.0\.1/);
      expect(load).toMatch(/export-env: false/);
      for (const [v, ref] of refs) expect(load).toContain(`${v}: ${ref}`);
    }
    const mac = workflowSteps(J["release-macos-arm"]).find((x) => x.includes("1password/load-secrets-action"));
    expect(mac).toContain("APPLE_SIGNING_IDENTITY: op://citrate-release/apple.developer-id/APPLE_SIGNING_IDENTITY");
  });

  it("generates the temporary keychain password per run, masked, before the build reads it", () => {
    const s = workflowSteps(J["release-macos-arm"]);
    const gen = s.findIndex((x) => stepName(x) === "Generate the temporary keychain password");
    const build = s.findIndex((x) => stepName(x) === "Build · sign · notarize (macOS arm64)");
    expect(gen).toBeGreaterThan(-1);
    expect(build).toBeGreaterThan(gen);
    expect(s[gen]).toContain('KP="$(openssl rand -hex 24)"');
    expect(s[gen].indexOf('echo "::add-mask::$KP"')).toBeLessThan(s[gen].indexOf('echo "KEYCHAIN_PASSWORD=$KP" >> "$GITHUB_ENV"'));
    expect(s[gen]).toMatch(/if: \$\{\{ env\.DRY_RUN != 'true' \}\}/);
  });

  it("each job writes its own updater-feed fragment", () => {
    expect(J["release-macos-arm"]).toMatch(/updater-feed\.mjs fragment [^\n]*(\\\n[^\n]*)*darwin-aarch64/);
    expect(J["release-linux-aarch64"]).toMatch(/updater-feed\.mjs fragment [^\n]*(\\\n[^\n]*)*linux-aarch64 linux-aarch64-deb/);
  });
});

// 2026-11-24 (0.5.9 Linux aarch64): `dry_run_stage: pinned` stages the pinned runtime-deps bytes in
// a dry run, as a release does, and the job checks what it packaged (check-bundle).
describe("release-linux-aarch64: pinned staging and the package checks", () => {
  const text = () => J["release-linux-aarch64"];
  const steps = () => workflowSteps(text());
  const at = (re) => steps().findIndex((x) => re.test(stepName(x)));
  const ifOf = (i) => (/^ {8}if: (.*)$/m.exec(steps()[i]) || [])[1] || "";

  it("stages the pinned bytes in a release run and in a pinned dry run, and only then", () => {
    expect(text()).toContain("STAGE_PINNED: ${{ github.event_name != 'workflow_dispatch' || inputs.dry_run != true || inputs.dry_run_stage == 'pinned' }}");
    // L0-WP21m: pinned is the default (a release candidate is the pinned bytes).
    expect(wf).toMatch(/dry_run_stage:\n(?: {8}.*\n)*? {8}options: \[pinned, build\]\n(?: {8}.*\n)*? {8}default: pinned\n/);
    const stage = steps()[at(/^Stage runtime deps/)];
    expect(stage.match(/if \[ "\$STAGE_PINNED" = true \]; then/g)).toHaveLength(3);
    expect(stage).not.toMatch(/"\$DRY_RUN" != true/);
    for (const re of [/^Clone the pinned sidecar sources/, /^Build sidecars and llama-server/]) {
      expect(ifOf(at(re))).toBe("${{ env.DRY_RUN == 'true' && env.STAGE_PINNED != 'true' }}");
    }
    // A pinned dry run also refuses a release whose aarch64 node is not built.
    expect(ifOf(at(/^Linux aarch64 is built for this release/))).toBe("${{ env.STAGE_PINNED == 'true' }}");
  });

  // L0-WP21m (2026-11-30): the macOS job honours dry_run_stage too (it used to rebuild the six
  // sidecars in every dry run), and both jobs prove the staged bytes are the pins.
  it("the macOS job stages the pinned bytes the same way, and both jobs verify the staged digests", () => {
    const mac = J["release-macos-arm"];
    const ms = workflowSteps(mac);
    const mat = (re) => ms.findIndex((x) => re.test(stepName(x)));
    const mif = (i) => (/^ {8}if: (.*)$/m.exec(ms[i]) || [])[1] || "";
    expect(mac).toContain("STAGE_PINNED: ${{ github.event_name != 'workflow_dispatch' || inputs.dry_run != true || inputs.dry_run_stage == 'pinned' }}");
    const stage = ms[mat(/^Stage runtime deps/)];
    expect(stage.match(/if \[ "\$STAGE_PINNED" = true \]; then/g)).toHaveLength(3);
    expect(stage).not.toMatch(/"\$DRY_RUN" != true/);
    expect(stage).toContain("node scripts/component-pins.mjs verify-staged-digests src-tauri/binaries aarch64-apple-darwin");
    for (const re of [/^Clone the pinned sidecar sources/, /^Build sidecars from the pinned sources/]) {
      expect(mif(mat(re))).toBe("${{ env.DRY_RUN == 'true' && env.STAGE_PINNED != 'true' }}");
    }
    expect(steps()[at(/^Stage runtime deps/)]).toContain("node scripts/component-pins.mjs verify-staged-digests src-tauri/binaries aarch64-unknown-linux-gnu");
  });

  it("checks the staged tree before the build and both packages after it, before anything is signed", () => {
    const staged = at(/check-bundle staged/), build = at(/^Build the AppImage and \.deb/);
    const pkgs = at(/check-bundle deb, appimage/), sign = at(/^Sign the update files/);
    expect([staged, build, pkgs, sign].every((i) => i >= 0)).toBe(true);
    expect(staged).toBeLessThan(build);
    expect(build).toBeLessThan(pkgs);
    expect(pkgs).toBeLessThan(sign);
    for (const i of [staged, pkgs]) expect(ifOf(i)).toBe("");
    expect(steps()[pkgs]).toMatch(/check-bundle\.mjs deb --deb out\/Citrate-Core-linux-aarch64\.deb/);
    expect(steps()[pkgs]).toMatch(/check-bundle\.mjs appimage --appimage out\/Citrate-Core-linux-aarch64\.AppImage/);
    expect(steps()[at(/^Install the Linux build deps/)]).toMatch(/\bsquashfs-tools\b/);
  });
});

// LQ-WP15 (2026-11-30): the release candidate is what acceptance tested. The Linux aarch64 packages
// a run builds (its own workflow artifact) go through packaged acceptance in the same run, through
// linux-native-acceptance.yml as a reusable workflow, before the ceremony collects them.
describe("acceptance-linux-aarch64: packaged acceptance on this run's own Linux build", () => {
  const text = () => J["acceptance-linux-aarch64"];
  const upload = () => /name: (citrate-core-linux-aarch64-\$\{\{ env\.TAG \}\})\n/.exec(J["release-linux-aarch64"]);
  const acc = fs.readFileSync(path.join(repo, ".github", "workflows", "linux-native-acceptance.yml"), "utf8");

  it("needs the Linux aarch64 build job and calls linux-native-acceptance.yml", () => {
    expect(text()).toMatch(/^ {4}needs: release-linux-aarch64\n/m);
    expect(text()).toMatch(/^ {4}uses: \.\/\.github\/workflows\/linux-native-acceptance\.yml\n/m);
  });

  it("accepts exactly the artifact the build job uploads (same tag expression)", () => {
    expect(upload(), "upload step name").not.toBeNull();
    const tag = /^ {6}TAG: (.*)$/m.exec(J["release-linux-aarch64"])[1];
    expect(tag).toBe("${{ github.event.inputs.tag || github.ref_name }}");
    expect(text()).toContain("      packages_artifact: citrate-core-linux-aarch64-${{ github.event.inputs.tag || github.ref_name }}\n");
  });

  it("reads, never writes, and has no environment or secrets", () => {
    expect(text()).toMatch(/^ {4}permissions:\n {6}contents: read\n {6}actions: read\n/m);
    expect(text()).not.toMatch(/write|secrets|environment:/);
  });

  it("linux-native-acceptance.yml takes the artifact as a workflow_call input and runs only the branch-build job for it", () => {
    expect(acc).toMatch(/^ {2}workflow_call:\n {4}inputs:\n {6}packages_artifact:\n/m);
    const accJobs = jobs(acc);
    expect(Object.keys(accJobs)).toContain("branch-build");
    expect(accJobs["branch-build"]).toContain("    if: ${{ inputs.packages_artifact != '' && inputs.packages_artifact != null }}\n");
    for (const name of ["self-test", "acceptance", "update-e2e"]) {
      expect(accJobs[name], name).toContain("    if: ${{ inputs.packages_artifact == '' || inputs.packages_artifact == null }}\n");
    }
  });

  it("the branch-build job fails a known-broken build before it accepts the real one", () => {
    const b = jobs(acc)["branch-build"];
    const control = b.indexOf("break-package.sh"), real = b.indexOf("name: Packaged acceptance on this build");
    expect(control).toBeGreaterThan(0);
    expect(real).toBeGreaterThan(control);
    expect(b).toMatch(/\^FAIL deb launch/);
    // The step shell is `bash -e`: without set +e the expected harness failure ends the step before
    // the verdict is read (proof run 46335598442).
    expect(b.slice(control - 400, control)).toMatch(/set \+e/);
  });

  it("then checks what the packaged app wrote on first launch (node database, sealed gate store), on the kept run dir", () => {
    const b = jobs(acc)["branch-build"];
    const real = b.indexOf("name: Packaged acceptance on this build"), records = b.indexOf("first-launch-records.sh \"");
    expect(records).toBeGreaterThan(real);
    expect(b.slice(real, records)).toMatch(/K1L_KEEP: "1"/);
    expect(b).toContain("scripts/ci/linux-native-acceptance/first-launch-records.sh --self-test");
  });

  it("then updates from the release members run today (live feed, signature-checked) to this build", () => {
    const b = jobs(acc)["branch-build"];
    const fresh = b.indexOf("name: Packaged acceptance on this build"), fetch = b.indexOf("fetch-feed-release.sh aarch64");
    const update = b.indexOf("name: Update scenario");
    expect(fetch).toBeGreaterThan(fresh);
    expect(update).toBeGreaterThan(fetch);
    expect(b.slice(update)).toMatch(/--deb-from "\$RUNNER_TEMP\/k1l-from\/from\.deb"/);
    expect(b.slice(update)).toMatch(/--appimage-from "\$RUNNER_TEMP\/k1l-from\/from\.AppImage"/);
    expect(b).toMatch(/apt-get install -y (?:[^\n]*\\\n)*[^\n]*\bminisign\b/);
  });

  it("asks the build's own node for chain 40204 and the r1007 genesis after each launch (fresh and update runs)", () => {
    const b = jobs(acc)["branch-build"];
    const fresh = b.indexOf("name: Packaged acceptance on this build"), update = b.indexOf("name: Update scenario");
    const records = b.indexOf("name: What the packaged app wrote");
    expect(b.slice(fresh, records)).toMatch(/K1L_RPC_PROBE: "1"/);
    expect(b.slice(update)).toMatch(/K1L_RPC_PROBE: "1"/);
    expect(b).toContain("python3 -I scripts/ci/linux-native-acceptance/node-rpc-probe.py --self-test");
    const harness = fs.readFileSync(path.join(repo, "scripts", "ci", "linux-native-acceptance.sh"), "utf8");
    expect(harness).toMatch(/rpc_probe "\$kind" fresh\n/);
    expect(harness).toMatch(/rpc_probe "\$kind" update\n/);
    expect(harness).toMatch(/"\$\{CONFINE\[@\]\}" python3 -I "\$HERE\/node-rpc-probe\.py"/);
  });

  // PG-1 (0.6.0 pre-go): the probe checks the genesis of release/network-cut.json, whichever
  // network that is. The pass line named a retired network by hand ("the r1007 genesis") while the
  // cut was already the 2026-12 genesis.
  it("the rpc probe's pass line names the network cut's genesis, not a network by name", () => {
    const harness = fs.readFileSync(path.join(repo, "scripts", "ci", "linux-native-acceptance.sh"), "utf8");
    const at = harness.indexOf('pass "$kind rpc [$label]: ');
    expect(at).toBeGreaterThan(0);
    const line = harness.slice(at, harness.indexOf("\n", at));
    expect(line).toContain("with chain 40204 and the genesis of release/network-cut.json (");
    expect(line).not.toContain("r1007");
    // The value it checked is the cut's: the probe gets --genesis "$K1L_WANT_GENESIS".
    expect(harness).toContain('--genesis "$K1L_WANT_GENESIS"');
  });
});

// LQ-WP15 (2026-11-30): a signed release run's own DMG goes through macos-acceptance (full mode) in
// the same run. Dry runs are unsigned and the harness requires Developer ID + Gatekeeper + staple in
// full mode, so this job runs only when the macOS job signed (never in a dry run).
describe("acceptance-macos: macos-acceptance on this release run's own signed DMG", () => {
  const text = () => J["acceptance-macos"];
  const mac = fs.readFileSync(path.join(repo, ".github", "workflows", "macos-acceptance.yml"), "utf8");

  it("needs the macOS build job, calls macos-acceptance.yml, and never runs in a dry run", () => {
    expect(text()).toMatch(/^ {4}needs: release-macos-arm\n/m);
    expect(text()).toMatch(/^ {4}uses: \.\/\.github\/workflows\/macos-acceptance\.yml\n/m);
    expect(text()).toContain("    if: ${{ github.event_name != 'workflow_dispatch' || inputs.dry_run != true }}\n");
  });

  it("accepts exactly the artifact the macOS job uploads, read-only", () => {
    expect(J["release-macos-arm"]).toContain("name: citrate-core-macos-arm64-${{ env.TAG }}\n");
    expect(/^ {6}TAG: (.*)$/m.exec(J["release-macos-arm"])[1]).toBe("${{ github.event.inputs.tag || github.ref_name }}");
    expect(text()).toContain("      dmg_artifact: citrate-core-macos-arm64-${{ github.event.inputs.tag || github.ref_name }}\n");
    expect(text()).toMatch(/^ {4}permissions:\n {6}contents: read\n {6}actions: read\n/m);
    expect(text()).not.toMatch(/write|secrets|environment:/);
  });

  it("macos-acceptance.yml takes the artifact as a workflow_call input, checks it against SHA256SUMS-macos, and runs full mode", () => {
    expect(mac).toMatch(/^ {2}workflow_call:\n {4}inputs:\n {6}dmg_artifact:\n/m);
    const dmg = jobs(mac)["dmg"];
    expect(dmg).toContain("inputs.dmg_artifact != '' && inputs.dmg_artifact != null");
    expect(dmg).toMatch(/shasum -a 256 -c SHA256SUMS-macos/);
    expect(dmg).toContain("${{ inputs.mode || 'full' }}");
  });
});

// LQ-WP15 macOS UNSIGNED SMOKE (lead decision 2026-11-30): a dry run's unsigned DMG gets the harness's
// --unsigned-smoke on pre-release CI. It is never the release check: dry runs only, no environment or
// secret, its own -unsigned- artifact, and the signed acceptance-macos job never takes that artifact
// or the smoke flag.
describe("acceptance-macos-smoke: the unsigned smoke of a dry run's DMG (not the release check)", () => {
  const text = () => J["acceptance-macos-smoke"];
  const mac = fs.readFileSync(path.join(repo, ".github", "workflows", "macos-acceptance.yml"), "utf8");
  const macSteps = () => workflowSteps(J["release-macos-arm"]);

  it("runs only in a dry run, after the macOS build, through macos-acceptance.yml with unsigned_smoke", () => {
    expect(text()).toMatch(/^ {4}needs: release-macos-arm\n/m);
    expect(text()).toMatch(/^ {4}uses: \.\/\.github\/workflows\/macos-acceptance\.yml\n/m);
    expect(text()).toContain("    if: ${{ github.event_name == 'workflow_dispatch' && inputs.dry_run == true }}\n");
    expect(text()).toContain("      dmg_artifact: citrate-core-macos-arm64-unsigned-${{ github.event.inputs.tag || github.ref_name }}\n");
    expect(text()).toContain("      unsigned_smoke: true\n");
    expect(text()).toMatch(/^ {4}name: .*UNSIGNED SMOKE.*not the release check/m);
  });

  it("reads only: no environment, no secret, no write permission", () => {
    expect(text()).toMatch(/^ {4}permissions:\n {6}contents: read\n {6}actions: read\n/m);
    expect(text()).not.toMatch(/write|secrets|environment:/);
  });

  it("the signed acceptance never takes the unsigned artifact or the smoke flag", () => {
    const code = J["acceptance-macos"].split("\n").filter((l) => !/^\s*#/.test(l)).join("\n");
    expect(code).not.toMatch(/unsigned/);
  });

  it("the dry run uploads the unsigned DMG under its own name, after the size gate, for one day", () => {
    const names = macSteps().map(stepName);
    const up = macSteps().find((s) => stepName(s) === "Upload the unsigned DMG for the smoke (dry run)");
    expect(up, "unsigned upload step").toBeDefined();
    expect(up).toContain("if: ${{ env.DRY_RUN == 'true' }}");
    expect(up).toContain("name: citrate-core-macos-arm64-unsigned-${{ env.TAG }}");
    expect(up).toMatch(/retention-days: 1\n/);
    expect(names.indexOf("Upload the unsigned DMG for the smoke (dry run)")).toBeGreaterThan(names.indexOf("Size gate (manual, size_gate input or dry run)"));
    // The signed release files keep their own name and never carry the unsigned DMG.
    const signedUp = macSteps().find((s) => stepName(s) === "Upload the macOS release files");
    expect(signedUp).toContain("if: ${{ env.DRY_RUN != 'true' }}");
    expect(signedUp.split("\n").filter((l) => !/^\s*#/.test(l)).join("\n")).not.toMatch(/unsigned/);
  });

  it("macos-acceptance.yml: unsigned_smoke defaults to false and only pairs with the unsigned artifact", () => {
    expect(mac).toMatch(/^ {6}unsigned_smoke:\n(?: {8}.*\n)*? {8}type: boolean\n(?: {8}.*\n)*? {8}default: false\n/m);
    const dmg = jobs(mac)["dmg"];
    expect(dmg).toContain("Smoke mode and artifact agree");
    expect(dmg).toContain("citrate-core-macos-arm64-unsigned-*) unsigned_art=1 ;;");
    expect(dmg).toContain('[ -n "$UNSIGNED_SMOKE" ] && smoke=(--unsigned-smoke)');
    // workflow_dispatch has no smoke input: the smoke is reached only from a release.yml dry run.
    const dispatch = mac.slice(mac.indexOf("  workflow_dispatch:"), mac.indexOf("\npermissions:"));
    expect(dispatch).not.toMatch(/unsigned_smoke/);
  });
});

// LQ follow-up (2026-11-29): a release builds exactly what Cargo.lock says. Every `tauri build` in
// release.yml and release-windows.yml passes --locked to cargo (after `--`), and none swaps the
// runner, so a lock that does not match Cargo.toml fails the build instead of being re-resolved.
describe("release builds are --locked", () => {
  const win = fs.readFileSync(path.join(repo, ".github", "workflows", "release-windows.yml"), "utf8");
  // One logical command per `tauri build`: the line plus its backslash continuations.
  const builds = (text) => [...text.matchAll(/npx (?:--no-install )?tauri build(?:[^\n]*\\\n)*[^\n]*/g)].map((m) => m[0]);
  it.each([["release.yml", () => wf], ["release-windows.yml", () => win]])("%s: every tauri build passes -- --locked and keeps cargo as the runner", (_, text) => {
    const b = builds(text());
    expect(b.length).toBeGreaterThan(0);
    for (const cmd of b) {
      expect(cmd, cmd).toMatch(/\s--\s+(?:[^\n]*\s)?--locked\b/);
      expect(cmd, cmd).not.toMatch(/\s(?:-r|--runner)\b/);
    }
  });
});

describe("ci.yml", () => {
  // The RUSTSEC-2026-0387 ignore expires on a date: a repo with no pushes must still run the
  // guard, or the expiry passes unseen.
  it("runs on a weekly schedule as well as on pushes and pull requests", () => {
    expect(ci).toMatch(/^ {2}schedule:\n {4}- cron: "\d+ \d+ \* \* [0-6]"$/m);
    expect(ci).toContain("python3 scripts/check-crypto-bigint-users.py");
  });

  // Merge queue on main: merge-gate's required `ci` summary waits for these jobs on the
  // merge-group commit. Without the trigger a queued group would pass `ci` with no build or test.
  it("runs on the merge queue (merge_group, checks_requested)", () => {
    expect(ci).toMatch(/^ {2}merge_group:\n {4}types: \[checks_requested\]$/m);
  });
});

// L0-WP18b (lead, 2026-11-30): a Windows sidecar pin names <bin>-x86_64-pc-windows-msvc-<rev12> and
// its .PROVENANCE.txt, but the job only wrote <bin>.provenance, so the record was in the artifact
// under another name and looked missing. The job writes the record under the pinned name too, and
// fails when runtime-deps.sha256 pins a name for this rev that the job did not produce.
describe("release-windows sidecar job: every pinned name is a file in the artifact", () => {
  const win = fs.readFileSync(path.join(repo, ".github", "workflows", "release-windows.yml"), "utf8");
  const job = win.slice(win.indexOf("\n  sidecar:"), win.indexOf("\n  llama:"));
  it("writes the record under the pinned asset name, byte for byte the .provenance record, and sums it", () => {
    expect(job).toContain('cp "out/$name.provenance" "out/$name-$TRIPLE-${rev:0:12}.PROVENANCE.txt"');
    expect(job).toMatch(/sha256sum "\$name-\$TRIPLE\.exe" "\$name-\$TRIPLE-\$\{rev:0:12\}" "\$name-\$TRIPLE-\$\{rev:0:12\}\.PROVENANCE\.txt"/);
  });
  it("refuses a pinned name of this rev that is not in out/ (scripts/windows-pinned-names.mjs)", () => {
    expect(job).toMatch(/- name: Every pinned name of this rev is in the artifact\n {8}shell: bash\n/);
    expect(job).toContain('node scripts/windows-pinned-names.mjs check --dir out --name "$NAME" --rev "$REV"');
  });
});
