// @vitest-environment node
//
// created: 2026-12-14 | branch: feat/062-acp-packaged-acceptance | author: Larry Klosowski | status: active
// F-26 / A-03, packaged ACP acceptance (linux-native-acceptance.sh --acp). The acp scenario names
// things the app owns: the default local model's file name, the commands the chat calls, the
// bundled agents' executables and the stand-in model's fixed answer. These tests hold each of
// those names equal to its source, so a rename in the app fails here and not as a confusing red
// run on a runner. Index searches only (no regular expressions over file contents).
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "../../..");
const read = (...p) => fs.readFileSync(path.join(ROOT, ...p), "utf8");

const harness = read("scripts/ci/linux-native-acceptance.sh");
const drive = read("scripts/ci/linux-native-acceptance/acp-drive.py");
const stub = read("scripts/ci/linux-native-acceptance/acp-model-stub.py");

/** The text between `open` and the next `close` after it, or null. */
function between(text, open, close) {
  const i = text.indexOf(open);
  if (i < 0) return null;
  const j = text.indexOf(close, i + open.length);
  return j < 0 ? null : text.slice(i + open.length, j);
}

describe("packaged ACP acceptance: names held equal to the app's", () => {
  it("seeds the placeholder under the app's default local model file name", () => {
    const inHarness = between(harness, '\nACP_MODEL_FILE="', '"');
    const inApp = between(read("src-tauri/src/model.rs"), 'pub const MODEL_FILE: &str = "', '"');
    expect(inApp).toBeTruthy();
    expect(inHarness).toBe(inApp);
  });

  it("seeds it in the data folder of the app's identifier", () => {
    const id = JSON.parse(read("src-tauri/tauri.conf.json")).identifier;
    expect(harness).toContain(`local data="$HOME_DIR/.local/share/${id}"`);
  });

  it("expects the stand-in model's fixed text, exactly", () => {
    const fixed = between(stub, '\nFIXED_TEXT = "', '"');
    expect(fixed).toBeTruthy();
    expect(harness).toContain(`--expect-text "${fixed}"`);
  });

  it("asks for the approval card with the stand-in model's marker", () => {
    const marker = between(stub, '\nPERMISSION_MARKER = "', '"');
    expect(marker).toBeTruthy();
    expect(harness).toContain(`--permission-marker ${marker}`);
  });

  it("calls only commands the app's page may call", () => {
    const allowed = read("src-tauri/permissions/l1-commands.toml") + read("src-tauri/permissions/l5-commands.toml");
    const called = [
      "model_serve_start",
      "agent_runtimes_list",
      "agent_session_new",
      "agent_session_prompt",
      "agent_session_events",
      "agent_session_cancel",
      "agent_session_close",
      "acp_permission_cards",
    ];
    for (const c of called) {
      expect(drive, c).toContain(`"${c}"`);
      expect(allowed, c).toContain(`\n  "${c}",\n`);
    }
  });

  it("never answers an approval card", () => {
    expect(drive).not.toContain("acp_permission_decide");
  });

  it("looks for each agent's process under the executable name Core's launch table gives it", () => {
    const table = read("src-tauri/src/lanes/l1/acp_chat.rs");
    expect(table).toContain('BundledKind::Native { bin: "goose-acp" }');
    expect(table).toContain('runtime_bin: "agent-node"');
    expect(drive).toContain('AGENT_BINS = {"goose": ["goose-acp"], "codex": ["agent-node"]}');
  });

  it("starts the stand-in model server through the app's own override, and the app through the webview's automation switch", () => {
    expect(read("src-tauri/src/serve.rs")).toContain('std::env::var("CITRATE_LLAMA_SERVER_BIN")');
    expect(harness).toContain('CITRATE_LLAMA_SERVER_BIN="$dir/llama-server"');
    expect(harness).toContain("TAURI_WEBVIEW_AUTOMATION=true");
  });

  it("stages both helpers into the sealed namespace and runs their self-tests", () => {
    expect(harness).toContain('"$HERE/acp-drive.py" "$HERE/acp-model-stub.py"');
    expect(harness).toContain("for t in acp-model-stub acp-drive; do");
  });

  it("the workflow runs the acp job only on request, and never for a branch build's packages", () => {
    const wf = read(".github/workflows/linux-native-acceptance.yml");
    const job = between(wf, "\n  acp:\n", "\n  update-e2e:\n");
    expect(job).toBeTruthy();
    expect(job).toContain("    if: ${{ inputs.acp && (inputs.packages_artifact == '' || inputs.packages_artifact == null) }}\n");
    expect(job).toContain("    needs: self-test\n");
    expect(job).toContain("webkit2gtk-driver");
    expect(job).toContain('scripts/ci/linux-native-acceptance.sh --deb "$RUNNER_TEMP/k1l-cache/to.deb" --acp');
    expect(job).not.toContain("secrets.");
    const branch = wf.slice(wf.indexOf("\n  branch-build:\n"));
    expect(branch).toContain("        if: ${{ inputs.acp }}\n");
  });

  it("the stand-in model answers only on loopback and never writes a key or message text", () => {
    expect(stub).toContain('if host not in ("127.0.0.1", "localhost"):');
    expect(stub).toContain("the log holds no key and no message text");
  });
});
