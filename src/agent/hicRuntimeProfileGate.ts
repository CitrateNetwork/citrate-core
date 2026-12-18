// =====================================================================
// citrate-core: the first-use sign-off gate for runtime permission profiles (0.6.3 AUTONOMY-IMPL
// AI-3, spec AUTONOMY-REVIEW 4.6 "When").
//
// The first time the member starts a session with a runtime that has no signed profile, the
// session waits here until the member signs a profile or chooses "Ask me each time instead"
// (`RuntimeProfileSignoffHost`, src/agent/hicRuntimeProfileSignoff.tsx, shows the screen). The gate
// decides nothing about permissions: core answers every ask from the signed profile, or asks the
// member (HIC-1) when there is none. A gate that cannot show the screen (no host mounted, the
// profile cannot be read, a runtime this build offers only "Ask each time" for) lets the session
// start at once; it then asks the member for each action, as before.
// Data source (Rule 7): bridge.hic.runtimeProfileGet, core's `runtime_profile_get` over the sealed
// `<app data>/agent/runtime-profiles.json`.
// =====================================================================
import type { RuntimeProfileView } from "./hicRuntimeProfile";

export type SignoffOutcome = "signed" | "ask_each_time";

export interface SignoffRequest {
  runtimeId: string;
  finish: (outcome: SignoffOutcome) => void;
}

const queue: SignoffRequest[] = [];
const listeners = new Set<() => void>();
/** Runtimes the member chose "Ask me each time instead" for, in this app run. */
const declined = new Set<string>();
let hosts = 0;

const notify = () => {
  for (const l of listeners) l();
};

/** The sign-off the host shows now (the oldest waiting), or null. */
export function currentSignoff(): SignoffRequest | null {
  return queue[0] ?? null;
}

/** For `useSyncExternalStore`: called whenever the current sign-off changes. */
export function subscribeSignoff(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** A host that can show the screen is mounted (it returns its unmount). */
export function registerSignoffHost(): () => void {
  hosts += 1;
  return () => {
    hosts -= 1;
    if (hosts === 0) {
      // Nothing can show the screen any more: every waiting session starts asking each time.
      for (const r of queue.splice(0)) r.finish("ask_each_time");
      notify();
    }
  };
}

/** Whether a host that can show the sign-off screen is mounted now. */
export function signoffHostMounted(): boolean {
  return hosts > 0;
}

/** Whether the member must be shown the sign-off before `view`'s runtime starts. */
export function needsSignoff(view: RuntimeProfileView | null | undefined): boolean {
  return !!view && view.state === "none" && view.offersAuto === true;
}

/**
 * Waits, before a session of `runtimeId` starts, for the member's first-use answer when one is
 * needed. Resolves with the outcome, or null when no screen was shown. Never rejects.
 */
export async function runtimeProfileGate(
  runtimeId: string,
  // The bridge is loaded only when a host is mounted (the chat's ACP provider imports this gate).
  read: (id: string) => Promise<RuntimeProfileView> = async (id) => (await import("../bridge")).bridge.hic.runtimeProfileGet(id),
): Promise<SignoffOutcome | null> {
  if (hosts === 0 || declined.has(runtimeId)) return null;
  let view: RuntimeProfileView;
  try {
    view = await read(runtimeId);
  } catch {
    return null;
  }
  if (!needsSignoff(view) || hosts === 0) return null;
  const waiting = queue.find((r) => r.runtimeId === runtimeId);
  if (waiting) {
    // A second session of the same runtime waits for the same answer.
    return new Promise((resolve) => {
      const before = waiting.finish;
      waiting.finish = (o) => {
        before(o);
        resolve(o);
      };
    });
  }
  return new Promise((resolve) => {
    const req: SignoffRequest = {
      runtimeId,
      finish: (o) => {
        if (o === "ask_each_time") declined.add(runtimeId);
        resolve(o);
      },
    };
    queue.push(req);
    notify();
  });
}

/** The host's answer for the current sign-off. */
export function finishSignoff(runtimeId: string, outcome: SignoffOutcome): void {
  const i = queue.findIndex((r) => r.runtimeId === runtimeId);
  if (i < 0) return;
  const [req] = queue.splice(i, 1);
  req.finish(outcome);
  notify();
}

/** Tests only: forget every waiting sign-off, every host and every "ask each time" answer. */
export function resetSignoffGateForTests(): void {
  queue.splice(0);
  declined.clear();
  hosts = 0;
  notify();
}
