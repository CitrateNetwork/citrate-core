// =====================================================================
// citrate-core: "Keep running in the menu bar" (L3-WP16 part b; Settings, Node configuration).
// On by default (owner, 2026-11-30). Data source (Rule 7): <app local data>/notify/tray.json
// through bridge.notify.trayPrefsGet / trayPrefsSet. Until the file is read the switch shows
// nothing it does not know; a read or save that fails says so and changes nothing.
// =====================================================================
import { useEffect, useState } from "react";
import { bridge } from "../bridge";
import type { TrayPrefs } from "./tray";

export const KEEP_RUNNING_LABEL = "Keep running in the menu bar";
export const KEEP_RUNNING_HINT =
  "When you close the window, your node, messages and agent keep running. Choose Quit from the menu-bar icon to stop them. When this is off, closing the window quits Citrate and your node stops.";

export function KeepRunningSetting({ notify = bridge.notify }: { notify?: Pick<typeof bridge.notify, "trayPrefsGet" | "trayPrefsSet"> }) {
  const [prefs, setPrefs] = useState<TrayPrefs | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    notify.trayPrefsGet().then(
      (p) => alive && setPrefs(p),
      (e: unknown) => alive && setErr(e instanceof Error ? e.message : String(e)),
    );
    return () => {
      alive = false;
    };
  }, [notify]);
  const change = (keepRunning: boolean) => {
    setErr(null);
    notify.trayPrefsSet({ keepRunning }).then(setPrefs, (e: unknown) => setErr(e instanceof Error ? e.message : String(e)));
  };
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6 }} id="keep-running">
      <label style={{ display: "flex", alignItems: "center", gap: 10, fontSize: 13 }}>
        <input
          id="keep-running-toggle"
          type="checkbox"
          disabled={prefs === null}
          checked={prefs?.keepRunning ?? false}
          onChange={(e) => change(e.target.checked)}
        />
        {KEEP_RUNNING_LABEL}
      </label>
      <span style={{ fontSize: 11.5, color: "var(--tx-3)", lineHeight: 1.5 }}>{KEEP_RUNNING_HINT}</span>
      {err && (
        <span role="status" style={{ fontSize: 11.5, color: "var(--tx-warn, var(--tx-2))" }}>
          {err}
        </span>
      )}
    </div>
  );
}
