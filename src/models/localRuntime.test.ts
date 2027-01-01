import { describe, expect, it } from "vitest";
import { localRuntime, localStartFailure } from "./localRuntime";

describe("local inference readiness", () => {
  it("distinguishes pre-spawn failures without exposing paths or treating an existing process as a failure", () => {
    const missing = localStartFailure("llama-server binary not bundled: C:\\Private\\llama-server.exe");
    expect(missing).toContain("missing");
    expect(missing).not.toContain("Private");
    expect(localStartFailure(new Error("loopback port 18080 is already held by another process; refusing to start"))).toContain("18080");
    expect(localStartFailure("llama-server already running")).toBeNull();
  });

  it("requires a fresh ready probe for a live process", () => {
    expect(localRuntime(null)).toMatchObject({ ready: false, label: "Selected" });
    for (const readiness of ["notAssessed", "awaiting", "stale", "unavailable", null] as const) {
      expect(localRuntime({ phase: "alive", readiness, lastCrash: null })).toMatchObject({ ready: false, label: "Starting" });
    }
    expect(localRuntime({ phase: "alive", readiness: "ready", lastCrash: null })).toMatchObject({ ready: true, label: "In use" });
    expect(localRuntime({ phase: "backoff", readiness: "ready", lastCrash: null })).toMatchObject({ ready: false, label: "Restarting" });
  });

  it("offers recovery and reports the exit and log without exposing untrusted error text", () => {
    const row = {
      phase: "failed", readiness: "unavailable",
      lastCrash: { exit: "exit code: -1073741819", restartAttempt: 5, atUnixMs: 1 },
      logFile: { path: "~/logs/llama-server.log", lastError: null, writeFailures: 0 },
    } as const;
    const failed = localRuntime(row);
    expect(failed).toMatchObject({ label: "Failed", ready: false, retry: true });
    expect(failed.detail).toContain("-1073741819");
    expect(failed.detail).toContain(row.logFile.path);
    const load = localRuntime({ ...row, lastCrash: { ...row.lastCrash, modelLoadFailed: true } });
    expect(load.detail).toContain("could not load this model");
    expect(failed.detail).not.toContain("could not load this model");
    const spawn = localRuntime({ ...row, lastCrash: { ...row.lastCrash, exit: "spawn failed: private details" } });
    expect(spawn.detail).toContain("could not start");
    expect(spawn.detail).not.toContain("private details");
    expect(localRuntime({ ...row, phase: "alive", readiness: "ready" })).toMatchObject({ detail: "", retry: false, ready: true });
  });
});
