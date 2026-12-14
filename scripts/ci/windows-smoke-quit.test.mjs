// The Windows smoke test's quit step (L0-WP24e). Since L3-WP16 (#1419/#1437) closing the main window
// HIDES it to the tray while "Keep running in the menu bar" is on, which is the default (owner
// 2026-11-30). The smoke test quits by WM_CLOSE, so on the 0.6.0 RC dry run (release-windows run
// 48384828594, both images) the app correctly kept running and "quit ends the app" failed. The smoke
// test must turn the setting off for its throwaway user before launch, in the exact format the app
// reads (src-tauri/src/lanes/l3/tray.rs TrayPrefs: camelCase, deny_unknown_fields), so WM_CLOSE takes
// the real quit path.
import { describe, expect, it } from "vitest";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const read = (rel) => fs.readFileSync(path.join(repo, rel), "utf8");

describe("windows-smoke.ps1 quit step vs the tray setting", () => {
  const ps1 = read("scripts/ci/windows-smoke.ps1");
  const tray = read("src-tauri/src/lanes/l3/tray.rs");

  it("the app's tray setting is still TrayPrefs { keep_running } in camelCase at notify/tray.json", () => {
    expect(tray).toContain('pub(crate) const TRAY_PREFS_FILE: &str = "tray.json";');
    expect(tray).toMatch(/#\[serde\(rename_all = "camelCase", deny_unknown_fields\)\]\s*pub struct TrayPrefs \{[^}]*pub keep_running: bool,\s*\}/);
    expect(read("src-tauri/src/lanes/l3/notify.rs")).toMatch(/app_local_data_dir\(\)\s*\.map\(\|d\| d\.join\("notify"\)\)/);
  });

  it("seeds %LOCALAPPDATA%\\<app id>\\notify\\tray.json with keepRunning false before it launches the app", () => {
    const seed = ps1.indexOf("'{\"keepRunning\":false}'");
    const launch = ps1.indexOf("$app = Start-Process -FilePath $exe");
    expect(seed, "tray.json seed").toBeGreaterThan(-1);
    expect(launch).toBeGreaterThan(-1);
    expect(seed).toBeLessThan(launch);
    expect(ps1).toContain("Join-Path $env:LOCALAPPDATA \"$AppId\\notify\"");
  });

  it("records the seeded setting as a check, so evidence shows which close path was tested", () => {
    expect(ps1).toContain("Check 'tray setting off for the quit test'");
  });
});
