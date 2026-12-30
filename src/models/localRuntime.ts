import { useEffect, useState } from "react";
import { bridge } from "../bridge";
import type { SidecarHealth } from "../bridge/domains/services";
import { BRIDGE_MODE } from "../bridge/mode";

type RuntimeRow = Pick<SidecarHealth, "phase" | "readiness" | "lastCrash" | "logFile">;

/** Startup can fail before a supervisor exists. Never echo a binary path or argv. */
export function localStartFailure(error: unknown): string | null {
  const message = error instanceof Error ? error.message : typeof error === "string" ? error : "";
  if (message.startsWith("llama-server binary not bundled:")) {
    return "The local model server is missing. Repair the Core installation, then retry.";
  }
  const port = /^loopback port (\d+) is already held by another process/.exec(message);
  if (port) return `Local model port ${port[1]} is in use. Close the conflicting application, then retry.`;
  if (message.startsWith("llama-server spawn error:")) return "The local model server could not start. Check the sidecar logs.";
  return null;
}

export function localRuntime(row: RuntimeRow | null) {
  const ready = row?.phase === "alive" && row.readiness === "ready";
  const failed = row?.phase === "failed" || row?.phase === "quarantined";
  const label = ready ? "In use"
    : row?.phase === "backoff" ? "Restarting"
    : row?.phase === "starting" || row?.phase === "alive" ? "Starting"
    : failed ? "Failed"
    : row?.phase === "stopping" ? "Stopping"
    : "Selected";
  const retry = row?.phase === "failed" || row?.phase === "stopped" || row?.phase === null;
  // Only show known exit formats and the registry's scrubbed path, never arbitrary stderr.
  const exit = row?.lastCrash?.exit ?? "";
  const reason = exit === "health check failed" ? "The model server stopped answering."
    : exit.startsWith("spawn failed:") ? "The model server could not start."
    : row?.phase === "quarantined" ? "The previous model server has not finished stopping."
    : row?.lastCrash?.modelLoadFailed ? "The server could not load this model. Retry or choose another model."
    : "The model server stopped repeatedly. Retry or choose another model.";
  const code = /^(?:exit code|signal): -?\d+$/i.test(exit) ? ` ${exit}.` : "";
  const log = row?.logFile?.path ? ` Log: ${row.logFile.path}` : "";
  const detail = failed ? `${reason}${code}${log}` : "";
  return { ready, label, retry, detail };
}

/** Poll only while the surface is mounted. A selection change invalidates the
 * previous incarnation immediately, including reads which complete late. */
export function useLocalRuntime(selection: string | null) {
  const [sample, setSample] = useState<{ selection: string; row: RuntimeRow } | null>(null);
  useEffect(() => {
    setSample(null);
    if (BRIDGE_MODE !== "tauri" || !selection) return;
    let disposed = false;
    let timer: ReturnType<typeof setTimeout>;
    async function refresh() {
      try {
        const { services } = await bridge.services.health(0);
        const row = services.find((s) => s.id === "llamaChat" && s.observation !== "busy");
        if (!disposed) setSample(row && selection ? { selection, row } : null);
      } catch {
        if (!disposed) setSample(null);
      }
      if (!disposed) timer = setTimeout(refresh, 2000);
    }
    void refresh();
    return () => {
      disposed = true;
      clearTimeout(timer);
    };
  }, [selection]);
  return localRuntime(sample?.selection === selection ? sample.row : null);
}
